//! VAT bad-debt relief on written-off invoices (finance gaps G4; VAT Act 2013 s.31): pure rules.
//!
//! The write-off posts the gross to bad debts; relief gives back the VAT part of what was
//! written off. Per invoice: the invoice's VAT times the written-off share of its gross,
//! rounded to cents (half away from zero). Two grounds, taken as alternatives: every invoice is
//! older than `relief_years`, or the customer is insolvent (with evidence).

use rust_decimal::RoundingStrategy;
use time::{Date, Month};

use super::entry::{LineDraft, Partner, Side};
use super::money::Money;
use crate::catalogue::catalogue_enum;
use crate::shared::ids::FinanceAccountId;

/// The default `relief_years`.
pub const DEFAULT_RELIEF_YEARS: i64 = 3;
const MAX_NOTE_CHARS: usize = 1000;

catalogue_enum!(
    /// Where a relief claim stands.
    VatReliefStatus, "status" {
        Requested => "requested",
        Claimed => "claimed",
        Rejected => "rejected",
        Withdrawn => "withdrawn",
        Refunded => "refunded",
        Refused => "refused",
    }
);

impl VatReliefStatus {
    /// A live claim blocks another one and the write-off's reversal.
    pub fn is_live(self) -> bool {
        matches!(self, Self::Requested | Self::Claimed | Self::Refunded)
    }
}

catalogue_enum!(
    /// Why the VAT is relieved.
    ReliefGround, "ground" {
        Age => "age",
        Insolvency => "insolvency",
    }
);

/// The VAT in `written_off` of an invoice of `gross` carrying `vat`.
pub fn vat_share(gross: Money, vat: Money, written_off: Money) -> Money {
    if gross.is_zero() || vat.is_zero() {
        return Money::ZERO;
    }
    let share = (vat.as_decimal() * written_off.as_decimal() / gross.as_decimal())
        .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    Money::from_decimal("vat", share.min(vat.as_decimal())).unwrap_or(Money::ZERO)
}

/// The last invoice date old enough for the age ground on `today`: `years` years earlier.
pub fn age_cutoff(today: Date, years: i64) -> Date {
    let year = today.year() - i32::try_from(years).unwrap_or(0);
    Date::from_calendar_date(year, today.month(), today.day())
        // 29 February in a year without one.
        .or_else(|_| Date::from_calendar_date(year, Month::February, 28))
        .unwrap_or(today)
}

/// The note: trimmed, 1-1000 characters; required for insolvency (what the evidence is).
pub fn note(ground: ReliefGround, raw: Option<&str>) -> Result<Option<String>, String> {
    let t = raw.map(str::trim).filter(|t| !t.is_empty());
    if t.is_some_and(|t| t.chars().count() > MAX_NOTE_CHARS) {
        return Err(format!("at most {MAX_NOTE_CHARS} characters"));
    }
    if ground == ReliefGround::Insolvency && t.is_none() {
        return Err("say what shows the customer is insolvent".into());
    }
    Ok(t.map(str::to_owned))
}

fn line(account: FinanceAccountId, side: Side, amount: Money, text: &str) -> LineDraft {
    LineDraft {
        account,
        partner: Partner::None,
        description: Some(text.to_owned()),
        tax_code: None,
        due_date: None,
        side,
        amount,
    }
}

/// Dr VAT relief / Cr bad debts: the relief entry.
pub fn relief_lines(
    relief: FinanceAccountId,
    bad_debts: FinanceAccountId,
    amount: Money,
    text: &str,
) -> Vec<LineDraft> {
    vec![
        line(relief, Side::Debit, amount, text),
        line(bad_debts, Side::Credit, amount, text),
    ]
}

/// Dr money / Cr VAT relief: KRA refunded it.
pub fn refund_lines(
    money: FinanceAccountId,
    relief: FinanceAccountId,
    amount: Money,
    text: &str,
) -> Vec<LineDraft> {
    vec![
        line(money, Side::Debit, amount, text),
        line(relief, Side::Credit, amount, text),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn m(s: &str) -> Money {
        Money::parse("m", s).expect("money")
    }

    #[test]
    fn the_vat_share_follows_what_was_written_off() {
        // 16% standard: 11,600.00 gross carries 1,600.00 VAT.
        assert_eq!(vat_share(m("11600"), m("1600"), m("11600")), m("1600"));
        assert_eq!(vat_share(m("11600"), m("1600"), m("5800")), m("800"));
        // 1600 * 1000 / 11600 = 137.931… → 137.93.
        assert_eq!(vat_share(m("11600"), m("1600"), m("1000")), m("137.93"));
        // Half a cent rounds away from zero: 1 * 1 / 8 = 0.125 → 0.13.
        assert_eq!(vat_share(m("8"), m("1"), m("1")), m("0.13"));
        // Zero-rated, exempt or opening invoices: nothing.
        assert_eq!(vat_share(m("5000"), Money::ZERO, m("5000")), Money::ZERO);
    }

    #[test]
    fn the_age_cutoff_is_whole_years_back() {
        assert_eq!(age_cutoff(date!(2026 - 12 - 10), 3), date!(2023 - 12 - 10));
        assert_eq!(age_cutoff(date!(2028 - 02 - 29), 3), date!(2025 - 02 - 28));
    }

    #[test]
    fn insolvency_needs_a_note() {
        assert!(note(ReliefGround::Insolvency, Some("  ")).is_err());
        assert_eq!(
            note(ReliefGround::Insolvency, Some(" Gazette notice 123 ")),
            Ok(Some("Gazette notice 123".into()))
        );
        assert_eq!(note(ReliefGround::Age, None), Ok(None));
    }

    #[test]
    fn only_requested_claimed_and_refunded_are_live() {
        assert!(VatReliefStatus::Claimed.is_live());
        assert!(!VatReliefStatus::Refused.is_live());
        assert!(!VatReliefStatus::Rejected.is_live());
    }
}
