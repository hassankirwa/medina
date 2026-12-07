//! Selling prices (products module phase 2, BD-04, BD-42, BD-44).
//!
//! A SKU has a price per level (wholesale, retail) and per unit it is sold in, VAT-exclusive
//! KES with two decimal places, each in force from an effective date. A price is on the
//! organization list or on one branch's own list; a branch without its own price sells at
//! the organization price.
//!
//! Prices are checked against two costs (BD-20, BD-23, BD-44):
//! - the **seller's cost** of the unit, for markup, margin and the margin flag: the
//!   weighted-average landed cost (BD-07) for the organization list, the branch cost for a
//!   branch price;
//! - the **branch cost**, which the minimum is applied to: what a branch pays the main
//!   warehouse, cost × (1 + transfer markup). An organization price must meet it too,
//!   because every branch without its own price inherits it.
//!
//! A price under branch cost × (1 + the branch-selling markup) needs the approver's explicit
//! override, and a gross margin under the setting's flag is shown, never refused.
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
    /// A price level of a price list. Both are selling prices, checked against the branch
    /// minimum (BD-04, BD-44).
    PriceLevel, "level" {
        Wholesale => "wholesale",
        Retail => "retail",
    }
);

/// Most prices a change request made on one product's page sets.
pub const MAX_LINES: usize = 20;
/// Most prices an imported, multi-product change request sets (BD-45).
pub const MAX_IMPORT_LINES: usize = 5_000;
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

/// `cost` raised by `percent` on the basis: a markup on cost (cost × (1 + m)), or under the
/// margin basis a margin on price (cost ÷ (1 − m)). Exact; `None` when nothing can meet it
/// (a margin of 100% or more).
fn raise(cost: Decimal, percent: Decimal, basis: MarkupBasis) -> Option<Decimal> {
    let m = percent.checked_div(HUNDRED)?;
    match basis {
        MarkupBasis::Markup => cost.checked_mul(Decimal::ONE + m),
        MarkupBasis::Margin if m < Decimal::ONE => cost.checked_div(Decimal::ONE - m),
        MarkupBasis::Margin => None,
    }
}

/// The least price that meets `minimum` percent on `unit_cost`, up to the cent: a markup
/// on cost (cost × (1 + m)), or under the margin basis a margin on price (cost ÷ (1 − m)).
/// `None` when no price can meet it (a margin of 100% or more).
pub fn minimum_price(unit_cost: Decimal, minimum: Decimal, basis: MarkupBasis) -> Option<Decimal> {
    raise(unit_cost, minimum, basis).map(ceil_cents)
}

/// The cost of one sale unit: average cost per base unit × base units in it, 6 places.
/// `None` without a cost; a zero average (only free goods ever received) is no cost, so the
/// price then needs the below-minimum override like a SKU with no cost yet.
pub fn unit_cost(average_cost: Option<Decimal>, base_quantity: i64) -> Option<Decimal> {
    average_cost
        .filter(|a| *a > Decimal::ZERO)
        .and_then(|a| a.checked_mul(Decimal::from(base_quantity)))
        .map(round_cost)
}

/// What a branch pays the main warehouse for a unit costing `unit_cost` (BD-20): the
/// transfer price, cost raised by the transfer markup on the setting's basis, 6 places.
/// KES 248.00 at 2% markup: 252.96.
pub fn transfer_cost(unit_cost: Decimal, settings: &PricingSettings) -> Option<Decimal> {
    raise(
        unit_cost,
        settings.min_markup_main_to_branch,
        settings.markup_basis,
    )
    .map(round_cost)
}

/// Who sells at a price, which decides the costs it is checked against (BD-44).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seller {
    /// The organization list: sold at the main warehouse, so its markup and margin are on
    /// the organization cost, and inherited by every branch without its own price, so it
    /// must meet the branch minimum.
    Organization,
    /// A branch: markup, margin and minimum are all on the branch cost.
    Branch,
}

/// The costs one sale unit's price is checked against.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CostBasis {
    /// The seller's cost of the unit (markup, margin, margin flag); `None` without a cost.
    pub cost: Option<Decimal>,
    /// The branch cost the minimum is applied to; `None` without a cost or settings.
    pub branch_cost: Option<Decimal>,
}

