//! Stock ledger shapes (increment 3, ADR 0012): balances, postings, adjustments, reversals
//! and reconciliation.

use medina_application::error::FieldError;
use medina_application::inventory::StockView;
use medina_application::ports::inventory::{
    BalanceKey, Batch, LedgerDifference, PostedLine, Posting, PostingLine, PostingSummary,
    StockBalance,
};
use medina_application::products::InventoryOverview;
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, ExpiryPrecision, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{BatchId, LocationId, SkuId};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use super::products::StockOverviewDto;

/// Physical state of stock. A unit is in exactly one bucket; only `available` stock of an
/// unexpired batch can be sold. `damaged` is shown as "On hold: damaged"; `rejected`,
/// `expired`, `recalled` and `suspected_fake` leave only by destruction or return to the
/// supplier (warehouse plan section 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StockBucketDto {
    Available,
    Quarantine,
    Damaged,
    Expired,
    OnHold,
    Returned,
    Rejected,
    Recalled,
    SuspectedFake,
}

impl From<StockBucket> for StockBucketDto {
    fn from(b: StockBucket) -> Self {
        match b {
            StockBucket::Available => Self::Available,
            StockBucket::Quarantine => Self::Quarantine,
            StockBucket::Damaged => Self::Damaged,
            StockBucket::Expired => Self::Expired,
            StockBucket::OnHold => Self::OnHold,
            StockBucket::Returned => Self::Returned,
            StockBucket::Rejected => Self::Rejected,
            StockBucket::Recalled => Self::Recalled,
            StockBucket::SuspectedFake => Self::SuspectedFake,
        }
    }
}

impl From<StockBucketDto> for StockBucket {
    fn from(b: StockBucketDto) -> Self {
        match b {
            StockBucketDto::Available => Self::Available,
            StockBucketDto::Quarantine => Self::Quarantine,
            StockBucketDto::Damaged => Self::Damaged,
            StockBucketDto::Expired => Self::Expired,
            StockBucketDto::OnHold => Self::OnHold,
            StockBucketDto::Returned => Self::Returned,
            StockBucketDto::Rejected => Self::Rejected,
            StockBucketDto::Recalled => Self::Recalled,
            StockBucketDto::SuspectedFake => Self::SuspectedFake,
        }
    }
}

/// What a posting did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PostingKindDto {
    Receipt,
    Issue,
    BucketMove,
    Adjustment,
    Reversal,
    TransferDispatch,
    TransitRelease,
    TransferReceipt,
    SalesPick,
    SalesDispatch,
    SalesDelivery,
    DeliveryReturn,
    PickReturn,
    /// A stock count's variances (ADR 0018); never reversed.
    Count,
    /// Stock moved between two locations of one site by scan.
    BinMove,
}

impl From<PostingKind> for PostingKindDto {
    fn from(k: PostingKind) -> Self {
        match k {
            PostingKind::Receipt => Self::Receipt,
            PostingKind::Issue => Self::Issue,
            PostingKind::BucketMove => Self::BucketMove,
            PostingKind::Adjustment => Self::Adjustment,
            PostingKind::Reversal => Self::Reversal,
            PostingKind::TransferDispatch => Self::TransferDispatch,
            PostingKind::TransitRelease => Self::TransitRelease,
            PostingKind::TransferReceipt => Self::TransferReceipt,
            PostingKind::SalesPick => Self::SalesPick,
            PostingKind::SalesDispatch => Self::SalesDispatch,
            PostingKind::SalesDelivery => Self::SalesDelivery,
            PostingKind::DeliveryReturn => Self::DeliveryReturn,
            PostingKind::PickReturn => Self::PickReturn,
            PostingKind::Count => Self::Count,
            PostingKind::BinMove => Self::BinMove,
        }
    }
}

impl From<PostingKindDto> for PostingKind {
    fn from(k: PostingKindDto) -> Self {
        match k {
            PostingKindDto::Receipt => Self::Receipt,
            PostingKindDto::Issue => Self::Issue,
            PostingKindDto::BucketMove => Self::BucketMove,
            PostingKindDto::Adjustment => Self::Adjustment,
            PostingKindDto::Reversal => Self::Reversal,
            PostingKindDto::TransferDispatch => Self::TransferDispatch,
            PostingKindDto::TransitRelease => Self::TransitRelease,
            PostingKindDto::TransferReceipt => Self::TransferReceipt,
            PostingKindDto::SalesPick => Self::SalesPick,
            PostingKindDto::SalesDispatch => Self::SalesDispatch,
            PostingKindDto::SalesDelivery => Self::SalesDelivery,
            PostingKindDto::DeliveryReturn => Self::DeliveryReturn,
            PostingKindDto::PickReturn => Self::PickReturn,
            PostingKindDto::Count => Self::Count,
            PostingKindDto::BinMove => Self::BinMove,
        }
    }
}

