//! Collections (plan `finance` phase 8.5, rule 6; design F11): promises to pay and the
//! worklist's age bands. Pure rules only.
//!
//! A promise is an amount by a date at most [`MAX_PROMISE_DAYS`] ahead. What the customer
//! paid from the day of the promise to its date decides it: kept when the amount is reached
//! (even early), open until the date, then partly kept or broken. Both a partly kept and a
//! broken promise count as broken for the credit rules (the promise was not met).

use time::{Date, Duration};

use crate::catalogue::catalogue_enum;
use crate::shared::amount::Decimal;

/// A promise is due at most this many days after it is made.
pub const MAX_PROMISE_DAYS: i64 = 30;

catalogue_enum!(
    /// Where a promise to pay stands; `superseded`: replaced by a newer one while still open.
    PromiseStatus, "status" {
        Open => "open",
        Kept => "kept",
        PartlyKept => "partly_kept",
        Broken => "broken",
        Superseded => "superseded",
    }
);

impl PromiseStatus {
    /// Not met by its date: broken, or partly kept.
    pub fn is_broken(self) -> bool {
        matches!(self, Self::Broken | Self::PartlyKept)
    }
}

/// The status of a promise of `amount` due on `due_on`, given what was `paid` from the day it
/// was made to its date (or today, before then), on `today`.
pub fn promise_status(
    amount: Decimal,
    paid: Decimal,
    due_on: Date,
    today: Date,
    superseded: bool,
) -> PromiseStatus {
    if superseded {
        PromiseStatus::Superseded
    } else if paid >= amount {
        PromiseStatus::Kept
    } else if today <= due_on {
        PromiseStatus::Open
    } else if paid > Decimal::ZERO {
        PromiseStatus::PartlyKept
    } else {
        PromiseStatus::Broken
    }
}

/// Checks a promise's date made on `today`: not before today, at most 30 days ahead.
pub fn check_due_on(due_on: Date, today: Date) -> Result<Date, String> {
    if due_on < today {
        return Err("is in the past".into());
    }
    if due_on > today + Duration::days(MAX_PROMISE_DAYS) {
        return Err(format!("may be at most {MAX_PROMISE_DAYS} days ahead"));
    }
    Ok(due_on)
}

catalogue_enum!(
    /// How old the oldest overdue invoice of a customer is, in days past due.
    OverdueBand, "band" {
        Days1To30 => "1_30",
        Days31To60 => "31_60",
        Days61To90 => "61_90",
        Over90 => "over_90",
    }
);

impl OverdueBand {
    /// The band of `days` past due; `None` when not overdue.
    pub fn of(days: i64) -> Option<Self> {
        match days {
            i64::MIN..=0 => None,
            1..=30 => Some(Self::Days1To30),
            31..=60 => Some(Self::Days31To60),
            61..=90 => Some(Self::Days61To90),
            _ => Some(Self::Over90),
        }
    }

    /// The days past due it covers (`None`: no upper end).
    pub fn days(self) -> (i64, Option<i64>) {
        match self {
            Self::Days1To30 => (1, Some(30)),
            Self::Days31To60 => (31, Some(60)),
            Self::Days61To90 => (61, Some(90)),
            Self::Over90 => (91, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use time::macros::date;

    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::from_str_exact(s).expect("decimal")
    }

    #[test]
    fn a_promise_is_decided_by_what_was_paid_by_its_date() {
        let due = date!(2026 - 12 - 18);
        let before = date!(2026 - 12 - 15);
        let after = date!(2026 - 12 - 19);
        let s = |paid: &str, today| promise_status(d("20000.00"), d(paid), due, today, false);
        assert_eq!(s("0", before), PromiseStatus::Open);
        assert_eq!(s("5000", due), PromiseStatus::Open);
        assert_eq!(s("20000", before), PromiseStatus::Kept);
        assert_eq!(s("25000", after), PromiseStatus::Kept);
        assert_eq!(s("5000", after), PromiseStatus::PartlyKept);
        assert_eq!(s("0", after), PromiseStatus::Broken);
        assert!(PromiseStatus::PartlyKept.is_broken() && PromiseStatus::Broken.is_broken());
        assert!(!PromiseStatus::Open.is_broken());
        assert_eq!(
            promise_status(d("1"), d("0"), due, after, true),
            PromiseStatus::Superseded
        );
    }

    #[test]
    fn a_promise_is_due_within_30_days() {
        let today = date!(2026 - 12 - 10);
        assert!(check_due_on(today, today).is_ok());
        assert!(check_due_on(date!(2027 - 01 - 09), today).is_ok());
        assert!(check_due_on(date!(2027 - 01 - 10), today).is_err());
        assert!(check_due_on(date!(2026 - 12 - 09), today).is_err());
    }

    #[test]
    fn bands_by_days_past_due() {
        assert_eq!(OverdueBand::of(0), None);
        assert_eq!(OverdueBand::of(1), Some(OverdueBand::Days1To30));
        assert_eq!(OverdueBand::of(60), Some(OverdueBand::Days31To60));
        assert_eq!(OverdueBand::of(61), Some(OverdueBand::Days61To90));
        assert_eq!(OverdueBand::of(91), Some(OverdueBand::Over90));
        assert_eq!(
            "over_90".parse::<OverdueBand>().ok(),
            Some(OverdueBand::Over90)
        );
    }
}
