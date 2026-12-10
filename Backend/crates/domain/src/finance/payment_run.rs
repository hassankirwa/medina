//! Supplier payment runs (plan `finance` phase 4.3; designs P3, P3p): bills due by a date paid
//! together from one bank or M-Pesa journal, one payment entry per supplier.

use std::collections::BTreeMap;

use super::entry::{LineDraft, Partner, Side};
use super::money::Money;
use crate::catalogue::catalogue_enum;
use crate::shared::ids::{FinanceAccountId, SupplierId};

catalogue_enum!(
    RunStatus, "status" {
        AwaitingApproval => "awaiting_approval",
        Approved => "approved",
        Paid => "paid",
        Rejected => "rejected",
        Cancelled => "cancelled",
    }
);

impl RunStatus {
    /// Still to approve or to pay: its bills are held by it.
    pub fn is_open(self) -> bool {
        matches!(self, RunStatus::AwaitingApproval | RunStatus::Approved)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunError {
    #[error("a payment run pays at least one bill")]
    Empty,
    #[error("the run's total is too large")]
    TooLarge,
}

/// Each supplier's total, by supplier, from `(supplier, amount)` pairs.
pub fn supplier_totals(
    items: impl IntoIterator<Item = (SupplierId, Money)>,
) -> Result<BTreeMap<SupplierId, Money>, RunError> {
    let mut totals = BTreeMap::new();
    for (supplier, amount) in items {
        let t: &mut Money = totals.entry(supplier).or_insert(Money::ZERO);
        *t = t.checked_add(amount).ok_or(RunError::TooLarge)?;
    }
    if totals.is_empty() {
        return Err(RunError::Empty);
    }
    Ok(totals)
}

/// The payment to one supplier: debit Payables for the supplier (line 1, matched to the bills),
/// credit the money account.
pub fn payment_lines(
    supplier: SupplierId,
    amount: Money,
    payables: FinanceAccountId,
    money_account: FinanceAccountId,
    description: &str,
) -> Vec<LineDraft> {
    vec![
        LineDraft {
            account: payables,
            partner: Partner::Supplier(supplier),
            description: Some(description.to_owned()),
            tax_code: None,
            due_date: None,
            side: Side::Debit,
            amount,
        },
        LineDraft {
            account: money_account,
            partner: Partner::None,
            description: Some(description.to_owned()),
            tax_code: None,
            due_date: None,
            side: Side::Credit,
            amount,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(s: &str) -> Money {
        Money::parse("amount", s).unwrap()
    }

    #[test]
    fn totals_per_supplier() {
        let a = SupplierId::new();
        let b = SupplierId::new();
        let t = supplier_totals([(a, m("100.10")), (b, m("5")), (a, m("0.90"))]).unwrap();
        assert_eq!(t[&a], m("101.00"));
        assert_eq!(t[&b], m("5.00"));
        assert_eq!(supplier_totals([]), Err(RunError::Empty));
    }

    #[test]
    fn payment_balances() {
        let lines = payment_lines(
            SupplierId::new(),
            m("3161.00"),
            FinanceAccountId::new(),
            FinanceAccountId::new(),
            "PR-2026-00001",
        );
        assert_eq!(lines[0].side, Side::Debit);
        assert_eq!(lines[1].side, Side::Credit);
        assert_eq!(lines[0].amount, lines[1].amount);
    }
}
