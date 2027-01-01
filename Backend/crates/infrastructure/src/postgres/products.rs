//! Products module store (phase 1): categories, profiles, reorder rules, and the stock reads
//! of the product screens. Commands are one transaction each with their audit event.
//!
//! Stock reads judge expiry at each branch's local date, as the posting rules do
//! (`b.expires_on > local date` is usable), and count only the branches they are given.

use std::collections::HashMap;

use medina_application::context::CommandMeta;
use medina_application::ports::products::{
    BatchFilter, BatchKey, BatchStock, BranchStock, BucketQuantities, CategoryRef, ExpiryWindow,
    InventoryActivity, Movement, MovementLine, ProductCategory, ProductFilter, ProductPage,
    ProductProfile, ProductRow, ProductStockStatus, ProductStore, ProductsOverview, ProfileValues,
    ReadScope, ReorderRule, SkuSummary, StockOverview, StockValue, TransferCounts, UnitPrice,
};
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::catalogue::naming::StockCode;
use medina_domain::inventory::{ReorderLevels, StockStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, PostingId, ProductCategoryId, ProductId, SkuId,
    UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, FOREIGN_KEY_VIOLATION, UNIQUE_VIOLATION, audit_meta, check_version, claim,
    complete, constraint, db,
};

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("products are kept by signed-in staff".into()))
}

fn stored<T: std::str::FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|e: T::Err| AppError::internal(format!("stored value '{text}' is invalid: {e}")))
}

fn opt_decimal(row: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    let text: Option<String> = row.try_get(column).map_err(db)?;
    text.as_deref()
        .map(|t| Decimal::from_str_exact(t).map_err(AppError::internal))
        .transpose()
}

fn stock_code(code: i64) -> AppResult<StockCode> {
    u64::try_from(code)
        .map_err(AppError::internal)
        .and_then(|n| StockCode::from_sequence(n).map_err(AppError::internal))
}

fn uuids(branches: &[BranchId]) -> Vec<Uuid> {
    branches.iter().map(BranchId::as_uuid).collect()
}

// ---------------------------------------------------------------------------------------
// Categories and profiles
// ---------------------------------------------------------------------------------------

const CATEGORY_SELECT: &str = "SELECT c.id, c.name, c.created_at,
        (SELECT count(*) FROM product_profiles pp
           JOIN products p ON p.organization_id = pp.organization_id AND p.id = pp.product_id
          WHERE pp.organization_id = c.organization_id AND pp.category_id = c.id
            AND p.status = 'approved') AS product_count
     FROM product_categories c";

fn category_row(row: &PgRow) -> AppResult<ProductCategory> {
    Ok(ProductCategory {
        id: ProductCategoryId::from_uuid(row.try_get("id").map_err(db)?),
        name: row.try_get("name").map_err(db)?,
        product_count: row.try_get("product_count").map_err(db)?,
        created_at: row.try_get("created_at").map_err(db)?,
    })
}

async fn load_profile(
    conn: &mut PgConnection,
    org: OrganizationId,
    product: ProductId,
    lock: bool,
) -> AppResult<ProductProfile> {
    let lock = if lock { " FOR UPDATE OF pp" } else { "" };
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT pp.category_id, c.name AS category_name, pp.schedule::text AS schedule,
                pp.ppb_registration_number, pp.storage_instructions, pp.cold_chain,
                pp.general_sale, pp.version, pp.updated_by, pp.updated_at
         FROM product_profiles pp
         LEFT JOIN product_categories c ON c.id = pp.category_id
         WHERE pp.organization_id = $1 AND pp.product_id = $2{lock}"
    )))
    .bind(org.as_uuid())
    .bind(product.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let Some(row) = row else {
        return Ok(ProductProfile {
            product_id: product,
            category: None,
            schedule: None,
            ppb_registration_number: None,
            storage_instructions: None,
            cold_chain: false,
            general_sale: false,
            version: 0,
            updated_by: None,
            updated_at: None,
        });
    };
    let category: Option<Uuid> = row.try_get("category_id").map_err(db)?;
    let schedule: Option<String> = row.try_get("schedule").map_err(db)?;
    Ok(ProductProfile {
        product_id: product,
        category: match category {
            Some(id) => Some(CategoryRef {
                id: ProductCategoryId::from_uuid(id),
                name: row.try_get("category_name").map_err(db)?,
            }),
            None => None,
        },
        schedule: schedule.as_deref().map(stored).transpose()?,
        ppb_registration_number: row.try_get("ppb_registration_number").map_err(db)?,
        storage_instructions: row.try_get("storage_instructions").map_err(db)?,
        cold_chain: row.try_get("cold_chain").map_err(db)?,
        general_sale: row.try_get("general_sale").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        updated_by: row
            .try_get::<Option<Uuid>, _>("updated_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        updated_at: row.try_get("updated_at").map_err(db)?,
    })
}

/// Marks a draft product as cold chain. An approved product keeps what a person set.
pub(super) async fn mark_cold_chain(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    product: ProductId,
) -> AppResult<()> {
    let org = meta.organization_id;
    let before = load_profile(conn, org, product, true).await?;
    let marked = sqlx::query(
        "INSERT INTO product_profiles (organization_id, product_id, cold_chain, version, updated_by)
         SELECT organization_id, id, true, 1, $3 FROM products
         WHERE organization_id = $1 AND id = $2 AND status = 'draft'
         ON CONFLICT (organization_id, product_id) DO UPDATE
             SET cold_chain = true, version = product_profiles.version + 1,
                 updated_by = EXCLUDED.updated_by, updated_at = now()
             WHERE NOT product_profiles.cold_chain",
    )
    .bind(org.as_uuid())
    .bind(product.as_uuid())
    .bind(user.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    if marked.rows_affected() == 0 {
        return Ok(());
    }
    let after = load_profile(conn, org, product, false).await?;
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action: "products.profile.updated",
            object_type: "product",
            object_id: Some(product.as_uuid()),
            reason: None,
            changes: json!({"before": profile_audit(&before), "after": profile_audit(&after)}),
        },
    )
    .await
}

fn profile_audit(p: &ProductProfile) -> serde_json::Value {
    json!({
        "category_id": p.category.as_ref().map(|c| c.id),
        "category": p.category.as_ref().map(|c| &c.name),
        "schedule": p.schedule, "ppb_registration_number": p.ppb_registration_number,
        "storage_instructions": p.storage_instructions, "cold_chain": p.cold_chain,
        "general_sale": p.general_sale, "version": p.version,
    })
}

