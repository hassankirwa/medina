//! Finance sub-ledger store (plan `finance`, phase 1): posting entries, reversing them, and
//! matching debit and credit lines. Documents (bills, payments, invoices) post through the
//! same store in later phases; every write is audited in its own transaction.

use medina_domain::finance::entry::{EntryDraft, Partner, Side, Source};
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, FinanceAccountId, FinanceEntryId, FinanceJournalId, FinanceLineId, FinanceMatchId,
    OrganizationId, UserId,
};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::AppResult;

/// A posted entry with its lines, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostedEntry {
    pub id: FinanceEntryId,
    /// JE-2026-01390 (BD-54).
    pub code: String,
    pub year: i32,
    pub number: i64,
    pub entry_date: Date,
    pub branch_id: BranchId,
    pub journal_id: FinanceJournalId,
    pub journal_code: String,
    pub journal_name: String,
    pub source: Source,
    pub description: Option<String>,
    pub reverses: Option<FinanceEntryId>,
    pub reversed_by: Option<FinanceEntryId>,
    pub reason: Option<String>,
    pub posted_by: UserId,
    pub approved_by: Option<UserId>,
    pub posted_at: OffsetDateTime,
    pub lines: Vec<PostedLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostedLine {
    pub id: FinanceLineId,
    pub line_no: i16,
    pub account_id: FinanceAccountId,
    pub account_code: String,
    pub account_name: String,
    pub partner: Partner,
    pub description: Option<String>,
    pub tax_code: Option<String>,
    pub due_date: Option<Date>,
    pub side: Side,
    pub amount: Money,
    /// What is still due, on receivable and payable lines only.
    pub balance_due: Option<Money>,
}

/// One match: a credit line settling a debit line for an amount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMatch {
    pub debit_line: FinanceLineId,
    pub credit_line: FinanceLineId,
    pub amount: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchRecord {
    pub id: FinanceMatchId,
    pub debit_line: FinanceLineId,
    pub credit_line: FinanceLineId,
    pub amount: Money,
    pub matched_by: UserId,
    pub matched_at: OffsetDateTime,
    pub undone_by: Option<UserId>,
    pub undone_at: Option<OffsetDateTime>,
    pub undo_reason: Option<String>,
}

pub trait FinanceStore: Send + Sync {
    /// Posts a validated entry: numbered in the same transaction, refused in a closed month
    /// (`PERIOD_CLOSED`) or when the database's rules fail (`ENTRY_RULES`), audited.
    fn post_entry(
        &self,
        meta: &CommandMeta,
        entry: &EntryDraft,
    ) -> impl Future<Output = AppResult<PostedEntry>> + Send;

    /// Posts the mirror of an entry dated `date`, once (`ALREADY_REVERSED`), only when nothing
    /// else is matched to it (`MATCHED_PAYMENTS`); the original's open lines are matched with
    /// the reversal's, so both are settled.
    fn reverse_entry(
        &self,
        meta: &CommandMeta,
        entry: FinanceEntryId,
        date: Date,
        reason: &str,
    ) -> impl Future<Output = AppResult<PostedEntry>> + Send;

    /// Matches a debit line with a credit line of the same account and partner
    /// (`MATCH_MISMATCH`), never more than either still owes (`MATCH_TOO_LARGE`).
    fn match_lines(
        &self,
        meta: &CommandMeta,
        new: &NewMatch,
    ) -> impl Future<Output = AppResult<MatchRecord>> + Send;

    /// Undoes a live match once, with a reason; both balances go back up.
    fn unmatch(
        &self,
        meta: &CommandMeta,
        id: FinanceMatchId,
        reason: &str,
    ) -> impl Future<Output = AppResult<MatchRecord>> + Send;

    fn get_entry(
        &self,
        organization: OrganizationId,
        id: FinanceEntryId,
    ) -> impl Future<Output = AppResult<Option<PostedEntry>>> + Send;
}
