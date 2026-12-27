//! Put-away and refill (warehouse plan Phase 5: 11.1 steps 4-5, 11.5; ADR 0022).
//!
//! - Put-away: released stock waiting in a receiving, quarantine, hold or staging zone goes to
//!   a bin. Medina suggests bins (rules 2, 4, 5); staff may choose another, but the ledger and
//!   the database refuse anything that breaks rules 1-3 (released only; cold, controlled and
//!   the rest in their zones; temperature limits). A whole pallet or case may go straight to a
//!   dispatch lane.
//! - Refill: a pick bin with a minimum gets one refill task when it falls below it (raised by
//!   the database after any posting). The task is taken from released stock elsewhere at the
//!   site, earliest expiry first unless a reason is given, through the goods lift when the
//!   bins are in different halls.
//! - Moving stock needs `warehouse.stock.move` at the site; setting a bin's minimum and
//!   maximum needs `warehouse.bins.manage` (plan 13).

use medina_domain::bins::ZoneType;
use medina_domain::identity::Permission;
use medina_domain::inventory::{PostingKind, StockBucket};
use medina_domain::put_away::{self, Candidate, Position, Refusal};
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, SkuId};
use uuid::Uuid;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::inventory::{BatchRef, PostingLine};
use crate::ports::put_away::{
    BinCandidate, PickBinSetting, PutAwayDone, PutAwayPlan, PutAwayStore, RefillTake, SetPickBin,
    WaitingStock, WarehouseTask,
};
use medina_domain::catalogue::packaging::UnitCode;

/// How many bins a suggestion lists.
const SUGGESTIONS: usize = 5;

fn require_mover(p: &Principal, site: BranchId) -> AppResult<()> {
    p.require_at(Permission::WarehouseStockMove, site)
}

fn precondition(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::Precondition {
        code,
        message: message.into(),
    }
}

/// Released stock waiting to be put away at the site.
pub async fn waiting<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    site: BranchId,
) -> AppResult<Vec<WaitingStock>> {
    require_mover(p, site)?;
    store.waiting_stock(p.organization_id(), site).await
}

/// What to put away: loose stock of one lot, or a whole pallet or case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Goods {
    Loose {
        sku: SkuId,
        batch: BatchId,
        /// In the SKU's base unit.
        quantity: i64,
    },
    Unit(Uuid),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestInput {
    pub from: LocationId,
    pub goods: Goods,
    /// Straight to a dispatch lane (a whole pallet or case only).
    pub to_dispatch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SuggestedBin {
    pub id: LocationId,
    pub code: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Suggestion {
    pub zone_type: ZoneType,
    pub bins: Vec<SuggestedBin>,
}

/// The SKUs moved, each with its quantity in base units where known (loose) or 0 (a unit).
async fn goods_skus<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    site: BranchId,
    from: LocationId,
    goods: &Goods,
) -> AppResult<Vec<(SkuId, i64)>> {
    let org = p.organization_id();
    match goods {
        Goods::Loose {
            sku,
            batch,
            quantity,
        } => {
            if *quantity <= 0 {
                return Err(AppError::field("quantity", "must be more than 0"));
            }
            let free = store.available(org, from, *sku, *batch).await?;
            if free < *quantity {
                return Err(precondition(
                    "NOT_RELEASED",
                    format!("only released stock is put away; {free} released here of this lot"),
                ));
            }
            Ok(vec![(*sku, *quantity)])
        }
        Goods::Unit(id) => {
            let unit = store
                .handling_unit(org, *id)
                .await?
                .filter(|u| u.branch_id == site)
                .ok_or(AppError::NotFound("pallet or case"))?;
            if unit.status != "received" || unit.location_id != Some(from) {
                return Err(precondition(
                    "UNIT_NOT_HERE",
                    format!("{} is not at this location", unit.sscc),
                ));
            }
            let mut skus: Vec<(SkuId, i64)> = unit.lines.iter().map(|l| (l.sku_id, 0)).collect();
            skus.dedup();
            Ok(skus)
        }
    }
}

/// Bins to put the goods in, best first (rules 2, 4 and 5).
pub async fn suggest<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    site: BranchId,
    input: &SuggestInput,
) -> AppResult<Suggestion> {
    require_mover(p, site)?;
    let org = p.organization_id();
    if input.to_dispatch && !matches!(input.goods, Goods::Unit(_)) {
        return Err(precondition(
            "WHOLE_UNIT_ONLY",
            "only a whole pallet or case goes straight to a dispatch lane",
        ));
    }
    let skus = goods_skus(store, p, site, input.from, &input.goods).await?;
    let mut zone = None;
    let mut first = None;
    for (sku, quantity) in &skus {
        let product = store
            .product_storage(org, *sku)
            .await?
            .ok_or(AppError::NotFound("SKU"))?;
        let part_case = *quantity > 0 && product.case_units.is_some_and(|c| *quantity < c);
        let z = put_away::target_zone(&product.storage, part_case, input.to_dispatch).map_err(
            |Refusal::ControlledUnknown| {
                precondition(
                    "CONTROLLED_UNKNOWN",
                    format!(
                        "{}: the pharmacist decides whether it is controlled before it is put away",
                        product.product_name
                    ),
                )
            },
        )?;
        if zone.is_some_and(|known| known != z) {
            return Err(precondition(
                "MIXED_STORAGE",
                "the lots on this pallet belong in different zones: put them away one at a time",
            ));
        }
        zone = Some(z);
        first.get_or_insert((*sku, *quantity, product));
    }
    let (zone, (sku, quantity, product)) = match (zone, first) {
        (Some(z), Some(f)) => (z, f),
        _ => {
            return Err(precondition(
                "EMPTY_UNIT",
                "the pallet or case holds nothing",
            ));
        }
    };
    let bins = store.bins_of(org, site, zone, sku).await?;
    let mut picked = pick_bins(&bins, sku, quantity, product.lookalike_key.as_deref(), zone);
    picked.sort_by(|a, b| put_away::rank(&a.1, &b.1, product.storage.slow_mover));
    let out: Vec<SuggestedBin> = picked
        .into_iter()
        .take(SUGGESTIONS)
        .map(|(bin, c)| SuggestedBin {
            id: bin.id,
            code: bin.code.clone(),
            why: if c.holds_same {
                "Holds this product already".into()
            } else if c.empty {
                "Empty".into()
            } else {
                "Has room".into()
            },
        })
        .collect();
    if out.is_empty() {
        return Err(precondition(
            "NO_BIN",
            format!(
                "no free bin in the {} zone for {}",
                zone.label(),
                product.product_name
            ),
        ));
    }
    Ok(Suggestion {
        zone_type: zone,
        bins: out,
    })
}

