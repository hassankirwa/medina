//! Main → branch stock transfers (ADR 0014; plan `branch-pricing` phase 3).
//!
//! Who does what, at which site:
//! - request, edit, submit and cancel a draft or submitted transfer: `transfers.request` at
//!   the receiving branch;
//! - approve, reject, cancel an approved transfer and resolve a short quantity:
//!   `transfers.approve` at the supplying site, never by whoever drafted, edited or
//!   submitted it (four eyes, held in the database too);
//! - dispatch: `transfers.dispatch` at the supplying site;
//! - receive: `transfers.receive` at the receiving branch.
//!
//! Anyone holding a transfer permission or `inventory.stock.read` at either end reads it.
//! Average costs and transfer prices are shown to cost readers only (BD-43).

use std::collections::BTreeSet;

use medina_domain::identity::Permission;
use medina_domain::inventory::StockBucket;
use medina_domain::inventory::transfers::{
    self as rules, MAX_LINES, MAX_PICKS, ResolutionKind, TransferError, TransferPrice,
    TransferStatus, TransferStep, transfer_price,
};
use medina_domain::organization::{BranchKind, LocationType};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, LocationId, TransferId};

use crate::context::CommandMeta;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::costing::CostStore;
use crate::ports::inventory::{BalanceFilter, InventoryStore, StockBalance};
use crate::ports::settings::SettingsStore;
use crate::ports::store::{Branch, Location, OrganizationStore};
use crate::ports::transfers::{
    DispatchInput, NewTransfer, NewTransferLine, PricingInForce, ReceiveInput, ResolveInput,
    Transfer, TransferFilter, TransferPatch, TransferStepInput, TransferStore, TransferSummary,
};
use crate::pricing::can_read_cost;
use crate::settings::effective_pricing;

const READ: [Permission; 5] = [
    Permission::TransferRequest,
    Permission::TransferApprove,
    Permission::TransferDispatch,
    Permission::TransferReceive,
    Permission::StockRead,
];

/// Whether the principal reads transfers to or from `site`.
pub fn reads_at(principal: &Principal, site: BranchId) -> bool {
    READ.iter().any(|p| principal.require_at(*p, site).is_ok())
}

fn field(e: TransferError, prefix: &str) -> AppError {
    AppError::field(format!("{prefix}{}", e.field), e.message)
}

/// A transfer as one reader sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferView {
    pub transfer: Transfer,
    pub from: Branch,
    pub to: Branch,
    /// Average costs and transfer prices are shown (cost readers only).
    pub costs: bool,
    /// For a dispatcher of an approved transfer: the sender's available stock of each line's
    /// SKU, soonest expiry first (FEFO), outside transit.
    pub stock: Vec<StockBalance>,
    /// For a receiver of a dispatched transfer: the branch's live locations outside transit.
    pub receiving_locations: Vec<Location>,
    /// Before dispatch: each line's transfer price at today's cost, as dispatch would fix it.
    pub quotes: Vec<LineQuote>,
    /// Before dispatch, for cost readers: the transfer markup in force, percent.
    pub markup: Option<Decimal>,
}

/// A line's transfer price at today's cost, before dispatch fixes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineQuote {
    pub line_no: i32,
    /// False when the SKU has no cost yet: dispatch is refused (`NO_COST`). Shown to all.
    pub has_cost: bool,
    /// Cost readers with an approved pricing setting only.
    pub price: Option<TransferPrice>,
}

async fn site<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    id: BranchId,
) -> AppResult<Branch> {
    store
        .get_branch(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("branch"))
}

