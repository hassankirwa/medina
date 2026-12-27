//! Procurement rules (increment 7, ADR 0013): suppliers, their contacts and items. Pure
//! rules only; the migration `suppliers` holds the same checks.

use serde::{Deserialize, Serialize};

pub mod order;
pub mod quality;
pub mod receipt;
pub mod receiving_qa;

/// Why procurement input was refused. `field` is relative to the record (`name`) or to a
/// contact (`email`); the application adds the contact's position.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct ProcurementError {
    pub field: &'static str,
    pub message: &'static str,
}

fn invalid(field: &'static str, message: &'static str) -> ProcurementError {
    ProcurementError { field, message }
}

/// Most contacts on one supplier.
pub const MAX_CONTACTS: usize = 20;

/// Trimmed text of `min..=max` characters, or `None` for blank optional input.
fn text(
    field: &'static str,
    raw: &str,
    max: usize,
    message: &'static str,
) -> Result<String, ProcurementError> {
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
) -> Result<Option<String>, ProcurementError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(value) => text(field, value, max, message).map(Some),
    }
}

/// Days the supplier gives to pay: 0 (cash) to 365.
pub fn payment_terms(days: Option<i32>) -> Result<Option<i32>, ProcurementError> {
    match days {
        Some(d) if !(0..=365).contains(&d) => {
            Err(invalid("payment_terms_days", "must be 0-365 days"))
        }
        other => Ok(other),
    }
}

/// Why a supplier is blocked: required when blocking, 1-500 characters.
pub fn block_reason(
    blocked: bool,
    reason: Option<&str>,
) -> Result<Option<String>, ProcurementError> {
    let reason = optional("blocked_reason", reason, 500, "must be 1-500 characters")?;
    match (blocked, reason) {
        (true, None) => Err(invalid("blocked_reason", "say why the supplier is blocked")),
        (false, Some(_)) => Err(invalid(
            "blocked_reason",
            "is given only when the supplier is blocked",
        )),
        (_, reason) => Ok(reason),
    }
}

/// The supplier's own code for an item, as on their invoices: 1-50 characters.
pub fn supplier_item_code(raw: Option<&str>) -> Result<Option<String>, ProcurementError> {
    optional("supplier_item_code", raw, 50, "must be 1-50 characters")
}

/// A person to call at a supplier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub name: String,
    pub role: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
}

impl Contact {
    pub fn parse(
        name: &str,
        role: Option<&str>,
        phone: Option<&str>,
        email: Option<&str>,
    ) -> Result<Self, ProcurementError> {
        let name = text("name", name, 200, "must be 1-200 characters")?;
        let role = optional("role", role, 100, "must be 1-100 characters")?;
        let phone = optional("phone", phone, 31, "must be a phone number")?;
        if let Some(p) = &phone {
            let digits = p.trim_start_matches('+');
            let ok = digits.starts_with(|c: char| c.is_ascii_digit())
                && digits.len() >= 4
                && digits
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '(' | ')' | '-'));
            if !ok {
                return Err(invalid(
                    "phone",
                    "must be a phone number: digits, spaces, ( ) - and a leading +",
                ));
            }
        }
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
            role,
            phone,
            email,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contacts_keep_what_was_typed_and_refuse_what_cannot_be_used() {
        let c = Contact::parse(
            " Synthetic Sales Desk ",
            Some(" orders "),
            Some("+254 (0)700-000 000"),
            Some(" desk@example.test "),
        )
        .expect("contact");
        assert_eq!(
            c,
            Contact {
                name: "Synthetic Sales Desk".into(),
                role: Some("orders".into()),
                phone: Some("+254 (0)700-000 000".into()),
                email: Some("desk@example.test".into()),
            }
        );
        let blank = Contact::parse("Desk", Some(" "), Some(""), None).expect("blank optional");
        assert_eq!((blank.role, blank.phone, blank.email), (None, None, None));
        let field = |r: Result<Contact, ProcurementError>| r.unwrap_err().field;
        assert_eq!(field(Contact::parse(" ", None, None, None)), "name");
        for phone in ["phone", "07a", "+", "12", "+(254) 700"] {
            assert_eq!(field(Contact::parse("D", None, Some(phone), None)), "phone");
        }
        for email in [
            "desk",
            "@example.test",
            "desk@test",
            "a@b@c.d",
            "a b@c.d",
            "a@.c",
        ] {
            assert_eq!(field(Contact::parse("D", None, None, Some(email))), "email");
        }
        assert_eq!(
            field(Contact::parse("D", Some(&"r".repeat(101)), None, None)),
            "role"
        );
    }

    #[test]
    fn a_block_needs_a_reason_and_terms_are_bounded() {
        assert_eq!(
            block_reason(true, Some(" Late twice ")),
            Ok(Some("Late twice".into()))
        );
        assert_eq!(block_reason(false, None), Ok(None));
        assert_eq!(block_reason(false, Some(" ")), Ok(None));
        assert!(block_reason(true, None).is_err());
        assert!(block_reason(true, Some("  ")).is_err());
        assert!(block_reason(false, Some("why")).is_err());
        assert_eq!(payment_terms(Some(0)), Ok(Some(0)));
        assert_eq!(payment_terms(Some(365)), Ok(Some(365)));
        assert_eq!(payment_terms(None), Ok(None));
        assert!(payment_terms(Some(-1)).is_err());
        assert!(payment_terms(Some(366)).is_err());
        assert_eq!(supplier_item_code(Some(" AB-1 ")), Ok(Some("AB-1".into())));
        assert!(supplier_item_code(Some(&"x".repeat(51))).is_err());
    }
}
