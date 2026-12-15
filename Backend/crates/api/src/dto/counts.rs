//! Stock count shapes (stock take; plan `stock-take`, ADR 0018). Quantities are base units of
//! the SKU unless named `entered_*`. Expected quantities, variances and live balances are
//! present only for reviewers (`inventory.count.approve` at the site); counters count blind.
//! Unit cost and value (strings, 6 and 2 decimals) only for reviewers who read cost.

use medina_application::counts::{FoundInput, LineReasonInput, StartInput};
use medina_application::ports::counts::{CountLine, LineCount, StockCount, StockCountSummary};
use medina_domain::inventory::counts::CountStatus;
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, ProductCategoryId, ProductId, SkuId, StockCountLineId,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::inventory::StockBucketDto;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CountStatusDto {
    /// Lines are being counted (also after a recount was asked).
    Counting,
    /// Every line counted; waiting for review.
    Submitted,
    /// Approved: the variances are posted.
    Posted,
    Cancelled,
}

impl From<CountStatus> for CountStatusDto {
    fn from(s: CountStatus) -> Self {
        match s {
            CountStatus::Counting => Self::Counting,
            CountStatus::Submitted => Self::Submitted,
            CountStatus::Posted => Self::Posted,
            CountStatus::Cancelled => Self::Cancelled,
        }
    }
}

impl From<CountStatusDto> for CountStatus {
    fn from(s: CountStatusDto) -> Self {
        match s {
            CountStatusDto::Counting => Self::Counting,
            CountStatusDto::Submitted => Self::Submitted,
            CountStatusDto::Posted => Self::Posted,
            CountStatusDto::Cancelled => Self::Cancelled,
        }
    }
}

/// Starts a count at a site. Empty `location_ids`: every active location of the site except
/// transit and dispatch staging. Empty `sku_ids`, `product_ids` and `category_ids`: every SKU;
/// otherwise the SKUs named plus those of the products and categories.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StartCountRequest {
    pub site_id: Uuid,
    #[serde(default)]
    pub location_ids: Vec<Uuid>,
    #[serde(default)]
    pub sku_ids: Vec<Uuid>,
    #[serde(default)]
    pub product_ids: Vec<Uuid>,
    #[serde(default)]
    pub category_ids: Vec<Uuid>,
    /// Freeze the scope until the count ends (default true): no other posting may change it.
    pub freeze: Option<bool>,
    pub note: Option<String>,
}

impl From<&StartCountRequest> for StartInput {
    fn from(r: &StartCountRequest) -> Self {
        Self {
            site: Some(BranchId::from_uuid(r.site_id)),
            location_ids: r
                .location_ids
                .iter()
                .copied()
                .map(LocationId::from_uuid)
                .collect(),
            sku_ids: r.sku_ids.iter().copied().map(SkuId::from_uuid).collect(),
            product_ids: r
                .product_ids
                .iter()
                .copied()
                .map(ProductId::from_uuid)
                .collect(),
            category_ids: r
                .category_ids
                .iter()
                .copied()
                .map(ProductCategoryId::from_uuid)
                .collect(),
            freeze: r.freeze,
            note: r.note.clone(),
        }
    }
}

/// A count on a sheet line: zero (none found) or more of `unit` (the SKU's base unit when
/// absent; any approved unit of the SKU). `expected_version` is the line's version.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveCountLineRequest {
    pub quantity: i64,
    pub unit: Option<String>,
    pub expected_version: i32,
}

/// Found stock not on the sheet, with its count: a recorded `batch_id`, or a `lot_number`
/// with its `expiry` (`2027-03-31` or `2027-03`); the bucket defaults to available.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FoundLineRequest {
    pub location_id: Uuid,
    pub sku_id: Uuid,
    pub batch_id: Option<Uuid>,
    pub lot_number: Option<String>,
    #[schema(example = "2027-03")]
    pub expiry: Option<String>,
    pub bucket: Option<StockBucketDto>,
    pub quantity: i64,
    pub unit: Option<String>,
}

