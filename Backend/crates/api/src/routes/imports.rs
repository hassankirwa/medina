//! Imports (increment 2d, ADR 0011): stage a CSV file, map its dosage-form wordings, parse
//! it, draft catalogue records from its clean rows, then submit and approve those drafts in
//! batches. Each step after staging is taken by a person, and the drafts keep the
//! catalogue's four-eyes rule. Drafting and batch review are queued (`202`) and run by the
//! worker as the person who asked; the step is polled until done (2d.R7).

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::AppError;
use medina_application::context::Page;
use medina_application::imports::{self, FormMappingInput};
use medina_application::ports::imports::{BatchAction, FormMappingAction, ImportKind, ImportStep};
use medina_domain::shared::ids::{FormMappingId, ImportRunId, ImportStepId};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::imports::{
    ExpectedVersion, FormMappingDto, FormMappingPage, FormMappingRequest, FormMappingStatusDto,
    ImportKindDto, ImportRowPage, ImportRunDto, ImportRunPage, ImportStepDto, ImportStepPage,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StageQuery {
    pub kind: ImportKindDto,
    /// The file's name, kept with the run (1-255 characters).
    #[param(example = "catalogue.csv")]
    pub file_name: String,
}

/// Stage a file: every row kept as read. Requires `imports.stage`. The
/// body is the file itself, with a header row and up to 50,000 rows. The product template
/// may be Excel or CSV, as `file_name` says (up to 10 MiB); the other lists are UTF-8 CSV
/// (up to 20 MiB). The product template is also read at once, so its run is `parsed` with
/// its `parse_summary`. The same file again returns the run it made the first time (200) and
/// writes nothing.
#[utoipa::path(post, path = "/api/v1/imports", tag = "imports", security(("bearer" = [])),
    params(StageQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = ImportRunDto, description = "Staged"),
        (status = 200, body = ImportRunDto, description = "This file was staged before"),
        (status = 403, body = ErrorBody),
        (status = 413, body = ErrorBody, description = "Over 20 MiB"),
        (status = 422, body = ErrorBody, description = "MALFORMED_CSV, TOO_MANY_ROWS or TOO_MANY_COLUMNS, or VALIDATION_FAILED for the file name"),
        (status = 409, body = ErrorBody, description = "MISSING_COLUMNS: the product template lacks a needed column"),
    ))]
pub async fn stage(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<StageQuery>,
    body: Result<Bytes, BytesRejection>,
) -> Result<(StatusCode, Json<ImportRunDto>), ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 20 MiB, or could not be read",
            &ctx,
        )
    })?;
    let request_id = ctx.request_id.clone();
    let staged = match ImportKind::from(q.kind) {
        ImportKind::CatalogueList => {
            imports::stage_catalogue_list(&state.directory, &p, request_id, &q.file_name, &body)
                .await
        }
        ImportKind::ManufacturerList => {
            imports::stage_manufacturer_list(&state.directory, &p, request_id, &q.file_name, &body)
                .await
        }
        ImportKind::ProductTemplate => {
            imports::stage_product_template(&state.directory, &p, request_id, &q.file_name, &body)
                .await
        }
    }
    .map_err(|e| ctx.err(e))?;
    let status = if staged.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(staged.run.into())))
}

/// The product template (Excel): dropdowns, instructions and example rows, which an import refuses.
/// Requires `imports.stage`.
#[utoipa::path(get, path = "/api/v1/imports/product-template", operation_id = "product_import_template", tag = "imports", security(("bearer" = [])),
    responses(
        (status = 200, description = "The template (.xlsx)", content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", body = Vec<u8>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn product_template(
    ctx: RequestContext,
    Auth(p): Auth,
) -> Result<impl IntoResponse, ApiError> {
    let bytes = imports::product_template(&p).map_err(|e| ctx.err(e))?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            ),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"medina_products_template.xlsx\"",
            ),
        ],
        bytes,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Runs of the organization, newest first. Requires `imports.stage`.
#[utoipa::path(get, path = "/api/v1/imports", operation_id = "list_import_runs", tag = "imports", security(("bearer" = [])),
    params(PageQuery),
    responses(
        (status = 200, body = ImportRunPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<PageQuery>,
) -> Result<Json<ImportRunPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let runs = imports::list_runs(&state.directory, &p, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ImportRunPage {
        items: runs.items.into_iter().map(Into::into).collect(),
        next_cursor: runs.next_cursor,
    }))
}

