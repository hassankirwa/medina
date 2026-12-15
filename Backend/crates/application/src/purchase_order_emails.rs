//! Emailing an approved purchase order to the supplier with its PDF attached (plan
//! purchase-order-documents C.1). Medina sends it over SMTP in the request and keeps every
//! attempt, sent or failed, with an audit event. Sending never changes the order: staff still
//! record it as sent (gate answer). The template is fixed in code; staff may edit To, Cc,
//! subject and message, never the attachment.
//!
//! The PDF is drawn by the API crate (`pdf-writer`); use cases take it as a `render`
//! function of the order's document, so the attachment is always the order's own PDF.

use medina_domain::identity::Permission;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::PurchaseOrderId;

use crate::context::{CommandMeta, IdempotencyKey};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::mail::{Attachment, MailError, Mailer, OutgoingEmail, SEND_TIMEOUT};
use crate::ports::names::NameStore;
use crate::ports::procurement::{ProcurementStore, PurchaseOrderStore};
use crate::ports::purchase_order_emails::{
    EmailStatus, NewOrderEmail, PurchaseOrderEmail, PurchaseOrderEmailStore,
};
use crate::ports::settings::SettingsStore;
use crate::ports::store::OrganizationStore;
use crate::purchase_order_documents::{PurchaseOrderDocument, purchase_order_document};
use crate::purchase_orders::get_order;

/// Addresses in To, and in Cc.
pub const MAX_RECIPIENTS: usize = 10;
pub const MAX_SUBJECT: usize = 200;
pub const MAX_BODY: usize = 5000;
/// A failure's reason as kept and shown.
pub const MAX_ERROR: usize = 500;
pub const PDF_TYPE: &str = "application/pdf";
pub const NOT_SET_UP: &str = "email is not set up on this Medina: download the PDF and send it \
     from your own email";

/// Roles at the supplier that take orders, matched in lower case.
const ORDER_ROLES: [&str; 3] = ["order", "purchas", "procure"];

/// A supplier contact the order can be emailed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailSuggestion {
    pub name: String,
    pub role: Option<String>,
    pub email: String,
}

/// The email as Medina proposes it, to edit before sending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailDraft {
    pub order_id: PurchaseOrderId,
    /// "PO-00012".
    pub number: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    /// Every supplier contact with an email, in order.
    pub suggestions: Vec<EmailSuggestion>,
    /// "PO-00012.pdf".
    pub attachment_filename: String,
    pub attachment_bytes: usize,
    /// Who it comes from; `None` when email is not set up.
    pub from: Option<String>,
}

impl EmailDraft {
    pub fn enabled(&self) -> bool {
        self.from.is_some()
    }
}

/// The email as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmailInput {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
}

/// The email once checked: trimmed, every address valid, none twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedEmail {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
}

/// Like the database check on supplier contact emails, plus no characters that would split
/// or quote an address in a header.
pub fn valid_address(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    address.len() <= 254
        && !local.is_empty()
        && !domain.contains('@')
        && domain
            .split_once('.')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
        && !domain.ends_with('.')
        && !address
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "<>,;:\"()[]\\".contains(c))
}

fn push(errors: &mut Vec<FieldError>, field: impl Into<String>, message: impl Into<String>) {
    errors.push(FieldError {
        field: field.into(),
        message: message.into(),
    });
}

fn addresses(
    field: &str,
    raw: &[String],
    min: usize,
    seen: &mut Vec<String>,
    errors: &mut Vec<FieldError>,
) -> Vec<String> {
    if raw.len() < min || raw.len() > MAX_RECIPIENTS {
        let message = if min == 0 {
            format!("at most {MAX_RECIPIENTS} addresses")
        } else {
            format!("between {min} and {MAX_RECIPIENTS} addresses")
        };
        push(errors, field, message);
    }
    let mut out = Vec::with_capacity(raw.len());
    for (i, a) in raw.iter().enumerate() {
        let a = a.trim();
        if !valid_address(a) {
            push(
                errors,
                format!("{field}[{i}]"),
                format!("'{a}' is not an email address"),
            );
        } else if seen.contains(&a.to_lowercase()) {
            push(
                errors,
                format!("{field}[{i}]"),
                format!("{a} is already a recipient"),
            );
        } else {
            seen.push(a.to_lowercase());
            out.push(a.to_owned());
        }
    }
    out
}

