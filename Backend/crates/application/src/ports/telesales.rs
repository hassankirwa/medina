//! Telesales store (plan `sales-orders`, phase 4): call records and callbacks.
//!
//! Each command is one transaction: claim the idempotency key, lock the row, check its version
//! and status, write, audit, store the result.

use medina_domain::sales::calls::{
    CallDirection, CallOutcome, CallPurpose, CallStatus, CallbackStatus,
};
use medina_domain::shared::ids::{
    BranchId, CallId, CallbackId, CustomerId, OrganizationId, SalesOrderId, UserId,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::CommandMeta;
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Call {
    pub id: CallId,
    pub number: i32,
    pub site_id: BranchId,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub purpose: CallPurpose,
    pub direction: CallDirection,
    pub phone: Option<String>,
    pub agent_id: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
    pub duration_seconds: Option<i32>,
    pub status: CallStatus,
    pub outcome: Option<CallOutcome>,
    pub notes: Option<String>,
    pub order_id: Option<SalesOrderId>,
    /// SO-00001 of the linked order.
    pub order_number: Option<i32>,
    pub callback_id: Option<CallbackId>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Callback {
    pub id: CallbackId,
    pub site_id: BranchId,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub purpose: CallPurpose,
    pub assignee_id: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub due_at: OffsetDateTime,
    pub reason: String,
    pub status: CallbackStatus,
    pub outcome: Option<String>,
    pub source_call_id: Option<CallId>,
    pub completed_call_id: Option<CallId>,
    pub next_callback_id: Option<CallbackId>,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub closed_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCall {
    pub site: BranchId,
    pub customer: CustomerId,
    pub purpose: CallPurpose,
    pub direction: CallDirection,
    pub phone: Option<String>,
    /// For a call already made; now when absent.
    pub started_at: Option<OffsetDateTime>,
    pub callback: Option<CallbackId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndCall {
    pub expected_version: i32,
    pub outcome: CallOutcome,
    pub notes: Option<String>,
    pub order: Option<SalesOrderId>,
    /// From start to now when absent.
    pub duration_seconds: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCallback {
    pub site: BranchId,
    pub customer: CustomerId,
    pub purpose: CallPurpose,
    pub assignee: UserId,
    pub due_at: OffsetDateTime,
    pub reason: String,
    pub source_call: Option<CallId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackChange {
    pub expected_version: i32,
    pub assignee: UserId,
    pub due_at: OffsetDateTime,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompleteCallback {
    pub expected_version: i32,
    pub outcome: String,
    pub call: Option<CallId>,
    /// The next callback, scheduled in the same transaction.
    pub next: Option<NewCallback>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallFilter {
    pub customer: Option<CustomerId>,
    pub agent: Option<UserId>,
    pub site: Option<BranchId>,
    pub purpose: Option<CallPurpose>,
    /// The sites the caller reads (set by the use case).
    pub visible: Vec<BranchId>,
    /// Collection calls are read at every site (a `finance.collections` holder; set by the
    /// use case).
    pub collections_anywhere: bool,
    /// Calls numbered below this (paging, newest first).
    pub before: Option<i32>,
    pub limit: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallbackFilter {
    pub customer: Option<CustomerId>,
    pub assignee: Option<UserId>,
    pub site: Option<BranchId>,
    /// Only open and in-progress (`true`), only closed (`false`), or all.
    pub open: Option<bool>,
    /// Due before this time.
    pub due_before: Option<OffsetDateTime>,
    pub purpose: Option<CallPurpose>,
    pub visible: Vec<BranchId>,
    /// Collection callbacks are read at every site (set by the use case).
    pub collections_anywhere: bool,
    pub limit: u32,
}

pub trait TelesalesStore: Send + Sync {
    /// Starts a call record (CALL-00001); one in progress per agent (`CALL_IN_PROGRESS`).
    fn start_call(
        &self,
        meta: &CommandMeta,
        call: &NewCall,
    ) -> impl Future<Output = AppResult<Call>> + Send;

    /// Ends the agent's call at its version, linking an order of the same customer.
    fn end_call(
        &self,
        meta: &CommandMeta,
        id: CallId,
        end: &EndCall,
    ) -> impl Future<Output = AppResult<Call>> + Send;

    fn get_call(
        &self,
        org: OrganizationId,
        id: CallId,
    ) -> impl Future<Output = AppResult<Option<Call>>> + Send;

    /// Newest first.
    fn list_calls(
        &self,
        org: OrganizationId,
        filter: &CallFilter,
    ) -> impl Future<Output = AppResult<Vec<Call>>> + Send;

    fn create_callback(
        &self,
        meta: &CommandMeta,
        callback: &NewCallback,
    ) -> impl Future<Output = AppResult<Callback>> + Send;

    /// Reschedules or reassigns an open callback at its version.
    fn change_callback(
        &self,
        meta: &CommandMeta,
        id: CallbackId,
        change: &CallbackChange,
    ) -> impl Future<Output = AppResult<Callback>> + Send;

    /// open → in progress.
    fn start_callback(
        &self,
        meta: &CommandMeta,
        id: CallbackId,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<Callback>> + Send;

    fn complete_callback(
        &self,
        meta: &CommandMeta,
        id: CallbackId,
        complete: &CompleteCallback,
    ) -> impl Future<Output = AppResult<Callback>> + Send;

    fn cancel_callback(
        &self,
        meta: &CommandMeta,
        id: CallbackId,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<Callback>> + Send;

    fn get_callback(
        &self,
        org: OrganizationId,
        id: CallbackId,
    ) -> impl Future<Output = AppResult<Option<Callback>>> + Send;

    /// Earliest due first.
    fn list_callbacks(
        &self,
        org: OrganizationId,
        filter: &CallbackFilter,
    ) -> impl Future<Output = AppResult<Vec<Callback>>> + Send;

    /// Whether `user` is an active member holding `sales.callback.manage` at `site`.
    fn may_take_callbacks(
        &self,
        org: OrganizationId,
        user: UserId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// Whether `user` is an active member of the organization holding `finance.collections`.
    fn may_collect(
        &self,
        org: OrganizationId,
        user: UserId,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// The end of today at `site`, in its own time zone.
    fn end_of_day_at(
        &self,
        org: OrganizationId,
        site: BranchId,
    ) -> impl Future<Output = AppResult<OffsetDateTime>> + Send;
}
