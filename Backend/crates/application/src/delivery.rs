//! Packing, delivery runs, dispatch, proof of delivery and counter hand-over (plan
//! `sales-delivery`, phase 2; decisions G4–G13; ADR 0016).
//!
//! Who does what, at the order's or run's site:
//! - read a warehouse order, the board, the ready list and runs: `inventory.pick`,
//!   `inventory.dispatch.post`, `inventory.issue.post` or `inventory.stock.read`, or anyone who
//!   reads the site's orders; else not found;
//! - pack or send back: `inventory.pick` (warehouse), or `sales.order.approve_exception` (head
//!   of branch). The packer never picked the units, unless a head of branch overrides with a
//!   reason (G4);
//! - plan, dispatch, record outcomes and scans of runs: `inventory.dispatch.post` (G7, BD-49);
//! - hand over a collect order at the counter: `inventory.issue.post` (G10).

use medina_domain::identity::Permission;
use medina_domain::sales::customers::DocumentStyle;
use medina_domain::sales::delivery::{MAX_SCAN_BYTES, MAX_STOPS, StopStatus};
use medina_domain::shared::ids::{BranchId, DeliveryRunId, SalesOrderId};
use time::{Date, Duration, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::organization::get_branch;
use crate::ports::delivery::{
    Board, DeliveryRun, DeliveryStore, OutcomeInput, PackInput, ReadyOrder, RunFilter, RunInput,
    RunSummary, ToPickOrder, WarehouseOrder,
};
use crate::ports::store::OrganizationStore;

/// Whether the caller may see the site's warehouse work.
pub fn may_read(p: &Principal, site: BranchId) -> bool {
    [
        Permission::Pick,
        Permission::DispatchPost,
        Permission::IssuePost,
        Permission::StockRead,
        Permission::OrderCreate,
        Permission::OrderConfirm,
        Permission::OrderApproveException,
        Permission::PriceOverride,
    ]
    .into_iter()
    .any(|perm| p.require_at(perm, site).is_ok())
}

fn text(field: &str, value: Option<&str>, max: usize) -> AppResult<Option<String>> {
    match value.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) if s.chars().count() <= max => Ok(Some(s.to_owned())),
        Some(_) => Err(AppError::field(field, format!("at most {max} characters"))),
    }
}

/// A confirmed order as the warehouse sees it, else not found.
pub async fn get_order<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    id: SalesOrderId,
) -> AppResult<WarehouseOrder> {
    match store.warehouse_order(p.organization_id(), id).await? {
        Some(o) if may_read(p, o.site_id) => Ok(o),
        _ => Err(AppError::NotFound("sales order")),
    }
}

/// The delivery note (G9): the order with what is packed or on the road per batch. A plain
/// customer's note names neither the organization nor the site (BD-58).
pub async fn delivery_note<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    id: SalesOrderId,
) -> AppResult<WarehouseOrder> {
    let mut o = get_order(store, p, id).await?;
    if o.document_style == DocumentStyle::Plain {
        o.organization_name.clear();
        o.site_name.clear();
        o.site_code.clear();
    }
    Ok(o)
}

/// Checks what was picked (G4): staged → packed.
pub async fn pack<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    input: &PackInput,
) -> AppResult<WarehouseOrder> {
    let o = get_order(store, p, id).await?;
    let head = p
        .require_at(Permission::OrderApproveException, o.site_id)
        .is_ok();
    if !head {
        p.require_at(Permission::Pick, o.site_id)?;
    }
    if !(1..=1000).contains(&input.cartons) {
        return Err(AppError::field("cartons", "1 to 1000"));
    }
    let override_reason = text("override_reason", input.override_reason.as_deref(), 500)?;
    if override_reason.is_some() && !head {
        return Err(AppError::Forbidden(
            "only a head of branch checks units they picked themselves".into(),
        ));
    }
    let input = PackInput {
        note: text("note", input.note.as_deref(), 500)?,
        override_reason,
        ..input.clone()
    };
    store.pack(meta, id, &input).await
}

/// Sends a check back to the picker with a reason; nothing moves.
pub async fn send_back<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    expected_version: i32,
    reason: &str,
) -> AppResult<WarehouseOrder> {
    let o = get_order(store, p, id).await?;
    if p.require_at(Permission::OrderApproveException, o.site_id)
        .is_err()
    {
        p.require_at(Permission::Pick, o.site_id)?;
    }
    let reason = text("reason", Some(reason), 500)?
        .ok_or_else(|| AppError::field("reason", "say what did not match"))?;
    store.send_back(meta, id, expected_version, &reason).await
}

/// Hands a collect order's reserved stock over at the counter (G10).
pub async fn hand_over<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    id: SalesOrderId,
    expected_version: i32,
) -> AppResult<WarehouseOrder> {
    let o = get_order(store, p, id).await?;
    p.require_at(Permission::IssuePost, o.site_id)?;
    store.hand_over(meta, id, expected_version).await
}

