//! Goods receipt use cases (increment 7.3, ADR 0013).
//!
//! A receiving clerk (`inventory.receive.post` at the order's receiving site) records what
//! arrived against an issued purchase order and posts it: the stock goes into quarantine
//! through the ledger, in the same transaction. `procurement.po.read` reads receipts.
//!
//! A verifier (`inventory.quality.release` at the receipt's site, never the person who posted
//! it) then releases each line's stock to `available` or holds it as `damaged` or `expired`
//! (increment 7.4, ADR 0013 §4).

use std::collections::BTreeMap;

use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::costing::{LandedCostKind, MAX_CHARGES, money};
use medina_domain::identity::Permission;
use medina_domain::inventory::{Expiry, ExpiryPrecision, LotNumber, StockBucket};
use medina_domain::procurement::order::notes;
use medina_domain::procurement::quality::{QualityOutcome, decision_reason, target_bucket};
use medina_domain::procurement::receipt::{MAX_LINES, supplier_document};
use medina_domain::shared::ids::{GoodsReceiptId, LocationId, PurchaseOrderId};
use time::{Date, Month};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::procurement::PurchaseOrderStore;
use crate::ports::receiving::{
    GoodsReceipt, GoodsReceiptStore, LandedCharge, NewGoodsReceipt, NewQualityDecision,
    NewReceiptLine, QualityDecision, ReceiptChanges, ReceiptFilter,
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
    /// The invoice price per order unit, KES ex-VAT, net of discounts; the order line's
    /// price when absent.
    pub unit_price: Option<String>,
}

/// An extra landed cost as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LandedCostInput {
    /// `freight`, `duty`, `idf`, `rdl`, `clearing` or `other`.
    pub kind: String,
    /// KES ex-VAT, whole cents.
    pub amount: String,
    pub description: Option<String>,
    /// The VAT charged on it, whole cents; none when the supplier charged none.
    pub vat_amount: Option<String>,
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
    pub landed_costs: Vec<LandedCostInput>,
}

/// Changes to a draft as typed; `None` leaves a field, `Some(None)` clears the notes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReceiptEdit {
    pub location_id: Option<LocationId>,
    pub supplier_document: Option<String>,
    pub received_on: Option<String>,
    pub notes: Option<Option<String>>,
    pub lines: Option<Vec<ReceiptLineInput>>,
    /// Replaces every landed cost; an empty list removes them.
    pub landed_costs: Option<Vec<LandedCostInput>>,
}

/// A release or hold as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QualityInput {
    /// `release`, `hold` or `reject`.
    pub outcome: String,
    pub quantity: u64,
    /// The receipt line's unit when absent; any approved unit of the SKU, or its base unit.
    pub unit_code: Option<String>,
    /// For a hold: `damaged` (the default), `on_hold` or `expired`.
    pub bucket: Option<String>,
    /// Required for a hold or a rejection.
    pub reason: Option<String>,
    /// `quarantine` (the default), or `on_hold` to release or reject stock held earlier.
    pub from_bucket: Option<String>,
}

fn push(errors: &mut Vec<FieldError>, field: impl Into<String>, message: impl Into<String>) {
    errors.push(FieldError {
        field: field.into(),
        message: message.into(),
    });
}

/// `YYYY-MM-DD`.
pub(crate) fn day(raw: &str) -> Option<Date> {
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
        let unit_price = match l.unit_price.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(raw) => money("unit_price", raw)
                .map_err(|(f, m)| push(errors, at(f), m))
                .ok(),
        };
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
                unit_price,
            });
        }
    }
    out
}

