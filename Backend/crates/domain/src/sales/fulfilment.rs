//! Fulfilment (plan `sales-delivery`, slice 3). Pure rules only.
//!
//! Stock leaves the ledger at delivery (G1): a pick moves it from the shelf into the site's
//! dispatch staging location and consumes the order line's reservation (BD-08 "held until
//! picked"); dispatch moves it into transit; delivery issues it. A pick list line is picked
//! once: in full, in part (the rest short, with a reason) or not at all. What is short follows
//! the line's own choice (G2): backordered, to be allocated by staff later (BD-57), or cancelled.

use crate::catalogue::catalogue_enum;
use crate::sales::orders::ShortAction;

/// The most orders on one pick list.
pub const MAX_PICK_ORDERS: usize = 50;
/// The most batches one line is picked from.
pub const MAX_PICK_BATCHES: usize = 20;

catalogue_enum!(
    /// `open` while any line is still to pick; `completed` once every line is picked or short.
    PickListStatus, "status" {
        Open => "open",
        Completed => "completed",
    }
);

catalogue_enum!(
    /// `picked`: in full; `short`: less than asked (the rest follows the order line's choice).
    PickLineStatus, "status" {
        Pending => "pending",
        Picked => "picked",
        Short => "short",
    }
);

catalogue_enum!(
    /// Why a picker found less than the list asked for (G2: a reason from a list).
    ShortReason, "short_reason" {
        NotFound => "not_found",
        Damaged => "damaged",
        Expired => "expired",
        CountShort => "count_short",
        Other => "other",
    }
);

/// A rule a pick broke: the field and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickError {
    pub field: &'static str,
    pub message: &'static str,
}

fn invalid(field: &'static str, message: &'static str) -> PickError {
    PickError { field, message }
}

/// What recording a pick does to one order line, in its sale units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickOutcome {
    pub picked: i64,
    pub short: i64,
    /// Of the short units: backordered, or cancelled.
    pub backordered: i64,
    pub cancelled: i64,
}

impl PickOutcome {
    pub fn status(self) -> PickLineStatus {
        if self.short > 0 {
            PickLineStatus::Short
        } else {
            PickLineStatus::Picked
        }
    }
}

/// Checks a pick of `picked` units against the `asked` units of the list line and settles what
/// is short: it needs a reason (and a note for `other`), and follows `if_short`.
pub fn settle_pick(
    asked: i64,
    picked: i64,
    if_short: ShortAction,
    reason: Option<ShortReason>,
    note: Option<&str>,
) -> Result<PickOutcome, PickError> {
    if picked < 0 {
        return Err(invalid("picks", "quantities are whole units above zero"));
    }
    if picked > asked {
        return Err(invalid("picks", "more than the list asks for"));
    }
    let short = asked - picked;
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    if note.is_some_and(|n| n.chars().count() > 500) {
        return Err(invalid("short_note", "must be at most 500 characters"));
    }
    match (short > 0, reason) {
        (true, None) => return Err(invalid("short_reason", "say why less was picked")),
        (false, Some(_)) => {
            return Err(invalid(
                "short_reason",
                "only when less than asked is picked",
            ));
        }
        (true, Some(ShortReason::Other)) if note.is_none() => {
            return Err(invalid("short_note", "say what happened"));
        }
        _ => {}
    }
    let (backordered, cancelled) = match if_short {
        ShortAction::Backorder => (short, 0),
        ShortAction::Cancel => (0, short),
    };
    Ok(PickOutcome {
        picked,
        short,
        backordered,
        cancelled,
    })
}

/// A swap (a batch the line did not hold) needs a reason when the batch expires later than
/// the earliest batch the line held (G3: earliest expiry first).
pub fn swap_needs_reason(
    held_earliest: Option<time::Date>,
    swapped_expiries: &[time::Date],
) -> bool {
    match held_earliest {
        None => !swapped_expiries.is_empty(),
        Some(first) => swapped_expiries.iter().any(|d| *d > first),
    }
}