pub async fn board<S: DeliveryStore + OrganizationStore>(
    store: &S,
    p: &Principal,
    site: BranchId,
    requested_on: Option<Date>,
) -> AppResult<Board> {
    get_branch(store, p, site).await?;
    if !may_read(p, site) {
        return Err(AppError::NotFound("branch"));
    }
    store.board(p.organization_id(), site, requested_on).await
}

pub async fn ready<S: DeliveryStore + OrganizationStore>(
    store: &S,
    p: &Principal,
    site: BranchId,
) -> AppResult<Vec<ReadyOrder>> {
    get_branch(store, p, site).await?;
    if !may_read(p, site) {
        return Err(AppError::NotFound("branch"));
    }
    store.ready(p.organization_id(), site).await
}

/// Confirmed orders at one site with held stock not yet on a pick list, oldest first: what the
/// warehouse picks next. Read like the board; no prices.
pub async fn to_pick<S: DeliveryStore + OrganizationStore>(
    store: &S,
    p: &Principal,
    site: BranchId,
) -> AppResult<Vec<ToPickOrder>> {
    get_branch(store, p, site).await?;
    if !may_read(p, site) {
        return Err(AppError::NotFound("branch"));
    }
    store.to_pick(p.organization_id(), site).await
}

fn check_run(input: &RunInput) -> AppResult<RunInput> {
    if input.stops.is_empty() || input.stops.len() > MAX_STOPS {
        return Err(AppError::field("stops", "1 to 200 stops"));
    }
    for (i, s) in input.stops.iter().enumerate() {
        if input.stops[..i].contains(s) {
            return Err(AppError::field(format!("stops[{i}]"), "each stop once"));
        }
    }
    let today = OffsetDateTime::now_utc().date();
    if input.run_date < today - Duration::days(7) || input.run_date > today + Duration::days(60) {
        return Err(AppError::field(
            "run_date",
            "within a week back and 60 days ahead",
        ));
    }
    Ok(RunInput {
        vehicle: text("vehicle", input.vehicle.as_deref(), 100)?,
        driver: text("driver", input.driver.as_deref(), 100)?,
        note: text("note", input.note.as_deref(), 500)?,
        ..input.clone()
    })
}

/// Plans a run of packed orders and dispatched transfers at one site.
pub async fn create_run<S: DeliveryStore + OrganizationStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    input: &RunInput,
) -> AppResult<DeliveryRun> {
    get_branch(store, p, input.site).await?;
    p.require_at(Permission::DispatchPost, input.site)?;
    store.create_run(meta, &check_run(input)?).await
}

pub async fn get_run<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    id: DeliveryRunId,
) -> AppResult<DeliveryRun> {
    match store.run(p.organization_id(), id).await? {
        Some(r) if may_read(p, r.site_id) => Ok(r),
        _ => Err(AppError::NotFound("delivery run")),
    }
}

pub async fn list_runs<S: DeliveryStore + OrganizationStore>(
    store: &S,
    p: &Principal,
    filter: &RunFilter,
) -> AppResult<Vec<RunSummary>> {
    let filter = RunFilter {
        sites: Some(readable_sites(store, p).await?),
        limit: filter.limit.clamp(1, 200),
        ..filter.clone()
    };
    Ok(store
        .runs(p.organization_id(), &filter)
        .await?
        .into_iter()
        .filter(|r| may_read(p, r.site_id))
        .collect())
}

/// The sites whose warehouse work the caller may read, so lists filter before their limit.
pub async fn readable_sites<S: OrganizationStore>(
    store: &S,
    p: &Principal,
) -> AppResult<Vec<BranchId>> {
    Ok(store
        .list_branches(p.organization_id())
        .await?
        .into_iter()
        .map(|b| b.id)
        .filter(|b| may_read(p, *b))
        .collect())
}

/// Replaces a planned run's details and stops at its version.
pub async fn replace_run<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    id: DeliveryRunId,
    expected_version: i32,
    input: &RunInput,
) -> AppResult<DeliveryRun> {
    let run = get_run(store, p, id).await?;
    p.require_at(Permission::DispatchPost, run.site_id)?;
    if input.site != run.site_id {
        return Err(AppError::field("site_id", "a run stays at its site"));
    }
    store
        .replace_run(meta, id, expected_version, &check_run(input)?)
        .await
}

/// Cancels a planned run with a reason: its orders stay packed and ready for another run.
pub async fn cancel_run<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    id: DeliveryRunId,
    expected_version: i32,
    reason: &str,
) -> AppResult<DeliveryRun> {
    let run = get_run(store, p, id).await?;
    p.require_at(Permission::DispatchPost, run.site_id)?;
    let reason = text("reason", Some(reason), 500)?
        .ok_or_else(|| AppError::field("reason", "say why the run is cancelled"))?;
    store.cancel_run(meta, id, expected_version, &reason).await
}

