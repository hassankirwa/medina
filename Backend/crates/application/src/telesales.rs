//! Telesales (plan `sales-orders`, phase 4; rule 10): call records and callbacks, entered by
//! hand (PRD FR-06), and the agent's call desk (T1).
//!
//! Everything is done with `sales.callback.manage` at the call's or callback's site (telesales
//! agents, sales supervisors, heads of branch); the customer must be readable
//! (`customers.read`). Orders taken in a call are ordinary sales orders (rule 7: telesales sell
//! from the sites their branch grants allow, the main warehouse by default, BD-27); a call only
//! links to one. A caller who is not yet a customer is created as one first (Q4: no prospects).
//! Only the agent on a call ends it. A callback's assignee must hold `sales.callback.manage` at
//! its site.
//!
//! Collections (plan `finance` phase 8.5, rule 6): a call or callback with purpose
//! `collections` is logged by a holder of `finance.collections` (organization-wide: finance
//! officers, telesales agents, sales supervisors) at the customer's home branch, never takes an
//! order, and is read by every `finance.collections` holder as well as those who work calls at
//! its site. A collection callback's assignee must hold `finance.collections`.

use medina_domain::identity::Permission;
use medina_domain::sales::calls::{
    self as rules, CallDirection, CallOutcome, CallPurpose, CallStatus, CallbackStatus,
    DUE_NOW_MINUTES, MAX_BACKDATE_DAYS, MAX_CALLBACK_DAYS,
};
use medina_domain::shared::ids::{BranchId, CallId, CallbackId, CustomerId, SalesOrderId, UserId};
use time::{Duration, OffsetDateTime};

use crate::context::CommandMeta;
use crate::customers::get_customer;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::customers::CustomerStore;
use crate::ports::store::OrganizationStore;
use crate::ports::telesales::{
    Call, CallFilter, Callback, CallbackChange, CallbackFilter, CompleteCallback, EndCall, NewCall,
    NewCallback, TelesalesStore,
};

/// Everything the telesales use cases read.
pub trait TelesalesStores: TelesalesStore + CustomerStore + OrganizationStore {}

impl<T> TelesalesStores for T where T: TelesalesStore + CustomerStore + OrganizationStore {}

/// Whether the principal works calls and callbacks at `site`.
pub fn works_at(principal: &Principal, site: BranchId) -> bool {
    principal
        .require_at(Permission::CallbackManage, site)
        .is_ok()
}

/// Whether the principal logs collection calls and promises (`finance.collections`).
pub fn collects(principal: &Principal) -> bool {
    principal.require(Permission::FinanceCollections).is_ok()
}

/// Whether the caller reads a call or callback of `purpose` at `site`.
fn reads(principal: &Principal, purpose: CallPurpose, site: BranchId) -> bool {
    works_at(principal, site) || (purpose == CallPurpose::Collections && collects(principal))
}

/// Checks the caller may log a call or callback of `purpose` with `customer` at `site`.
async fn may_log<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    purpose: CallPurpose,
    customer: CustomerId,
    site: BranchId,
    prefix: &str,
) -> AppResult<()> {
    match purpose {
        CallPurpose::Sales => {
            principal.require_at(Permission::CallbackManage, site)?;
            get_customer(store, principal, customer).await?;
        }
        CallPurpose::Collections => {
            principal.require(Permission::FinanceCollections)?;
            let c = get_customer(store, principal, customer).await?;
            if c.home_branch_id != Some(site) {
                return Err(AppError::field(
                    format!("{prefix}site_id"),
                    "collection calls are logged at the customer's home branch",
                ));
            }
        }
    }
    Ok(())
}

/// The sites where the caller works calls, and whether they read collection calls anywhere.
async fn reach<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<(Vec<BranchId>, bool)> {
    let collections = collects(principal);
    let sites: Vec<BranchId> = store
        .list_branches(principal.organization_id())
        .await?
        .iter()
        .filter(|b| works_at(principal, b.id))
        .map(|b| b.id)
        .collect();
    if sites.is_empty() && !collections {
        return Err(AppError::Forbidden(
            "calls and callbacks need sales.callback.manage at a site or finance.collections"
                .into(),
        ));
    }
    Ok((sites, collections))
}