async fn view<S>(store: &S, principal: &Principal, transfer: Transfer) -> AppResult<TransferView>
where
    S: OrganizationStore + InventoryStore + CostStore + SettingsStore,
{
    let from = site(store, principal, transfer.from_branch).await?;
    let to = site(store, principal, transfer.to_branch).await?;
    let org = principal.organization_id();
    let mut stock = Vec::new();
    if transfer.status == TransferStatus::Approved
        && principal
            .require_at(Permission::TransferDispatch, transfer.from_branch)
            .is_ok()
    {
        let transit: BTreeSet<LocationId> = store
            .list_locations(org, transfer.from_branch)
            .await?
            .into_iter()
            .filter(|l| l.location_type == LocationType::Transit)
            .map(|l| l.id)
            .collect();
        let skus: BTreeSet<_> = transfer.lines.iter().map(|l| l.sku_id).collect();
        for sku in skus {
            let filter = BalanceFilter {
                sku: Some(sku),
                bucket: Some(StockBucket::Available),
                ..Default::default()
            };
            let rows = store
                .list_balances(org, transfer.from_branch, &filter, None, 500)
                .await?;
            stock.extend(
                rows.into_iter()
                    // Stock reserved for customer orders is not picked (ADR 0015).
                    .filter(|b| {
                        b.quantity > b.reserved && !b.expired && !transit.contains(&b.location_id)
                    }),
            );
        }
        stock.sort_by(|a, b| {
            (a.sku_id, a.batch.expires_on, &a.location_code).cmp(&(
                b.sku_id,
                b.batch.expires_on,
                &b.location_code,
            ))
        });
    }
    let mut receiving_locations = Vec::new();
    if transfer.status == TransferStatus::Dispatched
        && principal
            .require_at(Permission::TransferReceive, transfer.to_branch)
            .is_ok()
    {
        receiving_locations = store
            .list_locations(org, transfer.to_branch)
            .await?
            .into_iter()
            .filter(|l| {
                l.active
                    && !matches!(
                        l.location_type,
                        LocationType::Transit | LocationType::Dispatch
                    )
            })
            .collect();
    }
    let costs = can_read_cost(principal);
    let mut quotes = Vec::new();
    let mut markup = None;
    if matches!(
        transfer.status,
        TransferStatus::Draft | TransferStatus::Submitted | TransferStatus::Approved
    ) {
        let settings = if costs {
            match effective_pricing(store, org).await {
                Ok((_, s)) => Some(s),
                Err(AppError::Precondition { .. }) => None,
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        markup = settings.as_ref().map(|s| s.min_markup_main_to_branch);
        for l in &transfer.lines {
            let average = store
                .sku_cost(org, l.sku_id)
                .await?
                .and_then(|c| c.average_cost)
                .filter(|a| *a > Decimal::ZERO);
            let per_unit = if l.quantity > 0 {
                l.base_quantity / l.quantity
            } else {
                1
            };
            quotes.push(LineQuote {
                line_no: l.line_no,
                has_cost: average.is_some(),
                price: settings
                    .as_ref()
                    .and_then(|s| transfer_price(average, per_unit, s)),
            });
        }
    }
    Ok(TransferView {
        transfer,
        from,
        to,
        costs,
        stock,
        receiving_locations,
        quotes,
        markup,
    })
}

async fn load<S: TransferStore>(
    store: &S,
    principal: &Principal,
    id: TransferId,
) -> AppResult<Transfer> {
    let t = store
        .get_transfer(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("transfer"))?;
    if !reads_at(principal, t.from_branch) && !reads_at(principal, t.to_branch) {
        return Err(AppError::NotFound("transfer"));
    }
    Ok(t)
}

fn check_note(note: Option<&str>) -> AppResult<Option<String>> {
    match note.map(str::trim) {
        None | Some("") => Ok(None),
        Some(n) if n.chars().count() > 1000 => {
            Err(AppError::field("note", "must be at most 1000 characters"))
        }
        Some(n) => Ok(Some(n.to_owned())),
    }
}

fn check_lines(lines: &[NewTransferLine]) -> AppResult<()> {
    if lines.is_empty() || lines.len() > MAX_LINES {
        return Err(AppError::field("lines", format!("1-{MAX_LINES} lines")));
    }
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, l) in lines.iter().enumerate() {
        if let Err(e) = rules::quantity("quantity", l.quantity) {
            errors.push(FieldError {
                field: format!("lines[{i}].{}", e.field),
                message: e.message,
            });
        }
        if l.unit_code.trim().is_empty() {
            errors.push(FieldError {
                field: format!("lines[{i}].unit_code"),
                message: "is required".into(),
            });
        }
        if !seen.insert((l.sku, l.unit_code.trim().to_lowercase())) {
            errors.push(FieldError {
                field: format!("lines[{i}]"),
                message: "repeats a SKU and unit: add the quantities on one line".into(),
            });
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation(errors))
    }
}

/// Drafts a transfer from the main warehouse to a branch. Needs `transfers.request` at the
/// receiving branch. `from` defaults to the organization's main warehouse, which a branch
/// requester may not otherwise see.
pub async fn create<S>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    from: Option<BranchId>,
    to: BranchId,
    note: Option<&str>,
    lines: Vec<NewTransferLine>,
) -> AppResult<TransferView>
where
    S: TransferStore + OrganizationStore + InventoryStore + CostStore + SettingsStore,
{
    principal.require_at(Permission::TransferRequest, to)?;
    let from = match from {
        Some(f) => f,
        None => store
            .list_branches(principal.organization_id())
            .await?
            .into_iter()
            .find(|b| b.kind == BranchKind::MainWarehouse && b.active)
            .map(|b| b.id)
            .ok_or_else(|| AppError::field("from_branch_id", "no active main warehouse"))?,
    };
    let sender = site(store, principal, from).await?;
    let receiver = site(store, principal, to).await?;
    let mut errors = Vec::new();
    if sender.kind != BranchKind::MainWarehouse || !sender.active {
        errors.push(FieldError {
            field: "from_branch_id".into(),
            message: "transfers come from the main warehouse".into(),
        });
    }
    if receiver.kind != BranchKind::Branch || !receiver.active {
        errors.push(FieldError {
            field: "to_branch_id".into(),
            message: "transfers go to an active branch".into(),
        });
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let note = check_note(note)?;
    check_lines(&lines)?;
    let t = store
        .create_transfer(
            meta,
            &NewTransfer {
                from,
                to,
                note,
                lines,
            },
        )
        .await?;
    view(store, principal, t).await
}

/// Changes a draft's note or lines. Needs `transfers.request` at the receiving branch.
pub async fn update<S>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: TransferId,
    expected_version: i32,
    note: Option<Option<&str>>,
    lines: Option<Vec<NewTransferLine>>,
) -> AppResult<TransferView>
where
    S: TransferStore + OrganizationStore + InventoryStore + CostStore + SettingsStore,
{
    let t = load(store, principal, id).await?;
    principal.require_at(Permission::TransferRequest, t.to_branch)?;
    let note = match note {
        None => None,
        Some(n) => Some(check_note(n)?),
    };
    if let Some(lines) = &lines {
        check_lines(lines)?;
    }
    let t = store
        .update_transfer(
            meta,
            id,
            &TransferPatch {
                expected_version,
                note,
                lines,
            },
        )
        .await?;
    view(store, principal, t).await
}

