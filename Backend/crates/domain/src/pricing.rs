//! Selling prices (products module phase 2, BD-04, BD-42).
//!
//! A SKU has a price per level (wholesale, retail) and per unit it is sold in, VAT-exclusive
//! KES with two decimal places, each in force from an effective date. Prices are checked
//! against the weighted-average landed cost (BD-07) and the approved pricing setting: a price
//! under cost × (1 + the minimum markup) needs the approver's explicit override, and a gross
//! margin under the setting's flag is shown, never refused.
//!
//! Percentages are computed on exact decimals and rounded half away from zero to two places
//! only for showing; every comparison uses the exact value.

use rust_decimal::{Decimal, RoundingStrategy};
use time::{Date, Duration};

use crate::catalogue::catalogue_enum;
use crate::costing::round_cost;
use crate::settings::{MarkupBasis, PriceRounding, PricingSettings, SettingsError};
use crate::shared::amount::PositiveAmount;

catalogue_enum!(
    /// A price level of the organization's price list. Both are selling prices, checked
    /// against the branch-selling minimum markup (BD-04). A main → branch transfer level
    /// arrives with transfers.
    PriceLevel, "level" {
        Wholesale => "wholesale",
        Retail => "retail",
    }
);

impl PriceLevel {
    /// The least markup on cost for this level, percent (BD-04).
    pub fn minimum_markup(self, settings: &PricingSettings) -> Decimal {
        match self {
            Self::Wholesale | Self::Retail => settings.min_markup_branch_selling,
        }
    }
}

/// Most prices one change request sets.
pub const MAX_LINES: usize = 20;
/// Furthest ahead a price change may take effect.
pub const MAX_DAYS_AHEAD: i64 = 366;

const HUNDRED: Decimal = Decimal::from_parts(100, 0, 0, false, 0);

fn invalid(field: &str, message: impl Into<String>) -> SettingsError {
    SettingsError {
        field: field.into(),
        message: message.into(),
    }
}

/// Up to the next cent: a minimum price is never shown below what it really is.
pub fn ceil_cents(value: Decimal) -> Decimal {
    let mut rounded = value.round_dp_with_strategy(2, RoundingStrategy::ToPositiveInfinity);
    rounded.rescale(2);
    rounded
}

/// A fraction as a percentage for showing: × 100, half away from zero to two places.
pub fn percent(fraction: Decimal) -> Decimal {
    let mut p =
        (fraction * HUNDRED).round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    p.rescale(2);
    p
}

/// The least price that meets `minimum` percent on `unit_cost`, up to the cent: a markup
/// on cost (cost × (1 + m)), or under the margin basis a margin on price (cost ÷ (1 − m)).
/// `None` when no price can meet it (a margin of 100% or more).
pub fn minimum_price(unit_cost: Decimal, minimum: Decimal, basis: MarkupBasis) -> Option<Decimal> {
    let m = minimum.checked_div(HUNDRED)?;
    match basis {
        MarkupBasis::Markup => unit_cost.checked_mul(Decimal::ONE + m),
        MarkupBasis::Margin if m < Decimal::ONE => unit_cost.checked_div(Decimal::ONE - m),
        MarkupBasis::Margin => None,
    }
    .map(ceil_cents)
}

/// A price set against the cost of the unit it is sold in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceCheck {
    /// Weighted-average cost × base units in the unit, 6 places; `None` without a cost.
    pub unit_cost: Option<Decimal>,
    /// `(price − cost) ÷ cost`, percent, 2 places.
    pub markup_percent: Option<Decimal>,
    /// Gross margin `(price − cost) ÷ price`, percent, 2 places.
    pub margin_percent: Option<Decimal>,
    /// cost × (1 + minimum markup), up to the cent; `None` without a cost or settings.
    pub minimum_price: Option<Decimal>,
    /// `None` when it cannot be checked: no cost, or no approved settings.
    pub below_minimum: Option<bool>,
    /// The margin is under the setting's flag; `None` when it cannot be checked.
    pub margin_flagged: Option<bool>,
}

impl PriceCheck {
    /// Approving needs an explicit override: the price is under the minimum, or the minimum
    /// cannot be checked because the SKU has no cost yet.
    pub fn needs_override(&self) -> bool {
        self.below_minimum != Some(false)
    }
}

