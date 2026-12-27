//! Stock ledger use cases (increment 3, ADR 0012).
//!
//! Permissions are per site: `inventory.receive.post` for receipts, `inventory.issue.post`
//! for issues, `inventory.quality.release` for bucket moves, `inventory.adjust.post` for
//! adjustments and reversals, `inventory.stock.read` to read a posting.
//!
//! The functions after the use cases are the rules the store applies inside its transaction,
//! once it has read the SKU, its units, the batches and the balances.

use medina_domain::catalogue::packaging::{Conversion, DiscreteQuantity, UnitUse};
use medina_domain::identity::Permission;
use medina_domain::inventory::{
    InventoryError, PostingKind, StockBucket, check_line, check_reason,
};
use std::collections::BTreeMap;

use medina_domain::shared::ids::{BranchId, PostingId, SkuId, SkuUomId};

use crate::catalogue::{convert, invalid_uom, quantity_error};
use crate::context::CommandMeta;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::organization::get_branch;
use crate::ports::catalogue::ApprovedUnit;
use crate::ports::inventory::{
    BalanceFilter, BalanceKey, BatchRef, InventoryStore, LedgerDifference, NewPosting, Posting,
    PostingFilter, PostingLine, PostingSource, PostingSummary, SkuStock, StockBalance,
};
use crate::ports::store::OrganizationStore;

/// The source kind of a reversal (`inventory_postings_reversal_source`).
pub const REVERSAL_SOURCE: &str = "posting_reversal";

/// The source kind of an adjustment made through the API: each request is its own document.
pub const ADJUSTMENT_SOURCE: &str = "stock_adjustment";

/// Who may post each kind, at the posting's site.
pub fn posting_permission(kind: PostingKind) -> Permission {
    match kind {
        PostingKind::Receipt => Permission::ReceivePost,
        PostingKind::Issue => Permission::IssuePost,
        PostingKind::BucketMove => Permission::QualityRelease,
        PostingKind::Adjustment | PostingKind::Reversal => Permission::AdjustPost,
        PostingKind::TransferDispatch => Permission::TransferDispatch,
        PostingKind::TransitRelease | PostingKind::TransferReceipt => Permission::TransferReceive,
        PostingKind::SalesPick | PostingKind::PickReturn => Permission::Pick,
        PostingKind::SalesDispatch | PostingKind::SalesDelivery | PostingKind::DeliveryReturn => {
            Permission::DispatchPost
        }
        PostingKind::Count => Permission::CountApprove,
        PostingKind::BinMove => Permission::WarehouseStockMove,
    }
}

/// Posts a stock change at its site. Workflows (goods receiving, dispatch, counts) and the
/// adjustment API all post through here.
pub async fn post_stock<S: InventoryStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    posting: &NewPosting,
) -> AppResult<Posting> {
    principal.require_at(posting_permission(posting.kind), posting.site)?;
    validate(posting)?;
    // A quality decision posts its own bucket move (warehouse plan D6); none is made here.
    if posting.source.kind == "quality_decision" {
        return Err(AppError::field(
            "source.kind",
            "quality decisions are made on their goods receipt",
        ));
    }
    store.post(meta, posting).await
}

/// Posts a reasoned adjustment at `site` as a document of its own. Needs
/// `inventory.adjust.post` there. Retries are made safe by the request's idempotency key.
pub async fn post_adjustment<S: InventoryStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    site: BranchId,
    reason: Option<String>,
    lines: Vec<PostingLine>,
) -> AppResult<Posting> {
    let posting = NewPosting {
        site,
        kind: PostingKind::Adjustment,
        source: PostingSource {
            kind: ADJUSTMENT_SOURCE.into(),
            id: uuid::Uuid::now_v7(),
        },
        reason,
        lines,
    };
    post_stock(store, principal, meta, &posting).await
}