/// Submit, approve, reject or cancel.
pub async fn step<S>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: TransferId,
    step: TransferStep,
    expected_version: i32,
    comment: Option<&str>,
) -> AppResult<TransferView>
where
    S: TransferStore + OrganizationStore + InventoryStore + CostStore + SettingsStore,
{
    let t = load(store, principal, id).await?;
    let permission_site = match step {
        TransferStep::Submit => (Permission::TransferRequest, t.to_branch),
        TransferStep::Approve | TransferStep::Reject => {
            (Permission::TransferApprove, t.from_branch)
        }
        // Before approval the requesting branch withdraws it; after, the supplier.
        TransferStep::Cancel if t.status == TransferStatus::Approved => {
            (Permission::TransferApprove, t.from_branch)
        }
        TransferStep::Cancel => (Permission::TransferRequest, t.to_branch),
    };
    principal.require_at(permission_site.0, permission_site.1)?;
    let comment = comment.map(str::trim).filter(|c| !c.is_empty());
    if comment.is_some_and(|c| c.chars().count() > 1000) {
        return Err(AppError::field(
            "comment",
            "must be at most 1000 characters",
        ));
    }
    if matches!(step, TransferStep::Reject | TransferStep::Cancel) && comment.is_none() {
        return Err(AppError::field("comment", "say why"));
    }
    if step.is_decision() && t.is_maker(principal.user_id) {
        return Err(AppError::Forbidden(
            "SELF_APPROVAL: you drafted, edited or submitted this transfer; someone else decides it"
                .into(),
        ));
    }
    let t = store
        .step_transfer(
            meta,
            id,
            &TransferStepInput {
                step,
                expected_version,
                comment: comment.map(str::to_owned),
            },
        )
        .await?;
    view(store, principal, t).await
}

