//! Quality release and hold of received stock (increment 7.4, ADR 0013 §4): where a decision
//! puts the stock and how much of a receipt line may still be decided. The migration
//! `quality_decisions` holds the same checks.

use super::order::reason;
use super::{ProcurementError, invalid, text};
use crate::catalogue::catalogue_enum;
use crate::inventory::StockBucket;

catalogue_enum!(
    /// A verifier releases received stock for sale or holds it back.
    QualityOutcome, "outcome" {
        Release => "release",
        Hold => "hold",
        // Warehouse plan Phase 4: rejected outright (11.1 step 3), out only by destruction or
        // return to the supplier.
        Reject => "reject",
    }
);

/// Where the stock goes: a release to `available`; a hold to `damaged` (the default),
/// `on_hold` or `expired`; a rejection to `rejected`.
pub fn target_bucket(
    outcome: QualityOutcome,
    asked: Option<StockBucket>,
) -> Result<StockBucket, ProcurementError> {
    match (outcome, asked) {
        (QualityOutcome::Release, None | Some(StockBucket::Available)) => {
            Ok(StockBucket::Available)
        }
        (QualityOutcome::Release, Some(_)) => {
            Err(invalid("bucket", "released stock goes to available"))
        }
        (QualityOutcome::Hold, None) => Ok(StockBucket::Damaged),
        (
            QualityOutcome::Hold,
            Some(b @ (StockBucket::Damaged | StockBucket::Expired | StockBucket::OnHold)),
        ) => Ok(b),
        (QualityOutcome::Hold, Some(_)) => Err(invalid(
            "bucket",
            "held stock goes to on_hold, damaged or expired",
        )),
        (QualityOutcome::Reject, None | Some(StockBucket::Rejected)) => Ok(StockBucket::Rejected),
        (QualityOutcome::Reject, Some(_)) => {
            Err(invalid("bucket", "rejected stock goes to rejected"))
        }
    }
}

/// A hold or a rejection says why; a release may.
pub fn decision_reason(
    outcome: QualityOutcome,
    raw: Option<&str>,
) -> Result<Option<String>, ProcurementError> {
    match (outcome, raw) {
        (QualityOutcome::Hold | QualityOutcome::Reject, raw) => reason(raw).map(Some),
        (QualityOutcome::Release, None) => Ok(None),
        (QualityOutcome::Release, Some(raw)) => {
            text("reason", raw, 500, "say why, in 1-500 characters").map(Some)
        }
    }
}

/// Why a quantity cannot be decided on a receipt line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverDecision {
    /// What the line put into quarantine, in base units.
    pub received: i64,
    /// Already released or held.
    pub decided: i64,
    pub asked: i64,
}

/// Adds `asked` base units to what is decided on a line, never past what it received.
pub fn decide(received: i64, decided: i64, asked: i64) -> Result<i64, OverDecision> {
    match decided.checked_add(asked) {
        Some(total) if asked > 0 && total <= received => Ok(total),
        _ => Err(OverDecision {
            received,
            decided,
            asked,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use QualityOutcome::{Hold, Reject, Release};
    use StockBucket::{Available, Damaged, Expired, OnHold, Quarantine, Rejected};

    #[test]
    fn a_decision_moves_stock_to_its_bucket() {
        assert_eq!(target_bucket(Release, None), Ok(Available));
        assert_eq!(target_bucket(Release, Some(Available)), Ok(Available));
        assert_eq!(target_bucket(Hold, None), Ok(Damaged));
        assert_eq!(target_bucket(Hold, Some(Expired)), Ok(Expired));
        assert_eq!(target_bucket(Hold, Some(OnHold)), Ok(OnHold));
        assert_eq!(target_bucket(Reject, None), Ok(Rejected));
        assert_eq!(
            target_bucket(Reject, Some(Available)).map_err(|e| e.field),
            Err("bucket")
        );
        for (outcome, bucket) in [
            (Release, Damaged),
            (Release, Quarantine),
            (Hold, Available),
            (Hold, Quarantine),
        ] {
            assert_eq!(
                target_bucket(outcome, Some(bucket)).map_err(|e| e.field),
                Err("bucket"),
                "{outcome:?} {bucket:?}"
            );
        }
    }

    #[test]
    fn a_hold_says_why() {
        assert_eq!(decision_reason(Release, None), Ok(None));
        assert_eq!(
            decision_reason(Release, Some(" checked ")),
            Ok(Some("checked".into()))
        );
        assert_eq!(
            decision_reason(Hold, Some(" Crushed carton ")),
            Ok(Some("Crushed carton".into()))
        );
        for raw in [None, Some(" "), Some(&*"x".repeat(501))] {
            assert_eq!(
                decision_reason(Hold, raw).map_err(|e| e.field),
                Err("reason")
            );
        }
        assert!(decision_reason(Release, Some("")).is_err());
    }

    #[test]
    fn released_and_held_never_exceed_what_was_received() {
        assert_eq!(decide(1000, 0, 400), Ok(400));
        assert_eq!(decide(1000, 400, 600), Ok(1000));
        assert_eq!(
            decide(1000, 400, 601),
            Err(OverDecision {
                received: 1000,
                decided: 400,
                asked: 601
            })
        );
        assert!(decide(1000, 0, 0).is_err());
        assert!(decide(1000, 0, -1).is_err());
        assert!(decide(i64::MAX, 1, i64::MAX).is_err());
    }
}
