//! Stock ledger rules (increment 3, ADR 0012). Pure rules only; no I/O.
//!
//! The database holds the same rules (migration `stock_ledger`) so that no writer can break
//! them; these give clear, field-level answers before anything is written.

use std::collections::BTreeMap;

use time::{Date, Month};

use crate::catalogue::catalogue_enum;

pub mod counts;
pub mod reservations;
pub mod transfers;

catalogue_enum!(
    /// Physical state of stock. A unit is in exactly one bucket. Warehouse plan section 8
    /// (D19): Released is `available`; Receiving and Quarantine are `quarantine`; `damaged` is
    /// shown as "On hold: damaged". Picked, ready to ship and in transit are locations, not
    /// buckets.
    StockBucket, "bucket" {
        Available => "available",
        Quarantine => "quarantine",
        Damaged => "damaged",
        Expired => "expired",
        OnHold => "on_hold",
        Returned => "returned",
        Rejected => "rejected",
        Recalled => "recalled",
        SuspectedFake => "suspected_fake",
    }
);

impl StockBucket {
    /// Blocked for good: out only by destruction or return to the supplier.
    pub const fn is_final(self) -> bool {
        matches!(
            self,
            Self::Expired | Self::Rejected | Self::Recalled | Self::SuspectedFake
        )
    }
}

/// Whether stock may change from one status to another in place (warehouse plan section 8;
/// the table `stock_status_transitions` holds the same pairs).
pub fn status_change_allowed(from: StockBucket, to: StockBucket) -> bool {
    use StockBucket::{
        Available, Damaged, Expired, OnHold, Quarantine, Recalled, Rejected, Returned,
        SuspectedFake,
    };
    if from == to || from.is_final() {
        return false;
    }
    match from {
        Quarantine | OnHold | Damaged | Returned => !matches!(to, Quarantine | Returned),
        Available => matches!(to, OnHold | Damaged | Expired | Recalled | SuspectedFake),
        // Quarantine and hold reach available or rejected only through a quality decision
        // (`needs_quality_decision`).
        Expired | Rejected | Recalled | SuspectedFake => false,
    }
}

/// Stock leaves quarantine or hold for sale, or is rejected, only through a quality decision
/// (D6).
pub fn needs_quality_decision(from: StockBucket, to: StockBucket) -> bool {
    matches!(from, StockBucket::Quarantine | StockBucket::OnHold)
        && matches!(to, StockBucket::Available | StockBucket::Rejected)
}

/// The status changes of a bucket move, keyed by location, SKU and batch: every status that
/// loses stock to every status that gains it, at one key.
pub fn status_changes<K: Ord + Clone>(
    lines: &[(K, StockBucket, i64)],
) -> Vec<(StockBucket, StockBucket)> {
    let mut out = Vec::new();
    for (key, from, q) in lines {
        if *q >= 0 {
            continue;
        }
        for (other, to, q2) in lines {
            if other == key && *q2 > 0 && !out.contains(&(*from, *to)) {
                out.push((*from, *to));
            }
        }
    }
    out
}

catalogue_enum!(
    /// What a posting does (ADR 0012 §3).
    PostingKind, "kind" {
        Receipt => "receipt",
        Issue => "issue",
        BucketMove => "bucket_move",
        Adjustment => "adjustment",
        Reversal => "reversal",
        // Stock transfers (ADR 0014): into the sender's transit at dispatch, out of it and
        // into the receiver's stock at receipt, one site's ledger each.
        TransferDispatch => "transfer_dispatch",
        TransitRelease => "transit_release",
        TransferReceipt => "transfer_receipt",
        SalesPick => "sales_pick",
        SalesDispatch => "sales_dispatch",
        SalesDelivery => "sales_delivery",
        DeliveryReturn => "delivery_return",
        // Picked stock put back from staging on the shelf it came from (an order or line
        // cancelled before dispatch).
        PickReturn => "pick_return",
        // A stock count's variances (ADR 0018): any sign, any bucket, approved by
        // `inventory.count.approve`; never reversed (a wrong count is fixed by a new count).
        Count => "count",
        // Stock moved between two locations of one site by scan (warehouse plan Phase 3):
        // the same SKU, batch and status leave one location and arrive in another.
        BinMove => "bin_move",
    }
);

