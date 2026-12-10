//! Fulfilment use cases (plan `sales-delivery`, phase 1): pick lists.
//!
//! Making a pick list and recording picks need `inventory.pick` at the site (warehouse
//! operator); reading one needs `inventory.pick` or `inventory.stock.read` there, else it is
//! not found. Stock leaves the ledger at delivery (G1): a pick moves it into the site's
//! dispatch staging location and consumes the order line's reservation.

use std::collections::BTreeSet;

use medina_domain::identity::Permission;
use medina_domain::inventory::MAX_QUANTITY;
use medina_domain::sales::fulfilment::{MAX_PICK_BATCHES, MAX_PICK_ORDERS, PickListStatus};
use medina_domain::shared::ids::{BranchId, PickListId};

use crate::context::CommandMeta;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::organization::get_branch;
use crate::ports::fulfilment::{
    FulfilmentStore, NewPickList, PickInput, PickList, PickListFilter, PickListSummary,
};
use crate::ports::store::OrganizationStore;

fn may_read(principal: &Principal, site: BranchId) -> bool {
    principal.require_at(Permission::Pick, site).is_ok()
        || principal.require_at(Permission::StockRead, site).is_ok()
}

/// A pick list the caller may read, else not found.
pub async fn get_pick_list<S: FulfilmentStore>(
    store: &S,
    principal: &Principal,
    id: PickListId,
) -> AppResult<PickList> {
    match store.pick_list(principal.organization_id(), id).await? {
        Some(list) if may_read(principal, list.site_id) => Ok(list),
        _ => Err(AppError::NotFound("pick list")),
    }
}

/// Pick lists at the sites the caller may read, newest first.
pub async fn list_pick_lists<S: FulfilmentStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    status: Option<PickListStatus>,
    site: Option<BranchId>,
    limit: i64,
) -> AppResult<Vec<PickListSummary>> {
    let filter = PickListFilter {
        status,
        site,
        sites: Some(crate::delivery::readable_sites(store, principal).await?),
        limit: limit.clamp(1, 200),
    };
    Ok(store
        .pick_lists(principal.organization_id(), &filter)
        .await?
        .into_iter()
        .filter(|l| may_read(principal, l.site_id))
        .collect())
}

/// Makes a pick list of confirmed orders at `site` (each order once, at most 50).
pub async fn create_pick_list<S: FulfilmentStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    list: &NewPickList,
) -> AppResult<PickList> {
    get_branch(store, principal, list.site).await?;
    principal.require_at(Permission::Pick, list.site)?;
    if list.orders.is_empty() || list.orders.len() > MAX_PICK_ORDERS {
        return Err(AppError::field("order_ids", "between 1 and 50 orders"));
    }
    let distinct: BTreeSet<_> = list.orders.iter().collect();
    if distinct.len() != list.orders.len() {
        return Err(AppError::field("order_ids", "each order once"));
    }
    store.create_pick_list(meta, list).await
}

/// Records one line's pick: in full, in part with a reason, or nothing found.
pub async fn record_pick<S: FulfilmentStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: PickListId,
    line_no: i32,
    input: &PickInput,
) -> AppResult<PickList> {
    let list = get_pick_list(store, principal, id).await?;
    principal.require_at(Permission::Pick, list.site_id)?;
    if input.takes.len() > MAX_PICK_BATCHES {
        return Err(AppError::field("picks", "at most 20 batches"));
    }
    let mut seen = BTreeSet::new();
    for (i, t) in input.takes.iter().enumerate() {
        if !(1..=MAX_QUANTITY).contains(&t.quantity) {
            return Err(AppError::field(
                format!("picks[{i}].quantity"),
                "a whole number of units above zero",
            ));
        }
        if !seen.insert((t.location_id, t.batch_id)) {
            return Err(AppError::field(
                format!("picks[{i}]"),
                "one entry per location and batch",
            ));
        }
    }
    if let Some(reason) = &input.swap_reason {
        let n = reason.trim().chars().count();
        if n == 0 || n > 500 {
            return Err(AppError::field("swap_reason", "1-500 characters"));
        }
    }
    store.record_pick(meta, id, line_no, input).await
}
