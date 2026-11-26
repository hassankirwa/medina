//! Goods receipt use cases (increment 7.3, ADR 0013).
//!
//! A receiving clerk (`inventory.receive.post` at the order's receiving site) records what
//! arrived against an issued purchase order and posts it: the stock goes into quarantine
//! through the ledger, in the same transaction. `procurement.po.read` reads receipts.

use std::collections::BTreeMap;

use medina_domain::identity::Permission;
use medina_domain::inventory::{Expiry, ExpiryPrecision, LotNumber};
use medina_domain::procurement::order::notes;
use medina_domain::procurement::receipt::{MAX_LINES, supplier_document};
use medina_domain::shared::ids::{GoodsReceiptId, LocationId, PurchaseOrderId};
use time::{Date, Month};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::procurement::PurchaseOrderStore;
use crate::ports::receiving::{
    GoodsReceipt, GoodsReceiptStore, NewGoodsReceipt, NewReceiptLine, ReceiptChanges, ReceiptFilter,
};

/// A line as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiptLineInput {
    pub order_line_no: i16,
    pub quantity: u64,
    pub bonus_quantity: u64,
    pub lot_number: String,
    /// `2027-03-31`, or `2027-03` when the pack shows only a month.
    pub expiry: String,
    pub manufactured_on: Option<String>,
}

/// A new receipt as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiptInput {
    pub purchase_order_id: PurchaseOrderId,
    pub location_id: LocationId,
    pub supplier_document: String,
    pub received_on: String,
    pub notes: Option<String>,
    pub lines: Vec<ReceiptLineInput>,
}

/// Changes to a draft as typed; `None` leaves a field, `Some(None)` clears the notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiptEdit {
    pub location_id: Option<LocationId>,
    pub supplier_document: Option<String>,
    pub received_on: Option<String>,
    pub notes: Option<Option<String>>,
    pub lines: Option<Vec<ReceiptLineInput>>,
}

fn push(errors: &mut Vec<FieldError>, field: impl Into<String>, message: impl Into<String>) {
    errors.push(FieldError {
        field: field.into(),
        message: message.into(),
    });
}

/// `YYYY-MM-DD`.
fn day(raw: &str) -> Option<Date> {
    let mut parts = raw.trim().splitn(3, '-');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return None;
    }
    let month = Month::try_from(m.parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(y.parse().ok()?, month, d.parse().ok()?).ok()
}

fn received_on(raw: &str, errors: &mut Vec<FieldError>) -> Option<Date> {
    let date = day(raw);
    if date.is_none() {
        push(errors, "received_on", "must be a date such as 2026-12-03");
    }
    date
}

fn document(raw: &str, errors: &mut Vec<FieldError>) -> Option<String> {
    supplier_document(raw)
        .map_err(|e| push(errors, e.field, e.message))
        .ok()
}

/// Every line checked; the store then checks each against the order.
fn lines(input: &[ReceiptLineInput], errors: &mut Vec<FieldError>) -> Vec<NewReceiptLine> {
    if input.is_empty() {
        push(errors, "lines", "a receipt needs at least one line");
    }
    if input.len() > MAX_LINES {
        push(
            errors,
            "lines",
            format!("a receipt has at most {MAX_LINES} lines"),
        );
    }
    let mut seen: BTreeMap<(i16, String), usize> = BTreeMap::new();
    let mut out = Vec::with_capacity(input.len());
    for (i, l) in input.iter().enumerate() {
        let at = |field: &str| format!("lines[{i}].{field}");
        let before = errors.len();
        if l.order_line_no < 1 {
            push(
                errors,
                at("order_line_no"),
                "must be a line number of the order",
            );
        }
        let quantity = i64::try_from(l.quantity).ok();
        let bonus = i64::try_from(l.bonus_quantity).ok();
        match (quantity, bonus) {
            (Some(0), Some(0)) => push(
                errors,
                at("quantity"),
                "receive a quantity, a bonus quantity, or both",
            ),
            (None, _) => push(errors, at("quantity"), "is too large"),
            (_, None) => push(errors, at("bonus_quantity"), "is too large"),
            _ => {}
        }
        let lot = LotNumber::parse(&l.lot_number)
            .map_err(|e| push(errors, at(e.field), e.message))
            .ok();
        let expiry = Expiry::parse(&l.expiry)
            .map_err(|e| push(errors, at(e.field), e.message))
            .ok();
        let made = match l.manufactured_on.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(raw) => {
                let d = day(raw);
                if d.is_none() {
                    push(
                        errors,
                        at("manufactured_on"),
                        "must be a date such as 2025-03-31",
                    );
                }
                d
            }
        };
        if let (Some(m), Some(e)) = (made, expiry)
            && m > e.expires_on
        {
            push(errors, at("manufactured_on"), "is after the expiry");
        }
        if let Some(lot) = &lot
            && let Some(first) = seen.insert((l.order_line_no, lot.key()), i)
        {
            push(
                errors,
                at("lot_number"),
                format!("line {first} already receives this lot for this order line"),
            );
        }
        if errors.len() == before
            && let (Some(quantity), Some(bonus), Some(lot), Some(expiry)) =
                (quantity, bonus, lot, expiry)
        {
            out.push(NewReceiptLine {
                order_line_no: l.order_line_no,
                quantity,
                bonus_quantity: bonus,
                lot_number: lot,
                expiry,
                manufactured_on: made,
            });
        }
    }
    out
}

