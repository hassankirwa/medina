//! Month-end store (plan `finance` phase 9; designs A1, A2, J3): periods and their close steps,
//! the close checklist's figures, the journal summary and its exports, manual adjustments.

use medina_domain::finance::entry::Side;
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceAccountId, FinanceEntryId, FinanceExportId, FinanceJournalId,
    ManualAdjustmentId, OrganizationId, StatementLineId, SupplierId, UserId,
};
use time::{Date, OffsetDateTime};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodStatus {
    Open,
    /// Finance asked to close it: the director closes it or sends it back.
    Closing,
    Closed,
}

impl PeriodStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closing => "closing",
            Self::Closed => "closed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "open" => Self::Open,
            "closing" => Self::Closing,
            "closed" => Self::Closed,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodEvent {
    /// `close_requested`, `closed`, `sent_back`, `reopened`.
    pub action: String,
    pub by_name: String,
    pub at: OffsetDateTime,
    pub comment: Option<String>,
}

/// A month; one never touched is open at version 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Period {
    /// The first of the month.
    pub month: Date,
    pub status: PeriodStatus,
    pub requested_by: Option<UserId>,
    pub requested_by_name: Option<String>,
    pub requested_at: Option<OffsetDateTime>,
    pub changed_by_name: Option<String>,
    pub changed_at: Option<OffsetDateTime>,
    /// Oldest first. Empty in lists.
    pub events: Vec<PeriodEvent>,
    pub version: i32,
}

impl Period {
    pub fn untouched(month: Date) -> Self {
        Self {
            month,
            status: PeriodStatus::Open,
            requested_by: None,
            requested_by_name: None,
            requested_at: None,
            changed_by_name: None,
            changed_at: None,
            events: Vec::new(),
            version: 0,
        }
    }
}

