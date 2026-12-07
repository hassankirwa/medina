//! Customer credit (plan `sales-customers`, phase 2; BD-48): credit limits changed only by an
//! approved request, and the customer's balance as finance records it until Medina keeps
//! invoices and payments (`docs/finance_later.md`).
//!
//! Money is KES with whole cents, exact decimals only. A balance is split into age bands that
//! add up to it: not yet due, then 1–30, 31–60, 61–90 and over 90 days past due. Only the
//! not-due part may be negative (a customer in credit); every overdue band is zero or more.
//!
//! Credit used = the latest balance + confirmed orders not yet invoiced (none until sales
//! orders exist). Available = limit − used; a customer without a limit buys for cash only.

use rust_decimal::Decimal;
use time::Date;

/// Why credit input was refused, naming the field.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct CreditError {
    pub field: &'static str,
    pub message: &'static str,
}

fn invalid(field: &'static str, message: &'static str) -> CreditError {
    CreditError { field, message }
}

/// Most digits before the decimal point of an amount (`numeric(14,2)`).
const MAX_INTEGER_DIGITS: usize = 12;

/// An amount of KES as typed: plain digits with at most 2 decimal places, optionally
/// negative when `allow_negative`; thousands separators (`100,000.00`) are accepted. Returned
/// with exactly 2 decimal places.
pub fn money(field: &'static str, raw: &str, allow_negative: bool) -> Result<Decimal, CreditError> {
    const MESSAGE: &str = "must be an amount in KES such as \"100000.00\"";
    let text: String = raw.trim().chars().filter(|c| *c != ',').collect();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.as_str()),
    };
    let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if integer.is_empty()
        || !plain(integer)
        || !plain(fraction)
        || (digits.contains('.') && fraction.is_empty())
    {
        return Err(invalid(field, MESSAGE));
    }
    if fraction.trim_end_matches('0').len() > 2 {
        return Err(invalid(field, "has at most 2 decimal places (cents)"));
    }
    if integer.trim_start_matches('0').len() > MAX_INTEGER_DIGITS {
        return Err(invalid(field, "is too large"));
    }
    if negative && !allow_negative {
        return Err(invalid(field, "cannot be negative"));
    }
    let fraction = fraction.trim_end_matches('0');
    let exact = if fraction.is_empty() {
        integer.to_owned()
    } else {
        format!("{integer}.{fraction}")
    };
    let mut value = Decimal::from_str_exact(&exact).map_err(|_| invalid(field, MESSAGE))?;
    if negative {
        value = -value;
    }
    value.rescale(2);
    Ok(value)
}

/// A credit limit as typed: zero or more (zero: no credit).
pub fn limit(raw: &str) -> Result<Decimal, CreditError> {
    money("requested_limit", raw, false)
}

/// A reason or comment: trimmed, 1–`max` characters.
pub fn text(field: &'static str, raw: &str, max: usize) -> Result<String, CreditError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > max {
        return Err(invalid(field, "say why (1-1000 characters)"));
    }
    Ok(trimmed.to_owned())
}

/// A new limit must differ from the current one.
pub fn limit_change(current: Option<Decimal>, requested: Decimal) -> Result<(), CreditError> {
    if current == Some(requested) {
        return Err(invalid(
            "requested_limit",
            "is the customer's current limit: nothing would change",
        ));
    }
    Ok(())
}

/// A balance split by age. Every band has 2 decimal places.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ageing {
    pub not_due: Decimal,
    pub days_1_30: Decimal,
    pub days_31_60: Decimal,
    pub days_61_90: Decimal,
    pub days_90_plus: Decimal,
}

impl Ageing {
    /// Everything past due.
    pub fn overdue(&self) -> Decimal {
        self.days_1_30 + self.days_31_60 + self.days_61_90 + self.days_90_plus
    }

    /// Past due more than 30 days.
    pub fn overdue_30_plus(&self) -> Decimal {
        self.days_31_60 + self.days_61_90 + self.days_90_plus
    }

    pub fn total(&self) -> Decimal {
        self.not_due + self.overdue()
    }
}

/// The bands as typed (`None`: left blank, zero), checked against the balance. With every
/// band blank the whole balance is not yet due.
pub fn ageing(
    balance: Decimal,
    not_due: Option<Decimal>,
    overdue: [Option<Decimal>; 4],
) -> Result<Ageing, CreditError> {
    const FIELDS: [&str; 4] = ["days_1_30", "days_31_60", "days_61_90", "days_90_plus"];
    for (value, field) in overdue.iter().zip(FIELDS) {
        if value.is_some_and(|v| v.is_sign_negative() && !v.is_zero()) {
            return Err(invalid(field, "cannot be negative"));
        }
    }
    let zero = || {
        let mut z = Decimal::ZERO;
        z.rescale(2);
        z
    };
    let [a, b, c, d] = overdue.map(|v| v.unwrap_or_else(zero));
    let not_due = match not_due {
        Some(v) => v,
        None if overdue.iter().all(Option::is_none) => balance,
        None => {
            let mut rest = balance - (a + b + c + d);
            rest.rescale(2);
            rest
        }
    };
    let bands = Ageing {
        not_due,
        days_1_30: a,
        days_31_60: b,
        days_61_90: c,
        days_90_plus: d,
    };
    if bands.total() != balance {
        return Err(invalid(
            "balance",
            "is not the sum of the age bands (not due + 1-30 + 31-60 + 61-90 + over 90)",
        ));
    }
    Ok(bands)
}

