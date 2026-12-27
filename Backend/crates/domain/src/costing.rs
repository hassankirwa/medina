//! Inventory costing (BD-07): moving weighted-average landed cost per SKU base unit, one
//! cost pool per organization, moved when a goods receipt posts or is reversed.
//!
//! Money is exact: goods values and charges are whole cents, a cost per base unit keeps
//! [`COST_SCALE`] decimal places, rounded half away from zero. Display rounding (to cents or
//! whole shillings) is the reader's business, never stored.

use rust_decimal::{Decimal, RoundingStrategy};

use crate::catalogue::catalogue_enum;
use crate::shared::amount::PositiveAmount;

/// Decimal places of a cost per base unit (`numeric(20, 6)` columns).
pub const COST_SCALE: u32 = 6;
/// Decimal places of a money amount: cents.
pub const MONEY_SCALE: u32 = 2;

catalogue_enum!(
    /// What moved a SKU's average cost.
    CostChangeKind, "kind" {
        Receipt => "receipt",
        ReceiptReversal => "receipt_reversal",
    }
);

catalogue_enum!(
    /// An extra cost of bringing goods to the store (BD-07, IAS 2). Storage is never one.
    LandedCostKind, "kind" {
        Freight => "freight",
        Duty => "duty",
        Idf => "idf",
        Rdl => "rdl",
        Clearing => "clearing",
        Other => "other",
    }
);

/// Most extra landed costs on one receipt.
pub const MAX_CHARGES: usize = 20;

/// A KES amount above zero in whole cents, such as a price or a charge, excluding VAT.
pub fn money(field: &'static str, raw: &str) -> Result<Decimal, (&'static str, &'static str)> {
    const MESSAGE: &str = "must be an amount in KES above zero, such as \"1250.50\"";
    let value = PositiveAmount::parse(field, raw)
        .map_err(|_| (field, MESSAGE))?
        .value();
    if value.scale() > MONEY_SCALE {
        return Err((field, "has at most 2 decimal places (cents)"));
    }
    Ok(value)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CostingError {
    /// Extra landed costs are spread by value; a receipt with nothing of value cannot take them.
    #[error("the receipt's goods have no value to spread landed costs over")]
    NoValueToSpread,
    #[error("a costed line needs a base quantity above zero")]
    NoQuantity,
    #[error("the amount is too large to cost")]
    Overflow,
}

/// Half away from zero to [`COST_SCALE`] places, always printed with all of them.
///
/// rust_decimal divides to 28 significant digits before this rounding. A quotient of the
/// amounts here (at most 12 integer digits, a divisor below 10^13) is either exact in 28
/// digits or further from a rounding midpoint than the truncated digits, so the double
/// rounding never changes the result.
pub fn round_cost(value: Decimal) -> Decimal {
    let mut rounded =
        value.round_dp_with_strategy(COST_SCALE, RoundingStrategy::MidpointAwayFromZero);
    rounded.rescale(COST_SCALE);
    rounded
}

/// Half away from zero to whole cents.
pub fn round_money(value: Decimal) -> Decimal {
    let mut rounded =
        value.round_dp_with_strategy(MONEY_SCALE, RoundingStrategy::MidpointAwayFromZero);
    rounded.rescale(MONEY_SCALE);
    rounded
}

/// One receipt line to cost: what the supplier charged for it (ex-VAT, net of discounts,
/// whole cents) and how many base units it brought, bonus included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CostLine {
    pub goods_value: Decimal,
    pub base_quantity: i64,
}

/// What one receipt line costs once landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineCost {
    pub goods_value: Decimal,
    /// Its share of the receipt's extra landed costs, whole cents.
    pub charges: Decimal,
    /// Its share of the VAT on those costs that cannot be claimed back (its goods are exempt or
    /// not classified; plan `finance-revision` 10B), whole cents. Zero otherwise.
    pub unrecoverable_vat: Decimal,
    /// `goods_value + charges + unrecoverable_vat`.
    pub landed_value: Decimal,
    /// `landed_value / base_quantity`, to [`COST_SCALE`] places.
    pub unit_cost: Decimal,
}

