//! Sales invoices from deliveries (plan `finance` phase 7; design F1–F3): the invoicing
//! settings (key `finance_invoicing`, BD-05 provisional defaults) and the invoice's money.
//!
//! - An invoice line is one delivery: the delivered quantity at the order line's frozen
//!   VAT-exclusive price (BD-04). Quantities are whole and prices have 2 places, so a line's
//!   net is exact; only VAT rounds.
//! - A line's tax code is the product's override, else the organization's default; its rate
//!   is the one in force on the invoice date. Code, kind and rate are frozen on the line.
//! - Rounding (`rounding`): `per_line` rounds each line's VAT to cents, half away from zero,
//!   and the invoice adds them up; `per_invoice` rounds the VAT of each tax code once on the
//!   invoice and gives the cent left over to that code's largest line, so lines still add up.
//! - Posting: Receivables debited with the gross for the customer (due date from the payment
//!   terms), sales credited by tax kind (standard, zero-rated, exempt), VAT output credited
//!   per tax code on the code's account.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use time::{Date, Duration};
use uuid::Uuid;

use super::bill::cents;
use super::entry::{LineDraft, Partner, Side};
use super::money::Money;
use super::settings::{TaxKind, TaxSettings, tax_code};
use crate::catalogue::catalogue_enum;
use crate::sales::customers::PaymentTerms;
use crate::settings::{SettingsError, invalid};
use crate::shared::ids::{CustomerId, FinanceAccountId};

/// Most product overrides one value holds.
pub const MAX_PRODUCTS: usize = 5000;

catalogue_enum!(
    /// Where VAT rounds to cents.
    Rounding, "rounding" {
        PerLine => "per_line",
        PerInvoice => "per_invoice",
    }
);

catalogue_enum!(
    /// When deliveries become invoices.
    InvoiceTiming, "invoice_timing" {
        // One invoice per hand-over or delivery stop (the default).
        PerDelivery => "per_delivery",
        // One invoice per order, once nothing is left to deliver.
        PerOrderComplete => "per_order_complete",
    }
);

catalogue_enum!(
    /// Where an invoice is in its life.
    InvoiceStatus, "status" {
        Draft => "draft",
        Issued => "issued",
        Cancelled => "cancelled",
        Reversed => "reversed",
    }
);

