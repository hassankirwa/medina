//! Daily closing and reconciliation (plan `finance-revision` section 7, F5): what a branch's
//! cash should be, how an account compares with its statement, and working days.

use time::{Date, Duration, Weekday};

use crate::shared::amount::Decimal;

/// One branch's cash for one day, from the ledger. `expected` is what the drawer should hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CashDay {
    pub opening: Decimal,
    /// Cash taken from customers.
    pub received: Decimal,
    /// Given back: refunds, and cash payments reversed.
    pub returned: Decimal,
    /// Taken to the bank.
    pub banked: Decimal,
    /// Anything else: suppliers paid in cash (below zero), adjustments.
    pub other: Decimal,
}

impl CashDay {
    pub fn expected(&self) -> Decimal {
        self.opening + self.received - self.returned - self.banked + self.other
    }

    /// Counted less expected: below zero is short.
    pub fn difference(&self, counted: Decimal) -> Decimal {
        counted - self.expected()
    }
}

/// How money in recorded for a day compares with the account's statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountState {
    /// The statement and Medina agree (or nothing moved).
    Agrees,
    Differs,
    /// Payments are recorded but nothing to compare them with yet.
    NoStatement,
}

impl AccountState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agrees => "agrees",
            Self::Differs => "differs",
            Self::NoStatement => "no_statement",
        }
    }

    pub fn of(recorded: Decimal, statement: Option<Decimal>) -> Self {
        match statement {
            Some(s) if s == recorded => Self::Agrees,
            Some(_) => Self::Differs,
            None if recorded.is_zero() => Self::Agrees,
            None => Self::NoStatement,
        }
    }
}

fn working(day: Date) -> bool {
    !matches!(day.weekday(), Weekday::Saturday | Weekday::Sunday)
}

/// The latest day whose money is overdue: `days` full working days (Monday to Friday; public
/// holidays are not known) lie between it and `today`. Money of Monday is overdue after one
/// working day on Wednesday; money of Friday, on Tuesday.
pub fn overdue_since(today: Date, days: u32) -> Date {
    let mut day = today - Duration::days(1);
    let mut passed = 0;
    while passed < days {
        if working(day) {
            passed += 1;
        }
        day -= Duration::days(1);
    }
    day
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Month;

    fn d(n: i64) -> Decimal {
        Decimal::from(n)
    }

    fn dec(day: u8) -> Date {
        Date::from_calendar_date(2026, Month::December, day).expect("date")
    }

    #[test]
    fn cash_expected_is_opening_and_received_less_returned_and_banked() {
        let day = CashDay {
            opening: d(1_000),
            received: d(12_000),
            returned: d(300),
            banked: d(10_000),
            other: d(-200),
        };
        assert_eq!(day.expected(), d(2_500));
        assert_eq!(day.difference(d(2_000)), d(-500), "KES 500 short");
        assert_eq!(day.difference(d(2_500)), d(0));
    }

    #[test]
    fn an_account_agrees_differs_or_waits_for_its_statement() {
        assert_eq!(AccountState::of(d(5), Some(d(5))), AccountState::Agrees);
        assert_eq!(AccountState::of(d(5), Some(d(4))), AccountState::Differs);
        assert_eq!(AccountState::of(d(0), Some(d(4))), AccountState::Differs);
        assert_eq!(AccountState::of(d(5), None), AccountState::NoStatement);
        assert_eq!(AccountState::of(d(0), None), AccountState::Agrees);
    }

    #[test]
    fn overdue_counts_working_days_between() {
        // 14 Dec 2026 is a Monday.
        assert_eq!(overdue_since(dec(16), 1), dec(14), "Monday's, on Wednesday");
        assert_eq!(
            overdue_since(dec(15), 1),
            dec(13),
            "on Tuesday, up to Sunday's"
        );
        assert_eq!(
            overdue_since(dec(14), 1),
            dec(10),
            "on Monday, Friday's is not yet late"
        );
        assert_eq!(overdue_since(dec(17), 2), dec(14));
    }
}