impl From<&FoundLineRequest> for FoundInput {
    fn from(r: &FoundLineRequest) -> Self {
        Self {
            location_id: LocationId::from_uuid(r.location_id),
            sku_id: SkuId::from_uuid(r.sku_id),
            batch_id: r.batch_id.map(BatchId::from_uuid),
            lot_number: r.lot_number.clone(),
            expiry: r.expiry.clone(),
            bucket: r.bucket.map(Into::into),
            quantity: r.quantity,
            unit: r.unit.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CountVersionRequest {
    pub expected_version: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RecountRequest {
    pub expected_version: i32,
    /// The lines to count again, blind.
    pub line_ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LineReasonRequest {
    pub line_id: Uuid,
    pub reason: String,
}

/// Every line with a variance needs a reason: `reason` applies to all of them, `lines`
/// overrides it line by line.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ApproveCountRequest {
    pub expected_version: i32,
    pub reason: Option<String>,
    #[serde(default)]
    pub lines: Vec<LineReasonRequest>,
}

impl ApproveCountRequest {
    pub fn overrides(&self) -> Vec<LineReasonInput> {
        self.lines
            .iter()
            .map(|l| LineReasonInput {
                line_id: StockCountLineId::from_uuid(l.line_id),
                reason: l.reason.clone(),
            })
            .collect()
    }
}

/// Cancel, or lift the freeze: why, in 1-500 characters.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CountReasonRequest {
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CountQuery {
    pub site_id: Option<Uuid>,
    pub status: Option<CountStatusDto>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CountLocationDto {
    pub id: Uuid,
    pub code: String,
    pub name: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CountSkuDto {
    pub sku_id: Uuid,
    pub stock_code: String,
    pub label: String,
}

/// One count saved on a line.
#[derive(Debug, Serialize, ToSchema)]
pub struct LineCountDto {
    pub round: i32,
    pub counted_base: i64,
    pub entered_quantity: i64,
    pub entered_unit: String,
    /// Reviewers only.
    pub expected_base: Option<i64>,
    pub counted_by: Uuid,
    pub counted_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub counted_at: OffsetDateTime,
}

impl From<LineCount> for LineCountDto {
    fn from(h: LineCount) -> Self {
        Self {
            round: h.round,
            counted_base: h.counted_base,
            entered_quantity: h.entered_quantity,
            entered_unit: h.entered_unit,
            expected_base: h.expected_base,
            counted_by: h.counted_by.as_uuid(),
            counted_by_name: h.counted_by_name,
            counted_at: h.counted_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CountLineDto {
    pub id: Uuid,
    pub line_no: i32,
    pub location_id: Uuid,
    pub location_code: String,
    pub sku_id: Uuid,
    pub stock_code: String,
    pub sku_label: String,
    pub base_unit: String,
    /// Null for a found lot not recorded yet (recorded on approval).
    pub batch_id: Option<Uuid>,
    pub lot_number: String,
    #[schema(example = "2027-03-01")]
    pub expires_on: String,
    pub bucket: StockBucketDto,
    /// On the sheet from the start; false for found stock.
    pub on_sheet: bool,
    /// 1, then one more for each recount.
    pub round: i32,
    /// The latest count of this round (null: not counted yet).
    pub counted_base: Option<i64>,
    pub entered_quantity: Option<i64>,
    pub entered_unit: Option<String>,
    pub counted_by: Option<Uuid>,
    pub counted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub counted_at: Option<OffsetDateTime>,
    /// Who counted it in the round before (a recount by the same person is warned about).
    pub previous_counter_id: Option<Uuid>,
    /// Reviewers only: the balance when the count was saved.
    pub expected_base: Option<i64>,
    /// Reviewers only: counted − expected (posted quantity once posted).
    pub variance: Option<i64>,
    /// Reviewers only, while open: the balance changed after the count was saved.
    pub moved_since_counted: Option<bool>,
    /// Reviewers only: the balance now.
    pub current_base: Option<i64>,
    /// Reviewers only: available units of the balance reserved for orders now.
    pub reserved: Option<i64>,
    /// Reviewers only, while open: reserved units the variance would cut into (approval is
    /// refused with RESERVED_SHORTFALL while any line has one).
    pub reserved_shortfall: Option<i64>,
    /// Cost readers among reviewers: average cost per base unit (branch cost at branches).
    pub unit_cost: Option<String>,
    /// Cost readers among reviewers: variance × unit cost.
    pub value: Option<String>,
    /// Set on approval.
    pub reason: Option<String>,
    /// Every count saved on the line, oldest first.
    pub history: Vec<LineCountDto>,
    pub version: i32,
}

impl From<CountLine> for CountLineDto {
    fn from(l: CountLine) -> Self {
        Self {
            id: l.id.as_uuid(),
            line_no: l.line_no,
            location_id: l.location_id.as_uuid(),
            location_code: l.location_code,
            sku_id: l.sku_id.as_uuid(),
            stock_code: l.stock_code.to_string(),
            sku_label: l.sku_label,
            base_unit: l.base_unit,
            batch_id: l.batch_id.map(|b| b.as_uuid()),
            lot_number: l.lot_number,
            expires_on: l.expires_on.to_string(),
            bucket: l.bucket.into(),
            on_sheet: l.on_sheet,
            round: l.round,
            counted_base: l.counted_base,
            entered_quantity: l.entered_quantity,
            entered_unit: l.entered_unit,
            counted_by: l.counted_by.map(|u| u.as_uuid()),
            counted_by_name: l.counted_by_name,
            counted_at: l.counted_at,
            previous_counter_id: l.previous_counter.map(|u| u.as_uuid()),
            expected_base: l.expected_base,
            variance: l.variance,
            moved_since_counted: l.moved_since_counted,
            current_base: l.current_base,
            reserved: l.reserved,
            reserved_shortfall: l.reserved_shortfall,
            unit_cost: l.unit_cost.map(|c| c.to_string()),
            value: l.value.map(|v| format!("{v:.2}")),
            reason: l.reason,
            history: l.history.into_iter().map(Into::into).collect(),
            version: l.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StockCountDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub branch_code: String,
    pub branch_name: String,
    pub number: i32,
    #[schema(example = "SC-MAIN-000001")]
    pub reference: String,
    pub status: CountStatusDto,
    /// Every countable location of the site at the start.
    pub all_locations: bool,
    /// Every SKU (else the SKUs listed in `skus`).
    pub all_skus: bool,
    /// Freeze chosen at the start.
    pub freeze: bool,
    /// Frozen now: chosen, open and not lifted.
    pub frozen: bool,
    pub note: Option<String>,
    /// True when expected quantities and variances are hidden from the caller.
    pub blind: bool,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub submitted_by: Option<Uuid>,
    pub submitted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub approved_by: Option<Uuid>,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    /// The Stock journal entry posted on approval (none when the variances are worth nothing).
    pub finance_entry_id: Option<Uuid>,
    pub cancelled_by: Option<Uuid>,
    pub cancelled_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub freeze_lifted_by: Option<Uuid>,
    pub freeze_lifted_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub freeze_lifted_at: Option<OffsetDateTime>,
    pub freeze_lift_reason: Option<String>,
    pub locations: Vec<CountLocationDto>,
    pub skus: Vec<CountSkuDto>,
    pub line_count: usize,
    pub counted_count: usize,
    pub lines: Vec<CountLineDto>,
    /// Everyone who saved a count (never the reviewer).
    pub counter_ids: Vec<Uuid>,
    /// The `count` ledger postings of the approval (≤500 lines each).
    pub posting_ids: Vec<Uuid>,
    pub version: i32,
}

impl StockCountDto {
    pub fn new(c: StockCount, blind: bool) -> Self {
        let counted = c.lines.iter().filter(|l| l.counted_base.is_some()).count();
        Self {
            id: c.id.as_uuid(),
            branch_id: c.branch_id.as_uuid(),
            branch_code: c.branch_code,
            branch_name: c.branch_name,
            number: c.number,
            reference: c.reference,
            status: c.status.into(),
            all_locations: c.all_locations,
            all_skus: c.all_skus,
            freeze: c.freeze,
            frozen: c.frozen,
            note: c.note,
            blind,
            created_by: c.created_by.as_uuid(),
            created_by_name: c.created_by_name,
            created_at: c.created_at,
            submitted_by: c.submitted_by.map(|u| u.as_uuid()),
            submitted_by_name: c.submitted_by_name,
            submitted_at: c.submitted_at,
            approved_by: c.approved_by.map(|u| u.as_uuid()),
            approved_by_name: c.approved_by_name,
            approved_at: c.approved_at,
            finance_entry_id: c.finance_entry_id.map(|e| e.as_uuid()),
            cancelled_by: c.cancelled_by.map(|u| u.as_uuid()),
            cancelled_by_name: c.cancelled_by_name,
            cancelled_at: c.cancelled_at,
            cancel_reason: c.cancel_reason,
            freeze_lifted_by: c.freeze_lifted_by.map(|u| u.as_uuid()),
            freeze_lifted_by_name: c.freeze_lifted_by_name,
            freeze_lifted_at: c.freeze_lifted_at,
            freeze_lift_reason: c.freeze_lift_reason,
            locations: c
                .locations
                .into_iter()
                .map(|l| CountLocationDto {
                    id: l.id.as_uuid(),
                    code: l.code,
                    name: l.name,
                })
                .collect(),
            skus: c
                .skus
                .into_iter()
                .map(|k| CountSkuDto {
                    sku_id: k.id.as_uuid(),
                    stock_code: k.stock_code.to_string(),
                    label: k.label,
                })
                .collect(),
            line_count: c.lines.len(),
            counted_count: counted,
            lines: c.lines.into_iter().map(Into::into).collect(),
            counter_ids: c.counters.into_iter().map(|u| u.as_uuid()).collect(),
            posting_ids: c.postings.into_iter().map(|p| p.as_uuid()).collect(),
            version: c.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StockCountSummaryDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub reference: String,
    pub status: CountStatusDto,
    pub all_locations: bool,
    pub all_skus: bool,
    pub frozen: bool,
    pub location_count: i64,
    pub line_count: i64,
    pub counted_count: i64,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub version: i32,
}

impl From<StockCountSummary> for StockCountSummaryDto {
    fn from(c: StockCountSummary) -> Self {
        Self {
            id: c.id.as_uuid(),
            branch_id: c.branch_id.as_uuid(),
            branch_name: c.branch_name,
            reference: c.reference,
            status: c.status.into(),
            all_locations: c.all_locations,
            all_skus: c.all_skus,
            frozen: c.frozen,
            location_count: c.location_count,
            line_count: c.line_count,
            counted_count: c.counted_count,
            created_by_name: c.created_by_name,
            created_at: c.created_at,
            submitted_at: c.submitted_at,
            approved_at: c.approved_at,
            cancelled_at: c.cancelled_at,
            version: c.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StockCountPage {
    /// Newest first.
    pub items: Vec<StockCountSummaryDto>,
    pub next_cursor: Option<Uuid>,
}