impl CostBasis {
    /// From the cost of the unit to the organization: a branch's cost is the transfer price
    /// of today's average, unless it keeps its own (`with_branch_cost`, ADR 0014).
    pub fn new(
        seller: Seller,
        unit_cost: Option<Decimal>,
        settings: Option<&PricingSettings>,
    ) -> Self {
        let branch_cost = unit_cost
            .zip(settings)
            .and_then(|(c, s)| transfer_cost(c, s));
        match seller {
            Seller::Organization => Self {
                cost: unit_cost,
                branch_cost,
            },
            Seller::Branch => Self {
                cost: branch_cost,
                branch_cost,
            },
        }
    }
}

impl CostBasis {
    /// At a branch that keeps its own cost (ADR 0014): `own`, the branch's moving average of
    /// what it received for the unit, replaces the default transfer price of today's average.
    /// The organization list keeps the default: it is checked on the company's cost.
    pub fn with_branch_cost(self, seller: Seller, own: Option<Decimal>) -> Self {
        match (seller, own) {
            (Seller::Branch, Some(own)) => Self {
                cost: Some(own),
                branch_cost: Some(own),
            },
            _ => self,
        }
    }
}

/// A price set against the costs of the unit it is sold in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceCheck {
    /// The seller's cost of the unit, 6 places; `None` without a cost.
    pub unit_cost: Option<Decimal>,
    /// The branch cost the minimum is applied to, 6 places; `None` without a cost or
    /// settings.
    pub branch_cost: Option<Decimal>,
    /// `(price − cost) ÷ cost`, percent, 2 places.
    pub markup_percent: Option<Decimal>,
    /// Gross margin `(price − cost) ÷ price`, percent, 2 places.
    pub margin_percent: Option<Decimal>,
    /// Branch cost × (1 + the branch-selling markup), up to the cent; `None` without a cost
    /// or settings.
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

