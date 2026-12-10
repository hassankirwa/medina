//! KES amounts in whole cents: never floats, never negative, never more than two decimal places.
//!
//! The database refuses the same things (`finance_lines_cents`): a sub-cent amount is an error,
//! never rounded, so what is stored is exactly what is printed on the invoice and the export.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::shared::amount::Decimal;

/// Exclusive upper bound, in shillings: up to 999,999,999,999.99, like the other money columns.
const LIMIT: i64 = 1_000_000_000_000;
const MAX_INPUT_LEN: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MoneyError {
    #[error("{field} must be an amount such as \"1250\" or \"1250.50\"")]
    Malformed { field: &'static str },
    #[error("{field} cannot be negative")]
    Negative { field: &'static str },
    #[error("{field} is in whole cents: at most 2 decimal places")]
    SubCent { field: &'static str },
    #[error("{field} is too large")]
    TooLarge { field: &'static str },
}

impl MoneyError {
    pub fn field(&self) -> &'static str {
        match self {
            Self::Malformed { field }
            | Self::Negative { field }
            | Self::SubCent { field }
            | Self::TooLarge { field } => field,
        }
    }
}

/// A KES amount, zero or more, in whole cents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Money(Decimal);

impl Money {
    pub const ZERO: Money = Money(Decimal::ZERO);

    /// Parses plain digits with an optional point and up to two decimals ("1250", "1250.5",
    /// "1250.50"). Signs, exponents, commas and spaces inside are refused.
    pub fn parse(field: &'static str, raw: &str) -> Result<Self, MoneyError> {
        let text = raw.trim();
        if text.starts_with('-') && text.len() > 1 {
            return Err(MoneyError::Negative { field });
        }
        let well_formed = !text.is_empty()
            && text.len() <= MAX_INPUT_LEN
            && match text.split_once('.') {
                Some((whole, frac)) => {
                    !whole.is_empty()
                        && !frac.is_empty()
                        && whole.bytes().all(|b| b.is_ascii_digit())
                        && frac.bytes().all(|b| b.is_ascii_digit())
                }
                None => text.bytes().all(|b| b.is_ascii_digit()),
            };
        if !well_formed {
            return Err(MoneyError::Malformed { field });
        }
        let value = Decimal::from_str_exact(text).map_err(|_| MoneyError::Malformed { field })?;
        Self::from_decimal(field, value)
    }

    /// Checks an exact decimal: zero or more, whole cents, below the limit. Trailing zeros past
    /// the cents ("1.500") are fine; a real third decimal ("1.505") is not.
    pub fn from_decimal(field: &'static str, value: Decimal) -> Result<Self, MoneyError> {
        if value.is_sign_negative() && !value.is_zero() {
            return Err(MoneyError::Negative { field });
        }
        if value.normalize().scale() > 2 {
            return Err(MoneyError::SubCent { field });
        }
        if value >= Decimal::from(LIMIT) {
            return Err(MoneyError::TooLarge { field });
        }
        let mut cents = value.normalize();
        cents.rescale(2);
        Ok(Self(cents))
    }

    pub fn as_decimal(self) -> Decimal {
        self.0
    }

    pub fn is_zero(self) -> bool {
        self.0.is_zero()
    }

    /// The sum, or `None` past the limit.
    pub fn checked_add(self, other: Money) -> Option<Money> {
        Self::from_decimal("sum", self.0.checked_add(other.0)?).ok()
    }

    /// The difference, or `None` below zero.
    pub fn checked_sub(self, other: Money) -> Option<Money> {
        Self::from_decimal("difference", self.0.checked_sub(other.0)?).ok()
    }
}

impl fmt::Display for Money {
    /// Always two decimals: "11600.00".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:.2}", self.0)
    }
}

impl FromStr for Money {
    type Err = MoneyError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse("amount", s)
    }
}

/// JSON carries money as a string ("11600.00"), never a number.
impl Serialize for Money {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Money {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Money::parse("amount", &text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(t: &str) -> Money {
        Money::parse("amount", t).expect(t)
    }

    #[test]
    fn whole_cents_parse_and_print_with_two_decimals() {
        assert_eq!(m("11600").to_string(), "11600.00");
        assert_eq!(m("11600.5").to_string(), "11600.50");
        assert_eq!(m("0.01").to_string(), "0.01");
        assert_eq!(m(" 7 ").to_string(), "7.00");
        assert_eq!(m("999999999999.99").to_string(), "999999999999.99");
        assert!(m("0").is_zero());
    }

    #[test]
    fn sub_cents_signs_exponents_and_separators_are_refused() {
        let err = |t: &str| Money::parse("amount", t).expect_err(t);
        assert_eq!(err("0.005"), MoneyError::SubCent { field: "amount" });
        assert_eq!(err("1.999"), MoneyError::SubCent { field: "amount" });
        assert_eq!(err("-5"), MoneyError::Negative { field: "amount" });
        assert_eq!(
            err("1000000000000"),
            MoneyError::TooLarge { field: "amount" }
        );
        for bad in ["", "+5", "1e3", "1,000", "1 000", ".5", "5.", "abc", "NaN"] {
            assert_eq!(err(bad), MoneyError::Malformed { field: "amount" }, "{bad}");
        }
    }

    #[test]
    fn trailing_zeros_past_the_cents_are_not_a_third_decimal() {
        let d = Decimal::from_str_exact("1.500").expect("decimal");
        assert_eq!(
            Money::from_decimal("amount", d).expect("ok").to_string(),
            "1.50"
        );
    }

    #[test]
    fn arithmetic_stays_in_range() {
        assert_eq!(m("0.10").checked_add(m("0.20")), Some(m("0.30")));
        assert_eq!(m("5").checked_sub(m("5.01")), None);
        assert_eq!(m("999999999999.99").checked_add(m("0.01")), None);
    }

    #[test]
    fn json_is_a_string() {
        assert_eq!(
            serde_json::to_string(&m("25000")).expect("json"),
            "\"25000.00\""
        );
        let back: Money = serde_json::from_str("\"25000.00\"").expect("parse");
        assert_eq!(back, m("25000"));
        assert!(
            serde_json::from_str::<Money>("25000").is_err(),
            "a JSON number is refused"
        );
    }
}
