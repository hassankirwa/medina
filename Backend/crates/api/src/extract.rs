//! Request extractors that reject with the standard error envelope.

use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Request};
use axum::http::StatusCode;
use axum::http::request::Parts;
use medina_application::context::IdempotencyKey;
use medina_application::identity::{self, Principal};
use medina_domain::shared::ids::OrganizationId;
use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use crate::bootstrap::AppState;
use crate::errors::{ApiError, RequestContext};

pub const IDEMPOTENCY_HEADER: &str = "idempotency-key";
pub const ORGANIZATION_HEADER: &str = "x-organization-id";

/// JSON body; malformed or mistyped input becomes `VALIDATION_FAILED`.
pub struct ApiJson<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequest<S> for ApiJson<T> {
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        let (parts, body) = req.into_parts();
        let ctx = RequestContext::from_parts(&parts);
        let req = Request::from_parts(parts, body);
        match axum::Json::<T>::from_request(req, state).await {
            Ok(axum::Json(value)) => Ok(Self(value)),
            Err(JsonRejection::MissingJsonContentType(_)) => Err(ApiError::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "UNSUPPORTED_MEDIA_TYPE",
                "expected Content-Type: application/json",
                &ctx,
            )),
            Err(JsonRejection::BytesRejection(_)) => Err(ApiError::new(
                StatusCode::PAYLOAD_TOO_LARGE,
                "PAYLOAD_TOO_LARGE",
                "request body too large or unreadable",
                &ctx,
            )),
            Err(e) => Err(ApiError::validation(&ctx, "body", e.body_text())),
        }
    }
}

/// Path parameters; a malformed ID is reported as not found.
pub struct ApiPath<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned + Send> FromRequestParts<S> for ApiPath<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Path::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Path(value)) => Ok(Self(value)),
            Err(PathRejection::FailedToDeserializePathParams(_)) => Err(ApiError::new(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                "resource not found",
                &RequestContext::from_parts(parts),
            )),
            Err(e) => Err(ApiError::validation(
                &RequestContext::from_parts(parts),
                "path",
                e.body_text(),
            )),
        }
    }
}

/// Query string; invalid values become `VALIDATION_FAILED`.
pub struct ApiQuery<T>(pub T);

impl<S: Send + Sync, T: DeserializeOwned> FromRequestParts<S> for ApiQuery<T> {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        axum::extract::Query::<T>::from_request_parts(parts, state)
            .await
            .map(|axum::extract::Query(v)| Self(v))
            .map_err(|e: QueryRejection| {
                ApiError::validation(&RequestContext::from_parts(parts), "query", e.body_text())
            })
    }
}

/// The authenticated caller. Requires `Authorization: Bearer <Keycloak access token>`.
pub struct Auth(pub Principal);

impl FromRequestParts<AppState> for Auth {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let ctx = RequestContext::from_parts(parts);
        let unauthenticated =
            |m: &str| ctx.err(medina_application::AppError::Unauthenticated(m.into()));
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .ok_or_else(|| unauthenticated("missing Authorization header"))?
            .to_str()
            .map_err(|_| unauthenticated("malformed Authorization header"))?;
        let token = header
            .strip_prefix("Bearer ")
            .or_else(|| header.strip_prefix("bearer "))
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| unauthenticated("expected a Bearer token"))?;

        let org_hint = match parts.headers.get(ORGANIZATION_HEADER) {
            None => None,
            Some(v) => Some(
                v.to_str()
                    .ok()
                    .and_then(|s| uuid::Uuid::parse_str(s.trim()).ok())
                    .map(OrganizationId::from_uuid)
                    .ok_or_else(|| {
                        ApiError::validation(&ctx, "X-Organization-Id", "must be a UUID")
                    })?,
            ),
        };

        let principal = identity::authenticate(&state.verifier, &state.directory, token, org_hint)
            .await
            .map_err(|e| ctx.err(e))?;
        tracing::Span::current().record("user_id", tracing::field::display(principal.user_id));
        Ok(Self(principal))
    }
}

/// Required `Idempotency-Key` header, bound to the operation and its request.
///
/// The hash covers the operation scope, path parameters and the canonical JSON body, so
/// reusing a key for a different request is detected as a conflict.
pub fn idempotency_key<B: Serialize>(
    parts_headers: &axum::http::HeaderMap,
    ctx: &RequestContext,
    operation: &str,
    target: &str,
    body: &B,
) -> Result<IdempotencyKey, ApiError> {
    let key = parts_headers
        .get(IDEMPOTENCY_HEADER)
        .ok_or_else(|| {
            ApiError::validation(
                ctx,
                "Idempotency-Key",
                "header is required for this command",
            )
        })?
        .to_str()
        .ok()
        .filter(|k| (1..=200).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_graphic()))
        .ok_or_else(|| {
            ApiError::validation(
                ctx,
                "Idempotency-Key",
                "must be 1-200 visible ASCII characters",
            )
        })?
        .to_owned();
    let canonical =
        serde_json::to_vec(body).map_err(|e| ctx.err(medina_application::AppError::internal(e)))?;
    let mut hasher = Sha256::new();
    hasher.update(operation.as_bytes());
    hasher.update(b"\n");
    hasher.update(target.as_bytes());
    hasher.update(b"\n");
    hasher.update(&canonical);
    Ok(IdempotencyKey {
        key,
        request_hash: hex::encode(hasher.finalize()),
    })
}