/// Reverses a posting, once, with a reason. Needs `inventory.adjust.post` at its site.
pub async fn reverse_posting<S: InventoryStore>(
    store: &S,
    principal: &Principal,
    meta: &CommandMeta,
    posting: PostingId,
    reason: &str,
) -> AppResult<Posting> {
    check_reason(PostingKind::Reversal, Some(reason)).map_err(|e| posting_field(&e))?;
    let original = visible(store, principal, posting).await?;
    principal.require_at(Permission::AdjustPost, original.site)?;
    if matches!(
        original.kind,
        PostingKind::TransferDispatch
            | PostingKind::TransitRelease
            | PostingKind::TransferReceipt
            | PostingKind::SalesPick
            | PostingKind::SalesDispatch
            | PostingKind::SalesDelivery
            | PostingKind::DeliveryReturn
            | PostingKind::PickReturn
    ) {
        return Err(AppError::InvalidState(
            "transfer and order postings are settled through their transfer or order, \
             not reversed"
                .into(),
        ));
    }
    if original.kind == PostingKind::Count {
        return Err(AppError::InvalidState(
            "a count posting is not reversed; start a new count to correct it".into(),
        ));
    }
    store.reverse(meta, posting, reason.trim()).await
}

/// One posting with its lines. Needs `inventory.stock.read` at its site; any other posting
/// is not found.
pub async fn get_posting<S: InventoryStore>(
    store: &S,
    principal: &Principal,
    posting: PostingId,
) -> AppResult<Posting> {
    visible(store, principal, posting).await
}

/// What a reader may see of a site's stock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StockView {
    /// Lot numbers and expiry dates (`inventory.batch.read`); otherwise only batch ids and
    /// whether each batch has expired.
    pub batch_detail: bool,
}

/// A site the caller can see, with `inventory.stock.read` there. A site outside the
/// caller's branches is not found.
async fn readable_site<S: OrganizationStore>(
    store: &S,
    principal: &Principal,
    site: BranchId,
) -> AppResult<StockView> {
    get_branch(store, principal, site).await?;
    principal.require_at(Permission::StockRead, site)?;
    Ok(StockView {
        batch_detail: principal.require_at(Permission::BatchRead, site).is_ok(),
    })
}

/// What a reader may see of one posting.
pub fn posting_view(principal: &Principal, posting: &Posting) -> StockView {
    StockView {
        batch_detail: principal
            .require_at(Permission::BatchRead, posting.site)
            .is_ok(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalancePage {
    pub items: Vec<StockBalance>,
    /// Continue after this key; absent on the last page.
    pub next: Option<BalanceKey>,
    pub view: StockView,
}

/// A site's balances, by SKU, location, batch and bucket. Needs `inventory.stock.read` at
/// the site.
pub async fn list_balances<S: InventoryStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    site: BranchId,
    filter: &BalanceFilter,
    after: Option<BalanceKey>,
    limit: Option<u32>,
) -> AppResult<BalancePage> {
    let view = readable_site(store, principal, site).await?;
    let limit = page_limit(limit)?;
    let mut items = store
        .list_balances(principal.organization_id(), site, filter, after, limit + 1)
        .await?;
    let next = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(StockBalance::key)
    } else {
        None
    };
    Ok(BalancePage { items, next, view })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingPage {
    pub items: Vec<PostingSummary>,
    /// Pass as `before` for the next (older) page; absent on the last page.
    pub next_before: Option<i64>,
}

/// A site's postings, newest first, optionally only those of a kind, moving a SKU, posted
/// between two of the site's local dates or from one kind of document. Needs
/// `inventory.stock.read` at the site.
pub async fn list_postings<S: InventoryStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    site: BranchId,
    filter: &PostingFilter,
    before: Option<i64>,
    limit: Option<u32>,
) -> AppResult<PostingPage> {
    readable_site(store, principal, site).await?;
    let limit = page_limit(limit)?;
    if let (Some(from), Some(to)) = (filter.from, filter.to)
        && to < from
    {
        return Err(AppError::field("to", "must be on or after `from`"));
    }
    let mut items = store
        .list_postings(principal.organization_id(), site, filter, before, limit + 1)
        .await?;
    let next_before = if items.len() > limit as usize {
        items.truncate(limit as usize);
        items.last().map(|p| p.site_seq)
    } else {
        None
    };
    Ok(PostingPage { items, next_before })
}

/// Balances at a site that differ from the sum of their ledger entries: empty when the
/// ledger and the balances agree. Needs `inventory.stock.read` at the site.
pub async fn reconcile<S: InventoryStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    site: BranchId,
) -> AppResult<Vec<LedgerDifference>> {
    readable_site(store, principal, site).await?;
    store
        .ledger_differences(principal.organization_id(), site)
        .await
}

