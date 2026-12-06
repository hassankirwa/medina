//! SKU cost reads (BD-07): the weighted-average landed cost, the last receipt cost and the
//! history of changes. Cost is finance's information: reading it needs `pricing.manage` or
//! `pricing.approve`. A SKU of another organization is not found.

use medina_domain::identity::Permission;
use medina_domain::shared::ids::{CostChangeId, SkuId};

use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::costing::{CostChangePage, CostStore, SkuCost};

fn require_read(principal: &Principal) -> AppResult<()> {
    if principal.access.has(Permission::PricingManage)
        || principal.access.has(Permission::PricingApprove)
    {
        Ok(())
    } else {
        Err(AppError::Forbidden(
            "missing permission pricing.manage or pricing.approve".into(),
        ))
    }
}

pub async fn sku_cost<S: CostStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
) -> AppResult<SkuCost> {
    require_read(principal)?;
    store
        .sku_cost(principal.organization_id(), sku)
        .await?
        .ok_or(AppError::NotFound("SKU"))
}

pub async fn cost_changes<S: CostStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
    before: Option<CostChangeId>,
    limit: Option<u32>,
) -> AppResult<CostChangePage> {
    require_read(principal)?;
    let limit = limit.unwrap_or(50);
    if !(1..=200).contains(&limit) {
        return Err(AppError::field("limit", "must be between 1 and 200"));
    }
    let org = principal.organization_id();
    store
        .sku_cost(org, sku)
        .await?
        .ok_or(AppError::NotFound("SKU"))?;
    store.cost_changes(org, sku, before, limit).await
}
