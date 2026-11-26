//! Goods receipt rules (increment 7.3, ADR 0013): what may be received against an order and
//! what the order's status becomes. The migration `goods_receipts` holds the same checks.

use super::order::PurchaseOrderStatus;
use super::{ProcurementError, text};
use crate::catalogue::catalogue_enum;

/// Most lines on one receipt.
pub const MAX_LINES: usize = 200;

catalogue_enum!(
    /// A receipt is recorded as a draft and posted once.
    ReceiptStatus, "status" {
        Draft => "draft",
        Posted => "posted",
    }
);

/// The supplier's invoice or delivery note number, as printed: 1-100 characters.
pub fn supplier_document(raw: &str) -> Result<String, ProcurementError> {
    text(
        "supplier_document",
        raw,
        100,
        "give the invoice or delivery note number, 1-100 characters",
    )
}

/// Only an issued order, or one partly received, takes goods.
pub fn can_receive(status: PurchaseOrderStatus) -> bool {
    matches!(
        status,
        PurchaseOrderStatus::Issued | PurchaseOrderStatus::PartiallyReceived
    )
}

/// Why a quantity cannot be received against an order line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverReceipt {
    pub ordered: i64,
    pub already: i64,
    pub asked: i64,
}

/// Adds `asked` (ordered goods, not bonus) to what a line has received, never past what was
/// ordered (BD-37: no tolerance until decided).
pub fn receive(ordered: i64, already: i64, asked: i64) -> Result<i64, OverReceipt> {
    match already.checked_add(asked) {
        Some(total) if asked >= 0 && total <= ordered => Ok(total),
        _ => Err(OverReceipt {
            ordered,
            already,
            asked,
        }),
    }
}

/// The order's status once its lines hold `received` of `ordered` each.
pub fn status_after_receipt(lines: &[(i64, i64)]) -> PurchaseOrderStatus {
    if lines.iter().all(|(ordered, received)| received >= ordered) {
        PurchaseOrderStatus::Received
    } else {
        PurchaseOrderStatus::PartiallyReceived
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PurchaseOrderStatus as S;

    #[test]
    fn an_order_line_never_receives_more_than_ordered() {
        assert_eq!(receive(10, 0, 4), Ok(4));
        assert_eq!(receive(10, 4, 6), Ok(10));
        assert_eq!(
            receive(10, 4, 7),
            Err(OverReceipt {
                ordered: 10,
                already: 4,
                asked: 7
            })
        );
        assert!(receive(10, 0, -1).is_err());
        assert!(receive(10, i64::MAX, 1).is_err());
        assert_eq!(receive(10, 10, 0), Ok(10));
    }

    #[test]
    fn the_order_status_follows_what_was_received() {
        assert_eq!(status_after_receipt(&[(10, 10), (5, 5)]), S::Received);
        assert_eq!(
            status_after_receipt(&[(10, 10), (5, 4)]),
            S::PartiallyReceived
        );
        assert_eq!(status_after_receipt(&[(10, 0)]), S::PartiallyReceived);
        assert!(can_receive(S::Issued) && can_receive(S::PartiallyReceived));
        for s in [
            S::Draft,
            S::Submitted,
            S::Approved,
            S::Received,
            S::Cancelled,
            S::Closed,
        ] {
            assert!(!can_receive(s), "{s}");
        }
        assert_eq!(supplier_document(" INV-0042 "), Ok("INV-0042".into()));
        assert!(supplier_document(" ").is_err());
        assert!(supplier_document(&"x".repeat(101)).is_err());
    }
}
