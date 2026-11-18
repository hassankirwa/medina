//! Names, verbatim labels and stock codes.
//!
//! Display text is trimmed; original labels are kept exactly as received; normalized names
//! exist only to compare records and are never shown.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::CatalogueError;

/// Longest catalogue name (ingredient, manufacturer, brand, presentation), in characters.
pub const MAX_NAME_CHARS: usize = 200;
/// Longest verbatim label (supplier or legacy description), in characters.
pub const MAX_LABEL_CHARS: usize = 500;

/// Trimmed display text: 1..=`max` characters, no control characters.
pub fn catalogue_text(
    field: &'static str,
    raw: &str,
    max: usize,
) -> Result<String, CatalogueError> {
    let text = raw.trim();
    let count = text.chars().count();
    if count == 0 || count > max || text.chars().any(char::is_control) {
        return Err(CatalogueError::InvalidText { field, max });
    }
    Ok(text.to_owned())
}

/// Comparison form of a name: lower case, punctuation as spaces, single spaces.
///
/// "Co-Trimoxazole" and "co trimoxazole" compare equal; digits are kept so "Vitamin B1" and
/// "Vitamin B12" stay different. Used for uniqueness and duplicate flags, never for display.
pub fn normalize_name(raw: &str) -> String {
    let mapped: String = raw
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A label kept exactly as received (e.g. "AMOXICLAV 228MG/5ML 70ML [KAMOX]").
///
/// Not trimmed or re-cased: it is evidence of what the source said (PRD §6 provenance).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct OriginalLabel(String);

impl OriginalLabel {
    pub fn parse(raw: &str) -> Result<Self, CatalogueError> {
        let count = raw.chars().count();
        // Control characters would corrupt exports and logs; tabs from spreadsheets are kept.
        if raw.trim().is_empty()
            || count > MAX_LABEL_CHARS
            || raw.chars().any(|c| c.is_control() && c != '\t')
        {
            return Err(CatalogueError::InvalidText {
                field: "original_label",
                max: MAX_LABEL_CHARS,
            });
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for OriginalLabel {
    type Error = CatalogueError;
    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse(&raw)
    }
}

impl From<OriginalLabel> for String {
    fn from(label: OriginalLabel) -> Self {
        label.0
    }
}

/// Human stock code such as `SKU-000123`, generated from a sequence and never reused.
///
/// Independent of the product name so renaming never changes a code staff have written down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StockCode(u64);

impl StockCode {
    const PREFIX: &'static str = "SKU-";
    /// Largest 18-digit number: fits a Postgres bigint and prints in a form `parse` accepts.
    pub const MAX_SEQUENCE: u64 = 999_999_999_999_999_999;

    pub fn from_sequence(n: u64) -> Result<Self, CatalogueError> {
        if n == 0 || n > Self::MAX_SEQUENCE {
            return Err(CatalogueError::Invalid {
                field: "stock_code",
                message: "sequence must be between 1 and 999999999999999999",
            });
        }
        Ok(Self(n))
    }

    /// Accepts `SKU-000123` in any case: at least 6 digits, at most 18 (fits a Postgres bigint).
    pub fn parse(raw: &str) -> Result<Self, CatalogueError> {
        let invalid = CatalogueError::Invalid {
            field: "stock_code",
            message: "must look like SKU-000123",
        };
        let upper = raw.trim().to_ascii_uppercase();
        let digits = upper.strip_prefix(Self::PREFIX).ok_or(invalid.clone())?;
        if digits.len() < 6 || digits.len() > 18 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(invalid);
        }
        let n: u64 = digits.parse().map_err(|_| invalid.clone())?;
        // "SKU-0000123" would be a second spelling of SKU-000123.
        if digits.len() > 6 && digits.starts_with('0') {
            return Err(invalid);
        }
        Self::from_sequence(n).map_err(|_| invalid)
    }

    pub fn sequence(self) -> u64 {
        self.0
    }
}

impl fmt::Display for StockCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{:06}", Self::PREFIX, self.0)
    }
}

impl Serialize for StockCode {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for StockCode {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        StockCode::parse(&raw).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_trimmed_and_bounded() {
        assert_eq!(
            catalogue_text("name", "  Amoxicillin ", 200).unwrap(),
            "Amoxicillin"
        );
        for bad in ["", "   ", "a\u{0}b", "line\nbreak"] {
            assert!(catalogue_text("name", bad, 200).is_err(), "{bad:?}");
        }
        assert!(catalogue_text("name", &"é".repeat(200), 200).is_ok());
        assert!(catalogue_text("name", &"é".repeat(201), 200).is_err());
    }

    #[test]
    fn normalized_names_ignore_case_and_punctuation_only() {
        assert_eq!(normalize_name("Co-Trimoxazole"), "co trimoxazole");
        assert_eq!(normalize_name("  co   trimoxazole "), "co trimoxazole");
        assert_eq!(normalize_name("GLAXO (K) LTD."), "glaxo k ltd");
        assert_ne!(normalize_name("Vitamin B1"), normalize_name("Vitamin B12"));
        assert_ne!(normalize_name("Amoxil 250"), normalize_name("Amoxil 500"));
    }

    #[test]
    fn original_labels_are_kept_verbatim() {
        let raw = " AMOXICLAV 228MG/5ML 70ML [KAMOX]";
        assert_eq!(OriginalLabel::parse(raw).unwrap().as_str(), raw);
        assert!(OriginalLabel::parse("A\tB").is_ok());
        for bad in ["", "   ", "A\nB"] {
            assert!(OriginalLabel::parse(bad).is_err(), "{bad:?}");
        }
        assert!(OriginalLabel::parse(&"x".repeat(MAX_LABEL_CHARS + 1)).is_err());
    }

    #[test]
    fn stock_codes_have_one_spelling() {
        let code = StockCode::from_sequence(123).unwrap();
        assert_eq!(code.to_string(), "SKU-000123");
        assert_eq!(StockCode::parse("sku-000123").unwrap(), code);
        assert_eq!(
            StockCode::from_sequence(1_234_567).unwrap().to_string(),
            "SKU-1234567"
        );
        assert_eq!(
            StockCode::parse("SKU-1234567").unwrap().sequence(),
            1_234_567
        );
        for bad in [
            "",
            "SKU-",
            "SKU-123",
            "SKU-0000123",
            "SKU-000000",
            "ABC-000123",
            "SKU-00012A",
        ] {
            assert!(StockCode::parse(bad).is_err(), "{bad:?}");
        }
        assert!(StockCode::from_sequence(0).is_err());
        // Every code that can be made can be read back.
        let max = StockCode::from_sequence(StockCode::MAX_SEQUENCE).unwrap();
        assert_eq!(StockCode::parse(&max.to_string()).unwrap(), max);
        assert!(StockCode::from_sequence(StockCode::MAX_SEQUENCE + 1).is_err());
    }

    #[test]
    fn stock_codes_serialize_as_text() {
        let code = StockCode::from_sequence(7).unwrap();
        assert_eq!(serde_json::to_string(&code).unwrap(), "\"SKU-000007\"");
        assert_eq!(
            serde_json::from_str::<StockCode>("\"SKU-000007\"").unwrap(),
            code
        );
    }
}