/// Every field that is wrong, or the email to send.
pub fn checked_email(input: &EmailInput) -> AppResult<CheckedEmail> {
    let mut errors = Vec::new();
    let mut seen = Vec::new();
    let to = addresses("to", &input.to, 1, &mut seen, &mut errors);
    let cc = addresses("cc", &input.cc, 0, &mut seen, &mut errors);
    let subject = input.subject.trim();
    if subject.is_empty() || subject.chars().count() > MAX_SUBJECT {
        push(
            &mut errors,
            "subject",
            format!("must be 1 to {MAX_SUBJECT} characters"),
        );
    } else if subject.chars().any(char::is_control) {
        push(&mut errors, "subject", "must be one line");
    }
    let body = input.body.trim();
    if body.is_empty() || body.chars().count() > MAX_BODY {
        push(
            &mut errors,
            "body",
            format!("must be 1 to {MAX_BODY} characters"),
        );
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    Ok(CheckedEmail {
        to,
        cc,
        subject: subject.to_owned(),
        body: body.to_owned(),
    })
}

/// "12,505.00".
fn grouped(amount: Decimal) -> String {
    let text = format!("{amount:.2}");
    let (sign, text) = text
        .strip_prefix('-')
        .map_or(("", text.as_str()), |t| ("-", t));
    let (whole, cents) = text.split_once('.').unwrap_or((text, "00"));
    let mut out = String::with_capacity(whole.len() + whole.len() / 3);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}.{cents}")
}

/// "Purchase order PO-00012 from Medina Remedies".
pub fn subject(doc: &PurchaseOrderDocument) -> String {
    format!(
        "Purchase order {} from {}",
        doc.number, doc.organization_name
    )
}

/// The fixed template, addressed to `recipient`, signed by `sender`.
pub fn body(doc: &PurchaseOrderDocument, recipient: &str, sender: &str) -> String {
    let n = doc.lines.len();
    let lines = if n == 1 {
        "1 line".to_owned()
    } else {
        format!("{n} lines")
    };
    let summary = match doc.total {
        Some(total) => format!("{lines}, total KES {} excl. VAT", grouped(total)),
        None => lines,
    };
    let expected = doc
        .order
        .expected_on
        .map_or_else(|| "as agreed".to_owned(), |d| d.to_string());
    format!(
        "Dear {recipient},\n\nPlease find attached our purchase order {} ({summary}).\n\
         Expected delivery: {expected}. Deliver to: {}.\n\n\
         Please confirm receipt of this order and the expected delivery date.\n\n\
         Kind regards,\n{sender}\n{}",
        doc.number, doc.deliver_to, doc.organization_name
    )
}

/// Contacts with an email; To is every one whose role takes orders, else the first.
pub fn recipients(doc: &PurchaseOrderDocument) -> (Vec<String>, Vec<EmailSuggestion>) {
    let mut suggestions: Vec<EmailSuggestion> = Vec::new();
    for r in &doc.recipients {
        let Some(email) = r.email.as_deref().map(str::trim) else {
            continue;
        };
        if valid_address(email)
            && !suggestions
                .iter()
                .any(|s| s.email.eq_ignore_ascii_case(email))
        {
            suggestions.push(EmailSuggestion {
                name: r.name.clone(),
                role: r.role.clone(),
                email: email.to_owned(),
            });
        }
    }
    let takes_orders = |s: &&EmailSuggestion| {
        s.role.as_deref().is_some_and(|role| {
            let role = role.to_lowercase();
            ORDER_ROLES.iter().any(|k| role.contains(k))
        })
    };
    let mut to: Vec<String> = suggestions
        .iter()
        .filter(takes_orders)
        .map(|s| s.email.clone())
        .take(MAX_RECIPIENTS)
        .collect();
    if to.is_empty() {
        to.extend(suggestions.first().map(|s| s.email.clone()));
    }
    (to, suggestions)
}

/// The proposed email for `doc`, from the signed-in `sender`.
pub fn draft(
    doc: &PurchaseOrderDocument,
    sender: &str,
    from: Option<String>,
    attachment_bytes: usize,
) -> EmailDraft {
    let (to, suggestions) = recipients(doc);
    let greeting = to
        .first()
        .and_then(|first| suggestions.iter().find(|s| &s.email == first))
        .map_or(doc.supplier_name.as_str(), |s| s.name.as_str());
    EmailDraft {
        order_id: doc.order.id,
        number: doc.number.clone(),
        body: body(doc, greeting, sender),
        subject: subject(doc),
        to,
        cc: Vec::new(),
        suggestions,
        attachment_filename: format!("{}.pdf", doc.number),
        attachment_bytes,
        from,
    }
}

