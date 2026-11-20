//! Exact decimal amounts such as strengths (500 mg, 250 mg / 5 mL) and pack contents.
//!
//! Values are parsed from text and printed as text, never passed through a float, so no
//! binary rounding can creep in (PRD §6, AGENTS.md). Bounds match `numeric(18, 6)` columns.

use std::fmt;

pub use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Most decimal places kept after removing trailing zeros.
pub const MAX_SCALE: u32 = 6;
/// Most digits before the decimal point (18 total − 6 decimal places).
pub const MAX_INTEGER_DIGITS: usize = 12;
/// Longer input is rejected before parsing; leading zeros cannot be used to grow work.
const MAX_INPUT_LEN: usize = 32;

/// Why a value is not an acceptable amount. Carries the input field for error responses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AmountError {
    #[error("{field} must be a plain decimal number such as \"500\" or \"0.25\"")]
    Malformed { field: &'static str },
    #[error("{field} must be greater than zero")]
    NotPositive { field: &'static str },
    #[error("{field} allows at most {MAX_SCALE} decimal places")]
    TooPrecise { field: &'static str },
    #[error("{field} allows at most {MAX_INTEGER_DIGITS} digits before the decimal point")]
    TooLarge { field: &'static str },
}

impl AmountError {
    pub fn field(&self) -> &'static str {
        match self {
            AmountError::Malformed { field }
            | AmountError::NotPositive { field }
            | AmountError::TooPrecise { field }
            | AmountError::TooLarge { field } => field,
        }
    }
}

/// A positive exact amount with at most [`MAX_SCALE`] decimal places.
///
/// Stored normalized, so `"500.0"` and `"500"` are the same amount (equal, same hash, same
/// text). Out-of-range values are refused, never rounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PositiveAmount(Decimal);

impl PositiveAmount {
    /// Parses plain decimal text: digits with an optional fractional part. Signs, exponents,
    /// separators and bare points (`.5`, `5.`) are refused so input means exactly one thing.
    pub fn parse(field: &'static str, raw: &str) -> Result<Self, AmountError> {
        let text = raw.trim();
        if text.is_empty() || text.len() > MAX_INPUT_LEN {
            return Err(AmountError::Malformed { field });
        }
        if let Some(rest) = text.strip_prefix('-')
            && is_plain_decimal(rest)
        {
            return Err(AmountError::NotPositive { field });
        }
        if !is_plain_decimal(text) {
            return Err(AmountError::Malformed { field });
        }

        let (integer, fraction) = text.split_once('.').unwrap_or((text, ""));
        if integer.trim_start_matches('0').len() > MAX_INTEGER_DIGITS {
            return Err(AmountError::TooLarge { field });
        }
        // Trailing zeros add no precision: 1.5000000 is 1.5.
        let fraction = fraction.trim_end_matches('0');
        if fraction.len() > MAX_SCALE as usize {
            return Err(AmountError::TooPrecise { field });
        }

        // Parse without the trailing zeros so a long run of them (beyond rust_decimal's
        // 28-digit scale) is not misreported as malformed.
        let exact = if fraction.is_empty() {
            integer.to_owned()
        } else {
            format!("{integer}.{fraction}")
        };
        let value =
            Decimal::from_str_exact(&exact).map_err(|_| AmountError::Malformed { field })?;
        Self::from_decimal(field, value)
    }

    /// Checks a decimal read from storage or computed elsewhere against the same bounds.
    pub fn from_decimal(field: &'static str, value: Decimal) -> Result<Self, AmountError> {
        let value = value.normalize();
        if value.is_sign_negative() || value.is_zero() {
            return Err(AmountError::NotPositive { field });
        }
        if value.scale() > MAX_SCALE {
            return Err(AmountError::TooPrecise { field });
        }
        if value.trunc().to_string().len() > MAX_INTEGER_DIGITS {
            return Err(AmountError::TooLarge { field });
        }
        Ok(Self(value))
    }

    pub fn value(&self) -> Decimal {
        self.0
    }
}

fn is_plain_decimal(text: &str) -> bool {
    let (integer, fraction) = match text.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (text, None),
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    digits(integer) && fraction.is_none_or(digits)
}

impl fmt::Display for PositiveAmount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Serialized as a JSON string so clients never parse it as a float.
impl Serialize for PositiveAmount {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

/// Accepts strings only; a JSON number may already have been rounded by the sender.
impl<'de> Deserialize<'de> for PositiveAmount {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse("amount", &text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount(raw: &str) -> Result<PositiveAmount, AmountError> {
        PositiveAmount::parse("strength", raw)
    }

    fn text(raw: &str) -> String {
        amount(raw).expect("valid amount").to_string()
    }

    #[test]
    fn accepts_plain_decimals_and_prints_them_canonically() {
        assert_eq!(text("500"), "500");
        assert_eq!(text("0.5"), "0.5");
        assert_eq!(text(" 2.5 "), "2.5");
        assert_eq!(text("0.000001"), "0.000001");
        assert_eq!(text("999999999999.999999"), "999999999999.999999");
    }

    #[test]
    fn trailing_and_leading_zeros_do_not_change_the_amount() {
        assert_eq!(amount("500.000"), amount("500"));
        assert_eq!(text("500.000"), "500");
        assert_eq!(text("1.5000000"), "1.5");
        assert_eq!(text("000000000000001"), "1");
        // 30 trailing zeros exceed rust_decimal's scale but still mean exactly 1.
        assert_eq!(text(&format!("1.{}", "0".repeat(30))), "1");
    }

    #[test]
    fn refuses_text_that_could_mean_more_than_one_thing() {
        for raw in [
            "", " ", "abc", "1e3", "+5", ".5", "5.", "1,000", "1 000", "1.2.3", "0x10", "½", "NaN",
            "inf",
        ] {
            assert_eq!(
                amount(raw),
                Err(AmountError::Malformed { field: "strength" }),
                "{raw:?}"
            );
        }
        let long = format!("1.{}", "0".repeat(MAX_INPUT_LEN));
        assert_eq!(
            amount(&long),
            Err(AmountError::Malformed { field: "strength" })
        );
    }

    #[test]
    fn zero_and_negative_are_not_positive() {
        for raw in ["0", "0.000", "-5", "-0.5"] {
            assert_eq!(
                amount(raw),
                Err(AmountError::NotPositive { field: "strength" }),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn excess_precision_and_size_are_refused_not_rounded() {
        assert_eq!(
            amount("0.0000001"),
            Err(AmountError::TooPrecise { field: "strength" })
        );
        assert_eq!(
            amount("1000000000000"),
            Err(AmountError::TooLarge { field: "strength" })
        );
    }

    #[test]
    fn stored_decimals_are_checked_against_the_same_bounds() {
        let ok = PositiveAmount::from_decimal("amount", Decimal::new(25_000, 4)).expect("2.5");
        assert_eq!(ok.to_string(), "2.5");
        assert_eq!(
            PositiveAmount::from_decimal("amount", Decimal::new(-1, 0)),
            Err(AmountError::NotPositive { field: "amount" })
        );
        assert_eq!(
            PositiveAmount::from_decimal("amount", Decimal::new(1, 7)),
            Err(AmountError::TooPrecise { field: "amount" })
        );
        assert_eq!(
            PositiveAmount::from_decimal("amount", Decimal::new(1_000_000_000_000, 0)),
            Err(AmountError::TooLarge { field: "amount" })
        );
    }

    #[test]
    fn json_uses_strings_and_refuses_numbers() {
        let value = amount("2.50").expect("valid");
        assert_eq!(serde_json::to_string(&value).expect("serialize"), "\"2.5\"");
        let back: PositiveAmount = serde_json::from_str("\"2.5\"").expect("deserialize");
        assert_eq!(back, value);
        assert!(serde_json::from_str::<PositiveAmount>("2.5").is_err());
        assert!(serde_json::from_str::<PositiveAmount>("\"0\"").is_err());
    }

    #[test]
    fn errors_name_their_field() {
        let err = amount("abc").expect_err("malformed");
        assert_eq!(err.field(), "strength");
        assert!(err.to_string().starts_with("strength "));
    }
}