/// Checks `price` of `base_quantity` base units at `level` against the weighted-average cost
/// per base unit and the pricing setting in force.
pub fn check(
    price: Decimal,
    average_cost: Option<Decimal>,
    base_quantity: i64,
    level: PriceLevel,
    settings: Option<&PricingSettings>,
) -> PriceCheck {
    // A zero average (only free goods ever received) is no cost: the price then needs the
    // below-minimum override like a SKU with no cost yet.
    let unit_cost = average_cost
        .filter(|a| *a > Decimal::ZERO)
        .and_then(|a| a.checked_mul(Decimal::from(base_quantity)))
        .map(round_cost);
    let markup = unit_cost.and_then(|c| crate::costing::markup(price, c));
    let margin = unit_cost.and_then(|c| crate::costing::margin(price, c));
    let minimum = match (unit_cost, settings) {
        (Some(c), Some(s)) => minimum_price(c, level.minimum_markup(s), s.markup_basis),
        _ => None,
    };
    let below_minimum = match (unit_cost, settings) {
        (Some(_), Some(_)) => Some(minimum.is_none_or(|m| price < m)),
        _ => None,
    };
    let margin_flagged = match (margin, settings) {
        (Some(m), Some(s)) => Some(m * HUNDRED < s.margin_flag_below),
        _ => None,
    };
    PriceCheck {
        unit_cost,
        markup_percent: markup.map(percent),
        margin_percent: margin.map(percent),
        minimum_price: minimum,
        below_minimum,
        margin_flagged,
    }
}

/// `(new − old) ÷ old`, percent; `None` without an old price.
pub fn change_percent(new: Decimal, old: Option<Decimal>) -> Option<Decimal> {
    let old = old.filter(|o| !o.is_zero())?;
    (new - old).checked_div(old).map(percent)
}

/// A price as typed: KES above zero in whole cents, excluding VAT. Returns the price as
/// typed and as rounded by the setting (BD-04), which is what is stored and shown.
pub fn price(
    field: &str,
    raw: &str,
    rounding: PriceRounding,
) -> Result<(Decimal, Decimal), SettingsError> {
    const MESSAGE: &str = "must be a price in KES above zero, excluding VAT, such as \"336.00\"";
    let typed = PositiveAmount::parse("price", raw)
        .map_err(|_| invalid(field, MESSAGE))?
        .value();
    if typed.normalize().scale() > 2 {
        return Err(invalid(field, "has at most 2 decimal places (cents)"));
    }
    let mut typed = typed;
    typed.rescale(2);
    let rounded = rounding.apply(typed);
    if rounded.is_zero() {
        return Err(invalid(
            field,
            "rounds to KES 0.00 under the approved rounding",
        ));
    }
    Ok((typed, rounded))
}