/// What the close checklist counts for a month.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MonthFigures {
    pub entries: i64,
    pub debits: Decimal,
    pub credits: Decimal,
    /// Statement lines dated in the month still unmatched or suggested.
    pub statement_lines_open: i64,
    /// Supplier bills dated in the month not posted (draft, waiting, approved).
    pub bills_not_posted: i64,
    /// Payment runs paying in the month not paid (waiting or approved).
    pub runs_not_paid: i64,
    /// Manual adjustments dated in the month waiting for approval or posting.
    pub adjustments_not_posted: i64,
    /// Stock transfers dispatched and not yet received (listed, never blocking).
    pub transfers_in_transit: i64,
    /// Deliveries in the month not on an issued invoice (finance phase 7.6, blocking).
    /// Deliveries billed by the old system (dated on or before a recorded customer balance)
    /// are not counted; nor, with invoice timing `per_order_complete`, deliveries of orders
    /// not yet complete: those are `deliveries_waiting_for_order`.
    pub deliveries_not_invoiced: i64,
    /// Deliveries in the month waiting for their order to complete before they are invoiced
    /// (invoice timing `per_order_complete`; listed, never blocking).
    pub deliveries_waiting_for_order: i64,
    /// Credit notes raised in the month neither posted nor cancelled (blocking).
    pub credit_notes_not_posted: i64,
    /// Write-offs requested by the month's end still waiting for the director (blocking).
    pub write_offs_waiting: i64,
    /// VAT relief claims requested by the month's end still waiting for the director
    /// (blocking; finance gaps G4).
    pub vat_relief_waiting: i64,
    /// Write-offs posted in the month and not reversed (listed, never blocking).
    pub written_off_count: i64,
    pub written_off: Decimal,
    /// Stock counts approved in the month (listed, never blocking; plan `stock-take`).
    pub stock_counts_posted: i64,
    /// Their net stock count differences at cost: losses less gains (Dr − Cr of the count
    /// entries' differences account).
    pub stock_count_differences: Decimal,
    /// Stock counts still open (counting or submitted) now (listed, never blocking).
    pub stock_counts_open: i64,
    /// Trading days of the month the branches have not closed (blocking; finance F5).
    pub branch_days_open: i64,
    /// Open items dated in the month nobody explained (blocking; finance F5).
    pub items_unexplained: i64,
    /// Branch till and Gulf accounts not agreed with their statement's closing balance
    /// (blocking; finance F5).
    pub statement_balances_open: i64,
    /// Refunds asked for by the month's end, neither sent nor stopped (blocking; finance F6).
    pub refunds_open: i64,
    /// The earliest earlier month with entries that is not closed.
    pub earlier_open: Option<Date>,
    /// The latest later month that is closed.
    pub later_closed: Option<Date>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PeriodStep<'a> {
    RequestClose,
    Close,
    SendBack { comment: &'a str },
    Reopen { reason: &'a str },
}

/// One journal and account's totals for a month (A2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryRow {
    pub journal_id: FinanceJournalId,
    pub journal_code: String,
    pub journal_name: String,
    pub account_id: FinanceAccountId,
    pub account_code: String,
    pub account_name: String,
    pub debit: Decimal,
    pub credit: Decimal,
    pub entries: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewExport {
    pub id: FinanceExportId,
    pub month: Date,
    /// `csv` or `xlsx`.
    pub format: &'static str,
    pub period_status: PeriodStatus,
    pub rows: i32,
    pub debits: Decimal,
    pub credits: Decimal,
    pub file_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinanceExport {
    pub id: FinanceExportId,
    pub month: Date,
    pub format: String,
    pub period_status: PeriodStatus,
    pub rows: i32,
    pub debits: Decimal,
    pub credits: Decimal,
    pub exported_by_name: String,
    pub exported_at: OffsetDateTime,
}

// ---- J3 ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdjustmentStatus {
    AwaitingApproval,
    Approved,
    Posted,
    Rejected,
    Cancelled,
}

impl AdjustmentStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AwaitingApproval => "awaiting_approval",
            Self::Approved => "approved",
            Self::Posted => "posted",
            Self::Rejected => "rejected",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "awaiting_approval" => Self::AwaitingApproval,
            "approved" => Self::Approved,
            "posted" => Self::Posted,
            "rejected" => Self::Rejected,
            "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdjustmentLineIn {
    pub account: FinanceAccountId,
    pub customer: Option<CustomerId>,
    pub supplier: Option<SupplierId>,
    pub description: Option<String>,
    pub side: Side,
    pub amount: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAdjustment {
    pub id: ManualAdjustmentId,
    pub branch: BranchId,
    pub date: Date,
    pub description: String,
    pub statement_line: Option<StatementLineId>,
    pub lines: Vec<AdjustmentLineIn>,
    pub total: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdjustmentLine {
    pub account_id: FinanceAccountId,
    pub account_code: String,
    pub account_name: String,
    pub customer_id: Option<CustomerId>,
    pub customer_name: Option<String>,
    pub supplier_id: Option<SupplierId>,
    pub supplier_name: Option<String>,
    pub description: Option<String>,
    pub side: Side,
    pub amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adjustment {
    pub id: ManualAdjustmentId,
    /// MA-2026-00001.
    pub code: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub date: Date,
    pub description: String,
    pub statement_line_id: Option<StatementLineId>,
    pub statement_reference: Option<String>,
    pub total: Decimal,
    pub status: AdjustmentStatus,
    pub created_by: UserId,
    pub created_by_name: String,
    pub created_at: OffsetDateTime,
    pub decided_by: Option<UserId>,
    pub decided_by_name: Option<String>,
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub posted_by_name: Option<String>,
    pub posted_at: Option<OffsetDateTime>,
    pub entry_id: Option<FinanceEntryId>,
    pub entry_code: Option<String>,
    /// Empty in lists.
    pub lines: Vec<AdjustmentLine>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdjustmentStep<'a> {
    Approve {
        comment: Option<&'a str>,
    },
    Reject {
        comment: &'a str,
    },
    /// Post it in the Adjustments journal (approved only).
    Post,
    Cancel,
}

pub trait MonthEndStore: Send + Sync {
    /// The months with a period row between `from` and `to` (first days), oldest first.
    fn periods(
        &self,
        organization: OrganizationId,
        from: Date,
        to: Date,
    ) -> impl Future<Output = AppResult<Vec<Period>>> + Send;

    /// One month with its steps (untouched: open at version 0).
    fn period(
        &self,
        organization: OrganizationId,
        month: Date,
    ) -> impl Future<Output = AppResult<Period>> + Send;

    /// The first month with an entry, if any.
    fn first_entry_month(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Option<Date>>> + Send;

    fn figures(
        &self,
        organization: OrganizationId,
        month: Date,
    ) -> impl Future<Output = AppResult<MonthFigures>> + Send;

    /// Takes a step under the period's lock; requesting and closing check the month again
    /// there, refusing with `CLOSE_CHECKS` when it is not ready.
    fn step_period(
        &self,
        meta: &CommandMeta,
        month: Date,
        expected_version: i32,
        step: PeriodStep<'_>,
    ) -> impl Future<Output = AppResult<Period>> + Send;

    fn summary(
        &self,
        organization: OrganizationId,
        month: Date,
    ) -> impl Future<Output = AppResult<Vec<SummaryRow>>> + Send;

    fn record_export(
        &self,
        meta: &CommandMeta,
        export: &NewExport,
    ) -> impl Future<Output = AppResult<FinanceExport>> + Send;

    /// Newest first.
    fn exports(
        &self,
        organization: OrganizationId,
        month: Date,
    ) -> impl Future<Output = AppResult<Vec<FinanceExport>>> + Send;

    /// Numbers and keeps the adjustment after a trial posting (rolled back) proves the
    /// ledger would take it: accounts, partners, the month open.
    fn create_adjustment(
        &self,
        meta: &CommandMeta,
        adjustment: &NewAdjustment,
    ) -> impl Future<Output = AppResult<Adjustment>> + Send;

    fn get_adjustment(
        &self,
        organization: OrganizationId,
        id: ManualAdjustmentId,
    ) -> impl Future<Output = AppResult<Option<Adjustment>>> + Send;

    /// Newest first.
    fn list_adjustments(
        &self,
        organization: OrganizationId,
        status: Option<AdjustmentStatus>,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<Adjustment>>> + Send;

    fn step_adjustment(
        &self,
        meta: &CommandMeta,
        id: ManualAdjustmentId,
        expected_version: i32,
        step: AdjustmentStep<'_>,
    ) -> impl Future<Output = AppResult<Adjustment>> + Send;
}
