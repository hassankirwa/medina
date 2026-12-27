//! Storage for daily closing and reconciliation (plan `finance-revision` section 7, F5;
//! migration `20261226000018_daily_closing`).

use std::future::Future;

use medina_domain::finance::daily_close::{AccountState, CashDay};
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, FinanceEntryId, FinanceJournalId, OrganizationId, UserId,
};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// One count of a day's cash; every count is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayCount {
    pub counted: Decimal,
    pub expected: Decimal,
    pub reason: Option<String>,
    pub counted_by_name: String,
    pub counted_at: OffsetDateTime,
}

/// A branch's day once its cash was counted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchDay {
    pub id: Uuid,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub day: Date,
    /// `counted`, `closed` or `reopened` (to count again).
    pub status: String,
    /// The ledger's figures when it was counted.
    pub cash: CashDay,
    pub counted: Decimal,
    pub difference_reason: Option<String>,
    pub till_stated: Option<Decimal>,
    pub till_explanation: Option<String>,
    pub gulf_explanation: Option<String>,
    pub counted_by: UserId,
    pub counted_by_name: String,
    pub counted_at: OffsetDateTime,
    pub closed_by_name: Option<String>,
    pub closed_at: Option<OffsetDateTime>,
    pub reopened_by_name: Option<String>,
    pub reopened_at: Option<OffsetDateTime>,
    pub reopen_reason: Option<String>,
    pub difference_entry_id: Option<FinanceEntryId>,
    pub version: i32,
    /// Oldest first. Empty in lists.
    pub counts: Vec<DayCount>,
}

/// Money in on one of the branch's accounts for a day: recorded in Medina, and on its
/// statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountDay {
    pub recorded: Decimal,
    /// From imported lines, once a statement reaches the day.
    pub statement: Option<Decimal>,
}

impl AccountDay {
    /// The statement's figure, or the one the branch read off the till's own phone.
    pub fn compared_with(&self, stated: Option<Decimal>) -> Option<Decimal> {
        self.statement.or(stated)
    }

    pub fn state(&self, stated: Option<Decimal>) -> AccountState {
        AccountState::of(self.recorded, self.compared_with(stated))
    }
}

/// Everything about a branch's day as it stands now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayFacts {
    pub branch_id: BranchId,
    pub branch_name: String,
    pub day: Date,
    pub record: Option<BranchDay>,
    /// The ledger now.
    pub cash: CashDay,
    pub till: AccountDay,
    pub gulf: AccountDay,
    /// The earliest earlier trading day not closed.
    pub earlier_open: Option<Date>,
    /// The branch's latest closed day.
    pub last_closed: Option<Date>,
}

/// What the branch says about its day. `None` leaves a value as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DayNotes {
    pub difference_reason: Option<String>,
    pub till_stated: Option<Decimal>,
    pub till_explanation: Option<String>,
    pub gulf_explanation: Option<String>,
}

// ---- finance's morning page ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchReconciliation {
    pub branch_id: BranchId,
    pub branch_code: String,
    pub branch_name: String,
    /// `no_trade`, `not_counted`, `counted`, `closed` or `reopened`.
    pub day_status: String,
    /// Once counted.
    pub counted: Option<Decimal>,
    pub difference: Option<Decimal>,
    pub till: AccountDay,
    pub till_stated: Option<Decimal>,
    pub gulf: AccountDay,
    /// Money in on its statements with no customer yet, up to the day.
    pub unmatched_lines: i64,
    pub unmatched_amount: Decimal,
    /// Payments recorded and overdue on the statement, not explained.
    pub not_on_statement: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explanation {
    pub reason: String,
    pub by_name: String,
    pub at: OffsetDateTime,
}

