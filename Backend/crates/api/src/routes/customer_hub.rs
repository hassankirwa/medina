//! Customer hub routes (plan `customer-hub`, H1): the customer page's summary and the documents
//! kept with a customer.

use axum::Json;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use medina_application::customer_hub;
use medina_domain::shared::ids::{CustomerDocumentId, CustomerId};
use serde::Deserialize;
use utoipa::IntoParams;
use uuid::Uuid;

use crate::bootstrap::AppState;
use crate::dto::customer_hub::{
    CustomerDocumentDto, CustomerDocumentList, CustomerHubSummaryDto, DocumentKindDto,
};
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiPath, ApiQuery, Auth};

/// The customer page's header in one call: who the customer is, their credit position (limit,
/// balance as of, open orders, used, available, overdue), their licence status and how much
/// each tab holds. Requires `customers.read`; the age bands only for credit roles (BD-51).
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}/summary", operation_id = "get_customer_summary", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses(
        (status = 200, body = CustomerHubSummaryDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn summary(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CustomerHubSummaryDto>, ApiError> {
    let summary = customer_hub::summary(&state.directory, &p, CustomerId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(summary.into()))
}

/// A customer's documents, newest first. Requires `customers.read`.
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}/documents", operation_id = "list_customer_documents", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path)),
    responses(
        (status = 200, body = CustomerDocumentList),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn list_documents(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<CustomerDocumentList>, ApiError> {
    let found = customer_hub::list_documents(&state.directory, &p, CustomerId::from_uuid(id))
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(CustomerDocumentList {
        items: found
            .into_iter()
            .map(|d| {
                let can_remove = customer_hub::may_remove(&p, &d);
                CustomerDocumentDto::new(d, can_remove)
            })
            .collect(),
    }))
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DocumentUploadQuery {
    pub kind: DocumentKindDto,
    /// The file's name as picked (folders are dropped).
    pub file_name: String,
    /// What it is (1-500 characters).
    pub note: Option<String>,
}

/// Keeps a document with a customer: the body is the file (PDF, JPEG or PNG, read from its
/// bytes; up to 10 MiB). Requires `customers.manage` at the home branch. Audited on the
/// customer.
#[utoipa::path(post, path = "/api/v1/customers/{customer_id}/documents", operation_id = "upload_customer_document", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), DocumentUploadQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses(
        (status = 201, body = CustomerDocumentDto),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "DUPLICATE_DOCUMENT: the customer already has this file"),
        (status = 413, body = ErrorBody, description = "Over 10 MiB"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `file` (empty, or not PDF, JPEG or PNG), `file_name`, `note`"),
    ))]
pub async fn upload_document(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath(id): ApiPath<Uuid>,
    ApiQuery(q): ApiQuery<DocumentUploadQuery>,
    body: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<(StatusCode, Json<CustomerDocumentDto>), ApiError> {
    let body = body.map_err(|_| {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "PAYLOAD_TOO_LARGE",
            "the file is over 10 MiB, or could not be read",
            &ctx,
        )
    })?;
    let document = customer_hub::upload_document(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        CustomerId::from_uuid(id),
        q.kind.into(),
        &q.file_name,
        q.note.as_deref(),
        &body,
    )
    .await
    .map_err(|e| ctx.err(e))?;
    let can_remove = customer_hub::may_remove(&p, &document);
    Ok((
        StatusCode::CREATED,
        Json(CustomerDocumentDto::new(document, can_remove)),
    ))
}

/// A file name safe inside a `Content-Disposition` header: ASCII letters, digits, `.-_ ` kept,
/// anything else `_`.
fn header_file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Downloads a document's file. Requires `customers.read`.
#[utoipa::path(get, path = "/api/v1/customers/{customer_id}/documents/{document_id}/content", operation_id = "download_customer_document", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("document_id" = Uuid, Path)),
    responses(
        (status = 200, content_type = "application/octet-stream", body = Vec<u8>, description = "The file, as `application/pdf`, `image/jpeg` or `image/png`"),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn download_document(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, document)): ApiPath<(Uuid, Uuid)>,
) -> Result<impl IntoResponse, ApiError> {
    let (d, bytes) = customer_hub::document_content(
        &state.directory,
        &p,
        CustomerId::from_uuid(id),
        CustomerDocumentId::from_uuid(document),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok((
        [
            (header::CONTENT_TYPE, d.content_type.clone()),
            (
                header::CONTENT_DISPOSITION,
                format!(
                    "attachment; filename=\"{}\"",
                    header_file_name(&d.file_name)
                ),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        bytes,
    ))
}

/// Removes a document: only its uploader or a super administrator. Audited on the customer.
#[utoipa::path(delete, path = "/api/v1/customers/{customer_id}/documents/{document_id}", operation_id = "remove_customer_document", tag = "customers", security(("bearer" = [])),
    params(("customer_id" = Uuid, Path), ("document_id" = Uuid, Path)),
    responses(
        (status = 204),
        (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody),
    ))]
pub async fn remove_document(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiPath((id, document)): ApiPath<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    customer_hub::remove_document(
        &state.directory,
        &p,
        ctx.request_id.clone(),
        CustomerId::from_uuid(id),
        CustomerDocumentId::from_uuid(document),
    )
    .await
    .map_err(|e| ctx.err(e))?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_names_cannot_break_the_header() {
        assert_eq!(
            header_file_name("licence \"2027\".pdf"),
            "licence _2027_.pdf"
        );
        assert_eq!(header_file_name("ñ\r\nx.png"), "___x.png");
    }
}