/// Stock of `skus` at a site, for search and other screens: every SKU asked for is in the
/// answer, with zero where the site has none. Needs `inventory.stock.read` at the site; a
/// site outside the caller's branches is not found.
pub async fn site_stock<S: InventoryStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    site: BranchId,
    skus: &[SkuId],
) -> AppResult<BTreeMap<SkuId, SkuStock>> {
    readable_site(store, principal, site).await?;
    let mut stock: BTreeMap<SkuId, SkuStock> =
        skus.iter().map(|s| (*s, SkuStock::default())).collect();
    if skus.is_empty() {
        return Ok(stock);
    }
    for (sku, found) in store
        .sku_stock(principal.organization_id(), site, skus)
        .await?
    {
        if let Some(entry) = stock.get_mut(&sku) {
            *entry = found;
        }
    }
    Ok(stock)
}

fn page_limit(limit: Option<u32>) -> AppResult<u32> {
    crate::context::Page::new(limit, None).map(|p| p.limit)
}

async fn visible<S: InventoryStore>(
    store: &S,
    principal: &Principal,
    posting: PostingId,
) -> AppResult<Posting> {
    let found = store
        .get_posting(principal.organization_id(), posting)
        .await?
        .ok_or(AppError::NotFound("posting"))?;
    if principal
        .require_at(Permission::StockRead, found.site)
        .is_err()
    {
        return Err(AppError::NotFound("posting"));
    }
    Ok(found)
}

/// Field-level checks that need no database: the source, the reason, and each line's kind,
/// bucket, direction and batch.
pub fn validate(posting: &NewPosting) -> AppResult<()> {
    let mut errors = Vec::new();
    let source = &posting.source.kind;
    let source_ok = (1..=50).contains(&source.len())
        && source.starts_with(|c: char| c.is_ascii_lowercase())
        && source
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !source_ok || source == REVERSAL_SOURCE {
        errors.push(FieldError {
            field: "source.kind".into(),
            message: "must be a document kind such as goods_receipt".into(),
        });
    }
    if let Err(e) = check_reason(posting.kind, posting.reason.as_deref()) {
        errors.push(posting_error(&e));
    }
    if posting.lines.is_empty() || posting.lines.len() > medina_domain::inventory::MAX_LINES {
        errors.push(FieldError {
            field: "lines".into(),
            message: "a posting has 1-500 lines".into(),
        });
    }
    for (i, line) in posting.lines.iter().enumerate() {
        if let Err(e) = check_line(posting.kind, line.bucket, line.quantity) {
            errors.push(line_error(i, &e));
        }
        if matches!(line.batch, BatchRef::Lot { .. }) && line.quantity < 0 {
            errors.push(FieldError {
                field: format!("lines[{i}].batch"),
                message: "stock is taken from a recorded batch: give its batch_id".into(),
            });
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(AppError::Validation(errors))
    }
}

fn posting_error(e: &InventoryError) -> FieldError {
    FieldError {
        field: e.field.into(),
        message: e.message.into(),
    }
}

fn posting_field(e: &InventoryError) -> AppError {
    AppError::Validation(vec![posting_error(e)])
}

fn line_error(i: usize, e: &InventoryError) -> FieldError {
    FieldError {
        field: format!("lines[{i}].{}", e.field),
        message: e.message.into(),
    }
}

/// A line's error, named by its position in the request.
pub fn at_line(i: usize, e: &InventoryError) -> AppError {
    AppError::Validation(vec![line_error(i, e)])
}

/// Field error on line `i`.
pub fn line_field(i: usize, field: &str, message: impl Into<String>) -> AppError {
    AppError::field(format!("lines[{i}].{field}"), message)
}

/// How a line's entered quantity becomes base units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineFactor {
    pub sku_uom_id: Option<SkuUomId>,
    pub numerator: u32,
    pub denominator: u32,
    pub base_quantity: u64,
}

