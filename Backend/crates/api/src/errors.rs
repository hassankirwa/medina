//! Error envelope `{code, message, request_id, details}`. Never includes SQL or secrets.
//!
//! Codes are stable UPPER_SNAKE identifiers. Statuses follow PRD §12: 401 unauthenticated,
//! 403 denied action/scope, 404 missing or hidden, 409 version/state/key conflicts,
//! 422 business validation.

use axum::Json;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use medina_application::AppError;
use serde::Serialize;
use utoipa::ToSchema;

use crate::bootstrap::REQUEST_ID_HEADER;

#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    /// Stable machine-readable code, e.g. `NOT_FOUND`, `VERSION_CONFLICT`.
    pub code: &'static str,
    pub message: String,
    pub request_id: Option<String>,
    /// Extra context. Validation errors carry `{"fields": [{"field", "message"}]}`.
    #[schema(value_type = Object)]
    pub details: serde_json::Value,
}

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub body: ErrorBody,
}

impl ApiError {
    pub fn new(
        status: StatusCode,
        code: &'static str,
        message: impl Into<String>,
        ctx: &RequestContext,
    ) -> Self {
        Self {
            status,
            body: ErrorBody {
                code,
                message: message.into(),
                request_id: ctx.request_id.clone(),
                details: serde_json::Value::Object(serde_json::Map::new()),
            },
        }
    }

    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.body.details = details;
        self
    }

    pub fn validation(ctx: &RequestContext, field: &str, message: impl Into<String>) -> Self {
        Self::from_app(
            AppError::Validation(vec![medina_application::error::FieldError {
                field: field.into(),
                message: message.into(),
            }]),
            ctx,
        )
    }

    pub fn from_app(error: AppError, ctx: &RequestContext) -> Self {
        use StatusCode as S;
        match error {
            AppError::Unauthenticated(m) => Self::new(S::UNAUTHORIZED, "UNAUTHENTICATED", m, ctx),
            AppError::NotProvisioned => Self::new(
                S::FORBIDDEN,
                "ACCOUNT_NOT_PROVISIONED",
                "your sign-in worked, but you have no Medina access yet; ask an administrator",
                ctx,
            ),
            AppError::AccountDisabled => {
                Self::new(S::FORBIDDEN, "ACCOUNT_DISABLED", "account is disabled", ctx)
            }
            AppError::Forbidden(m) => Self::new(S::FORBIDDEN, "FORBIDDEN", m, ctx),
            AppError::NotFound(what) => {
                Self::new(S::NOT_FOUND, "NOT_FOUND", format!("{what} not found"), ctx)
            }
            AppError::Validation(fields) => {
                let details = serde_json::json!({ "fields": fields });
                Self::new(
                    S::UNPROCESSABLE_ENTITY,
                    "VALIDATION_FAILED",
                    "request validation failed",
                    ctx,
                )
                .with_details(details)
            }
            AppError::InvalidValue {
                code,
                field,
                message,
            } => {
                let details = serde_json::json!({
                    "fields": [medina_application::error::FieldError {
                        field,
                        message: message.clone(),
                    }],
                });
                Self::new(S::UNPROCESSABLE_ENTITY, code, message, ctx).with_details(details)
            }
            AppError::Duplicate { code, message } => Self::new(S::CONFLICT, code, message, ctx),
            e @ AppError::VersionConflict => {
                Self::new(S::CONFLICT, "VERSION_CONFLICT", e.to_string(), ctx)
            }
            e @ AppError::IdempotencyConflict => {
                Self::new(S::CONFLICT, "IDEMPOTENCY_CONFLICT", e.to_string(), ctx)
            }
            AppError::InvalidState(m) => Self::new(S::CONFLICT, "INVALID_STATE", m, ctx),
            e @ AppError::SelfApproval => {
                Self::new(S::FORBIDDEN, "SELF_APPROVAL", e.to_string(), ctx)
            }
            AppError::Precondition { code, message } => Self::new(S::CONFLICT, code, message, ctx),
            AppError::NeedsConfirmation {
                code,
                message,
                details,
            } => Self::new(S::CONFLICT, code, message, ctx).with_details(details),
            AppError::Upstream { code, message } => Self::new(S::BAD_GATEWAY, code, message, ctx),
            AppError::Internal(detail) => {
                tracing::error!(%detail, request_id = ?ctx.request_id, "internal error");
                Self::new(
                    S::INTERNAL_SERVER_ERROR,
                    "INTERNAL",
                    "internal error; quote the request_id",
                    ctx,
                )
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let unauthenticated = self.status == StatusCode::UNAUTHORIZED;
        let mut response = (self.status, Json(self.body)).into_response();
        if unauthenticated {
            response
                .headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
        }
        response
    }
}

/// Per-request context available to handlers.
#[derive(Debug, Clone)]
pub struct RequestContext {
    pub request_id: Option<String>,
}

impl RequestContext {
    pub fn from_parts(parts: &Parts) -> Self {
        let request_id = parts
            .headers
            .get(REQUEST_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        Self { request_id }
    }

    /// Map an application error to the envelope for this request.
    pub fn err(&self, error: AppError) -> ApiError {
        ApiError::from_app(error, self)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestContext {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::from_parts(parts))
    }
}

pub async fn not_found(ctx: RequestContext) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "NOT_FOUND",
        "No route matches this path",
        &ctx,
    )
}