async fn visible<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<BranchId>> {
    let visible: Vec<BranchId> = store
        .list_branches(principal.organization_id())
        .await?
        .iter()
        .filter(|b| works_at(principal, b.id))
        .map(|b| b.id)
        .collect();
    if visible.is_empty() {
        return Err(AppError::Forbidden(
            "calls and callbacks need sales.callback.manage at a site".into(),
        ));
    }
    Ok(visible)
}

fn field<T>(name: &str, r: Result<T, String>) -> AppResult<T> {
    r.map_err(|m| AppError::field(name, m))
}

fn check_limit(limit: u32, max: u32) -> AppResult<()> {
    if (1..=max).contains(&limit) {
        Ok(())
    } else {
        Err(AppError::field(
            "limit",
            format!("must be between 1 and {max}"),
        ))
    }
}

// ---------------------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallInput {
    pub site: BranchId,
    pub customer: CustomerId,
    pub purpose: CallPurpose,
    pub direction: CallDirection,
    pub phone: Option<String>,
    pub started_at: Option<OffsetDateTime>,
    pub callback: Option<CallbackId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndInput {
    pub expected_version: i32,
    pub outcome: CallOutcome,
    pub notes: Option<String>,
    pub order: Option<SalesOrderId>,
    pub duration_seconds: Option<i32>,
}

/// Starts a call record at `site` (one in progress per agent: `CALL_IN_PROGRESS`).
pub async fn start_call<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    input: &CallInput,
) -> AppResult<Call> {
    may_log(
        store,
        principal,
        input.purpose,
        input.customer,
        input.site,
        "",
    )
    .await?;
    let phone = field("phone", rules::optional_text(input.phone.as_deref(), 40))?;
    let now = OffsetDateTime::now_utc();
    if let Some(at) = input.started_at {
        if at > now + Duration::minutes(1) {
            return Err(AppError::field("started_at", "is in the future"));
        }
        if at < now - Duration::days(MAX_BACKDATE_DAYS) {
            return Err(AppError::field(
                "started_at",
                format!("may be at most {MAX_BACKDATE_DAYS} days ago"),
            ));
        }
    }
    if let Some(cb) = input.callback {
        let c = load_callback(store, principal, cb).await?;
        if c.customer_id != input.customer {
            return Err(AppError::field("callback_id", "is for another customer"));
        }
    }
    store
        .start_call(
            meta,
            &NewCall {
                site: input.site,
                customer: input.customer,
                purpose: input.purpose,
                direction: input.direction,
                phone,
                started_at: input.started_at,
                callback: input.callback,
            },
        )
        .await
}

/// Ends the caller's own call with an outcome; `order_taken` needs the order (same customer).
pub async fn end_call<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: CallId,
    input: &EndInput,
) -> AppResult<Call> {
    let call = get_call(store, principal, id).await?;
    if call.agent_id != principal.user_id {
        return Err(AppError::Forbidden(
            "only the agent on the call ends it".into(),
        ));
    }
    if call.status != CallStatus::InProgress {
        return Err(AppError::InvalidState(format!(
            "{} has already ended",
            rules::call_code(call.number)
        )));
    }
    if call.purpose == CallPurpose::Collections
        && (input.outcome == CallOutcome::OrderTaken || input.order.is_some())
    {
        return Err(AppError::field(
            "outcome",
            "a collection call takes no order",
        ));
    }
    if input.outcome == CallOutcome::OrderTaken && input.order.is_none() {
        return Err(AppError::field(
            "order_id",
            "is required when an order was taken",
        ));
    }
    let notes = field("notes", rules::optional_text(input.notes.as_deref(), 2000))?;
    let duration = input
        .duration_seconds
        .map(|d| field("duration_seconds", rules::duration(d)))
        .transpose()?;
    store
        .end_call(
            meta,
            id,
            &EndCall {
                expected_version: input.expected_version,
                outcome: input.outcome,
                notes,
                order: input.order,
                duration_seconds: duration,
            },
        )
        .await
}

