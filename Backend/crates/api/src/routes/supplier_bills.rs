//! Supplier bill routes (plan `finance` phase 4.1; designs P1, P2; ADR 0017). Reading needs
//! `finance.read`; entering, editing, submitting, posting and cancelling need `finance.manage`;
//! approving or sending back needs `finance.approve`, never by the bill's makers.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::identity::Principal;
use medina_application::ports::supplier_bills::{Bill, BillFilter};
use medina_application::supplier_bills::{self, BillEdit, HeaderInput, LineEdit, NewBillInput};
use medina_domain::shared::ids::{SupplierBillId, SupplierId};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::supplier_bills::{
    BillDto, BillPage, BillQuery, BillStepDto, BillStepRequest, CreateBillRequest, UnbilledQuery,
    UnbilledReceiptDto, UpdateBillRequest, unbilled,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::routes::finance::iso_date;

async fn dto(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    bill: Bill,
) -> Result<BillDto, ApiError> {
    let preview = supplier_bills::preview(&state.directory, p, &bill)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(BillDto::new(bill, preview))
}

/// Supplier bills, newest first, filtered by supplier, status, due date or open exceptions,
/// or searched by invoice number, BILL number or supplier. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/bills", operation_id = "list_supplier_bills", tag = "finance", security(("bearer" = [])),
    params(BillQuery),
    responses(
        (status = 200, body = BillPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `due_by`, `q` or `limit`"),
    ))]
pub async fn list_bills(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<BillQuery>,
) -> Result<Json<BillPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = BillFilter {
        supplier: q.supplier_id.map(SupplierId::from_uuid),
        status: q.status.map(Into::into),
        due_by: q
            .due_by
            .as_deref()
            .map(|d| iso_date(&ctx, "due_by", d))
            .transpose()?,
        exceptions: q.exceptions.unwrap_or(false),
        search: q.q,
    };
    let result = supplier_bills::list_bills(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(BillPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// The supplier's posted receipts with lines not yet billed, oldest first, each line with what
/// was ordered and received and at what price. Requires `finance.manage`.
#[utoipa::path(get, path = "/api/v1/finance/bills/unbilled-receipts", operation_id = "list_unbilled_receipts", tag = "finance", security(("bearer" = [])),
    params(UnbilledQuery),
    responses(
        (status = 200, body = Vec<UnbilledReceiptDto>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn unbilled_receipts(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<UnbilledQuery>,
) -> Result<Json<Vec<UnbilledReceiptDto>>, ApiError> {
    let lines =
        supplier_bills::unbilled_lines(&state.directory, &p, SupplierId::from_uuid(q.supplier_id))
            .await
            .map_err(|e| ctx.err(e))?;
    Ok(Json(unbilled(lines)))
}

/// Enters a draft bill from posted receipts of one supplier at one site: each line not yet
/// billed is prefilled with what was received at the received price, under `tax_code`. The
/// due date defaults to the supplier's terms. Requires `finance.manage`, approved tax codes and
/// an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/bills", operation_id = "create_supplier_bill", tag = "finance", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CreateBillRequest,
    responses(
        (status = 201, body = BillDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "No such supplier"),
        (status = 409, body = ErrorBody, description = "DUPLICATE_SUPPLIER_INVOICE, BILLED_ALREADY, TAX_SETTINGS_NOT_APPROVED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `receipt_ids` (not posted, not this supplier's, nothing left to bill, more than one site), `tax_code`, `supplier_invoice`, dates"),
    ))]
pub async fn create_bill(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CreateBillRequest>,
) -> Result<(StatusCode, Json<BillDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "finance.bill.create", "", &req)?;
    let bill_date = iso_date(&ctx, "bill_date", &req.bill_date)?;
    let due_date = req
        .due_date
        .as_deref()
        .map(|d| iso_date(&ctx, "due_date", d))
        .transpose()?;
    let bill = supplier_bills::create_bill(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &NewBillInput {
            supplier: SupplierId::from_uuid(req.supplier_id),
            receipts: req.receipt_ids.clone(),
            tax_code: req.tax_code.clone(),
            header: HeaderInput {
                supplier_invoice: req.supplier_invoice.clone(),
                bill_date,
                due_date,
                notes: req.notes.clone(),
            },
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(dto(&state, &ctx, &p, bill).await?),
    ))
}

/// One bill with its lines, the match of each, and while it has not posted the entry it
/// would post. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/bills/{bill_id}", operation_id = "get_supplier_bill", tag = "finance", security(("bearer" = [])),
    params(("bill_id" = Uuid, Path)),
    responses(
        (status = 200, body = BillDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_bill(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<BillDto>, ApiError> {
    let bill = supplier_bills::get_bill(&state.directory, &p, SupplierBillId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&state, &ctx, &p, bill).await?))
}

/// Edits a draft: the header, and lines' billed quantity, price, tax code and decision. A
/// decision on a line that no longer differs is cleared; hold and dispute need a note.
/// Requires `finance.manage`.
#[utoipa::path(patch, path = "/api/v1/finance/bills/{bill_id}", operation_id = "update_supplier_bill", tag = "finance", security(("bearer" = [])),
    params(("bill_id" = Uuid, Path)),
    request_body = UpdateBillRequest,
    responses(
        (status = 200, body = BillDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not a draft), DUPLICATE_SUPPLIER_INVOICE or TAX_SETTINGS_NOT_APPROVED"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `lines[i].…`, `supplier_invoice`, dates"),
    ))]