/// The bins that pass the rules, with what ranks them.
fn pick_bins<'a>(
    bins: &'a [BinCandidate],
    sku: SkuId,
    quantity: i64,
    lookalike: Option<&str>,
    zone: ZoneType,
) -> Vec<(&'a BinCandidate, Candidate)> {
    let position = |b: &BinCandidate| Position {
        zone_code: b.zone_code.clone(),
        aisle: b.aisle.clone(),
        bay: b.bay,
        level: b.level,
    };
    // Bins holding a look-alike of another SKU.
    let lookalike_bins: Vec<Position> = match lookalike {
        Some(key) => bins
            .iter()
            .filter(|b| {
                b.lookalike_keys.iter().any(|k| k == key) && b.skus.iter().any(|s| *s != sku)
            })
            .map(position)
            .collect(),
        None => Vec::new(),
    };
    bins.iter()
        .filter(|b| b.refusal.is_none())
        .filter(|b| !b.single_sku || b.skus.iter().all(|s| *s == sku))
        .filter(|b| b.max_units.is_none_or(|m| b.on_hand + quantity <= m))
        .filter(|b| {
            zone == ZoneType::Dispatch
                || !lookalike_bins
                    .iter()
                    .any(|l| put_away::neighbours(l, &position(b)))
        })
        .map(|b| {
            (
                b,
                Candidate {
                    position: position(b),
                    pick_sequence: b.pick_sequence,
                    single_sku: b.single_sku,
                    holds_same: b.skus.contains(&sku),
                    empty: b.skus.is_empty(),
                },
            )
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PutAwayInput {
    pub from: LocationId,
    pub to: LocationId,
    pub goods: Goods,
}

/// Puts released stock in a bin, or a whole pallet in a dispatch lane.
pub async fn put_away<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    site: BranchId,
    input: &PutAwayInput,
) -> AppResult<PutAwayDone> {
    require_mover(p, site)?;
    let org = p.organization_id();
    let meta = p.command(request_id, Some(key));
    if let Some(done) = store.replayed_put_away(&meta).await? {
        return Ok(done);
    }
    if input.from == input.to {
        return Err(AppError::field(
            "to_location_id",
            "is where the stock is now",
        ));
    }
    let mut ends = Vec::new();
    for (field, id) in [
        ("from_location_id", input.from),
        ("to_location_id", input.to),
    ] {
        let l = store
            .location_info(org, id)
            .await?
            .filter(|l| l.branch_id == site && l.active)
            .ok_or_else(|| AppError::field(field, "is not an open location of this site"))?;
        ends.push(l);
    }
    let to = &ends[1];
    if to.zone_code.is_none() {
        return Err(AppError::field("to_location_id", "is not a bin"));
    }
    if to.zone_type == ZoneType::Dispatch && !matches!(input.goods, Goods::Unit(_)) {
        return Err(precondition(
            "WHOLE_UNIT_ONLY",
            "only a whole pallet or case goes straight to a dispatch lane",
        ));
    }
    let line = |location_id: LocationId, sku_id, batch, quantity, unit: &str| -> AppResult<_> {
        Ok(PostingLine {
            location_id,
            sku_id,
            batch,
            bucket: StockBucket::Available,
            quantity,
            unit: UnitCode::parse("unit", unit).map_err(AppError::internal)?,
        })
    };
    let (lines, unit) = match &input.goods {
        Goods::Loose {
            sku,
            batch,
            quantity,
        } => {
            goods_skus(store, p, site, input.from, &input.goods).await?;
            let product = store
                .product_storage(org, *sku)
                .await?
                .ok_or(AppError::NotFound("SKU"))?;
            let b = BatchRef::Id(*batch);
            (
                vec![
                    line(input.from, *sku, b.clone(), -quantity, &product.base_unit)?,
                    line(input.to, *sku, b, *quantity, &product.base_unit)?,
                ],
                None,
            )
        }
        Goods::Unit(id) => {
            goods_skus(store, p, site, input.from, &input.goods).await?;
            let u = store
                .handling_unit(org, *id)
                .await?
                .ok_or(AppError::NotFound("pallet or case"))?;
            let mut lines = Vec::new();
            for l in &u.lines {
                let batch = l.batch_id.ok_or_else(|| {
                    precondition(
                        "UNIT_NOT_HERE",
                        format!("lot {} of {} was never received", l.lot_number, u.sscc),
                    )
                })?;
                lines.push(line(
                    input.from,
                    l.sku_id,
                    BatchRef::Id(batch),
                    -l.quantity,
                    &l.unit_code,
                )?);
                lines.push(line(
                    input.to,
                    l.sku_id,
                    BatchRef::Id(batch),
                    l.quantity,
                    &l.unit_code,
                )?);
            }
            (lines, Some(*id))
        }
    };
    let plan = PutAwayPlan {
        id: Uuid::new_v4(),
        site,
        from: input.from,
        to: input.to,
        handling_unit: unit,
        lines,
    };
    crate::inventory::validate(&crate::ports::inventory::NewPosting {
        site,
        kind: PostingKind::BinMove,
        source: crate::ports::inventory::PostingSource {
            kind: "put_away".into(),
            id: plan.id,
        },
        reason: None,
        lines: plan.lines.clone(),
    })?;
    store.put_away(&meta, &plan).await
}

/// The site's pick bins with a minimum and maximum.
pub async fn pick_bin_settings<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    site: BranchId,
) -> AppResult<Vec<PickBinSetting>> {
    if p.require_at(Permission::WarehouseBinsManage, site).is_err() {
        require_mover(p, site)?;
    }
    store.pick_bin_settings(p.organization_id(), site).await
}

/// Sets a pick bin's SKU, minimum and maximum; a bin below its new minimum gets its task.
pub async fn set_pick_bin<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    input: &SetPickBin,
) -> AppResult<PickBinSetting> {
    p.require_at(Permission::WarehouseBinsManage, input.site)?;
    if input.min_units < 0 {
        return Err(AppError::field("min_units", "must be 0 or more"));
    }
    if input.max_units <= input.min_units {
        return Err(AppError::field(
            "max_units",
            "must be more than the minimum",
        ));
    }
    let bin = store
        .location_info(p.organization_id(), input.location)
        .await?
        .filter(|l| l.branch_id == input.site && l.active)
        .ok_or(AppError::NotFound("location"))?;
    if bin.zone_code.is_none()
        || !matches!(
            bin.zone_type,
            ZoneType::Pick | ZoneType::Controlled | ZoneType::Cold
        )
    {
        return Err(precondition(
            "NOT_PICK_BIN",
            "a minimum and maximum are set on pick bins only",
        ));
    }
    store
        .set_pick_bin(&p.command(request_id, Some(key)), input)
        .await
}

