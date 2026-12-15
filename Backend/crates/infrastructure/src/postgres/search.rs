//! Catalogue search over approved products (increment 2c, reduced).
//!
//! One query ranks the products; a second lists the approved SKUs of the page. Text is
//! compared in search form (`catalogue_search_text`, migration 20261125000001), applied by
//! the database to both the stored names and the query, so the two never disagree.

use std::collections::HashMap;

use medina_application::ports::search::{
    CatalogueSearch, MatchTier, MatchedOn, SearchHit, SearchOptions, SearchResults, SkuHit,
};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::atc::AtcCode;
use medina_domain::catalogue::classification::ProductKind;
use medina_domain::catalogue::naming::StockCode;
use medina_domain::shared::ids::{OrganizationId, ProductId, SkuId};
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::db;

/// Every way a product can match, best first: `(order, tier, matched_on)`. A product is
/// listed once, under the first way it matches.
const PRODUCT_SEARCH: &str = r#"
WITH q AS (
    SELECT catalogue_search_text($2) AS txt,
           upper(btrim($2)) AS atc,
           upper(btrim($2)) ~ '^[A-Z][0-9]{2}([A-Z]([A-Z]([0-9]{2})?)?)?$' AS is_atc,
           string_to_array(catalogue_search_text($2), ' ') AS tokens
)
SELECT p.id, p.product_kind::text AS product_kind, p.display_label, p.original_label,
       p.atc_code, mf.name AS manufacturer_name, b.name AS brand_name,
       g.names AS generic_names, f.dosage_form::text AS dosage_form,
       f.route::text AS route, f.release_type::text AS release_type,
       st.label AS strength, st.ikey, m.tier, m.matched_on
FROM products p
CROSS JOIN q
LEFT JOIN manufacturers mf ON mf.id = p.manufacturer_id
LEFT JOIN brands b ON b.id = p.brand_id
LEFT JOIN formulations f ON f.id = p.formulation_id
CROSS JOIN LATERAL (
    SELECT coalesce(array_agg(i.name ORDER BY i.name), '{}') AS names,
           coalesce(array_agg(i.search_name), '{}') AS search_names
    FROM formulation_ingredients fi
    JOIN ingredients i ON i.id = fi.ingredient_id
    WHERE fi.formulation_id = p.formulation_id
) g
CROSS JOIN LATERAL (STRENGTH) st
CROSS JOIN LATERAL (
    SELECT v.tier, v.matched_on
    FROM (VALUES
        (1, 0, 'atc_code', q.is_atc AND starts_with(p.atc_code, q.atc)),
        (2, 1, 'name', p.search_label = q.txt),
        (3, 1, 'source_label', p.search_original = q.txt),
        (4, 1, 'brand', b.search_name = q.txt),
        (5, 1, 'generic', q.txt = ANY (g.search_names)),
        (6, 2, 'name', catalogue_search_prefix(p.search_label, q.txt)),
        (7, 2, 'source_label', catalogue_search_prefix(p.search_original, q.txt)),
        (8, 2, 'brand', catalogue_search_prefix(b.search_name, q.txt)),
        (9, 2, 'generic', EXISTS (
            SELECT 1 FROM unnest(g.search_names) AS gn
            WHERE catalogue_search_prefix(gn, q.txt))),
        (10, 3, 'words', NOT EXISTS (
            SELECT 1 FROM unnest(q.tokens) AS t
            WHERE ' ' || concat_ws(' ', p.search_label, p.search_original, b.search_name,
                                   array_to_string(g.search_names, ' '))
                  !~ (' ' || t || CASE WHEN t ~ '[0-9]$' THEN '([^0-9]|$)' ELSE '' END)))
    ) AS v(ord, tier, matched_on, hit)
    WHERE v.hit
    ORDER BY v.ord
    LIMIT 1
) m
WHERE p.organization_id = $1 AND p.status = 'approved' AND q.txt <> ''
  AND ($4::text IS NULL OR f.dosage_form::text = $4)
  AND ($5::text IS NULL OR st.key = $5 OR $5 = ANY (st.parts))
ORDER BY m.tier, p.display_label, p.id
LIMIT $3
"#;

