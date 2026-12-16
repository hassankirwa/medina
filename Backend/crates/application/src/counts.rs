//! Stock counts (stock take; plan `stock-take`, ADR 0018).
//!
//! - Start (`inventory.count.post` or `inventory.count.approve` at the site): the scope is
//!   chosen locations (none: every active countable location) and chosen SKUs, products or
//!   categories (none: every SKU); the sheet is the scope's balances now. Freeze is chosen at
//!   the start (on unless asked otherwise). A location + SKU is in at most one open count.
//! - Count (`inventory.count.post`): blind. A counter saves a quantity in any unit of the SKU
//!   (zero: none found) on a sheet line, or adds found stock. The balance when the count is
//!   saved becomes the line's expected quantity.
//! - Submit (`inventory.count.post`): refused while a line has no count.
//! - Review (`inventory.count.approve`, never someone who counted or submitted it): sees the
//!   expected quantity, the variance, whether the balance moved since, reserved stock the
//!   variance would cut into and (cost readers only) the value at average cost. Sends lines
//!   back for a recount, approves (every variance needs a reason: one for all and per-line
//!   overrides) or cancels with a reason. Approval posts the variances as `count` postings of
//!   at most 500 lines and one entry in the Stock journal (losses Dr 5150 / Cr 1200, gains the
//!   reverse) at average cost.
//! - Lift the freeze early with a reason (`inventory.count.approve`).

use std::collections::BTreeMap;

use medina_domain::finance::entry::{EntryDraft, LineDraft, Partner, Side, Source};
use medina_domain::finance::money::Money;
use medina_domain::identity::Permission;
use medina_domain::inventory::counts::{
    self, CountError, CountStatus, CountValue, check_scope, line_reason, step_reason,
};
use medina_domain::inventory::{Expiry, LotNumber, StockBucket};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, ProductCategoryId, ProductId, SkuId, StockCountId,
    StockCountLineId,
};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::opening_invoices::today;
use crate::ports::counts::{
    ApprovedLine, CountCommand, CountFilter, CountLine, CountStore, Entered, FoundBatch, FoundLine,
    NewCount, SaveCount, StockCount, StockCountSummary,
};
use crate::ports::finance::FinanceStore;
use crate::ports::store::OrganizationStore;
use crate::pricing::can_read_cost;

/// The Stock journal and the accounts a count posts to (gate 2 A; changeable by mapping).
pub const STOCK_JOURNAL: &str = "STK";
pub const INVENTORY_ACCOUNT: &str = "1200";
pub const COUNT_DIFFERENCES_ACCOUNT: &str = "5150";
/// The source kind of a count's postings and finance entry.
pub const COUNT_SOURCE: &str = "stock_count";

fn field(e: CountError) -> AppError {
    AppError::field(e.field, e.message)
}

/// Reads a count: counters and reviewers at its site.
pub fn reads_at(p: &Principal, site: BranchId) -> bool {
    p.require_at(Permission::CountPost, site).is_ok()
        || p.require_at(Permission::CountApprove, site).is_ok()
}

fn require_reader(p: &Principal, site: BranchId) -> AppResult<()> {
    if reads_at(p, site) {
        Ok(())
    } else {
        Err(AppError::NotFound("stock count"))
    }
}

/// Took part as a counter or the submitter: never reviews it (four eyes).
fn took_part(p: &Principal, c: &StockCount) -> bool {
    c.submitted_by == Some(p.user_id) || c.counters.contains(&p.user_id)
}

/// What the caller may see of a line: reviewers see expected quantities and variances, cost
/// readers among them the value at cost; counters count blind.
fn view_line(reviewer: bool, cost: bool, l: &mut CountLine) {
    if !reviewer {
        l.expected_base = None;
        l.variance = None;
        l.moved_since_counted = None;
        l.current_base = None;
        l.reserved = None;
        l.reserved_shortfall = None;
        l.posted_quantity = None;
        l.balance_posting_id = None;
        l.current_posting_id = None;
        for h in &mut l.history {
            h.expected_base = None;
        }
    }
    if !cost {
        l.unit_cost = None;
        l.value = None;
    }
}

