//! Customer routes (plan `sales-customers`, phase 1): customers with contacts and delivery
//! addresses, possible duplicates, status with a reason, history, and delivery routes.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::customers::{self, ContactChange, CustomerInput};
use medina_application::identity::Principal;
use medina_application::ports::credit::CreditFigures;
use medina_application::ports::customers::Customer;
use medina_application::ports::customers::CustomerFilter;
use medina_application::{AppError, AppResult, credit};
use medina_domain::shared::ids::{BranchId, CustomerContactId, CustomerId, DeliveryRouteId};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::AuditEventPage;
use crate::dto::credit::CreditSummaryDto;
use crate::dto::customers::{
    ContactChangeRequest, CustomerDto, CustomerPage, CustomerRequest, CustomerStatusDto,
    CustomerStatusRequest, CustomerSummaryDto, CustomerTypeDto, DeliveryRouteList,
    DuplicateCandidates, LicenceFilterDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// The credit figures of `customers`; none when the caller cannot read customers anywhere.
async fn figures_of(
    state: &AppState,
    p: &Principal,
    ids: &[CustomerId],
) -> AppResult<std::collections::BTreeMap<CustomerId, CreditFigures>> {
    match credit::figures(&state.directory, p, ids).await {
        Err(AppError::Forbidden(_)) => Ok(Default::default()),
        other => other,
    }
}

/// A customer with its credit summary.
async fn customer_dto(state: &AppState, p: &Principal, c: Customer) -> AppResult<CustomerDto> {
    let id = c.id;
    let figures = figures_of(state, p, &[id]).await?;
    let mut dto = CustomerDto::from(c);
    dto.credit = CreditSummaryDto::new(
        &figures.get(&id).cloned().unwrap_or_default(),
        credit::reads_detail(p),
    );
    Ok(dto)
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CustomerQuery {
    /// Typed text: a word of the code, the name or any contact's name starts with it
    /// (`coast`, `00118`, `amina`), or, with 4 digits or more, a contact's phone number holds
    /// them (`0712 345`).
    pub q: Option<String>,
    /// Home branch.
    pub branch_id: Option<Uuid>,
    pub customer_type: Option<CustomerTypeDto>,
    /// Customers with an address on this route.
    pub route_id: Option<Uuid>,
    pub status: Option<CustomerStatusDto>,
    /// Only customers whose latest balance is above their credit limit.
    pub over_limit: Option<bool>,
    /// Only customers whose licence expires within 30 days (`expiring`) or has expired.
    pub licence: Option<LicenceFilterDto>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Customers by name. Requires `customers.read` at one branch at least: it reads every
/// customer of the organization.
#[utoipa::path(get, path = "/api/v1/customers", operation_id = "list_customers", tag = "customers", security(("bearer" = [])),
    params(CustomerQuery),
    responses(
        (status = 200, body = CustomerPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<CustomerQuery>,
) -> Result<Json<CustomerPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = CustomerFilter {
        text: q.q,
        phone_digits: None,
        home_branch: q.branch_id.map(BranchId::from_uuid),
        customer_type: q.customer_type.map(Into::into),
        route: q.route_id.map(DeliveryRouteId::from_uuid),
        status: q.status.map(Into::into),
        over_limit: q.over_limit.unwrap_or(false),
        licence: q.licence.map(Into::into),
        today: None,
    };
    let result = customers::list_customers(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    let ids: Vec<CustomerId> = result.items.iter().map(|c| c.id).collect();
    let figures = figures_of(&state, &p, &ids).await.map_err(|e| ctx.err(e))?;
    let detail = credit::reads_detail(&p);
    Ok(Json(CustomerPage {
        items: result
            .items
            .into_iter()
            .map(|c| {
                let f = figures.get(&c.id).cloned().unwrap_or_default();
                let mut dto = CustomerSummaryDto::from(c);
                dto.credit = CreditSummaryDto::new(&f, detail);
                dto
            })
            .collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Adds a customer, numbered CUS-00001 on. Requires `customers.manage` at the home branch
/// (any branch for a walk-in account) and an `Idempotency-Key`. A customer sharing a phone,
/// the KRA PIN or the name with another is refused with `POSSIBLE_DUPLICATE` (409, the
/// candidates in `details.candidates`) until sent again with `confirm_not_duplicate: true`.
#[utoipa::path(post, path = "/api/v1/customers", operation_id = "create_customer", tag = "customers", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = CustomerRequest,
    responses(
        (status = 201, body = CustomerDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "POSSIBLE_DUPLICATE, DUPLICATE_CODE (legacy code) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED, naming each field"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<CustomerRequest>,
) -> Result<(StatusCode, Json<CustomerDto>), ApiError> {
    if req.expected_version.is_some() {
        return Err(ApiError::validation(
            &ctx,
            "expected_version",
            "is sent only when editing",
        ));
    }
    let key = idempotency_key(&headers, &ctx, "customers.create", "", &req)?;
    let customer = customers::create_customer(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &CustomerInput::from(&req),
        false,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let dto = customer_dto(&state, &p, customer)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(dto)))
}

/// One customer with its contacts and delivery addresses. Requires `customers.read`.
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}", operation_id = "get_customer", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses(
        (status = 200, body = CustomerDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CustomerDto>, ApiError> {
    let customer = customers::get_customer(&state.directory, &p, CustomerId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    let dto = customer_dto(&state, &p, customer)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(dto))
}

/// Edits a customer: every field, contact and address is replaced by the request's. Requires
/// `customers.manage` at the home branch (and at the new one when it changes) and
/// `expected_version`. Possible duplicates are refused as on create.
#[utoipa::path(put, path = "/api/v1/customers/{customer_id}", operation_id = "update_customer", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    request_body = CustomerRequest,
    responses(
        (status = 200, body = CustomerDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, POSSIBLE_DUPLICATE or DUPLICATE_CODE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CustomerRequest>,
) -> Result<Json<CustomerDto>, ApiError> {
    let Some(version) = req.expected_version else {
        return Err(ApiError::validation(
            &ctx,
            "expected_version",
            "send the version you last read",
        ));
    };
    let customer = customers::update_customer(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        CustomerId::from_uuid(id),
        version,
        &CustomerInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let dto = customer_dto(&state, &p, customer)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(dto))
}

/// Puts a customer on hold or releases them (`customers.hold` at the home branch), or blocks
/// or unblocks them (`customers.block`), with a reason.
#[utoipa::path(post, path = "/api/v1/customers/{customer_id}/status", operation_id = "set_customer_status", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    request_body = CustomerStatusRequest,
    responses(
        (status = 200, body = CustomerDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `status` unchanged or `reason` missing"),
    ))]
pub async fn set_status(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<CustomerStatusRequest>,
) -> Result<Json<CustomerDto>, ApiError> {
    let customer = customers::set_status(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        CustomerId::from_uuid(id),
        req.expected_version,
        req.status.into(),
        &req.reason,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let dto = customer_dto(&state, &p, customer)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(dto))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct HistoryQuery {
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// What happened to a customer, newest first (its audit events). Requires `customers.read`.
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}/history", operation_id = "list_customer_history", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), HistoryQuery),
    responses(
        (status = 200, body = AuditEventPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn history(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<HistoryQuery>,
) -> Result<Json<AuditEventPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = customers::history(&state.directory, &p, CustomerId::from_uuid(id), page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(AuditEventPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// What a customer being typed is compared on.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateCheckRequest {
    pub name: Option<String>,
    pub kra_pin: Option<String>,
    /// Contact numbers in any common form; ones that are not yet valid are skipped.
    #[serde(default)]
    pub phones: Vec<String>,
    /// The customer being edited, never its own duplicate.
    pub customer_id: Option<Uuid>,
}

/// Customers that may be the same business as the one being typed: same name (legal words
/// such as "Ltd" ignored), same contact phone or same KRA PIN. Up to 10. Requires
/// `customers.read`.
#[utoipa::path(post, path = "/api/v1/customers/duplicates", operation_id = "find_customer_duplicates", tag = "customers", security(("bearer" = [])),
    request_body = DuplicateCheckRequest,
    responses(
        (status = 200, body = DuplicateCandidates),
        (status = 403, body = ErrorBody),
    ))]
pub async fn duplicates(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiJson(req): ApiJson<DuplicateCheckRequest>,
) -> Result<Json<DuplicateCandidates>, ApiError> {
    let found = customers::find_duplicates(
        &state.directory,
        &p,
        req.name.as_deref(),
        req.kra_pin.as_deref(),
        &req.phones,
        req.customer_id.map(CustomerId::from_uuid),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(DuplicateCandidates {
        items: found.into_iter().map(Into::into).collect(),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RouteQuery {
    pub branch_id: Option<Uuid>,
}

/// Delivery routes, by code; with `branch_id`, only that branch's. Requires `customers.read`.
#[utoipa::path(get, path = "/api/v1/delivery-routes", operation_id = "list_delivery_routes", tag = "customers", security(("bearer" = [])),
    params(RouteQuery),
    responses(
        (status = 200, body = DeliveryRouteList),
        (status = 403, body = ErrorBody),
    ))]
pub async fn routes(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<RouteQuery>,
) -> Result<Json<DeliveryRouteList>, ApiError> {
    let routes = customers::list_routes(&state.directory, &p, q.branch_id.map(BranchId::from_uuid))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(DeliveryRouteList {
        items: routes.into_iter().map(Into::into).collect(),
    }))
}

async fn contact_change(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    id: Uuid,
    expected_version: i32,
    change: ContactChange,
) -> Result<Json<CustomerDto>, ApiError> {
    let customer = customers::change_contact(
        &state.directory,
        p,
        ctx.request_id.clone(),
        CustomerId::from_uuid(id),
        expected_version,
        change,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let dto = customer_dto(state, p, customer)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(dto))
}

/// Adds one contact (up to 200), leaving the others as they are. Requires `customers.manage`
/// at the home branch and the customer's `expected_version`. Field errors name the contact's
/// fields (`phone`, `is_primary`). Returns the customer; its version goes up.
#[utoipa::path(post, path = "/api/v1/customers/{customer_id}/contacts", operation_id = "add_customer_contact", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    request_body = ContactChangeRequest,
    responses(
        (status = 200, body = CustomerDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn add_contact(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ContactChangeRequest>,
) -> Result<Json<CustomerDto>, ApiError> {
    let change = ContactChange::Add((&req).into());
    contact_change(&state, &ctx, &p, id, req.expected_version, change).await
}

/// Edits one contact; it keeps its id. As adding one.
#[utoipa::path(put, path = "/api/v1/customers/{customer_id}/contacts/{contact_id}", operation_id = "update_customer_contact", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("contact_id" = Uuid, Path)),
    request_body = ContactChangeRequest,
    responses(
        (status = 200, body = CustomerDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The customer, or the contact on it"),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_contact(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, contact)): ApiPath<(Uuid, Uuid)>,
    ApiJson(req): ApiJson<ContactChangeRequest>,
) -> Result<Json<CustomerDto>, ApiError> {
    let change = ContactChange::Edit(CustomerContactId::from_uuid(contact), (&req).into());
    contact_change(&state, &ctx, &p, id, req.expected_version, change).await
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct VersionQuery {
    /// The customer's `version` you last read.
    pub expected_version: i32,
}

/// Removes one contact. Requires `customers.manage` at the home branch and the customer's
/// `expected_version`.
#[utoipa::path(delete, path = "/api/v1/customers/{customer_id}/contacts/{contact_id}", operation_id = "remove_customer_contact", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("contact_id" = Uuid, Path), VersionQuery),
    responses(
        (status = 200, body = CustomerDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The customer, or the contact on it"),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
    ))]
pub async fn remove_contact(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, contact)): ApiPath<(Uuid, Uuid)>,
    ApiQuery(q): ApiQuery<VersionQuery>,
) -> Result<Json<CustomerDto>, ApiError> {
    let change = ContactChange::Remove(CustomerContactId::from_uuid(contact));
    contact_change(&state, &ctx, &p, id, q.expected_version, change).await
}