fn checked<T>(value: T, errors: Vec<FieldError>) -> AppResult<T> {
    if errors.is_empty() {
        Ok(value)
    } else {
        Err(AppError::Validation(errors))
    }
}

/// Every field of a new receipt that is wrong, or the receipt to record.
pub fn new_receipt(input: &ReceiptInput) -> AppResult<NewGoodsReceipt> {
    let mut errors = Vec::new();
    let supplier_document = document(&input.supplier_document, &mut errors);
    let received_on = received_on(&input.received_on, &mut errors);
    let notes = notes(input.notes.as_deref())
        .map_err(|e| push(&mut errors, e.field, e.message))
        .ok()
        .flatten();
    let lines = lines(&input.lines, &mut errors);
    match (supplier_document, received_on) {
        (Some(supplier_document), Some(received_on)) if errors.is_empty() => Ok(NewGoodsReceipt {
            order: input.purchase_order_id,
            location: input.location_id,
            supplier_document,
            received_on,
            notes,
            lines,
        }),
        _ => Err(AppError::Validation(errors)),
    }
}

/// Every field of an edit that is wrong, or the changes to make.
pub fn receipt_changes(edit: &ReceiptEdit) -> AppResult<ReceiptChanges> {
    let mut errors = Vec::new();
    let changes = ReceiptChanges {
        location: edit.location_id,
        supplier_document: edit
            .supplier_document
            .as_deref()
            .and_then(|d| document(d, &mut errors)),
        received_on: edit
            .received_on
            .as_deref()
            .and_then(|d| received_on(d, &mut errors)),
        notes: edit.notes.as_ref().map(|raw| {
            notes(raw.as_deref())
                .map_err(|e| push(&mut errors, e.field, e.message))
                .ok()
                .flatten()
        }),
        lines: edit.lines.as_deref().map(|l| lines(l, &mut errors)),
    };
    if errors.is_empty() && changes.is_empty() {
        push(&mut errors, "body", "no changes supplied");
    }
    checked(changes, errors)
}

/// The precision a stored expiry was entered with, for the ledger's batch.
pub fn stored_expiry(expires_on: Date, precision: ExpiryPrecision) -> Expiry {
    Expiry {
        expires_on,
        precision,
    }
}

pub async fn create_receipt<S: GoodsReceiptStore + PurchaseOrderStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &ReceiptInput,
) -> AppResult<GoodsReceipt> {
    let order = store
        .get_order(principal.organization_id(), input.purchase_order_id)
        .await?
        .ok_or(AppError::NotFound("purchase order"))?;
    principal.require_at(Permission::ReceivePost, order.branch_id)?;
    let new = new_receipt(input)?;
    store
        .create_receipt(&principal.command(request_id, Some(idempotency)), &new)
        .await
}

