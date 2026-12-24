//! Purchase order routes (increment 7.2, ADR 0013): draft, approval by a second person,
//! issue, cancel and close.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::context::Page;
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::procurement::{OrderFilter, PurchaseOrder};
use medina_application::purchase_order_documents;
use medina_application::purchase_order_emails::{self, EmailInput};
use medina_application::purchase_orders::{self, OrderEdit, OrderInput, StepInput};
use medina_domain::procurement::order::OrderAction;
use medina_domain::shared::ids::{BranchId, PurchaseOrderId, SupplierId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::purchase_order_emails::{
    OrderEmailDraftDto, OrderEmailDto, OrderEmailList, SendOrderEmailRequest,
};
use crate::dto::purchase_orders::{
    OrderStepPath, OrderStepRequest, PurchaseOrderDocumentDto, PurchaseOrderDto, PurchaseOrderPage,
    PurchaseOrderPatch, PurchaseOrderRequest, PurchaseOrderStatusDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};
use crate::purchase_order_pdf;

/// One order as returned, with the names it points at.
async fn named(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    order: PurchaseOrder,
) -> Result<PurchaseOrderDto, ApiError> {
    let names = names::for_orders(&state.directory, p, std::slice::from_ref(&order))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(PurchaseOrderDto::named(order, &names))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OrderQuery {
    pub status: Option<PurchaseOrderStatusDto>,
    pub supplier_id: Option<Uuid>,
    /// The receiving site.
    pub branch_id: Option<Uuid>,
    /// Typed text: the order number (`12`), or a word starting the supplier's code or
    /// name, ignoring case and punctuation. At most 100 characters, with a letter or
    /// digit; blank means no filter.
    pub q: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Purchase orders, newest first. Requires `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/purchase-orders", operation_id = "list_purchase_orders", tag = "procurement", security(("bearer" = [])),
    params(OrderQuery),
    responses(
        (status = 200, body = PurchaseOrderPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<OrderQuery>,
) -> Result<Json<PurchaseOrderPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = OrderFilter {
        status: q.status.map(Into::into),
        supplier: q.supplier_id.map(SupplierId::from_uuid),
        branch: q.branch_id.map(BranchId::from_uuid),
        text: q.q,
    };
    let result = purchase_orders::list_orders(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    let names = names::for_orders(&state.directory, &p, &result.items)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(PurchaseOrderPage {
        items: result
            .items
            .into_iter()
            .map(|o| PurchaseOrderDto::named(o, &names))
            .collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Drafts an order. Requires `procurement.po.draft` and an `Idempotency-Key`. The supplier
/// must take orders, and each line needs an approved SKU in an approved purchase unit that
/// the supplier sells (an active supplier item).
#[utoipa::path(post, path = "/api/v1/purchase-orders", operation_id = "create_purchase_order", tag = "procurement", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = PurchaseOrderRequest,
    responses(
        (status = 201, body = PurchaseOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The supplier or site is not found"),
        (status = 409, body = ErrorBody, description = "SUPPLIER_BLOCKED, SUPPLIER_INACTIVE, UNVERIFIED_SKU, NOT_SUPPLIED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field, or INVALID_UOM: not an approved purchase unit, or not its ordering multiple"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<PurchaseOrderRequest>,
) -> Result<(StatusCode, Json<PurchaseOrderDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.purchase_order.create",
        "",
        &req,
    )?;
    let order = purchase_orders::create_order(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &OrderInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(named(&state, &ctx, &p, order).await?),
    ))
}

/// One order with its lines. Requires `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/purchase-orders/{order_id}", operation_id = "get_purchase_order", tag = "procurement", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses(
        (status = 200, body = PurchaseOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let order = purchase_orders::get_order(&state.directory, &p, PurchaseOrderId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, order).await?))
}

/// Edits a draft: expected date, notes, or every line. Requires `procurement.po.draft`.
#[utoipa::path(patch, path = "/api/v1/purchase-orders/{order_id}", operation_id = "update_purchase_order", tag = "procurement", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    request_body = PurchaseOrderPatch,
    responses(
        (status = 200, body = PurchaseOrderDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not a draft), UNVERIFIED_SKU or NOT_SUPPLIED"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED or INVALID_UOM"),
    ))]
pub async fn update(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<PurchaseOrderPatch>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let order = purchase_orders::update_order(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        PurchaseOrderId::from_uuid(id),
        req.expected_version,
        &OrderEdit::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, order).await?))
}

/// Takes a lifecycle step. Requires an `Idempotency-Key`; `approve` and `return` need
/// `procurement.po.approve`, the others `procurement.po.draft`. Submit re-checks every line,
/// and submit, approve and issue need a supplier that takes orders.
#[utoipa::path(post, path = "/api/v1/purchase-orders/{order_id}/{step}", tag = "procurement", security(("bearer" = [])),
    params(
        ("order_id" = Uuid, Path),
        ("step" = OrderStepPath, Path),
        ("Idempotency-Key" = String, Header),
    ),
    request_body = OrderStepRequest,
    responses(
        (status = 200, body = PurchaseOrderDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL: the approver drafted, edited or submitted the order"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE, SUPPLIER_BLOCKED, SUPPLIER_INACTIVE, UNVERIFIED_SKU, NOT_SUPPLIED, LINE_OUT_OF_DATE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "A reason or issue method is missing, or given where it does not belong"),
    ))]
