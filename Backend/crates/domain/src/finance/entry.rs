//! A journal entry before it is posted, and the rules it must meet (plan `finance`, phase 1).
//!
//! The database checks the same rules at commit (`finance_entries_rules`); checking here first
//! gives the person a clear message instead of a refused transaction.

use time::Date;
use uuid::Uuid;

use super::money::Money;
use crate::shared::ids::{
    BranchId, CustomerId, FinanceAccountId, FinanceJournalId, SupplierId, UserId,
};

/// Most lines one entry may have (the database allows line numbers up to 1000).
pub const MAX_LINES: usize = 1000;
const MAX_TEXT: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Debit,
    Credit,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debit => "debit",
            Self::Credit => "credit",
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Debit => Self::Credit,
            Self::Credit => Self::Debit,
        }
    }
}

/// Who a receivable or payable line is owed by or to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Partner {
    None,
    Customer(CustomerId),
    Supplier(SupplierId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineDraft {
    pub account: FinanceAccountId,
    pub partner: Partner,
    pub description: Option<String>,
    pub tax_code: Option<String>,
    pub due_date: Option<Date>,
    pub side: Side,
    pub amount: Money,
}

/// What posted the entry: a document type ("customer_payment", "supplier_bill"…) and its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub kind: String,
    pub id: Uuid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryDraft {
    pub branch: BranchId,
    pub journal: FinanceJournalId,
    pub date: Date,
    pub source: Source,
    pub description: Option<String>,
    /// The second person, for documents that need approval before they post.
    pub approved_by: Option<UserId>,
    pub lines: Vec<LineDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EntryError {
    #[error("an entry has at least two lines")]
    TooFewLines,
    #[error("an entry has at most {MAX_LINES} lines")]
    TooManyLines,
    #[error("line {line} has no amount")]
    ZeroLine { line: usize },
    #[error("not balanced: debits {debits}, credits {credits}")]
    NotBalanced { debits: Money, credits: Money },
    #[error("the entry's total is too large")]
    TooLarge,
    #[error("{field} is at most {MAX_TEXT} characters and not blank")]
    Text { field: &'static str },
    #[error("tax code {0} is not a valid code")]
    TaxCode(String),
    #[error("source type {0} is not a valid name")]
    SourceKind(String),
}

/// Debit and credit totals of a balanced entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    pub debits: Money,
    pub credits: Money,
}

impl EntryDraft {
    /// Checks the rules that do not need the database: at least two lines, each with an amount,
    /// debits equal credits, sane text. Account kinds and partners are checked by the store.
    pub fn validate(&self) -> Result<Totals, EntryError> {
        if self.lines.len() < 2 {
            return Err(EntryError::TooFewLines);
        }
        if self.lines.len() > MAX_LINES {
            return Err(EntryError::TooManyLines);
        }
        check_text("description", self.description.as_deref())?;
        if !valid_source_kind(&self.source.kind) {
            return Err(EntryError::SourceKind(self.source.kind.clone()));
        }
        let mut debits = Money::ZERO;
        let mut credits = Money::ZERO;
        for (i, line) in self.lines.iter().enumerate() {
            if line.amount.is_zero() {
                return Err(EntryError::ZeroLine { line: i + 1 });
            }
            check_text("line description", line.description.as_deref())?;
            if let Some(code) = &line.tax_code
                && !valid_code(code)
            {
                return Err(EntryError::TaxCode(code.clone()));
            }
            let total = match line.side {
                Side::Debit => &mut debits,
                Side::Credit => &mut credits,
            };
            *total = total.checked_add(line.amount).ok_or(EntryError::TooLarge)?;
        }
        if debits != credits {
            return Err(EntryError::NotBalanced { debits, credits });
        }
        Ok(Totals { debits, credits })
    }
}

/// The lines of a reversal: the same accounts, partners and amounts on the other side.
pub fn mirror(lines: &[LineDraft]) -> Vec<LineDraft> {
    lines
        .iter()
        .map(|l| LineDraft {
            side: l.side.opposite(),
            due_date: None,
            ..l.clone()
        })
        .collect()
}

/// A finance document number (BD-54): `JE-2026-01390`, `INV-2026-00231`.
pub fn document_code(prefix: &str, year: i32, number: i64) -> String {
    format!("{prefix}-{year}-{number:05}")
}

/// Whether an invoice or bill is paid, from its amount and what is still due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentStatus {
    NotPaid,
    PartPaid,
    Paid,
}

impl PaymentStatus {
    pub fn of(amount: Money, balance_due: Money) -> Self {
        if balance_due.is_zero() {
            Self::Paid
        } else if balance_due == amount {
            Self::NotPaid
        } else {
            Self::PartPaid
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotPaid => "not_paid",
            Self::PartPaid => "part_paid",
            Self::Paid => "paid",
        }
    }
}

fn check_text(field: &'static str, text: Option<&str>) -> Result<(), EntryError> {
    match text {
        Some(t) if t.trim().is_empty() || t.chars().count() > MAX_TEXT => {
            Err(EntryError::Text { field })
        }
        _ => Ok(()),
    }
}

fn valid_code(code: &str) -> bool {
    let mut chars = code.chars();
    code.len() <= 20
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn valid_source_kind(kind: &str) -> bool {
    let mut chars = kind.chars();
    kind.len() <= 50
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(t: &str) -> Money {
        Money::parse("amount", t).expect(t)
    }

    fn line(side: Side, amount: &str) -> LineDraft {
        LineDraft {
            account: FinanceAccountId::new(),
            partner: Partner::None,
            description: None,
            tax_code: None,
            due_date: None,
            side,
            amount: m(amount),
        }
    }

    fn draft(lines: Vec<LineDraft>) -> EntryDraft {
        EntryDraft {
            branch: BranchId::new(),
            journal: FinanceJournalId::new(),
            date: Date::from_calendar_date(2026, time::Month::December, 9).expect("date"),
            source: Source {
                kind: "customer_payment".into(),
                id: Uuid::now_v7(),
            },
            description: None,
            approved_by: None,
            lines,
        }
    }

    #[test]
    fn a_balanced_entry_passes_with_its_totals() {
        let totals = draft(vec![
            line(Side::Debit, "11600"),
            line(Side::Credit, "10000"),
            line(Side::Credit, "1600"),
        ])
        .validate()
        .expect("balanced");
        assert_eq!(totals.debits, m("11600"));
    }

    #[test]
    fn unbalanced_short_and_empty_entries_are_refused() {
        assert_eq!(
            draft(vec![line(Side::Debit, "100"), line(Side::Credit, "99.99")]).validate(),
            Err(EntryError::NotBalanced {
                debits: m("100"),
                credits: m("99.99")
            })
        );
        assert_eq!(
            draft(vec![line(Side::Debit, "1")]).validate(),
            Err(EntryError::TooFewLines)
        );
        assert_eq!(
            draft(vec![line(Side::Debit, "0"), line(Side::Credit, "0")]).validate(),
            Err(EntryError::ZeroLine { line: 1 })
        );
        let mut bad = draft(vec![line(Side::Debit, "1"), line(Side::Credit, "1")]);
        bad.source.kind = "Customer Payment".into();
        assert!(matches!(bad.validate(), Err(EntryError::SourceKind(_))));
        let mut blank = draft(vec![line(Side::Debit, "1"), line(Side::Credit, "1")]);
        blank.description = Some("  ".into());
        assert_eq!(
            blank.validate(),
            Err(EntryError::Text {
                field: "description"
            })
        );
    }

    #[test]
    fn a_mirror_swaps_every_side_and_keeps_amounts() {
        let lines = vec![line(Side::Debit, "5"), line(Side::Credit, "5")];
        let back = mirror(&lines);
        assert_eq!(back[0].side, Side::Credit);
        assert_eq!(back[1].side, Side::Debit);
        assert_eq!(back[0].amount, lines[0].amount);
    }

    #[test]
    fn codes_and_payment_status() {
        assert_eq!(document_code("JE", 2026, 1390), "JE-2026-01390");
        assert_eq!(document_code("INV", 2026, 123456), "INV-2026-123456");
        assert_eq!(
            PaymentStatus::of(m("100"), m("100")),
            PaymentStatus::NotPaid
        );
        assert_eq!(
            PaymentStatus::of(m("100"), m("40")),
            PaymentStatus::PartPaid
        );
        assert_eq!(PaymentStatus::of(m("100"), m("0")), PaymentStatus::Paid);
    }
}
