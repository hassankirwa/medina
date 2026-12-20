//! Sales orders (plan `sales-orders`, slice 2 phase 2). Pure rules only.
//!
//! One workflow for every channel (BD-15): a draft is written and edited freely; confirming
//! freezes each line's price, reserves stock earliest expiry first (ADR 0015) and either
//! confirms the order or, when it needs an exception, sends it for approval with a 4-hour hold
//! (BD-08). A confirmed line is never edited: what is not yet picked is cancelled with a reason
//! (rule 8). Quantities are whole sale units; reservations are in base units.

use rust_decimal::Decimal;

use crate::catalogue::catalogue_enum;
use crate::shared::amount::PositiveAmount;

catalogue_enum!(
    /// Where an order is. After confirmation the status follows the lines (slice 3, the
    /// database's `sales_order_progress`): `picking` (on a pick list or picked, not yet
    /// checked), `packed` (checked, ready for a run), `dispatched` (on the road),
    /// `partly_delivered` (some delivered, the rest still coming or never delivered),
    /// `delivered`.
    OrderStatus, "status" {
        Draft => "draft",
        AwaitingApproval => "awaiting_approval",
        Confirmed => "confirmed",
        Picking => "picking",
        Packed => "packed",
        Dispatched => "dispatched",
        PartlyDelivered => "partly_delivered",
        Delivered => "delivered",
        Cancelled => "cancelled",
    }
);

catalogue_enum!(
    /// How the order came in (BD-15: recorded by hand, no integration).
    OrderChannel, "channel" {
        Phone => "phone",
        Whatsapp => "whatsapp",
        Email => "email",
        WalkIn => "walk_in",
        Other => "other",
    }
);

catalogue_enum!(
    /// Delivered to an address of the customer, or collected at the selling site.
    Fulfilment, "fulfilment" {
        Delivery => "delivery",
        Collect => "collect",
    }
);

catalogue_enum!(
    /// What happens to the part of a line that cannot be reserved at confirmation.
    ShortAction, "if_short" {
        Backorder => "backorder",
        Cancel => "cancel",
    }
);

catalogue_enum!(
    /// Why an order needs a second person before it is confirmed. `price`: a line's price was
    /// set by hand, or the price in force is under the selling site's minimum
    /// (`pricing.override` at the site: sales supervisor, head of branch). `credit`: the order
    /// takes the customer over the credit limit (head of the selling branch,
    /// `sales.order.approve_exception`, or the director, `customers.credit.approve`; BD-06).
    /// `licence`: the customer's PPB licence has expired (head of the selling branch, BD-56).
    /// `payment`: the customer pays first (cash terms), so finance confirms the order is paid
    /// in full before it goes to the warehouse (`finance.manage`).
    ExceptionKind, "kind" {
        Price => "price",
        Credit => "credit",
        Licence => "licence",
        Payment => "payment",
    }
);

catalogue_enum!(
    /// `void`: set aside, because another exception of the order was rejected or the order was
    /// confirmed again after its hold ran out.
    ExceptionStatus, "status" {
        Pending => "pending",
        Approved => "approved",
        Rejected => "rejected",
        Void => "void",
    }
);

catalogue_enum!(
    /// An approver's answer to one exception.
    ExceptionDecision, "decision" {
        Approve => "approve",
        Reject => "reject",
    }
);

/// Most lines on one order.
pub const MAX_LINES: usize = 200;
/// Most sale units on one line.
pub const MAX_LINE_QUANTITY: i64 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderError {
    pub field: &'static str,
    pub message: String,
}

fn invalid(field: &'static str, message: impl Into<String>) -> OrderError {
    OrderError {
        field,
        message: message.into(),
    }
}

/// SO-00001.
pub fn order_code(number: i32) -> String {
    format!("SO-{number:05}")
}

/// A line's quantity: whole sale units, 1 to a million.
pub fn quantity(value: i64) -> Result<i64, OrderError> {
    if (1..=MAX_LINE_QUANTITY).contains(&value) {
        Ok(value)
    } else {
        Err(invalid(
            "quantity",
            format!("a whole number of units from 1 to {MAX_LINE_QUANTITY}"),
        ))
    }
}

/// Optional free text: trimmed, empty is none, at most `max` characters.
pub fn optional_text(
    field: &'static str,
    raw: Option<&str>,
    max: usize,
) -> Result<Option<String>, OrderError> {
    match raw.map(str::trim) {
        None | Some("") => Ok(None),
        Some(t) if t.chars().count() > max => {
            Err(invalid(field, format!("must be at most {max} characters")))
        }
        Some(t) => Ok(Some(t.to_owned())),
    }
}

/// A reason someone must give: 1 to 500 characters after trimming.
pub fn reason(field: &'static str, raw: Option<&str>) -> Result<String, OrderError> {
    optional_text(field, raw, 500)?.ok_or_else(|| invalid(field, "say why (1-500 characters)"))
}

