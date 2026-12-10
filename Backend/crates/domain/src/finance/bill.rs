//! A supplier bill matched three ways (plan `finance` phase 4; design P2): what was ordered
//! (the purchase order), received (the posted goods receipt) and billed (the supplier's
//! invoice), on quantity and on unit price.
//!
//! - A line whose billed quantity differs from the received quantity, or whose billed price
//!   differs from the price the goods were received at, is an exception. Each exception needs
//!   a decision: accept the supplier's figures (a second person approves), pay for what was
//!   received only (the received quantity at the received price), hold, or dispute.
//! - A bill posts one Purchases entry: the goods at the received price to Purchases, the price
//!   difference to Purchase price variance (stock cost is not recalculated; decision log), VAT
//!   input per tax code, and the total owed to the supplier on Payables with the due date.
//! - Amounts round to whole cents per line, half away from zero; VAT is worked per line from
//!   the tax code's rate on the bill date (BD-05 may change line to invoice rounding).
//!
//! Prices are VAT-exclusive KES per order unit, like the order and the receipt.

use rust_decimal::{Decimal, RoundingStrategy};
use time::Date;

use super::entry::{LineDraft, Partner, Side};
use super::money::Money;
use super::settings::{TaxKind, TaxSettings};
use crate::catalogue::catalogue_enum;
use crate::shared::ids::{FinanceAccountId, SupplierId};

catalogue_enum!(
    /// What finance decided about one exception.
    LineDecision, "decision" {
        Accept => "accept",
        PayReceived => "pay_received",
        Hold => "hold",
        Dispute => "dispute",
    }
);

catalogue_enum!(
    /// Where a bill is in its life.
    BillStatus, "status" {
        Draft => "draft",
        AwaitingApproval => "awaiting_approval",
        Approved => "approved",
        Posted => "posted",
        Cancelled => "cancelled",
    }
);

catalogue_enum!(
    /// How a bill's lines match, worst first: any dispute, any hold, any exception without a
    /// decision, all exceptions decided, or nothing differs.
    MatchStatus, "match_status" {
        Disputed => "disputed",
        Held => "held",
        Undecided => "undecided",
        Resolved => "resolved",
        Matched => "matched",
    }
);

/// One bill line's figures, all in the order line's unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchLine {
    pub ordered: i64,
    /// The ordered goods received on this receipt line; free goods are apart and never billed.
    pub received: i64,
    pub order_price: Option<Decimal>,
    /// The price the receipt valued the goods at (the receipt's, else the order's); `None`
    /// when neither had one.
    pub receipt_price: Option<Decimal>,
    pub quantity: i64,
    pub unit_price: Decimal,
    pub tax_code: String,
    pub decision: Option<LineDecision>,
}

impl MatchLine {
    pub fn quantity_differs(&self) -> bool {
        self.quantity != self.received
    }

    /// A receipt without a price never makes a price exception: the bill sets the price.
    pub fn price_differs(&self) -> bool {
        self.receipt_price.is_some_and(|p| p != self.unit_price)
    }

    pub fn is_exception(&self) -> bool {
        self.quantity_differs() || self.price_differs()
    }

    /// Accepting the supplier's figures needs a second person.
    pub fn needs_approval(&self) -> bool {
        self.is_exception() && self.decision == Some(LineDecision::Accept)
    }

    /// What is paid: the received quantity at the received price when finance pays for what
    /// was received only, else the billed figures.
    pub fn paid(&self) -> (i64, Decimal) {
        if self.is_exception() && self.decision == Some(LineDecision::PayReceived) {
            (self.received, self.receipt_price.unwrap_or(self.unit_price))
        } else {
            (self.quantity, self.unit_price)
        }
    }
}

pub fn match_status(lines: &[MatchLine]) -> MatchStatus {
    let exceptions: Vec<&MatchLine> = lines.iter().filter(|l| l.is_exception()).collect();
    let has = |d: LineDecision| exceptions.iter().any(|l| l.decision == Some(d));
    if has(LineDecision::Dispute) {
        MatchStatus::Disputed
    } else if has(LineDecision::Hold) {
        MatchStatus::Held
    } else if exceptions.iter().any(|l| l.decision.is_none()) {
        MatchStatus::Undecided
    } else if exceptions.is_empty() {
        MatchStatus::Matched
    } else {
        MatchStatus::Resolved
    }
}