/// Whether the caller counts blind at `site` (expected quantities and variances hidden).
pub fn blind(p: &Principal, site: BranchId) -> bool {
    !sees(p, site).0
}

fn sees(p: &Principal, site: BranchId) -> (bool, bool) {
    let reviewer = p.require_at(Permission::CountApprove, site).is_ok();
    (reviewer, reviewer && can_read_cost(p))
}

/// What the caller may see of a count (see [`view_line`]).
pub fn view(p: &Principal, mut c: StockCount) -> StockCount {
    let (reviewer, cost) = sees(p, c.branch_id);
    for l in &mut c.lines {
        view_line(reviewer, cost, l);
    }
    c
}

/// Derives a line's review figures from what the store read.
fn review_line(status: CountStatus, l: &mut CountLine) {
    let open = status.open();
    l.variance = l
        .counted_base
        .zip(l.expected_base)
        .map(|(counted, expected)| counts::variance(counted, expected));
    if status == CountStatus::Posted {
        l.variance = l.posted_quantity.or(l.variance);
    }
    l.moved_since_counted =
        (open && l.counted_base.is_some()).then(|| l.current_posting_id != l.balance_posting_id);
    l.reserved_shortfall = match (open, l.variance, l.current_base, l.reserved) {
        (true, Some(v), Some(now), Some(reserved)) if l.bucket == StockBucket::Available => {
            Some((reserved - (now + v)).max(0))
        }
        (true, Some(_), _, _) => Some(0),
        _ => None,
    };
    l.value = l
        .variance
        .zip(l.unit_cost)
        .and_then(|(v, cost)| counts::value(v, cost));
}

/// Derives each line's review figures.
pub fn review(c: &mut StockCount) {
    for l in &mut c.lines {
        review_line(c.status, l);
    }
}

fn shown_line(p: &Principal, site: BranchId, status: CountStatus, mut l: CountLine) -> CountLine {
    review_line(status, &mut l);
    let (reviewer, cost) = sees(p, site);
    view_line(reviewer, cost, &mut l);
    l
}

async fn load<S: CountStore>(store: &S, p: &Principal, id: StockCountId) -> AppResult<StockCount> {
    let mut c = store
        .get_count(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("stock count"))?;
    require_reader(p, c.branch_id)?;
    review(&mut c);
    Ok(c)
}

fn shown(p: &Principal, mut c: StockCount) -> StockCount {
    review(&mut c);
    view(p, c)
}

/// What is asked to start a count.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartInput {
    pub site: Option<BranchId>,
    pub location_ids: Vec<LocationId>,
    pub sku_ids: Vec<SkuId>,
    pub product_ids: Vec<ProductId>,
    pub category_ids: Vec<ProductCategoryId>,
    /// Defaults to on (gate 2 C).
    pub freeze: Option<bool>,
    pub note: Option<String>,
}

fn unique<T: Ord + Copy>(items: &[T]) -> Vec<T> {
    let mut v = items.to_vec();
    v.sort();
    v.dedup();
    v
}

/// Starts a count at a site. Requires `inventory.count.post` or `inventory.count.approve`
/// there, and an `Idempotency-Key`.
pub async fn start<S: CountStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &StartInput,
) -> AppResult<StockCount> {
    let site = input
        .site
        .ok_or_else(|| AppError::field("site_id", "is required"))?;
    if !reads_at(p, site) {
        p.require_at(Permission::CountPost, site)?;
    }
    check_scope(&[
        ("location_ids", input.location_ids.len()),
        ("sku_ids", input.sku_ids.len()),
        ("product_ids", input.product_ids.len()),
        ("category_ids", input.category_ids.len()),
    ])
    .map_err(field)?;
    let note = match input.note.as_deref().map(str::trim) {
        Some(n) if n.chars().count() > 1000 => {
            return Err(AppError::field("note", "must be at most 1000 characters"));
        }
        Some(n) if !n.is_empty() => Some(n.to_owned()),
        _ => None,
    };
    let c = store
        .start_count(
            &p.command(request_id, Some(idempotency)),
            &NewCount {
                id: StockCountId::new(),
                site,
                locations: unique(&input.location_ids),
                skus: unique(&input.sku_ids),
                products: unique(&input.product_ids),
                categories: unique(&input.category_ids),
                freeze: input.freeze.unwrap_or(true),
                note,
            },
        )
        .await?;
    Ok(shown(p, c))
}

