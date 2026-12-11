//! Collections (plan `finance` phase 8.5, rule 6; designs F11, F11p).
//!
//! - The worklist: customers with something overdue or a current promise open, broken or
//!   partly kept, most at stake first (overdue amount × days of the oldest overdue invoice);
//!   by assignee, home branch, broken promises only, or the oldest invoice's band. Read by
//!   `finance.collections` holders and finance readers.
//! - Each customer may be assigned to one person holding `finance.collections`.
//! - Calls are Telesales' (purpose `collections`, see [`crate::telesales`]); follow-ups are
//!   collection callbacks.
//! - Promises to pay belong to Finance: an amount by a date at most 30 days ahead, the
//!   collection call it was made in, a note. One current promise per customer: a new one
//!   replaces it. Kept, partly kept or broken comes from the customer's payments; the credit
//!   rules job stamps a broken one once and its broken-promise rule (warn by default) fires.
//! - Notes are append-only; a note may suggest a write-off (gate Q3: finance requests it).
//!
//! Recording needs `finance.collections`; every command takes an `Idempotency-Key`.

use medina_domain::finance::collections::{self as rules, OverdueBand};
use medina_domain::finance::money::Money;
use medina_domain::identity::Permission;
use medina_domain::sales::calls::{self as calls, CallPurpose};
use medina_domain::shared::ids::{BranchId, CallId, CustomerId, UserId};

use crate::context::CommandMeta;
use crate::credit_rules::today_in_nairobi;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::collections::{
    CollectionNote, CollectionsStore, Collector, NewNote, NewPromise, Promise, WorklistFilter,
    WorklistPage,
};
use crate::ports::customers::CustomerStore;
use crate::ports::telesales::TelesalesStore;
use crate::supplier_bills::require_reader;

/// Everything the collections use cases read.
pub trait CollectionStores: CollectionsStore + TelesalesStore + CustomerStore {}

impl<T> CollectionStores for T where T: CollectionsStore + TelesalesStore + CustomerStore {}

/// Records promises and notes, assigns customers, logs collection calls.
fn require_collector(p: &Principal) -> AppResult<()> {
    p.require(Permission::FinanceCollections)
}

/// Reads the worklist, promises and notes: collections staff and finance readers.
fn require_worklist(p: &Principal) -> AppResult<()> {
    require_collector(p).or_else(|_| require_reader(p))
}

async fn customer_exists<S: CustomerStore>(
    store: &S,
    p: &Principal,
    id: CustomerId,
) -> AppResult<()> {
    store
        .get_customer(p.organization_id(), id)
        .await?
        .map(|_| ())
        .ok_or(AppError::NotFound("customer"))
}

