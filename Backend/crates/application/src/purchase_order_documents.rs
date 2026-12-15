//! A purchase order as a document for the supplier (plan purchase-order-documents B.1): the
//! order with its lines and prices, the supplier and whom to send it to, the organization's
//! details and where to deliver. Only an approved order has one: a draft or an order awaiting
//! approval is not an order yet, and a cancelled one must not reach a supplier.

use medina_domain::finance::settings::TaxSettings;
use medina_domain::identity::Permission;
use medina_domain::organization::documents::DocumentDetails;
use medina_domain::procurement::order::PurchaseOrderStatus;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::PurchaseOrderId;
use time::OffsetDateTime;

use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::names;
use crate::ports::names::{NameStore, Names};
use crate::ports::procurement::{
    OrderDocumentFacts, ProcurementStore, PurchaseOrder, PurchaseOrderStore, Supplier,
};
use crate::ports::settings::SettingsStore;
use crate::ports::store::OrganizationStore;
use crate::purchase_orders::{get_order, order_number};
use crate::share::whatsapp_link;

/// One line as the supplier reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLine {
    pub line_no: i16,
    pub stock_code: String,
    pub sku_label: String,
    /// The supplier's own code for the item.
    pub supplier_item_code: Option<String>,
    pub unit_code: String,
    pub quantity: i64,
    /// KES per unit, when agreed.
    pub unit_price: Option<Decimal>,
    /// `quantity` × `unit_price`.
    pub line_total: Option<Decimal>,
}

/// A supplier contact the order can be sent to: one with a phone or an email.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentRecipient {
    pub name: String,
    pub role: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    /// `https://wa.me/…` with the message, when they have a phone.
    pub whatsapp_link: Option<String>,
}

/// An approved order with what its document and share links need.
#[derive(Debug, Clone)]
pub struct PurchaseOrderDocument {
    pub order: PurchaseOrder,
    /// "PO-00012".
    pub number: String,
    pub lines: Vec<DocumentLine>,
    /// Sum of the priced lines, excluding VAT; `None` when no line has a price.
    pub total: Option<Decimal>,
    /// Lines without a price, left out of `total`.
    pub unpriced_lines: usize,
    pub supplier_code: String,
    pub supplier_name: String,
    /// The supplier's main contact details: their first contact's (suppliers keep phones and
    /// emails on their contacts only).
    pub supplier_phone: Option<String>,
    pub supplier_email: Option<String>,
    /// Suppliers have no address on record yet.
    pub supplier_address: Option<String>,
    /// Supplier contacts with a phone or an email, in order.
    pub recipients: Vec<DocumentRecipient>,
    pub organization_name: String,
    /// The registered name and KRA PIN, from the tax settings when approved.
    pub registered_name: Option<String>,
    pub kra_pin: Option<String>,
    /// Address, contacts and logo, once approved.
    pub documents: Option<DocumentDetails>,
    /// The receiving site; the address is the organization's (sites have none).
    pub deliver_to: String,
    pub approved_by_name: Option<String>,
    pub approved_at: Option<OffsetDateTime>,
    pub issued_by_name: Option<String>,
    /// The share message sent with the WhatsApp links.
    pub message: String,
}

/// Only approved orders onward are documents to send.
pub fn has_document(status: PurchaseOrderStatus) -> AppResult<()> {
    use PurchaseOrderStatus as S;
    match status {
        S::Approved | S::Issued | S::PartiallyReceived | S::Received | S::Closed => Ok(()),
        S::Draft | S::Submitted | S::Cancelled => Err(AppError::InvalidState(format!(
            "a purchase order that is {status} has no document: only approved orders are sent \
             to suppliers"
        ))),
    }
}

/// "Dear …, please find purchase order PO-00012 from …".
pub fn share_message(recipient: &str, number: &str, organization: &str, expected: &str) -> String {
    format!(
        "Dear {recipient}, please find purchase order {number} from {organization}. \
         Expected delivery {expected}. The PDF follows."
    )
}