pub fn cents(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

/// One line's money: what is paid before VAT, the same goods at the received price, the
/// difference (negative when the supplier bills less), and the VAT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineAmounts {
    pub amount: Decimal,
    pub goods: Decimal,
    pub variance: Decimal,
    pub tax: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BillError {
    #[error("tax code {0} is not one of the approved tax codes")]
    UnknownTaxCode(String),
    #[error("tax code {0} is withholding VAT, which bills don't use")]
    WithholdingCode(String),
    #[error("tax code {code} has no rate on {date}")]
    NoRate { code: String, date: Date },
    #[error("tax code {0} has no VAT input account: add one in the tax settings")]
    NoInputAccount(String),
    #[error("account {0} is not on the chart")]
    MissingAccount(String),
    #[error("the bill's total is too large")]
    TooLarge,
    #[error("the bill's total is zero")]
    Zero,
}

/// The rate a line pays: none for an exempt code.
fn rate(tax: &TaxSettings, code: &str, date: Date) -> Result<Option<Decimal>, BillError> {
    let c = tax
        .code(code)
        .ok_or_else(|| BillError::UnknownTaxCode(code.to_owned()))?;
    match c.kind {
        TaxKind::WithholdingVat => Err(BillError::WithholdingCode(code.to_owned())),
        TaxKind::VatExempt => Ok(None),
        TaxKind::VatStandard | TaxKind::VatZero => {
            c.rate_on(date).map(Some).ok_or_else(|| BillError::NoRate {
                code: code.to_owned(),
                date,
            })
        }
    }
}

pub fn line_amounts(
    line: &MatchLine,
    tax: &TaxSettings,
    date: Date,
) -> Result<LineAmounts, BillError> {
    let (quantity, price) = line.paid();
    let qty = Decimal::from(quantity);
    let amount = cents(qty * price);
    let goods = cents(qty * line.receipt_price.unwrap_or(price));
    let tax_amount = match rate(tax, &line.tax_code, date)? {
        Some(r) => cents(amount * r / Decimal::ONE_HUNDRED),
        None => Decimal::ZERO,
    };
    Ok(LineAmounts {
        amount,
        goods,
        variance: amount - goods,
        tax: tax_amount,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BillTotals {
    pub goods: Money,
    pub tax: Money,
    pub total: Money,
}

fn money(value: Decimal) -> Result<Money, BillError> {
    Money::from_decimal("total", value).map_err(|_| BillError::TooLarge)
}

pub fn totals(lines: &[MatchLine], tax: &TaxSettings, date: Date) -> Result<BillTotals, BillError> {
    let mut goods = Decimal::ZERO;
    let mut vat = Decimal::ZERO;
    for l in lines {
        let a = line_amounts(l, tax, date)?;
        goods += a.amount;
        vat += a.tax;
    }
    Ok(BillTotals {
        goods: money(goods)?,
        tax: money(vat)?,
        total: money(goods + vat)?,
    })
}

/// The accounts a bill posts to, found on the chart by the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillAccounts {
    pub purchases: FinanceAccountId,
    pub variance: FinanceAccountId,
    pub payables: FinanceAccountId,
    /// Account code → id, for the VAT input accounts the tax codes name.
    pub by_code: Vec<(String, FinanceAccountId)>,
}

impl BillAccounts {
    fn account(&self, code: &str) -> Result<FinanceAccountId, BillError> {
        self.by_code
            .iter()
            .find(|(c, _)| c == code)
            .map(|(_, id)| *id)
            .ok_or_else(|| BillError::MissingAccount(code.to_owned()))
    }
}

/// Who and what the Payables line names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillParty {
    pub supplier: SupplierId,
    pub supplier_invoice: String,
    pub due_date: Date,
}

/// The lines of the bill's Purchases entry, balanced: debits goods, variance and VAT input;
/// credits Payables with the total, owed to the supplier by the due date.
pub fn entry_lines(
    lines: &[MatchLine],
    tax: &TaxSettings,
    date: Date,
    accounts: &BillAccounts,
    party: &BillParty,
) -> Result<Vec<LineDraft>, BillError> {
    let mut goods = Decimal::ZERO;
    let mut variance = Decimal::ZERO;
    let mut vat: Vec<(String, Decimal)> = Vec::new();
    for l in lines {
        let a = line_amounts(l, tax, date)?;
        goods += a.goods;
        variance += a.variance;
        if !a.tax.is_zero() {
            match vat.iter_mut().find(|(c, _)| *c == l.tax_code) {
                Some((_, t)) => *t += a.tax,
                None => vat.push((l.tax_code.clone(), a.tax)),
            }
        }
    }
    let line = |account,
                side,
                amount: Decimal,
                tax_code: Option<String>|
     -> Result<LineDraft, BillError> {
        Ok(LineDraft {
            account,
            partner: Partner::None,
            description: None,
            tax_code,
            due_date: None,
            side,
            amount: money(amount.abs())?,
        })
    };
    let mut out = Vec::new();
    if !goods.is_zero() {
        out.push(line(accounts.purchases, Side::Debit, goods, None)?);
    }
    if !variance.is_zero() {
        let side = if variance > Decimal::ZERO {
            Side::Debit
        } else {
            Side::Credit
        };
        out.push(line(accounts.variance, side, variance, None)?);
    }
    for (code, amount) in &vat {
        let c = tax
            .code(code)
            .ok_or_else(|| BillError::UnknownTaxCode(code.clone()))?;
        let input = c
            .input_account_code
            .as_deref()
            .ok_or_else(|| BillError::NoInputAccount(code.clone()))?;
        out.push(line(
            accounts.account(input)?,
            Side::Debit,
            *amount,
            Some(code.clone()),
        )?);
    }
    let total = goods + variance + vat.iter().map(|(_, a)| *a).sum::<Decimal>();
    if total.is_zero() {
        return Err(BillError::Zero);
    }
    out.push(LineDraft {
        account: accounts.payables,
        partner: Partner::Supplier(party.supplier),
        description: Some(format!("Supplier invoice {}", party.supplier_invoice)),
        tax_code: None,
        due_date: Some(party.due_date),
        side: Side::Credit,
        amount: money(total)?,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;
    use crate::finance::entry::{EntryDraft, Source};
    use crate::finance::settings::{TaxCodeInput, TaxRateInput, TaxSettingsInput};
    use crate::shared::ids::{BranchId, FinanceJournalId};
    use time::Month;

    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).expect("decimal")
    }

    fn day() -> Date {
        Date::from_calendar_date(2026, Month::December, 8).expect("date")
    }

    fn tax() -> TaxSettings {
        let code = |code: &str, kind: &str, rate: Option<&str>, input: Option<&str>| TaxCodeInput {
            code: code.into(),
            name: code.into(),
            kind: kind.into(),
            rates: rate
                .map(|r| {
                    vec![TaxRateInput {
                        rate: r.into(),
                        valid_from: "2021-01-01".into(),
                    }]
                })
                .unwrap_or_default(),
            account_code: (kind != "vat_exempt").then(|| "2200".into()),
            input_account_code: input.map(Into::into),
        };
        TaxSettings::parse(
            "",
            &TaxSettingsInput {
                codes: vec![
                    code("S16", "vat_standard", Some("16"), Some("1300")),
                    code("Z0", "vat_zero", Some("0"), None),
                    code("EX", "vat_exempt", None, None),
                    code("WHV2", "withholding_vat", Some("2"), None),
                ],
                kra_pin: None,
                registered_name: None,
            },
        )
        .expect("tax")
    }

    fn line(received: i64, receipt: &str, quantity: i64, price: &str, code: &str) -> MatchLine {
        MatchLine {
            ordered: received,
            received,
            order_price: Some(d(receipt)),
            receipt_price: Some(d(receipt)),
            quantity,
            unit_price: d(price),
            tax_code: code.into(),
            decision: None,
        }
    }

    #[test]
    fn exceptions_need_a_decision_and_accepting_one_needs_approval() {
        let same = line(10, "250", 10, "250", "S16");
        let more = line(10, "250", 12, "250", "S16");
        let dearer = line(10, "250", 10, "262.50", "S16");
        assert!(!same.is_exception());
        assert!(more.quantity_differs() && !more.price_differs());
        assert!(dearer.price_differs());
        assert_eq!(
            match_status(std::slice::from_ref(&same)),
            MatchStatus::Matched
        );
        assert_eq!(
            match_status(&[same.clone(), more.clone()]),
            MatchStatus::Undecided
        );
        let accepted = MatchLine {
            decision: Some(LineDecision::Accept),
            ..dearer.clone()
        };
        assert!(accepted.needs_approval());
        let held = MatchLine {
            decision: Some(LineDecision::Hold),
            ..more.clone()
        };
        let disputed = MatchLine {
            decision: Some(LineDecision::Dispute),
            ..more.clone()
        };
        assert_eq!(
            match_status(&[accepted.clone(), held.clone()]),
            MatchStatus::Held
        );
        assert_eq!(match_status(&[held, disputed]), MatchStatus::Disputed);
        assert_eq!(match_status(&[accepted]), MatchStatus::Resolved);
        let unpriced = MatchLine {
            receipt_price: None,
            ..dearer
        };
        assert!(!unpriced.is_exception(), "the bill sets a missing price");
    }

    #[test]
    fn paying_for_what_was_received_uses_the_received_figures() {
        let l = MatchLine {
            decision: Some(LineDecision::PayReceived),
            ..line(10, "250", 12, "262.50", "S16")
        };
        assert_eq!(l.paid(), (10, d("250")));
        let a = line_amounts(&l, &tax(), day()).expect("amounts");
        assert_eq!((a.amount, a.variance, a.tax), (d("2500"), d("0"), d("400")));
    }

    #[test]
    fn a_dearer_bill_posts_the_difference_to_variance_and_vat_per_line() {
        let dearer = MatchLine {
            decision: Some(LineDecision::Accept),
            ..line(3, "33.33", 3, "33.335", "S16")
        };
        let cheaper = line(2, "100", 2, "90", "Z0");
        let exempt = line(1, "10", 1, "10", "EX");
        let lines = [dearer.clone(), cheaper, exempt];
        // 3 × 33.335 = 100.005 → 100.01 (half away from zero); goods 99.99; VAT 16.00.
        let a = line_amounts(&dearer, &tax(), day()).expect("amounts");
        assert_eq!(
            (a.amount, a.goods, a.variance, a.tax),
            (d("100.01"), d("99.99"), d("0.02"), d("16.00"))
        );
        let t = totals(&lines, &tax(), day()).expect("totals");
        assert_eq!(
            (t.goods.to_string(), t.tax.to_string(), t.total.to_string()),
            ("290.01".into(), "16.00".into(), "306.01".into())
        );

        let ids = |n: u128| FinanceAccountId::from_uuid(uuid::Uuid::from_u128(n));
        let accounts = BillAccounts {
            purchases: ids(1),
            variance: ids(2),
            payables: ids(3),
            by_code: vec![("1300".into(), ids(4))],
        };
        let supplier = SupplierId::from_uuid(uuid::Uuid::from_u128(9));
        let party = BillParty {
            supplier,
            supplier_invoice: "GSK-INV-77812".into(),
            due_date: day(),
        };
        let drafted = entry_lines(&lines, &tax(), day(), &accounts, &party).expect("lines");
        let summary: Vec<(FinanceAccountId, Side, String)> = drafted
            .iter()
            .map(|l| (l.account, l.side, l.amount.to_string()))
            .collect();
        // Goods at received prices 99.99 + 200 + 10; variance +0.02 − 20 = −19.98 (a credit).
        assert_eq!(
            summary,
            vec![
                (ids(1), Side::Debit, "309.99".into()),
                (ids(2), Side::Credit, "19.98".into()),
                (ids(4), Side::Debit, "16.00".into()),
                (ids(3), Side::Credit, "306.01".into()),
            ]
        );
        assert_eq!(drafted[3].partner, Partner::Supplier(supplier));
        EntryDraft {
            branch: BranchId::from_uuid(uuid::Uuid::from_u128(5)),
            journal: FinanceJournalId::from_uuid(uuid::Uuid::from_u128(6)),
            date: day(),
            source: Source {
                kind: "supplier_bill".into(),
                id: uuid::Uuid::from_u128(7),
            },
            description: None,
            approved_by: None,
            lines: drafted,
        }
        .validate()
        .expect("balanced");

        let withheld = line(1, "10", 1, "10", "WHV2");
        assert_eq!(
            totals(&[withheld], &tax(), day()),
            Err(BillError::WithholdingCode("WHV2".into()))
        );
    }
}