/// A balance's date: not after today.
pub fn as_of(date: Date, today: Date) -> Result<Date, CreditError> {
    if date > today {
        return Err(invalid("as_of", "cannot be in the future"));
    }
    Ok(date)
}

/// A customer's credit position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// Latest balance + open orders.
    pub used: Decimal,
    /// Limit − used; `None` without a limit.
    pub available: Option<Decimal>,
    /// Used is above the limit (any use counts when there is no limit but a balance).
    pub over_limit: bool,
    /// Used ÷ limit in percent, 1 decimal place; `None` without a limit or with a zero one.
    pub used_percent: Option<Decimal>,
}

pub fn position(
    limit: Option<Decimal>,
    balance: Option<Decimal>,
    open_orders: Decimal,
) -> Position {
    let mut used = balance.unwrap_or_default() + open_orders;
    used.rescale(2);
    let available = limit.map(|l| {
        let mut a = l - used;
        a.rescale(2);
        a
    });
    let over_limit = match limit {
        Some(l) => used > l,
        None => false,
    };
    let used_percent = limit.filter(|l| !l.is_zero()).and_then(|l| {
        let p = (used * Decimal::ONE_HUNDRED).checked_div(l)?;
        Some(p.round_dp(1))
    });
    Position {
        used,
        available,
        over_limit,
        used_percent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Month;

    fn day(n: u8) -> Date {
        Date::from_calendar_date(2026, Month::December, n).unwrap()
    }

    fn d(s: &str) -> Decimal {
        Decimal::from_str_exact(s).unwrap()
    }

    #[test]
    fn amounts_are_exact_with_cents() {
        assert_eq!(
            money("x", "100,000", false).unwrap().to_string(),
            "100000.00"
        );
        assert_eq!(
            money("x", " 94800.5 ", false).unwrap().to_string(),
            "94800.50"
        );
        assert_eq!(
            money("x", "-1200.00", true).unwrap().to_string(),
            "-1200.00"
        );
        assert_eq!(money("x", "0", false).unwrap().to_string(), "0.00");
        for bad in ["", "1.234", "1e5", "abc", "1.", ".5", "--1", "1 000"] {
            assert!(money("x", bad, true).is_err(), "{bad}");
        }
        assert!(money("x", "-5", false).is_err());
        assert!(money("x", "1234567890123", false).is_err());
    }

    #[test]
    fn a_limit_must_change() {
        assert!(limit_change(Some(d("100000.00")), d("100000.00")).is_err());
        assert!(limit_change(Some(d("100000.00")), d("130000.00")).is_ok());
        assert!(limit_change(None, d("0.00")).is_ok());
    }

    #[test]
    fn bands_must_add_up_to_the_balance() {
        let bands = ageing(
            d("94800.00"),
            Some(d("82400.00")),
            [None, Some(d("12400.00")), None, None],
        )
        .unwrap();
        assert_eq!(bands.overdue(), d("12400.00"));
        assert_eq!(bands.overdue_30_plus(), d("12400.00"));
        assert!(
            ageing(
                d("94800.00"),
                Some(d("80000.00")),
                [None, Some(d("12400.00")), None, None]
            )
            .is_err()
        );
        // Blank bands: the whole balance is not due; blank not-due: what the others leave.
        assert_eq!(
            ageing(d("500.00"), None, [None; 4]).unwrap().not_due,
            d("500.00")
        );
        let rest = ageing(d("500.00"), None, [Some(d("200.00")), None, None, None]).unwrap();
        assert_eq!(rest.not_due.to_string(), "300.00");
        assert!(
            ageing(
                d("0.00"),
                Some(d("5.00")),
                [Some(d("-5.00")), None, None, None]
            )
            .is_err()
        );
        // A customer in credit: not due is negative.
        assert!(ageing(d("-1000.00"), None, [None; 4]).is_ok());
    }

    #[test]
    fn a_balance_is_not_dated_in_the_future() {
        assert!(as_of(day(8), day(7)).is_err());
        assert!(as_of(day(7), day(7)).is_ok());
    }

    #[test]
    fn credit_position_is_exact() {
        let p = position(Some(d("100000.00")), Some(d("94800.00")), d("0.00"));
        assert_eq!(p.used.to_string(), "94800.00");
        assert_eq!(p.available.unwrap().to_string(), "5200.00");
        assert!(!p.over_limit);
        assert_eq!(p.used_percent.unwrap().to_string(), "94.8");

        let over = position(Some(d("50000.00")), Some(d("61200.00")), d("0.00"));
        assert_eq!(over.available.unwrap().to_string(), "-11200.00");
        assert!(over.over_limit);
        assert_eq!(over.used_percent.unwrap().to_string(), "122.4");

        let cash = position(None, None, d("0.00"));
        assert_eq!(cash.used.to_string(), "0.00");
        assert_eq!(cash.available, None);
        assert!(!cash.over_limit);
        assert_eq!(cash.used_percent, None);
    }
}