pub async fn get_call<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    id: CallId,
) -> AppResult<Call> {
    let call = store
        .get_call(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("call"))?;
    if !reads(principal, call.purpose, call.site_id) {
        return Err(AppError::NotFound("call"));
    }
    Ok(call)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallPage {
    pub items: Vec<Call>,
    pub next_before: Option<i32>,
}

/// Calls at the sites where the caller works calls, newest first.
pub async fn list_calls<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    mut filter: CallFilter,
    mine: bool,
) -> AppResult<CallPage> {
    check_limit(filter.limit, 200)?;
    let (visible, collections) = reach(store, principal).await?;
    if filter.site.is_some_and(|s| !visible.contains(&s)) && !collections {
        return Err(AppError::NotFound("branch"));
    }
    if let Some(c) = filter.customer {
        get_customer(store, principal, c).await?;
    }
    if mine {
        filter.agent = Some(principal.user_id);
    }
    filter.visible = visible;
    filter.collections_anywhere = collections;
    let limit = filter.limit as usize;
    filter.limit += 1;
    let mut items = store
        .list_calls(principal.organization_id(), &filter)
        .await?;
    let next_before = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|c| c.number)
    } else {
        None
    };
    Ok(CallPage { items, next_before })
}

// ---------------------------------------------------------------------------------------
// Callbacks
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackInput {
    pub site: BranchId,
    pub customer: CustomerId,
    pub purpose: CallPurpose,
    /// The caller when absent.
    pub assignee: Option<UserId>,
    pub due_at: OffsetDateTime,
    pub reason: String,
    pub source_call: Option<CallId>,
}

async fn checked_callback<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    input: &CallbackInput,
    prefix: &str,
) -> AppResult<NewCallback> {
    may_log(
        store,
        principal,
        input.purpose,
        input.customer,
        input.site,
        prefix,
    )
    .await?;
    let reason = field(
        &format!("{prefix}reason"),
        rules::text(&input.reason, 1, 500),
    )?;
    let due_at = checked_due(input.due_at, prefix)?;
    let assignee = checked_assignee(
        store,
        principal,
        input.assignee,
        input.purpose,
        input.site,
        prefix,
    )
    .await?;
    if let Some(c) = input.source_call {
        let call = get_call(store, principal, c).await?;
        if call.customer_id != input.customer {
            return Err(AppError::field(
                format!("{prefix}call_id"),
                "is a call with another customer",
            ));
        }
    }
    Ok(NewCallback {
        site: input.site,
        customer: input.customer,
        purpose: input.purpose,
        assignee,
        due_at,
        reason,
        source_call: input.source_call,
    })
}

fn checked_due(due: OffsetDateTime, prefix: &str) -> AppResult<OffsetDateTime> {
    let now = OffsetDateTime::now_utc();
    if due < now - Duration::minutes(5) {
        return Err(AppError::field(format!("{prefix}due_at"), "is in the past"));
    }
    if due > now + Duration::days(MAX_CALLBACK_DAYS) {
        return Err(AppError::field(
            format!("{prefix}due_at"),
            "may be at most a year ahead",
        ));
    }
    Ok(due)
}

async fn checked_assignee<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    assignee: Option<UserId>,
    purpose: CallPurpose,
    site: BranchId,
    prefix: &str,
) -> AppResult<UserId> {
    match assignee {
        None => Ok(principal.user_id),
        Some(u) if u == principal.user_id => Ok(u),
        Some(u) => {
            let org = principal.organization_id();
            let may = match purpose {
                CallPurpose::Sales => store.may_take_callbacks(org, u, site).await?,
                CallPurpose::Collections => store.may_collect(org, u).await?,
            };
            if may {
                Ok(u)
            } else {
                Err(AppError::field(
                    format!("{prefix}assignee_id"),
                    match purpose {
                        CallPurpose::Sales => "does not take callbacks at this site",
                        CallPurpose::Collections => "does not hold finance.collections",
                    },
                ))
            }
        }
    }
}

pub async fn create_callback<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    input: &CallbackInput,
) -> AppResult<Callback> {
    let new = checked_callback(store, principal, input, "").await?;
    store.create_callback(meta, &new).await
}

async fn load_callback<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    id: CallbackId,
) -> AppResult<Callback> {
    let c = store
        .get_callback(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("callback"))?;
    if !reads(principal, c.purpose, c.site_id) {
        return Err(AppError::NotFound("callback"));
    }
    Ok(c)
}

