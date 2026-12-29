//! Supplier list import routes: check a file, apply it, the runs so far and the template.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::context::Page;
use medina_application::supplier_import;
use medina_domain::shared::ids::ListImportRunId;
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::supplier_import::{
    ApplySupplierImportRequest, SupplierImportDto, SupplierImportPage,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SupplierImportCheckQuery {
    /// The file's name: `.xlsx`, `.xls` or `.csv` decides how it is read.
    #[param(example = "suppliers.xlsx")]
    pub file_name: String,
}

/// Reads a supplier list file (the body: .xlsx, .xls or UTF-8 .csv, up to 10 MiB and 5,000
/// rows), checks every row and keeps the check as a run: ok, possible duplicate (the name
/// of a supplier in Medina or of an earlier row), already in Medina (its code), or error.
/// Nothing is created until the run is applied. Requires `imports.stage` and
/// `procurement.supplier.manage`.
#[utoipa::path(post, path = "/api/v1/supplier-imports", operation_id = "check_supplier_import", tag = "procurement", security(("bearer" = [])),
    params(SupplierImportCheckQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = SupplierImportDto),
        (status = 403, body = ErrorBody),
        (status = 413, body = ErrorBody, description = "Over 10 MiB"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `file_name`, `file` (unreadable, empty, too many rows) or `columns.name` when no column is the name"),
    ))]
pub async fn check(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SupplierImportCheckQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<(StatusCode, Json<SupplierImportDto>), ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 10 MiB, or could not be read",
            &ctx,
        )
    })?;
    let run = supplier_import::check_import(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        &q.file_name,
        &body,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(run.into())))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SupplierImportListQuery {
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// Supplier imports, newest first. Requires `imports.approve`, or `imports.stage` with
/// `procurement.supplier.manage`.
#[utoipa::path(get, path = "/api/v1/supplier-imports", operation_id = "list_supplier_imports", tag = "procurement", security(("bearer" = [])),
    params(SupplierImportListQuery),
    responses(
        (status = 200, body = SupplierImportPage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SupplierImportListQuery>,
) -> Result<Json<SupplierImportPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = supplier_import::list_imports(&state.directory, &p, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(SupplierImportPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// One supplier import with every row and, once applied, what became of each.
#[utoipa::path(get, path = "/api/v1/supplier-imports/{import_id}", operation_id = "get_supplier_import", tag = "procurement", security(("bearer" = [])),
    params(("import_id" = Uuid, Path)),
    responses(
        (status = 200, body = SupplierImportDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<SupplierImportDto>, ApiError> {
    let run = supplier_import::get_import(&state.directory, &p, ListImportRunId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

/// Applies a checked import in one transaction: every row is checked again, then the ok rows
/// and the possible duplicates named in `confirm_rows` become suppliers. A row without a code
/// is given the next free `SUP-0001`. Errors and codes already in Medina are never applied.
/// Applying an applied import returns it unchanged. Requires `imports.approve` and an
/// `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/supplier-imports/{import_id}/apply", operation_id = "apply_supplier_import", tag = "procurement", security(("bearer" = [])),
    params(("import_id" = Uuid, Path), ("Idempotency-Key" = String, Header)),
    request_body = ApplySupplierImportRequest,
    responses(
        (status = 200, body = SupplierImportDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "FILE_ALREADY_IMPORTED (another import of the same file was applied), DUPLICATE_CODE (a supplier took a code meanwhile: try again) or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `confirm_rows` naming a row that is not a possible duplicate"),
    ))]
pub async fn apply(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(req): ApiJson<ApplySupplierImportRequest>,
) -> Result<Json<SupplierImportDto>, ApiError> {
    let key = idempotency_key(
        &headers,
        &ctx,
        "procurement.supplier.import.apply",
        &id.to_string(),
        &req,
    )?;
    let run = supplier_import::apply_import(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        key,
        ListImportRunId::from_uuid(id),
        &req.confirm_rows,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(Json(run.into()))
}

/// A CSV with the columns an import reads and one example row, which an import refuses.
/// Requires `imports.stage` and `procurement.supplier.manage`.
#[utoipa::path(get, path = "/api/v1/supplier-imports/template", operation_id = "supplier_import_template", tag = "procurement", security(("bearer" = [])),
    responses(
        (status = 200, description = "The template (.csv)", content_type = "text/csv", body = Vec<u8>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn template(ctx: RequestContext, Auth(p): Auth) -> Result<impl IntoResponse, ApiError> {
    let bytes = supplier_import::template_for(&p).map_err(|e| ctx.err(e))?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"supplier-import-template.csv\"",
            ),
        ],
        bytes,
    ))
}
