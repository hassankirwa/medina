//! Stock reservations (slice 2, ADR 0015): claims on available stock, never movements.
//! Pure rules only; the store applies them under the stock lock and the database re-checks.

use time::{Date, Duration};

use crate::catalogue::catalogue_enum;
use crate::shared::ids::{BatchId, LocationId};

catalogue_enum!(
    /// Where a reservation stands. Only `active` holds stock (its open quantity: reserved less
    /// consumed); `consumed` was taken in full by its issue (picking, slice 3); `released` was let
    /// go by a person or workflow with a reason; `expired` was let go by the expiry job (BD-08).
    ReservationStatus, "status" {
        Active => "active",
        Consumed => "consumed",
        Released => "released",
        Expired => "expired",
    }
);

/// How long a reservation holds (BD-08): a confirmed order until it is picked or cancelled;
/// an order awaiting approval until a time (4 hours, extendable).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReservationHold {
    UntilReleased,
    Until(time::OffsetDateTime),
}

impl ReservationHold {
    pub fn expires_at(self) -> Option<time::OffsetDateTime> {
        match self {
            Self::UntilReleased => None,
            Self::Until(at) => Some(at),
        }
    }
}

/// The hold of an order awaiting approval (BD-08).
pub const AWAITING_APPROVAL_HOLD: Duration = Duration::hours(4);

/// The longest a timed hold may run: beyond that a person should confirm or cancel.
pub const MAX_TIMED_HOLD: Duration = Duration::days(14);

/// Most lines one reservation request may carry (an order's lines).
pub const MAX_RESERVE_LINES: usize = 500;

/// Available stock of one batch at one location, as read under the stock lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub location: LocationId,
    /// Locations are taken in code order when batches expire on the same day.
    pub location_code: String,
    pub batch: BatchId,
    pub expires_on: Date,
    /// Base units in the `available` bucket.
    pub available: i64,
    /// Base units already held there by active reservations.
    pub reserved: i64,
}

impl Candidate {
    /// What can still be promised from this balance (never negative).
    pub fn free(&self) -> i64 {
        (self.available - self.reserved).max(0)
    }
}

/// One slice of an allocation: `quantity` base units of `batch` at `location`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocation {
    pub location: LocationId,
    pub batch: BatchId,
    pub quantity: i64,
}

/// The result of allocating one line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LineAllocation {
    pub allocations: Vec<Allocation>,
    /// Base units that could not be reserved (the caller backorders or cancels them).
    pub short: i64,
}

impl LineAllocation {
    pub fn reserved(&self) -> i64 {
        self.allocations.iter().map(|a| a.quantity).sum()
    }
}

/// First expiry, first out: takes `wanted` base units from the candidates whose batch expires
/// first, then by location code, location and batch, never more than each one's free stock.
/// The candidates' `reserved` grows by what is taken, so lines of one request allocate in turn
/// against the same stock. A shortfall is returned, not an error: partial reservation is allowed.
pub fn allocate_fefo(candidates: &mut [Candidate], wanted: i64) -> LineAllocation {
    candidates.sort_by(|a, b| {
        (a.expires_on, &a.location_code, a.location, a.batch).cmp(&(
            b.expires_on,
            &b.location_code,
            b.location,
            b.batch,
        ))
    });
    let mut left = wanted.max(0);
    let mut out = LineAllocation::default();
    for c in candidates.iter_mut() {
        if left == 0 {
            break;
        }
        let take = c.free().min(left);
        if take == 0 {
            continue;
        }
        c.reserved += take;
        left -= take;
        out.allocations.push(Allocation {
            location: c.location,
            batch: c.batch,
            quantity: take,
        });
    }
    out.short = left;
    out
}

/// Why a reservation request was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct ReservationError {
    pub field: &'static str,
    pub message: &'static str,
}

fn refuse(field: &'static str, message: &'static str) -> ReservationError {
    ReservationError { field, message }
}

/// A source document kind: lower case letters, digits and `_`, starting with a letter.
pub fn check_source_kind(kind: &str) -> Result<(), ReservationError> {
    let ok = (1..=50).contains(&kind.len())
        && kind.starts_with(|c: char| c.is_ascii_lowercase())
        && kind
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok {
        Ok(())
    } else {
        Err(refuse(
            "source.kind",
            "lower case letters, digits and _, starting with a letter",
        ))
    }
}

/// A timed hold must end in the future and within [`MAX_TIMED_HOLD`].
pub fn check_hold(
    hold: ReservationHold,
    now: time::OffsetDateTime,
) -> Result<(), ReservationError> {
    match hold {
        ReservationHold::UntilReleased => Ok(()),
        ReservationHold::Until(at) if at <= now => {
            Err(refuse("expires_at", "must be in the future"))
        }
        ReservationHold::Until(at) if at - now > MAX_TIMED_HOLD => {
            Err(refuse("expires_at", "may be at most 14 days ahead"))
        }
        ReservationHold::Until(_) => Ok(()),
    }
}

/// A release reason: 1–500 characters once trimmed.
pub fn check_release_reason(reason: &str) -> Result<(), ReservationError> {
    let n = reason.trim().chars().count();
    if (1..=500).contains(&n) {
        Ok(())
    } else {
        Err(refuse("reason", "is required (at most 500 characters)"))
    }
}

