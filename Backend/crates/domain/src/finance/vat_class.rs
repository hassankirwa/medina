//! The VAT class of each product (plan `finance-revision` 10B): pure rules.
//!
//! The class belongs to the goods, not the seller. Exempt goods carry no VAT on the sale and
//! their purchase VAT is not recoverable; zero-rated goods carry 0% and their purchase VAT is
//! recoverable; standard goods carry 16% (the rate in the tax settings). A product without an
//! approved class has none: nothing silently defaults to 16%.

use time::Date;

use super::settings::{TaxKind, TaxSettings};
use crate::catalogue::catalogue_enum;

catalogue_enum!(
    /// A product's VAT class.
    VatClass, "vat_class" {
        Exempt => "exempt",
        ZeroRated => "zero_rated",
        Standard => "standard",
    }
);

catalogue_enum!(
    /// Where a proposed class stands.
    VatClassStatus, "status" {
        Proposed => "proposed",
        Approved => "approved",
        Rejected => "rejected",
        Withdrawn => "withdrawn",
    }
);

impl VatClass {
    /// The tax kind invoices of this class are charged under.
    pub fn tax_kind(self) -> TaxKind {
        match self {
            Self::Exempt => TaxKind::VatExempt,
            Self::ZeroRated => TaxKind::VatZero,
            Self::Standard => TaxKind::VatStandard,
        }
    }

    /// Whether VAT on the costs of these goods can be claimed back.
    pub fn vat_recoverable(self) -> bool {
        !matches!(self, Self::Exempt)
    }

    /// How an invoice names it: "Exempt", never "VAT 0%" (plan 10B rule 4).
    pub fn label(self) -> &'static str {
        match self {
            Self::Exempt => "Exempt",
            Self::ZeroRated => "Zero-rated",
            Self::Standard => "Standard",
        }
    }
}

/// The tax code a class is invoiced under on `date`: the first code of the class's kind (in
/// settings order) that has a rate that day, or any exempt code. `None` when the settings hold
/// no such code.
pub fn code_for_class(tax: &TaxSettings, class: VatClass, date: Date) -> Option<&str> {
    let kind = class.tax_kind();
    tax.codes
        .iter()
        .filter(|c| c.kind == kind)
        .find(|c| kind == TaxKind::VatExempt || c.rate_on(date).is_some())
        .map(|c| c.code.as_str())
}

/// An HS (customs tariff) code as typed: dots and spaces dropped, 4 to 10 digits kept.
pub fn hs_code(raw: &str) -> Result<String, &'static str> {
    let digits: String = raw
        .chars()
        .filter(|c| !matches!(c, '.' | ' ' | '-'))
        .collect();
    if (4..=10).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) {
        Ok(digits)
    } else {
        Err("must be an HS code of 4 to 10 digits, such as 3004.90")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::settings::{TaxCode, TaxRate};
    use rust_decimal::Decimal;
    use time::macros::date;

    fn code(code: &str, kind: TaxKind, from: Option<Date>) -> TaxCode {
        TaxCode {
            code: code.into(),
            name: code.into(),
            kind,
            rates: from
                .map(|d| {
                    vec![TaxRate {
                        rate: Decimal::from(16),
                        valid_from: d,
                    }]
                })
                .unwrap_or_default(),
            account_code: None,
            input_account_code: None,
        }
    }

    #[test]
    fn each_class_takes_a_code_of_its_kind() {
        let tax = TaxSettings {
            codes: vec![
                code("WHT", TaxKind::WithholdingVat, Some(date!(2020 - 01 - 01))),
                code("S16", TaxKind::VatStandard, Some(date!(2020 - 01 - 01))),
                code("Z0", TaxKind::VatZero, Some(date!(2020 - 01 - 01))),
                code("EX", TaxKind::VatExempt, None),
            ],
            kra_pin: None,
            registered_name: None,
        };
        let day = date!(2026 - 12 - 27);
        assert_eq!(code_for_class(&tax, VatClass::Exempt, day), Some("EX"));
        assert_eq!(code_for_class(&tax, VatClass::ZeroRated, day), Some("Z0"));
        assert_eq!(code_for_class(&tax, VatClass::Standard, day), Some("S16"));
        // No rate yet: no code.
        assert_eq!(
            code_for_class(&tax, VatClass::Standard, date!(2019 - 01 - 01)),
            None
        );
        assert!(!VatClass::Exempt.vat_recoverable());
        assert!(VatClass::ZeroRated.vat_recoverable());
        assert_eq!(VatClass::Exempt.label(), "Exempt");
    }

    #[test]
    fn hs_codes_are_digits() {
        assert_eq!(hs_code(" 3004.90 ").as_deref(), Ok("300490"));
        assert_eq!(hs_code("3004.90.00").as_deref(), Ok("30049000"));
        assert!(hs_code("30").is_err());
        assert!(hs_code("3004A").is_err());
        assert!(hs_code("12345678901").is_err());
    }
}
