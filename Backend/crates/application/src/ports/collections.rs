//! Collections store (plan `finance` phase 8.5, rule 6; designs F11, F11p, F10b): the
//! worklist, who works each customer, promises to pay, append-only notes, and the reads of the
//! credit profile (payment behaviour, the rules' state, hold history). Sums are worked in the
//! database's `numeric` and come back as money.

use medina_domain::finance::collections::{OverdueBand, PromiseStatus};
use medina_domain::finance::credit_control::Finding;
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CallId, CollectionNoteId, CustomerId, OrganizationId, PaymentPromiseId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// A promise to pay, with what was paid against it and where it stands on the day read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Promise {
    pub id: PaymentPromiseId,
    pub customer_id: CustomerId,
    pub amount: Money,
    pub promised_on: Date,
    pub due_on: Date,
    /// Payments not reversed dated from `promised_on` to `due_on` (or the day read, before).
    pub paid: Money,
    pub status: PromiseStatus,
    pub call_id: Option<CallId>,
    pub note: Option<String>,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// When the credit rules found it broken (or partly kept).
    #[serde(with = "time::serde::rfc3339::option")]
    pub broken_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CollectionNote {
    pub id: CollectionNoteId,
    pub customer_id: CustomerId,
    pub body: String,
    pub suggests_write_off: bool,
    pub call_id: Option<CallId>,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// One customer on the collections worklist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorklistRow {
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub status: String,
    pub status_source: String,
    pub home_branch_id: Option<BranchId>,
    pub home_branch_name: Option<String>,
    /// Open invoices past due (balance due).
    pub overdue: Money,
    /// Days past due of the oldest overdue invoice; `None` when nothing is overdue.
    pub oldest_days: Option<i32>,
    pub assignee_id: Option<UserId>,
    /// The customer's current promise.
    pub promise: Option<Promise>,
    /// A write-off waits for the director.
    pub write_off_requested: bool,
    /// The latest collection call.
    pub last_call_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorklistFilter {
    pub as_of: Date,
    pub assignee: Option<UserId>,
    /// The customers' home branch.
    pub branch: Option<BranchId>,
    /// Only customers whose current promise is broken or partly kept.
    pub broken_only: bool,
    /// The oldest overdue invoice's band.
    pub band: Option<OverdueBand>,
    pub limit: u32,
    pub offset: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorklistPage {
    pub items: Vec<WorklistRow>,
    /// Every row matching the filter.
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPromise {
    pub customer: CustomerId,
    pub amount: Money,
    /// Today in Nairobi.
    pub promised_on: Date,
    pub due_on: Date,
    pub call: Option<CallId>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewNote {
    pub customer: CustomerId,
    pub body: String,
    pub suggests_write_off: bool,
    pub call: Option<CallId>,
}

/// The latest payment of a customer, a bounced (reversed) one included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastPayment {
    pub id: Uuid,
    /// RCP-2026-00889.
    pub document: String,
    pub date: Date,
    pub amount: Money,
    pub method: String,
    pub bounced_at: Option<OffsetDateTime>,
}

/// The oldest open invoice past due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldestOverdue {
    pub document: String,
    pub due_date: Date,
    pub days: i64,
    pub balance_due: Money,
}

/// How a customer pays, over the months looked at (the suggested limit's `months` setting, 12
/// without one) to `as_of`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentBehaviour {
    /// Whole months since the first invoice, up to the months looked at.
    pub months_of_history: i64,
    /// Invoiced (gross) in the months looked at.
    pub invoiced: Money,
    /// Days from invoice to the payment matched to it, weighted by the amount matched, over
    /// the months looked at.
    pub average_days_to_pay: Option<Decimal>,
    /// Invoices due in the months looked at.
    pub invoices_due: i64,
    /// Of those, settled after the due date or still open past it.
    pub paid_late: i64,
    pub last_payment: Option<LastPayment>,
    pub oldest_overdue: Option<OldestOverdue>,
}

/// What the credit rules found on their last run of the customer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRuleState {
    pub as_of: Date,
    pub evaluated_at: OffsetDateTime,
    pub exempt: bool,
    pub holds: Vec<Finding>,
    pub warnings: Vec<Finding>,
    pub waived: Vec<Finding>,
}

/// One change of the customer's status, by a person or the credit rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusChange {
    pub from_status: String,
    pub to_status: String,
    pub source: String,
    pub reason: String,
    pub changed_by: Option<UserId>,
    /// `service:credit-rules` when the rules changed it.
    pub actor_label: Option<String>,
    pub changed_at: OffsetDateTime,
}

/// A person who may take collections (holds `finance.collections`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collector {
    pub user_id: UserId,
    pub name: String,
}

pub trait CollectionsStore: Send + Sync {
    /// Active members of the organization holding `finance.collections`, by name.
    fn collectors(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<Collector>>> + Send;

    /// Customers with something overdue on `as_of` or a current promise open, broken or
    /// partly kept; most at stake first (overdue × days of the oldest).
    fn worklist(
        &self,
        organization: OrganizationId,
        filter: &WorklistFilter,
    ) -> impl Future<Output = AppResult<WorklistPage>> + Send;

    /// Assigns the customer to a person (`None`: nobody), audited; `false` when nothing
    /// changed.
    fn assign(
        &self,
        meta: &CommandMeta,
        customer: CustomerId,
        assignee: Option<UserId>,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// Records a promise; the customer's current one is replaced (and superseded when still
    /// open on `promised_on`). Under the current promise's lock.
    fn record_promise(
        &self,
        meta: &CommandMeta,
        promise: &NewPromise,
    ) -> impl Future<Output = AppResult<Promise>> + Send;

    /// The customer's promises, newest first, as they stand on `as_of`.
    fn promises(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        as_of: Date,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<Promise>>> + Send;

    fn add_note(
        &self,
        meta: &CommandMeta,
        note: &NewNote,
    ) -> impl Future<Output = AppResult<CollectionNote>> + Send;

    /// Newest first.
    fn notes(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<CollectionNote>>> + Send;

    fn payment_behaviour(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        as_of: Date,
        months: i64,
    ) -> impl Future<Output = AppResult<PaymentBehaviour>> + Send;

    fn rule_state(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<Option<StoredRuleState>>> + Send;

    /// Newest first.
    fn status_history(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<StatusChange>>> + Send;
}