/// Converts line `i`'s `entered` quantity with `approved`, the SKU's approved version of the
/// line's unit (if any). Receipts must use a unit allowed for purchase and issues one allowed
/// for sale (break-pack stays off, BD-03); other kinds may also use the base unit itself.
/// Nothing is rounded.
pub fn line_factor(
    i: usize,
    kind: PostingKind,
    base_unit: &str,
    unit: &str,
    approved: Option<&ApprovedUnit>,
    entered: u64,
) -> AppResult<LineFactor> {
    let relabel = |error: AppError| match error {
        AppError::InvalidValue {
            code,
            field,
            message,
        } => AppError::InvalidValue {
            code,
            field: format!("lines[{i}].{field}"),
            message,
        },
        AppError::Validation(fields) => AppError::Validation(
            fields
                .into_iter()
                .map(|f| FieldError {
                    field: format!("lines[{i}].{}", f.field),
                    message: f.message,
                })
                .collect(),
        ),
        other => other,
    };
    let quantity = DiscreteQuantity::new("quantity", entered)
        .map_err(quantity_error)
        .map_err(relabel)?;
    let unit_use = match kind {
        PostingKind::Receipt => Some(UnitUse::Purchase),
        PostingKind::Issue => Some(UnitUse::Sale),
        _ => None,
    };
    match (approved, unit_use) {
        (Some(approved), Some(unit_use)) => {
            let converted = convert(approved, unit_use, quantity).map_err(relabel)?;
            Ok(LineFactor {
                sku_uom_id: Some(approved.uom.id),
                numerator: converted.numerator,
                denominator: converted.denominator,
                base_quantity: converted.base_quantity,
            })
        }
        (Some(approved), None) => {
            let uom = &approved.uom;
            let conversion = Conversion::new(u64::from(uom.numerator), u64::from(uom.denominator))
                .map_err(|e| {
                    AppError::internal(format!("stored unit {} is invalid: {e}", uom.id))
                })?;
            let base = conversion
                .to_base(quantity)
                .map_err(quantity_error)
                .map_err(relabel)?;
            Ok(LineFactor {
                sku_uom_id: Some(uom.id),
                numerator: conversion.numerator(),
                denominator: conversion.denominator(),
                base_quantity: base.get(),
            })
        }
        (None, None) if unit == base_unit => Ok(LineFactor {
            sku_uom_id: None,
            numerator: 1,
            denominator: 1,
            base_quantity: entered,
        }),
        (None, _) => Err(relabel(invalid_uom(
            "unit",
            format!("the SKU has no approved unit `{unit}` for this posting"),
        ))),
    }
}

/// Signed base quantity of a line, within the ledger's bounds.
pub fn signed_base(i: usize, entered_sign: i64, base: u64) -> AppResult<i64> {
    let base = i64::try_from(base)
        .ok()
        .filter(|b| *b <= medina_domain::inventory::MAX_QUANTITY);
    match base {
        Some(b) => Ok(if entered_sign < 0 { -b } else { b }),
        None => Err(line_field(i, "quantity", "is larger than any stock can be")),
    }
}

/// Not enough stock in the balance line `i` takes from.
pub fn insufficient_stock(i: usize, bucket: StockBucket, on_hand: i64, wanted: i64) -> AppError {
    AppError::Precondition {
        code: "INSUFFICIENT_STOCK",
        message: format!(
            "line {}: {on_hand} base units {bucket} at this location and batch, {wanted} needed",
            i + 1
        ),
    }
}

pub fn batch_expired(i: usize) -> AppError {
    AppError::Precondition {
        code: "BATCH_EXPIRED",
        message: format!(
            "line {}: the batch has expired at this site; its stock cannot be issued or made available",
            i + 1
        ),
    }
}

pub fn batch_mismatch(i: usize) -> AppError {
    AppError::Precondition {
        code: "BATCH_MISMATCH",
        message: format!(
            "line {}: this lot is recorded for the SKU with another expiry; check the pack",
            i + 1
        ),
    }
}

pub fn unverified_sku(i: usize) -> AppError {
    AppError::Precondition {
        code: "UNVERIFIED_SKU",
        message: format!("line {}: stock is received only for an approved SKU", i + 1),
    }
}

pub fn source_already_posted() -> AppError {
    AppError::Precondition {
        code: "SOURCE_ALREADY_POSTED",
        message: "this document was already posted with other lines".into(),
    }
}