async fn load_rule(
    conn: &mut PgConnection,
    org: OrganizationId,
    branch: BranchId,
    sku: SkuId,
    lock: bool,
) -> AppResult<Option<ReorderRule>> {
    let lock = if lock { " FOR UPDATE" } else { "" };
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT branch_id, sku_id, reorder_at, max_quantity, version, updated_by, updated_at
         FROM reorder_rules WHERE organization_id = $1 AND branch_id = $2 AND sku_id = $3{lock}"
    )))
    .bind(org.as_uuid())
    .bind(branch.as_uuid())
    .bind(sku.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(rule_row)
    .transpose()
}

fn rule_row(row: &PgRow) -> AppResult<ReorderRule> {
    Ok(ReorderRule {
        branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
        sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
        levels: ReorderLevels {
            reorder_at: row.try_get("reorder_at").map_err(db)?,
            max: row.try_get("max_quantity").map_err(db)?,
        },
        version: row.try_get("version").map_err(db)?,
        updated_by: UserId::from_uuid(row.try_get("updated_by").map_err(db)?),
        updated_at: row.try_get("updated_at").map_err(db)?,
    })
}

fn rule_audit(r: Option<&ReorderRule>) -> serde_json::Value {
    r.map_or(
        serde_json::Value::Null,
        |r| json!({"reorder_at": r.levels.reorder_at, "max": r.levels.max, "version": r.version}),
    )
}

// ---------------------------------------------------------------------------------------
// Stock by product: one set of CTEs for the list and the overview.
//
// $1 organization, $2 stock branches, $3 batch branches.
// ---------------------------------------------------------------------------------------

const PRODUCT_STOCK: &str = r#"
sku_branch AS (
    SELECT s.sku_id, s.branch_id,
           COALESCE(sum(s.quantity) FILTER (
               WHERE s.bucket = 'available' AND location_sellable(s.location_id)
                 AND b.expires_on > (now() AT TIME ZONE br.timezone)::date), 0)::bigint AS usable,
           sum(s.quantity)::bigint AS on_hand,
           COALESCE((SELECT sum(r.reserved) FROM stock_reserved r
                     WHERE r.organization_id = $1 AND r.branch_id = s.branch_id
                       AND r.sku_id = s.sku_id), 0)::bigint AS reserved
    FROM stock_balances s
    JOIN batches b ON b.id = s.batch_id
    JOIN branches br ON br.id = s.branch_id
    WHERE s.organization_id = $1 AND s.branch_id = ANY($2) AND s.quantity > 0
    GROUP BY s.sku_id, s.branch_id
),
sku_rules AS (
    SELECT r.sku_id, bool_or(COALESCE(x.usable - x.reserved, 0) <= r.reorder_at) AS below
    FROM reorder_rules r
    LEFT JOIN sku_branch x ON x.sku_id = r.sku_id AND x.branch_id = r.branch_id
    WHERE r.organization_id = $1 AND r.branch_id = ANY($2)
    GROUP BY r.sku_id
),
sku_stock AS (
    SELECT k.id AS sku_id, k.product_id,
           COALESCE(sum(x.usable), 0)::bigint AS usable,
           COALESCE(sum(x.on_hand), 0)::bigint AS on_hand,
           COALESCE(sum(x.reserved), 0)::bigint AS reserved,
           COALESCE(bool_or(sr.below), false) AS below
    FROM skus k
    LEFT JOIN sku_branch x ON x.sku_id = k.id
    LEFT JOIN sku_rules sr ON sr.sku_id = k.id
    WHERE k.organization_id = $1 AND k.status = 'approved'
    GROUP BY k.id, k.product_id
),
product_stock AS (
    SELECT p.id AS product_id,
           count(ss.sku_id) AS sku_count,
           COALESCE(sum(ss.usable), 0)::bigint AS usable,
           COALESCE(sum(ss.on_hand), 0)::bigint AS on_hand,
           COALESCE(sum(ss.reserved), 0)::bigint AS reserved,
           CASE WHEN cardinality($2::uuid[]) = 0 THEN NULL
                WHEN count(ss.sku_id) = 0 THEN 'no_sku'
                WHEN COALESCE(sum(ss.usable - ss.reserved), 0) = 0 THEN 'out_of_stock'
                WHEN bool_or(ss.below) THEN 'below_reorder'
                ELSE 'in_stock' END AS stock_status
    FROM products p
    LEFT JOIN sku_stock ss ON ss.product_id = p.id
    WHERE p.organization_id = $1
    GROUP BY p.id
),
batch_days AS (
    SELECT s.batch_id, k.product_id, s.bucket, s.sku_id, s.quantity,
           b.expires_on - (now() AT TIME ZONE br.timezone)::date AS days_left
    FROM stock_balances s
    JOIN batches b ON b.id = s.batch_id
    JOIN branches br ON br.id = s.branch_id
    JOIN skus k ON k.id = s.sku_id
    WHERE s.organization_id = $1 AND s.branch_id = ANY($3) AND s.quantity > 0
),
product_expiry AS (
    SELECT k.product_id, min(b.expires_on) AS nearest_expiry
    FROM stock_balances s
    JOIN batches b ON b.id = s.batch_id
    JOIN branches br ON br.id = s.branch_id
    JOIN skus k ON k.id = s.sku_id
    WHERE s.organization_id = $1 AND s.branch_id = ANY($3) AND s.quantity > 0
      AND s.bucket = 'available' AND location_sellable(s.location_id)
      AND b.expires_on > (now() AT TIME ZONE br.timezone)::date
    GROUP BY k.product_id
)
"#;

