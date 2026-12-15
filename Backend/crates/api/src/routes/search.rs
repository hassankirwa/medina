//! Catalogue search route (increment 2c, reduced).

use axum::Json;
use axum::extract::State;
use medina_application::catalogue::search;
use medina_application::inventory::site_stock;
use medina_application::ports::search::SearchOptions;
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
    /// Only this dosage form (`tablet`, `syrup` …).
    pub dosage_form: Option<String>,
    /// Only this strength, compared without spaces or case (`500mg` finds `500 mg`); a
    /// product of several ingredients matches its whole strength or one ingredient's.
    pub strength: Option<String>,
    /// `true` (needs `branch_id`): only products with something available to promise at the
    /// branch. Applied to the page found, so a page may hold fewer than `limit`.
    pub available_only: Option<bool>,
    /// `true`: after the matches, the other approved products with the same active
    /// ingredients at the same strengths, each with `alternative_of` set (at most `limit`).
    pub alternatives: Option<bool>,
}

/// Finds approved products by ATC code, name, source wording, brand or generic name.
/// Requires `catalogue.read`. Matches are exact or by prefix only, best first, each saying
/// how it matched; nothing fuzzy is returned. With `branch_id`, each SKU carries its stock
/// there: `available` (sellable now: available bucket, batch not expired at the branch's
/// date) and `on_hand` (every bucket), and each product the sum of its SKUs' `available`.
/// Order entry narrows by `dosage_form` and `strength`, keeps `available_only` products and
/// asks for `alternatives` (same active ingredients and strengths, another product).
#[utoipa::path(get, path = "/api/v1/catalogue/search", tag = "catalogue", security(("bearer" = [])),
    params(SearchQuery),
    responses(
        (status = 200, body = SearchResultsDto),
        (status = 403, body = ErrorBody, description = "No `catalogue.read`, or no `inventory.stock.read` at `branch_id`"),
        (status = 404, body = ErrorBody, description = "`branch_id` is not one of the caller's branches"),
        (status = 422, body = ErrorBody, description = "VALIDATION_FAILED: `q` too short or long, `limit` out of range, `dosage_form` unknown, `strength` over 40 characters, or `available_only` without `branch_id`"),
    ))]
pub async fn search(
    State(state): State<AppState>,
    ctx: RequestContext,
    Auth(p): Auth,
    ApiQuery(q): ApiQuery<SearchQuery>,
) -> Result<Json<SearchResultsDto>, ApiError> {
    let available_only = q.available_only.unwrap_or(false);
    if available_only && q.branch_id.is_none() {
        return Err(ApiError::validation(
            &ctx,
            "available_only",
            "needs branch_id: availability is per branch",
        ));
    }
    let options = SearchOptions {
        dosage_form: q
            .dosage_form
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .map(str::to_owned),
        strength: q.strength.clone(),
        alternatives: q.alternatives.unwrap_or(false),
    };
    let mut results =
        search::search_products_with(&state.directory, &p, q.q.as_deref(), q.limit, &options)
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
    if available_only {
        results.items.retain(|h| {
            h.skus.iter().any(|s| {
                stock
                    .get(&s.id)
                    .is_some_and(|st| st.available_to_promise() > 0)
            })
        });
    }
    Ok(Json(SearchResultsDto::new(results, Some((branch, &stock)))))
}