pub async fn step(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, OrderStepPath)>,
    ApiJson(req): ApiJson<OrderStepRequest>,
) -> Result<Json<PurchaseOrderDto>, ApiError> {
    let action = OrderAction::from(step);
    let operation = format!("procurement.purchase_order.{action}");
    let key = idempotency_key(&headers, &ctx, &operation, &id.to_string(), &req)?;
    let order = purchase_orders::take_step(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        PurchaseOrderId::from_uuid(id),
        action,
        &StepInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named(&state, &ctx, &p, order).await?))
}

/// An approved order as a document for the supplier: lines and prices, the supplier and the
/// contacts to send it to (with WhatsApp links carrying a message), the organization's details
/// and where to deliver. Approved, issued, received or closed orders only. Requires
/// `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/purchase-orders/{order_id}/document", operation_id = "purchase_order_document", tag = "procurement", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses(
        (status = 200, body = PurchaseOrderDocumentDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE: a draft, submitted or cancelled order has no document"),
    ))]
pub async fn document(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<PurchaseOrderDocumentDto>, ApiError> {
    let doc = purchase_order_documents::purchase_order_document(
        &state.directory,
        &p,
        PurchaseOrderId::from_uuid(id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(doc.into()))
}

/// The approved order as a PDF for the supplier, `PO-<number>.pdf`. Same rules as the
/// document. Requires `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/purchase-orders/{order_id}/pdf", operation_id = "purchase_order_pdf", tag = "procurement", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses(
        (status = 200, description = "The order (.pdf)", content_type = "application/pdf", body = Vec<u8>),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE: a draft, submitted or cancelled order has no document"),
    ))]
pub async fn pdf(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<impl IntoResponse, ApiError> {
    let doc = purchase_order_documents::purchase_order_document(
        &state.directory,
        &p,
        PurchaseOrderId::from_uuid(id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let mark = medina_application::compliance::status(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?
        .watermark;
    let bytes = purchase_order_pdf::render_marked(&doc, mark);
    let name = format!("attachment; filename=\"{}.pdf\"", doc.number);
    Ok((
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (header::CONTENT_DISPOSITION, name),
        ],
        bytes,
    ))
}

/// The email Medina proposes for an approved order: To from the supplier's contacts, the
/// subject and message from the fixed template, and the order's PDF as the attachment.
/// `enabled` is `false` when email is not set up. Requires `procurement.po.draft`.
#[utoipa::path(get, path = "/api/v1/purchase-orders/{order_id}/email-draft", operation_id = "purchase_order_email_draft", tag = "procurement", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses(
        (status = 200, body = OrderEmailDraftDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE: a draft, submitted or cancelled order is not sent to suppliers"),
    ))]
pub async fn email_draft(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<OrderEmailDraftDto>, ApiError> {
    let mark = medina_application::compliance::status(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?
        .watermark;
    let draft = purchase_order_emails::email_draft(
        &state.directory,
        state.mailer.as_ref(),
        &p,
        PurchaseOrderId::from_uuid(id),
        |d: &purchase_order_documents::PurchaseOrderDocument| {
            purchase_order_pdf::render_marked(d, mark)
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(draft.into()))
}

/// Emails an approved order to the supplier with its PDF attached, now, and records the
/// attempt. Does not change the order: record it as sent with the `issue` step. Requires
/// `procurement.po.draft` and an `Idempotency-Key`; a retried request returns the recorded
/// email without sending again. A failure is recorded and returned as 502 with the mail
/// server's reason; the same key may then be retried.
#[utoipa::path(post, path = "/api/v1/purchase-orders/{order_id}/emails", operation_id = "send_purchase_order_email", tag = "procurement", security(("bearer" = [])),
    params(("order_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = SendOrderEmailRequest,
    responses(
        (status = 201, body = OrderEmailDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (not approved onward), EMAIL_NOT_SET_UP or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED naming each field: to, to[i], cc, cc[i], subject, body"),
        (status = 502, body = ErrorBody, description = "EMAIL_FAILED: the mail server could not be reached, refused the email or timed out; the attempt is recorded"),
    ))]
pub async fn send_email(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SendOrderEmailRequest>,
) -> Result<(StatusCode, Json<OrderEmailDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.purchase_order.email",
        &id.to_string(),
        &req,
    )?;
    let mark = medina_application::compliance::status(&state.directory, &p)
        .await
        .map_err(|e| ctx.err(e))?
        .watermark;
    let email = purchase_order_emails::send_email(
        &state.directory,
        state.mailer.as_ref(),
        &p,
        ctx.request_id.clone(),
        key,
        PurchaseOrderId::from_uuid(id),
        &EmailInput::from(&req),
        |d: &purchase_order_documents::PurchaseOrderDocument| {
            purchase_order_pdf::render_marked(d, mark)
        },
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names::for_users(&state.directory, &p, [email.sent_by])
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(OrderEmailDto::named(email, &names)),
    ))
}

/// The order's emails, sent and failed, newest first. Requires `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/purchase-orders/{order_id}/emails", operation_id = "list_purchase_order_emails", tag = "procurement", security(("bearer" = [])),
    params(("order_id" = Uuid, Path)),
    responses(
        (status = 200, body = OrderEmailList),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn emails(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<OrderEmailList>, ApiError> {
    let emails =
        purchase_order_emails::list_emails(&state.directory, &p, PurchaseOrderId::from_uuid(id))
            .await
            .map_err(|e| ctx.err(e))?;
    let names = names::for_users(&state.directory, &p, emails.iter().map(|e| e.sent_by))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(OrderEmailList {
        items: emails
            .into_iter()
            .map(|e| OrderEmailDto::named(e, &names))
            .collect(),
    }))
}
