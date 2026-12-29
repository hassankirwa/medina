//! Supplier routes (increment 7.1, ADR 0013): suppliers, their contacts and supplier items.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::context::Page;
use medina_application::identity::Principal;
use medina_application::names;
use medina_application::ports::procurement::{SupplierFilter, SupplierItem};
use medina_application::procurement::{self, ItemInput, SupplierEdit, SupplierInput};
use medina_domain::shared::ids::{SkuId, SupplierId, SupplierItemId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::procurement::{
    SupplierDto, SupplierItemDto, SupplierItemPage, SupplierItemPatch, SupplierItemRequest,
    SupplierOfferDto, SupplierOfferList, SupplierPage, SupplierPatch, SupplierRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// One supplier item as returned, with its SKU's stock code and label.
async fn named_item(
    state: &AppState,
    ctx: &RequestContext,
    p: &Principal,
    item: SupplierItem,
) -> Result<SupplierItemDto, ApiError> {
    let names = names::for_supplier_items(&state.directory, p, std::slice::from_ref(&item))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(SupplierItemDto::named(item, &names))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SupplierQuery {
    pub active: Option<bool>,
    pub blocked: Option<bool>,
    /// Typed text, for pickers: suppliers whose code or name has a word starting with it,
    /// ignoring case and punctuation (`syn sup` finds `SYN-SUP-01`). At most 100
    /// characters, with a letter or digit; blank means no filter.
    pub q: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Suppliers by code, optionally filtered by status or typed text. Requires
/// `procurement.supplier.manage` or `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/suppliers", operation_id = "list_suppliers", tag = "procurement", security(("bearer" = [])),
    params(SupplierQuery),
    responses(
        (status = 200, body = SupplierPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SupplierQuery>,
) -> Result<Json<SupplierPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let filter = SupplierFilter {
        active: q.active,
        blocked: q.blocked,
        text: q.q,
    };
    let result = procurement::list_suppliers(&state.directory, &p, &filter, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(SupplierPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Adds a supplier. Requires `procurement.supplier.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/suppliers", operation_id = "create_supplier", tag = "procurement", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = SupplierRequest,
    responses(
        (status = 201, body = SupplierDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "DUPLICATE_CODE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED, naming each field"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<SupplierRequest>,
) -> Result<(StatusCode, Json<SupplierDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "procurement.supplier.create", "", &req)?;
    let supplier = procurement::create_supplier(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        &SupplierInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(supplier.into())))
}

/// One supplier with its contacts.
#[utoipa::path(get, path = "/api/v1/suppliers/{supplier_id}", operation_id = "get_supplier", tag = "procurement", security(("bearer" = [])),
    params(("supplier_id" = Uuid, Path)),
    responses(
        (status = 200, body = SupplierDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<SupplierDto>, ApiError> {
    let supplier = procurement::get_supplier(&state.directory, &p, SupplierId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(supplier.into()))
}

/// Edits, blocks or unblocks a supplier. Requires `procurement.supplier.manage`.
#[utoipa::path(patch, path = "/api/v1/suppliers/{supplier_id}", operation_id = "update_supplier", tag = "procurement", security(("bearer" = [])),
    params(("supplier_id" = Uuid, Path)),
    request_body = SupplierPatch,
    responses(
        (status = 200, body = SupplierDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SupplierPatch>,
) -> Result<Json<SupplierDto>, ApiError> {
    let supplier = procurement::update_supplier(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SupplierId::from_uuid(id),
        req.expected_version,
        &SupplierEdit::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(supplier.into()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ItemQuery {
    pub sku_id: Option<Uuid>,
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// What a supplier sells. Requires `procurement.supplier.manage` or `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/suppliers/{supplier_id}/items", tag = "procurement", security(("bearer" = [])),
    params(("supplier_id" = Uuid, Path), ItemQuery),
    responses(
        (status = 200, body = SupplierItemPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn list_items(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<ItemQuery>,
) -> Result<Json<SupplierItemPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = procurement::list_items(
        &state.directory,
        &p,
        SupplierId::from_uuid(id),
        q.sku_id.map(SkuId::from_uuid),
        page,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let names = names::for_supplier_items(&state.directory, &p, &result.items)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(SupplierItemPage {
        items: result
            .items
            .into_iter()
            .map(|i| SupplierItemDto::named(i, &names))
            .collect(),
        next_cursor: result.next_cursor,
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OfferQuery {
    /// Typed text: 2-100 characters. Every word must be in the item's name, the supplier's
    /// own code or the unit; a stock code (`SKU-000023`, or `sku-23`) finds that SKU only.
    pub q: Option<String>,
    /// 1-50, default 10.
    pub limit: Option<u32>,
}

/// Who sells a medicine: matching active items of every supplier that can be ordered from
/// (active and not blocked). Requires `procurement.supplier.manage` or `procurement.po.read`.
#[utoipa::path(get, path = "/api/v1/supplier-items", operation_id = "search_supplier_items", tag = "procurement", security(("bearer" = [])),
    params(OfferQuery),
    responses(
        (status = 200, body = SupplierOfferList),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn search_items(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<OfferQuery>,
) -> Result<Json<SupplierOfferList>, ApiError> {
    let offers = procurement::search_offers(&state.directory, &p, q.q.as_deref(), q.limit)
        .await
        .map_err(|e| ctx.err(e))?;
    let items: Vec<SupplierItem> = offers.iter().map(|o| o.item.clone()).collect();
    let names = names::for_supplier_items(&state.directory, &p, &items)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(SupplierOfferList {
        items: offers
            .into_iter()
            .map(|o| SupplierOfferDto {
                supplier_code: o.supplier_code,
                supplier_name: o.supplier_name,
                item: SupplierItemDto::named(o.item, &names),
            })
            .collect(),
    }))
}

/// Adds a SKU the supplier sells, in one of its approved purchase units. Requires
/// `procurement.supplier.manage` and an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/suppliers/{supplier_id}/items", tag = "procurement", security(("bearer" = [])),
    params(("supplier_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = SupplierItemRequest,
    responses(
        (status = 201, body = SupplierItemDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "The supplier or SKU is not found"),
        (status = 409, body = ErrorBody, description = "UNVERIFIED_SKU, DUPLICATE_SUPPLIER_ITEM, DUPLICATE_CODE, PREFERRED_SUPPLIER_EXISTS or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED, or INVALID_UOM: not an approved purchase unit of the SKU"),
    ))]
pub async fn create_item(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<SupplierItemRequest>,
) -> Result<(StatusCode, Json<SupplierItemDto>), ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.supplier_item.create",
        &id.to_string(),
        &req,
    )?;
    let item = procurement::create_item(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        SupplierId::from_uuid(id),
        &ItemInput::from(&req),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        StatusCode::CREATED,
        Json(named_item(&state, &ctx, &p, item).await?),
    ))
}

/// Changes an item's code, preference or whether it is still sold. Requires
/// `procurement.supplier.manage`.
#[utoipa::path(patch, path = "/api/v1/suppliers/{supplier_id}/items/{item_id}", tag = "procurement", security(("bearer" = [])),
    params(("supplier_id" = Uuid, Path), ("item_id" = Uuid, Path)),
    request_body = SupplierItemPatch,
    responses(
        (status = 200, body = SupplierItemDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, DUPLICATE_SUPPLIER_ITEM, DUPLICATE_CODE or PREFERRED_SUPPLIER_EXISTS"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn update_item(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((supplier, item)): ApiPath<(Uuid, Uuid)>,
    ApiJson(req): ApiJson<SupplierItemPatch>,
) -> Result<Json<SupplierItemDto>, ApiError> {
    let item = procurement::update_item(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        SupplierId::from_uuid(supplier),
        SupplierItemId::from_uuid(item),
        req.expected_version,
        req.supplier_item_code.as_deref(),
        req.preferred,
        req.active,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(named_item(&state, &ctx, &p, item).await?))
}
