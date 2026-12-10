//! Writing off bad debts (plan `finance` phase 8.4, rule 5; gate Q2, Q3): pure rules.
//!
//! A write-off covers open invoices of one customer, each up to what is still due. Approved by
//! the director (never the requester), it posts Dr 6100 Bad debts (the gross: VAT relief is
//! claimed later, Q2) and Cr 1100 Receivables per invoice, matched to each.

use std::collections::BTreeSet;

use super::entry::{LineDraft, Partner, Side};
use super::money::Money;
use crate::catalogue::catalogue_enum;
use crate::shared::ids::{CustomerId, FinanceAccountId};

/// Most invoices one write-off covers.
pub const MAX_LINES: usize = 200;
/// Most evidence files one write-off keeps.
pub const MAX_EVIDENCE: usize = 5;
const MAX_REASON_CHARS: usize = 1000;

catalogue_enum!(
    /// Where a write-off stands.
    WriteOffStatus, "status" {
        Requested => "requested",
        Posted => "posted",
        Rejected => "rejected",
        Withdrawn => "withdrawn",
        Reversed => "reversed",
    }
);

/// Why a write-off was refused; `field` is relative to the request (`lines[0].amount`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct WriteOffError {
    pub field: String,
    pub message: String,
}

fn invalid(field: impl Into<String>, message: impl Into<String>) -> WriteOffError {
    WriteOffError {
        field: field.into(),
        message: message.into(),
    }
}

/// The reason: trimmed, 1-1000 characters.
pub fn reason(raw: &str) -> Result<String, WriteOffError> {
    let t = raw.trim();
    if t.is_empty() || t.chars().count() > MAX_REASON_CHARS {
        return Err(invalid(
            "reason",
            format!("say why, in 1-{MAX_REASON_CHARS} characters"),
        ));
    }
    Ok(t.to_owned())
}

/// One invoice asked for: its receivable line, what is still due on it, and the amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ask<K> {
    pub line: K,
    pub due: Option<Money>,
    pub amount: Money,
}

/// Checks the invoices asked for: 1-200, each once, each an open invoice of the customer
/// (`due` known), more than zero and no more than is due. Returns the total.
pub fn check_lines<K: Ord + Copy>(asks: &[Ask<K>]) -> Result<Money, Vec<WriteOffError>> {
    let mut errors = Vec::new();
    if asks.is_empty() || asks.len() > MAX_LINES {
        errors.push(invalid(
            "lines",
            format!("write off 1 to {MAX_LINES} invoices"),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut total = Money::ZERO;
    for (i, a) in asks.iter().enumerate() {
        if !seen.insert(a.line) {
            errors.push(invalid(format!("lines[{i}].line_id"), "is listed twice"));
            continue;
        }
        let Some(due) = a.due else {
            errors.push(invalid(
                format!("lines[{i}].line_id"),
                "is not an open invoice of this customer",
            ));
            continue;
        };
        if a.amount.is_zero() {
            errors.push(invalid(
                format!("lines[{i}].amount"),
                "must be more than zero",
            ));
        } else if a.amount > due {
            errors.push(invalid(
                format!("lines[{i}].amount"),
                format!("is more than the {due} still due"),
            ));
        }
        match total.checked_add(a.amount) {
            Some(t) => total = t,
            None => errors.push(invalid("lines", "the total is too large")),
        }
    }
    if errors.is_empty() {
        Ok(total)
    } else {
        Err(errors)
    }
}

/// The entry's lines: Dr bad debts with the total, then Cr receivables per invoice, in order.
pub fn entry_lines(
    bad_debts: FinanceAccountId,
    receivables: FinanceAccountId,
    customer: CustomerId,
    lines: &[(String, Money)],
    description: &str,
) -> Vec<LineDraft> {
    let total = lines
        .iter()
        .try_fold(Money::ZERO, |t, (_, a)| t.checked_add(*a))
        .unwrap_or(Money::ZERO);
    let mut out = vec![LineDraft {
        account: bad_debts,
        partner: Partner::None,
        description: Some(description.to_owned()),
        tax_code: None,
        due_date: None,
        side: Side::Debit,
        amount: total,
    }];
    out.extend(lines.iter().map(|(document, amount)| LineDraft {
        account: receivables,
        partner: Partner::Customer(customer),
        description: Some(format!("Written off: {document}")),
        tax_code: None,
        due_date: None,
        side: Side::Credit,
        amount: *amount,
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(s: &str) -> Money {
        Money::parse("m", s).expect("money")
    }

    #[test]
    fn amounts_are_more_than_zero_and_at_most_what_is_due() {
        let ok = [
            Ask {
                line: 1,
                due: Some(m("500")),
                amount: m("500"),
            },
            Ask {
                line: 2,
                due: Some(m("800")),
                amount: m("300.50"),
            },
        ];
        assert_eq!(check_lines(&ok), Ok(m("800.50")));
        let bad = [
            Ask {
                line: 1,
                due: Some(m("500")),
                amount: m("500.01"),
            },
            Ask {
                line: 1,
                due: Some(m("500")),
                amount: m("1"),
            },
            Ask {
                line: 3,
                due: None,
                amount: m("1"),
            },
            Ask {
                line: 4,
                due: Some(m("5")),
                amount: Money::ZERO,
            },
        ];
        let fields: Vec<String> = check_lines(&bad)
            .expect_err("refused")
            .into_iter()
            .map(|e| e.field)
            .collect();
        assert_eq!(
            fields,
            [
                "lines[0].amount",
                "lines[1].line_id",
                "lines[2].line_id",
                "lines[3].amount"
            ]
        );
        assert_eq!(check_lines::<u8>(&[]).expect_err("empty")[0].field, "lines");
    }

    #[test]
    fn the_entry_debits_bad_debts_and_credits_each_invoice() {
        let bad = FinanceAccountId::new();
        let rec = FinanceAccountId::new();
        let customer = CustomerId::new();
        let lines = entry_lines(
            bad,
            rec,
            customer,
            &[
                ("INV-2026-00001".into(), m("100")),
                ("OLD-7".into(), m("50.25")),
            ],
            "WO",
        );
        assert_eq!(lines.len(), 3);
        assert_eq!((lines[0].side, lines[0].amount), (Side::Debit, m("150.25")));
        assert_eq!(lines[0].partner, Partner::None);
        assert!(lines[1..].iter().all(|l| l.side == Side::Credit
            && l.account == rec
            && l.partner == Partner::Customer(customer)));
    }

    #[test]
    fn a_reason_is_required() {
        assert!(reason("  ").is_err());
        assert_eq!(
            reason(" Customer closed ").as_deref(),
            Ok("Customer closed")
        );
    }
}
