//! Finance sub-ledger shapes (plan `finance`, phase 2; ADR 0017): journal entries, their lines
//! and matches, accounts and journals. Amounts are exact decimal strings with 2 places, never
//! numbers; dates are `YYYY-MM-DD`.

use medina_application::ports::finance::{
    AccountRow, EntryLink, EntryStatus, EntrySummary, JournalRow, LineMatch, PostedEntry,
    PostedLine,
};
use medina_domain::finance::entry::{Partner, Side};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntryStatusDto {
    /// Not reversed (a reversal itself is posted).
    Posted,
    /// Another entry reversed it.
    Reversed,
}

impl From<EntryStatus> for EntryStatusDto {
    fn from(s: EntryStatus) -> Self {
        match s {
            EntryStatus::Posted => Self::Posted,
            EntryStatus::Reversed => Self::Reversed,
        }
    }
}

impl From<EntryStatusDto> for EntryStatus {
    fn from(s: EntryStatusDto) -> Self {
        match s {
            EntryStatusDto::Posted => Self::Posted,
            EntryStatusDto::Reversed => Self::Reversed,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SideDto {
    Debit,
    Credit,
}

impl From<Side> for SideDto {
    fn from(s: Side) -> Self {
        match s {
            Side::Debit => Self::Debit,
            Side::Credit => Self::Credit,
        }
    }
}

/// What posted the entry: a document type and its id.
#[derive(Debug, Serialize, ToSchema)]
pub struct EntrySourceDto {
    /// `opening_invoice`, `customer_payment`, `supplier_bill`, `entry_reversal`…
    #[schema(example = "customer_payment")]
    pub kind: String,
    pub id: Uuid,
}

/// Another entry: the one this reverses, or the one that reversed it.
#[derive(Debug, Serialize, ToSchema)]
pub struct EntryLinkDto {
    pub id: Uuid,
    #[schema(example = "JE-2026-01422")]
    pub code: String,
    #[schema(example = "2026-12-09")]
    pub entry_date: String,
    /// Why it was reversed.
    pub reason: Option<String>,
}

impl From<EntryLink> for EntryLinkDto {
    fn from(l: EntryLink) -> Self {
        Self {
            id: l.id.as_uuid(),
            code: l.code,
            entry_date: l.entry_date.to_string(),
            reason: l.reason,
        }
    }
}

/// One row of the journal entries list (J1).
#[derive(Debug, Serialize, ToSchema)]
pub struct EntrySummaryDto {
    pub id: Uuid,
    #[schema(example = "JE-2026-01390")]
    pub code: String,
    #[schema(example = "2026-12-09")]
    pub entry_date: String,
    pub journal_id: Uuid,
    #[schema(example = "SAL")]
    pub journal_code: String,
    #[schema(example = "Sales")]
    pub journal_name: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub source: EntrySourceDto,
    pub description: Option<String>,
    pub reverses: Option<EntryLinkDto>,
    pub status: EntryStatusDto,
    /// The customer or supplier when the entry names exactly one.
    pub partner_name: Option<String>,
    /// How many customers and suppliers its lines name.
    pub partner_count: i64,
    /// Debit total, KES.
    #[schema(example = "7900.60")]
    pub total: String,
}

impl From<EntrySummary> for EntrySummaryDto {
    fn from(e: EntrySummary) -> Self {
        Self {
            id: e.id.as_uuid(),
            code: e.code,
            entry_date: e.entry_date.to_string(),
            journal_id: e.journal_id.as_uuid(),
            journal_code: e.journal_code,
            journal_name: e.journal_name,
            branch_id: e.branch_id.as_uuid(),
            branch_name: e.branch_name,
            source: EntrySourceDto {
                kind: e.source.kind,
                id: e.source.id,
            },
            description: e.description,
            reverses: e.reverses.map(Into::into),
            status: e.status.into(),
            partner_name: e.partner_name,
            partner_count: e.partner_count,
            total: e.total.to_string(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EntryPage {
    /// Newest first: by date, then number.
    pub items: Vec<EntrySummaryDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EntryQuery {
    pub journal_id: Option<Uuid>,
    pub status: Option<EntryStatusDto>,
    /// A calendar month, `YYYY-MM`.
    pub period: Option<String>,
    pub branch_id: Option<Uuid>,
    /// Entries with a line on this account.
    pub account_id: Option<Uuid>,
    /// Part of the entry code or of a customer's or supplier's name, at most 100 characters.
    pub q: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// A match seen from one line.
#[derive(Debug, Serialize, ToSchema)]
pub struct LineMatchDto {
    pub id: Uuid,
    pub other_line_id: Uuid,
    pub other_entry_id: Uuid,
    #[schema(example = "JE-2026-01390")]
    pub other_entry_code: String,
    #[schema(example = "9500.00")]
    pub amount: String,
    #[serde(with = "time::serde::rfc3339")]
    pub matched_at: OffsetDateTime,
    /// Set when the match was undone; it stays as history.
    #[serde(with = "time::serde::rfc3339::option")]
    pub undone_at: Option<OffsetDateTime>,
    pub undo_reason: Option<String>,
}

impl From<LineMatch> for LineMatchDto {
    fn from(m: LineMatch) -> Self {
        Self {
            id: m.id.as_uuid(),
            other_line_id: m.other_line.as_uuid(),
            other_entry_id: m.other_entry.as_uuid(),
            other_entry_code: m.other_entry_code,
            amount: m.amount.to_string(),
            matched_at: m.matched_at,
            undone_at: m.undone_at,
            undo_reason: m.undo_reason,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EntryLineDto {
    pub id: Uuid,
    pub line_no: i16,
    pub account_id: Uuid,
    #[schema(example = "1100")]
    pub account_code: String,
    #[schema(example = "Receivables control")]
    pub account_name: String,
    pub customer_id: Option<Uuid>,
    pub supplier_id: Option<Uuid>,
    pub partner_name: Option<String>,
    pub description: Option<String>,
    pub tax_code: Option<String>,
    pub due_date: Option<String>,
    pub side: SideDto,
    #[schema(example = "9500.00")]
    pub amount: String,
    /// What is still due, on receivable and payable lines only.
    pub balance_due: Option<String>,
    /// Oldest first, undone ones included.
    pub matches: Vec<LineMatchDto>,
}

impl From<PostedLine> for EntryLineDto {
    fn from(l: PostedLine) -> Self {
        let (customer_id, supplier_id) = match l.partner {
            Partner::None => (None, None),
            Partner::Customer(c) => (Some(c.as_uuid()), None),
            Partner::Supplier(s) => (None, Some(s.as_uuid())),
        };
        Self {
            id: l.id.as_uuid(),
            line_no: l.line_no,
            account_id: l.account_id.as_uuid(),
            account_code: l.account_code,
            account_name: l.account_name,
            customer_id,
            supplier_id,
            partner_name: l.partner_name,
            description: l.description,
            tax_code: l.tax_code,
            due_date: l.due_date.map(|d| d.to_string()),
            side: l.side.into(),
            amount: l.amount.to_string(),
            balance_due: l.balance_due.map(|m| m.to_string()),
            matches: l.matches.into_iter().map(Into::into).collect(),
        }
    }
}

/// One posted entry with its lines (J2).
#[derive(Debug, Serialize, ToSchema)]
pub struct EntryDto {
    pub id: Uuid,
    #[schema(example = "JE-2026-01371")]
    pub code: String,
    pub entry_date: String,
    pub journal_id: Uuid,
    pub journal_code: String,
    pub journal_name: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub source: EntrySourceDto,
    pub description: Option<String>,
    pub status: EntryStatusDto,
    /// The entry this one reverses; `reason` is this entry's.
    pub reverses: Option<EntryLinkDto>,
    /// The entry that reversed this one, its date and reason.
    pub reversed_by: Option<EntryLinkDto>,
    pub posted_by: Uuid,
    pub posted_by_name: String,
    pub approved_by: Option<Uuid>,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub posted_at: OffsetDateTime,
    /// Debit total, equal to the credit total.
    pub total: String,
    pub lines: Vec<EntryLineDto>,
}

impl From<PostedEntry> for EntryDto {
    fn from(e: PostedEntry) -> Self {
        let total = e
            .lines
            .iter()
            .filter(|l| l.side == Side::Debit)
            .try_fold(medina_domain::finance::money::Money::ZERO, |t, l| {
                t.checked_add(l.amount)
            })
            .map(|t| t.to_string())
            .unwrap_or_default();
        Self {
            id: e.id.as_uuid(),
            code: e.code,
            entry_date: e.entry_date.to_string(),
            journal_id: e.journal_id.as_uuid(),
            journal_code: e.journal_code,
            journal_name: e.journal_name,
            branch_id: e.branch_id.as_uuid(),
            branch_name: e.branch_name,
            source: EntrySourceDto {
                kind: e.source.kind,
                id: e.source.id,
            },
            description: e.description,
            status: if e.reversed_by.is_some() {
                EntryStatusDto::Reversed
            } else {
                EntryStatusDto::Posted
            },
            reverses: e.reverses.map(Into::into),
            reversed_by: e.reversed_by.map(Into::into),
            posted_by: e.posted_by.as_uuid(),
            posted_by_name: e.posted_by_name,
            approved_by: e.approved_by.map(|u| u.as_uuid()),
            approved_by_name: e.approved_by_name,
            posted_at: e.posted_at,
            total,
            lines: e.lines.into_iter().map(Into::into).collect(),
        }
    }
}

/// Reverses a posted entry: its mirror is posted on `entry_date` with the reason.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReverseEntryRequest {
    /// `YYYY-MM-DD`, in an open month.
    #[schema(example = "2026-12-09")]
    pub entry_date: String,
    /// 1-500 characters.
    #[schema(example = "Bounced cheque, returned unpaid by KCB")]
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FinanceAccountDto {
    pub id: Uuid,
    #[schema(example = "1100")]
    pub code: String,
    #[schema(example = "Receivables control")]
    pub name: String,
    /// `receivable`, `payable`, `bank`, `cash`, `mpesa`, `revenue`, `tax`, `expense`, `equity`, `other`.
    pub kind: String,
    /// A cash account's branch.
    pub branch_id: Option<Uuid>,
    pub active: bool,
}

impl From<AccountRow> for FinanceAccountDto {
    fn from(a: AccountRow) -> Self {
        Self {
            id: a.id.as_uuid(),
            code: a.code,
            name: a.name,
            kind: a.kind,
            branch_id: a.branch_id.map(|b| b.as_uuid()),
            active: a.active,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FinanceJournalDto {
    pub id: Uuid,
    #[schema(example = "MPESA")]
    pub code: String,
    #[schema(example = "M-Pesa")]
    pub name: String,
    /// `sale`, `purchase`, `bank`, `cash`, `mpesa`, `adjustment`.
    pub kind: String,
    /// A cash journal's branch.
    pub branch_id: Option<Uuid>,
    pub active: bool,
}

impl From<JournalRow> for FinanceJournalDto {
    fn from(j: JournalRow) -> Self {
        Self {
            id: j.id.as_uuid(),
            code: j.code,
            name: j.name,
            kind: j.kind,
            branch_id: j.branch_id.map(|b| b.as_uuid()),
            active: j.active,
        }
    }
}
