//! Purchase order rules (increment 7.2, ADR 0013): the lifecycle, issue methods, prices and
//! the texts people type. The migration `purchase_orders` holds the same rules.

use rust_decimal::Decimal;

use super::{ProcurementError, invalid, optional, text};
use crate::catalogue::catalogue_enum;
use crate::shared::amount::PositiveAmount;

/// Most lines on one order.
pub const MAX_LINES: usize = 200;

catalogue_enum!(
    /// Where a purchase order is in its lifecycle. `partially_received` and `received`
    /// follow from the received quantities, never set by hand.
    PurchaseOrderStatus, "status" {
        Draft => "draft",
        Submitted => "submitted",
        Approved => "approved",
        Issued => "issued",
        PartiallyReceived => "partially_received",
        Received => "received",
        Cancelled => "cancelled",
        Closed => "closed",
    }
);

catalogue_enum!(
    /// A step someone takes on an order.
    OrderAction, "action" {
        Submit => "submit",
        Approve => "approve",
        Return => "return",
        Issue => "issue",
        Cancel => "cancel",
        Close => "close",
    }
);

catalogue_enum!(
    /// How the order reached the supplier. Nothing is sent automatically.
    IssueMethod, "method" {
        Email => "email",
        Phone => "phone",
        Whatsapp => "whatsapp",
        InPerson => "in_person",
        Portal => "portal",
        Other => "other",
    }
);

impl PurchaseOrderStatus {
    /// Its lines and terms can still be edited.
    pub fn is_draft(self) -> bool {
        self == Self::Draft
    }

    /// The status `action` leads to, or `None` when it cannot be taken now.
    ///
    /// Cancel is for an order nothing was received against; once part has come, the rest
    /// is closed with a reason instead, so received quantities are never undone.
    pub fn after(self, action: OrderAction) -> Option<Self> {
        use OrderAction as A;
        use PurchaseOrderStatus as S;
        match (self, action) {
            (S::Draft, A::Submit) => Some(S::Submitted),
            (S::Submitted, A::Approve) => Some(S::Approved),
            (S::Submitted, A::Return) => Some(S::Draft),
            (S::Approved, A::Issue) => Some(S::Issued),
            (S::Draft | S::Submitted | S::Approved | S::Issued, A::Cancel) => Some(S::Cancelled),
            (S::PartiallyReceived, A::Close) => Some(S::Closed),
            _ => None,
        }
    }
}

impl OrderAction {
    /// Needs a reason or comment from the person taking it.
    pub fn needs_reason(self) -> bool {
        matches!(self, Self::Return | Self::Cancel | Self::Close)
    }

    /// Taken by the approver rather than procurement.
    pub fn is_approval(self) -> bool {
        matches!(self, Self::Approve | Self::Return)
    }
}

/// Agreed price per purchase unit in KES: positive, whole cents.
pub fn unit_price(raw: &str) -> Result<Decimal, ProcurementError> {
    const MESSAGE: &str = "must be a price in KES above zero, such as \"1250.50\"";
    let amount =
        PositiveAmount::parse("unit_price", raw).map_err(|_| invalid("unit_price", MESSAGE))?;
    let value = amount.value();
    if value.scale() > 2 {
        return Err(invalid(
            "unit_price",
            "has at most 2 decimal places (cents)",
        ));
    }
    Ok(value)
}

/// Why an order is returned, cancelled or closed: 1-500 characters.
pub fn reason(raw: Option<&str>) -> Result<String, ProcurementError> {
    text(
        "reason",
        raw.unwrap_or(""),
        500,
        "say why, in 1-500 characters",
    )
}

/// Notes for the supplier or receiving: 1-1000 characters, blank is none.
pub fn notes(raw: Option<&str>) -> Result<Option<String>, ProcurementError> {
    optional("notes", raw, 1000, "must be 1-1000 characters")
}

/// The supplier's or courier's reference for how the order was sent: 1-200 characters.
pub fn issue_reference(raw: Option<&str>) -> Result<Option<String>, ProcurementError> {
    optional("reference", raw, 200, "must be 1-200 characters")
}

#[cfg(test)]
mod tests {
    use super::*;
    use OrderAction as A;
    use PurchaseOrderStatus as S;

    #[test]
    fn an_order_moves_only_along_its_lifecycle() {
        let path = [
            (S::Draft, A::Submit, S::Submitted),
            (S::Submitted, A::Approve, S::Approved),
            (S::Approved, A::Issue, S::Issued),
        ];
        for (from, action, to) in path {
            assert_eq!(from.after(action), Some(to), "{from} {action}");
        }
        assert_eq!(S::Submitted.after(A::Return), Some(S::Draft));
        assert_eq!(S::PartiallyReceived.after(A::Close), Some(S::Closed));
        for from in [S::Draft, S::Submitted, S::Approved, S::Issued] {
            assert_eq!(from.after(A::Cancel), Some(S::Cancelled));
        }
        // Nothing skips approval, nothing is cancelled once received, nothing reopens.
        let refused = [
            (S::Draft, A::Approve),
            (S::Draft, A::Issue),
            (S::Submitted, A::Issue),
            (S::Approved, A::Approve),
            (S::Approved, A::Return),
            (S::Issued, A::Close),
            (S::PartiallyReceived, A::Cancel),
            (S::Received, A::Close),
            (S::Received, A::Cancel),
            (S::Cancelled, A::Submit),
            (S::Closed, A::Cancel),
        ];
        for (from, action) in refused {
            assert_eq!(from.after(action), None, "{from} {action}");
        }
        assert!(A::Cancel.needs_reason() && A::Return.needs_reason() && !A::Approve.needs_reason());
        assert!(A::Approve.is_approval() && A::Return.is_approval() && !A::Submit.is_approval());
    }

    #[test]
    fn prices_are_whole_cents_and_reasons_are_required() {
        assert_eq!(unit_price(" 1250.50 ").unwrap().to_string(), "1250.5");
        assert_eq!(unit_price("3").unwrap().to_string(), "3");
        for bad in ["0", "-1", "1.005", "abc", "1e3", ""] {
            assert_eq!(unit_price(bad).unwrap_err().field, "unit_price", "{bad}");
        }
        assert_eq!(
            reason(Some(" Supplier out of stock ")).unwrap(),
            "Supplier out of stock"
        );
        assert!(reason(None).is_err());
        assert!(reason(Some("  ")).is_err());
        assert!(reason(Some(&"x".repeat(501))).is_err());
        assert_eq!(notes(Some(" ")), Ok(None));
        assert!(issue_reference(Some(&"r".repeat(201))).is_err());
    }
}
