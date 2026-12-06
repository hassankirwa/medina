//! Main → branch stock transfers (ADR 0014; plan `branch-pricing` phase 3). Pure rules only.
//!
//! A transfer is requested at the receiving branch (or for it), approved by a head of the
//! supplying site who neither requested nor submitted it, dispatched by the supplier (stock
//! moves into its transit location, batch by batch) and received by the branch. A short
//! quantity stays in transit until it is resolved as found or lost. The transfer price is
//! fixed at dispatch: the organization's average cost raised by the transfer markup (BD-20).
//! The branch's own cost is the moving average of the transfer prices it received.

use rust_decimal::Decimal;

use crate::catalogue::catalogue_enum;
use crate::costing::{CostingError, average_after_receipt, round_cost, round_money};
use crate::pricing::{transfer_cost, unit_cost};
use crate::settings::PricingSettings;

catalogue_enum!(
    /// Where a transfer is in its life.
    TransferStatus, "status" {
        Draft => "draft",
        Submitted => "submitted",
        Approved => "approved",
        Rejected => "rejected",
        Cancelled => "cancelled",
        Dispatched => "dispatched",
        Received => "received",
    }
);

catalogue_enum!(
    /// A step that only changes a transfer's status (dispatch and receipt carry quantities).
    TransferStep, "step" {
        Submit => "submit",
        Approve => "approve",
        Reject => "reject",
        Cancel => "cancel",
    }
);

catalogue_enum!(
    /// How a short quantity was settled: found (it turned up, received now as on the
    /// original receipt) or lost (gone, written off from transit with a reason).
    ResolutionKind, "kind" {
        Found => "found",
        Lost => "lost",
    }
);

/// Most lines on one transfer.
pub const MAX_LINES: usize = 200;
/// Most batches one line is dispatched from.
pub const MAX_PICKS: usize = 20;
/// Most sale units on one line; far above any real transfer.
pub const MAX_QUANTITY: i64 = 1_000_000;

/// Why transfer input was refused. `field` is relative to the line or pick.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct TransferError {
    pub field: &'static str,
    pub message: String,
}

fn invalid(field: &'static str, message: impl Into<String>) -> TransferError {
    TransferError {
        field,
        message: message.into(),
    }
}

impl TransferStatus {
    /// The status `step` leads to, or `None` when it cannot be taken from here.
    pub fn after(self, step: TransferStep) -> Option<Self> {
        use TransferStatus as S;
        match (self, step) {
            (S::Draft, TransferStep::Submit) => Some(S::Submitted),
            (S::Submitted, TransferStep::Approve) => Some(S::Approved),
            (S::Submitted, TransferStep::Reject) => Some(S::Rejected),
            (S::Draft | S::Submitted | S::Approved, TransferStep::Cancel) => Some(S::Cancelled),
            _ => None,
        }
    }

    /// Its lines and note change only as a draft.
    pub fn editable(self) -> bool {
        self == Self::Draft
    }

    /// No step leaves it.
    pub fn closed(self) -> bool {
        matches!(self, Self::Rejected | Self::Cancelled | Self::Received)
    }
}

impl TransferStep {
    /// Taken by the approver at the supplying site (four eyes).
    pub fn is_decision(self) -> bool {
        matches!(self, Self::Approve | Self::Reject)
    }
}

/// A requested, dispatched or received quantity in sale units: 1 to [`MAX_QUANTITY`].
pub fn quantity(field: &'static str, value: i64) -> Result<i64, TransferError> {
    if value <= 0 {
        return Err(invalid(field, "must be at least 1"));
    }
    if value > MAX_QUANTITY {
        return Err(invalid(field, format!("must be at most {MAX_QUANTITY}")));
    }
    Ok(value)
}

/// What arrived of one dispatched batch: `received` into stock and `damaged` into the damaged
/// bucket; the rest is short and stays in transit. Returns the short quantity.
pub fn receipt_split(dispatched: i64, received: i64, damaged: i64) -> Result<i64, TransferError> {
    if received < 0 {
        return Err(invalid("received_quantity", "must be zero or more"));
    }
    if damaged < 0 {
        return Err(invalid("damaged_quantity", "must be zero or more"));
    }
    let arrived = received
        .checked_add(damaged)
        .ok_or_else(|| invalid("received_quantity", "is too large"))?;
    if arrived > dispatched {
        return Err(invalid(
            "received_quantity",
            format!(
                "received and damaged add up to {arrived}, more than the {dispatched} dispatched"
            ),
        ));
    }
    Ok(dispatched - arrived)
}

/// A resolution of `quantity` out of the `open` short quantity of one batch.
pub fn resolution(open: i64, quantity: i64) -> Result<i64, TransferError> {
    if quantity <= 0 {
        return Err(invalid("quantity", "must be at least 1"));
    }
    if quantity > open {
        return Err(invalid(
            "quantity",
            format!("only {open} of this batch is still short"),
        ));
    }
    Ok(open - quantity)
}

/// The price a branch pays the main warehouse, fixed at dispatch (BD-20, ADR 0014 §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransferPrice {
    /// The organization's average cost per base unit at dispatch.
    pub average_cost: Decimal,
    /// The transfer cost per base unit: average raised by the transfer markup, 6 places.
    pub unit_cost: Decimal,
    /// Per sale unit, in cents: KES 248.00 a box at 2% is 252.96.
    pub price: Decimal,
}