/// The site's warehouse tasks: open ones, or all of the last ones.
pub async fn tasks<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    site: BranchId,
    open_only: bool,
) -> AppResult<Vec<WarehouseTask>> {
    require_mover(p, site)?;
    store.tasks(p.organization_id(), site, open_only).await
}

/// One task, with where an open refill can be taken from.
pub async fn task<S: PutAwayStore>(store: &S, p: &Principal, id: Uuid) -> AppResult<WarehouseTask> {
    let org = p.organization_id();
    let mut t = store
        .task(org, id)
        .await?
        .ok_or(AppError::NotFound("task"))?;
    require_mover(p, t.branch_id)?;
    if t.status == "open" {
        t.sources = store
            .refill_sources(org, t.branch_id, t.sku_id, t.to_location_id)
            .await?;
    }
    Ok(t)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeInput {
    pub expected_version: i32,
    pub from: LocationId,
    pub batch: BatchId,
    pub quantity: i64,
    pub lot_reason: Option<String>,
}

/// Takes a refill: from released stock into the lift (bins in different halls) or straight
/// into the pick bin.
pub async fn take_refill<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    input: &TakeInput,
) -> AppResult<WarehouseTask> {
    let org = p.organization_id();
    let t = store
        .task(org, id)
        .await?
        .ok_or(AppError::NotFound("task"))?;
    require_mover(p, t.branch_id)?;
    let meta = p.command(request_id, Some(key));
    if let Some(done) = store.replayed_task(&meta, "warehouse.refill.take").await? {
        return Ok(done);
    }
    if t.status != "open" {
        return Err(precondition(
            "TASK_NOT_OPEN",
            format!("this task is {}", t.status),
        ));
    }
    if input.quantity <= 0 {
        return Err(AppError::field("quantity", "must be more than 0"));
    }
    let reason = input
        .lot_reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty());
    if reason.is_some_and(|r| r.chars().count() > 500) {
        return Err(AppError::field(
            "lot_reason",
            "must be at most 500 characters",
        ));
    }
    let sources = store
        .refill_sources(org, t.branch_id, t.sku_id, t.to_location_id)
        .await?;
    let chosen = sources
        .iter()
        .find(|s| s.location_id == input.from && s.batch_id == input.batch)
        .ok_or_else(|| {
            precondition(
                "NOT_RELEASED",
                "that lot has no released stock at that location for this refill",
            )
        })?;
    if chosen.quantity < input.quantity {
        return Err(precondition(
            "NOT_RELEASED",
            format!("only {} released there", chosen.quantity),
        ));
    }
    let earliest = sources.iter().map(|s| s.expires_on).min();
    if !put_away::lot_order_ok(chosen.expires_on, earliest, reason) {
        return Err(precondition(
            "LOT_ORDER",
            "an earlier-expiring lot is waiting: take it first, or say why not",
        ));
    }
    let from = store
        .location_info(org, input.from)
        .await?
        .ok_or(AppError::NotFound("location"))?;
    let to = store
        .location_info(org, t.to_location_id)
        .await?
        .ok_or(AppError::NotFound("location"))?;
    let lift = match (from.hall, to.hall) {
        (Some(a), Some(b)) if a != b => store.lift_of(org, t.branch_id).await?,
        _ => None,
    };
    let take = RefillTake {
        task: id,
        expected_version: input.expected_version,
        site: t.branch_id,
        from: input.from,
        batch: input.batch,
        quantity: input.quantity,
        lot_reason: reason.map(str::to_owned),
        lift,
        to: t.to_location_id,
        sku: t.sku_id,
        unit: t.base_unit.clone(),
    };
    store.take_refill(&meta, &take).await
}