/// Everything else on the document from what was loaded; no I/O.
pub fn assemble(
    order: PurchaseOrder,
    supplier: &Supplier,
    facts: OrderDocumentFacts,
    names: &Names,
    deliver_to: String,
    tax: Option<TaxSettings>,
    documents: Option<DocumentDetails>,
) -> PurchaseOrderDocument {
    let number = order_number(order.number);
    let mut codes = facts.supplier_item_codes;
    let lines: Vec<DocumentLine> = order
        .lines
        .iter()
        .map(|l| {
            let (stock_code, sku_label) = names.sku(l.sku_id);
            DocumentLine {
                line_no: l.line_no,
                stock_code,
                sku_label,
                supplier_item_code: codes.remove(&l.line_no),
                unit_code: l.unit_code.clone(),
                quantity: l.quantity,
                unit_price: l.unit_price,
                line_total: l.unit_price.map(|p| p * Decimal::from(l.quantity)),
            }
        })
        .collect();
    let priced: Vec<Decimal> = lines.iter().filter_map(|l| l.line_total).collect();
    let unpriced_lines = lines.len() - priced.len();
    let total = (!priced.is_empty()).then(|| priced.into_iter().sum());
    let expected = order
        .expected_on
        .map_or_else(|| "as agreed".to_owned(), |d| d.to_string());
    let organization_name = facts.organization_name;
    let recipients = supplier
        .contacts
        .iter()
        .filter(|c| c.phone.is_some() || c.email.is_some())
        .map(|c| DocumentRecipient {
            name: c.name.clone(),
            role: c.role.clone(),
            phone: c.phone.clone(),
            email: c.email.clone(),
            whatsapp_link: c.phone.as_deref().and_then(|p| {
                whatsapp_link(
                    p,
                    &share_message(&c.name, &number, &organization_name, &expected),
                )
            }),
        })
        .collect();
    let main = supplier.contacts.first();
    PurchaseOrderDocument {
        message: share_message(&supplier.name, &number, &organization_name, &expected),
        number,
        lines,
        total,
        unpriced_lines,
        supplier_code: supplier.code.clone(),
        supplier_name: supplier.name.clone(),
        supplier_phone: main.and_then(|c| c.phone.clone()),
        supplier_email: main.and_then(|c| c.email.clone()),
        supplier_address: None,
        recipients,
        organization_name,
        registered_name: tax.as_ref().and_then(|t| t.registered_name.clone()),
        kra_pin: tax.and_then(|t| t.kra_pin),
        documents,
        deliver_to,
        approved_by_name: names.user_opt(order.approved_by),
        approved_at: order.approved_at,
        issued_by_name: names.user_opt(order.issued_by),
        order,
    }
}