async fn pricing_in_force<S: SettingsStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<PricingInForce> {
    let (version, settings) = effective_pricing(store, principal.organization_id()).await?;
    Ok(PricingInForce {
        version: version.id,
        settings,
    })
}

/// Dispatches an approved transfer from the batches picked. Needs `transfers.dispatch` at the
/// supplying site and an approved pricing setting (it fixes the transfer prices).
pub async fn dispatch<S>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: TransferId,
    input: &DispatchInput,
) -> AppResult<TransferView>
where
    S: TransferStore + OrganizationStore + InventoryStore + CostStore + SettingsStore,
{
    let t = load(store, principal, id).await?;
    principal.require_at(Permission::TransferDispatch, t.from_branch)?;
    if input.picks.is_empty() {
        return Err(AppError::field("picks", "pick at least one batch"));
    }
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, p) in input.picks.iter().enumerate() {
        if let Err(e) = rules::quantity("quantity", p.quantity) {
            errors.push(FieldError {
                field: format!("picks[{i}].{}", e.field),
                message: e.message,
            });
        }
        if !seen.insert((p.line_no, p.batch, p.location)) {
            errors.push(FieldError {
                field: format!("picks[{i}]"),
                message: "repeats a line, batch and location".into(),
            });
        }
    }
    for l in &t.lines {
        let picks = input.picks.iter().filter(|p| p.line_no == l.line_no);
        if picks.clone().count() > MAX_PICKS {
            errors.push(FieldError {
                field: "picks".into(),
                message: format!(
                    "line {} is picked from more than {MAX_PICKS} batches",
                    l.line_no
                ),
            });
        }
        let total: i64 = picks.map(|p| p.quantity.max(0)).sum();
        if total > l.quantity {
            errors.push(FieldError {
                field: "picks".into(),
                message: format!(
                    "line {} asks for {} {}; {total} picked",
                    l.line_no, l.quantity, l.unit_code
                ),
            });
        }
    }
    for (i, p) in input.picks.iter().enumerate() {
        if !t.lines.iter().any(|l| l.line_no == p.line_no) {
            errors.push(FieldError {
                field: format!("picks[{i}].line_no"),
                message: "is not a line of this transfer".into(),
            });
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let pricing = pricing_in_force(store, principal).await?;
    let t = store.dispatch_transfer(meta, id, input, &pricing).await?;
    view(store, principal, t).await
}

/// Receives a dispatched transfer. Needs `transfers.receive` at the receiving branch.
pub async fn receive<S>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: TransferId,
    input: &ReceiveInput,
) -> AppResult<TransferView>
where
    S: TransferStore + OrganizationStore + InventoryStore + CostStore + SettingsStore,
{
    let t = load(store, principal, id).await?;
    principal.require_at(Permission::TransferReceive, t.to_branch)?;
    let mut errors = Vec::new();
    let picks: Vec<_> = t
        .lines
        .iter()
        .flat_map(|l| l.picks.iter().map(move |p| (l.line_no, p)))
        .collect();
    for (i, r) in input.picks.iter().enumerate() {
        match picks
            .iter()
            .find(|(n, p)| *n == r.line_no && p.pick_no == r.pick_no)
        {
            None => errors.push(FieldError {
                field: format!("picks[{i}]"),
                message: "is not a dispatched batch of this transfer".into(),
            }),
            Some((_, p)) => {
                if let Err(e) = rules::receipt_split(p.quantity, r.received, r.damaged) {
                    errors.push(FieldError {
                        field: format!("picks[{i}].{}", e.field),
                        message: e.message,
                    });
                }
            }
        }
    }
    for (n, p) in &picks {
        let given = input
            .picks
            .iter()
            .filter(|r| r.line_no == *n && r.pick_no == p.pick_no)
            .count();
        if given != 1 && t.status == TransferStatus::Dispatched {
            errors.push(FieldError {
                field: "picks".into(),
                message: format!(
                    "give what arrived of every dispatched batch once (line {n}, batch {})",
                    p.lot_number
                ),
            });
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let pricing = pricing_in_force(store, principal).await?;
    let t = store.receive_transfer(meta, id, input, &pricing).await?;
    view(store, principal, t).await
}

/// Settles part of a short quantity: found (it arrives now) or lost (written off from
/// transit). Needs `transfers.approve` at the supplying site, and a reason.
pub async fn resolve<S>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    id: TransferId,
    input: &ResolveInput,
) -> AppResult<TransferView>
where
    S: TransferStore + OrganizationStore + InventoryStore + CostStore + SettingsStore,
{
    let t = load(store, principal, id).await?;
    principal.require_at(Permission::TransferApprove, t.from_branch)?;
    let reason = input.reason.trim();
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err(AppError::field(
            "reason",
            "1-500 characters: say what happened",
        ));
    }
    if t.status == TransferStatus::Received {
        let pick = t
            .lines
            .iter()
            .filter(|l| l.line_no == input.line_no)
            .flat_map(|l| &l.picks)
            .find(|p| p.pick_no == input.pick_no)
            .ok_or_else(|| {
                AppError::field("pick_no", "is not a dispatched batch of this transfer")
            })?;
        rules::resolution(pick.open_short(), input.quantity).map_err(|e| field(e, ""))?;
    }
    let pricing = match input.kind {
        ResolutionKind::Found => pricing_in_force(store, principal).await?,
        // A loss prices nothing, but the store takes the setting all the same.
        ResolutionKind::Lost => pricing_in_force(store, principal).await?,
    };
    let input = ResolveInput {
        reason: reason.to_owned(),
        ..input.clone()
    };
    let t = store.resolve_transfer(meta, id, &input, &pricing).await?;
    view(store, principal, t).await
}

