//! Stock count store (stock take; plan `stock-take`, ADR 0018).
//!
//! Each command is one transaction: claim the idempotency key, lock the count, check its
//! version and status, write, audit. The database holds the lifecycle, the scope, four eyes
//! and the freeze too (migration `stock_counts`).

use medina_domain::catalogue::naming::StockCode;
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::finance::entry::EntryDraft;
use medina_domain::inventory::counts::CountStatus;
use medina_domain::inventory::{Expiry, LotNumber, StockBucket};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BatchId, BranchId, FinanceEntryId, LocationId, OrganizationId, PostingId, ProductCategoryId,
    ProductId, SkuId, StockCountId, StockCountLineId, UserId,
};
use time::{Date, OffsetDateTime};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

/// A location in a count's scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountLocation {
    pub id: LocationId,
    pub code: String,
    pub name: String,
}

/// A SKU in a count's scope (when it names SKUs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountSku {
    pub id: SkuId,
    pub stock_code: StockCode,
    pub label: String,
}

/// One count saved on a line, in an earlier round or this one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineCount {
    pub round: i32,
    pub counted_base: i64,
    pub entered_quantity: i64,
    pub entered_unit: String,
    /// The balance when it was saved; hidden from blind counters.
    pub expected_base: Option<i64>,
    pub counted_by: UserId,
    pub counted_by_name: String,
    pub counted_at: OffsetDateTime,
}

/// A line of a count: a balance on the sheet, or found stock.
#[derive(Debug, Clone, PartialEq)]
pub struct CountLine {
    pub id: StockCountLineId,
    pub line_no: i32,
    pub location_id: LocationId,
    pub location_code: String,
    pub sku_id: SkuId,
    pub stock_code: StockCode,
    pub sku_label: String,
    pub base_unit: String,
    /// The recorded batch (`None`: a found lot recorded on approval).
    pub batch_id: Option<BatchId>,
    pub lot_number: String,
    pub expires_on: Date,
    pub bucket: StockBucket,
    /// On the sheet from the start (false: found stock).
    pub on_sheet: bool,
    pub round: i32,
    /// The latest count of this round (base units, and as entered).
    pub counted_base: Option<i64>,
    pub entered_quantity: Option<i64>,
    pub entered_unit: Option<String>,
    pub counted_by: Option<UserId>,
    pub counted_by_name: Option<String>,
    pub counted_at: Option<OffsetDateTime>,
    /// Who counted it last in an earlier round (the reviewer warns on the same counter).
    pub previous_counter: Option<UserId>,
    // --- Review only (None for blind counters) ---
    /// The balance when the count was saved.
    pub expected_base: Option<i64>,
    /// Counted − expected.
    pub variance: Option<i64>,
    /// The balance moved after the count was saved.
    pub moved_since_counted: Option<bool>,
    /// The balance now.
    pub current_base: Option<i64>,
    /// Available stock of the balance reserved for orders now.
    pub reserved: Option<i64>,
    /// Reserved units the variance would cut into (0 when it cuts none).
    pub reserved_shortfall: Option<i64>,
    /// Average cost per base unit (branch cost at branches); cost readers only.
    pub unit_cost: Option<Decimal>,
    /// Variance × unit cost; cost readers only.
    pub value: Option<Decimal>,
    /// Set on approval.
    pub reason: Option<String>,
    pub posted_quantity: Option<i64>,
    /// Every count saved on the line, every round, oldest first.
    pub history: Vec<LineCount>,
    pub version: i32,
    /// The balance's last posting when the count was saved, and now (review only).
    pub balance_posting_id: Option<PostingId>,
    pub current_posting_id: Option<PostingId>,
}

/// A count with its scope and lines.
#[derive(Debug, Clone, PartialEq)]
pub struct StockCount {
    pub id: StockCountId,
    pub branch_id: BranchId,
    pub branch_code: String,
    pub branch_name: String,
    pub number: i32,
    /// SC-MAIN-000001.
    pub reference: String,
    pub status: CountStatus,
    pub all_locations: bool,
    pub all_skus: bool,
    /// Chosen at the start.
    pub freeze: bool,
    /// Frozen now: chosen, open and not lifted.
    pub frozen: bool,
    pub note: Option<String>,
    pub created_by: UserId,
    pub created_by_name: String,
    pub created_at: OffsetDateTime,
    pub submitted_by: Option<UserId>,
    pub submitted_by_name: Option<String>,
    pub submitted_at: Option<OffsetDateTime>,
    pub approved_by: Option<UserId>,
    pub approved_by_name: Option<String>,
    pub approved_at: Option<OffsetDateTime>,
    pub finance_entry_id: Option<FinanceEntryId>,
    pub cancelled_by: Option<UserId>,
    pub cancelled_by_name: Option<String>,
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub freeze_lifted_by: Option<UserId>,
    pub freeze_lifted_by_name: Option<String>,
    pub freeze_lifted_at: Option<OffsetDateTime>,
    pub freeze_lift_reason: Option<String>,
    pub locations: Vec<CountLocation>,
    pub skus: Vec<CountSku>,
    pub lines: Vec<CountLine>,
    /// Everyone who saved a count on any line, any round.
    pub counters: Vec<UserId>,
    /// The ledger postings the approval made.
    pub postings: Vec<PostingId>,
    pub version: i32,
}