/// Spreads `charges` (whole cents) over `lines` by goods value, in whole cents, so the shares
/// add up to exactly `charges`: each line gets its share rounded down, and the cents left over
/// go one each to the largest remainders (the earlier line on a tie). Free goods (bonus)
/// count in the base quantity at no value, which lowers the unit cost: a discount in kind.
pub fn landed_costs(lines: &[CostLine], charges: Decimal) -> Result<Vec<LineCost>, CostingError> {
    landed_costs_with_vat(lines, charges, Decimal::ZERO, &[])
}

/// [`landed_costs`], plus the VAT charged on those costs (`vat`, whole cents). The VAT is
/// spread the same way, by goods value; a line whose VAT is recoverable (`recoverable[i]`,
/// taxed goods) leaves its share out of the cost, any other line adds it (plan
/// `finance-revision` 10B: exempt goods bought for 100,000 with 5,000 transport and 800 VAT
/// cost 105,800). A missing flag counts as not recoverable.
pub fn landed_costs_with_vat(
    lines: &[CostLine],
    charges: Decimal,
    vat: Decimal,
    recoverable: &[bool],
) -> Result<Vec<LineCost>, CostingError> {
    if lines.iter().any(|l| l.base_quantity <= 0) {
        return Err(CostingError::NoQuantity);
    }
    let values: Vec<Decimal> = lines.iter().map(|l| l.goods_value).collect();
    let shares = spread(&values, charges)?;
    let vat_shares = spread(&values, vat)?;
    lines
        .iter()
        .zip(shares)
        .zip(vat_shares)
        .enumerate()
        .map(|(i, ((l, share), vat_share))| {
            let unrecoverable_vat = if recoverable.get(i).copied().unwrap_or(false) {
                Decimal::ZERO
            } else {
                vat_share
            };
            let landed_value = l
                .goods_value
                .checked_add(share)
                .and_then(|v| v.checked_add(unrecoverable_vat))
                .ok_or(CostingError::Overflow)?;
            let unit_cost = landed_value
                .checked_div(Decimal::from(l.base_quantity))
                .map(round_cost)
                .ok_or(CostingError::Overflow)?;
            Ok(LineCost {
                goods_value: l.goods_value,
                charges: share,
                unrecoverable_vat,
                landed_value,
                unit_cost,
            })
        })
        .collect()
}

/// Spreads `amount` (whole cents) over `values` in proportion, in whole cents adding up to
/// exactly `amount`: each share rounded down, the cents left over one each to the largest
/// remainders (the earlier on a tie).
fn spread(values: &[Decimal], amount: Decimal) -> Result<Vec<Decimal>, CostingError> {
    let mut shares = vec![Decimal::ZERO; values.len()];
    if amount.is_zero() {
        return Ok(shares);
    }
    let total = values
        .iter()
        .try_fold(Decimal::ZERO, |sum, v| sum.checked_add(*v))
        .ok_or(CostingError::Overflow)?;
    if total.is_zero() {
        return Err(CostingError::NoValueToSpread);
    }
    let cent = Decimal::new(1, MONEY_SCALE);
    let mut remainders = Vec::with_capacity(values.len());
    let mut given = Decimal::ZERO;
    for (i, v) in values.iter().enumerate() {
        let exact = amount
            .checked_mul(*v)
            .and_then(|x| x.checked_div(total))
            .ok_or(CostingError::Overflow)?;
        let floor = exact.round_dp_with_strategy(MONEY_SCALE, RoundingStrategy::ToZero);
        shares[i] = floor;
        given += floor;
        remainders.push((exact - floor, i));
    }
    // Largest remainder first; equal remainders keep line order.
    remainders.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut left = amount - given;
    for (_, i) in remainders {
        if left <= Decimal::ZERO {
            break;
        }
        shares[i] += cent;
        left -= cent;
    }
    Ok(shares)
}