/// A collection call with the customer.
async fn collection_call<S: TelesalesStore>(
    store: &S,
    p: &Principal,
    customer: CustomerId,
    call: CallId,
) -> AppResult<()> {
    let c = store
        .get_call(p.organization_id(), call)
        .await?
        .ok_or(AppError::NotFound("call"))?;
    if c.customer_id != customer || c.purpose != CallPurpose::Collections {
        return Err(AppError::field(
            "call_id",
            "is not a collection call with this customer",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorklistQuery {
    pub assignee: Option<UserId>,
    pub branch: Option<BranchId>,
    pub broken_only: bool,
    pub band: Option<OverdueBand>,
    /// 1-500, default 100.
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

/// The collections worklist on today's date (Nairobi).
pub async fn worklist<S: CollectionStores>(
    store: &S,
    p: &Principal,
    q: &WorklistQuery,
) -> AppResult<WorklistPage> {
    require_worklist(p)?;
    let limit = q.limit.unwrap_or(100);
    if !(1..=500).contains(&limit) {
        return Err(AppError::field("limit", "must be between 1 and 500"));
    }
    store
        .worklist(
            p.organization_id(),
            &WorklistFilter {
                as_of: today_in_nairobi(),
                assignee: q.assignee,
                branch: q.branch,
                broken_only: q.broken_only,
                band: q.band,
                limit,
                offset: q.offset.unwrap_or(0),
            },
        )
        .await
}

/// The people a customer may be assigned to: active members holding `finance.collections`.
/// Read like the worklist.
pub async fn collectors<S: CollectionStores>(
    store: &S,
    p: &Principal,
) -> AppResult<Vec<Collector>> {
    require_worklist(p)?;
    store.collectors(p.organization_id()).await
}

/// Assigns the customer's collections to a person holding `finance.collections`, or to
/// nobody. Requires `finance.collections`.
pub async fn assign<S: CollectionStores>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    customer: CustomerId,
    assignee: Option<UserId>,
) -> AppResult<bool> {
    require_collector(p)?;
    customer_exists(store, p, customer).await?;
    if let Some(u) = assignee
        && !store.may_collect(p.organization_id(), u).await?
    {
        return Err(AppError::field(
            "assignee_id",
            "does not hold finance.collections",
        ));
    }
    store.assign(meta, customer, assignee).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromiseInput {
    pub customer: CustomerId,
    pub amount: String,
    /// YYYY-MM-DD: today to 30 days ahead.
    pub due_on: time::Date,
    pub call: Option<CallId>,
    pub note: Option<String>,
}

/// Records a promise to pay; the customer's current promise is replaced (superseded when
/// still open). Requires `finance.collections` and an `Idempotency-Key`.
pub async fn record_promise<S: CollectionStores>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    input: &PromiseInput,
) -> AppResult<Promise> {
    require_collector(p)?;
    customer_exists(store, p, input.customer).await?;
    let amount = Money::parse("amount", &input.amount)
        .map_err(|e| AppError::field("amount", e.to_string()))?;
    if amount.is_zero() {
        return Err(AppError::field("amount", "must be more than zero"));
    }
    let today = today_in_nairobi();
    let due_on =
        rules::check_due_on(input.due_on, today).map_err(|m| AppError::field("due_on", m))?;
    let note = calls::optional_text(input.note.as_deref(), 1000)
        .map_err(|m| AppError::field("note", m))?;
    if let Some(call) = input.call {
        collection_call(store, p, input.customer, call).await?;
    }
    store
        .record_promise(
            meta,
            &NewPromise {
                customer: input.customer,
                amount,
                promised_on: today,
                due_on,
                call: input.call,
                note,
            },
        )
        .await
}

/// The customer's promises, newest first (at most 50).
pub async fn promises<S: CollectionStores>(
    store: &S,
    p: &Principal,
    customer: CustomerId,
) -> AppResult<Vec<Promise>> {
    require_worklist(p)?;
    customer_exists(store, p, customer).await?;
    store
        .promises(p.organization_id(), customer, today_in_nairobi(), 50)
        .await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteInput {
    pub customer: CustomerId,
    pub body: String,
    pub suggests_write_off: bool,
    pub call: Option<CallId>,
}

/// Adds a note (append-only). Requires `finance.collections` and an `Idempotency-Key`.
pub async fn add_note<S: CollectionStores>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    input: &NoteInput,
) -> AppResult<CollectionNote> {
    require_collector(p)?;
    customer_exists(store, p, input.customer).await?;
    let body = calls::text(&input.body, 1, 2000).map_err(|m| AppError::field("body", m))?;
    if let Some(call) = input.call {
        collection_call(store, p, input.customer, call).await?;
    }
    store
        .add_note(
            meta,
            &NewNote {
                customer: input.customer,
                body,
                suggests_write_off: input.suggests_write_off,
                call: input.call,
            },
        )
        .await
}

/// The customer's notes, newest first (at most 100).
pub async fn notes<S: CollectionStores>(
    store: &S,
    p: &Principal,
    customer: CustomerId,
) -> AppResult<Vec<CollectionNote>> {
    require_worklist(p)?;
    customer_exists(store, p, customer).await?;
    store.notes(p.organization_id(), customer, 100).await
}
