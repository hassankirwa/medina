//! Customers (plan `sales-customers`, phase 1): who Medina sells to, the people to call there
//! and where their orders go. Pure rules only; the migration `customers` holds the same checks.
//!
//! A customer's status says whether new orders may be confirmed: `on_hold` keeps drafts but
//! stops confirmation, `blocked` stops new orders. Every status change carries a reason.
//! Holding and releasing needs `customers.hold` at the home branch; blocking and unblocking
//! needs `customers.block`.

use serde::{Deserialize, Serialize};
use time::Date;

use crate::catalogue::catalogue_enum;
use crate::identity::Permission;
use crate::shared::ids::CustomerContactId;

/// Why customer input was refused. `field` is relative to the customer (`kra_pin`), a contact
/// (`phone`) or an address (`label`); the application adds the position.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct CustomerError {
    pub field: &'static str,
    pub message: &'static str,
}

fn invalid(field: &'static str, message: &'static str) -> CustomerError {
    CustomerError { field, message }
}

/// Most contacts and most delivery addresses on one customer. A pharmacy chain or hospital
/// can have many people to call (plan `customer-hub`, H1), so contacts go to 200.
pub const MAX_CONTACTS: usize = 200;
pub const MAX_ADDRESSES: usize = 20;

/// How many days before a licence expires the customer page warns (Q2 of `customer-hub`).
pub const LICENCE_WARNING_DAYS: i64 = 30;

catalogue_enum!(
    /// What kind of business the customer is. `retail_outlet`: a shop without a pharmacy
    /// licence, which buys general sale products only (BD-58).
    CustomerType, "customer_type" {
        Pharmacy => "pharmacy",
        Clinic => "clinic",
        Hospital => "hospital",
        WalkIn => "walk_in",
        RetailOutlet => "retail_outlet",
    }
);

catalogue_enum!(
    /// How the customer's documents look (BD-58): `plain` ones carry no Medina name, logo,
    /// address or contacts.
    DocumentStyle, "document_style" {
        Branded => "branded",
        Plain => "plain",
    }
);

catalogue_enum!(
    /// How long the customer has to pay.
    PaymentTerms, "payment_terms" {
        Cash => "cash",
        Days7 => "days7",
        Days14 => "days14",
        Days30 => "days30",
        Days60 => "days60",
    }
);

catalogue_enum!(
    /// Whether new orders can be confirmed for the customer.
    CustomerStatus, "status" {
        Active => "active",
        OnHold => "on_hold",
        Blocked => "blocked",
    }
);

catalogue_enum!(
    /// Who set the customer's current status: a person, or the finance credit rules (plan
    /// `finance` phase 8, rule 2). The rules release only the holds they placed.
    StatusSource, "status_source" {
        Person => "person",
        CreditRule => "credit_rule",
    }
);

catalogue_enum!(
    /// What a contact is called about. Each purpose has at most one primary contact.
    ContactPurpose, "purpose" {
        Orders => "orders",
        Accounts => "accounts",
        Deliveries => "deliveries",
        Owner => "owner",
    }
);

catalogue_enum!(
    /// A day a delivery route runs.
    Weekday, "delivery_days" {
        Mon => "mon",
        Tue => "tue",
        Wed => "wed",
        Thu => "thu",
        Fri => "fri",
        Sat => "sat",
        Sun => "sun",
    }
);

/// Trimmed text of `1..=max` characters.
fn text(
    field: &'static str,
    raw: &str,
    max: usize,
    message: &'static str,
) -> Result<String, CustomerError> {
    let value = raw.trim();
    if value.is_empty() || value.chars().count() > max {
        return Err(invalid(field, message));
    }
    Ok(value.to_owned())
}

/// Optional text: blank is absent.
fn optional(
    field: &'static str,
    raw: Option<&str>,
    max: usize,
    message: &'static str,
) -> Result<Option<String>, CustomerError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(value) => text(field, value, max, message).map(Some),
    }
}