/// The organization's average cost of a SKU after a receipt of `quantity` base units worth
/// `value` (landed, exact):
///
/// `(on_hand_before × average + value) / (on_hand_before + quantity)`
///
/// With no stock before (zero or below) or no average yet, the receipt's own cost is the new
/// average: stock that came in without a cost takes the first known one.
pub fn average_after_receipt(
    on_hand_before: i64,
    average: Option<Decimal>,
    quantity: i64,
    value: Decimal,
) -> Result<Decimal, CostingError> {
    if quantity <= 0 {
        return Err(CostingError::NoQuantity);
    }
    let receipt_cost = || {
        value
            .checked_div(Decimal::from(quantity))
            .map(round_cost)
            .ok_or(CostingError::Overflow)
    };
    let Some(average) = average else {
        return receipt_cost();
    };
    if on_hand_before <= 0 {
        // Free goods alone (bonus, value zero) are no evidence of cost: keep the last known
        // average rather than dropping it to zero (review 2026-12-06).
        if value.is_zero() {
            return Ok(average);
        }
        return receipt_cost();
    }
    Decimal::from(on_hand_before)
        .checked_mul(average)
        .and_then(|held| held.checked_add(value))
        .and_then(|sum| sum.checked_div(Decimal::from(on_hand_before + quantity)))
        .map(round_cost)
        .ok_or(CostingError::Overflow)
}

/// How a reversal moved the average.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reversal {
    pub average: Decimal,
    /// The value taken out: the receipt's own value, or `quantity × average` when that was
    /// all that could be taken (see [`average_after_reversal`]).
    pub value_removed: Decimal,
    /// The receipt's value was taken out (`true`), or the stock left at the average (`false`).
    pub at_receipt_value: bool,
}

/// The average after reversing a receipt of `quantity` base units worth `value`, with
/// `on_hand_before` base units held just before the reversal (the receipt's units included):
///
/// `(on_hand_before × average − value) / (on_hand_before − quantity)`
///
/// The receipt's contribution is taken out at its own value. Two cases cannot do that and
/// take the units out at the current average instead, which leaves the average unchanged:
/// nothing would remain (no stock to carry an average), or the result would be negative
/// (stock issued since the receipt already carried part of its value out at the average).
pub fn average_after_reversal(
    on_hand_before: i64,
    average: Decimal,
    quantity: i64,
    value: Decimal,
) -> Result<Reversal, CostingError> {
    if quantity <= 0 {
        return Err(CostingError::NoQuantity);
    }
    let at_average = || {
        Decimal::from(quantity)
            .checked_mul(average)
            .map(|removed| Reversal {
                average,
                value_removed: removed,
                at_receipt_value: false,
            })
            .ok_or(CostingError::Overflow)
    };
    let remaining = on_hand_before - quantity;
    if remaining <= 0 {
        return at_average();
    }
    let held = Decimal::from(on_hand_before)
        .checked_mul(average)
        .ok_or(CostingError::Overflow)?;
    let left = held.checked_sub(value).ok_or(CostingError::Overflow)?;
    if left.is_sign_negative() {
        return at_average();
    }
    let average = left
        .checked_div(Decimal::from(remaining))
        .map(round_cost)
        .ok_or(CostingError::Overflow)?;
    Ok(Reversal {
        average,
        value_removed: value,
        at_receipt_value: true,
    })
}

/// Gross margin on price, `(price − cost) / price`, as a fraction; `None` at a zero price.
pub fn margin(price: Decimal, cost: Decimal) -> Option<Decimal> {
    if price.is_zero() {
        return None;
    }
    (price - cost).checked_div(price)
}