/// Every landed cost checked.
fn landed_costs(input: &[LandedCostInput], errors: &mut Vec<FieldError>) -> Vec<LandedCharge> {
    if input.len() > MAX_CHARGES {
        push(
            errors,
            "landed_costs",
            format!("a receipt has at most {MAX_CHARGES} landed costs"),
        );
    }
    let mut out = Vec::with_capacity(input.len());
    for (i, c) in input.iter().enumerate() {
        let at = |field: &str| format!("landed_costs[{i}].{field}");
        let kind = c
            .kind
            .trim()
            .parse::<LandedCostKind>()
            .map_err(|_| {
                push(
                    errors,
                    at("kind"),
                    "must be freight, duty, idf, rdl, clearing or other",
                )
            })
            .ok();
        let amount = money("amount", &c.amount)
            .map_err(|(f, m)| push(errors, at(f), m))
            .ok();
        let description = match c.description.as_deref().map(str::trim) {
            None | Some("") => Some(None),
            Some(d) if d.chars().count() <= 200 => Some(Some(d.to_owned())),
            Some(_) => {
                push(errors, at("description"), "has at most 200 characters");
                None
            }
        };
        let vat_amount = match c.vat_amount.as_deref().map(str::trim) {
            None | Some("") => Some(None),
            Some(raw) => money("vat_amount", raw)
                .map(Some)
                .map_err(|(f, m)| push(errors, at(f), m))
                .ok(),
        };
        if let (Some(kind), Some(amount), Some(description), Some(vat_amount)) =
            (kind, amount, description, vat_amount)
        {
            out.push(LandedCharge {
                kind,
                amount,
                description,
                vat_amount,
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
    let landed_costs = landed_costs(&input.landed_costs, &mut errors);
    match (supplier_document, received_on) {
        (Some(supplier_document), Some(received_on)) if errors.is_empty() => Ok(NewGoodsReceipt {
            order: input.purchase_order_id,
            location: input.location_id,
            supplier_document,
            received_on,
            notes,
            lines,
            landed_costs,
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
        landed_costs: edit
            .landed_costs
            .as_deref()
            .map(|c| landed_costs(c, &mut errors)),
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
        .map(|r| visible(principal, r))
}

/// Landed cost per line is cost (BD-43): only holders of `pricing.manage` or
/// `pricing.approve` see it. Others get the receipt without it (review 2026-12-06).
fn visible(principal: &Principal, mut receipt: GoodsReceipt) -> GoodsReceipt {
    if !crate::pricing::can_read_cost(principal) {
        for line in &mut receipt.lines {
            line.cost = None;
        }
    }
    receipt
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
        .map(|r| visible(principal, r))
        .ok_or(AppError::NotFound("goods receipt"))
}

pub async fn list_receipts<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    filter: &ReceiptFilter,
    page: Page,
) -> AppResult<Paged<GoodsReceipt>> {
    principal.require(Permission::PurchaseOrderRead)?;
    let mut paged = store
        .list_receipts(principal.organization_id(), filter, page)
        .await?;
    paged.items = paged
        .items
        .into_iter()
        .map(|r| visible(principal, r))
        .collect();
    Ok(paged)
}

/// Every field of a decision that is wrong, or the decision to record. `line_unit` is the
/// receipt line's unit, used when none is given.
pub fn new_decision(
    receipt: GoodsReceiptId,
    line_no: i16,
    line_unit: &str,
    input: &QualityInput,
) -> AppResult<NewQualityDecision> {
    let mut errors = Vec::new();
    let outcome = match input.outcome.trim() {
        "release" => Some(QualityOutcome::Release),
        "hold" => Some(QualityOutcome::Hold),
        "reject" => Some(QualityOutcome::Reject),
        _ => {
            push(&mut errors, "outcome", "must be release, hold or reject");
            None
        }
    };
    let from_bucket = match input.from_bucket.as_deref().map(str::trim) {
        None | Some("quarantine") => Some(StockBucket::Quarantine),
        Some("on_hold") if outcome != Some(QualityOutcome::Hold) => Some(StockBucket::OnHold),
        Some("on_hold") => {
            push(
                &mut errors,
                "from_bucket",
                "stock on hold is released or rejected",
            );
            None
        }
        Some(_) => {
            push(&mut errors, "from_bucket", "must be quarantine or on_hold");
            None
        }
    };
    let quantity = match i64::try_from(input.quantity) {
        Ok(0) => {
            push(&mut errors, "quantity", "must be at least 1");
            None
        }
        Ok(q) => Some(q),
        Err(_) => {
            push(&mut errors, "quantity", "is too large");
            None
        }
    };
    let unit = UnitCode::parse("unit_code", input.unit_code.as_deref().unwrap_or(line_unit))
        .map_err(|e| match AppError::from(e) {
            AppError::Validation(fields) => errors.extend(fields),
            other => push(&mut errors, "unit_code", other.to_string()),
        })
        .ok();
    let asked = match input.bucket.as_deref().map(str::trim) {
        None => Some(None),
        Some(raw) => match raw.parse::<StockBucket>() {
            Ok(b) => Some(Some(b)),
            Err(_) => {
                push(
                    &mut errors,
                    "bucket",
                    "must be available, on_hold, damaged, expired or rejected",
                );
                None
            }
        },
    };
    let mut bucket = None;
    let mut reason = None;
    if let Some(outcome) = outcome {
        if let Some(asked) = asked {
            bucket = target_bucket(outcome, asked)
                .map_err(|e| push(&mut errors, e.field, e.message))
                .ok();
        }
        reason = decision_reason(outcome, input.reason.as_deref())
            .map_err(|e| push(&mut errors, e.field, e.message))
            .ok();
    }
    match (outcome, quantity, unit, bucket, reason, from_bucket) {
        (
            Some(outcome),
            Some(quantity),
            Some(unit),
            Some(bucket),
            Some(reason),
            Some(from_bucket),
        ) if errors.is_empty() => Ok(NewQualityDecision {
            receipt,
            line_no,
            outcome,
            from_bucket,
            bucket,
            quantity,
            unit,
            reason,
        }),
        _ => Err(AppError::Validation(errors)),
    }
}

/// Releases, holds or rejects part of a posted receipt line. Needs `inventory.quality.release`
/// at the receipt's site; whoever drafted or posted the receipt is refused (`SELF_APPROVAL`,
/// D22). At a site with the `receiving_qa` flag a release or rejection is signed as a review
/// and confirmed by a second person instead (`SECOND_PERSON_REQUIRED`).
pub async fn decide_quality<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: GoodsReceiptId,
    line_no: i16,
    input: &QualityInput,
) -> AppResult<QualityDecision> {
    let receipt = store
        .get_receipt(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("goods receipt"))?;
    principal.require_at(Permission::QualityRelease, receipt.branch_id)?;
    let line = receipt
        .lines
        .iter()
        .find(|l| l.line_no == line_no)
        .ok_or(AppError::NotFound("goods receipt line"))?;
    let new = new_decision(id, line_no, &line.unit_code, input)?;
    store
        .decide_quality(&principal.command(request_id, Some(idempotency)), &new)
        .await
}

/// A receipt's releases and holds, oldest first. Needs `procurement.po.read`.
pub async fn list_decisions<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    id: GoodsReceiptId,
) -> AppResult<Vec<QualityDecision>> {
    principal.require(Permission::PurchaseOrderRead)?;
    store
        .get_receipt(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("goods receipt"))?;
    store.list_decisions(principal.organization_id(), id).await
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
            unit_price: None,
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
            ..good.clone()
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
        let priced = ReceiptInput {
            lines: vec![
                ReceiptLineInput {
                    unit_price: Some(" 1250.50 ".into()),
                    ..line(1, 2, "P1")
                },
                ReceiptLineInput {
                    unit_price: Some("1.005".into()),
                    ..line(1, 2, "P2")
                },
            ],
            landed_costs: vec![
                LandedCostInput {
                    kind: "freight".into(),
                    amount: "350.00".into(),
                    description: Some(" Truck ".into()),
                    vat_amount: None,
                },
                LandedCostInput {
                    kind: "storage".into(),
                    amount: "0".into(),
                    description: None,
                    vat_amount: None,
                },
            ],
            ..good.clone()
        };
        assert_eq!(
            fields(new_receipt(&priced)),
            [
                "lines[1].unit_price",
                "landed_costs[1].kind",
                "landed_costs[1].amount"
            ]
        );
        let ok = new_receipt(&ReceiptInput {
            lines: priced.lines[..1].to_vec(),
            landed_costs: priced.landed_costs[..1].to_vec(),
            ..good.clone()
        })
        .expect("priced");
        assert_eq!(
            ok.lines[0].unit_price.map(|p| p.to_string()).as_deref(),
            Some("1250.5")
        );
        assert_eq!(ok.landed_costs[0].description.as_deref(), Some("Truck"));
        assert_eq!(
            fields(receipt_changes(&ReceiptEdit {
                lines: Some(vec![]),
                ..Default::default()
            })),
            ["lines"]
        );
    }

    #[test]
    fn a_decision_is_checked_field_by_field() {
        let id = GoodsReceiptId::new();
        let release = QualityInput {
            outcome: "release".into(),
            quantity: 3,
            ..Default::default()
        };
        let decided = new_decision(id, 2, "box", &release).expect("release");
        assert_eq!(
            (
                decided.line_no,
                decided.outcome,
                decided.bucket,
                decided.quantity,
                decided.unit.as_str(),
                decided.reason
            ),
            (
                2,
                QualityOutcome::Release,
                StockBucket::Available,
                3,
                "box",
                None
            )
        );
        let hold = QualityInput {
            outcome: " hold ".into(),
            quantity: 20,
            unit_code: Some("capsule".into()),
            reason: Some(" Crushed ".into()),
            ..Default::default()
        };
        let held = new_decision(id, 1, "box", &hold).expect("hold");
        assert_eq!(
            (held.bucket, held.unit.as_str(), held.reason.as_deref()),
            (StockBucket::Damaged, "capsule", Some("Crushed"))
        );
        assert_eq!(
            fields(new_decision(id, 1, "box", &QualityInput::default())),
            ["outcome", "quantity"]
        );
        assert_eq!(
            fields(new_decision(
                id,
                1,
                "box",
                &QualityInput {
                    outcome: "hold".into(),
                    quantity: u64::MAX,
                    unit_code: Some("".into()),
                    bucket: Some("available".into()),
                    reason: None,
                    from_bucket: None,
                }
            )),
            ["quantity", "unit_code", "bucket", "reason"]
        );
        assert_eq!(
            fields(new_decision(
                id,
                1,
                "box",
                &QualityInput {
                    bucket: Some("lost".into()),
                    ..release
                }
            )),
            ["bucket"]
        );
    }
}