/// Products matching the filter, with everything the list shows. $4 statuses, $5 text,
/// $6 category, $7 schedule, $8 stock status, $9 expiring, $10 after, $11 limit + 1.
const PRODUCT_LIST: &str = r#"
filtered AS (
    SELECT p.id, p.product_kind::text AS product_kind, p.status::text AS status,
           p.display_label, p.original_label, p.atc_code,
           mf.name AS manufacturer_name, bd.name AS brand_name,
           f.dosage_form::text AS dosage_form,
           pp.category_id, c.name AS category_name, pp.schedule::text AS schedule,
           COALESCE(pp.cold_chain, false) AS cold_chain,
           ps.usable, ps.on_hand, ps.reserved, ps.stock_status, pe.nearest_expiry
    FROM products p
    JOIN product_stock ps ON ps.product_id = p.id
    LEFT JOIN product_expiry pe ON pe.product_id = p.id
    LEFT JOIN product_profiles pp ON pp.organization_id = p.organization_id AND pp.product_id = p.id
    LEFT JOIN product_categories c ON c.id = pp.category_id
    LEFT JOIN manufacturers mf ON mf.id = p.manufacturer_id
    LEFT JOIN brands bd ON bd.id = p.brand_id
    LEFT JOIN formulations f ON f.id = p.formulation_id
    WHERE p.organization_id = $1
      AND p.status::text = ANY($4)
      AND ($5::text IS NULL
           OR (' ' || concat_ws(' ', p.search_label, p.search_original, bd.search_name))
              LIKE '% ' || catalogue_search_text($5) || '%'
           OR EXISTS (SELECT 1 FROM formulation_ingredients fi
                      JOIN ingredients i ON i.id = fi.ingredient_id
                      WHERE fi.formulation_id = p.formulation_id
                        AND (' ' || i.search_name) LIKE '% ' || catalogue_search_text($5) || '%')
           OR EXISTS (SELECT 1 FROM skus k
                      WHERE k.organization_id = $1 AND k.product_id = p.id
                        AND 'sku ' || lpad(k.stock_code::text, 6, '0')
                            LIKE catalogue_search_text($5) || '%'))
      AND ($6::uuid IS NULL OR pp.category_id = $6)
      AND ($7::text IS NULL OR pp.schedule::text = $7)
      AND ($8::text IS NULL OR ps.stock_status = $8)
      AND (NOT $9 OR EXISTS (SELECT 1 FROM batch_days bd2
                             WHERE bd2.product_id = p.id AND bd2.days_left BETWEEN 1 AND 90))
)
SELECT f.*,
       (SELECT coalesce(array_agg(i.name ORDER BY i.name), '{}')
          FROM products p2
          JOIN formulation_ingredients fi ON fi.formulation_id = p2.formulation_id
          JOIN ingredients i ON i.id = fi.ingredient_id
         WHERE p2.id = f.id) AS generic_names,
       (SELECT count(*) FROM filtered) AS total
FROM filtered f
WHERE $10::uuid IS NULL
   OR (f.display_label, f.id) > (SELECT display_label, id FROM products
                                 WHERE organization_id = $1 AND id = $10)
ORDER BY f.display_label, f.id
LIMIT $11
"#;

/// The approved SKUs of the page's products with their stock, weighted-average cost and the
/// wholesale price in force on $5 in the smallest priced sale unit (none when $5 is null).
/// $4 product ids.
const PAGE_SKUS: &str = r#"
SELECT k.product_id, k.id, k.stock_code, k.display_label, k.base_unit, k.presentation,
       ss.usable, ss.on_hand, ss.reserved, ss.below, c.average_cost::text AS average_cost,
       w.unit_code AS w_unit, w.base_quantity AS w_base, w.price::text AS w_price,
       w.effective_from AS w_from
FROM skus k
JOIN sku_stock ss ON ss.sku_id = k.id
LEFT JOIN sku_costs c ON c.organization_id = k.organization_id AND c.sku_id = k.id
LEFT JOIN LATERAL (
    SELECT p.unit_code, p.base_quantity, p.price, p.effective_from
    FROM sku_prices p
    JOIN price_lists l ON l.id = p.price_list_id AND l.kind = 'organization'
    JOIN sku_uoms u ON u.organization_id = p.organization_id AND u.sku_id = p.sku_id
                   AND u.unit_code = p.unit_code AND u.status = 'approved' AND u.can_sell
    WHERE p.organization_id = $1 AND p.sku_id = k.id AND p.level = 'wholesale'
      AND $5::date IS NOT NULL AND p.effective_from <= $5::date
    ORDER BY p.base_quantity, p.unit_code, p.effective_from DESC, p.approved_at DESC, p.id DESC
    LIMIT 1
) w ON true
WHERE k.organization_id = $1 AND k.product_id = ANY($4) AND k.status = 'approved'
ORDER BY k.stock_code
"#;

const OVERVIEW: &str = r#"
SELECT
    (SELECT count(*) FROM products WHERE organization_id = $1 AND status = 'approved')
        AS active_products,
    (SELECT count(*) FROM products WHERE organization_id = $1 AND status = 'inactive')
        AS inactive_products,
    (SELECT count(*) FROM products p
       JOIN product_profiles pp ON pp.organization_id = p.organization_id AND pp.product_id = p.id
      WHERE p.organization_id = $1 AND p.status = 'approved' AND pp.schedule = 'rx')
        AS prescription_products,
    (SELECT count(DISTINCT pp.category_id) FROM products p
       JOIN product_profiles pp ON pp.organization_id = p.organization_id AND pp.product_id = p.id
      WHERE p.organization_id = $1 AND p.status = 'approved')
        AS categories_in_use,
    (SELECT count(*) FROM product_stock ps JOIN products p ON p.id = ps.product_id
      WHERE p.status = 'approved' AND ps.stock_status = 'below_reorder') AS below_reorder,
    (SELECT count(*) FROM product_stock ps JOIN products p ON p.id = ps.product_id
      WHERE p.status = 'approved' AND ps.stock_status = 'out_of_stock') AS out_of_stock,
    (SELECT count(*) FROM product_stock ps JOIN products p ON p.id = ps.product_id
      WHERE p.status = 'approved' AND ps.stock_status = 'no_sku') AS without_sku,
    (SELECT count(DISTINCT batch_id) FROM batch_days WHERE days_left <= 0) AS expired_batches,
    (SELECT count(DISTINCT batch_id) FROM batch_days WHERE days_left BETWEEN 1 AND 30)
        AS expiring_within_30_days,
    (SELECT count(DISTINCT batch_id) FROM batch_days WHERE days_left BETWEEN 31 AND 90)
        AS expiring_in_31_to_90_days,
    (SELECT count(DISTINCT batch_id) FROM batch_days WHERE bucket = 'quarantine')
        AS quarantine_batches,
    (SELECT COALESCE(sum(x.on_hand * c.average_cost), 0) FROM sku_branch x
       JOIN sku_costs c ON c.organization_id = $1 AND c.sku_id = x.sku_id)::text AS stock_value,
    (SELECT count(DISTINCT x.sku_id) FROM sku_branch x
       LEFT JOIN sku_costs c ON c.organization_id = $1 AND c.sku_id = x.sku_id
      WHERE c.average_cost IS NULL) AS skus_without_cost,
    (SELECT COALESCE(sum(bd.quantity * c.average_cost), 0) FROM batch_days bd
       JOIN sku_costs c ON c.organization_id = $1 AND c.sku_id = bd.sku_id
      WHERE bd.days_left <= 0)::text AS expired_value,
    (SELECT COALESCE(sum(bd.quantity * c.average_cost), 0) FROM batch_days bd
       JOIN sku_costs c ON c.organization_id = $1 AND c.sku_id = bd.sku_id
      WHERE bd.days_left BETWEEN 1 AND 30)::text AS expiring_within_30_days_value,
    (SELECT COALESCE(sum(bd.quantity * c.average_cost), 0) FROM batch_days bd
       JOIN sku_costs c ON c.organization_id = $1 AND c.sku_id = bd.sku_id
      WHERE bd.days_left BETWEEN 31 AND 90)::text AS expiring_in_31_to_90_days_value