pub async fn update_bill(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<UpdateBillRequest>,
) -> Result<Json<BillDto>, ApiError> {
    let id = SupplierBillId::from_uuid(id);
    let header = if req.supplier_invoice.is_some()
        || req.bill_date.is_some()
        || req.due_date.is_some()
        || req.notes.is_some()
    {
        let current = supplier_bills::get_bill(&state.directory, &p, id)
            .await
            .map_err(|e| ctx.err(e))?;
        Some(HeaderInput {
            supplier_invoice: req
                .supplier_invoice
                .clone()
                .unwrap_or(current.header.supplier_invoice),
            bill_date: match req.bill_date.as_deref() {
                Some(d) => iso_date(&ctx, "bill_date", d)?,
                None => current.header.bill_date,
            },
            due_date: match req.due_date.as_deref() {
                Some(d) => Some(iso_date(&ctx, "due_date", d)?),
                None if req.bill_date.is_some() => None,
                None => Some(current.header.due_date),
            },
            notes: match &req.notes {
                Some(n) => Some(n.clone()),
                None => current.header.notes,
            },
        })
    } else {
        None
    };
    let edit = BillEdit {
        header,
        lines: req
            .lines
            .iter()
            .map(|l| LineEdit {
                line_no: l.line_no,
                quantity: l.quantity,
                unit_price: l.unit_price.clone(),
                tax_code: l.tax_code.clone(),
                decision: l.decision.map(|d| d.as_str().to_owned()),
                decision_note: l.decision_note.clone(),
            })
            .collect(),
    };
    let bill = supplier_bills::update_bill(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        id,
        req.expected_version,
        &edit,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&state, &ctx, &p, bill).await?))
}

/// Moves a bill on:
/// - `submit` a draft with accepted differences for approval (`finance.manage`);
/// - `approve` it, or `reject` it back to draft with a `comment` (`finance.approve`, never by
///   whoever drafted, last edited or submitted it);
/// - `post` a draft with nothing to approve, or an approved bill (`finance.manage`, not its
///   approver): the Purchases entry is posted on the bill date and the bill is numbered;
/// - `cancel` any bill that has not posted, with a `comment` as the reason (`finance.manage`);
///   its receipt lines can then be billed again.
///
/// Requires an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/bills/{bill_id}/{step}", operation_id = "step_supplier_bill", tag = "finance", security(("bearer" = [])),
    params(("bill_id" = Uuid, Path), ("step" = BillStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = BillStepRequest,
    responses(
        (status = 200, body = BillDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, BILL_EXCEPTIONS (a line undecided), BILL_ON_HOLD (held or disputed), BILL_NEEDS_APPROVAL, NO_APPROVAL_NEEDED, BILL_LINE_UNPRICED, BILL_ACCOUNTS, TAX_SETTINGS_NOT_APPROVED, PERIOD_CLOSED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment`"),
    ))]
pub async fn step_bill(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, BillStepDto)>,
    ApiJson(req): ApiJson<BillStepRequest>,
) -> Result<Json<BillDto>, ApiError> {
    let operation = match step {
        BillStepDto::Submit => "finance.bill.submit",
        BillStepDto::Approve => "finance.bill.approve",
        BillStepDto::Reject => "finance.bill.reject",
        BillStepDto::Post => "finance.bill.post",
        BillStepDto::Cancel => "finance.bill.cancel",
    };
    let key = idempotency_key(&headers, &ctx, operation, &id.to_string(), &req)?;
    let id = SupplierBillId::from_uuid(id);
    let dir = &state.directory;
    let rid = ctx.request_id.clone();
    let v = req.expected_version;
    let comment = req.comment.as_deref();
    let bill = match step {
        BillStepDto::Submit => supplier_bills::submit_bill(dir, &p, rid, key, id, v).await,
        BillStepDto::Approve => {
            supplier_bills::decide_bill(dir, &p, rid, key, id, v, true, comment).await
        }
        BillStepDto::Reject => {
            supplier_bills::decide_bill(dir, &p, rid, key, id, v, false, comment).await
        }
        BillStepDto::Post => supplier_bills::post_bill(dir, &p, rid, key, id, v).await,
        BillStepDto::Cancel => supplier_bills::cancel_bill(dir, &p, rid, key, id, v, comment).await,
    }
    .map_err(|e| ctx.err(e))?;
    Ok(Json(dto(&state, &ctx, &p, bill).await?))
}
