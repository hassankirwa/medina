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

use crate::context::{CommandMeta, Page, Paged};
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
    pub branch_name: String,
    pub source: Source,
    pub description: Option<String>,
    /// The entry this one reverses, with this entry's reason.
    pub reverses: Option<EntryLink>,
    /// The entry that reversed this one, with its date and reason.
    pub reversed_by: Option<EntryLink>,
    pub reason: Option<String>,
    pub posted_by: UserId,
    pub posted_by_name: String,
    pub approved_by: Option<UserId>,
    pub approved_by_name: Option<String>,
    pub posted_at: OffsetDateTime,
    pub lines: Vec<PostedLine>,
}

/// Another entry this one points to: the one it reverses or the one that reversed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryLink {
    pub id: FinanceEntryId,
    pub code: String,
    pub entry_date: Date,
    pub reason: Option<String>,
}

/// A match seen from one line: the line on the other side and its entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineMatch {
    pub id: FinanceMatchId,
    pub other_line: FinanceLineId,
    pub other_entry: FinanceEntryId,
    pub other_entry_code: String,
    pub amount: Money,
    pub matched_at: OffsetDateTime,
    pub undone_at: Option<OffsetDateTime>,
    pub undo_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostedLine {
    pub id: FinanceLineId,
    pub line_no: i16,
    pub account_id: FinanceAccountId,
    pub account_code: String,
    pub account_name: String,
    pub partner: Partner,
    pub partner_name: Option<String>,
    pub description: Option<String>,
    pub tax_code: Option<String>,
    pub due_date: Option<Date>,
    pub side: Side,
    pub amount: Money,
    /// What is still due, on receivable and payable lines only.
    pub balance_due: Option<Money>,
    /// Matches on this line, undone ones included, oldest first.
    pub matches: Vec<LineMatch>,
}

/// `reversed`: another entry reversed it; `posted`: not reversed (reversals included).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryStatus {
    Posted,
    Reversed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntryFilter {
    pub journal: Option<FinanceJournalId>,
    pub status: Option<EntryStatus>,
    /// Entries dated in this calendar month (any day of it).
    pub month: Option<Date>,
    pub branch: Option<BranchId>,
    /// Entries with at least one line on this account.
    pub account: Option<FinanceAccountId>,
    /// Part of the entry code (`JE-2026-0139`) or of a customer's or supplier's name.
    pub search: Option<String>,
}

/// An account of the short chart, for pickers and filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRow {
    pub id: FinanceAccountId,
    pub code: String,
    pub name: String,
    /// `receivable`, `payable`, `bank`, `cash`, `mpesa`, `revenue`, `tax`, `expense`, `equity`, `other`.
    pub kind: String,
    pub branch_id: Option<BranchId>,
    pub active: bool,
}

/// A journal, for pickers and filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalRow {
    pub id: FinanceJournalId,
    pub code: String,
    pub name: String,
    /// `sale`, `purchase`, `bank`, `cash`, `mpesa`, `adjustment`.
    pub kind: String,
    pub branch_id: Option<BranchId>,
    pub active: bool,
}

/// One row of the journal entries list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntrySummary {
    pub id: FinanceEntryId,
    pub code: String,
    pub entry_date: Date,
    pub journal_id: FinanceJournalId,
    pub journal_code: String,
    pub journal_name: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub source: Source,
    pub description: Option<String>,
    pub reverses: Option<EntryLink>,
    pub status: EntryStatus,
    /// The customer or supplier when the entry names exactly one.
    pub partner_name: Option<String>,
    /// How many customers and suppliers its lines name.
    pub partner_count: i64,
    /// The debit total.
    pub total: Money,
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

    /// The organization's accounts, by code.
    fn list_accounts(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<AccountRow>>> + Send;

    /// The organization's journals, by code.
    fn list_journals(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<JournalRow>>> + Send;

    /// Entries newest first (date, then number).
    fn list_entries(
        &self,
        organization: OrganizationId,
        filter: &EntryFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<EntrySummary>>> + Send;
}
