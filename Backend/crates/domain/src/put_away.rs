//! Put-away and refill rules (warehouse plan 11.1 steps 4-5, 11.5).
//!
//! 1. Only released stock is put away.
//! 2. Cold-chain goes to the cold zone, controlled to the controlled zone; otherwise bulk for
//!    whole cases and pallets, a pick bin for part cases.
//! 3. A product whose temperature limits are stricter than the zone's is refused (checked by
//!    the database, `storage_refusal`).
//! 4. Look-alike products are not suggested in neighbouring bins.
//! 5. Fast sellers near the lift (lower walking order first), lower levels first.
//! 6. Staff may choose another bin that passes rules 1-3.

use std::cmp::Ordering;

use time::Date;

use crate::bins::ZoneType;

/// What the product needs, as the put-away sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Storage {
    pub cold_chain: bool,
    /// `None` until the pharmacist decides (warehouse plan Phase 3).
    pub controlled: Option<bool>,
    pub slow_mover: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The pharmacist has not yet said whether the product is controlled.
    ControlledUnknown,
}

/// The zone type a put-away goes to (rule 2). A pallet sent straight to a lane goes to
/// dispatch whatever it holds: a lane is not storage.
pub fn target_zone(
    storage: &Storage,
    part_case: bool,
    to_dispatch: bool,
) -> Result<ZoneType, Refusal> {
    if to_dispatch {
        return Ok(ZoneType::Dispatch);
    }
    if storage.cold_chain {
        return Ok(ZoneType::Cold);
    }
    match storage.controlled {
        None => Err(Refusal::ControlledUnknown),
        Some(true) => Ok(ZoneType::Controlled),
        Some(false) if part_case => Ok(ZoneType::Pick),
        Some(false) => Ok(ZoneType::Bulk),
    }
}

/// Where a bin is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Position {
    pub zone_code: String,
    pub aisle: String,
    pub bay: i16,
    pub level: i16,
}

/// Neighbouring bins (rule 4): the same zone and aisle, at most two bays apart (the next bay
/// on the same side, or the bays facing across the aisle) and at most one level apart.
pub fn neighbours(a: &Position, b: &Position) -> bool {
    a.zone_code == b.zone_code
        && a.aisle == b.aisle
        && (a.bay - b.bay).abs() <= 2
        && (a.level - b.level).abs() <= 1
}

/// A bin the put-away could use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub position: Position,
    pub pick_sequence: Option<i32>,
    pub single_sku: bool,
    /// Holds this SKU already.
    pub holds_same: bool,
    /// Holds nothing.
    pub empty: bool,
}

/// Rule 5, and consolidation: a bin already holding the SKU first, then empty bins; fast
/// sellers by walking order (nearest the lift), slow movers in shared bins first; lower
/// levels before higher.
pub fn rank(a: &Candidate, b: &Candidate, slow_mover: bool) -> Ordering {
    b.holds_same
        .cmp(&a.holds_same)
        .then(b.empty.cmp(&a.empty))
        .then_with(|| {
            if slow_mover {
                a.single_sku.cmp(&b.single_sku)
            } else {
                b.single_sku.cmp(&a.single_sku)
            }
        })
        .then_with(|| match (a.pick_sequence, b.pick_sequence) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        })
        .then(a.position.level.cmp(&b.position.level))
        .then(a.position.aisle.cmp(&b.position.aisle))
        .then(a.position.bay.cmp(&b.position.bay))
}

/// Refill (11.1 step 5): the earliest-expiring lot goes first; a later one needs a reason.
pub fn lot_order_ok(chosen: Date, earliest: Option<Date>, reason: Option<&str>) -> bool {
    match earliest {
        Some(e) if chosen > e => reason.is_some_and(|r| !r.trim().is_empty()),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn storage(cold: bool, controlled: Option<bool>) -> Storage {
        Storage {
            cold_chain: cold,
            controlled,
            slow_mover: false,
        }
    }

    #[test]
    fn the_zone_follows_the_product() {
        assert_eq!(
            target_zone(&storage(false, Some(true)), true, false),
            Ok(ZoneType::Controlled)
        );
        assert_eq!(
            target_zone(&storage(true, Some(true)), false, false),
            Ok(ZoneType::Cold)
        );
        assert_eq!(
            target_zone(&storage(false, Some(false)), true, false),
            Ok(ZoneType::Pick)
        );
        assert_eq!(
            target_zone(&storage(false, Some(false)), false, false),
            Ok(ZoneType::Bulk)
        );
        assert_eq!(
            target_zone(&storage(false, None), false, false),
            Err(Refusal::ControlledUnknown)
        );
        assert_eq!(
            target_zone(&storage(false, None), false, true),
            Ok(ZoneType::Dispatch)
        );
    }

    fn at(aisle: &str, bay: i16, level: i16) -> Position {
        Position {
            zone_code: "PICK".into(),
            aisle: aisle.into(),
            bay,
            level,
        }
    }

    #[test]
    fn neighbours_are_close_in_one_aisle() {
        assert!(neighbours(&at("A", 1, 1), &at("A", 2, 1)));
        assert!(neighbours(&at("A", 1, 1), &at("A", 3, 2)));
        assert!(!neighbours(&at("A", 1, 1), &at("A", 4, 1)));
        assert!(!neighbours(&at("A", 1, 1), &at("A", 1, 3)));
        assert!(!neighbours(&at("A", 1, 1), &at("B", 1, 1)));
    }

    #[test]
    fn same_product_then_empty_then_nearest_and_lowest() {
        let c = |seq: Option<i32>, level: i16, same: bool, empty: bool| Candidate {
            position: at("A", 1, level),
            pick_sequence: seq,
            single_sku: true,
            holds_same: same,
            empty,
        };
        let mut bins = [
            c(Some(5), 1, false, true),
            c(Some(1), 3, false, true),
            c(Some(9), 2, true, false),
            c(Some(1), 1, false, true),
        ];
        bins.sort_by(|a, b| rank(a, b, false));
        assert!(bins[0].holds_same);
        assert_eq!(
            (bins[1].pick_sequence, bins[1].position.level),
            (Some(1), 1)
        );
        assert_eq!(
            (bins[2].pick_sequence, bins[2].position.level),
            (Some(1), 3)
        );
    }

    #[test]
    fn a_later_lot_needs_a_reason() {
        let early = date!(2027 - 01 - 31);
        let late = date!(2027 - 06 - 30);
        assert!(lot_order_ok(early, Some(early), None));
        assert!(!lot_order_ok(late, Some(early), None));
        assert!(!lot_order_ok(late, Some(early), Some("  ")));
        assert!(lot_order_ok(
            late,
            Some(early),
            Some("Early lot is behind a pallet")
        ));
        assert!(lot_order_ok(late, None, None));
    }
}
