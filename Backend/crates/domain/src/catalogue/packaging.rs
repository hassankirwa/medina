//! Packaging: inventory units, exact conversions to base, barcodes and aliases (ADR 0010).
//!
//! Stock is counted in a SKU's base unit. Every other unit is an exact integer factor to
//! base; nothing here divides with remainder or rounds. In 2b every base unit is discrete.

use std::fmt;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{CatalogueError, catalogue_enum};

/// Largest numerator, denominator or ordering multiple: fits a Postgres `integer`.
pub const MAX_FACTOR: u32 = i32::MAX as u32;

/// Why a quantity cannot be counted or converted exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum QuantityError {
    /// `QUANTITY_PRECISION`: a discrete count would need a fraction.
    #[error("{field} must be a whole number of units")]
    Precision { field: &'static str },
    #[error("{field} must be greater than zero")]
    NotPositive { field: &'static str },
    #[error("{field} is too large")]
    Overflow { field: &'static str },
    /// Break-pack is disabled (BD-03): the unit is not allowed for this use.
    #[error("{unit_use} is not allowed in this unit")]
    UnitNotAllowed { unit_use: UnitUse },
    #[error("quantity must be a multiple of {multiple}")]
    NotMultiple { multiple: u32 },
}

impl QuantityError {
    /// API error code (KB §11).
    pub const fn code(self) -> &'static str {
        match self {
            QuantityError::Precision { .. } => "QUANTITY_PRECISION",
            QuantityError::UnitNotAllowed { .. } | QuantityError::NotMultiple { .. } => {
                "INVALID_UOM"
            }
            QuantityError::NotPositive { .. } | QuantityError::Overflow { .. } => {
                "VALIDATION_FAILED"
            }
        }
    }
}

/// Inventory unit code: what stock is counted or traded in (`capsule`, `pack`, `carton`).
///
/// Not a measurement unit: a bottle holding 60 mL is one `bottle`. Same format as 2a's
/// `skus.base_unit`, so existing base units map one to one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct UnitCode(String);

impl UnitCode {
    pub fn parse(field: &'static str, raw: &str) -> Result<Self, CatalogueError> {
        let code = raw.trim();
        let mut chars = code.chars();
        let ok = code.len() <= 30
            && chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c == '_');
        if !ok {
            return Err(CatalogueError::Invalid {
                field,
                message: "must be a lower-case unit code such as tablet or bottle",
            });
        }
        Ok(Self(code.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for UnitCode {
    type Error = CatalogueError;
    fn try_from(raw: String) -> Result<Self, Self::Error> {
        Self::parse("unit", &raw)
    }
}

impl From<UnitCode> for String {
    fn from(code: UnitCode) -> Self {
        code.0
    }
}

impl fmt::Display for UnitCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A whole, positive count of some unit, e.g. "10" packs. Fractions are refused, not rounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiscreteQuantity(u64);

impl DiscreteQuantity {
    pub fn new(field: &'static str, count: u64) -> Result<Self, QuantityError> {
        if count == 0 {
            return Err(QuantityError::NotPositive { field });
        }
        Ok(Self(count))
    }

    /// Parses a decimal string. "2" and "2.000" are 2; "2.5" is `QUANTITY_PRECISION`.
    pub fn parse(field: &'static str, raw: &str) -> Result<Self, QuantityError> {
        let value: Decimal = raw
            .trim()
            .parse()
            .map_err(|_| QuantityError::Precision { field })?;
        if value.fract() != Decimal::ZERO {
            return Err(QuantityError::Precision { field });
        }
        if value <= Decimal::ZERO {
            return Err(QuantityError::NotPositive { field });
        }
        let count = u64::try_from(value).map_err(|_| QuantityError::Overflow { field })?;
        Self::new(field, count)
    }

    pub fn get(self) -> u64 {
        self.0
    }
}

/// Exact factor to the base unit: one entered unit is `numerator / denominator` base units.
///
/// Kept in lowest terms, so 200/2 and 100/1 are the same conversion. "Carton of 20 packs of
/// 100" is 2000/1 (ADR 0010 §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct Conversion {
    numerator: u32,
    denominator: u32,
}

impl Conversion {
    /// The base unit itself.
    pub const BASE: Conversion = Conversion {
        numerator: 1,
        denominator: 1,
    };

    pub fn new(numerator: u64, denominator: u64) -> Result<Self, CatalogueError> {
        let invalid = |field, message| CatalogueError::Invalid { field, message };
        if numerator == 0 {
            return Err(invalid("numerator", "must be greater than zero"));
        }
        if denominator == 0 {
            return Err(invalid("denominator", "must be greater than zero"));
        }
        let divisor = gcd(numerator, denominator);
        let (numerator, denominator) = (numerator / divisor, denominator / divisor);
        let fits = |n: u64| u32::try_from(n).ok().filter(|n| *n <= MAX_FACTOR);
        Ok(Self {
            numerator: fits(numerator).ok_or_else(|| invalid("numerator", "is too large"))?,
            denominator: fits(denominator).ok_or_else(|| invalid("denominator", "is too large"))?,
        })
    }

    /// A unit of a discrete base must hold a whole number of base units: half a tablet is
    /// break-pack, not a unit.
    pub fn for_discrete_base(numerator: u64, denominator: u64) -> Result<Self, CatalogueError> {
        let conversion = Self::new(numerator, denominator)?;
        if conversion.denominator != 1 {
            return Err(CatalogueError::Invalid {
                field: "denominator",
                message: "must divide the numerator: a discrete base unit cannot be split",
            });
        }
        Ok(conversion)
    }

    pub fn numerator(self) -> u32 {
        self.numerator
    }

    pub fn denominator(self) -> u32 {
        self.denominator
    }

    /// Base units in `quantity` entered units. Exact or refused; never rounded.
    pub fn to_base(self, quantity: DiscreteQuantity) -> Result<u64, QuantityError> {
        let field = "quantity";
        let scaled = quantity
            .get()
            .checked_mul(u64::from(self.numerator))
            .ok_or(QuantityError::Overflow { field })?;
        if !scaled.is_multiple_of(u64::from(self.denominator)) {
            return Err(QuantityError::Precision { field });
        }
        Ok(scaled / u64::from(self.denominator))
    }

    /// Entered units that make exactly `base` base units, if any. A remainder is refused:
    /// 975 capsules are not a whole number of packs of 100.
    pub fn from_base(self, base: u64) -> Result<u64, QuantityError> {
        let field = "quantity";
        let scaled = base
            .checked_mul(u64::from(self.denominator))
            .ok_or(QuantityError::Overflow { field })?;
        if !scaled.is_multiple_of(u64::from(self.numerator)) {
            return Err(QuantityError::Precision { field });
        }
        Ok(scaled / u64::from(self.numerator))
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

catalogue_enum!(
    /// What a quantity in a unit is being used for.
    UnitUse, "unit_use" {
        Sale => "sale",
        Purchase => "purchase",
    }
);

/// Per-unit trading rules. Break-pack stays disabled (BD-03): a unit is sold or bought only
/// where allowed, and only in its ordering multiple.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct UnitRules {
    pub can_sell: bool,
    pub can_purchase: bool,
    order_multiple: u32,
}

impl UnitRules {
    pub fn new(
        can_sell: bool,
        can_purchase: bool,
        order_multiple: u64,
    ) -> Result<Self, CatalogueError> {
        let order_multiple = u32::try_from(order_multiple)
            .ok()
            .filter(|m| (1..=MAX_FACTOR).contains(m))
            .ok_or(CatalogueError::Invalid {
                field: "order_multiple",
                message: "must be a whole number from 1",
            })?;
        Ok(Self {
            can_sell,
            can_purchase,
            order_multiple,
        })
    }

    pub fn order_multiple(self) -> u32 {
        self.order_multiple
    }

    pub fn check(self, unit_use: UnitUse, quantity: DiscreteQuantity) -> Result<(), QuantityError> {
        let allowed = match unit_use {
            UnitUse::Sale => self.can_sell,
            UnitUse::Purchase => self.can_purchase,
        };
        if !allowed {
            return Err(QuantityError::UnitNotAllowed { unit_use });
        }
        if !quantity
            .get()
            .is_multiple_of(u64::from(self.order_multiple))
        {
            return Err(QuantityError::NotMultiple {
                multiple: self.order_multiple,
            });
        }
        Ok(())
    }
}

catalogue_enum!(
    /// How a barcode's text is checked. `internal` is printed in-house or by a supplier
    /// outside GS1 and has no check digit.
    Symbology, "symbology" {
        Gtin8 => "gtin8",
        Gtin12 => "gtin12",
        Gtin13 => "gtin13",
        Gtin14 => "gtin14",
        Internal => "internal",
    }
);

impl Symbology {
    const fn gtin_length(self) -> Option<usize> {
        match self {
            Symbology::Gtin8 => Some(8),
            Symbology::Gtin12 => Some(12),
            Symbology::Gtin13 => Some(13),
            Symbology::Gtin14 => Some(14),
            Symbology::Internal => None,
        }
    }
}

/// Longest internal barcode, in characters.
pub const MAX_BARCODE_CHARS: usize = 48;

/// A barcode as printed. Text, so `00123` stays `00123`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Barcode {
    symbology: Symbology,
    text: String,
}

impl Barcode {
    pub fn parse(symbology: Symbology, raw: &str) -> Result<Self, CatalogueError> {
        let text = raw.trim();
        let invalid = |message| CatalogueError::Invalid {
            field: "barcode",
            message,
        };
        match symbology.gtin_length() {
            Some(length) => {
                if text.len() != length || !text.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(invalid("must be the digits of a GTIN of the chosen length"));
                }
                if !gtin_check_digit_ok(text) {
                    return Err(invalid("check digit does not match"));
                }
            }
            None => {
                let ok = (1..=MAX_BARCODE_CHARS).contains(&text.len())
                    && text.bytes().all(|b| b.is_ascii_graphic());
                if !ok {
                    return Err(invalid("must be 1-48 visible ASCII characters"));
                }
            }
        }
        Ok(Self {
            symbology,
            text: text.to_owned(),
        })
    }

    pub fn symbology(&self) -> Symbology {
        self.symbology
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Uniqueness key. A GTIN is padded to 14 digits: a scanner may read the same pack as
    /// UPC-A (12 digits) or EAN-13 (13), and both must find one SKU.
    pub fn lookup_key(&self) -> String {
        match self.symbology {
            Symbology::Internal => format!("internal:{}", self.text),
            _ => format!("gtin:{:0>14}", self.text),
        }
    }
}

/// GS1 mod-10: weights 3 and 1 alternate from the digit left of the check digit.
fn gtin_check_digit_ok(digits: &str) -> bool {
    let values: Vec<u32> = digits.bytes().map(|b| u32::from(b - b'0')).collect();
    let Some((check, body)) = values.split_last() else {
        return false;
    };
    let sum: u32 = body
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| if i % 2 == 0 { d * 3 } else { *d })
        .sum();
    (10 - sum % 10) % 10 == *check
}

catalogue_enum!(
    /// What an alias names.
    AliasOwner, "owner_type" {
        Ingredient => "ingredient",
        Brand => "brand",
        Product => "product",
        Sku => "sku",
    }
);

catalogue_enum!(
    /// Where an alias came from; legacy and supplier wording is kept apart from staff entries.
    AliasSource, "source" {
        Staff => "staff",
        LegacyImport => "legacy_import",
        Supplier => "supplier",
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    fn qty(n: u64) -> DiscreteQuantity {
        DiscreteQuantity::new("quantity", n).unwrap()
    }

    fn per_base(n: u64) -> Conversion {
        Conversion::for_discrete_base(n, 1).unwrap()
    }

    // KB §17 fixtures: synthetic, not verified pack facts.
    #[test]
    fn packs_and_cartons_convert_exactly() {
        let (pack, carton) = (per_base(100), per_base(2_000));
        assert_eq!(pack.to_base(qty(10)), Ok(1_000));
        assert_eq!(carton.to_base(qty(12)), Ok(24_000));
        // Receiving 10 packs and selling 25 capsules leaves 975, which is not whole packs.
        let left = pack.to_base(qty(10)).unwrap() - 25;
        assert_eq!(left, 975);
        assert_eq!(
            pack.from_base(left),
            Err(QuantityError::Precision { field: "quantity" })
        );
        assert_eq!(pack.from_base(900), Ok(9));
    }

    #[test]
    fn a_bottle_is_one_unit_whatever_it_holds() {
        // Contents (60 mL) are information on the SKU, never a conversion.
        assert_eq!(Conversion::BASE.to_base(qty(1)), Ok(1));
        assert_eq!(Conversion::BASE.from_base(1), Ok(1));
    }

    #[test]
    fn fractional_counts_are_refused_not_rounded() {
        let precision = Err(QuantityError::Precision { field: "qty" });
        assert_eq!(DiscreteQuantity::parse("qty", "2.5"), precision);
        assert_eq!(DiscreteQuantity::parse("qty", "0.0000001"), precision);
        assert_eq!(DiscreteQuantity::parse("qty", "two"), precision);
        assert_eq!(DiscreteQuantity::parse("qty", "2.000"), Ok(qty(2)));
        assert_eq!(
            DiscreteQuantity::parse("qty", "0"),
            Err(QuantityError::NotPositive { field: "qty" })
        );
        assert_eq!(
            DiscreteQuantity::parse("qty", "-3"),
            Err(QuantityError::NotPositive { field: "qty" })
        );
        assert_eq!(
            DiscreteQuantity::parse("qty", "18446744073709551616"),
            Err(QuantityError::Overflow { field: "qty" })
        );
        assert_eq!(
            QuantityError::Precision { field: "qty" }.code(),
            "QUANTITY_PRECISION"
        );
    }

    #[test]
    fn overflow_is_an_error_not_a_wrap() {
        let huge = Conversion::for_discrete_base(u64::from(MAX_FACTOR), 1).unwrap();
        assert_eq!(
            huge.to_base(qty(u64::MAX / 2)),
            Err(QuantityError::Overflow { field: "quantity" })
        );
        assert!(Conversion::new(u64::from(MAX_FACTOR) + 1, 1).is_err());
    }

    #[test]
    fn conversions_are_kept_in_lowest_terms() {
        assert_eq!(Conversion::new(200, 2).unwrap(), per_base(100));
        let half = Conversion::new(1, 2).unwrap();
        assert_eq!((half.numerator(), half.denominator()), (1, 2));
        assert_eq!(half.to_base(qty(4)), Ok(2));
        assert_eq!(
            half.to_base(qty(3)),
            Err(QuantityError::Precision { field: "quantity" })
        );
        // Half a tablet is not a unit of a discrete base.
        assert!(Conversion::for_discrete_base(1, 2).is_err());
        assert!(Conversion::new(0, 1).is_err() && Conversion::new(1, 0).is_err());
    }

    // Exhaustive over a range instead of a property-test crate: deterministic and as strong
    // for factors this small.
    #[test]
    fn round_trips_and_sums_are_exact() {
        for factor in [1, 2, 3, 7, 10, 12, 20, 24, 100, 2_000] {
            let unit = per_base(factor);
            for n in 1..=500 {
                let base = unit.to_base(qty(n)).unwrap();
                assert_eq!(unit.from_base(base), Ok(n), "{factor} × {n}");
                // Conservation: converting parts and the whole agree.
                let split = unit.to_base(qty(1)).unwrap() + unit.to_base(qty(n)).unwrap();
                assert_eq!(unit.to_base(qty(n + 1)), Ok(split));
            }
        }
    }

    #[test]
    fn break_pack_and_order_multiples_are_enforced() {
        let carton = UnitRules::new(false, true, 2).unwrap();
        assert_eq!(
            carton.check(UnitUse::Sale, qty(1)),
            Err(QuantityError::UnitNotAllowed {
                unit_use: UnitUse::Sale
            })
        );
        assert_eq!(
            carton.check(UnitUse::Purchase, qty(3)),
            Err(QuantityError::NotMultiple { multiple: 2 })
        );
        assert_eq!(carton.check(UnitUse::Purchase, qty(4)), Ok(()));
        assert!(UnitRules::new(true, true, 0).is_err());
        assert_eq!(
            QuantityError::NotMultiple { multiple: 2 }.code(),
            "INVALID_UOM"
        );
    }

    #[test]
    fn unit_codes_match_2a_base_units() {
        for ok in [
            "capsule",
            "tablet",
            "bottle",
            "pack",
            "carton",
            "pre_filled_syringe",
        ] {
            assert_eq!(UnitCode::parse("unit", ok).unwrap().as_str(), ok);
        }
        assert_eq!(UnitCode::parse("unit", " pack ").unwrap().as_str(), "pack");
        for bad in [
            "",
            "Pack",
            "CAP",
            "2pack",
            "pack-10",
            "m l",
            &"a".repeat(31),
        ] {
            assert!(UnitCode::parse("unit", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn gtins_need_the_right_length_and_check_digit() {
        // Published GS1 examples.
        for (symbology, code) in [
            (Symbology::Gtin13, "4006381333931"),
            (Symbology::Gtin12, "036000291452"),
            (Symbology::Gtin8, "96385074"),
            (Symbology::Gtin14, "00012345600012"),
        ] {
            let barcode = Barcode::parse(symbology, code).unwrap();
            assert_eq!(barcode.as_str(), code);
        }
        let wrong_check = Barcode::parse(Symbology::Gtin13, "4006381333932");
        assert!(wrong_check.is_err());
        assert!(
            Barcode::parse(Symbology::Gtin13, "400638133393").is_err(),
            "too short"
        );
        assert!(Barcode::parse(Symbology::Gtin12, "03600029145A").is_err());
    }

    #[test]
    fn leading_zeros_are_kept_and_gtins_share_a_key() {
        let internal = Barcode::parse(Symbology::Internal, "00123").unwrap();
        assert_eq!(internal.as_str(), "00123");
        assert_eq!(internal.lookup_key(), "internal:00123");
        // The same pack read as UPC-A and as EAN-13.
        let upc = Barcode::parse(Symbology::Gtin12, "036000291452").unwrap();
        let ean = Barcode::parse(Symbology::Gtin13, "0036000291452").unwrap();
        assert_eq!(upc.lookup_key(), ean.lookup_key());
        assert_ne!(upc.as_str(), ean.as_str());
        assert!(Barcode::parse(Symbology::Internal, "has space").is_err());
        assert!(Barcode::parse(Symbology::Internal, &"9".repeat(49)).is_err());
    }
}