/// Takes a refill out of the lift into its pick bin.
pub async fn place_refill<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
) -> AppResult<WarehouseTask> {
    let t = store
        .task(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("task"))?;
    require_mover(p, t.branch_id)?;
    let meta = p.command(request_id, Some(key));
    if let Some(done) = store.replayed_task(&meta, "warehouse.refill.place").await? {
        return Ok(done);
    }
    if t.status != "in_lift" {
        return Err(precondition(
            "TASK_NOT_IN_LIFT",
            "only a refill waiting in the lift is placed",
        ));
    }
    store.place_refill(&meta, id, expected_version).await
}

/// Cancels an open task, with a reason.
pub async fn cancel_task<S: PutAwayStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    reason: &str,
) -> AppResult<WarehouseTask> {
    let t = store
        .task(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("task"))?;
    require_mover(p, t.branch_id)?;
    let meta = p.command(request_id, Some(key));
    if let Some(done) = store.replayed_task(&meta, "warehouse.task.cancel").await? {
        return Ok(done);
    }
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err(AppError::field(
            "reason",
            "is required, at most 500 characters",
        ));
    }
    if t.status != "open" {
        return Err(precondition(
            "TASK_NOT_OPEN",
            format!("this task is {}", t.status),
        ));
    }
    store.cancel_task(&meta, id, expected_version, reason).await
}