/// Each product's strengths (`label` as printed, `key` and `parts` without spaces in lower
/// case for the filter) and `ikey`, its ingredients with their strengths: alternatives share
/// it. NULL for a product without a formulation.
const STRENGTH: &str = r#"
    SELECT string_agg(x.disp, ' + ' ORDER BY x.name, x.ingredient_id) AS label,
           string_agg(x.norm, '+' ORDER BY x.name, x.ingredient_id) AS key,
           coalesce(array_agg(x.norm), '{}') AS parts,
           string_agg(x.ingredient_id::text || ':' || x.norm, ',' ORDER BY x.ingredient_id) AS ikey
    FROM (
        SELECT y.name, y.ingredient_id, y.disp, lower(replace(y.disp, ' ', '')) AS norm
        FROM (
            SELECT i.name, fi.ingredient_id,
                   CASE WHEN fi.unit = 'percent' THEN trim_scale(fi.amount)::text || '%'
                        ELSE trim_scale(fi.amount)::text || ' '
                             || CASE fi.unit WHEN 'ml' THEN 'mL' WHEN 'iu' THEN 'IU'
                                             ELSE fi.unit::text END
                   END
                   || CASE WHEN fi.per_unit IS NULL THEN ''
                           WHEN fi.per_amount = 1
                               THEN '/' || CASE fi.per_unit WHEN 'ml' THEN 'mL'
                                                            ELSE fi.per_unit::text END
                           ELSE '/' || trim_scale(fi.per_amount)::text || ' '
                                || CASE fi.per_unit WHEN 'ml' THEN 'mL' ELSE fi.per_unit::text END
                      END AS disp
            FROM formulation_ingredients fi
            JOIN ingredients i ON i.id = fi.ingredient_id
            WHERE fi.formulation_id = p.formulation_id
        ) y
    ) x
"#;

/// Other approved products with the same ingredients and strengths as the matches.
const ALTERNATIVES: &str = r#"
SELECT p.id, p.product_kind::text AS product_kind, p.display_label, p.original_label,
       p.atc_code, mf.name AS manufacturer_name, b.name AS brand_name,
       g.names AS generic_names, f.dosage_form::text AS dosage_form,
       f.route::text AS route, f.release_type::text AS release_type,
       st.label AS strength, st.ikey, 3 AS tier, 'generic' AS matched_on
FROM products p
LEFT JOIN manufacturers mf ON mf.id = p.manufacturer_id
LEFT JOIN brands b ON b.id = p.brand_id
LEFT JOIN formulations f ON f.id = p.formulation_id
CROSS JOIN LATERAL (
    SELECT coalesce(array_agg(i.name ORDER BY i.name), '{}') AS names
    FROM formulation_ingredients fi
    JOIN ingredients i ON i.id = fi.ingredient_id
    WHERE fi.formulation_id = p.formulation_id
) g
CROSS JOIN LATERAL (STRENGTH) st
WHERE p.organization_id = $1 AND p.status = 'approved'
  AND st.ikey = ANY ($2) AND NOT (p.id = ANY ($3))
  AND ($4::text IS NULL OR f.dosage_form::text = $4)
  AND ($5::text IS NULL OR st.key = $5 OR $5 = ANY (st.parts))
ORDER BY p.display_label, p.id
LIMIT $6
"#;

fn with_strength(sql: &str) -> String {
    sql.replace("(STRENGTH)", &format!("({STRENGTH})"))
}

const PAGE_SKUS: &str = "SELECT product_id, id, stock_code, display_label, base_unit \
     FROM skus \
     WHERE organization_id = $1 AND product_id = ANY($2) AND status = 'approved' \
     ORDER BY stock_code";

fn corrupt(error: impl std::fmt::Display) -> AppError {
    AppError::internal(format!("stored catalogue data is invalid: {error}"))
}

fn tier(n: i32) -> AppResult<MatchTier> {
    Ok(match n {
        0 => MatchTier::AtcCode,
        1 => MatchTier::Exact,
        2 => MatchTier::Prefix,
        3 => MatchTier::Words,
        other => return Err(corrupt(format!("search tier {other}"))),
    })
}

fn matched_on(text: &str) -> AppResult<MatchedOn> {
    Ok(match text {
        "atc_code" => MatchedOn::AtcCode,
        "name" => MatchedOn::Name,
        "source_label" => MatchedOn::SourceLabel,
        "brand" => MatchedOn::Brand,
        "generic" => MatchedOn::Generic,
        "words" => MatchedOn::Words,
        other => return Err(corrupt(format!("search match {other}"))),
    })
}