/// One run, with its parse and draft summaries. Requires `imports.stage`.
#[utoipa::path(get, path = "/api/v1/imports/{run_id}", operation_id = "get_import_run", tag = "imports", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    responses(
        (status = 200, body = ImportRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(run_id): ApiPath<Uuid>,
) -> Result<Json<ImportRunDto>, ApiError> {
    let run = imports::get_run(&state.directory, &p, ImportRunId::from_uuid(run_id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RowQuery {
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_after` from the previous page (a row number).
    pub after: Option<i32>,
    /// Only rows with this review reason, e.g. `form_unmapped`.
    pub reason: Option<String>,
}

/// A run's rows in file order, each with its latest parse: the review list. Requires
/// `imports.stage`.
#[utoipa::path(get, path = "/api/v1/imports/{run_id}/rows", tag = "imports", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), RowQuery),
    responses(
        (status = 200, body = ImportRowPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "Unknown reason, or a bad page"),
    ))]
pub async fn rows(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(run_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<RowQuery>,
) -> Result<Json<ImportRowPage>, ApiError> {
    let rows = imports::list_rows(
        &state.directory,
        &p,
        ImportRunId::from_uuid(run_id),
        q.limit,
        q.after,
        q.reason.as_deref(),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let page = ImportRowPage::try_from(rows)
        .map_err(|e| ctx.err(medina_application::AppError::internal(e)))?;
    Ok(Json(page))
}

/// Parse a staged or parsed run with the dosage-form mappings approved now; a product
/// template's own forms need none. Requires `imports.stage`. A run can be parsed again until drafts are made from it.
#[utoipa::path(post, path = "/api/v1/imports/{run_id}/parse", tag = "imports", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    request_body = ExpectedVersion,
    responses(
        (status = 200, body = ImportRunDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE (already drafted)"),
        (status = 422, body = ErrorBody, description = "MISSING_COLUMNS: the header lacks a needed column"),
    ))]
pub async fn parse(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(run_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ExpectedVersion>,
) -> Result<Json<ImportRunDto>, ApiError> {
    let run = imports::parse_catalogue_list(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        ImportRunId::from_uuid(run_id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

fn step_dto(ctx: &RequestContext, step: ImportStep) -> Result<ImportStepDto, ApiError> {
    ImportStepDto::from_step(step).map_err(|e| ctx.err(AppError::internal(e)))
}

/// Ask for catalogue drafts from a parsed run's clean rows, linking records the catalogue
/// already has. Requires `imports.stage` and `catalogue.draft`; the drafts are the caller's.
/// Done once per run. Answers `202` with the queued step: the worker drafts, as the caller,
/// and the step's `draft_summary` has the counts once `done`. When the step runs it checks
/// the version again: a run changed meanwhile fails the step with `VERSION_CONFLICT`. A
/// product template's drafts are then submitted for review by themselves, as a `submit`
/// step.
#[utoipa::path(post, path = "/api/v1/imports/{run_id}/draft", tag = "imports", security(("bearer" = [])),
    params(("run_id" = Uuid, Path)),
    request_body = ExpectedVersion,
    responses(
        (status = 202, body = ImportStepDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE (not parsed, or already drafted) or STEP_IN_PROGRESS"),
    ))]
pub async fn draft(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(run_id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ExpectedVersion>,
) -> Result<(StatusCode, Json<ImportStepDto>), ApiError> {
    let step = imports::request_draft(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        ImportRunId::from_uuid(run_id),
        req.expected_version,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::ACCEPTED, Json(step_dto(&ctx, step)?)))
}

/// A batch step over a drafted run's records.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BatchStep {
    /// The maker sends the run's drafts for review (`imports.stage`, `catalogue.draft`).
    Submit,
    /// A second person approves them (`imports.approve`, `catalogue.approve`).
    Approve,
    /// Link a product template's approved stock items to the suppliers its rows name
    /// (`imports.stage`, `procurement.supplier.manage`).
    Link,
}

#[derive(Debug, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchStepRequest {}

/// Ask to submit or approve every record a drafted run created, parents first, each
/// through the catalogue's own review. Requires an `Idempotency-Key`; the same key returns
/// the same step, as it is now. Answers `202` with the queued step; once `done`, its
/// `batch` says what was reviewed. A record refused for itself alone (an open duplicate
/// flag, a parent not approved, its own maker approving, the wrong status) is left as it
/// was and listed in `left_out`; settle it and ask for the step again. Records already
/// past the step are counted in `already`.
///
/// `link` (product template only) adds each approved stock item to the supplier its row
/// names, preferred unless another supplier is; its result is in `link_summary`, with the
/// rows it could not link in `not_linked`. It may be asked for again: links already there
/// are left alone. It follows an approval by itself when whoever made the drafts, or else
/// the approver, may link suppliers.
#[utoipa::path(post, path = "/api/v1/imports/{run_id}/{step}", tag = "imports", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("step" = BatchStep, Path), ("Idempotency-Key" = String, Header)),
    request_body = BatchStepRequest,
    responses(
        (status = 202, body = ImportStepDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "INVALID_STATE (the run is not drafted, or names no suppliers to link), STEP_IN_PROGRESS or IDEMPOTENCY_CONFLICT"),
    ))]
pub async fn batch(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((run_id, step)): ApiPath<(Uuid, BatchStep)>,
    ApiJson(req): ApiJson<BatchStepRequest>,
) -> Result<(StatusCode, Json<ImportStepDto>), ApiError> {
    let (operation, action) = match step {
        BatchStep::Submit => ("imports.run.submit", Some(BatchAction::Submit)),
        BatchStep::Approve => ("imports.run.approve", Some(BatchAction::Approve)),
        BatchStep::Link => ("imports.run.link", None),
    };
    let key = idempotency_key(&headers, &ctx, operation, &run_id.to_string(), &req)?;
    let (store, run) = (&state.directory, ImportRunId::from_uuid(run_id));
    let request_id = ctx.request_id.clone();
    let step = match action {
        Some(action) => imports::request_batch(store, &p, request_id, Some(key), run, action).await,
        None => imports::request_link(store, &p, request_id, Some(key), run).await,
    }
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::ACCEPTED, Json(step_dto(&ctx, step)?)))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StepQuery {
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// A run's draft, submit, approve and link steps, newest first: a client that lost track of a
/// step finds it here. Requires `imports.stage`.
#[utoipa::path(get, path = "/api/v1/imports/{run_id}/steps", tag = "imports", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), StepQuery),
    responses(
        (status = 200, body = ImportStepPage),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn list_steps(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(run_id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<StepQuery>,
) -> Result<Json<ImportStepPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let steps = imports::list_steps(&state.directory, &p, ImportRunId::from_uuid(run_id), page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(ImportStepPage {
        items: steps
            .items
            .into_iter()
            .map(|s| step_dto(&ctx, s))
            .collect::<Result<_, _>>()?,
        next_cursor: steps.next_cursor,
    }))
}

/// One step of a run: poll it until it is `done` or `failed`. Requires `imports.stage`.
#[utoipa::path(get, path = "/api/v1/imports/{run_id}/steps/{step_id}", tag = "imports", security(("bearer" = [])),
    params(("run_id" = Uuid, Path), ("step_id" = Uuid, Path)),
    responses(
        (status = 200, body = ImportStepDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_step(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((run_id, step_id)): ApiPath<(Uuid, Uuid)>,
) -> Result<Json<ImportStepDto>, ApiError> {
    let step = imports::get_step(
        &state.directory,
        &p,
        ImportRunId::from_uuid(run_id),
        ImportStepId::from_uuid(step_id),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(step_dto(&ctx, step)?))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MappingQuery {
    /// Only mappings in this status; all by default.
    pub status: Option<FormMappingStatusDto>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    /// `next_cursor` from the previous page.
    pub after: Option<Uuid>,
}

/// Dosage-form mappings of the organization. Requires `imports.stage`.
#[utoipa::path(get, path = "/api/v1/imports/form-mappings", tag = "imports", security(("bearer" = [])),
    params(MappingQuery),
    responses(
        (status = 200, body = FormMappingPage),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody),
    ))]
pub async fn list_mappings(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<MappingQuery>,
) -> Result<Json<FormMappingPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let statuses: Vec<_> = q.status.into_iter().map(Into::into).collect();
    let mappings = imports::list_form_mappings(&state.directory, &p, &statuses, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(FormMappingPage {
        items: mappings.items.into_iter().map(Into::into).collect(),
        next_cursor: mappings.next_cursor,
    }))
}

/// Propose what rows with one dosage-form wording are. Requires `imports.stage` and an
/// `Idempotency-Key`. A second person approves it before parsing uses it.
#[utoipa::path(post, path = "/api/v1/imports/form-mappings", tag = "imports", security(("bearer" = [])),
    params(("Idempotency-Key" = String, Header)),
    request_body = FormMappingRequest,
    responses(
        (status = 201, body = FormMappingDto),
        (status = 403, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "FORM_MAPPING_EXISTS (a live mapping for this wording) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED, naming the field"),
    ))]
pub async fn propose_mapping(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiJson(req): ApiJson<FormMappingRequest>,
) -> Result<(StatusCode, Json<FormMappingDto>), ApiError> {
    let key = idempotency_key(&headers, &ctx, "imports.form_mapping.propose", "", &req)?;
    let input = FormMappingInput {
        wording: req.wording,
        outcome: req.outcome,
        dosage_form: req.dosage_form,
        route: req.route,
        release_type: req.release_type,
    };
    let mapping =
        imports::propose_form_mapping(&state.directory, &p, ctx.request_id.clone(), key, &input)
            .await
            .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(mapping.into())))
}

/// A review step on a mapping.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MappingStep {
    /// Never by the person who proposed it.
    Approve,
    /// Takes it out of use; rows parsed later go back to review.
    Retire,
}

/// Approve or retire a mapping. Requires `imports.approve`.
#[utoipa::path(post, path = "/api/v1/imports/form-mappings/{mapping_id}/{step}", tag = "imports", security(("bearer" = [])),
    params(("mapping_id" = Uuid, Path), ("step" = MappingStep, Path)),
    request_body = ExpectedVersion,
    responses(
        (status = 200, body = FormMappingDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT or INVALID_STATE"),
    ))]
pub async fn review_mapping(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((mapping_id, step)): ApiPath<(Uuid, MappingStep)>,
    ApiJson(req): ApiJson<ExpectedVersion>,
) -> Result<Json<FormMappingDto>, ApiError> {
    let action = match step {
        MappingStep::Approve => FormMappingAction::Approve,
        MappingStep::Retire => FormMappingAction::Retire,
    };
    let mapping = imports::review_form_mapping(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        FormMappingId::from_uuid(mapping_id),
        req.expected_version,
        action,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(mapping.into()))
}