/// Takes `wanted` base units from open reservations in the order given (oldest first). Each item
/// is `(open quantity)`; returns how much each gives, or `None` when together they hold too little.
pub fn consume_from(open: &[i64], wanted: i64) -> Option<Vec<i64>> {
    if wanted <= 0 {
        return None;
    }
    let mut left = wanted;
    let mut out = Vec::with_capacity(open.len());
    for &o in open {
        let take = o.max(0).min(left);
        out.push(take);
        left -= take;
    }
    (left == 0).then_some(out)
}

#[cfg(test)]
mod tests {
    use time::{Month, OffsetDateTime};
    use uuid::Uuid;

    use super::*;

    fn date(y: i32, m: u8, d: u8) -> Date {
        Date::from_calendar_date(y, Month::try_from(m).expect("month"), d).expect("date")
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn candidate(loc: u128, code: &str, batch: u128, expires: Date, available: i64) -> Candidate {
        Candidate {
            location: LocationId::from_uuid(id(loc)),
            location_code: code.into(),
            batch: BatchId::from_uuid(id(batch)),
            expires_on: expires,
            available,
            reserved: 0,
        }
    }

    #[test]
    fn earliest_expiry_first_then_location_code() {
        let mut c = vec![
            candidate(1, "B", 10, date(2027, 6, 1), 50),
            candidate(2, "A", 11, date(2027, 3, 1), 20),
            candidate(3, "A", 12, date(2027, 6, 1), 30),
        ];
        let a = allocate_fefo(&mut c, 60);
        assert_eq!(a.short, 0);
        let taken: Vec<(u128, i64)> = a
            .allocations
            .iter()
            .map(|x| (x.batch.as_uuid().as_u128(), x.quantity))
            .collect();
        // March batch first, then the June batch at location "A", then the June one at "B".
        assert_eq!(taken, vec![(11, 20), (12, 30), (10, 10)]);
    }

    #[test]
    fn partial_when_not_enough_and_reserved_stock_is_not_free() {
        let mut c = vec![candidate(1, "A", 10, date(2027, 1, 1), 10)];
        c[0].reserved = 4;
        let a = allocate_fefo(&mut c, 9);
        assert_eq!(a.reserved(), 6);
        assert_eq!(a.short, 3);
        assert_eq!(c[0].reserved, 10);
        // A second line now finds nothing.
        let b = allocate_fefo(&mut c, 1);
        assert_eq!(b.reserved(), 0);
        assert_eq!(b.short, 1);
    }

    #[test]
    fn over_reserved_balance_counts_as_empty() {
        let mut c = vec![candidate(1, "A", 10, date(2027, 1, 1), 3)];
        c[0].reserved = 5;
        assert_eq!(c[0].free(), 0);
        assert_eq!(allocate_fefo(&mut c, 2).short, 2);
    }

    #[test]
    fn nothing_wanted_takes_nothing() {
        let mut c = vec![candidate(1, "A", 10, date(2027, 1, 1), 3)];
        let a = allocate_fefo(&mut c, 0);
        assert!(a.allocations.is_empty());
        assert_eq!(a.short, 0);
    }

    /// Random requests never take more than is free, and what is taken plus the shortfall is
    /// always what was asked.
    #[test]
    fn random_allocations_keep_reserved_within_available() {
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..200 {
            let mut c: Vec<Candidate> = (0..(1 + next(6)))
                .map(|i| {
                    let mut x = candidate(
                        u128::from(i % 3),
                        ["A", "B", "C"][usize::try_from(i % 3).unwrap_or(0)],
                        100 + u128::from(i),
                        date(2027, 1 + u8::try_from(next(12)).unwrap_or(0), 1),
                        i64::try_from(next(40)).unwrap_or(0),
                    );
                    x.reserved = i64::try_from(next(10)).unwrap_or(0).min(x.available);
                    x
                })
                .collect();
            for _ in 0..5 {
                let wanted = i64::try_from(next(60)).unwrap_or(0);
                let a = allocate_fefo(&mut c, wanted);
                assert_eq!(a.reserved() + a.short, wanted);
                assert!(c.iter().all(|x| x.reserved <= x.available));
                assert!(a.allocations.iter().all(|x| x.quantity > 0));
            }
        }
    }

    #[test]
    fn holds_and_reasons() {
        let now = OffsetDateTime::UNIX_EPOCH + Duration::days(20_000);
        assert!(check_hold(ReservationHold::UntilReleased, now).is_ok());
        assert!(check_hold(ReservationHold::Until(now + AWAITING_APPROVAL_HOLD), now).is_ok());
        assert!(check_hold(ReservationHold::Until(now), now).is_err());
        assert!(check_hold(ReservationHold::Until(now + Duration::days(15)), now).is_err());
        assert!(check_release_reason("  ").is_err());
        assert!(check_release_reason("order cancelled").is_ok());
        assert!(check_source_kind("sales_order").is_ok());
        assert!(check_source_kind("Sales").is_err());
        assert!(check_source_kind("9x").is_err());
    }

    #[test]
    fn consumption_takes_oldest_first() {
        assert_eq!(consume_from(&[5, 5], 7), Some(vec![5, 2]));
        assert_eq!(consume_from(&[5, 5], 11), None);
        assert_eq!(consume_from(&[5], 0), None);
    }
}
