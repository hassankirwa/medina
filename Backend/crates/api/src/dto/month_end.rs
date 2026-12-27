//! Month-end shapes (plan `finance` phase 9; designs A1, A2, J3). Months are `YYYY-MM`; money
//! is a string with two places; dates are `YYYY-MM-DD`.

use medina_application::month_end::{CheckItem, JournalSummary, PeriodView};
use medina_application::ports::month_end::{
    Adjustment, AdjustmentLine, AdjustmentStatus, FinanceExport, MonthFigures, Period, PeriodEvent,
    PeriodStatus,
};
use medina_domain::finance::entry::Side;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

fn money(d: medina_domain::shared::amount::Decimal) -> String {
    format!("{d:.2}")
}

fn month(d: Date) -> String {
    format!("{}-{:02}", d.year(), u8::from(d.month()))
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PeriodStatusDto {
    /// Postings are accepted.
    Open,
    /// Finance asked to close; the director closes it or sends it back. Postings still run.
    Closing,
    /// Nothing posts into the month until a director re-opens it.
    Closed,
}

impl From<PeriodStatus> for PeriodStatusDto {
    fn from(s: PeriodStatus) -> Self {
        match s {
            PeriodStatus::Open => Self::Open,
            PeriodStatus::Closing => Self::Closing,
            PeriodStatus::Closed => Self::Closed,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PeriodEventDto {
    /// `close_requested`, `closed`, `sent_back` or `reopened`.
    pub action: String,
    pub by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    /// The director's comment (sent back) or reason (re-opened).
    pub comment: Option<String>,
}

impl From<PeriodEvent> for PeriodEventDto {
    fn from(e: PeriodEvent) -> Self {
        Self {
            action: e.action,
            by_name: e.by_name,
            at: e.at,
            comment: e.comment,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PeriodDto {
    /// `YYYY-MM`.
    pub month: String,
    pub status: PeriodStatusDto,
    /// Who asked to close, while the month is closing.
    pub requested_by: Option<Uuid>,
    pub requested_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub requested_at: Option<OffsetDateTime>,
    pub changed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub changed_at: Option<OffsetDateTime>,
    /// Oldest first; empty in the list.
    pub events: Vec<PeriodEventDto>,
    /// 0 for a month nobody has touched yet.
    pub version: i32,
}

impl From<Period> for PeriodDto {
    fn from(p: Period) -> Self {
        Self {
            month: month(p.month),
            status: p.status.into(),
            requested_by: p.requested_by.map(|u| u.as_uuid()),
            requested_by_name: p.requested_by_name,
            requested_at: p.requested_at,
            changed_by_name: p.changed_by_name,
            changed_at: p.changed_at,
            events: p.events.into_iter().map(Into::into).collect(),
            version: p.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PeriodList {
    /// This month first, back to the first month with an entry (at most three years).
    pub items: Vec<PeriodDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MonthFiguresDto {
    pub entries: i64,
    pub debits: String,
    pub credits: String,
    pub statement_lines_open: i64,
    pub bills_not_posted: i64,
    pub runs_not_paid: i64,
    pub adjustments_not_posted: i64,
    pub transfers_in_transit: i64,
    /// Deliveries in the month not on an issued invoice.
    pub deliveries_not_invoiced: i64,
    /// Deliveries in the month waiting for their order to complete (invoice timing
    /// `per_order_complete`; never blocking).
    pub deliveries_waiting_for_order: i64,
    /// Credit notes raised in the month neither posted nor cancelled.
    pub credit_notes_not_posted: i64,
    /// Trading days of the month the branches have not closed.
    pub branch_days_open: i64,
    /// Reconciliation items of the month nobody explained.
    pub items_unexplained: i64,
    /// Branch accounts not agreed with their statement's closing balance.
    pub statement_balances_open: i64,
    /// `YYYY-MM`: the earliest earlier month with entries that is not closed.
    pub earlier_open: Option<String>,
    /// `YYYY-MM`: the latest later month that is closed.
    pub later_closed: Option<String>,
}

impl From<MonthFigures> for MonthFiguresDto {
    fn from(f: MonthFigures) -> Self {
        Self {
            entries: f.entries,
            debits: money(f.debits),
            credits: money(f.credits),
            statement_lines_open: f.statement_lines_open,
            bills_not_posted: f.bills_not_posted,
            runs_not_paid: f.runs_not_paid,
            adjustments_not_posted: f.adjustments_not_posted,
            transfers_in_transit: f.transfers_in_transit,
            deliveries_not_invoiced: f.deliveries_not_invoiced,
            deliveries_waiting_for_order: f.deliveries_waiting_for_order,
            credit_notes_not_posted: f.credit_notes_not_posted,
            branch_days_open: f.branch_days_open,
            items_unexplained: f.items_unexplained,
            statement_balances_open: f.statement_balances_open,
            earlier_open: f.earlier_open.map(month),
            later_closed: f.later_closed.map(month),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CheckItemDto {
    /// `month_ended`, `earlier_closed`, `balanced`, `no_drafts`, `statement_lines`,
    /// `deliveries_invoiced`, `credit_notes_posted`, `write_offs_decided`, `vat_relief_decided`,
    /// `branch_days_closed`, `items_explained`, `statement_balances` (blocking);
    /// `transfers_in_transit`, `written_off`, `stock_counts`,
    /// `stock_valuation` (for information).
    pub key: String,
    pub label: String,
    pub ok: bool,
    /// A failing blocking item stops the close.
    pub blocking: bool,
    pub detail: Option<String>,
}

impl From<CheckItem> for CheckItemDto {
    fn from(c: CheckItem) -> Self {
        Self {
            key: c.key.to_owned(),
            label: c.label,
            ok: c.ok,
            blocking: c.blocking,
            detail: c.detail,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PeriodViewDto {
    pub period: PeriodDto,
    pub figures: MonthFiguresDto,
    pub checks: Vec<CheckItemDto>,
}

impl From<PeriodView> for PeriodViewDto {
    fn from(v: PeriodView) -> Self {
        Self {
            period: v.period.into(),
            figures: v.figures.into(),
            checks: v.checks.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PeriodStepDto {
    /// Finance: ask the director to close (`finance.manage`).
    RequestClose,
    /// Director: close (`finance.approve`, never the one who asked).
    Close,
    /// Director: send back to open, with a comment.
    SendBack,
    /// Director: re-open a closed month, with a reason.
    Reopen,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PeriodStepRequest {
    pub expected_version: i32,
    /// Required to send back or re-open; at most 500 characters.
    pub comment: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SummaryLineDto {
    pub journal_id: Uuid,
    pub journal_code: String,
    pub journal_name: String,
    pub account_id: Uuid,
    pub account_code: String,
    pub account_name: String,
    /// The accounting package's code from the approved mapping; null when unmapped.
    pub package_code: Option<String>,
    pub debit: String,
    pub credit: String,
    pub entries: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct JournalSummaryDto {
    pub month: String,
    pub period_status: PeriodStatusDto,
    /// By journal code, then account code.
    pub lines: Vec<SummaryLineDto>,
    pub debits: String,
    pub credits: String,
    /// Account codes used in the month with no package code.
    pub unmapped: Vec<String>,
    /// False while no account mapping is approved.
    pub mapping_approved: bool,
}

impl From<JournalSummary> for JournalSummaryDto {
    fn from(s: JournalSummary) -> Self {
        Self {
            month: month(s.month),
            period_status: s.period_status.into(),
            lines: s
                .lines
                .into_iter()
                .map(|l| SummaryLineDto {
                    journal_id: l.row.journal_id.as_uuid(),
                    journal_code: l.row.journal_code,
                    journal_name: l.row.journal_name,
                    account_id: l.row.account_id.as_uuid(),
                    account_code: l.row.account_code,
                    account_name: l.row.account_name,
                    package_code: l.package_code,
                    debit: money(l.row.debit),
                    credit: money(l.row.credit),
                    entries: l.row.entries,
                })
                .collect(),
            debits: money(s.debits),
            credits: money(s.credits),
            unmapped: s.unmapped,
            mapping_approved: s.mapping_approved,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormatDto {
    Csv,
    Xlsx,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ExportQuery {
    pub format: ExportFormatDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FinanceExportDto {
    pub id: Uuid,
    pub month: String,
    /// `csv` or `xlsx`.
    pub format: String,
    /// The month's status when exported: an open month's file is a preview.
    pub period_status: PeriodStatusDto,
    pub rows: i32,
    pub debits: String,
    pub credits: String,
    pub exported_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub exported_at: OffsetDateTime,
}

impl From<FinanceExport> for FinanceExportDto {
    fn from(x: FinanceExport) -> Self {
        Self {
            id: x.id.as_uuid(),
            month: month(x.month),
            format: x.format,
            period_status: x.period_status.into(),
            rows: x.rows,
            debits: money(x.debits),
            credits: money(x.credits),
            exported_by_name: x.exported_by_name,
            exported_at: x.exported_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FinanceExportList {
    /// Newest first, at most 100.
    pub items: Vec<FinanceExportDto>,
}

// ---- manual adjustments ----

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ManualAdjustmentStatusDto {
    AwaitingApproval,
    Approved,
    Posted,
    Rejected,
    Cancelled,
}

impl From<AdjustmentStatus> for ManualAdjustmentStatusDto {
    fn from(s: AdjustmentStatus) -> Self {
        match s {
            AdjustmentStatus::AwaitingApproval => Self::AwaitingApproval,
            AdjustmentStatus::Approved => Self::Approved,
            AdjustmentStatus::Posted => Self::Posted,
            AdjustmentStatus::Rejected => Self::Rejected,
            AdjustmentStatus::Cancelled => Self::Cancelled,
        }
    }
}

impl From<ManualAdjustmentStatusDto> for AdjustmentStatus {
    fn from(s: ManualAdjustmentStatusDto) -> Self {
        match s {
            ManualAdjustmentStatusDto::AwaitingApproval => Self::AwaitingApproval,
            ManualAdjustmentStatusDto::Approved => Self::Approved,
            ManualAdjustmentStatusDto::Posted => Self::Posted,
            ManualAdjustmentStatusDto::Rejected => Self::Rejected,
            ManualAdjustmentStatusDto::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ManualAdjustmentLineRequest {
    pub account_id: Option<Uuid>,
    /// Required on a receivable account line.
    pub customer_id: Option<Uuid>,
    /// Required on a payable account line.
    pub supplier_id: Option<Uuid>,
    pub description: Option<String>,
    /// A debit or a credit, not both: `"1500.00"`.
    pub debit: Option<String>,
    pub credit: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ManualAdjustmentRequest {
    pub branch_id: Option<Uuid>,
    /// Blank: today. Never in the future; its month must be open.
    pub date: Option<String>,
    pub description: Option<String>,
    /// The statement line set aside that this adjustment accounts for.
    pub statement_line_id: Option<Uuid>,
    /// 2 to 200 lines; debits must equal credits.
    pub lines: Vec<ManualAdjustmentLineRequest>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ManualAdjustmentLineDto {
    pub account_id: Uuid,
    pub account_code: String,
    pub account_name: String,
    pub customer_id: Option<Uuid>,
    pub customer_name: Option<String>,
    pub supplier_id: Option<Uuid>,
    pub supplier_name: Option<String>,
    pub description: Option<String>,
    /// Exactly one of debit and credit is set.
    pub debit: Option<String>,
    pub credit: Option<String>,
}

impl From<AdjustmentLine> for ManualAdjustmentLineDto {
    fn from(l: AdjustmentLine) -> Self {
        let amount = money(l.amount);
        let (debit, credit) = match l.side {
            Side::Debit => (Some(amount), None),
            Side::Credit => (None, Some(amount)),
        };
        Self {
            account_id: l.account_id.as_uuid(),
            account_code: l.account_code,
            account_name: l.account_name,
            customer_id: l.customer_id.map(|c| c.as_uuid()),
            customer_name: l.customer_name,
            supplier_id: l.supplier_id.map(|s| s.as_uuid()),
            supplier_name: l.supplier_name,
            description: l.description,
            debit,
            credit,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ManualAdjustmentDto {
    pub id: Uuid,
    /// `MA-YYYY-NNNNN`.
    pub code: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub date: String,
    pub description: String,
    pub statement_line_id: Option<Uuid>,
    pub statement_reference: Option<String>,
    pub total: String,
    pub status: ManualAdjustmentStatusDto,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub posted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub posted_at: Option<OffsetDateTime>,
    /// The ledger entry, once posted.
    pub entry_id: Option<Uuid>,
    pub entry_code: Option<String>,
    /// Empty in the list.
    pub lines: Vec<ManualAdjustmentLineDto>,
    pub version: i32,
}

impl From<Adjustment> for ManualAdjustmentDto {
    fn from(a: Adjustment) -> Self {
        Self {
            id: a.id.as_uuid(),
            code: a.code,
            branch_id: a.branch_id.as_uuid(),
            branch_name: a.branch_name,
            date: a.date.to_string(),
            description: a.description,
            statement_line_id: a.statement_line_id.map(|s| s.as_uuid()),
            statement_reference: a.statement_reference,
            total: money(a.total),
            status: a.status.into(),
            created_by: a.created_by.as_uuid(),
            created_by_name: a.created_by_name,
            created_at: a.created_at,
            decided_by: a.decided_by.map(|u| u.as_uuid()),
            decided_by_name: a.decided_by_name,
            decided_at: a.decided_at,
            decision_comment: a.decision_comment,
            posted_by_name: a.posted_by_name,
            posted_at: a.posted_at,
            entry_id: a.entry_id.map(|e| e.as_uuid()),
            entry_code: a.entry_code,
            lines: a.lines.into_iter().map(Into::into).collect(),
            version: a.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ManualAdjustmentPage {
    pub items: Vec<ManualAdjustmentDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ManualAdjustmentQuery {
    pub status: Option<ManualAdjustmentStatusDto>,
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ManualAdjustmentStepDto {
    /// Director (`finance.approve`), never the maker.
    Approve,
    /// Director: send back with a comment.
    Reject,
    /// Finance (`finance.manage`), never the approver: posts to the Adjustments journal.
    Post,
    /// Finance: withdraw before it is posted.
    Cancel,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ManualAdjustmentStepRequest {
    pub expected_version: i32,
    /// Required to send back; at most 1000 characters.
    pub comment: Option<String>,
}
