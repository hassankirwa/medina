//! Purchase order use cases (increment 7.2, ADR 0013).
//!
//! Procurement (`procurement.po.draft`) drafts, submits, issues, cancels and closes; the
//! director (`procurement.po.approve`) approves or returns, and never an order they drafted,
//! edited or submitted (BD-16). `procurement.po.read` reads.

use std::collections::BTreeMap;

use medina_domain::catalogue::packaging::{DiscreteQuantity, UnitCode};
use medina_domain::identity::Permission;
use medina_domain::organization::BranchKind;
use medina_domain::procurement::ProcurementError;
use medina_domain::procurement::order::{
    IssueMethod, MAX_LINES, OrderAction, PurchaseOrderStatus, issue_reference, notes, reason,
    unit_price,
};
use medina_domain::shared::ids::{BranchId, PurchaseOrderId, SkuId, SupplierId, UserId};
use time::{Date, Month};

use crate::catalogue::{list_text, quantity_error};
use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::procurement::{
    Issue, NewOrderLine, NewPurchaseOrder, OrderChanges, OrderFilter, OrderStep, PurchaseOrder,
    PurchaseOrderStore,
};
use crate::ports::store::{Branch, OrganizationStore};

/// Only the main warehouse buys from suppliers; branches are supplied by transfer (user
/// 2026-12-15). Applies to new orders only: existing branch orders are received as before.
pub const MAIN_WAREHOUSE_ONLY: &str =
    "purchase orders are raised by the main warehouse; branches are supplied by transfer";

/// An order's number as people see it: "PO-00012" (the screens show the same).
pub fn order_number(number: i64) -> String {
    format!("PO-{number:05}")
}

/// Checks the receiving site of a new order.
pub fn receiving_site(site: Option<&Branch>) -> AppResult<()> {
    match site {
        None => Err(AppError::NotFound("branch")),
        Some(b) if b.kind != BranchKind::MainWarehouse => {
            Err(AppError::field("branch_id", MAIN_WAREHOUSE_ONLY))
        }
        Some(_) => Ok(()),
    }
}

/// A line as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineInput {
    pub sku_id: SkuId,
    pub unit_code: String,
    pub quantity: u64,
    pub unit_price: Option<String>,
}

/// A new order as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderInput {
    pub supplier_id: SupplierId,
    pub branch_id: BranchId,
    pub expected_on: Option<String>,
    pub notes: Option<String>,
    pub lines: Vec<LineInput>,
}

/// Changes to a draft as typed; `None` leaves a field, `Some(None)` clears it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderEdit {
    pub expected_on: Option<Option<String>>,
    pub notes: Option<Option<String>>,
    pub lines: Option<Vec<LineInput>>,
}

/// What a step carries, as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepInput {
    pub reason: Option<String>,
    pub method: Option<String>,
    pub reference: Option<String>,
}

fn push(errors: &mut Vec<FieldError>, field: impl Into<String>, message: impl Into<String>) {
    errors.push(FieldError {
        field: field.into(),
        message: message.into(),
    });
}