pub async fn get<S: CountStore>(
    store: &S,
    p: &Principal,
    id: StockCountId,
) -> AppResult<StockCount> {
    let c = load(store, p, id).await?;
    Ok(view(p, c))
}

/// Counts at the sites the caller counts or reviews at, newest first.
pub async fn list<S: CountStore + OrganizationStore>(
    store: &S,
    p: &Principal,
    mut filter: CountFilter,
    page: Page,
) -> AppResult<Paged<StockCountSummary>> {
    let visible: Vec<BranchId> = store
        .list_branches(p.organization_id())
        .await?
        .iter()
        .filter(|b| reads_at(p, b.id))
        .map(|b| b.id)
        .collect();
    if visible.is_empty() {
        return Err(AppError::Forbidden(
            "reading stock counts needs inventory.count.post or inventory.count.approve at a site"
                .into(),
        ));
    }
    if filter.site.is_some_and(|s| !visible.contains(&s)) {
        return Err(AppError::NotFound("branch"));
    }
    filter.visible = visible;
    store.list_counts(p.organization_id(), &filter, page).await
}

fn entered(quantity: i64, unit: Option<&str>) -> AppResult<Entered> {
    let quantity = counts::entered(quantity).map_err(field)?;
    let unit = unit
        .map(|u| {
            medina_domain::catalogue::packaging::UnitCode::parse("unit", u)
                .map_err(|e| AppError::field("unit", e.to_string()))
        })
        .transpose()?;
    Ok(Entered { quantity, unit })
}

async fn counter<S: CountStore>(
    store: &S,
    p: &Principal,
    id: StockCountId,
) -> AppResult<StockCount> {
    let c = load(store, p, id).await?;
    p.require_at(Permission::CountPost, c.branch_id)?;
    Ok(c)
}

/// Saves a count on a line (`inventory.count.post`). Versioned by the line's version.
#[allow(clippy::too_many_arguments)]
pub async fn save_line<S: CountStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StockCountId,
    line: StockCountLineId,
    expected_version: i32,
    quantity: i64,
    unit: Option<&str>,
) -> AppResult<CountLine> {
    let c = counter(store, p, id).await?;
    let entered = entered(quantity, unit)?;
    let (status, l) = store
        .save_count(
            &p.command(request_id, Some(idempotency)),
            id,
            &SaveCount {
                line,
                expected_version,
                entered,
            },
        )
        .await?;
    Ok(shown_line(p, c.branch_id, status, l))
}

/// Found stock as asked: a recorded batch, or a lot with its expiry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundInput {
    pub location_id: LocationId,
    pub sku_id: SkuId,
    pub batch_id: Option<BatchId>,
    pub lot_number: Option<String>,
    pub expiry: Option<String>,
    pub bucket: Option<StockBucket>,
    pub quantity: i64,
    pub unit: Option<String>,
}

/// Adds found stock with its count (`inventory.count.post`).
pub async fn add_line<S: CountStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StockCountId,
    input: &FoundInput,
) -> AppResult<CountLine> {
    let c = counter(store, p, id).await?;
    let batch = match (input.batch_id, &input.lot_number, &input.expiry) {
        (Some(b), None, None) => FoundBatch::Id(b),
        (None, Some(lot), Some(expiry)) => FoundBatch::Lot {
            lot_number: LotNumber::parse(lot).map_err(|e| AppError::field(e.field, e.message))?,
            expiry: Expiry::parse(expiry).map_err(|e| AppError::field(e.field, e.message))?,
        },
        _ => {
            return Err(AppError::field(
                "batch_id",
                "give a recorded batch_id, or a lot_number with its expiry",
            ));
        }
    };
    let entered = entered(input.quantity, input.unit.as_deref())?;
    let (status, l) = store
        .add_found(
            &p.command(request_id, Some(idempotency)),
            id,
            &FoundLine {
                id: StockCountLineId::new(),
                location: input.location_id,
                sku: input.sku_id,
                batch,
                bucket: input.bucket.unwrap_or(StockBucket::Available),
                entered,
            },
        )
        .await?;
    Ok(shown_line(p, c.branch_id, status, l))
}