/// The transfer price of a sale unit of `base_quantity` base units; `None` without a cost
/// (no average, or zero): such a line cannot be dispatched.
pub fn transfer_price(
    average_cost: Option<Decimal>,
    base_quantity: i64,
    settings: &PricingSettings,
) -> Option<TransferPrice> {
    let average = average_cost.filter(|a| *a > Decimal::ZERO)?;
    let per_unit = transfer_cost(average, settings)?;
    let sale_unit = unit_cost(Some(average), base_quantity)?;
    let price = round_money(transfer_cost(sale_unit, settings)?);
    Some(TransferPrice {
        average_cost: average,
        unit_cost: per_unit,
        price,
    })
}

/// A branch's cost of a SKU before it has received any by transfer: the organization's
/// average raised by the transfer markup (decision Q2).
pub fn default_branch_cost(
    organization_average: Option<Decimal>,
    settings: &PricingSettings,
) -> Option<Decimal> {
    organization_average
        .filter(|a| *a > Decimal::ZERO)
        .and_then(|a| transfer_cost(a, settings))
}

/// The branch's moving average after receiving `quantity` base units at `unit_cost` each, on
/// top of `on_hand_before` base units it held at `average` (its own, or the default before
/// its first transfer).
pub fn branch_average_after(
    on_hand_before: i64,
    average: Option<Decimal>,
    quantity: i64,
    unit_cost: Decimal,
) -> Result<Decimal, CostingError> {
    let value = unit_cost
        .checked_mul(Decimal::from(quantity))
        .ok_or(CostingError::Overflow)?;
    average_after_receipt(on_hand_before.max(0), average, quantity, value).map(round_cost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{MarkupBasis, PriceRounding};

    fn bd04() -> PricingSettings {
        PricingSettings {
            markup_basis: MarkupBasis::Markup,
            min_markup_main_to_branch: Decimal::new(2, 0),
            min_markup_branch_selling: Decimal::new(10, 0),
            margin_flag_below: Decimal::new(15, 0),
            rounding: PriceRounding::HalfUpWholeShilling,
        }
    }

    #[test]
    fn a_transfer_moves_through_its_steps_once() {
        use TransferStatus as S;
        use TransferStep as T;
        assert_eq!(S::Draft.after(T::Submit), Some(S::Submitted));
        assert_eq!(S::Submitted.after(T::Approve), Some(S::Approved));
        assert_eq!(S::Submitted.after(T::Reject), Some(S::Rejected));
        assert_eq!(S::Approved.after(T::Cancel), Some(S::Cancelled));
        assert_eq!(S::Draft.after(T::Approve), None);
        assert_eq!(S::Approved.after(T::Approve), None);
        assert_eq!(S::Dispatched.after(T::Cancel), None);
        assert_eq!(S::Received.after(T::Cancel), None);
        assert!(S::Draft.editable() && !S::Submitted.editable());
        assert!(S::Received.closed() && !S::Dispatched.closed());
        assert!(T::Approve.is_decision() && T::Reject.is_decision() && !T::Cancel.is_decision());
    }

    #[test]
    fn what_arrives_is_received_or_damaged_and_the_rest_is_short() {
        assert_eq!(receipt_split(40, 40, 0), Ok(0));
        assert_eq!(receipt_split(40, 36, 2), Ok(2));
        assert_eq!(receipt_split(40, 0, 0), Ok(40));
        assert_eq!(
            receipt_split(40, 39, 2).map_err(|e| e.field),
            Err("received_quantity")
        );
        assert_eq!(
            receipt_split(40, -1, 0).map_err(|e| e.field),
            Err("received_quantity")
        );
        assert_eq!(
            receipt_split(40, 1, -1).map_err(|e| e.field),
            Err("damaged_quantity")
        );
        assert_eq!(resolution(2, 2), Ok(0));
        assert_eq!(resolution(2, 1), Ok(1));
        assert!(resolution(2, 3).is_err());
        assert!(resolution(2, 0).is_err());
        assert!(quantity("quantity", 0).is_err());
        assert_eq!(quantity("quantity", 40), Ok(40));
        assert!(quantity("quantity", MAX_QUANTITY + 1).is_err());
    }

    #[test]
    fn the_transfer_price_is_the_average_raised_by_the_markup() {
        // 2.48 a tablet, 100 to a box: 248.00 a box, 252.96 to a branch.
        let p = transfer_price(Some(Decimal::new(248, 2)), 100, &bd04()).expect("price");
        assert_eq!(p.average_cost, Decimal::new(248, 2));
        assert_eq!(p.unit_cost.to_string(), "2.529600");
        assert_eq!(p.price.to_string(), "252.96");
        assert_eq!(transfer_price(None, 100, &bd04()), None);
        assert_eq!(transfer_price(Some(Decimal::ZERO), 100, &bd04()), None);
        assert_eq!(
            default_branch_cost(Some(Decimal::new(248, 2)), &bd04()).map(|c| c.to_string()),
            Some("2.529600".into())
        );
    }

    #[test]
    fn a_branch_averages_the_transfer_prices_it_received() {
        // Held 1,000 tablets at the default 2.5296; receives 4,000 at 2.55.
        let after = branch_average_after(
            1_000,
            Some(Decimal::new(25296, 4)),
            4_000,
            Decimal::new(255, 2),
        )
        .expect("average");
        assert_eq!(after.to_string(), "2.545920");
        // Nothing held: the transfer's own cost.
        let first = branch_average_after(0, None, 4_000, Decimal::new(255, 2)).expect("first");
        assert_eq!(first.to_string(), "2.550000");
    }
}