/// Emailing an order is part of sending it, so it needs what recording it as sent needs.
pub fn can_send(principal: &Principal) -> AppResult<()> {
    principal.require(Permission::PurchaseOrderDraft)
}

fn not_set_up() -> AppError {
    AppError::Precondition {
        code: "EMAIL_NOT_SET_UP",
        message: NOT_SET_UP.into(),
    }
}

/// The email Medina proposes for an approved order. Requires `procurement.po.draft`.
pub async fn email_draft<S, M, R>(
    store: &S,
    mailer: &M,
    principal: &Principal,
    id: PurchaseOrderId,
    render: R,
) -> AppResult<EmailDraft>
where
    S: PurchaseOrderStore + ProcurementStore + OrganizationStore + NameStore + SettingsStore,
    M: Mailer + ?Sized,
    R: FnOnce(&PurchaseOrderDocument) -> Vec<u8>,
{
    can_send(principal)?;
    let doc = purchase_order_document(store, principal, id).await?;
    let size = render(&doc).len();
    Ok(draft(&doc, &principal.display_name, mailer.sender(), size))
}

/// Sends the approved order to the supplier with its PDF attached and records the attempt.
/// Requires `procurement.po.draft`. A retried request (same `Idempotency-Key`) returns the
/// recorded email without sending again; a failure is recorded and leaves the key free, so
/// the same request can be retried.
#[allow(clippy::too_many_arguments)]
pub async fn send_email<S, M, R>(
    store: &S,
    mailer: &M,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: PurchaseOrderId,
    input: &EmailInput,
    render: R,
) -> AppResult<PurchaseOrderEmail>
where
    S: PurchaseOrderStore
        + ProcurementStore
        + OrganizationStore
        + NameStore
        + SettingsStore
        + PurchaseOrderEmailStore,
    M: Mailer + ?Sized,
    R: FnOnce(&PurchaseOrderDocument) -> Vec<u8>,
{
    can_send(principal)?;
    let email = checked_email(input)?;
    let meta = principal.command(request_id, Some(idempotency));
    if let Some(done) = store.replayed_email(&meta).await? {
        return Ok(done);
    }
    let doc = purchase_order_document(store, principal, id).await?;
    let from = mailer.sender().ok_or_else(not_set_up)?;
    let pdf = render(&doc);
    deliver(store, mailer, meta, &doc, from, email, pdf).await
}

/// Sends `email` with `pdf` attached and records how it went; no order is read here.
pub async fn deliver<E, M>(
    store: &E,
    mailer: &M,
    meta: CommandMeta,
    doc: &PurchaseOrderDocument,
    from: String,
    email: CheckedEmail,
    pdf: Vec<u8>,
) -> AppResult<PurchaseOrderEmail>
where
    E: PurchaseOrderEmailStore,
    M: Mailer + ?Sized,
{
    let attachment_filename = format!("{}.pdf", doc.number);
    let attachment_bytes = i32::try_from(pdf.len()).map_err(AppError::internal)?;
    let outgoing = OutgoingEmail {
        from,
        to: email.to,
        cc: email.cc,
        subject: email.subject,
        body_text: email.body,
        attachments: vec![Attachment {
            filename: attachment_filename.clone(),
            content_type: PDF_TYPE.into(),
            bytes: pdf,
        }],
    };
    let outcome = tokio::time::timeout(SEND_TIMEOUT, mailer.send(&outgoing))
        .await
        .unwrap_or_else(|_| {
            Err(MailError::Failed(format!(
                "the mail server did not answer within {} seconds",
                SEND_TIMEOUT.as_secs()
            )))
        });
    let OutgoingEmail {
        to,
        cc,
        subject,
        body_text,
        ..
    } = outgoing;
    let mut record = NewOrderEmail {
        purchase_order_id: doc.order.id,
        number: doc.number.clone(),
        to,
        cc,
        subject,
        body: body_text,
        attachment_filename,
        attachment_bytes,
        status: EmailStatus::Sent,
        error: None,
        message_id: None,
    };
    match outcome {
        Ok(sent) => {
            record.message_id = Some(sent.message_id);
            store.record_email(&meta, &record).await
        }
        Err(MailError::Disabled) => Err(not_set_up()),
        Err(e) => {
            let reason: String = e.to_string().trim().chars().take(MAX_ERROR).collect();
            record.status = EmailStatus::Failed;
            record.error = Some(reason.clone());
            // A failure keeps no idempotency record: the same request may be tried again.
            let failed = CommandMeta {
                idempotency: None,
                ..meta
            };
            store.record_email(&failed, &record).await?;
            Err(AppError::Upstream {
                code: "EMAIL_FAILED",
                message: format!("the email was not sent: {reason}"),
            })
        }
    }
}