/// The order line's split after a pick (sale units): the reserved units the list asked for
/// leave `reserved`; what was picked, backordered or cancelled is added. Returns `None` when
/// the line did not hold `asked` reserved units.
pub fn split_after_pick(
    reserved: i64,
    backordered: i64,
    cancelled: i64,
    picked: i64,
    asked: i64,
    outcome: PickOutcome,
) -> Option<(i64, i64, i64, i64)> {
    if asked > reserved || outcome.picked + outcome.short != asked {
        return None;
    }
    Some((
        reserved - asked,
        backordered + outcome.backordered,
        cancelled + outcome.cancelled,
        picked + outcome.picked,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_pick_needs_no_reason() {
        let o = settle_pick(5, 5, ShortAction::Backorder, None, None).unwrap();
        assert_eq!(
            (o.picked, o.short, o.status()),
            (5, 0, PickLineStatus::Picked)
        );
        assert_eq!(
            settle_pick(
                5,
                5,
                ShortAction::Backorder,
                Some(ShortReason::Damaged),
                None
            )
            .map_err(|e| e.field),
            Err("short_reason")
        );
    }

    #[test]
    fn a_short_pick_follows_the_line_choice() {
        let o = settle_pick(
            5,
            2,
            ShortAction::Backorder,
            Some(ShortReason::NotFound),
            None,
        )
        .unwrap();
        assert_eq!(
            (o.backordered, o.cancelled, o.status()),
            (3, 0, PickLineStatus::Short)
        );
        let o = settle_pick(5, 0, ShortAction::Cancel, Some(ShortReason::Damaged), None).unwrap();
        assert_eq!((o.backordered, o.cancelled), (0, 5));
        assert_eq!(
            settle_pick(5, 2, ShortAction::Cancel, None, None).map_err(|e| e.field),
            Err("short_reason")
        );
        assert_eq!(
            settle_pick(
                5,
                2,
                ShortAction::Cancel,
                Some(ShortReason::Other),
                Some(" ")
            )
            .map_err(|e| e.field),
            Err("short_note")
        );
        assert_eq!(
            settle_pick(5, 6, ShortAction::Cancel, None, None).map_err(|e| e.field),
            Err("picks")
        );
    }

    #[test]
    fn a_swap_to_a_later_batch_needs_a_reason() {
        let d = |m| time::Date::from_calendar_date(2027, m, 1).unwrap();
        assert!(!swap_needs_reason(Some(d(time::Month::May)), &[]));
        assert!(!swap_needs_reason(
            Some(d(time::Month::May)),
            &[d(time::Month::March)]
        ));
        assert!(swap_needs_reason(
            Some(d(time::Month::May)),
            &[d(time::Month::June)]
        ));
        assert!(swap_needs_reason(None, &[d(time::Month::June)]));
    }

    /// Random picks never break the line split: reserved + backordered + cancelled + picked
    /// stays what it was, and the reserved units fall by exactly what the list asked for.
    #[test]
    fn random_picks_keep_the_line_split() {
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            i64::try_from(seed % n).unwrap_or(0)
        };
        let reasons = [
            ShortReason::NotFound,
            ShortReason::Damaged,
            ShortReason::CountShort,
        ];
        for _ in 0..500 {
            let reserved = 1 + next(30);
            let backordered = next(10);
            let cancelled = next(10);
            let picked_before = next(10);
            let asked = 1 + next(u64::try_from(reserved).unwrap_or(1));
            let picked = next(u64::try_from(asked + 1).unwrap_or(1));
            let if_short = if next(2) == 0 {
                ShortAction::Backorder
            } else {
                ShortAction::Cancel
            };
            let reason = (picked < asked).then(|| reasons[usize::try_from(next(3)).unwrap_or(0)]);
            let o = settle_pick(asked, picked, if_short, reason, None).unwrap();
            let (r, b, c, p) =
                split_after_pick(reserved, backordered, cancelled, picked_before, asked, o)
                    .unwrap();
            assert_eq!(
                r + b + c + p,
                reserved + backordered + cancelled + picked_before
            );
            assert_eq!(r, reserved - asked);
            assert!(r >= 0 && b >= backordered && c >= cancelled && p >= picked_before);
        }
    }
}