/// A product's own tax code, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductTaxCodeInput {
    pub product_id: String,
    pub tax_code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvoicingInput {
    pub default_tax_code: String,
    pub rounding: String,
    pub invoice_timing: String,
    pub etims_enabled: bool,
    /// Products taxed other than the default: the bulk override (A4).
    #[serde(default)]
    pub products: Vec<ProductTaxCodeInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoicingSettings {
    pub default_tax_code: String,
    pub rounding: Rounding,
    pub timing: InvoiceTiming,
    pub etims_enabled: bool,
    pub products: BTreeMap<Uuid, String>,
}

impl InvoicingSettings {
    /// Every field checked; all errors at once, each named `{prefix}{field}`. Whether each
    /// code is a sales tax code and each product exists is checked by the caller.
    pub fn parse(prefix: &str, input: &InvoicingInput) -> Result<Self, Vec<SettingsError>> {
        let mut errors = Vec::new();
        let at = |f: &str| format!("{prefix}{f}");
        let default_tax_code = tax_code(&at("default_tax_code"), &input.default_tax_code)
            .map_err(|e| errors.push(e))
            .ok();
        let rounding = input
            .rounding
            .trim()
            .parse::<Rounding>()
            .map_err(|_| {
                errors.push(invalid(
                    at("rounding"),
                    "must be one of: per_line, per_invoice",
                ))
            })
            .ok();
        let timing = input
            .invoice_timing
            .trim()
            .parse::<InvoiceTiming>()
            .map_err(|_| {
                errors.push(invalid(
                    at("invoice_timing"),
                    "must be one of: per_delivery, per_order_complete",
                ))
            })
            .ok();
        if input.products.len() > MAX_PRODUCTS {
            errors.push(invalid(
                at("products"),
                format!("holds at most {MAX_PRODUCTS} products"),
            ));
        }
        let mut products = BTreeMap::new();
        for (i, row) in input.products.iter().enumerate() {
            let f = |x: &str| format!("{prefix}products[{i}].{x}");
            let id = Uuid::parse_str(row.product_id.trim())
                .map_err(|_| errors.push(invalid(f("product_id"), "must be a product id")))
                .ok();
            let code = tax_code(&f("tax_code"), &row.tax_code)
                .map_err(|e| errors.push(e))
                .ok();
            if let (Some(id), Some(code)) = (id, code)
                && products.insert(id, code).is_some()
            {
                errors.push(invalid(f("product_id"), "is listed twice"));
            }
        }
        match (default_tax_code, rounding, timing) {
            (Some(default_tax_code), Some(rounding), Some(timing)) if errors.is_empty() => {
                Ok(Self {
                    default_tax_code,
                    rounding,
                    timing,
                    etims_enabled: input.etims_enabled,
                    products,
                })
            }
            _ => Err(errors),
        }
    }

    /// The canonical value, as stored (products in id order).
    pub fn to_input(&self) -> InvoicingInput {
        InvoicingInput {
            default_tax_code: self.default_tax_code.clone(),
            rounding: self.rounding.as_str().to_owned(),
            invoice_timing: self.timing.as_str().to_owned(),
            etims_enabled: self.etims_enabled,
            products: self
                .products
                .iter()
                .map(|(id, code)| ProductTaxCodeInput {
                    product_id: id.to_string(),
                    tax_code: code.clone(),
                })
                .collect(),
        }
    }

    /// The tax code a product is sold under.
    pub fn code_for(&self, product: Uuid) -> &str {
        self.products
            .get(&product)
            .map_or(self.default_tax_code.as_str(), String::as_str)
    }

    /// Every code the value names, with the field that names it.
    pub fn codes(&self) -> Vec<(String, &str)> {
        let mut out = vec![(
            "default_tax_code".to_owned(),
            self.default_tax_code.as_str(),
        )];
        out.extend(
            self.products
                .values()
                .enumerate()
                .map(|(i, c)| (format!("products[{i}].tax_code"), c.as_str())),
        );
        out
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InvoiceError {
    #[error("tax code {0} is not in the approved tax settings")]
    UnknownTaxCode(String),
    #[error("tax code {0} is withholding VAT, not a sales tax code")]
    WithholdingCode(String),
    #[error("tax code {code} has no rate on {date}")]
    NoRate { code: String, date: Date },
    #[error("tax code {0} has no VAT output account: add one in the tax settings")]
    NoTaxAccount(String),
    #[error("account {0} is not on the chart")]
    MissingAccount(String),
    #[error("a quantity must be above 0 and a price at least 0.01 with 2 places")]
    BadLine,
    #[error("the invoice's total is too large")]
    TooLarge,
    #[error("an invoice has at least one line")]
    Empty,
}

/// A line's tax, frozen when the invoice is drafted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineTax {
    pub code: String,
    pub kind: TaxKind,
    /// Percent; `None` for an exempt code.
    pub rate: Option<Decimal>,
}

/// The tax a sale of `code` pays on `date`: refused for an unknown or withholding code, or a
/// date before the code's first rate.
pub fn tax_on(tax: &TaxSettings, code: &str, date: Date) -> Result<LineTax, InvoiceError> {
    let c = tax
        .code(code)
        .ok_or_else(|| InvoiceError::UnknownTaxCode(code.to_owned()))?;
    let rate = match c.kind {
        TaxKind::WithholdingVat => return Err(InvoiceError::WithholdingCode(code.to_owned())),
        TaxKind::VatExempt => None,
        TaxKind::VatStandard | TaxKind::VatZero => {
            Some(c.rate_on(date).ok_or_else(|| InvoiceError::NoRate {
                code: code.to_owned(),
                date,
            })?)
        }
    };
    Ok(LineTax {
        code: code.to_owned(),
        kind: c.kind,
        rate,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIn {
    /// Sale units delivered.
    pub quantity: i64,
    /// VAT-exclusive, per sale unit.
    pub unit_price: Decimal,
    pub tax: LineTax,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineOut {
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Priced {
    pub lines: Vec<LineOut>,
    pub net: Money,
    pub vat: Money,
    pub gross: Money,
}

fn money(value: Decimal) -> Result<Money, InvoiceError> {
    Money::from_decimal("amount", value).map_err(|_| InvoiceError::TooLarge)
}

fn vat_of(net: Decimal, rate: Option<Decimal>) -> Decimal {
    rate.map_or(Decimal::ZERO, |r| net * r / Decimal::ONE_HUNDRED)
}

/// The invoice's lines and totals, VAT rounded as the setting says.
pub fn price(lines: &[LineIn], rounding: Rounding) -> Result<Priced, InvoiceError> {
    if lines.is_empty() {
        return Err(InvoiceError::Empty);
    }
    let mut nets = Vec::with_capacity(lines.len());
    let mut vats = Vec::with_capacity(lines.len());
    for l in lines {
        if l.quantity <= 0 || l.unit_price <= Decimal::ZERO || l.unit_price.scale() > 2 {
            return Err(InvoiceError::BadLine);
        }
        let net = Decimal::from(l.quantity)
            .checked_mul(l.unit_price)
            .ok_or(InvoiceError::TooLarge)?;
        vats.push(cents(vat_of(net, l.tax.rate)));
        nets.push(net);
    }
    if rounding == Rounding::PerInvoice {
        // Each code's VAT rounds once; the difference goes to its largest line.
        let mut by_code: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for (i, l) in lines.iter().enumerate() {
            by_code.entry(l.tax.code.as_str()).or_default().push(i);
        }
        for idx in by_code.values() {
            let rate = lines[idx[0]].tax.rate;
            let net: Decimal = idx.iter().map(|&i| nets[i]).sum();
            let whole = cents(vat_of(net, rate));
            let shown: Decimal = idx.iter().map(|&i| vats[i]).sum();
            if whole != shown {
                let largest = idx
                    .iter()
                    .copied()
                    .max_by(|&a, &b| nets[a].cmp(&nets[b]).then(b.cmp(&a)))
                    .ok_or(InvoiceError::Empty)?;
                vats[largest] += whole - shown;
            }
        }
    }
    let mut out = Vec::with_capacity(lines.len());
    let (mut net, mut vat) = (Decimal::ZERO, Decimal::ZERO);
    for (n, v) in nets.iter().zip(&vats) {
        out.push(LineOut {
            net: money(*n)?,
            vat: money(*v)?,
            gross: money(n + v)?,
        });
        net += n;
        vat += v;
    }
    Ok(Priced {
        lines: out,
        net: money(net)?,
        vat: money(vat)?,
        gross: money(net + vat)?,
    })
}

/// Days a customer has to pay; cash is due on the invoice date.
pub fn due_date(terms: PaymentTerms, invoice_date: Date) -> Date {
    let days = match terms {
        PaymentTerms::Cash => 0,
        PaymentTerms::Days7 => 7,
        PaymentTerms::Days14 => 14,
        PaymentTerms::Days30 => 30,
        PaymentTerms::Days60 => 60,
    };
    invoice_date
        .checked_add(Duration::days(days))
        .unwrap_or(invoice_date)
}

/// The accounts an invoice posts to, by code from the chart.
#[derive(Debug, Clone)]
pub struct SaleAccounts {
    pub receivables: FinanceAccountId,
    pub sales_standard: FinanceAccountId,
    pub sales_zero: FinanceAccountId,
    pub sales_exempt: FinanceAccountId,
    /// Every active account by code (for each tax code's VAT output account).
    pub chart: BTreeMap<String, FinanceAccountId>,
}

/// One frozen line as posted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostedLine {
    pub tax_code: String,
    pub kind: TaxKind,
    pub net: Money,
    pub vat: Money,
}

/// The issue entry's lines: Receivables debited with the gross, sales credited by kind and
/// tax code, VAT output credited per tax code.
pub fn entry_lines(
    lines: &[PostedLine],
    tax: &TaxSettings,
    accounts: &SaleAccounts,
    customer: CustomerId,
    due: Date,
    text: &str,
) -> Result<Vec<LineDraft>, InvoiceError> {
    if lines.is_empty() {
        return Err(InvoiceError::Empty);
    }
    let mut sales: BTreeMap<(String, &'static str), (FinanceAccountId, Decimal)> = BTreeMap::new();
    let mut vat: BTreeMap<String, Decimal> = BTreeMap::new();
    let mut gross = Decimal::ZERO;
    for l in lines {
        let (account, slot) = match l.kind {
            TaxKind::VatStandard => (accounts.sales_standard, "standard"),
            TaxKind::VatZero => (accounts.sales_zero, "zero"),
            TaxKind::VatExempt => (accounts.sales_exempt, "exempt"),
            TaxKind::WithholdingVat => {
                return Err(InvoiceError::WithholdingCode(l.tax_code.clone()));
            }
        };
        let e = sales
            .entry((l.tax_code.clone(), slot))
            .or_insert((account, Decimal::ZERO));
        e.1 += l.net.as_decimal();
        if !l.vat.is_zero() {
            *vat.entry(l.tax_code.clone()).or_default() += l.vat.as_decimal();
        }
        gross += l.net.as_decimal() + l.vat.as_decimal();
    }
    let mut out = vec![LineDraft {
        account: accounts.receivables,
        partner: Partner::Customer(customer),
        description: Some(text.to_owned()),
        tax_code: None,
        due_date: Some(due),
        side: Side::Debit,
        amount: money(gross)?,
    }];
    for ((code, _), (account, amount)) in sales {
        if amount.is_zero() {
            continue;
        }
        out.push(LineDraft {
            account,
            partner: Partner::None,
            description: None,
            tax_code: Some(code),
            due_date: None,
            side: Side::Credit,
            amount: money(amount)?,
        });
    }
    for (code, amount) in vat {
        let account_code = tax
            .code(&code)
            .and_then(|c| c.account_code.clone())
            .ok_or_else(|| InvoiceError::NoTaxAccount(code.clone()))?;
        let account = *accounts
            .chart
            .get(&account_code)
            .ok_or(InvoiceError::MissingAccount(account_code))?;
        out.push(LineDraft {
            account,
            partner: Partner::None,
            description: None,
            tax_code: Some(code),
            due_date: None,
            side: Side::Credit,
            amount: money(amount)?,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finance::settings::TaxSettingsInput;
    use crate::finance::settings::{TaxCodeInput, TaxRateInput};

    fn day(y: i32, mo: u8, dd: u8) -> Date {
        Date::from_calendar_date(y, time::Month::try_from(mo).expect("month"), dd).expect("date")
    }

    fn d(s: &str) -> Decimal {
        Decimal::from_str_exact(s).expect("decimal")
    }

    fn m(s: &str) -> Money {
        Money::parse("amount", s).expect("money")
    }

    fn tax() -> TaxSettings {
        let code =
            |code: &str, kind: &str, rates: &[(&str, &str)], account: Option<&str>| TaxCodeInput {
                code: code.into(),
                name: code.into(),
                kind: kind.into(),
                rates: rates
                    .iter()
                    .map(|(r, f)| TaxRateInput {
                        rate: (*r).into(),
                        valid_from: (*f).into(),
                    })
                    .collect(),
                account_code: account.map(Into::into),
                input_account_code: None,
            };
        TaxSettings::parse(
            "",
            &TaxSettingsInput {
                codes: vec![
                    code(
                        "S",
                        "vat_standard",
                        &[("14", "2020-01-01"), ("16", "2021-01-01")],
                        Some("2200"),
                    ),
                    code("Z", "vat_zero", &[("0", "2020-01-01")], Some("2200")),
                    code("E", "vat_exempt", &[], None),
                    code("W", "withholding_vat", &[("2", "2020-01-01")], Some("1150")),
                ],
                kra_pin: None,
                registered_name: None,
            },
        )
        .expect("tax")
    }

    fn line(q: i64, p: &str, t: &LineTax) -> LineIn {
        LineIn {
            quantity: q,
            unit_price: d(p),
            tax: t.clone(),
        }
    }

    #[test]
    fn the_rate_is_the_one_in_force_on_the_invoice_date() {
        let t = tax();
        assert_eq!(
            tax_on(&t, "S", day(2020, 6, 1)).unwrap().rate,
            Some(d("14"))
        );
        assert_eq!(
            tax_on(&t, "S", day(2026, 12, 1)).unwrap().rate,
            Some(d("16"))
        );
        assert_eq!(tax_on(&t, "E", day(2026, 12, 1)).unwrap().rate, None);
        assert_eq!(
            tax_on(&t, "S", day(2019, 12, 31)),
            Err(InvoiceError::NoRate {
                code: "S".into(),
                date: day(2019, 12, 31)
            })
        );
        assert_eq!(
            tax_on(&t, "W", day(2026, 12, 1)),
            Err(InvoiceError::WithholdingCode("W".into()))
        );
        assert_eq!(
            tax_on(&t, "X", day(2026, 12, 1)),
            Err(InvoiceError::UnknownTaxCode("X".into()))
        );
    }

    #[test]
    fn vat_rounds_per_line_half_away_from_zero() {
        let t = tax();
        let s = tax_on(&t, "S", day(2026, 12, 1)).unwrap();
        let e = tax_on(&t, "E", day(2026, 12, 1)).unwrap();
        // 2 × 320.00 = 640.00, VAT 102.40.
        let p = price(&[line(2, "320", &s)], Rounding::PerLine).unwrap();
        assert_eq!(
            (p.net, p.vat, p.gross),
            (m("640.00"), m("102.40"), m("742.40"))
        );
        // 0.03125 rounds up to 0.03; three lines of 0.19 at 16% (0.0304 each).
        let p = price(
            &[
                line(1, "0.19", &s),
                line(1, "0.19", &s),
                line(1, "0.19", &s),
                line(5, "10", &e),
            ],
            Rounding::PerLine,
        )
        .unwrap();
        assert_eq!(p.lines[0].vat, m("0.03"));
        assert_eq!(p.vat, m("0.09"));
        assert_eq!(p.lines[3].vat, Money::ZERO);
        assert_eq!(p.gross, m("50.66"));
        // Half a cent rounds away from zero: 0.05 × 10% = 0.005 → 0.01.
        let ten = LineTax {
            code: "T".into(),
            kind: TaxKind::VatStandard,
            rate: Some(d("10")),
        };
        assert_eq!(
            price(&[line(1, "0.05", &ten)], Rounding::PerLine)
                .unwrap()
                .vat,
            m("0.01")
        );
    }

    #[test]
    fn vat_per_invoice_rounds_once_per_code_and_lines_still_add_up() {
        let s = tax_on(&tax(), "S", day(2026, 12, 1)).unwrap();
        let e = tax_on(&tax(), "E", day(2026, 12, 1)).unwrap();
        // 0.22 × 16% = 0.0352: 0.04 a line, 0.08 in all; on the invoice 0.0704 → 0.07.
        let lines = [line(1, "0.22", &s), line(2, "0.22", &s), line(1, "5", &e)];
        let per_line = price(&lines, Rounding::PerLine).unwrap();
        assert_eq!(per_line.vat, m("0.11"));
        let p = price(&lines, Rounding::PerInvoice).unwrap();
        // 0.66 × 16% = 0.1056 → 0.11 as well; a code with two equal lines differs.
        assert_eq!(p.vat, m("0.11"));
        let odd = [line(1, "0.22", &s), line(1, "0.22", &s), line(1, "5", &e)];
        assert_eq!(price(&odd, Rounding::PerLine).unwrap().vat, m("0.08"));
        let p = price(&odd, Rounding::PerInvoice).unwrap();
        assert_eq!(p.vat, m("0.07"));
        // The first of the largest lines takes the cent; lines still add up to the total.
        assert_eq!((p.lines[0].vat, p.lines[1].vat), (m("0.03"), m("0.04")));
        assert_eq!(p.gross, m("5.51"));
        let sum: Decimal = p.lines.iter().map(|l| l.gross.as_decimal()).sum();
        assert_eq!(sum, p.gross.as_decimal());
    }

    #[test]
    fn bad_lines_and_empty_invoices_are_refused() {
        let s = tax_on(&tax(), "S", day(2026, 12, 1)).unwrap();
        assert_eq!(price(&[], Rounding::PerLine), Err(InvoiceError::Empty));
        assert_eq!(
            price(&[line(0, "1", &s)], Rounding::PerLine),
            Err(InvoiceError::BadLine)
        );
        assert_eq!(
            price(&[line(1, "1.001", &s)], Rounding::PerLine),
            Err(InvoiceError::BadLine)
        );
    }

    #[test]
    fn the_entry_debits_the_customer_and_credits_sales_by_kind_and_vat_per_code() {
        let t = tax();
        let id = |_: u8| FinanceAccountId::new();
        let (rec, std, zero, ex, vat) = (id(0), id(1), id(2), id(3), id(4));
        let accounts = SaleAccounts {
            receivables: rec,
            sales_standard: std,
            sales_zero: zero,
            sales_exempt: ex,
            chart: BTreeMap::from([("2200".to_owned(), vat)]),
        };
        let customer = CustomerId::new();
        let lines = [
            PostedLine {
                tax_code: "S".into(),
                kind: TaxKind::VatStandard,
                net: m("640.00"),
                vat: m("102.40"),
            },
            PostedLine {
                tax_code: "S".into(),
                kind: TaxKind::VatStandard,
                net: m("10.00"),
                vat: m("1.60"),
            },
            PostedLine {
                tax_code: "E".into(),
                kind: TaxKind::VatExempt,
                net: m("50.00"),
                vat: Money::ZERO,
            },
        ];
        let out = entry_lines(&lines, &t, &accounts, customer, day(2027, 1, 9), "INV").unwrap();
        assert_eq!(out.len(), 4);
        assert_eq!(
            (out[0].account, out[0].side, out[0].amount),
            (rec, Side::Debit, m("804.00"))
        );
        assert_eq!(out[0].partner, Partner::Customer(customer));
        assert_eq!(out[0].due_date, Some(day(2027, 1, 9)));
        let credit = |a| out.iter().find(|l| l.account == a).map(|l| l.amount);
        assert_eq!(credit(std), Some(m("650.00")));
        assert_eq!(credit(ex), Some(m("50.00")));
        assert_eq!(credit(vat), Some(m("104.00")));
        assert_eq!(credit(zero), None);
        let no_account = SaleAccounts {
            chart: BTreeMap::new(),
            ..accounts
        };
        assert_eq!(
            entry_lines(&lines, &t, &no_account, customer, day(2027, 1, 9), "INV"),
            Err(InvoiceError::MissingAccount("2200".into()))
        );
    }

    #[test]
    fn due_dates_follow_the_payment_terms() {
        assert_eq!(
            due_date(PaymentTerms::Cash, day(2026, 12, 10)),
            day(2026, 12, 10)
        );
        assert_eq!(
            due_date(PaymentTerms::Days30, day(2026, 12, 10)),
            day(2027, 1, 9)
        );
        assert_eq!(
            due_date(PaymentTerms::Days7, day(2026, 12, 28)),
            day(2027, 1, 4)
        );
    }

    #[test]
    fn invoicing_settings_are_checked_and_read_back_exactly() {
        let product = Uuid::now_v7();
        let input = InvoicingInput {
            default_tax_code: " S16 ".into(),
            rounding: "per_line".into(),
            invoice_timing: "per_delivery".into(),
            etims_enabled: false,
            products: vec![ProductTaxCodeInput {
                product_id: product.to_string(),
                tax_code: "EX".into(),
            }],
        };
        let s = InvoicingSettings::parse("value.", &input).unwrap();
        assert_eq!(s.code_for(product), "EX");
        assert_eq!(s.code_for(Uuid::now_v7()), "S16");
        assert_eq!(InvoicingSettings::parse("", &s.to_input()).unwrap(), s);
        let bad = InvoicingInput {
            default_tax_code: "s 16".into(),
            rounding: "nearest".into(),
            invoice_timing: "weekly".into(),
            etims_enabled: false,
            products: vec![
                ProductTaxCodeInput {
                    product_id: "x".into(),
                    tax_code: "EX".into(),
                },
                ProductTaxCodeInput {
                    product_id: product.to_string(),
                    tax_code: "EX".into(),
                },
                ProductTaxCodeInput {
                    product_id: product.to_string(),
                    tax_code: "Z0".into(),
                },
            ],
        };
        let errors = InvoicingSettings::parse("value.", &bad).unwrap_err();
        let fields: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(
            fields,
            [
                "value.default_tax_code",
                "value.rounding",
                "value.invoice_timing",
                "value.products[0].product_id",
                "value.products[2].product_id",
            ]
        );
    }
}
