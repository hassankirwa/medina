//! Opening invoice file routes (plan `finance` phase 5.1; BD-59; designs F9a, F10; ADR 0017).
//! Reading needs `finance.read`; checking and applying need `finance.manage`; approving or
//! sending back needs `finance.approve`, never by whoever checked the file, and whoever
//! approved it never applies it.

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::IntoResponse;
use medina_application::context::Page;
use medina_application::opening_invoices;
use medina_application::ports::opening_invoices::ImportStep;
use medina_domain::shared::ids::OpeningImportId;
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::opening_invoices::{
    OpeningImportDto, OpeningImportPage, OpeningImportStepDto, OpeningImportStepRequest,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiJson, ApiPath, ApiQuery, Auth, idempotency_key};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OpeningImportQuery {
    /// The file's name: `.xlsx`, `.xls` or `.csv` decides how it is read.
    #[param(example = "open-invoices-2026-12-31.xlsx")]
    pub file_name: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct OpeningImportPageQuery {
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// Reads a file of invoices still open in the old system (the body: .xlsx, .xls or UTF-8
/// .csv, up to 10 MiB and 5,000 rows) and checks every row: the customer by code or old code,
/// the invoice number (once), its date (not in the future), the due date (blank: the
/// customer's payment terms), what is still owed, and the branch (blank: the customer's home
/// branch). The check is kept; nothing is posted until the file is approved and applied.
/// Requires `finance.manage`.
#[utoipa::path(post, path = "/api/v1/finance/opening-imports", operation_id = "check_opening_import", tag = "finance", security(("bearer" = [])),
    params(OpeningImportQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = OpeningImportDto),
        (status = 403, body = ErrorBody),
        (status = 413, body = ErrorBody, description = "Over 10 MiB"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `file_name`, `file`, or `columns.<field>` when a required column is missing"),
    ))]
pub async fn check_import(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<OpeningImportQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<(StatusCode, Json<OpeningImportDto>), ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 10 MiB, or could not be read",
            &ctx,
        )
    })?;
    let file = opening_invoices::check_import(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        &q.file_name,
        &body,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((StatusCode::CREATED, Json(file.into())))
}

/// Opening invoice files, newest first, without rows. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/opening-imports", operation_id = "list_opening_imports", tag = "finance", security(("bearer" = [])),
    params(OpeningImportPageQuery),
    responses(
        (status = 200, body = OpeningImportPage),
        (status = 403, body = ErrorBody),
    ))]
pub async fn list_imports(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<OpeningImportPageQuery>,
) -> Result<Json<OpeningImportPage>, ApiError> {
    let page = Page::new(q.limit, q.after).map_err(|e| ctx.err(e))?;
    let result = opening_invoices::list_imports(&state.directory, &p, page)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(OpeningImportPage {
        items: result.items.into_iter().map(Into::into).collect(),
        next_cursor: result.next_cursor,
    }))
}

/// One opening invoice file with every row. Requires `finance.read`.
#[utoipa::path(get, path = "/api/v1/finance/opening-imports/{import_id}", operation_id = "get_opening_import", tag = "finance", security(("bearer" = [])),
    params(("import_id" = Uuid, Path)),
    responses(
        (status = 200, body = OpeningImportDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn get_import(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<OpeningImportDto>, ApiError> {
    let file = opening_invoices::get_import(&state.directory, &p, OpeningImportId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(file.into()))
}

/// Moves a file on:
/// - `approve` it, or `reject` it (send it back) with a `comment` (`finance.approve`, never
///   whoever checked it);
/// - `apply` an approved file (`finance.manage`, never whoever approved it): one entry per ok
///   row, dated the invoice's date in the Adjustments journal, Receivables debited for the
///   customer with the due date, Opening balances credited. A file is applied once; an old
///   invoice number is brought in once. A retry with the same key returns the applied file.
///
/// Requires an `Idempotency-Key`.
#[utoipa::path(post, path = "/api/v1/finance/opening-imports/{import_id}/{step}", operation_id = "step_opening_import", tag = "finance", security(("bearer" = [])),
    params(("import_id" = Uuid, Path), ("step" = OpeningImportStepDto, Path), ("Idempotency-Key" = String, Header)),
    request_body = OpeningImportStepRequest,
    responses(
        (status = 200, body = OpeningImportDto),
        (status = 403, body = ErrorBody, description = "FORBIDDEN or SELF_APPROVAL"),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "VERSION_CONFLICT, INVALID_STATE, NOTHING_TO_APPLY, IMPORT_NEEDS_APPROVAL, OPENING_ACCOUNTS, PERIOD_CLOSED, FILE_ALREADY_IMPORTED, INVOICE_ALREADY_IMPORTED or IDEMPOTENCY_CONFLICT"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `comment`"),
    ))]
pub async fn step_import(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    headers: HeaderMap,
    ApiPath((id, step)): ApiPath<(Uuid, OpeningImportStepDto)>,
    ApiJson(req): ApiJson<OpeningImportStepRequest>,
) -> Result<Json<OpeningImportDto>, ApiError> {
    let operation = match step {
        OpeningImportStepDto::Approve => "finance.opening_import.approve",
        OpeningImportStepDto::Reject => "finance.opening_import.reject",
        OpeningImportStepDto::Apply => "finance.opening_import.apply",
    };
    let key = idempotency_key(&headers, &ctx, operation, &id.to_string(), &req)?;
    let id = OpeningImportId::from_uuid(id);
    let dir = &state.directory;
    let rid = ctx.request_id.clone();
    let v = req.expected_version;
    let comment = req.comment.as_deref();
    let file = match step {
        OpeningImportStepDto::Approve => {
            let step = ImportStep::Approve { comment };
            opening_invoices::decide_import(dir, &p, rid, key, id, v, step).await
        }
        OpeningImportStepDto::Reject => {
            let step = ImportStep::Reject {
                comment: comment.unwrap_or_default(),
            };
            opening_invoices::decide_import(dir, &p, rid, key, id, v, step).await
        }
        OpeningImportStepDto::Apply => {
            opening_invoices::apply_import(dir, &p, rid, key, id, v).await
        }
    }
    .map_err(|e| ctx.err(e))?;
    Ok(Json(file.into()))
}

/// A CSV with the columns an opening invoice file reads and one synthetic example row.
/// Requires `finance.manage`.
#[utoipa::path(get, path = "/api/v1/finance/opening-imports/template", operation_id = "opening_import_template", tag = "finance", security(("bearer" = [])),
    responses(
        (status = 200, description = "The template (.csv)", content_type = "text/csv", body = Vec<u8>),
        (status = 403, body = ErrorBody),
    ))]
pub async fn template(ctx: RequestContext, Auth(p): Auth) -> Result<impl IntoResponse, ApiError> {
    let bytes = opening_invoices::template(&p).map_err(|e| ctx.err(e))?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"opening-invoices-template.csv\"",
            ),
        ],
        bytes,
    ))
}