pub async fn get<S>(store: &S, principal: &Principal, id: TransferId) -> AppResult<TransferView>
where
    S: TransferStore + OrganizationStore + InventoryStore + CostStore + SettingsStore,
{
    let t = load(store, principal, id).await?;
    view(store, principal, t).await
}

pub struct TransferPage {
    pub items: Vec<TransferSummary>,
    pub branches: Vec<Branch>,
    pub next_before: Option<i32>,
}

/// Transfers to or from the sites the principal reads, newest first.
pub async fn list<S>(
    store: &S,
    principal: &Principal,
    mut filter: TransferFilter,
) -> AppResult<TransferPage>
where
    S: TransferStore + OrganizationStore,
{
    if !(1..=200).contains(&filter.limit) {
        return Err(AppError::field("limit", "must be between 1 and 200"));
    }
    let branches = store.list_branches(principal.organization_id()).await?;
    let visible: Vec<BranchId> = branches
        .iter()
        .filter(|b| reads_at(principal, b.id))
        .map(|b| b.id)
        .collect();
    if visible.is_empty() {
        return Err(AppError::Forbidden(
            "reading transfers needs a transfer permission or inventory.stock.read at a site"
                .into(),
        ));
    }
    if filter.branch.is_some_and(|b| !visible.contains(&b)) {
        return Err(AppError::NotFound("branch"));
    }
    filter.visible = Some(visible);
    let limit = filter.limit as usize;
    filter.limit += 1;
    let mut items = store
        .list_transfers(principal.organization_id(), &filter)
        .await?;
    let next_before = if items.len() > limit {
        items.truncate(limit);
        items.last().map(|t| t.number)
    } else {
        None
    };
    Ok(TransferPage {
        items,
        branches,
        next_before,
    })
}