/// A KRA PIN: a letter, 9 digits and a letter (`P051234567X`), upper-cased. Blank is absent.
pub fn kra_pin(raw: Option<&str>) -> Result<Option<String>, CustomerError> {
    let Some(pin) = raw.map(str::trim).filter(|p| !p.is_empty()) else {
        return Ok(None);
    };
    let pin = pin.to_ascii_uppercase();
    let bytes = pin.as_bytes();
    let ok = bytes.len() == 11
        && bytes[0].is_ascii_uppercase()
        && bytes[1..10].iter().all(u8::is_ascii_digit)
        && bytes[10].is_ascii_uppercase();
    if ok {
        Ok(Some(pin))
    } else {
        Err(invalid(
            "kra_pin",
            "a KRA PIN is 11 characters: a letter, 9 digits, a letter",
        ))
    }
}

/// The pharmacy board licence number as written on the licence (1-50 characters).
pub fn ppb_licence(raw: Option<&str>) -> Result<Option<String>, CustomerError> {
    optional("ppb_licence", raw, 50, "must be 1-50 characters")
}

/// Free notes about the customer (1-2000 characters).
pub fn notes(raw: Option<&str>) -> Result<Option<String>, CustomerError> {
    optional("notes", raw, 2000, "must be 1-2000 characters")
}

/// The customer's code in the system Medina is leaving (1-50 characters), kept so a later
/// import of the same list matches the same customer.
pub fn legacy_code(raw: Option<&str>) -> Result<Option<String>, CustomerError> {
    optional("legacy_code", raw, 50, "must be 1-50 characters")
}

/// A Kenyan phone number in E.164 form (`+254712345678`): accepts `+254…`, `254…`, `07…`,
/// `01…` and the 9 digits alone, with spaces, dashes, dots and brackets ignored.
pub fn normalize_phone(raw: &str) -> Result<String, CustomerError> {
    let refused = || {
        invalid(
            "phone",
            "must be a Kenyan phone number: +254 7XX XXX XXX or 07XX XXX XXX",
        )
    };
    let trimmed = raw.trim();
    let plus = trimmed.starts_with('+');
    let rest = if plus { &trimmed[1..] } else { trimmed };
    if !rest
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '.' | '(' | ')'))
    {
        return Err(refused());
    }
    let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
    let national = match (plus, digits.len()) {
        (true, 12) | (false, 12) if digits.starts_with("254") => &digits[3..],
        (false, 10) if digits.starts_with('0') => &digits[1..],
        (false, 9) => digits.as_str(),
        _ => return Err(refused()),
    };
    if national.starts_with('0') {
        return Err(refused());
    }
    Ok(format!("+254{national}"))
}

/// Digits a typed search may hold of a phone number, in the national form the stored
/// numbers end with: "0712 345" → "712345". `None` under 4 digits (too short to mean a
/// phone) or when the text holds letters.
pub fn phone_search(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('+');
    if trimmed.is_empty()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '.' | '(' | ')'))
    {
        return None;
    }
    let digits: String = trimmed.chars().filter(char::is_ascii_digit).collect();
    let national = digits
        .strip_prefix("254")
        .or_else(|| digits.strip_prefix('0'))
        .unwrap_or(&digits);
    (national.len() >= 4).then(|| national.to_owned())
}

/// Words that do not tell two businesses apart ("Coast Care Pharmacy Ltd" is "Coast Care
/// Pharmacy").
const LEGAL_WORDS: &[&str] = &[
    "the", "ltd", "limited", "co", "company", "plc", "llc", "inc",
];

/// The form of a name two customers are compared on for a possible duplicate: lower case,
/// letters and digits only, legal words dropped. Exact comparison only: nothing fuzzy.
pub fn name_key(name: &str) -> String {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !LEGAL_WORDS.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A person to call at a customer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    /// Set once stored; kept while the contact is edited one at a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<CustomerContactId>,
    pub name: String,
    pub purpose: ContactPurpose,
    /// As typed.
    pub phone: Option<String>,
    /// E.164, for duplicate checks and search.
    pub phone_normalized: Option<String>,
    pub email: Option<String>,
    pub is_primary: bool,
    /// Customer statements go to this contact (by email or WhatsApp, with finance).
    #[serde(default)]
    pub receives_statements: bool,
    /// Invoices go to this contact.
    #[serde(default)]
    pub receives_invoices: bool,
}