fn domain(errors: &mut Vec<FieldError>, prefix: &str, e: ProcurementError) {
    push(errors, format!("{prefix}{}", e.field), e.message);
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

fn expected_on(raw: Option<&str>, errors: &mut Vec<FieldError>) -> Option<Date> {
    let raw = raw.map(str::trim).filter(|r| !r.is_empty())?;
    let date = day(raw);
    if date.is_none() {
        push(errors, "expected_on", "must be a date such as 2026-12-31");
    }
    date
}

/// Every line checked; the store then checks each against the catalogue and the supplier.
fn lines(input: &[LineInput], errors: &mut Vec<FieldError>) -> Vec<NewOrderLine> {
    if input.is_empty() {
        push(errors, "lines", "an order needs at least one line");
    }
    if input.len() > MAX_LINES {
        push(
            errors,
            "lines",
            format!("an order has at most {MAX_LINES} lines"),
        );
    }
    let mut seen: BTreeMap<(SkuId, String), usize> = BTreeMap::new();
    let mut out = Vec::with_capacity(input.len());
    for (i, l) in input.iter().enumerate() {
        let at = |field: &str| format!("lines[{i}].{field}");
        let unit = UnitCode::parse("unit_code", &l.unit_code)
            .map_err(|e| push(errors, at("unit_code"), e.to_string()))
            .ok();
        let quantity = DiscreteQuantity::new("quantity", l.quantity)
            .ok()
            .filter(|q| i64::try_from(q.get()).is_ok());
        if quantity.is_none() {
            push(
                errors,
                at("quantity"),
                "must be a whole number of units above zero",
            );
        }
        let price = match l.unit_price.as_deref() {
            None => Some(None),
            Some(raw) => unit_price(raw)
                .map(Some)
                .map_err(|e| domain(errors, &format!("lines[{i}]."), e))
                .ok(),
        };
        if let Some(unit) = &unit {
            let key = (l.sku_id, unit.as_str().to_owned());
            if let Some(first) = seen.insert(key, i) {
                push(
                    errors,
                    at("sku_id"),
                    format!("line {first} already orders this SKU in this unit"),
                );
            }
        }
        if let (Some(unit), Some(quantity), Some(unit_price)) = (unit, quantity, price) {
            out.push(NewOrderLine {
                sku: l.sku_id,
                unit,
                quantity: quantity.get(),
                unit_price,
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

/// Every field of a new order that is wrong, or the order to draft.
pub fn new_order(input: &OrderInput) -> AppResult<NewPurchaseOrder> {
    let mut errors = Vec::new();
    let expected_on = expected_on(input.expected_on.as_deref(), &mut errors);
    let notes = notes(input.notes.as_deref())
        .map_err(|e| domain(&mut errors, "", e))
        .ok()
        .flatten();
    let lines = lines(&input.lines, &mut errors);
    let order = NewPurchaseOrder {
        supplier: input.supplier_id,
        branch: input.branch_id,
        expected_on,
        notes,
        lines,
    };
    checked(order, errors)
}

/// Every field of an edit that is wrong, or the changes to make.
pub fn order_changes(edit: &OrderEdit) -> AppResult<OrderChanges> {
    let mut errors = Vec::new();
    let changes = OrderChanges {
        expected_on: edit
            .expected_on
            .as_ref()
            .map(|raw| expected_on(raw.as_deref(), &mut errors)),
        notes: edit.notes.as_ref().map(|raw| {
            notes(raw.as_deref())
                .map_err(|e| domain(&mut errors, "", e))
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

/// What `action` carries: a reason to return, cancel or close; how it was sent to issue.
pub fn order_step(action: OrderAction, input: &StepInput) -> AppResult<OrderStep> {
    let mut errors = Vec::new();
    let reason = if action.needs_reason() {
        reason(input.reason.as_deref())
            .map_err(|e| domain(&mut errors, "", e))
            .ok()
    } else {
        if input.reason.is_some() {
            push(
                &mut errors,
                "reason",
                "is given only to return, cancel or close",
            );
        }
        None
    };
    let issue = if action == OrderAction::Issue {
        let method = match input.method.as_deref() {
            None => {
                push(&mut errors, "method", "say how the order was sent");
                None
            }
            Some(raw) => raw
                .parse::<IssueMethod>()
                .map_err(|_| {
                    push(
                        &mut errors,
                        "method",
                        "must be email, phone, whatsapp, in_person, portal or other",
                    )
                })
                .ok(),
        };
        let reference = issue_reference(input.reference.as_deref())
            .map_err(|e| domain(&mut errors, "", e))
            .ok()
            .flatten();
        method.map(|method| Issue { method, reference })
    } else {
        if input.method.is_some() || input.reference.is_some() {
            push(&mut errors, "method", "is given only to issue an order");
        }
        None
    };
    checked(
        OrderStep {
            action,
            reason,
            issue,
        },
        errors,
    )
}

/// The status `action` leads to for `actor`. `makers` are everyone who drafted, edited or
/// submitted the order: none of them may approve it.
pub fn decide_step(
    order: &PurchaseOrder,
    makers: &[UserId],
    actor: UserId,
    action: OrderAction,
) -> AppResult<PurchaseOrderStatus> {
    let next = order.status.after(action).ok_or_else(|| {
        AppError::InvalidState(format!(
            "cannot {action} a purchase order that is {}",
            order.status
        ))
    })?;
    if action == OrderAction::Approve {
        if makers.is_empty() {
            return Err(AppError::internal("approval needs the order's makers"));
        }
        if makers.contains(&actor) {
            return Err(AppError::SelfApproval);
        }
    }
    Ok(next)
}

/// Line errors from the store name the line as `lines[i]`; quantity errors keep their codes.
pub fn line_quantity_error(
    i: usize,
    error: medina_domain::catalogue::packaging::QuantityError,
) -> AppError {
    match quantity_error(error) {
        AppError::InvalidValue {
            code,
            field,
            message,
        } => AppError::InvalidValue {
            code,
            field: format!("lines[{i}].{field}"),
            message,
        },
        AppError::Validation(fields) => AppError::Validation(
            fields
                .into_iter()
                .map(|f| FieldError {
                    field: format!("lines[{i}].{}", f.field),
                    message: f.message,
                })
                .collect(),
        ),
        other => other,
    }
}

pub async fn create_order<S: PurchaseOrderStore + OrganizationStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &OrderInput,
) -> AppResult<PurchaseOrder> {
    principal.require(Permission::PurchaseOrderDraft)?;
    let new = new_order(input)?;
    receiving_site(
        store
            .get_branch(principal.organization_id(), input.branch_id)
            .await?
            .as_ref(),
    )?;
    store
        .create_order(&principal.command(request_id, Some(idempotency)), &new)
        .await
}

pub async fn update_order<S: PurchaseOrderStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: PurchaseOrderId,
    expected_version: i32,
    edit: &OrderEdit,
) -> AppResult<PurchaseOrder> {
    principal.require(Permission::PurchaseOrderDraft)?;
    let changes = order_changes(edit)?;
    store
        .update_order(
            &principal.command(request_id, None),
            id,
            expected_version,
            &changes,
        )
        .await
}

pub async fn take_step<S: PurchaseOrderStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: PurchaseOrderId,
    action: OrderAction,
    input: &StepInput,
) -> AppResult<PurchaseOrder> {
    principal.require(if action.is_approval() {
        Permission::PurchaseOrderApprove
    } else {
        Permission::PurchaseOrderDraft
    })?;
    let step = order_step(action, input)?;
    store
        .order_step(&principal.command(request_id, Some(idempotency)), id, &step)
        .await
}

pub async fn get_order<S: PurchaseOrderStore>(
    store: &S,
    principal: &Principal,
    id: PurchaseOrderId,
) -> AppResult<PurchaseOrder> {
    principal.require(Permission::PurchaseOrderRead)?;
    store
        .get_order(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("purchase order"))
}

pub async fn list_orders<S: PurchaseOrderStore>(
    store: &S,
    principal: &Principal,
    filter: &OrderFilter,
    page: Page,
) -> AppResult<Paged<PurchaseOrder>> {
    principal.require(Permission::PurchaseOrderRead)?;
    let filter = OrderFilter {
        text: list_text(filter.text.as_deref())?.map(str::to_owned),
        ..filter.clone()
    };
    store
        .list_orders(principal.organization_id(), &filter, page)
        .await
}

#[cfg(test)]
mod tests {
    use medina_domain::shared::ids::PurchaseOrderId;
    use time::OffsetDateTime;

    use super::*;

    fn fields(result: AppResult<impl std::fmt::Debug>) -> Vec<String> {
        match result {
            Err(AppError::Validation(fields)) => fields.into_iter().map(|f| f.field).collect(),
            other => panic!("{other:?}"),
        }
    }

    fn line(sku: SkuId, unit: &str, quantity: u64) -> LineInput {
        LineInput {
            sku_id: sku,
            unit_code: unit.into(),
            quantity,
            unit_price: None,
        }
    }

    #[test]
    fn a_new_order_is_checked_line_by_line() {
        let (a, b) = (SkuId::new(), SkuId::new());
        let good = OrderInput {
            supplier_id: SupplierId::new(),
            branch_id: BranchId::new(),
            expected_on: Some("2026-12-31".into()),
            notes: Some(" Deliver to the back door ".into()),
            lines: vec![
                LineInput {
                    unit_price: Some("1250.50".into()),
                    ..line(a, "box", 3)
                },
                line(b, "box", 1),
            ],
        };
        let order = new_order(&good).expect("order");
        assert_eq!(
            order.expected_on.map(|d| d.to_string()),
            Some("2026-12-31".into())
        );
        assert_eq!(order.notes.as_deref(), Some("Deliver to the back door"));
        assert_eq!(
            order.lines[0].unit_price.map(|p| p.to_string()),
            Some("1250.5".into())
        );
        assert_eq!(fields(new_order(&OrderInput::default())), ["lines"]);
        let bad = OrderInput {
            expected_on: Some("31/12/2026".into()),
            lines: vec![
                line(a, "Box!", 1),
                line(a, "box", 0),
                LineInput {
                    unit_price: Some("1.005".into()),
                    ..line(b, "box", 1)
                },
                line(b, "box", 2),
            ],
            ..good
        };
        assert_eq!(
            fields(new_order(&bad)),
            [
                "expected_on",
                "lines[0].unit_code",
                "lines[1].quantity",
                "lines[2].unit_price",
                "lines[3].sku_id",
            ]
        );
        assert_eq!(fields(order_changes(&OrderEdit::default())), ["body"]);
        let cleared = order_changes(&OrderEdit {
            notes: Some(None),
            ..Default::default()
        })
        .expect("clear notes");
        assert_eq!(cleared.notes, Some(None));
        assert_eq!(
            fields(order_changes(&OrderEdit {
                lines: Some(vec![]),
                ..Default::default()
            })),
            ["lines"]
        );
    }

    #[test]
    fn steps_carry_what_they_need() {
        let reasoned = StepInput {
            reason: Some(" Supplier closed ".into()),
            ..Default::default()
        };
        for action in [OrderAction::Return, OrderAction::Cancel, OrderAction::Close] {
            assert_eq!(
                fields(order_step(action, &StepInput::default())),
                ["reason"]
            );
            let step = order_step(action, &reasoned).expect("reasoned step");
            assert_eq!(step.reason.as_deref(), Some("Supplier closed"));
        }
        assert_eq!(
            fields(order_step(OrderAction::Approve, &reasoned)),
            ["reason"]
        );
        assert_eq!(
            fields(order_step(OrderAction::Issue, &StepInput::default())),
            ["method"]
        );
        let issued = order_step(
            OrderAction::Issue,
            &StepInput {
                method: Some("email".into()),
                reference: Some(" sent to orders desk ".into()),
                ..Default::default()
            },
        )
        .expect("issue");
        assert_eq!(
            issued.issue,
            Some(Issue {
                method: IssueMethod::Email,
                reference: Some("sent to orders desk".into()),
            })
        );
        assert_eq!(
            fields(order_step(
                OrderAction::Issue,
                &StepInput {
                    method: Some("fax".into()),
                    ..Default::default()
                }
            )),
            ["method"]
        );
        assert_eq!(
            fields(order_step(
                OrderAction::Submit,
                &StepInput {
                    method: Some("email".into()),
                    ..Default::default()
                }
            )),
            ["method"]
        );
    }

    #[test]
    fn nobody_approves_an_order_they_made() {
        let (maker, editor, checker) = (UserId::new(), UserId::new(), UserId::new());
        let now = OffsetDateTime::now_utc();
        let order = PurchaseOrder {
            id: PurchaseOrderId::new(),
            number: 1,
            supplier_id: SupplierId::new(),
            branch_id: BranchId::new(),
            status: PurchaseOrderStatus::Submitted,
            expected_on: None,
            notes: None,
            lines: vec![],
            created_by: maker,
            created_at: now,
            updated_by: editor,
            updated_at: now,
            submitted_by: Some(maker),
            submitted_at: Some(now),
            approved_by: None,
            approved_at: None,
            return_comment: None,
            issue_method: None,
            issue_reference: None,
            issued_by: None,
            issued_at: None,
            ended_by: None,
            ended_at: None,
            end_reason: None,
            version: 2,
        };
        let makers = [maker, editor];
        for who in makers {
            assert_eq!(
                decide_step(&order, &makers, who, OrderAction::Approve),
                Err(AppError::SelfApproval)
            );
        }
        assert_eq!(
            decide_step(&order, &makers, checker, OrderAction::Approve),
            Ok(PurchaseOrderStatus::Approved)
        );
        // A maker may still send it back, and without makers nobody may approve.
        assert_eq!(
            decide_step(&order, &makers, maker, OrderAction::Return),
            Ok(PurchaseOrderStatus::Draft)
        );
        assert!(matches!(
            decide_step(&order, &[], checker, OrderAction::Approve),
            Err(AppError::Internal(_))
        ));
        assert!(matches!(
            decide_step(&order, &makers, checker, OrderAction::Issue),
            Err(AppError::InvalidState(_))
        ));
    }

    #[test]
    fn only_the_main_warehouse_buys() {
        let now = OffsetDateTime::now_utc();
        let site = |kind| Branch {
            id: BranchId::new(),
            code: "X".into(),
            name: "X".into(),
            kind,
            timezone: "Africa/Nairobi".into(),
            active: true,
            version: 1,
            created_at: now,
            updated_at: now,
        };
        assert_eq!(
            receiving_site(Some(&site(BranchKind::MainWarehouse))),
            Ok(())
        );
        assert_eq!(
            fields(receiving_site(Some(&site(BranchKind::Branch)))),
            ["branch_id"]
        );
        assert_eq!(receiving_site(None), Err(AppError::NotFound("branch")));
    }
}