fn hit(row: &PgRow) -> AppResult<SearchHit> {
    let kind: String = row.try_get("product_kind").map_err(db)?;
    let matched: String = row.try_get("matched_on").map_err(db)?;
    Ok(SearchHit {
        product_id: ProductId::from_uuid(row.try_get("id").map_err(db)?),
        kind: kind.parse::<ProductKind>().map_err(corrupt)?,
        display_label: row.try_get("display_label").map_err(db)?,
        original_label: row.try_get("original_label").map_err(db)?,
        atc_code: row
            .try_get::<Option<String>, _>("atc_code")
            .map_err(db)?
            .as_deref()
            .map(AtcCode::parse)
            .transpose()
            .map_err(corrupt)?,
        manufacturer_name: row.try_get("manufacturer_name").map_err(db)?,
        brand_name: row.try_get("brand_name").map_err(db)?,
        generic_names: row.try_get("generic_names").map_err(db)?,
        dosage_form: row.try_get("dosage_form").map_err(db)?,
        route: row.try_get("route").map_err(db)?,
        release_type: row.try_get("release_type").map_err(db)?,
        strength: row.try_get("strength").map_err(db)?,
        alternative_of: None,
        skus: Vec::new(),
        tier: tier(row.try_get("tier").map_err(db)?)?,
        matched_on: matched_on(&matched)?,
    })
}

impl CatalogueSearch for PgDirectory {
    async fn search_products(
        &self,
        organization: OrganizationId,
        query: &str,
        limit: u32,
        options: &SearchOptions,
    ) -> AppResult<SearchResults> {
        let org = organization.as_uuid();
        let rows = sqlx::query(AssertSqlSafe(with_strength(PRODUCT_SEARCH)))
            .bind(org)
            .bind(query)
            .bind(i64::from(limit) + 1)
            .bind(options.dosage_form.as_deref())
            .bind(options.strength.as_deref())
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        let truncated = rows.len() > limit as usize;
        let mut keys: Vec<(String, ProductId)> = Vec::new();
        let mut items = Vec::with_capacity(rows.len());
        for row in rows.iter().take(limit as usize) {
            let h = hit(row)?;
            if let Some(k) = row.try_get::<Option<String>, _>("ikey").map_err(db)?
                && !keys.iter().any(|(seen, _)| *seen == k)
            {
                keys.push((k, h.product_id));
            }
            items.push(h);
        }
        if options.alternatives && !keys.is_empty() {
            let matched: Vec<Uuid> = items.iter().map(|h| h.product_id.as_uuid()).collect();
            let wanted: Vec<&str> = keys.iter().map(|(k, _)| k.as_str()).collect();
            for row in sqlx::query(AssertSqlSafe(with_strength(ALTERNATIVES)))
                .bind(org)
                .bind(&wanted)
                .bind(&matched)
                .bind(options.dosage_form.as_deref())
                .bind(options.strength.as_deref())
                .bind(i64::from(limit))
                .fetch_all(&self.pool)
                .await
                .map_err(db)?
            {
                let key: Option<String> = row.try_get("ikey").map_err(db)?;
                let mut h = hit(&row)?;
                h.alternative_of = keys
                    .iter()
                    .find(|(k, _)| Some(k) == key.as_ref())
                    .map(|(_, p)| *p);
                items.push(h);
            }
        }

        let ids: Vec<Uuid> = items.iter().map(|h| h.product_id.as_uuid()).collect();
        let mut skus: HashMap<Uuid, Vec<SkuHit>> = HashMap::new();
        if !ids.is_empty() {
            for row in sqlx::query(PAGE_SKUS)
                .bind(org)
                .bind(&ids)
                .fetch_all(&self.pool)
                .await
                .map_err(db)?
            {
                let product: Uuid = row.try_get("product_id").map_err(db)?;
                let code: i64 = row.try_get("stock_code").map_err(db)?;
                skus.entry(product).or_default().push(SkuHit {
                    id: SkuId::from_uuid(row.try_get("id").map_err(db)?),
                    stock_code: u64::try_from(code)
                        .map_err(corrupt)
                        .and_then(|n| StockCode::from_sequence(n).map_err(corrupt))?,
                    display_label: row.try_get("display_label").map_err(db)?,
                    base_unit: row.try_get("base_unit").map_err(db)?,
                });
            }
        }
        for item in &mut items {
            item.skus = skus.remove(&item.product_id.as_uuid()).unwrap_or_default();
        }
        Ok(SearchResults { items, truncated })
    }
}