/// An effective date: today or later at every branch (`today` is the latest local date of
/// the organization's branches), and at most [`MAX_DAYS_AHEAD`] days ahead.
pub fn effective_from(field: &str, date: Date, today: Date) -> Result<Date, SettingsError> {
    if date < today {
        return Err(invalid(
            field,
            format!("must be today ({today}) or later: a price never takes effect in the past"),
        ));
    }
    if date > today + Duration::days(MAX_DAYS_AHEAD) {
        return Err(invalid(
            field,
            format!("must be at most {MAX_DAYS_AHEAD} days ahead"),
        ));
    }
    Ok(date)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Month;

    fn date(y: i32, m: u8, day: u8) -> Date {
        Date::from_calendar_date(y, Month::try_from(m).unwrap(), day).unwrap()
    }

    fn d(t: &str) -> Decimal {
        Decimal::from_str_exact(t).unwrap()
    }

    fn settings(basis: MarkupBasis) -> PricingSettings {
        PricingSettings {
            markup_basis: basis,
            min_markup_main_to_branch: d("2"),
            min_markup_branch_selling: d("10"),
            margin_flag_below: d("15"),
            rounding: PriceRounding::HalfUpWholeShilling,
        }
    }

    #[test]
    fn a_zero_average_cost_is_treated_as_no_cost() {
        // Only free goods ever received: any price must need the below-minimum override.
        let s = settings(MarkupBasis::Markup);
        let c = check(
            d("1.00"),
            Some(d("0")),
            100,
            PriceLevel::Wholesale,
            Some(&s),
        );
        assert_eq!(c.unit_cost, None);
        assert!(c.needs_override());
    }

    #[test]
    fn a_price_is_checked_against_the_cost_of_its_unit() {
        // 2.48 per tablet, a box of 100: cost 248.00, minimum 272.80 (10% markup).
        let s = settings(MarkupBasis::Markup);
        let c = check(
            d("320.00"),
            Some(d("2.48")),
            100,
            PriceLevel::Wholesale,
            Some(&s),
        );
        assert_eq!(c.unit_cost, Some(d("248.000000")));
        assert_eq!(
            c.minimum_price.map(|m| m.to_string()),
            Some("272.80".into())
        );
        assert_eq!(c.below_minimum, Some(false));
        assert_eq!(
            c.markup_percent.map(|m| m.to_string()),
            Some("29.03".into())
        );
        assert_eq!(
            c.margin_percent.map(|m| m.to_string()),
            Some("22.50".into())
        );
        assert_eq!(c.margin_flagged, Some(false));
        assert!(!c.needs_override());

        // One cent under the minimum is under it; the margin of 9.09% is flagged.
        let c = check(
            d("272.79"),
            Some(d("2.48")),
            100,
            PriceLevel::Retail,
            Some(&s),
        );
        assert_eq!(c.below_minimum, Some(true));
        assert_eq!(c.margin_flagged, Some(true));
        assert!(c.needs_override());
        assert_eq!(
            check(
                d("272.80"),
                Some(d("2.48")),
                100,
                PriceLevel::Retail,
                Some(&s)
            )
            .below_minimum,
            Some(false)
        );

        // Without a cost nothing can be checked, and approving needs the override.
        let c = check(d("320.00"), None, 100, PriceLevel::Wholesale, Some(&s));
        assert_eq!(
            (c.unit_cost, c.below_minimum, c.margin_flagged),
            (None, None, None)
        );
        assert!(c.needs_override());
        // Without settings the figures show but nothing is checked.
        let c = check(
            d("320.00"),
            Some(d("2.48")),
            100,
            PriceLevel::Wholesale,
            None,
        );
        assert_eq!((c.minimum_price, c.below_minimum), (None, None));
        assert!(c.margin_percent.is_some());
    }

    #[test]
    fn the_minimum_follows_the_basis_and_rounds_up() {
        // KES 100: 10% markup = 110.00, 10% margin = 111.11… → 111.12 (never below).
        assert_eq!(
            minimum_price(d("100"), d("10"), MarkupBasis::Markup)
                .unwrap()
                .to_string(),
            "110.00"
        );
        assert_eq!(
            minimum_price(d("100"), d("10"), MarkupBasis::Margin)
                .unwrap()
                .to_string(),
            "111.12"
        );
        assert_eq!(minimum_price(d("100"), d("100"), MarkupBasis::Margin), None);
        assert_eq!(ceil_cents(d("10.001")).to_string(), "10.01");
    }

    #[test]
    fn prices_are_whole_cents_and_rounded_by_the_setting() {
        let whole = PriceRounding::HalfUpWholeShilling;
        let (typed, rounded) = price("lines[0].price", "335.50", whole).unwrap();
        assert_eq!(
            (typed.to_string(), rounded.to_string()),
            ("335.50".into(), "336.00".into())
        );
        let (_, cents) = price("p", "42", PriceRounding::HalfUpCent).unwrap();
        assert_eq!(cents.to_string(), "42.00");
        for bad in ["0", "-1", "1e3", "12.345", "abc", ""] {
            assert_eq!(
                price("lines[1].price", bad, whole).unwrap_err().field,
                "lines[1].price"
            );
        }
        assert!(price("p", "0.40", whole).is_err(), "rounds to zero");
    }

    #[test]
    fn changes_and_dates() {
        assert_eq!(
            change_percent(d("336.00"), Some(d("320.00"))).map(|c| c.to_string()),
            Some("5.00".into())
        );
        assert_eq!(change_percent(d("336.00"), None), None);
        let today = date(2026, 12, 6);
        assert!(effective_from("effective_from", today, today).is_ok());
        assert!(effective_from("effective_from", date(2026, 12, 5), today).is_err());
        assert!(effective_from("effective_from", date(2027, 12, 8), today).is_err());
    }
}
