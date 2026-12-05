//! A product's profile (products module phase 1, BD-41): what screens show and filter by
//! that is not identity. Category, schedule, PPB registration number, storage instructions
//! and cold chain. Editable after approval (ADR 0009 §3 keeps identity frozen, not this).

use super::CatalogueError;
use super::catalogue_enum;
use super::naming::catalogue_text;

catalogue_enum!(
    /// Over the counter or prescription only. Further classes wait for BD-34.
    Schedule, "schedule" {
        Otc => "otc",
        Rx => "rx",
    }
);

/// Longest category name.
pub const MAX_CATEGORY_CHARS: usize = 100;
/// Longest PPB registration number.
pub const MAX_PPB_CHARS: usize = 50;
/// Longest storage instruction.
pub const MAX_STORAGE_CHARS: usize = 500;

/// A category name as people read it: trimmed, runs of spaces as one. Two names that differ
/// only in case are the same category (the database compares them in lower case).
pub fn category_name(raw: &str) -> Result<String, CatalogueError> {
    let text = catalogue_text("name", raw, MAX_CATEGORY_CHARS)?;
    Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// An optional text field: absent or blank means not set.
pub fn optional_text(
    field: &'static str,
    raw: Option<&str>,
    max: usize,
) -> Result<Option<String>, CatalogueError> {
    match raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(None),
        Some(text) => catalogue_text(field, text, max).map(Some),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_names_are_trimmed_with_single_spaces() {
        assert_eq!(
            category_name("  Anti   infectives ").unwrap(),
            "Anti infectives"
        );
        assert!(category_name("   ").is_err());
        assert!(category_name(&"x".repeat(101)).is_err());
        assert!(category_name("Bad\u{7}name").is_err());
    }

    #[test]
    fn blank_optional_text_is_not_set() {
        assert_eq!(optional_text("storage", Some("  "), 10), Ok(None));
        assert_eq!(optional_text("storage", None, 10), Ok(None));
        assert_eq!(
            optional_text("storage", Some(" Below 25°C "), 20),
            Ok(Some("Below 25°C".into()))
        );
        assert!(optional_text("storage", Some("x".repeat(11).as_str()), 10).is_err());
    }

    #[test]
    fn schedules_round_trip() {
        for s in Schedule::ALL {
            assert_eq!(s.as_str().parse::<Schedule>(), Ok(*s));
        }
        assert!("pharmacy".parse::<Schedule>().is_err());
    }
}