/// Submits a count for review (`inventory.count.post`): every line needs a count.
pub async fn submit<S: CountStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StockCountId,
    expected_version: i32,
) -> AppResult<StockCount> {
    counter(store, p, id).await?;
    let c = store
        .step_count(
            &p.command(request_id, Some(idempotency)),
            id,
            expected_version,
            CountCommand::Submit,
        )
        .await?;
    Ok(shown(p, c))
}

async fn reviewer<S: CountStore>(
    store: &S,
    p: &Principal,
    id: StockCountId,
) -> AppResult<StockCount> {
    let c = load(store, p, id).await?;
    p.require_at(Permission::CountApprove, c.branch_id)?;
    Ok(c)
}

/// Sends lines back for a blind recount (`inventory.count.approve`, not a counter or the
/// submitter).
#[allow(clippy::too_many_arguments)]
pub async fn recount<S: CountStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StockCountId,
    expected_version: i32,
    lines: &[StockCountLineId],
) -> AppResult<StockCount> {
    let c = reviewer(store, p, id).await?;
    if took_part(p, &c) {
        return Err(AppError::SelfApproval);
    }
    let lines = unique(lines);
    if lines.is_empty() {
        return Err(AppError::field(
            "line_ids",
            "name at least one line to recount",
        ));
    }
    let c = store
        .step_count(
            &p.command(request_id, Some(idempotency)),
            id,
            expected_version,
            CountCommand::Recount { lines: &lines },
        )
        .await?;
    Ok(shown(p, c))
}

/// A reason for one line, overriding the reason for all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineReasonInput {
    pub line_id: StockCountLineId,
    pub reason: String,
}

/// The Stock journal entry for a count's variances at average cost; `None` when they are worth
/// nothing (no variance, or no cost known).
async fn posting<S: FinanceStore>(
    store: &S,
    p: &Principal,
    c: &StockCount,
) -> AppResult<Option<EntryDraft>> {
    let mut total = CountValue::default();
    for l in &c.lines {
        if let (Some(v), Some(cost)) = (l.variance, l.unit_cost)
            && let Some(value) = counts::value(v, cost)
        {
            total.add(value);
        }
    }
    if total.is_zero() {
        return Ok(None);
    }
    let org = p.organization_id();
    let missing = |what: &str| AppError::Precondition {
        code: "STOCK_COUNT_ACCOUNTS",
        message: format!("{what} is missing from the chart"),
    };
    let chart: BTreeMap<String, _> = store
        .list_accounts(org)
        .await?
        .into_iter()
        .filter(|a| a.active)
        .map(|a| (a.code, a.id))
        .collect();
    let account = |code: &str| chart.get(code).copied().ok_or_else(|| missing(code));
    let inventory = account(INVENTORY_ACCOUNT)?;
    let differences = account(COUNT_DIFFERENCES_ACCOUNT)?;
    let journal = store
        .list_journals(org)
        .await?
        .into_iter()
        .find(|j| j.code == STOCK_JOURNAL && j.active)
        .map(|j| j.id)
        .ok_or_else(|| missing("the Stock journal"))?;
    let money = |d: Decimal| {
        Money::from_decimal("amount", d).map_err(|e| AppError::Precondition {
            code: "ENTRY_RULES",
            message: e.to_string(),
        })
    };
    let line = |account, side, amount: Money, text: &str| LineDraft {
        account,
        partner: Partner::None,
        description: Some(text.to_owned()),
        tax_code: None,
        due_date: None,
        side,
        amount,
    };
    let mut lines = Vec::with_capacity(4);
    if total.losses > Decimal::ZERO {
        let m = money(total.losses)?;
        lines.push(line(differences, Side::Debit, m, "Stock count losses"));
        lines.push(line(inventory, Side::Credit, m, "Stock count losses"));
    }
    if total.gains > Decimal::ZERO {
        let m = money(total.gains)?;
        lines.push(line(inventory, Side::Debit, m, "Stock count gains"));
        lines.push(line(differences, Side::Credit, m, "Stock count gains"));
    }
    let entry = EntryDraft {
        branch: c.branch_id,
        journal,
        date: today(),
        source: Source {
            kind: COUNT_SOURCE.into(),
            id: c.id.as_uuid(),
        },
        description: Some(format!("Stock count {}", c.reference)),
        // The count records the approval.
        approved_by: None,
        lines,
    };
    entry.validate().map_err(|e| AppError::Precondition {
        code: "ENTRY_RULES",
        message: e.to_string(),
    })?;
    Ok(Some(entry))
}

