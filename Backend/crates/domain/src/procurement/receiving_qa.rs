//! Receiving, quarantine and QA (warehouse plan Phase 4, sections 8, 11.1 steps 1-3 and
//! 11.6): the QA checklist, the two-person release, receiving exceptions and pallets. Pure
//! rules only; the migration `receiving_qa` holds the same checks.

use time::Date;

use crate::catalogue::catalogue_enum;

catalogue_enum!(
    /// A cold delivery's temperature logger, read at receiving (11.1 step 3).
    LoggerResult, "cold_logger" {
        Pass => "pass",
        Fail => "fail",
    }
);

catalogue_enum!(
    /// Where a signed release or rejection stands.
    ReviewStatus, "status" {
        // Signed by one person, waiting for a second.
        Pending => "pending",
        // The second person agreed; the stock moved.
        Confirmed => "confirmed",
        // The second person did not agree; the stock stays where it was.
        Refused => "refused",
        // The person who signed took it back.
        Withdrawn => "withdrawn",
    }
);

catalogue_enum!(
    /// What went wrong at receiving (plan 11.6).
    ExceptionKind, "kind" {
        // A code Medina does not know.
        UnknownItem => "unknown_item",
        // A product Medina knows that the order does not have.
        NotOnOrder => "not_on_order",
        // More than the order still waits for.
        OverDelivery => "over_delivery",
        // Damaged on arrival: held, with a photo, for a supplier claim.
        Damaged => "damaged",
        // Less shelf life left than the organization accepts: QA and buying decide.
        ShortExpiry => "short_expiry",
        // A cold delivery whose logger failed or is missing.
        Temperature => "temperature",
    }
);

catalogue_enum!(
    /// What buying (or QA) decided.
    ExceptionResolution, "resolution" {
        ReturnToSupplier => "return_to_supplier",
        Accept => "accept",
        OrderAmended => "order_amended",
        Destroy => "destroy",
    }
);

catalogue_enum!(
    /// A handling unit's size.
    HandlingUnitKind, "kind" {
        Pallet => "pallet",
        Case => "case",
    }
);

/// The checklist of plan 11.1 step 3, as the person signing it filled it in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Checklist {
    pub damage_ok: bool,
    pub paperwork_ok: bool,
    pub supplier_licence_ok: bool,
    pub recall_checked: bool,
    pub cold_logger: Option<LoggerResult>,
}

/// Why a release cannot be signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseRefusal {
    /// A check of the list is not ticked.
    Checklist,
    /// A cold-chain product without a passed logger, or a failed logger.
    ColdLogger,
}

impl ReleaseRefusal {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Checklist => "CHECKLIST_INCOMPLETE",
            Self::ColdLogger => "COLD_LOGGER_REQUIRED",
        }
    }

    pub const fn message(self) -> &'static str {
        match self {
            Self::Checklist => {
                "a release passes every check: damage, paperwork, supplier licence and recall list"
            }
            Self::ColdLogger => {
                "a cold-chain delivery is released only with a passed temperature logger"
            }
        }
    }
}

/// Whether a release may be signed with this checklist. A rejection needs no checklist.
pub fn release_allowed(checklist: &Checklist, cold_chain: bool) -> Result<(), ReleaseRefusal> {
    if !(checklist.damage_ok
        && checklist.paperwork_ok
        && checklist.supplier_licence_ok
        && checklist.recall_checked)
    {
        return Err(ReleaseRefusal::Checklist);
    }
    match checklist.cold_logger {
        Some(LoggerResult::Pass) => Ok(()),
        Some(LoggerResult::Fail) => Err(ReleaseRefusal::ColdLogger),
        None if cold_chain => Err(ReleaseRefusal::ColdLogger),
        None => Ok(()),
    }
}

/// A lot is short-dated when it has fewer days left on the day it arrives than the longest
/// expiry warning (`expiry.warn_days`, 180 by default).
pub fn short_dated(expires_on: Date, received_on: Date, warn_days: &[i32]) -> bool {
    let Some(longest) = warn_days.iter().copied().max() else {
        return false;
    };
    (expires_on - received_on).whole_days() < i64::from(longest)
}

/// What one scan adds to an order line, in the order line's unit: `count` of the scanned unit
/// where each unit is `numerator / denominator` base units (`scanned` and `order`). Only whole
/// order units are received.
pub fn scanned_quantity(
    count: i64,
    scanned: (i64, i64),
    order: (i64, i64),
) -> Result<i64, &'static str> {
    if count <= 0 || scanned.0 <= 0 || scanned.1 <= 0 || order.0 <= 0 || order.1 <= 0 {
        return Err("must be at least 1");
    }
    // count × (sn / sd) ÷ (on / od) = count × sn × od ÷ (sd × on)
    let top = i128::from(count) * i128::from(scanned.0) * i128::from(order.1);
    let bottom = i128::from(scanned.1) * i128::from(order.0);
    if top % bottom != 0 {
        return Err("does not make whole units of the order line; scan the order's unit");
    }
    i64::try_from(top / bottom).map_err(|_| "is larger than any delivery")
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn all_ticked() -> Checklist {
        Checklist {
            damage_ok: true,
            paperwork_ok: true,
            supplier_licence_ok: true,
            recall_checked: true,
            cold_logger: None,
        }
    }

    #[test]
    fn a_release_passes_every_check() {
        assert_eq!(release_allowed(&all_ticked(), false), Ok(()));
        for unticked in 0..4 {
            let mut c = all_ticked();
            match unticked {
                0 => c.damage_ok = false,
                1 => c.paperwork_ok = false,
                2 => c.supplier_licence_ok = false,
                _ => c.recall_checked = false,
            }
            assert_eq!(release_allowed(&c, false), Err(ReleaseRefusal::Checklist));
        }
    }

    #[test]
    fn a_cold_delivery_needs_a_passed_logger() {
        assert_eq!(
            release_allowed(&all_ticked(), true),
            Err(ReleaseRefusal::ColdLogger)
        );
        let mut c = all_ticked();
        c.cold_logger = Some(LoggerResult::Fail);
        assert_eq!(release_allowed(&c, true), Err(ReleaseRefusal::ColdLogger));
        assert_eq!(release_allowed(&c, false), Err(ReleaseRefusal::ColdLogger));
        c.cold_logger = Some(LoggerResult::Pass);
        assert_eq!(release_allowed(&c, true), Ok(()));
    }

    #[test]
    fn short_dated_against_the_longest_warning() {
        let today = date!(2026 - 12 - 27);
        assert!(short_dated(date!(2027 - 03 - 01), today, &[180, 90, 30]));
        assert!(!short_dated(date!(2027 - 12 - 01), today, &[180, 90, 30]));
        assert!(!short_dated(date!(2027 - 01 - 01), today, &[]));
    }

    #[test]
    fn a_scan_adds_whole_order_units() {
        // A case of 50 packs, ordered in packs.
        assert_eq!(scanned_quantity(1, (50, 1), (1, 1)), Ok(50));
        // Two cases, ordered in cases.
        assert_eq!(scanned_quantity(2, (50, 1), (50, 1)), Ok(2));
        // One pack, ordered in cases.
        assert!(scanned_quantity(1, (1, 1), (50, 1)).is_err());
        // Half-strips: a strip of 10 is 10 capsules; 3 strips ordered in pairs of capsules.
        assert_eq!(scanned_quantity(3, (10, 1), (2, 1)), Ok(15));
        assert!(scanned_quantity(0, (1, 1), (1, 1)).is_err());
        assert!(scanned_quantity(i64::MAX, (i64::MAX, 1), (1, 1)).is_err());
    }
}