/// One approved order as a document. Same permission as reading the order
/// (`procurement.po.read`).
pub async fn purchase_order_document<S>(
    store: &S,
    principal: &Principal,
    id: PurchaseOrderId,
) -> AppResult<PurchaseOrderDocument>
where
    S: PurchaseOrderStore + ProcurementStore + OrganizationStore + NameStore + SettingsStore,
{
    principal.require(Permission::PurchaseOrderRead)?;
    let order = get_order(store, principal, id).await?;
    has_document(order.status)?;
    let org = principal.organization_id();
    let supplier = store
        .get_supplier(org, order.supplier_id)
        .await?
        .ok_or(AppError::NotFound("supplier"))?;
    let site = store
        .get_branch(org, order.branch_id)
        .await?
        .ok_or(AppError::NotFound("branch"))?;
    let facts = store.order_document_facts(org, id).await?;
    let names = names::for_orders(store, principal, std::slice::from_ref(&order)).await?;
    // Not approved yet is fine: the order still prints, without a PIN.
    let tax = crate::finance_settings::effective_tax(store, org)
        .await
        .ok()
        .map(|(_, t)| t);
    let documents = crate::finance_settings::effective_documents(store, org).await?;
    Ok(assemble(
        order, &supplier, facts, &names, site.name, tax, documents,
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use medina_domain::identity::{Access, BranchScope};
    use medina_domain::procurement::Contact;
    use medina_domain::shared::ids::{
        BranchId, SkuId, SkuUomId, SupplierId, SupplierItemId, UserId,
    };

    use super::*;
    use crate::ports::names::SkuName;
    use crate::ports::procurement::PurchaseOrderLine;

    fn line(line_no: i16, sku: SkuId, quantity: i64, price: Option<&str>) -> PurchaseOrderLine {
        PurchaseOrderLine {
            line_no,
            sku_id: sku,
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

    fn order(status: PurchaseOrderStatus, lines: Vec<PurchaseOrderLine>) -> PurchaseOrder {
        let now = OffsetDateTime::UNIX_EPOCH;
        let user = UserId::new();
        PurchaseOrder {
            id: PurchaseOrderId::new(),
            number: 12,
            supplier_id: SupplierId::new(),
            branch_id: BranchId::new(),
            status,
            expected_on: Some(time::macros::date!(2026 - 12 - 31)),
            notes: Some("Deliver to the back door".into()),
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
        }
    }

    fn contact(name: &str, phone: Option<&str>, email: Option<&str>) -> Contact {
        Contact {
            name: name.into(),
            role: Some("orders".into()),
            phone: phone.map(Into::into),
            email: email.map(Into::into),
        }
    }

    fn supplier(contacts: Vec<Contact>) -> Supplier {
        Supplier {
            id: SupplierId::new(),
            code: "SYN-SUP-01".into(),
            name: "Synthetic Supplies Ltd".into(),
            payment_terms_days: Some(30),
            blocked: false,
            blocked_reason: None,
            synthetic: true,
            active: true,
            contacts,
            version: 1,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn only_approved_orders_onward_have_a_document() {
        use PurchaseOrderStatus as S;
        for s in [
            S::Approved,
            S::Issued,
            S::PartiallyReceived,
            S::Received,
            S::Closed,
        ] {
            assert_eq!(has_document(s), Ok(()), "{s}");
        }
        for s in [S::Draft, S::Submitted, S::Cancelled] {
            assert!(
                matches!(has_document(s), Err(AppError::InvalidState(m)) if m.contains(s.as_str())),
                "{s}"
            );
        }
    }

    #[test]
    fn reading_the_document_needs_the_order_read_permission() {
        let without = Principal::for_tests(Access::new(
            [Permission::PurchaseOrderDraft],
            BranchScope::Only(Default::default()),
        ));
        assert!(matches!(
            without.require(Permission::PurchaseOrderRead),
            Err(AppError::Forbidden(_))
        ));
    }

    #[test]
    fn totals_count_priced_lines_only_and_links_carry_the_message() {
        let (a, b, c) = (SkuId::new(), SkuId::new(), SkuId::new());
        let o = order(
            PurchaseOrderStatus::Approved,
            vec![
                line(1, a, 3, Some("1250.50")),
                line(2, b, 2, None),
                line(3, c, 10, Some("10")),
            ],
        );
        let approver = o.approved_by.expect("approver");
        let mut names = Names::default();
        names.users.insert(approver, "Head Main".into());
        names.skus.insert(
            a,
            SkuName {
                stock_code: medina_domain::catalogue::naming::StockCode::from_sequence(1)
                    .expect("code"),
                display_label: "Synthamox 500 mg capsule".into(),
            },
        );
        let facts = OrderDocumentFacts {
            organization_name: "Medina Remedies".into(),
            supplier_item_codes: BTreeMap::from([(1, "AMX-500".into())]),
        };
        let s = supplier(vec![
            contact(
                "Orders Desk",
                Some("+254 700 000 001"),
                Some("orders@example.test"),
            ),
            contact("Nobody", None, None),
            contact("Jane & Co", None, Some("jane@example.test")),
            contact("Sam", Some("0711 222 333"), None),
        ]);
        let doc = assemble(o, &s, facts, &names, "Main warehouse".into(), None, None);
        assert_eq!(doc.number, "PO-00012");
        assert_eq!(doc.total.map(|t| format!("{t:.2}")), Some("3851.50".into()));
        assert_eq!(doc.unpriced_lines, 1);
        assert_eq!(
            doc.lines[0].line_total.map(|t| format!("{t:.2}")),
            Some("3751.50".into())
        );
        assert_eq!(doc.lines[1].line_total, None);
        assert_eq!(doc.lines[0].supplier_item_code.as_deref(), Some("AMX-500"));
        assert_eq!(doc.lines[0].sku_label, "Synthamox 500 mg capsule");
        assert_eq!(doc.lines[2].supplier_item_code, None);
        assert_eq!(doc.approved_by_name.as_deref(), Some("Head Main"));
        assert_eq!(doc.deliver_to, "Main warehouse");
        assert_eq!(doc.supplier_phone.as_deref(), Some("+254 700 000 001"));
        assert_eq!(doc.supplier_email.as_deref(), Some("orders@example.test"));
        let names: Vec<&str> = doc.recipients.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Orders Desk", "Jane & Co", "Sam"]);
        assert_eq!(
            doc.recipients[0].whatsapp_link.as_deref(),
            Some(
                "https://wa.me/254700000001?text=Dear%20Orders%20Desk%2C%20please%20find%20\
                 purchase%20order%20PO-00012%20from%20Medina%20Remedies.%20Expected%20\
                 delivery%202026-12-31.%20The%20PDF%20follows."
            )
        );
        assert_eq!(doc.recipients[1].whatsapp_link, None);
        assert!(
            doc.recipients[2]
                .whatsapp_link
                .as_deref()
                .is_some_and(|l| l.starts_with("https://wa.me/254711222333?text=Dear%20Sam%2C"))
        );
    }

    #[test]
    fn no_price_means_no_total_and_no_date_means_as_agreed() {
        let mut o = order(
            PurchaseOrderStatus::Issued,
            vec![line(1, SkuId::new(), 1, None)],
        );
        o.expected_on = None;
        let doc = assemble(
            o,
            &supplier(vec![]),
            OrderDocumentFacts::default(),
            &Names::default(),
            "Main warehouse".into(),
            None,
            None,
        );
        assert_eq!(doc.total, None);
        assert!(doc.recipients.is_empty());
        assert!(doc.message.contains("Expected delivery as agreed."));
    }
}
