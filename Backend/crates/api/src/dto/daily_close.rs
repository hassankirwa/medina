//! Daily closing, reconciliation and money moved between Medina's own accounts (plan
//! `finance-revision` section 7, F5).

use medina_application::daily_close::{Blocker, DayView, Reconciliation};
use medina_application::ports::daily_close::{
    AccountDay, BranchDay, BranchReconciliation, DayCount, OpenItem, StatementBalance,
};
use medina_application::ports::money_transfers::{MoneyTransfer, TransferLine};
use medina_domain::finance::daily_close::CashDay;
use medina_domain::shared::amount::Decimal;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

fn money(d: Decimal) -> String {
    format!("{d:.2}")
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct BranchDayQuery {
    pub branch_id: Uuid,
    /// `YYYY-MM-DD`; today when not given.
    pub day: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RecentDaysQuery {
    pub branch_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReconciliationQuery {
    /// `YYYY-MM-DD`; yesterday when not given.
    pub day: Option<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatementBalancesQuery {
    /// `YYYY-MM`.
    pub month: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MoneyTransfersQuery {
    pub branch_id: Option<Uuid>,
    /// Only those in transit or with a statement line still to match.
    #[serde(default)]
    pub open: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CountCashRequest {
    pub branch_id: Uuid,
    /// Today when not given.
    pub day: Option<String>,
    /// What is in the till, KES.
    #[schema(example = "12500.00")]
    pub counted: String,
    /// Needed when the day was counted before.
    pub reason: Option<String>,
}

/// Values not sent stay as they are.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NoteBranchDayRequest {
    pub expected_version: i32,
    pub difference_reason: Option<String>,
    /// Money in for the day as the till's own phone shows it, KES.
    pub till_stated: Option<String>,
    pub till_explanation: Option<String>,
    pub gulf_explanation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CloseBranchDayRequest {
    pub expected_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReopenBranchDayRequest {
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ExplainItemRequest {
    /// The open item's kind (not `no_customer`, which is matched or set aside).
    pub kind: String,
    pub object_id: Uuid,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StatementBalanceRequest {
    pub journal_id: Uuid,
    /// `YYYY-MM`.
    pub month: String,
    /// What the statement says the account held at the end of the month, KES.
    pub closing_balance: String,
    /// Needed when it is not what the ledger has.
    pub explanation: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BankCashRequest {
    pub branch_id: Uuid,
    pub amount: String,
    /// The deposit slip's number.
    pub reference: String,
    /// Today when not given.
    pub day: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MoneyTransferRequest {
    pub from_journal_id: Uuid,
    pub to_journal_id: Uuid,
    /// What arrives, KES.
    pub amount: String,
    /// Taken on top of it; goes to Bank charges.
    pub charge: Option<String>,
    pub day: Option<String>,
    /// The M-Pesa or bank reference: a statement line carrying it is matched by itself.
    pub reference: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MatchTransferLineRequest {
    pub expected_version: i32,
    pub line_id: Uuid,
    pub line_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UnmatchTransferLineRequest {
    pub expected_version: i32,
    pub line_id: Uuid,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CancelMoneyTransferRequest {
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CashDayDto {
    pub opening: String,
    pub received: String,
    /// Given back to customers.
    pub returned: String,
    pub banked: String,
    /// Suppliers paid in cash (below zero) and adjustments.
    pub other: String,
    pub expected: String,
}

impl From<CashDay> for CashDayDto {
    fn from(c: CashDay) -> Self {
        Self {
            opening: money(c.opening),
            received: money(c.received),
            returned: money(c.returned),
            banked: money(c.banked),
            other: money(c.other),
            expected: money(c.expected()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AccountDayDto {
    /// Money in recorded in Medina.
    pub recorded: String,
    /// On the imported statement, once it reaches the day.
    pub statement: Option<String>,
    /// `agrees`, `differs` or `no_statement`.
    pub state: String,
}

fn account(a: AccountDay, stated: Option<Decimal>) -> AccountDayDto {
    AccountDayDto {
        recorded: money(a.recorded),
        statement: a.statement.map(money),
        state: a.state(stated).as_str().to_owned(),
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DayCountDto {
    pub counted: String,
    pub expected: String,
    pub reason: Option<String>,
    pub counted_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub counted_at: OffsetDateTime,
}

impl From<DayCount> for DayCountDto {
    fn from(c: DayCount) -> Self {
        Self {
            counted: money(c.counted),
            expected: money(c.expected),
            reason: c.reason,
            counted_by_name: c.counted_by_name,
            counted_at: c.counted_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BranchDayDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub day: Date,
    /// `counted`, `closed` or `reopened` (to count again).
    pub status: String,
    pub cash: CashDayDto,
    pub counted: String,
    /// Counted less expected: below zero is short.
    pub difference: String,
    pub difference_reason: Option<String>,
    pub till_stated: Option<String>,
    pub till_explanation: Option<String>,
    pub gulf_explanation: Option<String>,
    pub counted_by: Uuid,
    pub counted_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub counted_at: OffsetDateTime,
    pub closed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
    pub reopened_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub reopened_at: Option<OffsetDateTime>,
    pub reopen_reason: Option<String>,
    /// The journal entry of the cash difference.
    pub difference_entry_id: Option<Uuid>,
    pub version: i32,
    /// Every count, oldest first. Empty in lists.
    pub counts: Vec<DayCountDto>,
}

impl From<BranchDay> for BranchDayDto {
    fn from(d: BranchDay) -> Self {
        Self {
            id: d.id,
            branch_id: d.branch_id.as_uuid(),
            branch_name: d.branch_name,
            day: d.day,
            status: d.status,
            difference: money(d.cash.difference(d.counted)),
            cash: d.cash.into(),
            counted: money(d.counted),
            difference_reason: d.difference_reason,
            till_stated: d.till_stated.map(money),
            till_explanation: d.till_explanation,
            gulf_explanation: d.gulf_explanation,
            counted_by: d.counted_by.as_uuid(),
            counted_by_name: d.counted_by_name,
            counted_at: d.counted_at,
            closed_by_name: d.closed_by_name,
            closed_at: d.closed_at,
            reopened_by_name: d.reopened_by_name,
            reopened_at: d.reopened_at,
            reopen_reason: d.reopen_reason,
            difference_entry_id: d.difference_entry_id.map(|e| e.as_uuid()),
            version: d.version,
            counts: d.counts.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DayBlockerDto {
    /// `NOT_COUNTED`, `EARLIER_DAY_OPEN`, `CASH_MOVED`, `DIFFERENCE_REASON`, `SAME_PERSON`,
    /// `TILL_DIFFERS`, `TILL_NOT_COMPARED` or `GULF_DIFFERS`.
    pub code: String,
    pub message: String,
}

impl From<Blocker> for DayBlockerDto {
    fn from(b: Blocker) -> Self {
        Self {
            code: b.code.to_owned(),
            message: b.message,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BranchDayViewDto {
    pub branch_id: Uuid,
    pub branch_name: String,
    pub day: Date,
    /// Once counted.
    pub record: Option<BranchDayDto>,
    /// What the till should hold. Not shown until it is counted.
    pub cash: Option<CashDayDto>,
    pub till: AccountDayDto,
    pub gulf: AccountDayDto,
    pub last_closed: Option<Date>,
    /// What stands between the day and closing it, for the person asking.
    pub blockers: Vec<DayBlockerDto>,
    pub can_count: bool,
    pub can_close: bool,
}

impl From<DayView> for BranchDayViewDto {
    fn from(v: DayView) -> Self {
        let f = v.facts;
        // A day reopened is counted blind again: its last figures would give the answer away.
        let record = f.record.filter(|r| r.status != "reopened");
        let stated = record.as_ref().and_then(|r| r.till_stated);
        Self {
            branch_id: f.branch_id.as_uuid(),
            branch_name: f.branch_name,
            day: f.day,
            till: account(f.till, stated),
            gulf: account(f.gulf, None),
            record: record.map(Into::into),
            cash: v.cash.map(Into::into),
            last_closed: f.last_closed,
            blockers: v.blockers.into_iter().map(Into::into).collect(),
            can_count: v.can_count,
            can_close: v.can_close,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BranchReconciliationDto {
    pub branch_id: Uuid,
    pub branch_code: String,
    pub branch_name: String,
    /// `no_trade`, `not_counted`, `counted`, `closed` or `reopened`.
    pub day_status: String,
    pub counted: Option<String>,
    pub difference: Option<String>,
    pub till: AccountDayDto,
    pub gulf: AccountDayDto,
    /// Money in on its statements with no customer, up to the day.
    pub unmatched_lines: i64,
    pub unmatched_amount: String,
    /// Payments recorded, overdue on the statement and not explained.
    pub not_on_statement: i64,
}

impl From<BranchReconciliation> for BranchReconciliationDto {
    fn from(b: BranchReconciliation) -> Self {
        Self {
            branch_id: b.branch_id.as_uuid(),
            branch_code: b.branch_code,
            branch_name: b.branch_name,
            day_status: b.day_status,
            counted: b.counted.map(money),
            difference: b.difference.map(money),
            till: account(b.till, b.till_stated),
            gulf: account(b.gulf, None),
            unmatched_lines: b.unmatched_lines,
            unmatched_amount: money(b.unmatched_amount),
            not_on_statement: b.not_on_statement,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReconciliationItemDto {
    /// `no_customer`, `amount_differs`, `not_on_statement`, `code_used_twice`,
    /// `transfer_late`, `refund_late`, `released_unpaid`, `not_invoiced` or `cash_with_driver`.
    pub kind: String,
    /// The statement line, payment, transfer, refund, release, order or delivery stop.
    pub object_id: Uuid,
    pub branch_id: Option<Uuid>,
    pub branch_name: Option<String>,
    pub date: Date,
    pub amount: String,
    /// `amount_differs`: what Medina recorded.
    pub other_amount: Option<String>,
    pub reference: String,
    pub who: Option<String>,
    pub explanation: Option<String>,
    pub explained_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub explained_at: Option<OffsetDateTime>,
}

impl From<OpenItem> for ReconciliationItemDto {
    fn from(i: OpenItem) -> Self {
        let (explanation, by, at) = match i.explanation {
            Some(e) => (Some(e.reason), Some(e.by_name), Some(e.at)),
            None => (None, None, None),
        };
        Self {
            kind: i.kind,
            object_id: i.object_id,
            branch_id: i.branch_id.map(|b| b.as_uuid()),
            branch_name: i.branch_name,
            date: i.date,
            amount: money(i.amount),
            other_amount: i.other_amount.map(money),
            reference: i.reference,
            who: i.who,
            explanation,
            explained_by_name: by,
            explained_at: at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DailyReconciliationDto {
    pub day: Date,
    pub branches: Vec<BranchReconciliationDto>,
    /// Not explained first, then oldest first.
    pub items: Vec<ReconciliationItemDto>,
}

impl From<Reconciliation> for DailyReconciliationDto {
    fn from(r: Reconciliation) -> Self {
        Self {
            day: r.day,
            branches: r.branches.into_iter().map(Into::into).collect(),
            items: r.items.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementBalanceDto {
    pub journal_id: Uuid,
    pub journal_name: String,
    pub branch_name: String,
    pub ledger_balance: String,
    pub closing_balance: Option<String>,
    /// Statement less ledger, now.
    pub difference: Option<String>,
    pub explanation: Option<String>,
    /// `missing`, `agrees`, `explained` or `differs` (also when the ledger changed after the
    /// explanation).
    pub state: String,
    pub recorded_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub recorded_at: Option<OffsetDateTime>,
}

impl From<StatementBalance> for StatementBalanceDto {
    fn from(b: StatementBalance) -> Self {
        Self {
            state: b.state().to_owned(),
            journal_id: b.journal_id.as_uuid(),
            journal_name: b.journal_name,
            branch_name: b.branch_name,
            ledger_balance: money(b.ledger_balance),
            closing_balance: b.closing_balance.map(money),
            difference: b.difference.map(money),
            explanation: b.explanation,
            recorded_by_name: b.recorded_by_name,
            recorded_at: b.recorded_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MoneyTransferLineDto {
    /// `out` or `in`.
    pub side: String,
    pub line_id: Uuid,
    pub line_version: i32,
    pub date: Date,
    pub reference: String,
    pub details: Option<String>,
    pub amount: String,
}

impl From<TransferLine> for MoneyTransferLineDto {
    fn from(l: TransferLine) -> Self {
        Self {
            side: l.side.as_str().to_owned(),
            line_id: l.line_id.as_uuid(),
            line_version: l.line_version,
            date: l.date,
            reference: l.reference,
            details: l.details,
            amount: money(l.amount),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MoneyTransferDto {
    pub id: Uuid,
    #[schema(example = "TRF-2026-00001")]
    pub code: String,
    /// `banking` (cash taken to the bank) or `transfer`.
    pub kind: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub from_journal_id: Uuid,
    pub from_name: String,
    /// Cash has no statement: only the arrival is matched.
    pub from_cash: bool,
    pub to_journal_id: Uuid,
    pub to_name: String,
    pub amount: String,
    pub charge: String,
    pub sent_on: Date,
    pub reference: Option<String>,
    pub note: Option<String>,
    /// `in_transit`, `arrived` or `cancelled`.
    pub status: String,
    pub arrived_on: Option<Date>,
    pub recorded_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub recorded_at: OffsetDateTime,
    pub cancel_reason: Option<String>,
    pub version: i32,
    /// The statement lines matched to it.
    pub lines: Vec<MoneyTransferLineDto>,
    /// Open statement lines that may be it: finance confirms.
    pub suggestions: Vec<MoneyTransferLineDto>,
}

impl From<MoneyTransfer> for MoneyTransferDto {
    fn from(t: MoneyTransfer) -> Self {
        Self {
            id: t.id,
            code: t.code,
            kind: t.kind,
            branch_id: t.branch_id.as_uuid(),
            branch_name: t.branch_name,
            from_journal_id: t.from_journal_id.as_uuid(),
            from_name: t.from_name,
            from_cash: t.from_cash,
            to_journal_id: t.to_journal_id.as_uuid(),
            to_name: t.to_name,
            amount: money(t.amount),
            charge: money(t.charge),
            sent_on: t.sent_on,
            reference: t.reference,
            note: t.note,
            status: t.status,
            arrived_on: t.arrived_on,
            recorded_by_name: t.recorded_by_name,
            recorded_at: t.recorded_at,
            cancel_reason: t.cancel_reason,
            version: t.version,
            lines: t.lines.into_iter().map(Into::into).collect(),
            suggestions: t.suggestions.into_iter().map(Into::into).collect(),
        }
    }
}
