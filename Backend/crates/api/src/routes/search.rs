//! Catalogue search route (increment 2c, reduced).

use axum::Json;
use axum::extract::State;
use medina_application::catalogue::search;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::bootstrap::AppState;
use crate::dto::search::SearchResultsDto;
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiQuery, Auth};

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchQuery {
    /// What was typed: a name, generic, brand, the source wording, or an ATC code or group
    /// (`J01CA04`, `J01`). At most 100 characters, with at least two letters or digits.
    pub q: Option<String>,
    /// 1-50, default 20.
    pub limit: Option<u32>,
}

/// Finds approved products by ATC code, name, source wording, brand or generic name.
/// Requires `catalogue.read`. Matches are exact or by prefix only, best first, each saying
/// how it matched; nothing fuzzy is returned. Stock is not included yet.
#[utoipa::path(get, path = "/api/v1/catalogue/search", tag = "catalogue", security(("bearer" = [])),
    params(SearchQuery),
    responses(
        (status = 200, body = SearchResultsDto),
        (status = 403, body = ErrorBody),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `q` too short or long, or `limit` out of range"),
    ))]
pub async fn search(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SearchQuery>,
) -> Result<Json<SearchResultsDto>, ApiError> {
    let results = search::search_products(&state.directory, &p, q.q.as_deref(), q.limit)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(results.into()))
}