/// A price typed by hand: KES above zero in whole cents, excluding VAT.
pub fn override_price(raw: &str) -> Result<Decimal, OrderError> {
    let mut value = PositiveAmount::parse("override_price", raw)
        .map_err(|_| {
            invalid(
                "override_price",
                "must be a price in KES above zero, excluding VAT, such as \"336.00\"",
            )
        })?
        .value();
    if value.normalize().scale() > 2 {
        return Err(invalid(
            "override_price",
            "has at most 2 decimal places (cents)",
        ));
    }
    value.rescale(2);
    Ok(value)
}

/// `price × quantity`, in cents.
pub fn line_total(price: Decimal, quantity: i64) -> Decimal {
    let mut total = price * Decimal::from(quantity);
    total.rescale(2);
    total
}

/// Whole sale units of `per_unit` base units each that `free` base units can hold, up to
/// `wanted` (a box of 10 is never reserved as 7 tablets).
pub fn reservable_units(free: i64, per_unit: i64, wanted: i64) -> i64 {
    if per_unit <= 0 || free <= 0 || wanted <= 0 {
        return 0;
    }
    (free / per_unit).min(wanted)
}

/// How a confirmed line splits: reserved now, backordered (waits for stock) or cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LineSplit {
    pub reserved: i64,
    pub backordered: i64,
    pub cancelled: i64,
}

/// Splits `quantity` units when `reserved` could be reserved; the rest follows `if_short`.
pub fn split(quantity: i64, reserved: i64, if_short: ShortAction) -> LineSplit {
    let reserved = reserved.clamp(0, quantity);
    let short = quantity - reserved;
    match if_short {
        ShortAction::Backorder => LineSplit {
            reserved,
            backordered: short,
            cancelled: 0,
        },
        ShortAction::Cancel => LineSplit {
            reserved,
            backordered: 0,
            cancelled: short,
        },
    }
}

/// The status a confirmation leaves: cancelled when nothing is left to supply, awaiting
/// approval while an exception is open, else confirmed.
pub fn status_after_confirm(open_units: i64, exceptions: usize) -> OrderStatus {
    if open_units == 0 {
        OrderStatus::Cancelled
    } else if exceptions > 0 {
        OrderStatus::AwaitingApproval
    } else {
        OrderStatus::Confirmed
    }
}

/// Longest customer PO number.
pub const MAX_CUSTOMER_PO: usize = 100;
/// Longest email subject kept on an order.
pub const MAX_SOURCE_SUBJECT: usize = 200;
/// Most files kept with one order.
pub const MAX_ATTACHMENTS: usize = 10;
/// Largest file kept with an order: 10 MiB.
pub const MAX_ATTACHMENT_BYTES: usize = 10 * 1024 * 1024;

/// The type of an attachment's bytes, read from its first bytes (never from the name or the
/// browser's word): PDF, JPEG, PNG or WebP; anything else is refused.
pub fn attachment_content_type(bytes: &[u8]) -> Result<&'static str, OrderError> {
    if bytes.is_empty() {
        return Err(invalid("file", "the file is empty"));
    }
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err(invalid("file", "the file is over 10 MiB"));
    }
    if bytes.starts_with(b"%PDF-") {
        Ok("application/pdf")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Ok("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Ok("image/png")
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Ok("image/webp")
    } else {
        Err(invalid("file", "must be a PDF, PNG, JPEG or WebP file"))
    }
}

/// An attachment's file name without any folder, 1-200 characters, no control characters.
pub fn attachment_file_name(raw: &str) -> Result<String, OrderError> {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let name = optional_text("file_name", Some(base), 200)?
        .ok_or_else(|| invalid("file_name", "must be 1-200 characters"))?;
    if name.chars().any(char::is_control) || name == "." || name == ".." {
        return Err(invalid("file_name", "must be a plain file name"));
    }
    Ok(name)
}