pub fn already_reversed() -> AppError {
    AppError::Precondition {
        code: "ALREADY_REVERSED",
        message: "this posting was already reversed".into(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use medina_domain::catalogue::lifecycle::CatalogueStatus;
    use medina_domain::catalogue::packaging::UnitCode;
    use medina_domain::identity::{Access, BranchScope};
    use medina_domain::inventory::{Expiry, LotNumber};
    use medina_domain::shared::ids::{BranchId, LocationId, OrganizationId, SkuId, UserId};
    use time::OffsetDateTime;
    use uuid::Uuid;

    use super::*;
    use crate::ports::catalogue::{RecordState, SkuUom};
    use crate::ports::inventory::PostingSource;

    fn line(bucket: StockBucket, quantity: i64) -> crate::ports::inventory::PostingLine {
        crate::ports::inventory::PostingLine {
            location_id: LocationId::new(),
            sku_id: SkuId::new(),
            batch: BatchRef::Id(medina_domain::shared::ids::BatchId::new()),
            bucket,
            quantity,
            unit: UnitCode::parse("unit", "pack").expect("unit"),
        }
    }

    fn posting(
        site: BranchId,
        kind: PostingKind,
        lines: Vec<crate::ports::inventory::PostingLine>,
    ) -> NewPosting {
        NewPosting {
            site,
            kind,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: (kind == PostingKind::Adjustment).then(|| "Synthetic".into()),
            lines,
        }
    }

    fn fields(result: AppResult<()>) -> Vec<String> {
        match result {
            Err(AppError::Validation(fields)) => fields.into_iter().map(|f| f.field).collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_posting_is_checked_field_by_field_before_the_store() {
        let site = BranchId::new();
        let good = posting(
            site,
            PostingKind::Receipt,
            vec![line(StockBucket::Available, 5)],
        );
        assert_eq!(validate(&good), Ok(()));

        let mut bad = posting(
            site,
            PostingKind::Receipt,
            vec![
                line(StockBucket::Available, 5),
                line(StockBucket::Damaged, 5),
                line(StockBucket::Available, -1),
            ],
        );
        bad.source.kind = "Goods Receipt".into();
        let mut lot = line(StockBucket::Available, -1);
        lot.batch = BatchRef::Lot {
            lot_number: LotNumber::parse("SYN-1").expect("lot"),
            expiry: Expiry::parse("2099-01").expect("expiry"),
            manufactured_on: None,
        };
        bad.kind = PostingKind::Adjustment;
        bad.lines.push(lot);
        assert_eq!(
            fields(validate(&bad)),
            ["source.kind", "reason", "lines[3].batch"],
            "an adjustment may add to damaged and take from available, not take from a new lot"
        );

        let mut reversal_source = good.clone();
        reversal_source.source.kind = REVERSAL_SOURCE.into();
        assert_eq!(fields(validate(&reversal_source)), ["source.kind"]);
        let mut receipt_taking = good.clone();
        receipt_taking.lines.push(line(StockBucket::Quarantine, -2));
        assert_eq!(fields(validate(&receipt_taking)), ["lines[1].quantity"]);
        let mut empty = good.clone();
        empty.lines.clear();
        assert_eq!(fields(validate(&empty)), ["lines"]);
        let mut long = good;
        long.source.kind = "a".repeat(51);
        assert_eq!(fields(validate(&long)), ["source.kind"]);
        long.source.kind = "a".repeat(50);
        assert_eq!(validate(&long), Ok(()));
    }

    fn unit(numerator: u32, denominator: u32, can_sell: bool, can_purchase: bool) -> ApprovedUnit {
        let now = OffsetDateTime::now_utc();
        let user = UserId::new();
        ApprovedUnit {
            base_unit: "capsule".into(),
            uom: SkuUom {
                id: SkuUomId::new(),
                sku_id: SkuId::new(),
                unit_code: "pack".into(),
                conversion_version: 1,
                numerator,
                denominator,
                can_sell,
                can_purchase,
                order_multiple: 1,
                description: None,
                state: RecordState {
                    status: CatalogueStatus::Approved,
                    version: 1,
                    created_by: user,
                    created_at: now,
                    updated_by: user,
                    updated_at: now,
                    submitted_by: None,
                    submitted_at: None,
                    approved_by: None,
                    approved_at: None,
                },
            },
        }
    }

    fn code(error: AppError) -> (&'static str, String) {
        match error {
            AppError::InvalidValue { code, field, .. } => (code, field),
            AppError::Validation(fields) => ("VALIDATION_FAILED", fields[0].field.clone()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_line_is_converted_exactly_with_a_unit_allowed_for_its_kind() {
        let pack = unit(100, 1, false, true);
        let factor = line_factor(0, PostingKind::Receipt, "capsule", "pack", Some(&pack), 3)
            .expect("3 packs bought");
        assert_eq!(
            (
                factor.sku_uom_id,
                factor.numerator,
                factor.denominator,
                factor.base_quantity
            ),
            (Some(pack.uom.id), 100, 1, 300)
        );
        // The pack may be bought, not sold; an adjustment may count in it.
        assert_eq!(
            code(
                line_factor(2, PostingKind::Issue, "capsule", "pack", Some(&pack), 3).unwrap_err()
            ),
            ("INVALID_UOM", "lines[2].unit".into())
        );
        assert_eq!(
            line_factor(
                0,
                PostingKind::Adjustment,
                "capsule",
                "pack",
                Some(&pack),
                3
            )
            .map(|f| f.base_quantity),
            Ok(300)
        );
        // The base unit without an approved unit row: counted, never bought or sold.
        let base = line_factor(1, PostingKind::BucketMove, "capsule", "capsule", None, 7)
            .expect("base unit");
        assert_eq!(
            (
                base.sku_uom_id,
                base.numerator,
                base.denominator,
                base.base_quantity
            ),
            (None, 1, 1, 7)
        );
        for kind in [PostingKind::Receipt, PostingKind::Issue] {
            assert_eq!(
                code(line_factor(1, kind, "capsule", "capsule", None, 7).unwrap_err()),
                ("INVALID_UOM", "lines[1].unit".into())
            );
        }
        assert_eq!(
            code(line_factor(1, PostingKind::Adjustment, "capsule", "strip", None, 7).unwrap_err()),
            ("INVALID_UOM", "lines[1].unit".into())
        );
        // Half a strip of 10 is 5; a third of a pack of 10 is not a whole capsule.
        let half = unit(1, 3, true, true);
        assert_eq!(
            code(
                line_factor(
                    4,
                    PostingKind::Adjustment,
                    "capsule",
                    "pack",
                    Some(&half),
                    2
                )
                .unwrap_err()
            ),
            ("QUANTITY_PRECISION", "lines[4].quantity".into())
        );
        assert_eq!(
            code(
                line_factor(4, PostingKind::Issue, "capsule", "pack", Some(&half), 2).unwrap_err()
            ),
            ("QUANTITY_PRECISION", "lines[4].quantity".into())
        );
    }

    #[test]
    fn base_quantities_keep_their_sign_and_bounds() {
        assert_eq!(signed_base(0, -3, 300), Ok(-300));
        assert_eq!(signed_base(0, 3, 300), Ok(300));
        let max = medina_domain::inventory::MAX_QUANTITY;
        assert_eq!(signed_base(0, 1, max as u64), Ok(max));
        assert!(signed_base(0, 1, max as u64 + 1).is_err());
        assert!(signed_base(0, 1, u64::MAX).is_err());
    }

    #[test]
    fn each_kind_needs_its_own_permission() {
        assert_eq!(
            posting_permission(PostingKind::Receipt),
            Permission::ReceivePost
        );
        assert_eq!(
            posting_permission(PostingKind::Issue),
            Permission::IssuePost
        );
        assert_eq!(
            posting_permission(PostingKind::BucketMove),
            Permission::QualityRelease
        );
        assert_eq!(
            posting_permission(PostingKind::Adjustment),
            Permission::AdjustPost
        );
        assert_eq!(
            posting_permission(PostingKind::Reversal),
            Permission::AdjustPost
        );
    }

    #[derive(Default)]
    struct FakeLedger {
        posted: Mutex<Vec<NewPosting>>,
        reversed: Mutex<Vec<(PostingId, String)>>,
        stored: Mutex<Option<Posting>>,
    }

    impl InventoryStore for FakeLedger {
        async fn post(&self, _meta: &CommandMeta, posting: &NewPosting) -> AppResult<Posting> {
            self.posted.lock().expect("lock").push(posting.clone());
            Ok(sample(posting.site))
        }
        async fn reverse(
            &self,
            _meta: &CommandMeta,
            posting: PostingId,
            reason: &str,
        ) -> AppResult<Posting> {
            self.reversed
                .lock()
                .expect("lock")
                .push((posting, reason.into()));
            Ok(sample(BranchId::new()))
        }
        async fn get_posting(
            &self,
            _org: OrganizationId,
            _id: PostingId,
        ) -> AppResult<Option<Posting>> {
            Ok(self.stored.lock().expect("lock").clone())
        }
        async fn list_balances(
            &self,
            _org: OrganizationId,
            _site: BranchId,
            _filter: &crate::ports::inventory::BalanceFilter,
            _after: Option<crate::ports::inventory::BalanceKey>,
            _limit: u32,
        ) -> AppResult<Vec<crate::ports::inventory::StockBalance>> {
            Ok(Vec::new())
        }
        async fn list_postings(
            &self,
            _org: OrganizationId,
            _site: BranchId,
            _filter: &crate::ports::inventory::PostingFilter,
            _before: Option<i64>,
            _limit: u32,
        ) -> AppResult<Vec<crate::ports::inventory::PostingSummary>> {
            Ok(Vec::new())
        }
        async fn sku_stock(
            &self,
            _org: OrganizationId,
            _site: BranchId,
            _skus: &[SkuId],
        ) -> AppResult<Vec<(SkuId, SkuStock)>> {
            Ok(Vec::new())
        }
        async fn ledger_differences(
            &self,
            _org: OrganizationId,
            _site: BranchId,
        ) -> AppResult<Vec<crate::ports::inventory::LedgerDifference>> {
            Ok(Vec::new())
        }
    }

    fn sample(site: BranchId) -> Posting {
        Posting {
            id: PostingId::new(),
            site,
            site_seq: 1,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            reverses: None,
            reversed_by: None,
            posted_by: UserId::new(),
            posted_at: OffsetDateTime::now_utc(),
            lines: Vec::new(),
            document: None,
        }
    }

    fn at(site: BranchId, permissions: &[Permission]) -> Principal {
        Principal::for_tests(Access::new(
            permissions.iter().copied(),
            BranchScope::Only(BTreeSet::from([site])),
        ))
    }

    #[tokio::test]
    async fn posting_needs_the_kinds_permission_at_its_site() {
        let store = FakeLedger::default();
        let main = BranchId::new();
        let receipt = posting(
            main,
            PostingKind::Receipt,
            vec![line(StockBucket::Available, 5)],
        );
        let clerk = at(main, &[Permission::ReceivePost]);
        let meta = clerk.command(None, None);

        let elsewhere = at(BranchId::new(), &[Permission::ReceivePost]);
        assert!(matches!(
            post_stock(&store, &elsewhere, &meta, &receipt).await,
            Err(AppError::Forbidden(_))
        ));
        let issuer = at(main, &[Permission::IssuePost]);
        assert!(matches!(
            post_stock(&store, &issuer, &meta, &receipt).await,
            Err(AppError::Forbidden(_))
        ));
        let mut invalid = receipt.clone();
        invalid.lines[0].quantity = 0;
        assert!(matches!(
            post_stock(&store, &clerk, &meta, &invalid).await,
            Err(AppError::Validation(_))
        ));
        assert!(store.posted.lock().expect("lock").is_empty());

        post_stock(&store, &clerk, &meta, &receipt)
            .await
            .expect("posted");
        assert_eq!(store.posted.lock().expect("lock").as_slice(), [receipt]);
    }

    #[tokio::test]
    async fn a_posting_is_read_and_reversed_only_at_its_site() {
        let store = FakeLedger::default();
        let main = BranchId::new();
        let original = sample(main);
        let id = original.id;
        let manager = at(main, &[Permission::StockRead, Permission::AdjustPost]);
        let meta = manager.command(None, None);
        assert_eq!(
            get_posting(&store, &manager, id).await,
            Err(AppError::NotFound("posting"))
        );
        *store.stored.lock().expect("lock") = Some(original.clone());
        assert_eq!(get_posting(&store, &manager, id).await, Ok(original));

        let other_site = at(
            BranchId::new(),
            &[Permission::StockRead, Permission::AdjustPost],
        );
        assert_eq!(
            get_posting(&store, &other_site, id).await,
            Err(AppError::NotFound("posting"))
        );
        assert_eq!(
            reverse_posting(&store, &other_site, &meta, id, "Wrong")
                .await
                .map(|_| ()),
            Err(AppError::NotFound("posting"))
        );
        let reader = at(main, &[Permission::StockRead]);
        assert!(matches!(
            reverse_posting(&store, &reader, &meta, id, "Wrong").await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            reverse_posting(&store, &manager, &meta, id, "  ").await,
            Err(AppError::Validation(_))
        ));
        assert!(store.reversed.lock().expect("lock").is_empty());
        reverse_posting(&store, &manager, &meta, id, " Received twice ")
            .await
            .expect("reversed");
        assert_eq!(
            store.reversed.lock().expect("lock").as_slice(),
            [(id, "Received twice".to_owned())]
        );
    }
}