fn precision(p: ExpiryPrecision) -> &'static str {
    match p {
        ExpiryPrecision::Day => "day",
        ExpiryPrecision::Month => "month",
    }
}

/// Lot and expiry of a batch: shown with `inventory.batch.read` at the site, otherwise null.
#[derive(Debug, Serialize, ToSchema)]
pub struct BatchDetailDto {
    #[schema(example = "SYN-001")]
    pub lot_number: String,
    /// The first day the batch may not be used. A month-only expiry is its first day.
    #[schema(example = "2027-03-01")]
    pub expires_on: String,
    /// `day` or `month`: how precisely the pack gave the expiry.
    #[schema(example = "month")]
    pub expiry_precision: String,
    pub manufactured_on: Option<String>,
}

fn detail(batch: &Batch, view: StockView) -> Option<BatchDetailDto> {
    view.batch_detail.then(|| BatchDetailDto {
        lot_number: batch.lot_number.clone(),
        expires_on: batch.expires_on.to_string(),
        expiry_precision: precision(batch.expiry_precision).into(),
        manufactured_on: batch.manufactured_on.map(|d| d.to_string()),
    })
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BalanceDto {
    pub location_id: Uuid,
    #[schema(example = "MAIN.STORE")]
    pub location_code: String,
    pub sku_id: Uuid,
    pub batch_id: Uuid,
    pub batch: Option<BatchDetailDto>,
    pub bucket: StockBucketDto,
    /// On hand, in the SKU's base unit.
    pub quantity: i64,
    /// The batch has expired at the site's local date.
    pub expired: bool,
    /// Can be sold: `available` and not expired.
    pub usable: bool,
    /// Of a usable balance, held by reservations for orders (0 otherwise; ADR 0015).
    pub reserved: i64,
    /// What a usable balance can still promise: `quantity - reserved` (0 when not usable).
    pub available_to_promise: i64,
    pub last_posting_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl BalanceDto {
    pub fn new(b: StockBalance, view: StockView) -> Self {
        Self {
            location_id: b.location_id.as_uuid(),
            location_code: b.location_code,
            sku_id: b.sku_id.as_uuid(),
            batch_id: b.batch.id.as_uuid(),
            batch: detail(&b.batch, view),
            bucket: b.bucket.into(),
            quantity: b.quantity,
            expired: b.expired,
            usable: b.bucket == StockBucket::Available && !b.expired,
            reserved: b.reserved,
            available_to_promise: if b.bucket == StockBucket::Available && !b.expired {
                (b.quantity - b.reserved).max(0)
            } else {
                0
            },
            last_posting_id: b.last_posting_id.as_uuid(),
            updated_at: b.updated_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BalancePage {
    pub items: Vec<BalanceDto>,
    /// Pass as `after` for the next page; null on the last page.
    pub next_cursor: Option<String>,
}

/// `{sku}.{location}.{batch}.{bucket}`: opaque to clients.
pub fn balance_cursor(key: BalanceKey) -> String {
    format!(
        "{}.{}.{}.{}",
        key.sku.as_uuid(),
        key.location.as_uuid(),
        key.batch.as_uuid(),
        key.bucket.as_str()
    )
}

pub fn parse_balance_cursor(raw: &str) -> Option<BalanceKey> {
    let mut parts = raw.split('.');
    let mut id = || parts.next().and_then(|p| Uuid::parse_str(p).ok());
    let (sku, location, batch) = (id()?, id()?, id()?);
    let bucket = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(BalanceKey {
        sku: SkuId::from_uuid(sku),
        location: LocationId::from_uuid(location),
        batch: BatchId::from_uuid(batch),
        bucket,
    })
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PostedLineDto {
    pub line_no: i16,
    pub location_id: Uuid,
    pub sku_id: Uuid,
    pub batch_id: Uuid,
    pub batch: Option<BatchDetailDto>,
    pub bucket: StockBucketDto,
    /// Signed, in the SKU's base unit: positive added, negative taken.
    pub quantity: i64,
    /// As entered, in `entered_unit` (always positive).
    pub entered_quantity: i64,
    #[schema(example = "strip")]
    pub entered_unit: String,
    /// The approved unit version used; null for the base unit.
    pub sku_uom_id: Option<Uuid>,
    /// Base units per entered unit: `factor_numerator / factor_denominator`.
    pub factor_numerator: i32,
    pub factor_denominator: i32,
}

impl PostedLineDto {
    fn new(l: PostedLine, view: StockView) -> Self {
        Self {
            line_no: l.line_no,
            location_id: l.location_id.as_uuid(),
            sku_id: l.sku_id.as_uuid(),
            batch_id: l.batch.id.as_uuid(),
            batch: detail(&l.batch, view),
            bucket: l.bucket.into(),
            quantity: l.quantity,
            entered_quantity: l.entered_quantity,
            entered_unit: l.entered_unit,
            sku_uom_id: l.sku_uom_id.map(|u| u.as_uuid()),
            factor_numerator: l.factor_numerator,
            factor_denominator: l.factor_denominator,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PostingDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    /// The site's number for this posting: 1, 2, 3… without gaps.
    pub site_seq: i64,
    pub kind: PostingKindDto,
    #[schema(example = "stock_adjustment")]
    pub source_type: String,
    pub source_id: Uuid,
    pub reason: Option<String>,
    /// For a reversal: the posting it reverses.
    pub reverses_posting_id: Option<Uuid>,
    /// The reversal of this posting, if it was reversed.
    pub reversed_by_posting_id: Option<Uuid>,
    pub posted_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub posted_at: OffsetDateTime,
    pub lines: Vec<PostedLineDto>,
    /// The document the posting is a part of: the stock count whose variances it posts.
    pub document: Option<PostingDocumentDto>,
}

/// The business document a posting belongs to when its source is one part of it (a stock
/// count posts its variances in parts of at most 500 lines).
#[derive(Debug, Serialize, ToSchema)]
pub struct PostingDocumentDto {
    /// `stock_count`.
    #[schema(example = "stock_count")]
    pub kind: String,
    pub id: Uuid,
    #[schema(example = "SC-MAIN-000001")]
    pub reference: String,
}

impl From<medina_application::ports::inventory::PostingDocument> for PostingDocumentDto {
    fn from(d: medina_application::ports::inventory::PostingDocument) -> Self {
        Self {
            kind: d.kind,
            id: d.id,
            reference: d.reference,
        }
    }
}

impl PostingDto {
    pub fn new(p: Posting, view: StockView) -> Self {
        Self {
            id: p.id.as_uuid(),
            branch_id: p.site.as_uuid(),
            site_seq: p.site_seq,
            kind: p.kind.into(),
            source_type: p.source.kind,
            source_id: p.source.id,
            reason: p.reason,
            reverses_posting_id: p.reverses.map(|r| r.as_uuid()),
            reversed_by_posting_id: p.reversed_by.map(|r| r.as_uuid()),
            posted_by: p.posted_by.as_uuid(),
            posted_at: p.posted_at,
            lines: p
                .lines
                .into_iter()
                .map(|l| PostedLineDto::new(l, view))
                .collect(),
            document: p.document.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PostingSummaryDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    pub site_seq: i64,
    pub kind: PostingKindDto,
    pub source_type: String,
    pub source_id: Uuid,
    pub reason: Option<String>,
    pub reverses_posting_id: Option<Uuid>,
    pub reversed_by_posting_id: Option<Uuid>,
    pub posted_by: Uuid,
    /// The poster's display name.
    pub posted_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub posted_at: OffsetDateTime,
    pub line_count: i64,
    /// Distinct SKUs the posting moved.
    pub sku_count: i64,
    /// Up to 3 of them, by stock code; `sku_count` says how many there are in all.
    pub skus: Vec<PostingSkuDto>,
    /// The document the posting is a part of: the stock count whose variances it posts.
    pub document: Option<PostingDocumentDto>,
}

/// A SKU a posting moved.
#[derive(Debug, Serialize, ToSchema)]
pub struct PostingSkuDto {
    pub sku_id: Uuid,
    #[schema(example = "SKU-000123")]
    pub stock_code: String,
    pub label: String,
}

impl From<PostingSummary> for PostingSummaryDto {
    fn from(p: PostingSummary) -> Self {
        Self {
            id: p.id.as_uuid(),
            branch_id: p.site.as_uuid(),
            site_seq: p.site_seq,
            kind: p.kind.into(),
            source_type: p.source.kind,
            source_id: p.source.id,
            reason: p.reason,
            reverses_posting_id: p.reverses.map(|r| r.as_uuid()),
            reversed_by_posting_id: p.reversed_by.map(|r| r.as_uuid()),
            posted_by: p.posted_by.as_uuid(),
            posted_by_name: p.posted_by_name,
            posted_at: p.posted_at,
            line_count: p.line_count,
            sku_count: p.sku_count,
            skus: p
                .skus
                .into_iter()
                .map(|k| PostingSkuDto {
                    sku_id: k.id.as_uuid(),
                    stock_code: k.stock_code.to_string(),
                    label: k.label,
                })
                .collect(),
            document: p.document.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PostingPage {
    /// Newest first.
    pub items: Vec<PostingSummaryDto>,
    /// Pass as `before` for the next (older) page; null on the last page.
    pub next_before: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LedgerDifferenceDto {
    pub location_id: Uuid,
    pub sku_id: Uuid,
    pub batch_id: Uuid,
    pub bucket: StockBucketDto,
    /// Sum of the ledger entries, as a decimal string (it is not bounded like a balance).
    #[schema(example = "120")]
    pub ledger_quantity: String,
    pub balance_quantity: i64,
}

impl From<LedgerDifference> for LedgerDifferenceDto {
    fn from(d: LedgerDifference) -> Self {
        Self {
            location_id: d.location_id.as_uuid(),
            sku_id: d.sku_id.as_uuid(),
            batch_id: d.batch_id.as_uuid(),
            bucket: d.bucket.into(),
            ledger_quantity: d.ledger_quantity.to_string(),
            balance_quantity: d.balance_quantity,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReconciliationDto {
    pub branch_id: Uuid,
    /// True when every balance equals the sum of its ledger entries.
    pub balanced: bool,
    pub differences: Vec<LedgerDifferenceDto>,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
}

/// One line of an adjustment.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentLineRequest {
    /// A location of the site, active and not transit.
    pub location_id: Uuid,
    pub sku_id: Uuid,
    /// A recorded batch of the SKU. Give this, or `lot_number` and `expiry`.
    pub batch_id: Option<Uuid>,
    /// A lot as printed: only for a line that adds stock. Recorded if new.
    #[schema(example = "SYN-001")]
    pub lot_number: Option<String>,
    /// `2027-03-31` or `2027-03` (month only). Required with `lot_number`.
    #[schema(example = "2027-03")]
    pub expiry: Option<String>,
    /// `2025-03-31`, optional with `lot_number`.
    pub manufactured_on: Option<String>,
    pub bucket: StockBucketDto,
    /// Signed whole quantity of `unit`: positive adds, negative takes. Never 0.
    #[schema(example = -2)]
    pub quantity: i64,
    /// The SKU's base unit or one of its approved units.
    #[schema(example = "strip")]
    pub unit: String,
}

/// A reasoned stock correction at one site (`inventory.adjust.post`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentRequest {
    /// Why: 1-500 characters, kept with the posting and in the audit trail.
    #[schema(example = "Two strips found damaged on the shelf")]
    pub reason: String,
    /// 1-500 lines.
    pub lines: Vec<AdjustmentLineRequest>,
}

impl AdjustmentRequest {
    /// The lines as the posting service takes them, or every field that is wrong.
    pub fn lines(&self) -> Result<Vec<PostingLine>, Vec<FieldError>> {
        let mut errors = Vec::new();
        let mut lines = Vec::new();
        for (i, l) in self.lines.iter().enumerate() {
            let mut fail = |field: &str, message: String| {
                errors.push(FieldError {
                    field: format!("lines[{i}].{field}"),
                    message,
                })
            };
            let unit = UnitCode::parse("unit", &l.unit)
                .map_err(|e| fail("unit", message(&e.to_string())))
                .ok();
            let batch = match (&l.batch_id, &l.lot_number, &l.expiry) {
                (Some(id), None, None) if l.manufactured_on.is_none() => Some(
                    medina_application::ports::inventory::BatchRef::Id(BatchId::from_uuid(*id)),
                ),
                (None, Some(lot), Some(expiry)) => {
                    let lot = LotNumber::parse(lot)
                        .map_err(|e| fail("lot_number", e.message.into()))
                        .ok();
                    let expiry = Expiry::parse(expiry)
                        .map_err(|e| fail("expiry", e.message.into()))
                        .ok();
                    let made = match l.manufactured_on.as_deref().map(day) {
                        None => Some(None),
                        Some(Some(d)) => Some(Some(d)),
                        Some(None) => {
                            fail(
                                "manufactured_on",
                                "must be a date such as 2025-03-31".into(),
                            );
                            None
                        }
                    };
                    match (lot, expiry, made) {
                        (Some(lot_number), Some(expiry), Some(manufactured_on)) => {
                            Some(medina_application::ports::inventory::BatchRef::Lot {
                                lot_number,
                                expiry,
                                manufactured_on,
                            })
                        }
                        _ => None,
                    }
                }
                _ => {
                    fail(
                        "batch_id",
                        "give either batch_id, or lot_number and expiry".into(),
                    );
                    None
                }
            };
            if let (Some(unit), Some(batch)) = (unit, batch) {
                lines.push(PostingLine {
                    location_id: LocationId::from_uuid(l.location_id),
                    sku_id: SkuId::from_uuid(l.sku_id),
                    batch,
                    bucket: l.bucket.into(),
                    quantity: l.quantity,
                    unit,
                });
            }
        }
        if errors.is_empty() {
            Ok(lines)
        } else {
            Err(errors)
        }
    }
}

/// `"unit: must be…"` → `"must be…"`.
fn message(text: &str) -> String {
    text.split_once(": ").map_or(text, |(_, m)| m).to_owned()
}

fn day(text: &str) -> Option<Date> {
    Expiry::parse(text)
        .ok()
        .filter(|e| e.precision == ExpiryPrecision::Day)
        .map(|e| e.expires_on)
}

/// Reverse a posting.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReversalRequest {
    /// Why: 1-500 characters.
    #[schema(example = "Posted against the wrong batch")]
    pub reason: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_balance_cursor_round_trips_and_refuses_anything_else() {
        let key = BalanceKey {
            sku: SkuId::new(),
            location: LocationId::new(),
            batch: BatchId::new(),
            bucket: StockBucket::Quarantine,
        };
        assert_eq!(parse_balance_cursor(&balance_cursor(key)), Some(key));
        let text = balance_cursor(key);
        assert_eq!(parse_balance_cursor(&format!("{text}.x")), None);
        assert_eq!(
            parse_balance_cursor(&text.replace("quarantine", "lost")),
            None
        );
        assert_eq!(parse_balance_cursor("abc"), None);
    }

    #[test]
    fn only_available_stock_of_an_unexpired_batch_is_usable() {
        let balance = |bucket, expired| StockBalance {
            location_id: LocationId::new(),
            location_code: "MAIN.STORE".into(),
            sku_id: SkuId::new(),
            batch: Batch {
                id: BatchId::new(),
                sku_id: SkuId::new(),
                lot_number: "SYN-1".into(),
                expires_on: Date::from_calendar_date(2030, time::Month::January, 1).expect("date"),
                expiry_precision: ExpiryPrecision::Month,
                manufactured_on: None,
            },
            bucket,
            quantity: 5,
            expired,
            reserved: 0,
            last_posting_id: medina_domain::shared::ids::PostingId::new(),
            updated_at: OffsetDateTime::now_utc(),
        };
        let view = StockView {
            batch_detail: false,
        };
        let usable = |bucket, expired| BalanceDto::new(balance(bucket, expired), view).usable;
        assert!(usable(StockBucket::Available, false));
        assert!(!usable(StockBucket::Available, true));
        assert!(!usable(StockBucket::Quarantine, false));
        assert!(
            BalanceDto::new(balance(StockBucket::Available, false), view)
                .batch
                .is_none()
        );
    }

    fn line(extra: serde_json::Value) -> AdjustmentLineRequest {
        let mut body = serde_json::json!({
            "location_id": Uuid::now_v7(), "sku_id": Uuid::now_v7(),
            "bucket": "available", "quantity": 3, "unit": "strip",
        });
        body.as_object_mut()
            .expect("object")
            .extend(extra.as_object().expect("object").clone());
        serde_json::from_value(body).expect("line")
    }

    fn fields(lines: Vec<AdjustmentLineRequest>) -> Vec<String> {
        AdjustmentRequest {
            reason: "Synthetic".into(),
            lines,
        }
        .lines()
        .err()
        .unwrap_or_default()
        .into_iter()
        .map(|f| f.field)
        .collect()
    }

    #[test]
    fn a_line_names_its_batch_one_way_only() {
        let batch = serde_json::json!({"batch_id": Uuid::now_v7()});
        let lot = serde_json::json!({"lot_number": "SYN-1", "expiry": "2030-01"});
        assert!(fields(vec![line(batch.clone()), line(lot.clone())]).is_empty());
        let both = serde_json::json!({"batch_id": Uuid::now_v7(), "lot_number": "SYN-1",
                                      "expiry": "2030-01"});
        let made_without_lot =
            serde_json::json!({"batch_id": Uuid::now_v7(), "manufactured_on": "2025-01-01"});
        assert_eq!(
            fields(vec![
                line(both),
                line(serde_json::json!({})),
                line(serde_json::json!({"lot_number": "SYN-1"})),
                line(made_without_lot),
            ]),
            [
                "lines[0].batch_id",
                "lines[1].batch_id",
                "lines[2].batch_id",
                "lines[3].batch_id"
            ]
        );
        assert_eq!(
            fields(vec![
                line(serde_json::json!({"lot_number": " ", "expiry": "03/27"})),
                line(
                    serde_json::json!({"lot_number": "SYN-1", "expiry": "2030-01",
                                        "manufactured_on": "2025-01"})
                ),
                line(serde_json::json!({"batch_id": Uuid::now_v7(), "unit": "Strip"})),
            ]),
            [
                "lines[0].lot_number",
                "lines[0].expiry",
                "lines[1].manufactured_on",
                "lines[2].unit"
            ]
        );
    }
}

// ---------------------------------------------------------------------------------------
// Inventory overview (inventory module, 2026-12-15)
// ---------------------------------------------------------------------------------------

/// Open transfers from or to the branches read (a transfer between two of them counts once
/// in each of the first two figures, and in both transit figures).
#[derive(Debug, Serialize, ToSchema)]
pub struct TransferCountsDto {
    /// Submitted, waiting for the supplying site's decision.
    pub awaiting_approval: i64,
    /// Approved, not yet dispatched.
    pub awaiting_dispatch: i64,
    /// Dispatched to a branch read, not yet received.
    pub in_transit_in: i64,
    /// Dispatched from a branch read, not yet received.
    pub in_transit_out: i64,
}

/// Figures for the inventory overview, over `stock_branch_ids`.
#[derive(Debug, Serialize, ToSchema)]
pub struct InventoryOverviewDto {
    /// The catalogue overview's stock figures over the same branches: products below reorder,
    /// out of stock or without a SKU; batch counts (null without `inventory.batch.read`
    /// anywhere); value at cost (null without `pricing.manage` or `pricing.approve`).
    pub stock: StockOverviewDto,
    /// SKUs with usable stock (available, sellable location, not expired).
    pub skus_in_stock: i64,
    /// SKUs with stock held for open orders.
    pub skus_reserved: i64,
    /// Batches with stock in the damaged bucket; null without `inventory.batch.read`
    /// anywhere.
    pub damaged_batches: Option<i64>,
    pub transfers: TransferCountsDto,
    /// Adjustments posted in the last 30 days.
    pub adjustments_last_30_days: i64,
    /// Postings of any kind in the last 7 days.
    pub postings_last_7_days: i64,
    /// The branches these figures cover: the one asked for, or every branch where the caller
    /// reads stock.
    pub stock_branch_ids: Vec<Uuid>,
}

impl From<InventoryOverview> for InventoryOverviewDto {
    fn from(o: InventoryOverview) -> Self {
        let a = o.activity;
        Self {
            stock: o.stock.into(),
            skus_in_stock: a.skus_in_stock,
            skus_reserved: a.skus_reserved,
            damaged_batches: a.damaged_batches,
            transfers: TransferCountsDto {
                awaiting_approval: a.transfers.awaiting_approval,
                awaiting_dispatch: a.transfers.awaiting_dispatch,
                in_transit_in: a.transfers.in_transit_in,
                in_transit_out: a.transfers.in_transit_out,
            },
            adjustments_last_30_days: a.adjustments_last_30_days,
            postings_last_7_days: a.postings_last_7_days,
            stock_branch_ids: o.stock_branches.iter().map(|b| b.as_uuid()).collect(),
        }
    }
}