/// Dispatches a planned run: every order's packed stock goes into transit, all or nothing.
pub async fn dispatch_run<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    id: DeliveryRunId,
    expected_version: i32,
) -> AppResult<DeliveryRun> {
    let run = get_run(store, p, id).await?;
    p.require_at(Permission::DispatchPost, run.site_id)?;
    store.dispatch_run(meta, id, expected_version).await
}

/// What the driver collected at a stop, checked: `cash` or `mpesa` (with its code), an
/// amount in KES.
pub fn collected(
    method: &str,
    amount: &str,
    code: Option<&str>,
) -> AppResult<crate::ports::payment_on_delivery::Collected> {
    let method = method.trim();
    if !matches!(method, "cash" | "mpesa") {
        return Err(AppError::field("collected.method", "is cash or mpesa"));
    }
    let amount = medina_domain::finance::money::Money::parse("collected.amount", amount.trim())
        .map_err(|e| AppError::field("collected.amount", e.to_string()))?;
    let code = code
        .map(|c| c.trim().to_ascii_uppercase())
        .filter(|c| !c.is_empty());
    match (&code, method) {
        (None, "mpesa") => {
            return Err(AppError::field(
                "collected.code",
                "the M-Pesa code the customer showed",
            ));
        }
        (Some(_), "cash") => return Err(AppError::field("collected.code", "cash has no code")),
        (Some(c), _)
            if !(6..=20).contains(&c.len()) || !c.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            return Err(AppError::field(
                "collected.code",
                "an M-Pesa code is 6-20 letters and digits",
            ));
        }
        _ => {}
    }
    Ok(crate::ports::payment_on_delivery::Collected {
        method: method.to_owned(),
        amount,
        code,
    })
}

/// Records a stop's outcome when the driver is back (G7, G8).
pub async fn record_outcome<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    id: DeliveryRunId,
    stop_no: i32,
    input: &OutcomeInput,
) -> AppResult<DeliveryRun> {
    let run = get_run(store, p, id).await?;
    p.require_at(Permission::DispatchPost, run.site_id)?;
    // The run's state is checked by the store after the Idempotency-Key is claimed, so a
    // retried last outcome replays instead of failing on the now completed run.
    let received_by = text("received_by", input.received_by.as_deref(), 100)?;
    if matches!(
        input.status,
        StopStatus::Delivered | StopStatus::PartlyDelivered
    ) && received_by.is_none()
    {
        return Err(AppError::field("received_by", "who received the goods"));
    }
    let reason = text("reason", input.reason.as_deref(), 500)?;
    if input.status == StopStatus::PartlyDelivered && reason.is_none() {
        return Err(AppError::field("reason", "say why part was not delivered"));
    }
    if input.status == StopStatus::Failed && input.failure_reason.is_none() {
        return Err(AppError::field(
            "failure_reason",
            "why nothing was delivered",
        ));
    }
    if input.status != StopStatus::Failed && input.failure_reason.is_some() {
        return Err(AppError::field("failure_reason", "only for a failed stop"));
    }
    if input.failure_reason == Some(medina_domain::sales::delivery::FailureReason::Other)
        && reason.is_none()
    {
        return Err(AppError::field("reason", "say what happened"));
    }
    if let Some(on) = input.delivered_on
        && on > OffsetDateTime::now_utc().date() + Duration::days(1)
    {
        return Err(AppError::field("delivered_on", "not in the future"));
    }
    let input = OutcomeInput {
        received_by,
        reason,
        ..input.clone()
    };
    store.record_outcome(meta, id, stop_no, &input).await
}

/// Keeps the signed note or a photo with a stop (G12): JPEG or PDF, up to 5 MiB.
pub async fn put_scan<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    meta: &CommandMeta,
    id: DeliveryRunId,
    stop_no: i32,
    bytes: &[u8],
) -> AppResult<DeliveryRun> {
    let run = get_run(store, p, id).await?;
    p.require_at(Permission::DispatchPost, run.site_id)?;
    if bytes.is_empty() || bytes.len() > MAX_SCAN_BYTES {
        return Err(AppError::field("file", "a file of up to 5 MiB"));
    }
    let content_type = if bytes.starts_with(b"%PDF-") {
        "application/pdf"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else {
        return Err(AppError::field("file", "must be a JPEG photo or a PDF"));
    };
    store.put_scan(meta, id, stop_no, content_type, bytes).await
}

pub async fn scan<S: DeliveryStore>(
    store: &S,
    p: &Principal,
    id: DeliveryRunId,
    stop_no: i32,
) -> AppResult<(String, Vec<u8>)> {
    get_run(store, p, id).await?;
    store
        .scan(p.organization_id(), id, stop_no)
        .await?
        .ok_or(AppError::NotFound("scan"))
}