catalogue_enum!(
    /// How precisely an expiry was given.
    ExpiryPrecision, "expiry_precision" {
        Day => "day",
        Month => "month",
    }
);

/// Why stock input was refused. `field` is relative to the line (`quantity`, `bucket`) or the
/// posting (`lines`, `reason`); the application adds the line's position.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct InventoryError {
    pub field: &'static str,
    pub message: &'static str,
}

fn invalid(field: &'static str, message: &'static str) -> InventoryError {
    InventoryError { field, message }
}

/// Most lines in one posting (the `line_no` CHECK).
pub const MAX_LINES: usize = 500;
/// Largest base quantity on one line; far above any real stock, far below `i64` limits.
pub const MAX_QUANTITY: i64 = 1_000_000_000_000;

/// A lot number as printed: 1-100 characters, printable ASCII and single spaces between
/// words after trimming. Restricted to ASCII so the database key (`batch_lot_key`) and this
/// one always agree.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct LotNumber(String);

impl LotNumber {
    pub fn parse(raw: &str) -> Result<Self, InventoryError> {
        let lot = raw.trim_matches(' ');
        if lot.is_empty() || lot.len() > 100 {
            return Err(invalid("lot_number", "must be 1-100 characters"));
        }
        if !lot.bytes().all(|b| b == b' ' || b.is_ascii_graphic()) {
            return Err(invalid(
                "lot_number",
                "may only hold letters, digits, punctuation and spaces as printed",
            ));
        }
        Ok(Self(lot.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Comparison key: upper case, runs of spaces as one (as `batch_lot_key` in SQL).
    pub fn key(&self) -> String {
        let mut key = String::with_capacity(self.0.len());
        for word in self.0.split(' ').filter(|w| !w.is_empty()) {
            if !key.is_empty() {
                key.push(' ');
            }
            key.push_str(&word.to_ascii_uppercase());
        }
        key
    }
}

impl TryFrom<String> for LotNumber {
    type Error = InventoryError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<LotNumber> for String {
    fn from(lot: LotNumber) -> Self {
        lot.0
    }
}

/// A batch's expiry. A month-only expiry is held as the first day of that month: the
/// conservative reading (ADR 0012 §7; BD-09 open).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Expiry {
    pub expires_on: Date,
    pub precision: ExpiryPrecision,
}

impl Expiry {
    /// `2027-03-31` (a day) or `2027-03` (a month). Nothing else is read: "03/27" could mean
    /// two different things.
    pub fn parse(raw: &str) -> Result<Self, InventoryError> {
        let bad = || invalid("expiry", "must be a date (2027-03-31) or a month (2027-03)");
        let raw = raw.trim();
        let parts: Vec<&str> = raw.split('-').collect();
        let number = |text: &str, digits: usize| -> Result<u32, InventoryError> {
            if text.len() != digits || !text.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            text.parse().map_err(|_| bad())
        };
        let (year, month) = match parts.as_slice() {
            [y, m] | [y, m, _] => (number(y, 4)?, number(m, 2)?),
            _ => return Err(bad()),
        };
        let year = i32::try_from(year).map_err(|_| bad())?;
        let month = u8::try_from(month)
            .ok()
            .and_then(|m| Month::try_from(m).ok())
            .ok_or_else(bad)?;
        let (day, precision) = match parts.as_slice() {
            [_, _, d] => (number(d, 2)?, ExpiryPrecision::Day),
            _ => (1, ExpiryPrecision::Month),
        };
        let day = u8::try_from(day).map_err(|_| bad())?;
        let expires_on = Date::from_calendar_date(year, month, day).map_err(|_| bad())?;
        Ok(Self {
            expires_on,
            precision,
        })
    }

    /// Usable on `local_date` (the site's date): only before the expiry date.
    pub fn usable_on(self, local_date: Date) -> bool {
        local_date < self.expires_on
    }
}

/// Whether a line of `kind` may change `bucket` in this direction (`quantity` is signed).
pub fn check_line(
    kind: PostingKind,
    bucket: StockBucket,
    quantity: i64,
) -> Result<(), InventoryError> {
    if quantity == 0 {
        return Err(invalid("quantity", "must not be zero"));
    }
    if quantity.unsigned_abs() > MAX_QUANTITY.unsigned_abs() {
        return Err(invalid("quantity", "is larger than any stock can be"));
    }
    match kind {
        PostingKind::Receipt if quantity < 0 => {
            Err(invalid("quantity", "a receipt only adds stock"))
        }
        PostingKind::Receipt
            if !matches!(bucket, StockBucket::Available | StockBucket::Quarantine) =>
        {
            Err(invalid(
                "bucket",
                "a receipt adds to available or quarantine",
            ))
        }
        PostingKind::Issue if quantity > 0 => Err(invalid("quantity", "an issue only takes stock")),
        PostingKind::Issue if bucket != StockBucket::Available => {
            Err(invalid("bucket", "an issue takes from available stock"))
        }
        PostingKind::Reversal => Err(invalid(
            "kind",
            "a reversal is made from the posting it reverses",
        )),
        PostingKind::TransferDispatch if bucket != StockBucket::Available => Err(invalid(
            "bucket",
            "a dispatch moves available stock into transit",
        )),
        PostingKind::TransitRelease if quantity > 0 || bucket != StockBucket::Available => {
            Err(invalid(
                "quantity",
                "a transit release only takes available stock out of transit",
            ))
        }
        PostingKind::TransferReceipt if quantity < 0 => {
            Err(invalid("quantity", "a transfer receipt only adds stock"))
        }
        PostingKind::TransferReceipt
            if !matches!(bucket, StockBucket::Available | StockBucket::Damaged) =>
        {
            Err(invalid(
                "bucket",
                "a transfer receipt adds to available or damaged",
            ))
        }
        PostingKind::SalesPick | PostingKind::SalesDispatch if bucket != StockBucket::Available => {
            Err(invalid(
                "bucket",
                "picking and dispatch move available stock within the site",
            ))
        }
        PostingKind::SalesDelivery if quantity > 0 || bucket != StockBucket::Available => {
            Err(invalid(
                "quantity",
                "a delivery only takes available stock out of transit",
            ))
        }
        PostingKind::PickReturn if quantity < 0 && bucket != StockBucket::Available => {
            Err(invalid(
                "bucket",
                "a pick return takes available stock out of staging",
            ))
        }
        PostingKind::PickReturn
            if quantity > 0 && !matches!(bucket, StockBucket::Available | StockBucket::Expired) =>
        {
            Err(invalid(
                "bucket",
                "a pick return puts stock back as available, or expired",
            ))
        }
        PostingKind::DeliveryReturn if quantity < 0 && bucket != StockBucket::Available => {
            Err(invalid(
                "bucket",
                "a delivery return takes available stock out of transit",
            ))
        }
        _ => Ok(()),
    }
}

/// Rules over all of a posting's lines, in base units, once each line's batch is known:
/// 1 to [`MAX_LINES`] lines, one line per balance, and a bucket move that keeps the quantity
/// of each location, SKU and batch. `K` is the balance key without the bucket.
pub fn check_lines<K: Ord + Clone>(
    kind: PostingKind,
    lines: &[(K, StockBucket, i64)],
) -> Result<(), InventoryError> {
    if lines.is_empty() || lines.len() > MAX_LINES {
        return Err(invalid("lines", "a posting has 1-500 lines"));
    }
    let mut seen = BTreeMap::new();
    let mut moved: BTreeMap<K, i128> = BTreeMap::new();
    for (key, bucket, quantity) in lines {
        if seen.insert((key.clone(), *bucket), ()).is_some() {
            return Err(invalid(
                "lines",
                "a posting has one line per location, SKU, batch and bucket",
            ));
        }
        *moved.entry(key.clone()).or_default() += i128::from(*quantity);
    }
    if kind == PostingKind::BucketMove && moved.values().any(|total| *total != 0) {
        return Err(invalid(
            "lines",
            "a bucket move keeps the quantity of each location, SKU and batch",
        ));
    }
    Ok(())
}

/// A bin move's lines, keyed by SKU and batch: each SKU, batch and status keeps its quantity
/// (what leaves one location arrives in another), and at least two locations take part.
pub fn check_bin_move<K: Ord + Clone>(
    lines: &[(K, StockBucket, i64)],
) -> Result<(), InventoryError> {
    let mut moved: BTreeMap<(K, StockBucket), i128> = BTreeMap::new();
    for (key, bucket, quantity) in lines {
        *moved.entry((key.clone(), *bucket)).or_default() += i128::from(*quantity);
    }
    if lines.len() < 2 || moved.values().any(|total| *total != 0) {
        return Err(invalid(
            "lines",
            "a bin move keeps the quantity of each SKU, batch and status",
        ));
    }
    Ok(())
}

/// The permission-relevant sides of a reason: required for adjustments, reversals and counts,
/// at most 500 characters, never blank.
pub fn check_reason(kind: PostingKind, reason: Option<&str>) -> Result<(), InventoryError> {
    match reason.map(str::trim) {
        Some("") => Err(invalid("reason", "must not be blank")),
        Some(text) if text.chars().count() > 500 => {
            Err(invalid("reason", "must be at most 500 characters"))
        }
        None if matches!(
            kind,
            PostingKind::Adjustment | PostingKind::Reversal | PostingKind::Count
        ) =>
        {
            Err(invalid("reason", "is required for this kind of posting"))
        }
        _ => Ok(()),
    }
}

/// A SKU's reorder rule at one branch, in its base unit (products module phase 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReorderLevels {
    /// Available stock at or below this is below the reorder level.
    pub reorder_at: i64,
    /// The most to hold; always above `reorder_at`.
    pub max: i64,
}

impl ReorderLevels {
    pub fn new(reorder_at: i64, max: i64) -> Result<Self, InventoryError> {
        if reorder_at < 0 {
            return Err(invalid("reorder_at", "must be zero or more"));
        }
        if max > MAX_QUANTITY {
            return Err(invalid("max", "is too large"));
        }
        if max <= reorder_at {
            return Err(invalid("max", "must be above the reorder level"));
        }
        Ok(Self { reorder_at, max })
    }
}

/// How a SKU stands at a branch, or across branches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockStatus {
    /// Some sellable stock, and not at or below a reorder level.
    InStock,
    /// Sellable stock at or below the reorder level.
    BelowReorder,
    /// Nothing sellable (no available stock of an unexpired batch).
    OutOfStock,
}

/// The status of `available` sellable units against an optional rule. Without a rule, any
/// stock is in stock.
pub fn stock_status(available: i64, rule: Option<ReorderLevels>) -> StockStatus {
    match rule {
        _ if available <= 0 => StockStatus::OutOfStock,
        Some(r) if available <= r.reorder_at => StockStatus::BelowReorder,
        _ => StockStatus::InStock,
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;
    use StockBucket::*;

    #[test]
    fn statuses_change_only_as_section_8_allows() {
        for to in [OnHold, Damaged, Expired, Recalled, SuspectedFake] {
            assert!(status_change_allowed(Available, to), "available -> {to:?}");
        }
        assert!(!status_change_allowed(Available, Quarantine));
        assert!(!status_change_allowed(Available, Rejected));
        assert!(status_change_allowed(Quarantine, Available));
        assert!(status_change_allowed(OnHold, Rejected));
        assert!(status_change_allowed(Returned, Available));
        for from in [Expired, Rejected, Recalled, SuspectedFake] {
            for to in StockBucket::ALL {
                assert!(!status_change_allowed(from, *to), "{from:?} -> {to:?}");
            }
        }
        assert!(needs_quality_decision(Quarantine, Available));
        assert!(needs_quality_decision(OnHold, Rejected));
        assert!(!needs_quality_decision(Quarantine, OnHold));
        assert!(!needs_quality_decision(Damaged, Available));
    }

    #[test]
    fn a_move_lists_each_change_once() {
        let lines = [
            (1, Quarantine, -5),
            (1, Available, 3),
            (1, OnHold, 2),
            (2, Available, -1),
            (2, Damaged, 1),
        ];
        assert_eq!(
            status_changes(&lines),
            vec![
                (Quarantine, Available),
                (Quarantine, OnHold),
                (Available, Damaged)
            ]
        );
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_bin_move_keeps_each_sku_batch_and_status() {
        use StockBucket::{Available, Quarantine};
        let ok = [
            (("sku", "b1"), Available, -5),
            (("sku", "b1"), Available, 5),
        ];
        assert_eq!(check_bin_move(&ok), Ok(()));
        let lost = [
            (("sku", "b1"), Available, -5),
            (("sku", "b1"), Available, 4),
        ];
        assert!(check_bin_move(&lost).is_err());
        let changed = [
            (("sku", "b1"), Available, -5),
            (("sku", "b1"), Quarantine, 5),
        ];
        assert!(check_bin_move(&changed).is_err());
        assert!(check_bin_move(&[(("sku", "b1"), Available, 0)]).is_err());
    }
    use super::*;

    fn date(y: i32, m: u8, d: u8) -> Date {
        Date::from_calendar_date(y, Month::try_from(m).expect("month"), d).expect("date")
    }

    #[test]
    fn a_lot_is_kept_as_printed_and_compared_by_its_key() {
        let lot = LotNumber::parse("  ab  12-x ").expect("lot");
        assert_eq!(lot.as_str(), "ab  12-x");
        assert_eq!(lot.key(), "AB 12-X");
        assert_ne!(
            LotNumber::parse("AB12").expect("lot").key(),
            LotNumber::parse("AB 12").expect("lot").key()
        );
        for bad in ["", "   ", "AB\t12", "AB\n12", "Ä12", &"9".repeat(101)] {
            assert_eq!(
                LotNumber::parse(bad).map_err(|e| e.field),
                Err("lot_number"),
                "{bad:?}"
            );
        }
        assert!(LotNumber::parse(&"9".repeat(100)).is_ok());
    }

    #[test]
    fn an_expiry_is_a_day_or_a_month_read_conservatively() {
        assert_eq!(
            Expiry::parse("2027-03-31"),
            Ok(Expiry {
                expires_on: date(2027, 3, 31),
                precision: ExpiryPrecision::Day
            })
        );
        assert_eq!(
            Expiry::parse(" 2027-03 "),
            Ok(Expiry {
                expires_on: date(2027, 3, 1),
                precision: ExpiryPrecision::Month
            })
        );
        for bad in [
            "",
            "03/2027",
            "2027/03",
            "27-03",
            "2027-3",
            "2027-13",
            "2027-02-30",
            "2027-03-1",
            "2027-03-31-1",
            "2027-03-31T00:00",
            "+027-03",
        ] {
            assert_eq!(
                Expiry::parse(bad).map_err(|e| e.field),
                Err("expiry"),
                "{bad:?}"
            );
        }
        let month = Expiry::parse("2027-03").expect("month");
        assert!(month.usable_on(date(2027, 2, 28)));
        assert!(
            !month.usable_on(date(2027, 3, 1)),
            "expired from the month's start"
        );
        let day = Expiry::parse("2027-03-31").expect("day");
        assert!(day.usable_on(date(2027, 3, 30)));
        assert!(!day.usable_on(date(2027, 3, 31)), "expired on its date");
    }

    #[test]
    fn each_kind_changes_its_own_buckets_in_its_own_direction() {
        use PostingKind::*;
        use StockBucket::*;
        for (kind, bucket, quantity) in [
            (Receipt, Available, 5),
            (Receipt, Quarantine, 5),
            (Issue, Available, -5),
            (BucketMove, Damaged, 5),
            (BucketMove, Available, -5),
            (Adjustment, Expired, -5),
            (Adjustment, Available, 5),
            (Count, Available, -5),
            (Count, Expired, 5),
            (Count, Quarantine, 5),
            (Count, Damaged, -5),
        ] {
            assert_eq!(
                check_line(kind, bucket, quantity),
                Ok(()),
                "{kind} {bucket} {quantity}"
            );
        }
        for (kind, bucket, quantity, field) in [
            (Receipt, Available, -5, "quantity"),
            (Receipt, Damaged, 5, "bucket"),
            (Receipt, Expired, 5, "bucket"),
            (Issue, Available, 5, "quantity"),
            (Issue, Quarantine, -5, "bucket"),
            (Adjustment, Available, 0, "quantity"),
            (Adjustment, Available, MAX_QUANTITY + 1, "quantity"),
            (Adjustment, Available, -MAX_QUANTITY - 1, "quantity"),
            (Reversal, Available, -5, "kind"),
        ] {
            let error = check_line(kind, bucket, quantity).expect_err("refused");
            assert_eq!(error.field, field, "{kind} {bucket} {quantity}");
        }
        assert_eq!(check_line(Adjustment, Available, MAX_QUANTITY), Ok(()));
    }

    #[test]
    fn a_posting_has_one_line_per_balance_and_a_move_conserves_stock() {
        use StockBucket::*;
        let release = [(1, Quarantine, -3), (1, Available, 3)];
        assert_eq!(check_lines(PostingKind::BucketMove, &release), Ok(()));
        assert_eq!(
            check_lines(
                PostingKind::BucketMove,
                &[(1, Quarantine, -3), (1, Available, 2)]
            )
            .map_err(|e| e.field),
            Err("lines")
        );
        assert_eq!(
            check_lines(
                PostingKind::BucketMove,
                &[(1, Quarantine, -3), (2, Quarantine, 3)]
            )
            .map_err(|e| e.field),
            Err("lines"),
            "a move between locations is a transfer, not a bucket move"
        );
        assert_eq!(
            check_lines(
                PostingKind::Adjustment,
                &[(1, Quarantine, -3), (2, Damaged, 1)]
            ),
            Ok(()),
            "only a move must balance"
        );
        assert_eq!(
            check_lines(
                PostingKind::Receipt,
                &[(1, Available, 3), (1, Available, 2)]
            )
            .map_err(|e| e.message),
            Err("a posting has one line per location, SKU, batch and bucket")
        );
        let none: [(i32, StockBucket, i64); 0] = [];
        assert!(check_lines(PostingKind::Receipt, &none).is_err());
        let many: Vec<_> = (0..=MAX_LINES as i32).map(|k| (k, Available, 1)).collect();
        assert!(check_lines(PostingKind::Receipt, &many).is_err());
        assert!(check_lines(PostingKind::Receipt, &many[..MAX_LINES]).is_ok());
    }

    #[test]
    fn adjustments_and_reversals_need_a_reason() {
        assert_eq!(check_reason(PostingKind::Receipt, None), Ok(()));
        assert_eq!(
            check_reason(PostingKind::Receipt, Some("Delivery note 12")),
            Ok(())
        );
        for kind in [
            PostingKind::Adjustment,
            PostingKind::Reversal,
            PostingKind::Count,
        ] {
            assert!(check_reason(kind, None).is_err());
            assert!(check_reason(kind, Some("  ")).is_err());
            assert_eq!(check_reason(kind, Some("Found on the shelf")), Ok(()));
        }
        assert!(check_reason(PostingKind::Adjustment, Some(&"x".repeat(501))).is_err());
        assert!(check_reason(PostingKind::Adjustment, Some(&"x".repeat(500))).is_ok());
    }

    #[test]
    fn stored_text_round_trips() {
        for bucket in StockBucket::ALL {
            assert_eq!(bucket.as_str().parse::<StockBucket>(), Ok(*bucket));
        }
        for kind in PostingKind::ALL {
            assert_eq!(kind.as_str().parse::<PostingKind>(), Ok(*kind));
        }
        assert!("reserved".parse::<StockBucket>().is_err());
    }
    #[test]
    fn reorder_levels_keep_max_above_the_level() {
        assert_eq!(
            ReorderLevels::new(10, 40),
            Ok(ReorderLevels {
                reorder_at: 10,
                max: 40
            })
        );
        assert!(ReorderLevels::new(0, 1).is_ok());
        assert_eq!(ReorderLevels::new(-1, 5).unwrap_err().field, "reorder_at");
        assert_eq!(ReorderLevels::new(5, 5).unwrap_err().field, "max");
        assert_eq!(
            ReorderLevels::new(0, MAX_QUANTITY + 1).unwrap_err().field,
            "max"
        );
    }

    #[test]
    fn stock_status_compares_sellable_stock_with_the_rule() {
        let rule = ReorderLevels::new(10, 40).ok();
        assert_eq!(stock_status(0, rule), StockStatus::OutOfStock);
        assert_eq!(stock_status(0, None), StockStatus::OutOfStock);
        assert_eq!(stock_status(10, rule), StockStatus::BelowReorder);
        assert_eq!(stock_status(11, rule), StockStatus::InStock);
        assert_eq!(stock_status(1, None), StockStatus::InStock);
    }
}
