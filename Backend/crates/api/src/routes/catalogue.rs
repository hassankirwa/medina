//! Catalogue: ingredients, manufacturers, brands, formulations, products and SKUs, with
//! maker-checker review and duplicate flags (increment 2a, ADR 0009).
//!
//! One set of routes serves every collection: `/catalogue/{collection}/…`. The body of a
//! create or replace takes the shape of that collection's record.

use std::str::FromStr;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use medina_application::catalogue::{self, CatalogueInput};
use medina_application::context::Page;
use medina_application::ports::catalogue::RecordRef;
use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, ReviewAction,
};
use medina_domain::shared::ids::{
    BrandId, DuplicateFlagId, FormulationId, IngredientId, ManufacturerId, ProductId, SkuId,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::catalogue::{
    BrandRequest, CataloguePage, CatalogueRecordDto, DraftRequest, DuplicateFlagDto,
    FormulationRequest, IngredientRequest, ManufacturerRequest, ProductRequest,
    ReplaceDraftRequest, SkuRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

/// The kind of catalogue record a route works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Collection {
    Ingredients,
    Manufacturers,
    Brands,
    Formulations,
    Products,
    Skus,
}

impl Collection {
    fn entity(self) -> CatalogueEntity {
        match self {
            Collection::Ingredients => CatalogueEntity::Ingredient,
            Collection::Manufacturers => CatalogueEntity::Manufacturer,
            Collection::Brands => CatalogueEntity::Brand,
            Collection::Formulations => CatalogueEntity::Formulation,
            Collection::Products => CatalogueEntity::Product,
            Collection::Skus => CatalogueEntity::Sku,
        }
    }

    fn target(self, id: Uuid) -> RecordRef {
        match self {
            Collection::Ingredients => RecordRef::Ingredient(IngredientId::from_uuid(id)),
            Collection::Manufacturers => RecordRef::Manufacturer(ManufacturerId::from_uuid(id)),
            Collection::Brands => RecordRef::Brand(BrandId::from_uuid(id)),
            Collection::Formulations => RecordRef::Formulation(FormulationId::from_uuid(id)),
            Collection::Products => RecordRef::Product(ProductId::from_uuid(id)),
            Collection::Skus => RecordRef::Sku(SkuId::from_uuid(id)),
        }
    }

    /// Parses a body in this collection's shape. Unknown fields are refused.
    fn draft(self, ctx: &RequestContext, body: Value) -> Result<DraftRequest, ApiError> {
        // Same field paths as typed `ApiJson` bodies (`ingredients[0].strength`).
        fn parse<T: DeserializeOwned>(ctx: &RequestContext, body: Value) -> Result<T, ApiError> {
            serde_path_to_error::deserialize(body).map_err(|e| {
                let path = e.path().to_string();
                let field = if path == "." { "body" } else { path.as_str() };
                ApiError::validation(ctx, field, e.inner().to_string())
            })
        }
        Ok(match self {
            Collection::Ingredients => {
                DraftRequest::Ingredient(parse::<IngredientRequest>(ctx, body)?)
            }
            Collection::Manufacturers => {
                DraftRequest::Manufacturer(parse::<ManufacturerRequest>(ctx, body)?)
            }
            Collection::Brands => DraftRequest::Brand(parse::<BrandRequest>(ctx, body)?),
            Collection::Formulations => {
                DraftRequest::Formulation(parse::<FormulationRequest>(ctx, body)?)
            }
            Collection::Products => DraftRequest::Product(parse::<ProductRequest>(ctx, body)?),
            Collection::Skus => DraftRequest::Sku(parse::<SkuRequest>(ctx, body)?),
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Collection::Ingredients => "ingredients",
            Collection::Manufacturers => "manufacturers",
            Collection::Brands => "brands",
            Collection::Formulations => "formulations",
            Collection::Products => "products",
            Collection::Skus => "skus",
        }
    }
}

/// A review step.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStep {
    /// Maker sends a draft for review (`catalogue.draft`).
    Submit,
    /// Checker approves (`catalogue.approve`); never someone who drafted, edited or submitted.
    Approve,
    /// Checker sends it back to draft (`catalogue.approve`); needs a comment.
    Reject,
    /// Checker retires an approved record (`catalogue.approve`); needs a comment.
    Deactivate,
}

impl From<ReviewStep> for ReviewAction {
    fn from(step: ReviewStep) -> Self {
        match step {
            ReviewStep::Submit => ReviewAction::Submit,
            ReviewStep::Approve => ReviewAction::Approve,
            ReviewStep::Reject => ReviewAction::Reject,
            ReviewStep::Deactivate => ReviewAction::Deactivate,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct ListQuery {
    /// `draft`, `in_review`, `approved` or `inactive`. Users with only `catalogue.read` see
    /// approved records only; asking for another status returns an empty page.
    pub status: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Records of one kind, oldest first. Requires `catalogue.read`.
#[utoipa::path(get, path = "/api/v1/catalogue/{collection}", tag = "catalogue", security(("bearer" = [])),
    params(("collection" = Collection, Path), ListQuery),
    responses(
        (status = 200, body = CataloguePage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(collection): ApiPath<Collection>,
    ApiQuery(q): ApiQuery<ListQuery>,
) -> Result<Json<CataloguePage>, ApiError> {
    let status = q
        .status
        .as_deref()
        .map(CatalogueStatus::from_str)
        .transpose()
        .map_err(|e| ctx.err(e.into()))?;
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = catalogue::list_records(&state.directory, &p, collection.entity(), status, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CataloguePage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// Draft a new record. Requires `catalogue.draft` and an `Idempotency-Key`. The body takes
/// the shape of the collection (an ingredient for `ingredients`, …).
#[utoipa::path(post, path = "/api/v1/catalogue/{collection}", tag = "catalogue", security(("bearer" = [])),
    params(("collection" = Collection, Path), ("Idempotency-Key" = String, Header)),
    request_body = DraftRequest,
    responses(
        (status = 201, body = CatalogueRecordDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "A referenced record does not exist"),
        (status = 409, body = ErrorBody, description = "DUPLICATE_CODE or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED, naming the field"),
    ))]
pub async fn create(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(collection): ApiPath<Collection>,
    ApiJson(body): ApiJson<Value>,
) -> Result<(StatusCode, Json<CatalogueRecordDto>), ApiError> {
    let operation = format!("catalogue.{}.create", collection.as_str());
    let draft = collection.draft(&ctx, body)?;
    // Hash the parsed draft, so a retry that spells a default out (`"brand_id": null`) replays.
    let key = idempotency_key(&headers, &ctx, &operation, "", &draft)?;
    let input: CatalogueInput = draft.into();
    let record = catalogue::create_draft(&state.directory, &p, ctx.request_id.clone(), key, &input)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(record.into())))
}

/// One record. Requires `catalogue.read`; unapproved records are visible only to drafters
/// and approvers.
#[utoipa::path(get, path = "/api/v1/catalogue/{collection}/{id}", tag = "catalogue", security(("bearer" = [])),
    params(("collection" = Collection, Path), ("id" = Uuid, Path)),
    responses(
        (status = 200, body = CatalogueRecordDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody, description = "Not found, or not visible to the caller"),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((collection, id)): ApiPath<(Collection, Uuid)>,
) -> Result<Json<CatalogueRecordDto>, ApiError> {
    let record = catalogue::get_record(&state.directory, &p, collection.target(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(record.into()))
}

/// Replace a draft with a new version of every field. Drafts only: records in review are
/// frozen, and approved identity is never rewritten. Requires `catalogue.draft`.
#[utoipa::path(put, path = "/api/v1/catalogue/{collection}/{id}", tag = "catalogue", security(("bearer" = [])),
    params(("collection" = Collection, Path), ("id" = Uuid, Path)),
    request_body = ReplaceDraftRequest,
    responses(
        (status = 200, body = CatalogueRecordDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not a draft) or DUPLICATE_CODE"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn replace(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((collection, id)): ApiPath<(Collection, Uuid)>,
    ApiJson(body): ApiJson<Value>,
) -> Result<Json<CatalogueRecordDto>, ApiError> {
    let Value::Object(mut fields) = body else {
        return Err(ApiError::validation(&ctx, "body", "must be a JSON object"));
    };
    let expected_version = fields
        .remove("expected_version")
        .and_then(|v| v.as_i64())
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| {
            ApiError::validation(
                &ctx,
                "expected_version",
                "is required and must be the integer `version` you last read",
            )
        })?;
    let input: CatalogueInput = collection.draft(&ctx, Value::Object(fields))?.into();
    let record = catalogue::update_draft(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        collection.target(id),
        expected_version,
        &input,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(record.into()))
}

#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewStepRequest {
    /// Required for reject and deactivate; optional otherwise. Kept in the review history.
    #[schema(example = "Strength does not match the supplier leaflet")]
    pub comment: Option<String>,
}

/// Submit, approve, reject or deactivate. Requires an `Idempotency-Key`. Approval also needs
/// a complete record, approved parents and no unresolved duplicate flags.
#[utoipa::path(post, path = "/api/v1/catalogue/{collection}/{id}/{step}", tag = "catalogue", security(("bearer" = [])),
    params(
        ("collection" = Collection, Path),
        ("id" = Uuid, Path),
        ("step" = ReviewStep, Path),
        ("Idempotency-Key" = String, Header),
    ),
    request_body = ReviewStepRequest,
    responses(
        (status = 200, body = CatalogueRecordDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN, or SELF_APPROVAL: the approver drafted, edited or submitted the record"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE, INCOMPLETE_RECORD, DUPLICATE_UNRESOLVED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "A comment is required"),
    ))]
pub async fn review(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((collection, id, step)): ApiPath<(Collection, Uuid, ReviewStep)>,
    ApiJson(req): ApiJson<ReviewStepRequest>,
) -> Result<Json<CatalogueRecordDto>, ApiError> {
    let action = ReviewAction::from(step);
    let operation = format!("catalogue.{}", action.as_str());
    let target = format!("{}/{id}", collection.as_str());
    let key = idempotency_key(&headers, &ctx, &operation, &target, &req)?;
    let record = catalogue::review_record(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        collection.target(id),
        action,
        req.comment.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(record.into()))
}

/// Possible duplicates involving the record, on either side. Requires `catalogue.draft` or
/// `catalogue.approve`.
#[utoipa::path(get, path = "/api/v1/catalogue/{collection}/{id}/duplicate-flags", tag = "catalogue", security(("bearer" = [])),
    params(("collection" = Collection, Path), ("id" = Uuid, Path)),
    responses(
        (status = 200, body = Vec<DuplicateFlagDto>),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn duplicate_flags(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((collection, id)): ApiPath<(Collection, Uuid)>,
) -> Result<Json<Vec<DuplicateFlagDto>>, ApiError> {
    let flags = catalogue::list_duplicate_flags(&state.directory, &p, collection.target(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(flags.into_iter().map(Into::into).collect()))
}

/// How a duplicate flag was answered.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FlagAnswer {
    /// The records differ; the flagged record may be approved.
    NotDuplicate,
    /// The flagged record repeats the candidate; it stays blocked (reject it).
    Duplicate,
}

#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ResolveFlagRequest {
    /// The flag's `version` you last read.
    pub expected_version: i32,
    pub resolution: FlagAnswer,
    #[schema(example = "Different pack size; checked against the supplier list")]
    pub note: Option<String>,
}

/// Answer a duplicate flag. Requires `catalogue.approve`. People who drafted, edited or
/// submitted the flagged record cannot clear it as `not_duplicate`.
#[utoipa::path(post, path = "/api/v1/catalogue/duplicate-flags/{flag_id}/resolve", tag = "catalogue", security(("bearer" = [])),
    params(("flag_id" = Uuid, Path)),
    request_body = ResolveFlagRequest,
    responses(
        (status = 200, body = DuplicateFlagDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT"),
        (status = 422, body = ErrorBody),
    ))]
pub async fn resolve_flag(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(flag_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ResolveFlagRequest>,
) -> Result<Json<DuplicateFlagDto>, ApiError> {
    let resolution = match req.resolution {
        FlagAnswer::NotDuplicate => DuplicateResolution::NotDuplicate,
        FlagAnswer::Duplicate => DuplicateResolution::Duplicate,
    };
    let flag = catalogue::resolve_duplicate_flag(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        DuplicateFlagId::from_uuid(flag_id),
        req.expected_version,
        resolution,
        req.note.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(flag.into()))
}