/// The receipt, with `inventory.receive.post` at its site.
async fn writable<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    id: GoodsReceiptId,
) -> AppResult<GoodsReceipt> {
    let receipt = store
        .get_receipt(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("goods receipt"))?;
    principal.require_at(Permission::ReceivePost, receipt.branch_id)?;
    Ok(receipt)
}

pub async fn update_receipt<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: GoodsReceiptId,
    expected_version: i32,
    edit: &ReceiptEdit,
) -> AppResult<GoodsReceipt> {
    writable(store, principal, id).await?;
    let changes = receipt_changes(edit)?;
    store
        .update_receipt(
            &principal.command(request_id, None),
            id,
            expected_version,
            &changes,
        )
        .await
}

pub async fn post_receipt<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: GoodsReceiptId,
) -> AppResult<GoodsReceipt> {
    writable(store, principal, id).await?;
    store
        .post_receipt(&principal.command(request_id, Some(idempotency)), id)
        .await
}

pub async fn get_receipt<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    id: GoodsReceiptId,
) -> AppResult<GoodsReceipt> {
    principal.require(Permission::PurchaseOrderRead)?;
    store
        .get_receipt(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("goods receipt"))
}

pub async fn list_receipts<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    filter: &ReceiptFilter,
    page: Page,
) -> AppResult<Paged<GoodsReceipt>> {
    principal.require(Permission::PurchaseOrderRead)?;
    store
        .list_receipts(principal.organization_id(), filter, page)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(result: AppResult<impl std::fmt::Debug>) -> Vec<String> {
        match result {
            Err(AppError::Validation(fields)) => fields.into_iter().map(|f| f.field).collect(),
            other => panic!("{other:?}"),
        }
    }

    fn line(order_line_no: i16, quantity: u64, lot: &str) -> ReceiptLineInput {
        ReceiptLineInput {
            order_line_no,
            quantity,
            bonus_quantity: 0,
            lot_number: lot.into(),
            expiry: "2028-06".into(),
            manufactured_on: None,
        }
    }

    #[test]
    fn a_receipt_is_checked_line_by_line() {
        let good = ReceiptInput {
            supplier_document: " INV-0042 ".into(),
            received_on: "2026-11-26".into(),
            lines: vec![
                ReceiptLineInput {
                    bonus_quantity: 1,
                    manufactured_on: Some("2025-06-01".into()),
                    ..line(1, 2, "SYN-A1")
                },
                line(1, 1, "SYN-A2"),
                ReceiptLineInput {
                    bonus_quantity: 3,
                    ..line(2, 0, "SYN-B1")
                },
            ],
            ..Default::default()
        };
        let receipt = new_receipt(&good).expect("receipt");
        assert_eq!(receipt.supplier_document, "INV-0042");
        assert_eq!(receipt.lines.len(), 3);
        assert_eq!(receipt.lines[0].expiry.expires_on.to_string(), "2028-06-01");
        assert_eq!(
            (receipt.lines[2].quantity, receipt.lines[2].bonus_quantity),
            (0, 3)
        );
        assert_eq!(
            fields(new_receipt(&ReceiptInput::default())),
            ["supplier_document", "received_on", "lines"]
        );
        let bad = ReceiptInput {
            received_on: "26/11/2026".into(),
            lines: vec![
                line(0, 1, "L1"),
                line(1, 0, "L2"),
                ReceiptLineInput {
                    expiry: "soon".into(),
                    ..line(1, 1, "L3")
                },
                ReceiptLineInput {
                    manufactured_on: Some("2029-01-01".into()),
                    ..line(1, 1, "L4")
                },
                line(1, 1, " l1 "),
                line(1, 1, "l4"),
            ],
            ..good
        };
        assert_eq!(
            fields(new_receipt(&bad)),
            [
                "received_on",
                "lines[0].order_line_no",
                "lines[1].quantity",
                "lines[2].expiry",
                "lines[3].manufactured_on",
                "lines[5].lot_number",
            ]
        );
        assert_eq!(fields(receipt_changes(&ReceiptEdit::default())), ["body"]);
        assert_eq!(
            fields(receipt_changes(&ReceiptEdit {
                lines: Some(vec![]),
                ..Default::default()
            })),
            ["lines"]
        );
    }
}