/// Markup on cost, `(price − cost) / cost`, as a fraction; `None` at a zero cost.
pub fn markup(price: Decimal, cost: Decimal) -> Option<Decimal> {
    if cost.is_zero() {
        return None;
    }
    (price - cost).checked_div(cost)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Decimal {
        Decimal::from_str_exact(text).unwrap()
    }

    #[test]
    fn vat_on_costs_of_exempt_goods_is_cost() {
        // Plan finance-revision 10B: exempt goods 100,000, transport 5,000 + 800 VAT.
        let exempt = landed_costs_with_vat(
            &[line("100000.00", 1000)],
            d("5000.00"),
            d("800.00"),
            &[false],
        )
        .unwrap();
        assert_eq!(exempt[0].landed_value, d("105800.00"));
        assert_eq!(exempt[0].unrecoverable_vat, d("800.00"));
        // Taxed goods: the VAT is claimed back, not cost.
        let taxed = landed_costs_with_vat(
            &[line("100000.00", 1000)],
            d("5000.00"),
            d("800.00"),
            &[true],
        )
        .unwrap();
        assert_eq!(taxed[0].landed_value, d("105000.00"));
        // Both on one delivery: the VAT is shared like the transport.
        let mixed = landed_costs_with_vat(
            &[line("75000.00", 10), line("25000.00", 10)],
            d("5000.00"),
            d("800.00"),
            &[false, true],
        )
        .unwrap();
        assert_eq!(
            (
                mixed[0].charges,
                mixed[0].unrecoverable_vat,
                mixed[1].unrecoverable_vat
            ),
            (d("3750.00"), d("600.00"), d("0"))
        );
    }

    fn line(value: &str, base: i64) -> CostLine {
        CostLine {
            goods_value: d(value),
            base_quantity: base,
        }
    }

    #[test]
    fn free_goods_into_empty_stock_keep_the_last_known_average() {
        // Bonus-only receipt (value zero) after stock ran out: the average stays 12.50.
        assert_eq!(
            average_after_receipt(0, Some(d("12.5")), 50, d("0")),
            Ok(d("12.5"))
        );
        // With stock on hand, free goods dilute the average as usual: 100 at 12.50 + 25 free.
        assert_eq!(
            average_after_receipt(100, Some(d("12.5")), 25, d("0")),
            Ok(d("10"))
        );
    }

    #[test]
    fn charges_are_spread_by_value_to_the_cent() {
        // 100.00 of freight over three lines worth 1:1:1 leaves one cent over: it goes to
        // the first line (equal remainders keep line order).
        let costs = landed_costs(
            &[line("300.00", 30), line("300.00", 30), line("300.00", 30)],
            d("100.00"),
        )
        .unwrap();
        let charges: Vec<_> = costs.iter().map(|c| c.charges.to_string()).collect();
        assert_eq!(charges, ["33.34", "33.33", "33.33"]);
        assert_eq!(
            costs.iter().map(|c| c.charges).sum::<Decimal>(),
            d("100.00")
        );
        assert_eq!(costs[0].landed_value, d("333.34"));
        // 333.34 / 30 = 11.111333…
        assert_eq!(costs[0].unit_cost.to_string(), "11.111333");
        assert_eq!(costs[1].unit_cost.to_string(), "11.111000");

        // Largest remainder wins the spare cent: 10.00 over 1:2 → 3.333… and 6.666….
        let costs = landed_costs(&[line("100.00", 1), line("200.00", 1)], d("10.00")).unwrap();
        assert_eq!(costs[0].charges, d("3.33"));
        assert_eq!(costs[1].charges, d("6.67"));
    }

    #[test]
    fn bonus_lowers_the_unit_cost_and_value_free_lines_take_no_charge() {
        // 10 boxes of 30 at 1,250.00 plus 2 free boxes: 12,500.00 over 360 base units.
        let costs = landed_costs(&[line("12500.00", 360), line("0", 60)], d("0")).unwrap();
        assert_eq!(costs[0].unit_cost.to_string(), "34.722222");
        assert_eq!(costs[1].unit_cost, Decimal::ZERO);
        let costs = landed_costs(&[line("12500.00", 360), line("0", 60)], d("50.00")).unwrap();
        assert_eq!(costs[1].charges, Decimal::ZERO);
        assert_eq!(costs[0].charges, d("50.00"));
        assert_eq!(
            landed_costs(&[line("0", 60)], d("1.00")),
            Err(CostingError::NoValueToSpread)
        );
        assert_eq!(
            landed_costs(&[line("1.00", 0)], d("0")),
            Err(CostingError::NoQuantity)
        );
    }

    #[test]
    fn the_average_moves_with_each_receipt() {
        // A first receipt sets it.
        let a = average_after_receipt(0, None, 100, d("1000.00")).unwrap();
        assert_eq!(a, d("10.000000"));
        // (100 × 10 + 50 × 13) / 150 = 11.
        let b = average_after_receipt(100, Some(a), 50, d("650.00")).unwrap();
        assert_eq!(b, d("11"));
        // (150 × 11 + 7 × 12.34) / 157 = 1736.38 / 157 = 11.059745222…
        let c = average_after_receipt(150, Some(b), 7, d("86.38")).unwrap();
        assert_eq!(c.to_string(), "11.059745");
        // Stock gone (or below zero): the receipt's own cost.
        assert_eq!(
            average_after_receipt(0, Some(c), 3, d("10.00")).unwrap(),
            d("3.333333")
        );
        assert_eq!(
            average_after_receipt(-5, Some(c), 3, d("20.00")).unwrap(),
            d("6.666667")
        );
        // Stock without a cost takes the first known one.
        assert_eq!(
            average_after_receipt(40, None, 10, d("25.00")).unwrap(),
            d("2.5")
        );
        assert_eq!(
            average_after_receipt(0, None, 0, d("1")),
            Err(CostingError::NoQuantity)
        );
    }

    #[test]
    fn awkward_factors_stay_exact() {
        // Cartons of 24 bottles of 100 mL at 3,999.99: a carton is 2,400 base units (mL).
        // 7 cartons and 0.07 of freight = 28,000.00 over 16,800 mL = 1.6666… → 1.666667.
        let costs = landed_costs(&[line("27999.93", 16_800)], d("0.07")).unwrap();
        assert_eq!(costs[0].landed_value, d("28000.00"));
        assert_eq!(costs[0].unit_cost.to_string(), "1.666667");
        // Exactly halfway rounds away from zero: 0.0000005 → 0.000001.
        assert_eq!(round_cost(d("0.0000005")), d("0.000001"));
        assert_eq!(round_cost(d("2.4999995")), d("2.500000"));
        // 1/3 of a shilling per unit, three times: the average never drifts.
        let mut avg = None;
        let mut held = 0;
        for _ in 0..3 {
            avg = Some(average_after_receipt(held, avg, 3, d("1.00")).unwrap());
            held += 3;
        }
        assert_eq!(avg, Some(d("0.333333")));
    }

    #[test]
    fn a_reversal_takes_its_receipt_back_out() {
        // 100 at 10, then 50 at 13 → 11. Reversing the 50 restores 10.
        let r = average_after_reversal(150, d("11"), 50, d("650.00")).unwrap();
        assert_eq!(r.average, d("10"));
        assert!(r.at_receipt_value);
        assert_eq!(r.value_removed, d("650.00"));
        // Nothing would remain: the average stays.
        let r = average_after_reversal(50, d("13"), 50, d("650.00")).unwrap();
        assert_eq!((r.average, r.at_receipt_value), (d("13"), false));
        assert_eq!(r.value_removed, d("650"));
        // Most of the stock was issued since: taking 1,000.00 out of 15 × 10 would go below
        // zero, so the 10 units leave at the average.
        let r = average_after_reversal(15, d("10"), 10, d("1000.00")).unwrap();
        assert_eq!((r.average, r.at_receipt_value), (d("10"), false));
        // An awkward remainder rounds once: (157 × 11.059745 − 86.38) / 150 = 10.99999976…
        let r = average_after_reversal(157, d("11.059745"), 7, d("86.38")).unwrap();
        assert_eq!(r.average.to_string(), "11.000000");
    }

    #[test]
    fn margin_and_markup_are_on_price_and_on_cost() {
        assert_eq!(
            margin(d("110"), d("100")).map(round_cost),
            Some(d("0.090909"))
        );
        assert_eq!(markup(d("110"), d("100")), Some(d("0.1")));
        assert_eq!(margin(d("0"), d("1")), None);
        assert_eq!(markup(d("1"), d("0")), None);
    }
}