"#;

/// Activity for the inventory overview, over the PRODUCT_STOCK CTEs. Transfers count when
/// either site is read; in and out by the site read.
const INVENTORY_ACTIVITY: &str = r#"
SELECT
    (SELECT count(DISTINCT sku_id) FROM sku_branch WHERE usable > 0) AS skus_in_stock,
    (SELECT count(DISTINCT r.sku_id) FROM stock_reserved r
      WHERE r.organization_id = $1 AND r.branch_id = ANY($2) AND r.reserved > 0)
        AS skus_reserved,
    (SELECT count(DISTINCT batch_id) FROM batch_days WHERE bucket = 'damaged')
        AS damaged_batches,
    (SELECT count(*) FILTER (WHERE t.status = 'submitted') FROM transfers t
      WHERE t.organization_id = $1
        AND (t.from_branch_id = ANY($2) OR t.to_branch_id = ANY($2))) AS awaiting_approval,
    (SELECT count(*) FILTER (WHERE t.status = 'approved') FROM transfers t
      WHERE t.organization_id = $1
        AND (t.from_branch_id = ANY($2) OR t.to_branch_id = ANY($2))) AS awaiting_dispatch,
    (SELECT count(*) FROM transfers t
      WHERE t.organization_id = $1 AND t.status = 'dispatched' AND t.to_branch_id = ANY($2))
        AS in_transit_in,
    (SELECT count(*) FROM transfers t
      WHERE t.organization_id = $1 AND t.status = 'dispatched' AND t.from_branch_id = ANY($2))
        AS in_transit_out,
    (SELECT count(*) FROM inventory_postings p
      WHERE p.organization_id = $1 AND p.branch_id = ANY($2) AND p.kind = 'adjustment'
        AND p.posted_at >= now() - interval '30 days') AS adjustments_last_30_days,
    (SELECT count(*) FROM inventory_postings p
      WHERE p.organization_id = $1 AND p.branch_id = ANY($2)
        AND p.posted_at >= now() - interval '7 days') AS postings_last_7_days
"#;

fn quantities(row: &PgRow) -> AppResult<BucketQuantities> {
    Ok(BucketQuantities {
        usable: row.try_get("usable").map_err(db)?,
        available: row.try_get("available").map_err(db)?,
        quarantine: row.try_get("quarantine").map_err(db)?,
        damaged: row.try_get("damaged").map_err(db)?,
        expired: row.try_get("expired").map_err(db)?,
        reserved: row.try_get("reserved").map_err(db)?,
    })
}

const BUCKET_SUMS: &str = "
    COALESCE(sum(s.quantity) FILTER (WHERE s.bucket = 'available'
        AND location_sellable(s.location_id)
        AND b.expires_on > (now() AT TIME ZONE br.timezone)::date), 0)::bigint AS usable,
    COALESCE(sum(s.quantity) FILTER (WHERE s.bucket = 'available'), 0)::bigint AS available,
    COALESCE(sum(s.quantity) FILTER (WHERE s.bucket = 'quarantine'), 0)::bigint AS quarantine,
    COALESCE(sum(s.quantity) FILTER (WHERE s.bucket = 'damaged'), 0)::bigint AS damaged,
    COALESCE(sum(s.quantity) FILTER (WHERE s.bucket = 'expired'), 0)::bigint AS expired";