pub async fn get_callback<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    id: CallbackId,
) -> AppResult<Callback> {
    load_callback(store, principal, id).await
}

fn still_open(c: &Callback, doing: &str) -> AppResult<()> {
    if c.status.is_open() {
        Ok(())
    } else {
        Err(AppError::InvalidState(format!(
            "the callback is {}; it cannot be {doing}",
            c.status.as_str()
        )))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeInput {
    pub expected_version: i32,
    pub assignee: Option<UserId>,
    pub due_at: OffsetDateTime,
    pub reason: String,
}

/// Reschedules or reassigns an open callback.
pub async fn change_callback<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: CallbackId,
    input: &ChangeInput,
) -> AppResult<Callback> {
    let c = load_callback(store, principal, id).await?;
    still_open(&c, "rescheduled")?;
    let reason = field("reason", rules::text(&input.reason, 1, 500))?;
    let due_at = checked_due(input.due_at, "")?;
    let assignee = match input.assignee {
        None => c.assignee_id,
        Some(u) if u == c.assignee_id => u,
        a => checked_assignee(store, principal, a, c.purpose, c.site_id, "").await?,
    };
    store
        .change_callback(
            meta,
            id,
            &CallbackChange {
                expected_version: input.expected_version,
                assignee,
                due_at,
                reason,
            },
        )
        .await
}

pub async fn start_callback<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: CallbackId,
    expected_version: i32,
) -> AppResult<Callback> {
    let c = load_callback(store, principal, id).await?;
    if c.status != CallbackStatus::Open {
        return Err(AppError::InvalidState(format!(
            "the callback is {}; only an open one is started",
            c.status.as_str()
        )));
    }
    store.start_callback(meta, id, expected_version).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompleteInput {
    pub expected_version: i32,
    pub outcome: String,
    pub call: Option<CallId>,
    /// The next callback: same customer and site.
    pub next: Option<NextInput>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextInput {
    pub assignee: Option<UserId>,
    pub due_at: OffsetDateTime,
    pub reason: String,
}

pub async fn complete_callback<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: CallbackId,
    input: &CompleteInput,
) -> AppResult<Callback> {
    let c = load_callback(store, principal, id).await?;
    still_open(&c, "completed")?;
    let outcome = field("outcome", rules::text(&input.outcome, 1, 1000))?;
    if let Some(call) = input.call {
        let call = get_call(store, principal, call).await?;
        if call.customer_id != c.customer_id {
            return Err(AppError::field(
                "call_id",
                "is a call with another customer",
            ));
        }
    }
    let next = match &input.next {
        None => None,
        Some(n) => Some(
            checked_callback(
                store,
                principal,
                &CallbackInput {
                    site: c.site_id,
                    customer: c.customer_id,
                    purpose: c.purpose,
                    assignee: n.assignee,
                    due_at: n.due_at,
                    reason: n.reason.clone(),
                    source_call: input.call,
                },
                "next.",
            )
            .await?,
        ),
    };
    store
        .complete_callback(
            meta,
            id,
            &CompleteCallback {
                expected_version: input.expected_version,
                outcome,
                call: input.call,
                next,
            },
        )
        .await
}

pub async fn cancel_callback<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: CallbackId,
    expected_version: i32,
    reason: &str,
) -> AppResult<Callback> {
    let c = load_callback(store, principal, id).await?;
    still_open(&c, "cancelled")?;
    let reason = field("reason", rules::text(reason, 1, 500))?;
    store
        .cancel_callback(meta, id, expected_version, &reason)
        .await
}

/// Callbacks at the sites where the caller works calls, earliest due first.
pub async fn list_callbacks<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    mut filter: CallbackFilter,
    mine: bool,
) -> AppResult<Vec<Callback>> {
    check_limit(filter.limit, 500)?;
    let (visible, collections) = reach(store, principal).await?;
    if filter.site.is_some_and(|s| !visible.contains(&s)) && !collections {
        return Err(AppError::NotFound("branch"));
    }
    if let Some(c) = filter.customer {
        get_customer(store, principal, c).await?;
    }
    if mine {
        filter.assignee = Some(principal.user_id);
    }
    filter.visible = visible;
    filter.collections_anywhere = collections;
    store
        .list_callbacks(principal.organization_id(), &filter)
        .await
}