/// Checks `price` against `costs` and the pricing setting in force.
pub fn check(price: Decimal, costs: CostBasis, settings: Option<&PricingSettings>) -> PriceCheck {
    let markup = costs.cost.and_then(|c| crate::costing::markup(price, c));
    let margin = costs.cost.and_then(|c| crate::costing::margin(price, c));
    let minimum = costs
        .branch_cost
        .zip(settings)
        .and_then(|(c, s)| minimum_price(c, s.min_markup_branch_selling, s.markup_basis));
    let below_minimum = match (costs.branch_cost, settings) {
        (Some(_), Some(_)) => Some(minimum.is_none_or(|m| price < m)),
        _ => None,
    };
    let margin_flagged = match (margin, settings) {
        (Some(m), Some(s)) => Some(m * HUNDRED < s.margin_flag_below),
        _ => None,
    };
    PriceCheck {
        unit_cost: costs.cost,
        branch_cost: costs.branch_cost,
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

    fn org(average: &str, base: i64, s: Option<&PricingSettings>) -> CostBasis {
        CostBasis::new(Seller::Organization, unit_cost(Some(d(average)), base), s)
    }

    fn branch(average: &str, base: i64, s: Option<&PricingSettings>) -> CostBasis {
        CostBasis::new(Seller::Branch, unit_cost(Some(d(average)), base), s)
    }

    #[test]
    fn a_branch_with_its_own_cost_is_checked_on_it_and_the_organization_list_is_not() {
        // A branch received at 252.96 a box, then more at a higher cost: 260.00 is its cost,
        // so its minimum is 286.00, not 278.26 from today's company average of 248.
        let s = settings(MarkupBasis::Markup);
        let own = Some(d("260.000000"));
        let b = branch("2.48", 100, Some(&s)).with_branch_cost(Seller::Branch, own);
        let c = check(d("280.00"), b, Some(&s));
        assert_eq!(
            c.minimum_price.map(|m| m.to_string()),
            Some("286.00".into())
        );
        assert_eq!(c.below_minimum, Some(true));
        let o = org("2.48", 100, Some(&s)).with_branch_cost(Seller::Organization, own);
        assert_eq!(o, org("2.48", 100, Some(&s)));
        let none = branch("2.48", 100, Some(&s)).with_branch_cost(Seller::Branch, None);
        assert_eq!(none, branch("2.48", 100, Some(&s)));
    }

    #[test]
    fn a_zero_average_cost_is_treated_as_no_cost() {
        // Only free goods ever received: any price must need the below-minimum override.
        let s = settings(MarkupBasis::Markup);
        let c = check(d("1.00"), org("0", 100, Some(&s)), Some(&s));
        assert_eq!((c.unit_cost, c.branch_cost), (None, None));
        assert!(c.needs_override());
    }

    #[test]
    fn the_branch_pays_the_transfer_price_and_sells_at_least_ten_percent_on_it() {
        // BD-23: KES 100 → 102.00 → 112.20 with markup.
        let s = settings(MarkupBasis::Markup);
        assert_eq!(
            transfer_cost(d("100"), &s).unwrap().to_string(),
            "102.000000"
        );
        let c = check(d("112.20"), branch("1", 100, Some(&s)), Some(&s));
        assert_eq!(
            c.minimum_price.map(|m| m.to_string()),
            Some("112.20".into())
        );
        assert_eq!(c.below_minimum, Some(false));

        // Panadol, a box of 100 at 2.48: transfer 252.96, minimum 278.256 → 278.26.
        let c = check(d("290.00"), branch("2.48", 100, Some(&s)), Some(&s));
        assert_eq!(
            c.unit_cost.map(|m| m.to_string()),
            Some("252.960000".into())
        );
        assert_eq!(c.branch_cost, c.unit_cost);
        assert_eq!(
            c.minimum_price.map(|m| m.to_string()),
            Some("278.26".into())
        );
        assert_eq!(c.below_minimum, Some(false));
        // 12.77% margin on the branch cost: flagged, never refused.
        assert_eq!(
            c.margin_percent.map(|m| m.to_string()),
            Some("12.77".into())
        );
        assert_eq!(c.margin_flagged, Some(true));
        assert_eq!(
            check(d("278.25"), branch("2.48", 100, Some(&s)), Some(&s)).below_minimum,
            Some(true)
        );
        // A strip of 10: cost 25.296, minimum 27.8256 → 27.83; 27.50 needs the override.
        let c = check(d("27.50"), branch("2.48", 10, Some(&s)), Some(&s));
        assert_eq!(c.minimum_price.map(|m| m.to_string()), Some("27.83".into()));
        assert!(c.needs_override());
    }

    #[test]
    fn an_organization_price_earns_on_cost_and_meets_the_branch_minimum() {
        // Its margin is the company's (on 248.00), but every branch without its own price
        // inherits it, so its minimum is the branch's 278.26, not 248.00 × 1.10 = 272.80.
        let s = settings(MarkupBasis::Markup);
        let c = check(d("320.00"), org("2.48", 100, Some(&s)), Some(&s));
        assert_eq!(c.unit_cost, Some(d("248.000000")));
        assert_eq!(
            c.branch_cost.map(|m| m.to_string()),
            Some("252.960000".into())
        );
        assert_eq!(
            c.minimum_price.map(|m| m.to_string()),
            Some("278.26".into())
        );
        assert_eq!(
            c.markup_percent.map(|m| m.to_string()),
            Some("29.03".into())
        );
        assert_eq!(
            c.margin_percent.map(|m| m.to_string()),
            Some("22.50".into())
        );
        assert_eq!(
            (c.below_minimum, c.margin_flagged),
            (Some(false), Some(false))
        );
        assert!(!c.needs_override());
        assert!(check(d("275.00"), org("2.48", 100, Some(&s)), Some(&s)).needs_override());

        // Without a cost nothing can be checked, and approving needs the override.
        let none = CostBasis::new(Seller::Organization, None, Some(&s));
        let c = check(d("320.00"), none, Some(&s));
        assert_eq!(
            (c.unit_cost, c.below_minimum, c.margin_flagged),
            (None, None, None)
        );
        assert!(c.needs_override());
        // Without settings the company figures show but nothing is checked.
        let c = check(d("320.00"), org("2.48", 100, None), None);
        assert_eq!(
            (c.branch_cost, c.minimum_price, c.below_minimum),
            (None, None, None)
        );
        assert!(c.margin_percent.is_some());
    }

    #[test]
    fn under_the_margin_basis_both_steps_are_margins() {
        // 100 ÷ 0.98 = 102.040816…; ÷ 0.90 = 113.378684… → 113.38.
        let s = settings(MarkupBasis::Margin);
        let c = check(d("113.38"), branch("1", 100, Some(&s)), Some(&s));
        assert_eq!(
            c.branch_cost.map(|m| m.to_string()),
            Some("102.040816".into())
        );
        assert_eq!(
            c.minimum_price.map(|m| m.to_string()),
            Some("113.38".into())
        );
        assert_eq!(c.below_minimum, Some(false));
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