impl ProductStore for PgDirectory {
    async fn list_categories(
        &self,
        organization: OrganizationId,
    ) -> AppResult<Vec<ProductCategory>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{CATEGORY_SELECT} WHERE c.organization_id = $1 ORDER BY c.name_key, c.id"
        )))
        .bind(organization.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(category_row)
        .collect()
    }

    async fn create_category(&self, meta: &CommandMeta, name: &str) -> AppResult<ProductCategory> {
        const SCOPE: &str = "products.category.create";
        let user = actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(category) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(category);
        }
        let id = ProductCategoryId::new();
        sqlx::query(
            "INSERT INTO product_categories (id, organization_id, name, created_by)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(id.as_uuid())
        .bind(meta.organization_id.as_uuid())
        .bind(name)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, n)) if c == UNIQUE_VIOLATION && n == "product_categories_name_unique" => {
                AppError::Duplicate {
                    code: "DUPLICATE_NAME",
                    message: format!("a category named \"{name}\" already exists"),
                }
            }
            _ => db(e),
        })?;
        let category = category_row(
            &sqlx::query(sqlx::AssertSqlSafe(format!(
                "{CATEGORY_SELECT} WHERE c.id = $1"
            )))
            .bind(id.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?,
        )?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "products.category.created",
                object_type: "product_category",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"after": {"name": category.name}}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &category).await?;
        tx.commit().await.map_err(db)?;
        Ok(category)
    }

    async fn product_status(
        &self,
        organization: OrganizationId,
        product: ProductId,
    ) -> AppResult<Option<CatalogueStatus>> {
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status::text FROM products WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization.as_uuid())
        .bind(product.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        status.as_deref().map(stored).transpose()
    }

    async fn sku_status(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> AppResult<Option<CatalogueStatus>> {
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status::text FROM skus WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        status.as_deref().map(stored).transpose()
    }

    async fn get_profile(
        &self,
        organization: OrganizationId,
        product: ProductId,
    ) -> AppResult<ProductProfile> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_profile(&mut conn, organization, product, false).await
    }

    async fn write_profile(
        &self,
        meta: &CommandMeta,
        product: ProductId,
        expected_version: i32,
        values: &ProfileValues,
    ) -> AppResult<ProductProfile> {
        const SCOPE: &str = "products.profile.write";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(profile) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(profile);
        }
        // FOR SHARE waits for a concurrent submit or approval, then reads its outcome.
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status::text FROM products WHERE organization_id = $1 AND id = $2 FOR SHARE",
        )
        .bind(org.as_uuid())
        .bind(product.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let status: CatalogueStatus = status
            .as_deref()
            .map(stored)
            .transpose()?
            .ok_or(AppError::NotFound("product"))?;
        if !matches!(status, CatalogueStatus::Draft | CatalogueStatus::Approved) {
            return Err(AppError::InvalidState(format!(
                "a profile is written while its product is a draft or approved; this product is {status}"
            )));
        }
        // Serializes the first write of a profile (no row to lock yet).
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("product_profile:{org}:{product}"))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let before = load_profile(&mut tx, org, product, true).await?;
        check_version(before.version, expected_version)?;
        sqlx::query(
            "INSERT INTO product_profiles (organization_id, product_id, category_id, schedule,
                 ppb_registration_number, storage_instructions, cold_chain, general_sale, version, updated_by)
             VALUES ($1, $2, $3, $4::product_schedule, $5, $6, $7, $9, 1, $8)
             ON CONFLICT (organization_id, product_id) DO UPDATE SET
                 category_id = EXCLUDED.category_id, schedule = EXCLUDED.schedule,
                 ppb_registration_number = EXCLUDED.ppb_registration_number,
                 storage_instructions = EXCLUDED.storage_instructions,
                 cold_chain = EXCLUDED.cold_chain, general_sale = EXCLUDED.general_sale,
                 version = product_profiles.version + 1,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(org.as_uuid())
        .bind(product.as_uuid())
        .bind(values.category.map(|c| c.as_uuid()))
        .bind(values.schedule.map(|s| s.as_str()))
        .bind(values.ppb_registration_number.as_deref())
        .bind(values.storage_instructions.as_deref())
        .bind(values.cold_chain)
        .bind(user.as_uuid())
        .bind(values.general_sale)
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, _)) if c == FOREIGN_KEY_VIOLATION => AppError::NotFound("product category"),
            _ => db(e),
        })?;
        let after = load_profile(&mut tx, org, product, false).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "products.profile.updated",
                object_type: "product",
                object_id: Some(product.as_uuid()),
                reason: None,
                changes: json!({"before": profile_audit(&before), "after": profile_audit(&after)}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn set_rule(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        sku: SkuId,
        expected_version: i32,
        levels: ReorderLevels,
    ) -> AppResult<ReorderRule> {
        const SCOPE: &str = "products.reorder_rule.set";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(rule) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(rule);
        }
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("reorder_rule:{org}:{branch}:{sku}"))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        // Re-check under a share lock: a deactivation racing this write waits or wins.
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status::text FROM skus WHERE organization_id = $1 AND id = $2 FOR SHARE",
        )
        .bind(org.as_uuid())
        .bind(sku.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if status.as_deref() == Some("inactive") {
            return Err(AppError::InvalidState(
                "an inactive SKU takes no reorder rule".into(),
            ));
        }
        let before = load_rule(&mut tx, org, branch, sku, true).await?;
        check_version(before.as_ref().map_or(0, |r| r.version), expected_version)?;
        sqlx::query(
            "INSERT INTO reorder_rules (organization_id, branch_id, sku_id, reorder_at,
                                        max_quantity, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $6)
             ON CONFLICT (organization_id, branch_id, sku_id) DO UPDATE SET
                 reorder_at = EXCLUDED.reorder_at, max_quantity = EXCLUDED.max_quantity,
                 version = reorder_rules.version + 1,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .bind(sku.as_uuid())
        .bind(levels.reorder_at)
        .bind(levels.max)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = load_rule(&mut tx, org, branch, sku, false)
            .await?
            .ok_or_else(|| AppError::internal("reorder rule vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "inventory.reorder_rule.set",
                object_type: "sku",
                object_id: Some(sku.as_uuid()),
                reason: None,
                changes: json!({"branch_id": branch, "before": rule_audit(before.as_ref()),
                                "after": rule_audit(Some(&after))}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn remove_rule(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        sku: SkuId,
        expected_version: i32,
    ) -> AppResult<()> {
        const SCOPE: &str = "products.reorder_rule.remove";
        actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(()) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(());
        }
        let before = load_rule(&mut tx, org, branch, sku, true)
            .await?
            .ok_or(AppError::NotFound("reorder rule"))?;
        check_version(before.version, expected_version)?;
        sqlx::query(
            "DELETE FROM reorder_rules
             WHERE organization_id = $1 AND branch_id = $2 AND sku_id = $3",
        )
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .bind(sku.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "inventory.reorder_rule.removed",
                object_type: "sku",
                object_id: Some(sku.as_uuid()),
                reason: None,
                changes: json!({"branch_id": branch, "before": rule_audit(Some(&before)),
                                "after": null}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &()).await?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }

    async fn sku_branch_stock(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        branches: &[BranchId],
    ) -> AppResult<Vec<BranchStock>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT br.id AS branch_id, br.code, br.name, q.*,
                    (SELECT COALESCE(sum(rs.reserved), 0) FROM stock_reserved rs
                      WHERE rs.organization_id = $1 AND rs.branch_id = br.id
                        AND rs.sku_id = $2)::bigint AS reserved,
                    r.sku_id AS rule_sku, r.reorder_at, r.max_quantity, r.version,
                    r.updated_by, r.updated_at
             FROM branches br
             CROSS JOIN LATERAL (
                 SELECT {BUCKET_SUMS}
                 FROM stock_balances s JOIN batches b ON b.id = s.batch_id
                 WHERE s.organization_id = $1 AND s.branch_id = br.id AND s.sku_id = $2
             ) q
             LEFT JOIN reorder_rules r
                    ON r.organization_id = $1 AND r.branch_id = br.id AND r.sku_id = $2
             WHERE br.organization_id = $1 AND br.id = ANY($3)
             ORDER BY array_position($3, br.id)"
        )))
        .bind(organization.as_uuid())
        .bind(sku.as_uuid())
        .bind(uuids(branches))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|row| {
                let has_rule: Option<Uuid> = row.try_get("rule_sku").map_err(db)?;
                let branch_id = BranchId::from_uuid(row.try_get("branch_id").map_err(db)?);
                Ok(BranchStock {
                    branch_id,
                    branch_code: row.try_get("code").map_err(db)?,
                    branch_name: row.try_get("name").map_err(db)?,
                    quantities: quantities(row)?,
                    rule: match has_rule {
                        Some(_) => Some(ReorderRule {
                            branch_id,
                            sku_id: sku,
                            levels: ReorderLevels {
                                reorder_at: row.try_get("reorder_at").map_err(db)?,
                                max: row.try_get("max_quantity").map_err(db)?,
                            },
                            version: row.try_get("version").map_err(db)?,
                            updated_by: UserId::from_uuid(row.try_get("updated_by").map_err(db)?),
                            updated_at: row.try_get("updated_at").map_err(db)?,
                        }),
                        None => None,
                    },
                })
            })
            .collect()
    }

    async fn list_products(
        &self,
        organization: OrganizationId,
        filter: &ProductFilter,
        scope: &ReadScope,
        after: Option<Uuid>,
        limit: u32,
    ) -> AppResult<ProductPage> {
        let org = organization.as_uuid();
        let stock = uuids(&scope.stock);
        let batches = uuids(&scope.batches);
        let statuses: Vec<&str> = filter.statuses.iter().map(|s| s.as_str()).collect();
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "WITH {PRODUCT_STOCK}, {PRODUCT_LIST}"
        )))
        .bind(org)
        .bind(&stock)
        .bind(&batches)
        .bind(&statuses)
        .bind(filter.text.as_deref())
        .bind(filter.category.map(|c| c.as_uuid()))
        .bind(filter.schedule.map(|s| s.as_str()))
        .bind(filter.stock_status.map(ProductStockStatus::as_str))
        .bind(filter.expiring)
        .bind(after)
        .bind(i64::from(limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let total = match rows.first() {
            Some(r) => r.try_get("total").map_err(db)?,
            None => 0,
        };
        let has_stock = !scope.stock.is_empty();
        let mut items = Vec::with_capacity(rows.len().min(limit as usize));
        for row in rows.iter().take(limit as usize) {
            let kind: String = row.try_get("product_kind").map_err(db)?;
            let status: String = row.try_get("status").map_err(db)?;
            let schedule: Option<String> = row.try_get("schedule").map_err(db)?;
            let stock_status: Option<String> = row.try_get("stock_status").map_err(db)?;
            let category: Option<Uuid> = row.try_get("category_id").map_err(db)?;
            items.push(ProductRow {
                id: ProductId::from_uuid(row.try_get("id").map_err(db)?),
                kind: stored(&kind)?,
                status: stored(&status)?,
                display_label: row.try_get("display_label").map_err(db)?,
                original_label: row.try_get("original_label").map_err(db)?,
                atc_code: row.try_get("atc_code").map_err(db)?,
                manufacturer_name: row.try_get("manufacturer_name").map_err(db)?,
                brand_name: row.try_get("brand_name").map_err(db)?,
                generic_names: row.try_get("generic_names").map_err(db)?,
                dosage_form: row.try_get("dosage_form").map_err(db)?,
                category: match category {
                    Some(id) => Some(CategoryRef {
                        id: ProductCategoryId::from_uuid(id),
                        name: row.try_get("category_name").map_err(db)?,
                    }),
                    None => None,
                },
                schedule: schedule.as_deref().map(stored).transpose()?,
                cold_chain: row.try_get("cold_chain").map_err(db)?,
                skus: Vec::new(),
                usable: has_stock
                    .then(|| row.try_get("usable"))
                    .transpose()
                    .map_err(db)?,
                on_hand: has_stock
                    .then(|| row.try_get("on_hand"))
                    .transpose()
                    .map_err(db)?,
                reserved: has_stock
                    .then(|| row.try_get("reserved"))
                    .transpose()
                    .map_err(db)?,
                available_to_promise: if has_stock {
                    let usable: i64 = row.try_get("usable").map_err(db)?;
                    let reserved: i64 = row.try_get("reserved").map_err(db)?;
                    Some((usable - reserved).max(0))
                } else {
                    None
                },
                stock_status: stock_status
                    .as_deref()
                    .map(|s| match s {
                        "in_stock" => Ok(ProductStockStatus::InStock),
                        "below_reorder" => Ok(ProductStockStatus::BelowReorder),
                        "out_of_stock" => Ok(ProductStockStatus::OutOfStock),
                        "no_sku" => Ok(ProductStockStatus::NoSku),
                        other => Err(AppError::internal(format!("stock status {other}"))),
                    })
                    .transpose()?,
                nearest_expiry: row.try_get("nearest_expiry").map_err(db)?,
            });
        }
        let next_cursor = (rows.len() > limit as usize)
            .then(|| items.last().map(|p: &ProductRow| p.id.as_uuid()))
            .flatten();

        let ids: Vec<Uuid> = items.iter().map(|p| p.id.as_uuid()).collect();
        if !ids.is_empty() {
            let mut skus: HashMap<Uuid, Vec<SkuSummary>> = HashMap::new();
            for row in sqlx::query(sqlx::AssertSqlSafe(format!(
                "WITH {PRODUCT_STOCK} {PAGE_SKUS}"
            )))
            .bind(org)
            .bind(&stock)
            .bind(&batches)
            .bind(&ids)
            .bind(scope.price_day)
            .fetch_all(&self.pool)
            .await
            .map_err(db)?
            {
                let product: Uuid = row.try_get("product_id").map_err(db)?;
                let usable: i64 = row.try_get("usable").map_err(db)?;
                let reserved: i64 = row.try_get("reserved").map_err(db)?;
                let promise = (usable - reserved).max(0);
                let below: bool = row.try_get("below").map_err(db)?;
                skus.entry(product).or_default().push(SkuSummary {
                    id: SkuId::from_uuid(row.try_get("id").map_err(db)?),
                    stock_code: stock_code(row.try_get("stock_code").map_err(db)?)?,
                    display_label: row.try_get("display_label").map_err(db)?,
                    base_unit: row.try_get("base_unit").map_err(db)?,
                    presentation: row.try_get("presentation").map_err(db)?,
                    usable: has_stock.then_some(usable),
                    on_hand: has_stock
                        .then(|| row.try_get("on_hand"))
                        .transpose()
                        .map_err(db)?,
                    reserved: has_stock.then_some(reserved),
                    available_to_promise: has_stock.then_some(promise),
                    status: has_stock.then_some(if promise <= 0 {
                        StockStatus::OutOfStock
                    } else if below {
                        StockStatus::BelowReorder
                    } else {
                        StockStatus::InStock
                    }),
                    average_cost: if scope.cost {
                        opt_decimal(&row, "average_cost")?
                    } else {
                        None
                    },
                    wholesale: match opt_decimal(&row, "w_price")? {
                        Some(price) if scope.price_day.is_some() => Some(UnitPrice {
                            unit_code: row.try_get("w_unit").map_err(db)?,
                            base_quantity: row.try_get("w_base").map_err(db)?,
                            price,
                            effective_from: row.try_get("w_from").map_err(db)?,
                        }),
                        _ => None,
                    },
                    margin_flagged: None,
                });
            }
            for item in &mut items {
                item.skus = skus.remove(&item.id.as_uuid()).unwrap_or_default();
            }
        }
        Ok(ProductPage {
            items,
            total,
            next_cursor,
        })
    }

    async fn overview(
        &self,
        organization: OrganizationId,
        scope: &ReadScope,
    ) -> AppResult<ProductsOverview> {
        // Batch counts are expiry detail (ADR 0012): only over branches with batch read.
        let stock = uuids(&scope.stock);
        let batches = uuids(&scope.batches);
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "WITH {PRODUCT_STOCK} {OVERVIEW}"
        )))
        .bind(organization.as_uuid())
        .bind(&stock)
        .bind(&batches)
        .fetch_one(&self.pool)
        .await
        .map_err(db)?;
        let get = |name: &str| row.try_get::<i64, _>(name).map_err(db);
        let batch_count = |name: &str| -> AppResult<Option<i64>> {
            if scope.batches.is_empty() {
                Ok(None)
            } else {
                get(name).map(Some)
            }
        };
        Ok(ProductsOverview {
            active_products: get("active_products")?,
            inactive_products: get("inactive_products")?,
            prescription_products: get("prescription_products")?,
            categories_in_use: get("categories_in_use")?,
            stock: if scope.stock.is_empty() {
                None
            } else {
                Some(StockOverview {
                    below_reorder: get("below_reorder")?,
                    out_of_stock: get("out_of_stock")?,
                    without_sku: get("without_sku")?,
                    expired_batches: batch_count("expired_batches")?,
                    expiring_within_30_days: batch_count("expiring_within_30_days")?,
                    expiring_in_31_to_90_days: batch_count("expiring_in_31_to_90_days")?,
                    quarantine_batches: batch_count("quarantine_batches")?,
                    value: if scope.cost {
                        let money = |name: &str| -> AppResult<Decimal> {
                            opt_decimal(&row, name)?
                                .ok_or_else(|| AppError::internal(format!("no {name}")))
                        };
                        let batch_money = |name: &str| -> AppResult<Option<Decimal>> {
                            if scope.batches.is_empty() {
                                Ok(None)
                            } else {
                                money(name).map(Some)
                            }
                        };
                        Some(StockValue {
                            stock_value: money("stock_value")?,
                            skus_without_cost: get("skus_without_cost")?,
                            expired: batch_money("expired_value")?,
                            expiring_within_30_days: batch_money("expiring_within_30_days_value")?,
                            expiring_in_31_to_90_days: batch_money(
                                "expiring_in_31_to_90_days_value",
                            )?,
                        })
                    } else {
                        None
                    },
                })
            },
        })
    }

    async fn inventory_activity(
        &self,
        organization: OrganizationId,
        scope: &ReadScope,
    ) -> AppResult<InventoryActivity> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "WITH {PRODUCT_STOCK} {INVENTORY_ACTIVITY}"
        )))
        .bind(organization.as_uuid())
        .bind(uuids(&scope.stock))
        .bind(uuids(&scope.batches))
        .fetch_one(&self.pool)
        .await
        .map_err(db)?;
        let get = |name: &str| row.try_get::<i64, _>(name).map_err(db);
        Ok(InventoryActivity {
            skus_in_stock: get("skus_in_stock")?,
            skus_reserved: get("skus_reserved")?,
            // Batch counts are expiry detail (ADR 0012): only over branches with batch read.
            damaged_batches: if scope.batches.is_empty() {
                None
            } else {
                Some(get("damaged_batches")?)
            },
            transfers: TransferCounts {
                awaiting_approval: get("awaiting_approval")?,
                awaiting_dispatch: get("awaiting_dispatch")?,
                in_transit_in: get("in_transit_in")?,
                in_transit_out: get("in_transit_out")?,
            },
            adjustments_last_30_days: get("adjustments_last_30_days")?,
            postings_last_7_days: get("postings_last_7_days")?,
        })
    }

    async fn list_batches(
        &self,
        organization: OrganizationId,
        branches: &[BranchId],
        filter: &BatchFilter,
        after: Option<BatchKey>,
        limit: u32,
        with_cost: bool,
    ) -> AppResult<Vec<BatchStock>> {
        let window = filter.expiry.map(|w| match w {
            ExpiryWindow::Expired => "expired",
            ExpiryWindow::Within30Days => "within_30",
            ExpiryWindow::Within31To90Days => "within_31_90",
            ExpiryWindow::ShortDated => "short_dated",
        });
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "WITH held AS (
                 SELECT s.batch_id, s.location_id, s.branch_id, s.sku_id, {BUCKET_SUMS},
                        COALESCE((SELECT rs.reserved FROM stock_reserved rs
                                   WHERE rs.organization_id = $1
                                     AND rs.location_id = s.location_id
                                     AND rs.sku_id = s.sku_id
                                     AND rs.batch_id = s.batch_id), 0)::bigint AS reserved,
                        b.expires_on - (now() AT TIME ZONE br.timezone)::date AS days_left
                 FROM stock_balances s
                 JOIN batches b ON b.id = s.batch_id
                 JOIN branches br ON br.id = s.branch_id
                 WHERE s.organization_id = $1 AND s.branch_id = ANY($2) AND s.quantity > 0
                   AND ($3::uuid IS NULL OR s.sku_id = $3)
                 GROUP BY s.batch_id, s.location_id, s.branch_id, s.sku_id, b.expires_on,
                          br.timezone
             )
             SELECT h.*, b.lot_number, b.expires_on, b.expiry_precision::text AS expiry_precision,
                    b.manufactured_on, k.stock_code, k.display_label AS sku_label, k.base_unit,
                    k.product_id, p.display_label AS product_label,
                    br.code AS branch_code, br.name AS branch_name,
                    l.code AS location_code, l.name AS location_name,
                    c.average_cost::text AS average_cost,
                    (SELECT min(ip.posted_at) FROM inventory_entries e
                       JOIN inventory_postings ip ON ip.id = e.posting_id
                      WHERE e.organization_id = $1 AND e.sku_id = h.sku_id
                        AND e.batch_id = h.batch_id AND e.location_id = h.location_id
                        AND ip.kind = 'receipt') AS first_received_at
             FROM held h
             JOIN batches b ON b.id = h.batch_id
             JOIN skus k ON k.id = h.sku_id
             JOIN products p ON p.id = k.product_id
             JOIN branches br ON br.id = h.branch_id
             JOIN locations l ON l.id = h.location_id
             LEFT JOIN sku_costs c ON c.organization_id = $1 AND c.sku_id = h.sku_id
             WHERE ($4::uuid IS NULL OR k.product_id = $4)
               AND ($5::text IS NULL
                    OR ($5 = 'expired' AND h.days_left <= 0)
                    OR ($5 = 'within_30' AND h.days_left BETWEEN 1 AND 30)
                    OR ($5 = 'within_31_90' AND h.days_left BETWEEN 31 AND 90)
                    OR ($5 = 'short_dated' AND h.days_left <= 90))
               AND ($6::text IS NULL
                    OR ($6 = 'available' AND h.available > 0)
                    OR ($6 = 'quarantine' AND h.quarantine > 0)
                    OR ($6 = 'damaged' AND h.damaged > 0)
                    OR ($6 = 'expired' AND h.expired > 0))
               AND ($7::date IS NULL OR (b.expires_on, h.batch_id, h.location_id) > ($7, $8, $9))
             ORDER BY b.expires_on, h.batch_id, h.location_id
             LIMIT $10"
        )))
        .bind(organization.as_uuid())
        .bind(uuids(branches))
        .bind(filter.sku.map(|s| s.as_uuid()))
        .bind(filter.product.map(|p| p.as_uuid()))
        .bind(window)
        .bind(filter.bucket.map(|b| b.as_str()))
        .bind(after.map(|a| a.expires_on))
        .bind(after.map(|a| a.batch.as_uuid()))
        .bind(after.map(|a| a.location.as_uuid()))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|row| {
                let precision: String = row.try_get("expiry_precision").map_err(db)?;
                Ok(BatchStock {
                    batch_id: BatchId::from_uuid(row.try_get("batch_id").map_err(db)?),
                    lot_number: row.try_get("lot_number").map_err(db)?,
                    expires_on: row.try_get("expires_on").map_err(db)?,
                    expiry_precision: stored(&precision)?,
                    manufactured_on: row.try_get("manufactured_on").map_err(db)?,
                    days_left: row.try_get("days_left").map_err(db)?,
                    sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
                    stock_code: stock_code(row.try_get("stock_code").map_err(db)?)?,
                    sku_label: row.try_get("sku_label").map_err(db)?,
                    base_unit: row.try_get("base_unit").map_err(db)?,
                    product_id: ProductId::from_uuid(row.try_get("product_id").map_err(db)?),
                    product_label: row.try_get("product_label").map_err(db)?,
                    branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
                    branch_code: row.try_get("branch_code").map_err(db)?,
                    branch_name: row.try_get("branch_name").map_err(db)?,
                    location_id: LocationId::from_uuid(row.try_get("location_id").map_err(db)?),
                    location_code: row.try_get("location_code").map_err(db)?,
                    location_name: row.try_get("location_name").map_err(db)?,
                    quantities: quantities(row)?,
                    first_received_at: row.try_get("first_received_at").map_err(db)?,
                    average_cost: if with_cost {
                        opt_decimal(row, "average_cost")?
                    } else {
                        None
                    },
                })
            })
            .collect()
    }

    async fn sku_movements(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        branches: &[BranchId],
        before: Option<PostingId>,
        limit: u32,
    ) -> AppResult<Vec<Movement>> {
        let org = organization.as_uuid();
        let rows = sqlx::query(
            "WITH hits AS (
                 SELECT DISTINCT posting_id FROM inventory_entries
                 WHERE organization_id = $1 AND sku_id = $2 AND branch_id = ANY($3)
             )
             SELECT ip.id, ip.branch_id, br.code AS branch_code, ip.site_seq,
                    ip.kind::text AS kind, ip.source_type, ip.source_id, ip.reason,
                    ip.reverses_posting_id, ip.posted_by, u.display_name, ip.posted_at
             FROM hits
             JOIN inventory_postings ip ON ip.id = hits.posting_id
             JOIN branches br ON br.id = ip.branch_id
             JOIN users u ON u.id = ip.posted_by
             WHERE $4::uuid IS NULL
                OR (ip.posted_at, ip.id) < (SELECT posted_at, id FROM inventory_postings
                                            WHERE organization_id = $1 AND id = $4)
             ORDER BY ip.posted_at DESC, ip.id DESC
             LIMIT $5",
        )
        .bind(org)
        .bind(sku.as_uuid())
        .bind(uuids(branches))
        .bind(before.map(|b| b.as_uuid()))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let ids: Vec<Uuid> = rows
            .iter()
            .map(|r| r.try_get("id").map_err(db))
            .collect::<AppResult<_>>()?;
        let mut lines: HashMap<Uuid, Vec<MovementLine>> = HashMap::new();
        for row in sqlx::query(
            "SELECT e.posting_id, e.location_id, l.code AS location_code, e.batch_id,
                    b.lot_number, b.expires_on, e.bucket::text AS bucket, e.quantity
             FROM inventory_entries e
             JOIN locations l ON l.id = e.location_id
             JOIN batches b ON b.id = e.batch_id
             WHERE e.posting_id = ANY($1) AND e.sku_id = $2
             ORDER BY e.posting_id, e.line_no",
        )
        .bind(&ids)
        .bind(sku.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        {
            let bucket: String = row.try_get("bucket").map_err(db)?;
            lines
                .entry(row.try_get("posting_id").map_err(db)?)
                .or_default()
                .push(MovementLine {
                    location_id: LocationId::from_uuid(row.try_get("location_id").map_err(db)?),
                    location_code: row.try_get("location_code").map_err(db)?,
                    batch_id: BatchId::from_uuid(row.try_get("batch_id").map_err(db)?),
                    lot_number: row.try_get("lot_number").map_err(db)?,
                    expires_on: row.try_get("expires_on").map_err(db)?,
                    bucket: stored(&bucket)?,
                    quantity: row.try_get("quantity").map_err(db)?,
                });
        }
        rows.iter()
            .map(|row| {
                let id: Uuid = row.try_get("id").map_err(db)?;
                let kind: String = row.try_get("kind").map_err(db)?;
                Ok(Movement {
                    posting_id: PostingId::from_uuid(id),
                    branch_id: BranchId::from_uuid(row.try_get("branch_id").map_err(db)?),
                    branch_code: row.try_get("branch_code").map_err(db)?,
                    site_seq: row.try_get("site_seq").map_err(db)?,
                    kind: stored(&kind)?,
                    source_type: row.try_get("source_type").map_err(db)?,
                    source_id: row.try_get("source_id").map_err(db)?,
                    reason: row.try_get("reason").map_err(db)?,
                    reverses: row
                        .try_get::<Option<Uuid>, _>("reverses_posting_id")
                        .map_err(db)?
                        .map(PostingId::from_uuid),
                    posted_by: UserId::from_uuid(row.try_get("posted_by").map_err(db)?),
                    posted_by_name: row.try_get("display_name").map_err(db)?,
                    posted_at: row.try_get("posted_at").map_err(db)?,
                    lines: lines.remove(&id).unwrap_or_default(),
                })
            })
            .collect()
    }
}
