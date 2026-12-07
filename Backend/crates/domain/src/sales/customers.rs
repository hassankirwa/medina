//! Customers (plan `sales-customers`, phase 1): who Medina sells to, the people to call there
//! and where their orders go. Pure rules only; the migration `customers` holds the same checks.
//!
//! A customer's status says whether new orders may be confirmed: `on_hold` keeps drafts but
//! stops confirmation, `blocked` stops new orders. Every status change carries a reason.
//! Holding and releasing needs `customers.hold` at the home branch; blocking and unblocking
//! needs `customers.block`.

use serde::{Deserialize, Serialize};

use crate::catalogue::catalogue_enum;
use crate::identity::Permission;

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

/// Most contacts and most delivery addresses on one customer.
pub const MAX_CONTACTS: usize = 20;
pub const MAX_ADDRESSES: usize = 20;

catalogue_enum!(
    /// What kind of business the customer is.
    CustomerType, "customer_type" {
        Pharmacy => "pharmacy",
        Clinic => "clinic",
        Hospital => "hospital",
        WalkIn => "walk_in",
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
    pub name: String,
    pub purpose: ContactPurpose,
    /// As typed.
    pub phone: Option<String>,
    /// E.164, for duplicate checks and search.
    pub phone_normalized: Option<String>,
    pub email: Option<String>,
    pub is_primary: bool,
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
            name,
            purpose,
            phone,
            phone_normalized,
            email,
            is_primary,
        })
    }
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