/// Whether an order's delivery (fulfilment, address, requested date) may still change after
/// confirmation: while it waits for approval, is confirmed, being picked or packed, and is not
/// on a delivery run (the plan: delivery goes straight from the selling site to the customer,
/// and the address may be completed until the order is put on a run).
pub fn delivery_changeable(status: OrderStatus, on_run: bool) -> bool {
    !on_run
        && matches!(
            status,
            OrderStatus::AwaitingApproval
                | OrderStatus::Confirmed
                | OrderStatus::Picking
                | OrderStatus::Packed
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Decimal {
        Decimal::from_str_exact(s).unwrap()
    }

    #[test]
    fn quantities_are_whole_units_within_bounds() {
        assert!(quantity(1).is_ok());
        assert!(quantity(MAX_LINE_QUANTITY).is_ok());
        assert_eq!(quantity(0).unwrap_err().field, "quantity");
        assert!(quantity(MAX_LINE_QUANTITY + 1).is_err());
    }

    #[test]
    fn a_box_is_never_reserved_in_part() {
        assert_eq!(reservable_units(25, 10, 3), 2);
        assert_eq!(reservable_units(30, 10, 3), 3);
        assert_eq!(reservable_units(300, 10, 3), 3);
        assert_eq!(reservable_units(9, 10, 3), 0);
        assert_eq!(reservable_units(0, 1, 3), 0);
        assert_eq!(reservable_units(-5, 1, 3), 0);
    }

    #[test]
    fn short_lines_backorder_or_cancel() {
        assert_eq!(
            split(5, 3, ShortAction::Backorder),
            LineSplit {
                reserved: 3,
                backordered: 2,
                cancelled: 0
            }
        );
        assert_eq!(
            split(5, 3, ShortAction::Cancel),
            LineSplit {
                reserved: 3,
                backordered: 0,
                cancelled: 2
            }
        );
        assert_eq!(split(5, 9, ShortAction::Cancel).reserved, 5);
    }

    #[test]
    fn status_follows_what_is_left_and_the_exceptions() {
        assert_eq!(status_after_confirm(0, 2), OrderStatus::Cancelled);
        assert_eq!(status_after_confirm(4, 1), OrderStatus::AwaitingApproval);
        assert_eq!(status_after_confirm(4, 0), OrderStatus::Confirmed);
    }

    #[test]
    fn prices_typed_by_hand_are_in_cents() {
        assert_eq!(override_price("336").unwrap(), d("336.00"));
        assert_eq!(override_price("336.5").unwrap().to_string(), "336.50");
        assert!(override_price("0").is_err());
        assert!(override_price("1.234").is_err());
        assert!(override_price("abc").is_err());
    }

    #[test]
    fn totals_are_exact() {
        assert_eq!(line_total(d("336.50"), 3), d("1009.50"));
        assert_eq!(line_total(d("0.10"), 3).to_string(), "0.30");
    }

    #[test]
    fn reasons_are_required_and_bounded() {
        assert_eq!(
            reason("reason", Some("  Renewal seen ")).unwrap(),
            "Renewal seen"
        );
        assert!(reason("reason", Some("   ")).is_err());
        assert!(reason("reason", None).is_err());
        assert!(reason("reason", Some(&"x".repeat(501))).is_err());
        assert_eq!(optional_text("note", Some(" "), 10).unwrap(), None);
    }

    #[test]
    fn order_codes_have_five_digits() {
        assert_eq!(order_code(1), "SO-00001");
        assert_eq!(order_code(123456), "SO-123456");
    }

    #[test]
    fn attachments_are_pdf_or_pictures_read_from_their_bytes() {
        assert_eq!(
            attachment_content_type(b"%PDF-1.7 ...").unwrap(),
            "application/pdf"
        );
        assert_eq!(
            attachment_content_type(&[0xFF, 0xD8, 0xFF, 0xE0]).unwrap(),
            "image/jpeg"
        );
        assert_eq!(
            attachment_content_type(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0]).unwrap(),
            "image/png"
        );
        assert_eq!(
            attachment_content_type(b"RIFF\x10\x00\x00\x00WEBPVP8 ").unwrap(),
            "image/webp"
        );
        assert!(attachment_content_type(b"RIFF\x10\x00\x00\x00WAVEfmt ").is_err());
        assert!(attachment_content_type(b"<html>%PDF-").is_err());
        assert_eq!(attachment_content_type(b"").unwrap_err().field, "file");
        let big = vec![b'%'; MAX_ATTACHMENT_BYTES + 1];
        assert!(attachment_content_type(&big).is_err());
    }

    #[test]
    fn attachment_names_drop_folders() {
        assert_eq!(
            attachment_file_name("C:\\Users\\po\\customer-po.pdf").unwrap(),
            "customer-po.pdf"
        );
        assert_eq!(attachment_file_name("a/b/x.png").unwrap(), "x.png");
        assert!(attachment_file_name("  ").is_err());
        assert!(attachment_file_name("..").is_err());
        assert!(attachment_file_name(&"x".repeat(201)).is_err());
    }

    #[test]
    fn delivery_changes_until_the_order_is_on_a_run() {
        for s in [
            OrderStatus::AwaitingApproval,
            OrderStatus::Confirmed,
            OrderStatus::Picking,
            OrderStatus::Packed,
        ] {
            assert!(delivery_changeable(s, false), "{s}");
            assert!(!delivery_changeable(s, true), "{s} on a run");
        }
        for s in [
            OrderStatus::Draft,
            OrderStatus::Dispatched,
            OrderStatus::PartlyDelivered,
            OrderStatus::Delivered,
            OrderStatus::Cancelled,
        ] {
            assert!(!delivery_changeable(s, false), "{s}");
        }
    }
}