/// A count in a list, without its lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StockCountSummary {
    pub id: StockCountId,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub reference: String,
    pub status: CountStatus,
    pub all_locations: bool,
    pub all_skus: bool,
    pub frozen: bool,
    pub location_count: i64,
    pub line_count: i64,
    pub counted_count: i64,
    pub created_by_name: String,
    pub created_at: OffsetDateTime,
    pub submitted_at: Option<OffsetDateTime>,
    pub approved_at: Option<OffsetDateTime>,
    pub cancelled_at: Option<OffsetDateTime>,
    pub version: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CountFilter {
    pub site: Option<BranchId>,
    pub status: Option<CountStatus>,
    /// Sites the reader may see.
    pub visible: Vec<BranchId>,
}

/// A count to start, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewCount {
    pub id: StockCountId,
    pub site: BranchId,
    /// Empty: every active countable location of the site.
    pub locations: Vec<LocationId>,
    /// Empty (with `products` and `categories`): every SKU.
    pub skus: Vec<SkuId>,
    pub products: Vec<ProductId>,
    pub categories: Vec<ProductCategoryId>,
    pub freeze: bool,
    pub note: Option<String>,
}

/// A count as entered: zero (none found) or more of `unit` (the SKU's base unit when absent);
/// the store converts it to base units like a posting line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entered {
    pub quantity: i64,
    pub unit: Option<UnitCode>,
}

/// A count saved on a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveCount {
    pub line: StockCountLineId,
    pub expected_version: i32,
    pub entered: Entered,
}

/// The batch of found stock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FoundBatch {
    Id(BatchId),
    /// A lot as printed; recorded on approval when it is not recorded yet.
    Lot {
        lot_number: LotNumber,
        expiry: Expiry,
    },
}

/// Found stock to add to the sheet, with its count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundLine {
    pub id: StockCountLineId,
    pub location: LocationId,
    pub sku: SkuId,
    pub batch: FoundBatch,
    pub bucket: StockBucket,
    pub entered: Entered,
}

/// One approved variance line, with its reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedLine {
    pub line: StockCountLineId,
    pub reason: Option<String>,
}

/// A step on a count.
#[derive(Debug, Clone, PartialEq)]
pub enum CountCommand<'a> {
    Submit,
    /// Reopens these lines for a blind recount.
    Recount {
        lines: &'a [StockCountLineId],
    },
    /// Posts the variances (reasons per line) and the finance entry (none when worth nothing).
    Approve {
        lines: &'a [ApprovedLine],
        entry: Option<&'a EntryDraft>,
    },
    Cancel {
        reason: &'a str,
    },
    LiftFreeze {
        reason: &'a str,
    },
}

pub trait CountStore: Send + Sync {
    /// Starts a count: numbers it for the site, writes its scope and its sheet (the scope's
    /// balances now). Refused with `COUNT_SCOPE_OPEN` when a location + SKU is already in
    /// an open count.
    fn start_count(
        &self,
        meta: &CommandMeta,
        new: &NewCount,
    ) -> impl Future<Output = AppResult<StockCount>> + Send;

    fn get_count(
        &self,
        organization: OrganizationId,
        id: StockCountId,
    ) -> impl Future<Output = AppResult<Option<StockCount>>> + Send;

    fn list_counts(
        &self,
        organization: OrganizationId,
        filter: &CountFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<StockCountSummary>>> + Send;

    /// Saves a count on a line: the balance now becomes its expected quantity. Returns the
    /// line and the count's status.
    fn save_count(
        &self,
        meta: &CommandMeta,
        id: StockCountId,
        save: &SaveCount,
    ) -> impl Future<Output = AppResult<(CountStatus, CountLine)>> + Send;

    /// Adds found stock (a balance not on the sheet) with its count.
    fn add_found(
        &self,
        meta: &CommandMeta,
        id: StockCountId,
        found: &FoundLine,
    ) -> impl Future<Output = AppResult<(CountStatus, CountLine)>> + Send;

    /// Submits, recounts, approves (posts), cancels, or lifts the freeze.
    fn step_count(
        &self,
        meta: &CommandMeta,
        id: StockCountId,
        expected_version: i32,
        command: CountCommand<'_>,
    ) -> impl Future<Output = AppResult<StockCount>> + Send;
}
