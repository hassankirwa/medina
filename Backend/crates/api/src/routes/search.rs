//! Catalogue search route (increment 2c, reduced).

use axum::Json;
use axum::extract::State;
use medina_application::catalogue::search;
use medina_application::inventory::site_stock;
use medina_domain::shared::ids::BranchId;
use serde::Deserialize;
use utoipa::IntoParams;

use crate::bootstrap::AppState;
use crate::dto::search::SearchResultsDto;
use crate::errors::{ApiError, ErrorBody, RequestContext};
use crate::extract::{ApiQuery, Auth};
use uuid::Uuid;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchQuery {
    /// What was typed: a name, generic, brand, the source wording, or an ATC code or group
    /// (`J01CA04`, `J01`). At most 100 characters, with at least two letters or digits.
    pub q: Option<String>,
    /// 1-50, default 20.
    pub limit: Option<u32>,
    /// Show each SKU's stock at this branch (needs `inventory.stock.read` there). Usually the
    /// caller's working branch.
    pub branch_id: Option<Uuid>,
}

/// Finds approved products by ATC code, name, source wording, brand or generic name.
/// Requires `catalogue.read`. Matches are exact or by prefix only, best first, each saying
/// how it matched; nothing fuzzy is returned. With `branch_id`, each SKU carries its stock
/// there: `available` (sellable now: available bucket, batch not expired at the branch's
/// date) and `on_hand` (every bucket), and each product the sum of its SKUs' `available`.
#[utoipa::path(get, path = "/api/v1/catalogue/search", tag = "catalogue", security(("bearer" = [])),
    params(SearchQuery),
    responses(
        (status = 200, body = SearchResultsDto),
        (status = 403, body = ErrorBody, description = "No `catalogue.read`, or no `inventory.stock.read` at `branch_id`"),
        (status = 404, body = ErrorBody, description = "`branch_id` is not one of the caller's branches"),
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
    let Some(branch) = q.branch_id else {
        return Ok(Json(SearchResultsDto::new(results, None)));
    };
    let skus: Vec<_> = results
        .items
        .iter()
        .flat_map(|h| h.skus.iter().map(|s| s.id))
        .collect();
    let stock = site_stock(&state.directory, &p, BranchId::from_uuid(branch), &skus)
        .await
        .map_err(|e| ctx.err(e))?;
    Ok(Json(SearchResultsDto::new(results, Some((branch, &stock)))))
}