impl Contact {
    pub fn parse(
        name: &str,
        purpose: ContactPurpose,
        phone: Option<&str>,
        email: Option<&str>,
        is_primary: bool,
    ) -> Result<Self, CustomerError> {
        let name = text("name", name, 200, "must be 1-200 characters")?;
        let phone = optional("phone", phone, 31, "must be a phone number")?;
        let phone_normalized = phone.as_deref().map(normalize_phone).transpose()?;
        let email = optional("email", email, 254, "must be an email address")?;
        if let Some(e) = &email {
            let ok = match e.split_once('@') {
                Some((local, domain)) => {
                    !local.is_empty()
                        && !domain.contains('@')
                        && domain.contains('.')
                        && !domain.starts_with('.')
                        && !domain.ends_with('.')
                        && !e.chars().any(char::is_whitespace)
                }
                None => false,
            };
            if !ok {
                return Err(invalid("email", "must be an email address"));
            }
        }
        Ok(Self {
            id: None,
            name,
            purpose,
            phone,
            phone_normalized,
            email,
            is_primary,
            receives_statements: false,
            receives_invoices: false,
        })
    }

    /// Who receives statements and invoices.
    #[must_use]
    pub fn with_documents(mut self, statements: bool, invoices: bool) -> Self {
        self.receives_statements = statements;
        self.receives_invoices = invoices;
        self
    }
}

/// Largest document kept with a customer.
pub const MAX_DOCUMENT_BYTES: usize = 10 * 1024 * 1024;

catalogue_enum!(
    /// What a document kept with a customer is.
    DocumentKind, "kind" {
        Licence => "licence",
        AgreementScan => "agreement_scan",
        Other => "other",
    }
);

/// The type of a document's bytes, read from its first bytes (never from the name or the
/// browser's word): PDF, JPEG or PNG; anything else is refused.
pub fn document_content_type(bytes: &[u8]) -> Result<&'static str, CustomerError> {
    if bytes.is_empty() {
        return Err(invalid("file", "the file is empty"));
    }
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(invalid("file", "the file is over 10 MiB"));
    }
    if bytes.starts_with(b"%PDF-") {
        Ok("application/pdf")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Ok("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Ok("image/png")
    } else {
        Err(invalid("file", "must be a PDF, JPEG or PNG file"))
    }
}

/// A document's file name without any folder, 1-200 characters, no control characters.
pub fn document_file_name(raw: &str) -> Result<String, CustomerError> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let name = text("file_name", base, 200, "must be 1-200 characters")?;
    if name.chars().any(char::is_control) || name == "." || name == ".." {
        return Err(invalid("file_name", "must be a plain file name"));
    }
    Ok(name)
}

/// A note on a document (1-500 characters). Blank is absent.
pub fn document_note(raw: Option<&str>) -> Result<Option<String>, CustomerError> {
    optional("note", raw, 500, "must be 1-500 characters")
}

/// Where a customer's pharmacy board licence stands on a day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LicenceStatus {
    /// No expiry date recorded.
    None,
    Ok,
    /// Expires within [`LICENCE_WARNING_DAYS`] days (the expiry day included).
    Expiring,
    /// Expired before `today`: confirmation is blocked unless overridden.
    Expired,
}

impl LicenceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Ok => "ok",
            Self::Expiring => "expiring",
            Self::Expired => "expired",
        }
    }
}

/// A licence is valid through its expiry day.
pub fn licence_status(expires_on: Option<Date>, today: Date) -> LicenceStatus {
    let Some(expires) = expires_on else {
        return LicenceStatus::None;
    };
    let days_left = (expires - today).whole_days();
    if days_left < 0 {
        LicenceStatus::Expired
    } else if days_left <= LICENCE_WARNING_DAYS {
        LicenceStatus::Expiring
    } else {
        LicenceStatus::Ok
    }
}

/// Why a head of branch let an order go to a customer whose licence has expired (Q2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenceOverride {
    pub reason: String,
}