/// Approves a submitted count (`inventory.count.approve`, not a counter or the submitter):
/// every variance needs a reason (`reason` for all, `lines` to override); the variances post
/// with the finance entry in one transaction.
#[allow(clippy::too_many_arguments)]
pub async fn approve<S: CountStore + FinanceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StockCountId,
    expected_version: i32,
    reason: Option<&str>,
    overrides: &[LineReasonInput],
) -> AppResult<StockCount> {
    let c = reviewer(store, p, id).await?;
    if took_part(p, &c) {
        return Err(AppError::SelfApproval);
    }
    let meta = p.command(request_id, Some(idempotency));
    // A replay answers from the first call; anything else is refused by the store.
    if c.status != CountStatus::Submitted {
        let c = store
            .step_count(
                &meta,
                id,
                expected_version,
                CountCommand::Approve {
                    lines: &[],
                    entry: None,
                },
            )
            .await?;
        return Ok(shown(p, c));
    }
    let by_line: BTreeMap<StockCountLineId, &str> = overrides
        .iter()
        .map(|o| (o.line_id, o.reason.as_str()))
        .collect();
    if let Some(unknown) = overrides
        .iter()
        .position(|o| !c.lines.iter().any(|l| l.id == o.line_id))
    {
        return Err(AppError::field(
            format!("lines[{unknown}].line_id"),
            "not a line of this count",
        ));
    }
    let mut errors = Vec::new();
    let mut approved = Vec::with_capacity(c.lines.len());
    for l in &c.lines {
        let variance = l.variance.unwrap_or(0);
        let asked = by_line.get(&l.id).copied().or(reason);
        match line_reason(variance, asked) {
            Ok(r) => approved.push(ApprovedLine {
                line: l.id,
                reason: if variance == 0 { None } else { r },
            }),
            Err(e) => errors.push(FieldError {
                field: format!("lines.{}.reason", l.line_no),
                message: format!("line {}: {}", l.line_no, e.message),
            }),
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let entry = posting(store, p, &c).await?;
    let c = store
        .step_count(
            &meta,
            id,
            expected_version,
            CountCommand::Approve {
                lines: &approved,
                entry: entry.as_ref(),
            },
        )
        .await?;
    Ok(shown(p, c))
}

/// Cancels an open count with a reason (`inventory.count.approve`): nothing posts.
pub async fn cancel<S: CountStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StockCountId,
    expected_version: i32,
    reason: &str,
) -> AppResult<StockCount> {
    reviewer(store, p, id).await?;
    let reason = step_reason(reason).map_err(field)?;
    let c = store
        .step_count(
            &p.command(request_id, Some(idempotency)),
            id,
            expected_version,
            CountCommand::Cancel { reason: &reason },
        )
        .await?;
    Ok(shown(p, c))
}

/// Lifts an open count's freeze early with a reason (`inventory.count.approve`).
pub async fn lift_freeze<S: CountStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StockCountId,
    expected_version: i32,
    reason: &str,
) -> AppResult<StockCount> {
    reviewer(store, p, id).await?;
    let reason = step_reason(reason).map_err(field)?;
    let c = store
        .step_count(
            &p.command(request_id, Some(idempotency)),
            id,
            expected_version,
            CountCommand::LiftFreeze { reason: &reason },
        )
        .await?;
    Ok(shown(p, c))
}