/// The order's emails, newest first. Readable by anyone who can read the order.
pub async fn list_emails<S>(
    store: &S,
    principal: &Principal,
    id: PurchaseOrderId,
) -> AppResult<Vec<PurchaseOrderEmail>>
where
    S: PurchaseOrderStore + PurchaseOrderEmailStore,
{
    get_order(store, principal, id).await?;
    store.list_emails(principal.organization_id(), id).await
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use medina_domain::identity::{Access, BranchScope};
    use medina_domain::procurement::Contact;
    use medina_domain::procurement::order::PurchaseOrderStatus;
    use medina_domain::shared::ids::{
        BranchId, OrganizationId, PurchaseOrderEmailId, SkuId, SkuUomId, SupplierId,
        SupplierItemId, UserId,
    };
    use time::OffsetDateTime;

    use super::*;
    use crate::ports::mail::{DisabledMailer, SendFuture, SentEmail};
    use crate::ports::names::Names;
    use crate::ports::procurement::{
        OrderDocumentFacts, PurchaseOrder, PurchaseOrderLine, Supplier,
    };
    use crate::purchase_order_documents::assemble;

    fn line(line_no: i16, quantity: i64, price: Option<&str>) -> PurchaseOrderLine {
        PurchaseOrderLine {
            line_no,
            sku_id: SkuId::new(),
            supplier_item_id: SupplierItemId::new(),
            sku_uom_id: SkuUomId::new(),
            unit_code: "box".into(),
            conversion_version: 1,
            numerator: 10,
            denominator: 1,
            quantity,
            base_quantity: quantity * 10,
            unit_price: price.map(|p| p.parse().expect("price")),
            received_quantity: 0,
            bonus_quantity: 0,
        }
    }

    fn contact(name: &str, role: Option<&str>, email: Option<&str>) -> Contact {
        Contact {
            name: name.into(),
            role: role.map(Into::into),
            phone: Some("0711 222 333".into()),
            email: email.map(Into::into),
        }
    }

    fn document(
        lines: Vec<PurchaseOrderLine>,
        expected: bool,
        contacts: Vec<Contact>,
    ) -> PurchaseOrderDocument {
        let now = OffsetDateTime::UNIX_EPOCH;
        let user = UserId::new();
        let order = PurchaseOrder {
            id: PurchaseOrderId::new(),
            number: 12,
            supplier_id: SupplierId::new(),
            branch_id: BranchId::new(),
            status: PurchaseOrderStatus::Approved,
            expected_on: expected.then_some(time::macros::date!(2026 - 12 - 31)),
            notes: None,
            lines,
            created_by: user,
            created_at: now,
            updated_by: user,
            updated_at: now,
            submitted_by: Some(user),
            submitted_at: Some(now),
            approved_by: Some(user),
            approved_at: Some(now),
            return_comment: None,
            issue_method: None,
            issue_reference: None,
            issued_by: None,
            issued_at: None,
            ended_by: None,
            ended_at: None,
            end_reason: None,
            version: 3,
        };
        let supplier = Supplier {
            id: order.supplier_id,
            code: "SYN-SUP-01".into(),
            name: "Synthetic Supplies Ltd".into(),
            payment_terms_days: Some(30),
            blocked: false,
            blocked_reason: None,
            synthetic: true,
            active: true,
            contacts,
            version: 1,
            created_at: now,
            updated_at: now,
        };
        let facts = OrderDocumentFacts {
            organization_name: "Medina Remedies".into(),
            supplier_item_codes: Default::default(),
        };
        assemble(
            order,
            &supplier,
            facts,
            &Names::default(),
            "Main warehouse".into(),
            None,
            None,
        )
    }

    fn priced() -> PurchaseOrderDocument {
        document(
            vec![
                line(1, 3, Some("1250.50")),
                line(2, 10, Some("10")),
                line(3, 1, None),
            ],
            true,
            vec![
                contact(
                    "Accounts",
                    Some("accounts"),
                    Some("accounts@synthetic.test"),
                ),
                contact("Orders Desk", Some("Orders"), Some("orders@synthetic.test")),
                contact("Phone Only", Some("orders"), None),
                contact("Pat", Some("Purchasing lead"), Some("pat@synthetic.test")),
                contact("Again", Some("orders"), Some("ORDERS@synthetic.test")),
            ],
        )
    }

    #[test]
    fn the_draft_goes_to_the_contacts_who_take_orders() {
        let d = draft(
            &priced(),
            "Brian Kiptoo",
            Some("Medina <no-reply@medina.test>".into()),
            1234,
        );
        assert_eq!(d.to, ["orders@synthetic.test", "pat@synthetic.test"]);
        assert!(d.cc.is_empty());
        let emails: Vec<&str> = d.suggestions.iter().map(|s| s.email.as_str()).collect();
        assert_eq!(
            emails,
            [
                "accounts@synthetic.test",
                "orders@synthetic.test",
                "pat@synthetic.test"
            ],
            "contacts with an email, each address once"
        );
        assert_eq!(d.subject, "Purchase order PO-00012 from Medina Remedies");
        assert_eq!(
            d.body,
            "Dear Orders Desk,\n\nPlease find attached our purchase order PO-00012 (3 lines, \
             total KES 3,851.50 excl. VAT).\nExpected delivery: 2026-12-31. Deliver to: Main \
             warehouse.\n\nPlease confirm receipt of this order and the expected delivery \
             date.\n\nKind regards,\nBrian Kiptoo\nMedina Remedies"
        );
        assert_eq!(
            (
                d.attachment_filename.as_str(),
                d.attachment_bytes,
                d.enabled()
            ),
            ("PO-00012.pdf", 1234, true)
        );
    }

    #[test]
    fn without_an_order_role_the_first_email_is_used_and_no_price_means_no_total() {
        let doc = document(
            vec![line(1, 1, None)],
            false,
            vec![
                contact("Phone Only", None, None),
                contact("Jane", Some("director"), Some("jane@synthetic.test")),
                contact("Sam", None, Some("sam@synthetic.test")),
            ],
        );
        let d = draft(&doc, "Brian Kiptoo", None, 0);
        assert_eq!(d.to, ["jane@synthetic.test"]);
        assert!(d.body.starts_with("Dear Jane,\n"), "{}", d.body);
        assert!(
            d.body
                .contains("PO-00012 (1 line).\nExpected delivery: as agreed."),
            "{}",
            d.body
        );
        assert!(!d.enabled());

        let nobody = draft(
            &document(vec![line(1, 1, None)], false, vec![]),
            "B",
            None,
            0,
        );
        assert!(nobody.to.is_empty());
        assert!(nobody.body.starts_with("Dear Synthetic Supplies Ltd,\n"));
    }

    #[test]
    fn amounts_are_grouped_in_thousands() {
        let d = |s: &str| grouped(s.parse().expect("amount"));
        assert_eq!(d("0"), "0.00");
        assert_eq!(d("999.5"), "999.50");
        assert_eq!(d("1000"), "1,000.00");
        assert_eq!(d("1234567.891"), "1,234,567.89");
    }

    fn input(to: &[&str], cc: &[&str], subject: &str, body: &str) -> EmailInput {
        EmailInput {
            to: to.iter().map(|s| (*s).to_owned()).collect(),
            cc: cc.iter().map(|s| (*s).to_owned()).collect(),
            subject: subject.into(),
            body: body.into(),
        }
    }

    fn fields(result: AppResult<CheckedEmail>) -> Vec<String> {
        match result {
            Err(AppError::Validation(f)) => f.into_iter().map(|f| f.field).collect(),
            other => panic!("expected a validation error, got {other:?}"),
        }
    }

    #[test]
    fn addresses_subject_and_message_are_checked() {
        let ok = checked_email(&input(
            &[" orders@synthetic.test "],
            &["pat@synthetic.test"],
            "  Purchase order PO-00012 ",
            " Dear Sam ",
        ))
        .expect("valid");
        assert_eq!(ok.to, ["orders@synthetic.test"]);
        assert_eq!(
            (ok.subject.as_str(), ok.body.as_str()),
            ("Purchase order PO-00012", "Dear Sam")
        );

        for bad in [
            "",
            "plain",
            "a@b",
            "a b@c.test",
            "a@b@c.test",
            "<a@b.test>",
            "a@b.test,c@d.test",
            "a@.test",
            "a@b.",
        ] {
            assert!(!valid_address(bad), "{bad}");
        }
        assert!(valid_address("first.last+po@sub.example.co.ke"));

        assert_eq!(fields(checked_email(&input(&[], &[], "S", "B"))), ["to"]);
        assert_eq!(
            fields(checked_email(&input(
                &["nope"],
                &["ORDERS@x.test", "orders@x.test"],
                "S",
                "B"
            ))),
            ["to[0]", "cc[1]"]
        );
        assert_eq!(
            fields(checked_email(&input(
                &["a@x.test"],
                &["A@X.test"],
                "S",
                "B"
            ))),
            ["cc[0]"],
            "one address in both To and Cc"
        );
        let eleven: Vec<String> = (0..11).map(|i| format!("p{i}@x.test")).collect();
        let many = EmailInput {
            to: vec!["a@x.test".into()],
            cc: eleven,
            subject: "S".into(),
            body: "B".into(),
        };
        assert_eq!(fields(checked_email(&many)), ["cc"]);
        assert_eq!(
            fields(checked_email(&input(
                &["a@x.test"],
                &[],
                &"s".repeat(201),
                "  "
            ))),
            ["subject", "body"]
        );
        assert_eq!(
            fields(checked_email(&input(
                &["a@x.test"],
                &[],
                "two\nlines",
                &"b".repeat(5001)
            ))),
            ["subject", "body"]
        );
    }

    #[test]
    fn sending_needs_the_draft_permission() {
        let reader = Principal::for_tests(Access::new(
            [Permission::PurchaseOrderRead],
            BranchScope::Only(Default::default()),
        ));
        assert!(matches!(can_send(&reader), Err(AppError::Forbidden(_))));
        let buyer = Principal::for_tests(Access::new(
            [
                Permission::PurchaseOrderRead,
                Permission::PurchaseOrderDraft,
            ],
            BranchScope::Only(Default::default()),
        ));
        assert_eq!(can_send(&buyer), Ok(()));
    }

    /// Keeps what was recorded and under which key.
    #[derive(Default)]
    struct Log {
        recorded: Mutex<Vec<(bool, NewOrderEmail)>>,
    }

    impl PurchaseOrderEmailStore for Log {
        async fn replayed_email(&self, _: &CommandMeta) -> AppResult<Option<PurchaseOrderEmail>> {
            Ok(None)
        }

        async fn record_email(
            &self,
            meta: &CommandMeta,
            e: &NewOrderEmail,
        ) -> AppResult<PurchaseOrderEmail> {
            self.recorded
                .lock()
                .expect("lock")
                .push((meta.idempotency.is_some(), e.clone()));
            Ok(PurchaseOrderEmail {
                id: PurchaseOrderEmailId::new(),
                purchase_order_id: e.purchase_order_id,
                to: e.to.clone(),
                cc: e.cc.clone(),
                subject: e.subject.clone(),
                body: e.body.clone(),
                attachment_filename: e.attachment_filename.clone(),
                attachment_bytes: e.attachment_bytes,
                status: e.status,
                error: e.error.clone(),
                message_id: e.message_id.clone(),
                sent_by: meta.actor.user_id().expect("user"),
                sent_at: OffsetDateTime::UNIX_EPOCH,
            })
        }

        async fn list_emails(
            &self,
            _: OrganizationId,
            _: PurchaseOrderId,
        ) -> AppResult<Vec<PurchaseOrderEmail>> {
            Ok(Vec::new())
        }
    }

    /// Captures what would be sent; fails with `failure` when set.
    #[derive(Default)]
    struct Capture {
        sent: Mutex<Vec<OutgoingEmail>>,
        failure: Option<String>,
    }

    impl Mailer for Capture {
        fn sender(&self) -> Option<String> {
            Some("Medina <no-reply@medina.test>".into())
        }

        fn send<'a>(&'a self, email: &'a OutgoingEmail) -> SendFuture<'a> {
            Box::pin(async move {
                if let Some(f) = &self.failure {
                    return Err(MailError::Failed(f.clone()));
                }
                self.sent.lock().expect("lock").push(email.clone());
                Ok(SentEmail {
                    message_id: "<1@medina.test>".into(),
                })
            })
        }
    }

    fn meta() -> CommandMeta {
        CommandMeta {
            organization_id: OrganizationId::new(),
            actor: crate::context::Actor::User {
                user_id: UserId::new(),
                session_id: None,
            },
            request_id: None,
            idempotency: Some(IdempotencyKey {
                key: "k".into(),
                request_hash: "h".into(),
            }),
        }
    }

    fn email() -> CheckedEmail {
        checked_email(&input(
            &["orders@synthetic.test"],
            &["pat@synthetic.test"],
            "Purchase order PO-00012 from Medina Remedies",
            "Dear Orders Desk",
        ))
        .expect("valid")
    }

    #[tokio::test]
    async fn a_sent_email_carries_the_pdf_and_is_recorded() {
        let (log, mailer, doc) = (Log::default(), Capture::default(), priced());
        let from = mailer.sender().expect("from");
        let sent = deliver(
            &log,
            &mailer,
            meta(),
            &doc,
            from,
            email(),
            b"%PDF-1.7 x".to_vec(),
        )
        .await
        .expect("sent");
        assert_eq!(
            (
                sent.status,
                sent.message_id.as_deref(),
                sent.error.as_deref()
            ),
            (EmailStatus::Sent, Some("<1@medina.test>"), None)
        );
        let outgoing = mailer.sent.lock().expect("lock");
        let [one] = outgoing.as_slice() else {
            panic!("one email, got {}", outgoing.len())
        };
        assert_eq!(one.from, "Medina <no-reply@medina.test>");
        assert_eq!(
            (one.to.as_slice(), one.cc.as_slice()),
            (
                ["orders@synthetic.test".to_owned()].as_slice(),
                ["pat@synthetic.test".to_owned()].as_slice()
            )
        );
        let [pdf] = one.attachments.as_slice() else {
            panic!("one attachment")
        };
        assert_eq!(
            (
                pdf.filename.as_str(),
                pdf.content_type.as_str(),
                pdf.bytes.as_slice()
            ),
            ("PO-00012.pdf", "application/pdf", b"%PDF-1.7 x".as_slice())
        );
        let recorded = log.recorded.lock().expect("lock");
        let [(keyed, row)] = recorded.as_slice() else {
            panic!("one row")
        };
        assert!(keyed, "a sent email completes its idempotency key");
        assert_eq!(
            (
                row.number.as_str(),
                row.attachment_filename.as_str(),
                row.attachment_bytes,
                row.status
            ),
            ("PO-00012", "PO-00012.pdf", 10, EmailStatus::Sent)
        );
    }

    #[tokio::test]
    async fn a_failure_is_recorded_with_the_reason_and_returned() {
        let log = Log::default();
        let mailer = Capture {
            failure: Some(format!("550 mailbox unavailable {}", "x".repeat(600))),
            ..Capture::default()
        };
        let err = deliver(
            &log,
            &mailer,
            meta(),
            &priced(),
            "f@x.test".into(),
            email(),
            vec![1],
        )
        .await
        .expect_err("failed");
        assert!(
            matches!(&err, AppError::Upstream { code: "EMAIL_FAILED", message } if message.contains("550 mailbox unavailable")),
            "{err:?}"
        );
        let recorded = log.recorded.lock().expect("lock");
        let [(keyed, row)] = recorded.as_slice() else {
            panic!("one row")
        };
        assert!(!keyed, "a failure leaves the key free to retry");
        assert_eq!(row.status, EmailStatus::Failed);
        assert_eq!(row.message_id, None);
        let reason = row.error.as_deref().expect("reason");
        assert!(reason.starts_with("550 mailbox unavailable"));
        assert_eq!(reason.chars().count(), MAX_ERROR);
    }

    #[tokio::test]
    async fn without_a_mail_server_nothing_is_sent_or_recorded() {
        let log = Log::default();
        let err = deliver(
            &log,
            &DisabledMailer,
            meta(),
            &priced(),
            "f@x.test".into(),
            email(),
            vec![1],
        )
        .await
        .expect_err("disabled");
        assert!(
            matches!(
                err,
                AppError::Precondition {
                    code: "EMAIL_NOT_SET_UP",
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(log.recorded.lock().expect("lock").is_empty());
        assert_eq!(DisabledMailer.sender(), None);
    }
}