impl LicenceOverride {
    /// 1-500 characters after trimming.
    pub fn parse(reason: &str) -> Result<Self, CustomerError> {
        text("reason", reason, 500, "must be 1-500 characters").map(|reason| Self { reason })
    }
}

/// Whether an expired licence stops a sale being confirmed on `today`: only after expiry, and
/// never with an override. Orders enforce it once they exist.
pub fn licence_blocks_sale(
    expires_on: Option<Date>,
    today: Date,
    override_reason: Option<&LicenceOverride>,
) -> bool {
    licence_status(expires_on, today) == LicenceStatus::Expired && override_reason.is_none()
}

/// At most one primary contact per purpose: the index of the first extra one, if any.
pub fn second_primary(contacts: &[Contact]) -> Option<usize> {
    let mut seen = Vec::new();
    contacts.iter().position(|c| {
        if !c.is_primary {
            return false;
        }
        if seen.contains(&c.purpose) {
            return true;
        }
        seen.push(c.purpose);
        false
    })
}

/// A place orders are delivered to. The route is checked by the store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddressLines {
    pub label: String,
    pub address: String,
    pub town: Option<String>,
    /// In week order, each day once.
    pub delivery_days: Vec<Weekday>,
}

impl AddressLines {
    pub fn parse(
        label: &str,
        address: &str,
        town: Option<&str>,
        delivery_days: &[Weekday],
    ) -> Result<Self, CustomerError> {
        let mut days = delivery_days.to_vec();
        days.sort();
        days.dedup();
        Ok(Self {
            label: text("label", label, 100, "must be 1-100 characters")?,
            address: text("address", address, 300, "must be 1-300 characters")?,
            town: optional("town", town, 100, "must be 1-100 characters")?,
            delivery_days: days,
        })
    }
}

/// Exactly one default among `count` addresses flagged by `defaults` (positions): the one
/// flagged, or the first when none is. `Err` when several are flagged.
pub fn default_address(count: usize, defaults: &[usize]) -> Result<Option<usize>, CustomerError> {
    match (count, defaults) {
        (0, _) => Ok(None),
        (_, []) => Ok(Some(0)),
        (_, [one]) => Ok(Some(*one)),
        _ => Err(invalid("is_default", "only one address can be the default")),
    }
}

/// A walk-in account serves every branch and has no home branch; every other customer has
/// one.
pub fn home_branch_required(
    customer_type: CustomerType,
    has_home: bool,
) -> Result<(), CustomerError> {
    match (customer_type, has_home) {
        (CustomerType::WalkIn, _) | (_, true) => Ok(()),
        (_, false) => Err(invalid(
            "home_branch_id",
            "choose the customer's home branch",
        )),
    }
}