/// Something a person must look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenItem {
    /// `no_customer`, `amount_differs`, `not_on_statement`, `code_used_twice`, `transfer_late`, `refund_late`,
    /// `released_unpaid`, `not_invoiced` or `cash_with_driver`.
    pub kind: String,
    pub object_id: Uuid,
    pub branch_id: Option<BranchId>,
    pub branch_name: Option<String>,
    pub date: Date,
    pub amount: Decimal,
    /// The amount it was compared with (`amount_differs`: what was recorded).
    pub other_amount: Option<Decimal>,
    /// The code, order or transfer it is known by.
    pub reference: String,
    /// The customer, or both customers.
    pub who: Option<String>,
    pub explanation: Option<Explanation>,
}

/// Money older than these days is overdue on a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overdue {
    pub payments: Date,
    pub transfers: Date,
}

/// A branch account at the end of a month, by the ledger and by its statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementBalance {
    pub journal_id: FinanceJournalId,
    pub journal_name: String,
    pub branch_name: String,
    pub ledger_balance: Decimal,
    pub closing_balance: Option<Decimal>,
    /// Statement less ledger, now.
    pub difference: Option<Decimal>,
    pub explanation: Option<String>,
    /// The difference the explanation was given for.
    pub explained_difference: Option<Decimal>,
    pub recorded_by_name: Option<String>,
    pub recorded_at: Option<OffsetDateTime>,
}

impl StatementBalance {
    /// `missing`, `agrees`, `explained` or `differs`.
    pub fn state(&self) -> &'static str {
        match self.difference {
            None => "missing",
            Some(d) if d.is_zero() => "agrees",
            Some(d) if self.explanation.is_some() && self.explained_difference == Some(d) => {
                "explained"
            }
            Some(_) => "differs",
        }
    }

    pub fn settled(&self) -> bool {
        matches!(self.state(), "agrees" | "explained")
    }
}

pub trait DailyCloseStore: Send + Sync {
    /// `None`: no such branch.
    fn day_facts(
        &self,
        org: OrganizationId,
        branch: BranchId,
        day: Date,
    ) -> impl Future<Output = AppResult<Option<DayFacts>>> + Send;

    fn branch_day(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<BranchDay>>> + Send;

    /// Newest first, at `branches` (all when `None`).
    fn recent_days(
        &self,
        org: OrganizationId,
        branches: Option<Vec<BranchId>>,
        limit: i64,
    ) -> impl Future<Output = AppResult<Vec<BranchDay>>> + Send;

    /// Keeps the count with the ledger's figures, under the branch's cash lock.
    fn count_cash(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        day: Date,
        counted: Money,
        reason: Option<&str>,
    ) -> impl Future<Output = AppResult<BranchDay>> + Send;

    fn note_day(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        notes: &DayNotes,
    ) -> impl Future<Output = AppResult<BranchDay>> + Send;

    /// Checks the day again under the lock, posts the difference and closes it.
    fn close_day(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<BranchDay>> + Send;

    /// Reverses the difference and asks for a new count. The branch's latest closed day only.
    fn reopen_day(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<BranchDay>> + Send;

    fn reconciliation(
        &self,
        org: OrganizationId,
        day: Date,
        overdue: Overdue,
    ) -> impl Future<Output = AppResult<(Vec<BranchReconciliation>, Vec<OpenItem>)>> + Send;

    /// `NOT_FOUND` when nothing of the kind is open for the object.
    fn explain(
        &self,
        meta: &CommandMeta,
        kind: &str,
        object: Uuid,
        reason: &str,
        day: Date,
        overdue: Overdue,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// Each branch till and Gulf account that moved in the month.
    fn statement_balances(
        &self,
        org: OrganizationId,
        month: Date,
    ) -> impl Future<Output = AppResult<Vec<StatementBalance>>> + Send;

    fn record_statement_balance(
        &self,
        meta: &CommandMeta,
        journal: FinanceJournalId,
        month: Date,
        closing: Decimal,
        explanation: Option<&str>,
    ) -> impl Future<Output = AppResult<StatementBalance>> + Send;
}