// ---------------------------------------------------------------------------------------
// The call desk (T1)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Desk {
    pub site: BranchId,
    pub now: OffsetDateTime,
    /// More than 15 minutes late.
    pub overdue: Vec<Callback>,
    /// Due within 15 minutes either side of now.
    pub due_now: Vec<Callback>,
    /// Due later today at the site.
    pub later_today: Vec<Callback>,
    /// Open callbacks due after today.
    pub upcoming: Vec<Callback>,
    /// The caller's call in progress, if any.
    pub open_call: Option<Call>,
    /// The caller's last 10 calls.
    pub recent_calls: Vec<Call>,
}

/// Where a callback falls on the desk at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeskBucket {
    Overdue,
    DueNow,
    LaterToday,
    Upcoming,
}

pub fn bucket(due: OffsetDateTime, now: OffsetDateTime, end_of_day: OffsetDateTime) -> DeskBucket {
    let window = Duration::minutes(DUE_NOW_MINUTES);
    if due < now - window {
        DeskBucket::Overdue
    } else if due <= now + window {
        DeskBucket::DueNow
    } else if due < end_of_day {
        DeskBucket::LaterToday
    } else {
        DeskBucket::Upcoming
    }
}

/// The caller's desk at `site` (the first site they work at when absent): their open callbacks
/// by when they are due, their call in progress and their recent calls. Their open orders come
/// from the orders list (`mine=true`).
pub async fn desk<S: TelesalesStores>(
    store: &S,
    principal: &Principal,
    site: Option<BranchId>,
) -> AppResult<Desk> {
    let visible = visible(store, principal).await?;
    let site = match site {
        Some(s) if visible.contains(&s) => s,
        Some(_) => return Err(AppError::NotFound("branch")),
        None => visible[0],
    };
    let org = principal.organization_id();
    let now = OffsetDateTime::now_utc();
    let end_of_day = store.end_of_day_at(org, site).await?;
    let callbacks = store
        .list_callbacks(
            org,
            &CallbackFilter {
                assignee: Some(principal.user_id),
                open: Some(true),
                visible: visible.clone(),
                limit: 500,
                ..CallbackFilter::default()
            },
        )
        .await?;
    let mut desk = Desk {
        site,
        now,
        overdue: Vec::new(),
        due_now: Vec::new(),
        later_today: Vec::new(),
        upcoming: Vec::new(),
        open_call: None,
        recent_calls: Vec::new(),
    };
    for c in callbacks {
        match bucket(c.due_at, now, end_of_day) {
            DeskBucket::Overdue => desk.overdue.push(c),
            DeskBucket::DueNow => desk.due_now.push(c),
            DeskBucket::LaterToday => desk.later_today.push(c),
            DeskBucket::Upcoming if desk.upcoming.len() < 20 => desk.upcoming.push(c),
            DeskBucket::Upcoming => {}
        }
    }
    let calls = store
        .list_calls(
            org,
            &CallFilter {
                agent: Some(principal.user_id),
                visible,
                limit: 11,
                ..CallFilter::default()
            },
        )
        .await?;
    desk.open_call = calls
        .iter()
        .find(|c| c.status == CallStatus::InProgress)
        .cloned();
    desk.recent_calls = calls
        .into_iter()
        .filter(|c| c.status == CallStatus::Ended)
        .take(10)
        .collect();
    Ok(desk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn desk_buckets() {
        let now = datetime!(2026-12-08 09:00 UTC);
        let eod = datetime!(2026-12-08 21:00 UTC);
        assert_eq!(
            bucket(now - Duration::minutes(16), now, eod),
            DeskBucket::Overdue
        );
        assert_eq!(
            bucket(now - Duration::minutes(15), now, eod),
            DeskBucket::DueNow
        );
        assert_eq!(
            bucket(now + Duration::minutes(15), now, eod),
            DeskBucket::DueNow
        );
        assert_eq!(
            bucket(now + Duration::minutes(16), now, eod),
            DeskBucket::LaterToday
        );
        assert_eq!(bucket(eod, now, eod), DeskBucket::Upcoming);
    }
}