/// A status change: to another status, with a reason (1-500 characters). Returns the
/// trimmed reason and the permission it needs.
pub fn status_change(
    from: CustomerStatus,
    to: CustomerStatus,
    reason: &str,
) -> Result<(String, Permission), CustomerError> {
    if from == to {
        return Err(invalid("status", "the customer already has this status"));
    }
    let reason = text("reason", reason, 500, "say why (1-500 characters)")?;
    let permission = if from == CustomerStatus::Blocked || to == CustomerStatus::Blocked {
        Permission::CustomersBlock
    } else {
        Permission::CustomersHold
    };
    Ok((reason, permission))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Month;

    fn on(m: Month, d: u8) -> Date {
        Date::from_calendar_date(2026, m, d).unwrap()
    }

    #[test]
    fn licence_warns_thirty_days_ahead_and_blocks_after_expiry() {
        let today = on(Month::December, 8);
        assert_eq!(licence_status(None, today), LicenceStatus::None);
        assert_eq!(
            licence_status(Some(on(Month::December, 31)), today),
            LicenceStatus::Expiring
        );
        // 30 days ahead still warns; 31 does not.
        let thirty = today + time::Duration::days(30);
        assert_eq!(licence_status(Some(thirty), today), LicenceStatus::Expiring);
        let later = today + time::Duration::days(31);
        assert_eq!(licence_status(Some(later), today), LicenceStatus::Ok);
        // Valid through the expiry day.
        assert_eq!(licence_status(Some(today), today), LicenceStatus::Expiring);
        assert_eq!(
            licence_status(Some(on(Month::December, 7)), today),
            LicenceStatus::Expired
        );

        let expired = Some(on(Month::December, 7));
        assert!(licence_blocks_sale(expired, today, None));
        let reason = LicenceOverride::parse(" Renewal receipt seen ").unwrap();
        assert_eq!(reason.reason, "Renewal receipt seen");
        assert!(!licence_blocks_sale(expired, today, Some(&reason)));
        assert!(!licence_blocks_sale(Some(today), today, None));
        assert!(!licence_blocks_sale(None, today, None));
        assert!(LicenceOverride::parse("   ").is_err());
    }

    #[test]
    fn documents_are_pdf_jpeg_or_png_by_their_bytes() {
        assert_eq!(
            document_content_type(b"%PDF-1.7 ..."),
            Ok("application/pdf")
        );
        assert_eq!(
            document_content_type(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Ok("image/jpeg")
        );
        assert_eq!(
            document_content_type(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]),
            Ok("image/png")
        );
        assert!(document_content_type(b"").is_err());
        assert!(document_content_type(b"MZ\x90\x00").is_err());
        assert!(document_content_type(b"<html>%PDF-").is_err());
        let big = vec![b'%'; MAX_DOCUMENT_BYTES + 1];
        assert!(document_content_type(&big).is_err());
        assert_eq!(
            document_file_name("C:\\scans\\licence 2027.pdf"),
            Ok("licence 2027.pdf".into())
        );
        assert_eq!(document_file_name("../../etc/x.png"), Ok("x.png".into()));
        assert!(document_file_name("   ").is_err());
        assert!(document_file_name("a\nb.pdf").is_err());
        assert!(document_file_name("dir/..").is_err());
        assert_eq!(document_note(Some("  ")), Ok(None));
    }

    #[test]
    fn contacts_default_to_no_documents_and_can_be_flagged() {
        let c = Contact::parse("Amina", ContactPurpose::Accounts, None, None, true).unwrap();
        assert!(!c.receives_statements && !c.receives_invoices && c.id.is_none());
        let c = c.with_documents(true, false);
        assert!(c.receives_statements && !c.receives_invoices);
        assert_eq!(MAX_CONTACTS, 200);
    }

    #[test]
    fn kra_pins_are_a_letter_nine_digits_and_a_letter() {
        assert_eq!(
            kra_pin(Some(" p051234567x ")),
            Ok(Some("P051234567X".into()))
        );
        assert_eq!(kra_pin(None), Ok(None));
        assert_eq!(kra_pin(Some("  ")), Ok(None));
        for bad in [
            "P05123456",
            "P0512345678",
            "105123456X1",
            "P05123456XX",
            "PO51234567X",
        ] {
            assert!(kra_pin(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn phones_become_e164() {
        for raw in [
            "+254 712 345 678",
            "254712345678",
            "0712-345-678",
            "(0712) 345.678",
            "712345678",
        ] {
            assert_eq!(normalize_phone(raw), Ok("+254712345678".into()), "{raw}");
        }
        assert_eq!(normalize_phone("0110 123 456"), Ok("+254110123456".into()));
        for bad in [
            "",
            "07123",
            "+1 202 555 0100",
            "0712a45678",
            "+254 012 345 678",
            "00712345678",
        ] {
            assert!(normalize_phone(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_typed_search_finds_phones_in_any_form() {
        assert_eq!(phone_search("0712 345"), Some("712345".into()));
        assert_eq!(phone_search("+254712"), None);
        assert_eq!(phone_search("+2547123"), Some("7123".into()));
        assert_eq!(phone_search("Coast"), None);
        assert_eq!(phone_search("071"), None);
    }

    #[test]
    fn names_compare_without_legal_words_or_punctuation() {
        assert_eq!(name_key("Coast Care Pharmacy Ltd."), "coast care pharmacy");
        assert_eq!(name_key("The COAST-CARE  pharmacy"), "coast care pharmacy");
        assert_ne!(
            name_key("Coast Care Chemists"),
            name_key("Coast Care Pharmacy")
        );
    }

    #[test]
    fn contacts_keep_what_was_typed_with_the_number_normalized() {
        let c = Contact::parse(
            " Amina Hassan ",
            ContactPurpose::Orders,
            Some("0712 345 678"),
            Some(" amina@example.test "),
            true,
        )
        .expect("contact");
        assert_eq!(c.name, "Amina Hassan");
        assert_eq!(c.phone.as_deref(), Some("0712 345 678"));
        assert_eq!(c.phone_normalized.as_deref(), Some("+254712345678"));
        assert_eq!(c.email.as_deref(), Some("amina@example.test"));
        let field = |r: Result<Contact, CustomerError>| r.unwrap_err().field;
        assert_eq!(
            field(Contact::parse(
                " ",
                ContactPurpose::Orders,
                None,
                None,
                false
            )),
            "name"
        );
        assert_eq!(
            field(Contact::parse(
                "A",
                ContactPurpose::Orders,
                Some("12"),
                None,
                false
            )),
            "phone"
        );
        assert_eq!(
            field(Contact::parse(
                "A",
                ContactPurpose::Orders,
                None,
                Some("a@b"),
                false
            )),
            "email"
        );
    }

    #[test]
    fn one_primary_per_purpose_and_one_default_address() {
        let c = |purpose, primary| Contact::parse("A", purpose, None, None, primary).unwrap();
        let ok = [
            c(ContactPurpose::Orders, true),
            c(ContactPurpose::Accounts, true),
            c(ContactPurpose::Orders, false),
        ];
        assert_eq!(second_primary(&ok), None);
        let two = [
            c(ContactPurpose::Orders, true),
            c(ContactPurpose::Orders, true),
        ];
        assert_eq!(second_primary(&two), Some(1));
        assert_eq!(default_address(0, &[]), Ok(None));
        assert_eq!(default_address(2, &[]), Ok(Some(0)));
        assert_eq!(default_address(2, &[1]), Ok(Some(1)));
        assert!(default_address(2, &[0, 1]).is_err());
    }

    #[test]
    fn addresses_order_their_days() {
        let a = AddressLines::parse(
            "Main shop",
            "Links Road, Nyali",
            Some("Mombasa"),
            &[Weekday::Fri, Weekday::Tue, Weekday::Fri],
        )
        .expect("address");
        assert_eq!(a.delivery_days, [Weekday::Tue, Weekday::Fri]);
        assert_eq!(
            AddressLines::parse(" ", "x", None, &[]).unwrap_err().field,
            "label"
        );
    }

    #[test]
    fn only_walk_in_accounts_have_no_home_branch() {
        assert!(home_branch_required(CustomerType::WalkIn, false).is_ok());
        assert!(home_branch_required(CustomerType::Pharmacy, true).is_ok());
        assert_eq!(
            home_branch_required(CustomerType::Clinic, false)
                .unwrap_err()
                .field,
            "home_branch_id"
        );
    }

    #[test]
    fn status_changes_need_a_reason_and_the_right_permission() {
        use CustomerStatus::*;
        assert_eq!(
            status_change(Active, OnHold, " Overdue 41 days "),
            Ok(("Overdue 41 days".into(), Permission::CustomersHold))
        );
        assert_eq!(
            status_change(OnHold, Active, "Paid").map(|r| r.1),
            Ok(Permission::CustomersHold)
        );
        assert_eq!(
            status_change(OnHold, Blocked, "Collections").map(|r| r.1),
            Ok(Permission::CustomersBlock)
        );
        assert_eq!(
            status_change(Blocked, Active, "Settled").map(|r| r.1),
            Ok(Permission::CustomersBlock)
        );
        assert_eq!(
            status_change(Active, Active, "x").unwrap_err().field,
            "status"
        );
        assert_eq!(
            status_change(Active, OnHold, "  ").unwrap_err().field,
            "reason"
        );
    }
}
