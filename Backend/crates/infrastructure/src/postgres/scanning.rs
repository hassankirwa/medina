//! Products' warehouse facts, pack levels, the gaps report and the scan log (migration
//! `20261226000008_products_and_scanning`).

use std::str::FromStr;

use medina_application::context::CommandMeta;
use medina_application::inventory::validate;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_application::ports::scanning::{
    GapReport, GapRow, HandlingValues, Lookalike, PackLevel, PackLevelValues, ProductHandling,
    Refusal, ScanFacts, ScanRequest, ScanResult, ScanStore, ScannedBatch, ScannedLocation,
    ScannedSku, SkuPackLevels,
};
use medina_application::scanning::refusal;
use medina_application::{AppError, AppResult};
use medina_domain::bins::ZoneType;
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{PostingKind, StockBucket};
use medina_domain::scanning::{ScanAction, ScanEntry, ScannedCode, classify, pack_fields};
use medina_domain::shared::ids::{
    BatchId, BranchId, LocationId, OrganizationId, PostingId, ProductId, SkuId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::bins::lookup_in;
use super::inventory::{commit_ledger, post_in};
use super::support::{
    AuditEntry, Claim, FOREIGN_KEY_VIOLATION, UNIQUE_VIOLATION, audit_meta, check_version, claim,
    complete, constraint, db,
};

/// The posting source of a scanned move: each scan is its own document.
pub const SCAN_SOURCE: &str = "scan_event";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("a scan is made by a signed-in person".into()))
}

// ---------------------------------------------------------------------------------------
// Handling
// ---------------------------------------------------------------------------------------

async fn load_handling(
    conn: &mut PgConnection,
    org: OrganizationId,
    product: ProductId,
) -> AppResult<Option<ProductHandling>> {
    let Some(r) = sqlx::query(
        "SELECT p.id, h.is_controlled, h.storage_min_tenths_c, h.storage_max_tenths_c,
                h.lookalike_group, h.lookalike_key, COALESCE(h.slow_mover, false) AS slow_mover,
                COALESCE(pp.cold_chain, false) AS cold_chain,
                COALESCE(h.version, 0) AS version, h.updated_at
         FROM products p
         LEFT JOIN product_handling h
                ON h.organization_id = p.organization_id AND h.product_id = p.id
         LEFT JOIN product_profiles pp
                ON pp.organization_id = p.organization_id AND pp.product_id = p.id
         WHERE p.organization_id = $1 AND p.id = $2",
    )
    .bind(org.as_uuid())
    .bind(product.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let key: Option<String> = r.try_get("lookalike_key").map_err(db)?;
    let lookalikes = match key {
        None => Vec::new(),
        Some(key) => sqlx::query(
            "SELECT p.id, COALESCE(p.name, p.display_label) AS name
             FROM product_handling h
             JOIN products p ON p.organization_id = h.organization_id AND p.id = h.product_id
             WHERE h.organization_id = $1 AND h.lookalike_key = $2 AND h.product_id <> $3
             ORDER BY 2 LIMIT 50",
        )
        .bind(org.as_uuid())
        .bind(key)
        .bind(product.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(|l| {
            Ok(Lookalike {
                product_id: ProductId::from_uuid(l.try_get("id").map_err(db)?),
                name: l.try_get("name").map_err(db)?,
            })
        })
        .collect::<AppResult<_>>()?,
    };
    Ok(Some(ProductHandling {
        product_id: product,
        is_controlled: r.try_get("is_controlled").map_err(db)?,
        storage_min_tenths_c: r.try_get("storage_min_tenths_c").map_err(db)?,
        storage_max_tenths_c: r.try_get("storage_max_tenths_c").map_err(db)?,
        lookalike_group: r.try_get("lookalike_group").map_err(db)?,
        slow_mover: r.try_get("slow_mover").map_err(db)?,
        cold_chain: r.try_get("cold_chain").map_err(db)?,
        lookalikes,
        version: r.try_get("version").map_err(db)?,
        updated_at: r.try_get("updated_at").map_err(db)?,
    }))
}

fn handling_audit(h: &ProductHandling) -> serde_json::Value {
    json!({
        "is_controlled": h.is_controlled,
        "storage_min_tenths_c": h.storage_min_tenths_c,
        "storage_max_tenths_c": h.storage_max_tenths_c,
        "lookalike_group": h.lookalike_group,
        "slow_mover": h.slow_mover,
        "version": h.version,
    })
}

// ---------------------------------------------------------------------------------------
// Pack levels
// ---------------------------------------------------------------------------------------

async fn load_pack_levels(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
) -> AppResult<Option<SkuPackLevels>> {
    let Some(head) = sqlx::query(
        "SELECT s.base_unit, l.pack_unit_code, l.case_unit_code, l.pallet_unit_code,
                COALESCE(l.version, 0) AS version
         FROM skus s
         LEFT JOIN sku_pack_levels l ON l.organization_id = s.organization_id AND l.sku_id = s.id
         WHERE s.organization_id = $1 AND s.id = $2",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let base: String = head.try_get("base_unit").map_err(db)?;
    // Base units in one of each approved unit; the base unit is 1.
    let mut units: Vec<(String, i64)> = sqlx::query(
        "SELECT unit_code, numerator::bigint AS n FROM sku_uoms
         WHERE organization_id = $1 AND sku_id = $2 AND status = 'approved'
         ORDER BY numerator, unit_code",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok((
            r.try_get("unit_code").map_err(db)?,
            r.try_get("n").map_err(db)?,
        ))
    })
    .collect::<AppResult<_>>()?;
    if !units.iter().any(|(u, _)| *u == base) {
        units.insert(0, (base, 1));
    }
    let gtins: Vec<(String, String)> = sqlx::query(
        "SELECT unit_code, lookup_key FROM barcodes
         WHERE organization_id = $1 AND sku_id = $2 AND status = 'approved'
           AND symbology <> 'internal'
         ORDER BY unit_code, lookup_key",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok((
            r.try_get("unit_code").map_err(db)?,
            r.try_get("lookup_key").map_err(db)?,
        ))
    })
    .collect::<AppResult<_>>()?;
    let pack_unit: Option<String> = head.try_get("pack_unit_code").map_err(db)?;
    let base_of = |u: &str| units.iter().find(|(c, _)| c == u).map(|(_, n)| *n);
    let pack_base = pack_unit.as_deref().and_then(base_of);
    let level = |unit: Option<String>| {
        unit.map(|u| {
            let packs = match (base_of(&u), pack_base) {
                (Some(n), Some(p)) if p > 0 && n % p == 0 => Some(n / p),
                _ => None,
            };
            let gtin = gtins.iter().find(|(c, _)| *c == u).map(|(_, g)| g.clone());
            PackLevel {
                unit_code: u,
                packs,
                gtin,
            }
        })
    };
    Ok(Some(SkuPackLevels {
        sku_id: sku,
        pack: level(pack_unit.clone()),
        case: level(head.try_get("case_unit_code").map_err(db)?),
        pallet: level(head.try_get("pallet_unit_code").map_err(db)?),
        units: units.iter().map(|(u, _)| u.clone()).collect(),
        version: head.try_get("version").map_err(db)?,
    }))
}

// ---------------------------------------------------------------------------------------
// Scans
// ---------------------------------------------------------------------------------------

const SCAN_SELECT: &str = "SELECT e.id, e.branch_id, e.action, e.entry, e.code_kind, e.result,
        e.refusal_code, e.refusal_message, e.gtin, e.lot, e.expiry_printed, e.expires_on,
        e.serial, e.sscc, e.unit_code, e.posting_id, e.event_time,
        e.sku_id, s.product_id, s.display_label AS sku_label, s.stock_code,
        h.is_controlled, COALESCE(pp.cold_chain, false) AS cold_chain, h.lookalike_group,
        e.batch_id, b.lot_number, b.expires_on AS batch_expires_on,
        CASE WHEN b.id IS NULL THEN NULL ELSE batch_expired(b.id, e.branch_id) END AS batch_expired,
        e.location_id, l.code AS location_code, l.branch_id AS location_branch_id,
        l.zone_type AS location_zone_type, l.active AS location_active,
        CASE WHEN l.id IS NULL OR l.code = upper(btrim(e.raw)) THEN NULL
             ELSE upper(btrim(e.raw)) END AS via_alias
     FROM scan_events e
     LEFT JOIN skus s ON s.organization_id = e.organization_id AND s.id = e.sku_id
     LEFT JOIN product_handling h
            ON h.organization_id = e.organization_id AND h.product_id = s.product_id
     LEFT JOIN product_profiles pp
            ON pp.organization_id = e.organization_id AND pp.product_id = s.product_id
     LEFT JOIN batches b ON b.organization_id = e.organization_id AND b.id = e.batch_id
     LEFT JOIN locations l ON l.organization_id = e.organization_id AND l.id = e.location_id
     WHERE e.organization_id = $1";

fn scan_row(r: &PgRow) -> AppResult<ScanResult> {
    let text = |c: &str| -> AppResult<String> { r.try_get(c).map_err(db) };
    let action = ScanAction::from_str(&text("action")?).map_err(AppError::internal)?;
    let entry = ScanEntry::from_str(&text("entry")?).map_err(AppError::internal)?;
    let refusal_code: Option<String> = r.try_get("refusal_code").map_err(db)?;
    let refusal_message: Option<String> = r.try_get("refusal_message").map_err(db)?;
    let sku_id: Option<Uuid> = r.try_get("sku_id").map_err(db)?;
    let sku = match sku_id {
        None => None,
        Some(id) => Some(ScannedSku {
            sku_id: SkuId::from_uuid(id),
            product_id: ProductId::from_uuid(r.try_get("product_id").map_err(db)?),
            label: text("sku_label")?,
            stock_code: r.try_get("stock_code").map_err(db)?,
            unit_code: r
                .try_get::<Option<String>, _>("unit_code")
                .map_err(db)?
                .unwrap_or_default(),
            is_controlled: r.try_get("is_controlled").map_err(db)?,
            cold_chain: r.try_get("cold_chain").map_err(db)?,
            lookalike_group: r.try_get("lookalike_group").map_err(db)?,
        }),
    };
    let batch_id: Option<Uuid> = r.try_get("batch_id").map_err(db)?;
    let batch = match batch_id {
        None => None,
        Some(id) => Some(ScannedBatch {
            batch_id: BatchId::from_uuid(id),
            lot_number: text("lot_number")?,
            expires_on: r.try_get("batch_expires_on").map_err(db)?,
            expired: r
                .try_get::<Option<bool>, _>("batch_expired")
                .map_err(db)?
                .unwrap_or(true),
        }),
    };
    let location_id: Option<Uuid> = r.try_get("location_id").map_err(db)?;
    let location = match location_id {
        None => None,
        Some(id) => {
            let zone: String = text("location_zone_type")?;
            Some(ScannedLocation {
                location_id: LocationId::from_uuid(id),
                branch_id: BranchId::from_uuid(r.try_get("location_branch_id").map_err(db)?),
                code: text("location_code")?,
                zone_type: ZoneType::from_str(&zone)
                    .map_err(|_| AppError::internal(format!("unknown zone type {zone}")))?,
                active: r.try_get("location_active").map_err(db)?,
                via_alias: r.try_get("via_alias").map_err(db)?,
            })
        }
    };
    Ok(ScanResult {
        id: r.try_get("id").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        action,
        entry,
        code_kind: text("code_kind")?,
        accepted: text("result")? == "accepted",
        refusal: refusal_code
            .zip(refusal_message)
            .map(|(code, message)| Refusal { code, message }),
        gtin: r.try_get("gtin").map_err(db)?,
        lot: r.try_get("lot").map_err(db)?,
        expiry_printed: r.try_get("expiry_printed").map_err(db)?,
        expires_on: r.try_get("expires_on").map_err(db)?,
        serial: r.try_get("serial").map_err(db)?,
        sscc: r.try_get("sscc").map_err(db)?,
        sku,
        batch,
        location,
        posting_id: r
            .try_get::<Option<Uuid>, _>("posting_id")
            .map_err(db)?
            .map(PostingId::from_uuid),
        event_time: r.try_get("event_time").map_err(db)?,
    })
}

/// The site as a scan needs it: today there, its UTC offset now, its GLN and whether scanned
/// moves are switched on.
pub(crate) struct ScanSite {
    pub(crate) today: Date,
    pub(crate) offset: String,
    pub(crate) gln: Option<String>,
    scanning: bool,
}

pub(crate) async fn scan_site(
    conn: &mut PgConnection,
    org: OrganizationId,
    branch: BranchId,
) -> AppResult<ScanSite> {
    let r = sqlx::query(
        "SELECT (now() AT TIME ZONE b.timezone)::date AS today,
                EXTRACT(EPOCH FROM (now() AT TIME ZONE b.timezone) - (now() AT TIME ZONE 'UTC'))::int
                    AS offset_seconds,
                c.gln,
                COALESCE((SELECT f.enabled FROM site_feature_flags f
                          WHERE f.organization_id = b.organization_id AND f.branch_id = b.id
                            AND f.flag = 'scanning'), false) AS scanning
         FROM branches b
         LEFT JOIN branch_compliance c ON c.branch_id = b.id
         WHERE b.organization_id = $1 AND b.id = $2",
    )
    .bind(org.as_uuid())
    .bind(branch.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("branch"))?;
    let seconds: i32 = r.try_get("offset_seconds").map_err(db)?;
    let sign = if seconds < 0 { '-' } else { '+' };
    let abs = seconds.unsigned_abs();
    Ok(ScanSite {
        today: r.try_get("today").map_err(db)?,
        offset: format!("{sign}{:02}:{:02}", abs / 3600, (abs % 3600) / 60),
        gln: r.try_get("gln").map_err(db)?,
        scanning: r.try_get("scanning").map_err(db)?,
    })
}

/// The approved barcode with this lookup key: its SKU and the unit it is printed on.
pub(crate) async fn barcode_sku(
    conn: &mut PgConnection,
    org: OrganizationId,
    code: &str,
) -> AppResult<Option<(SkuId, String)>> {
    sqlx::query(
        "SELECT b.sku_id, b.unit_code FROM barcodes b
         WHERE b.organization_id = $1 AND b.lookup_key = barcode_key($2)
           AND b.status = 'approved'",
    )
    .bind(org.as_uuid())
    .bind(code)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .map(|r| {
        Ok((
            SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
            r.try_get("unit_code").map_err(db)?,
        ))
    })
    .transpose()
}

struct FoundBatch {
    id: BatchId,
    expires_on: Date,
    month_precision: bool,
    expired: bool,
}

async fn find_batch(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
    lot: &str,
    site: BranchId,
) -> AppResult<Option<FoundBatch>> {
    sqlx::query(
        "SELECT id, expires_on, expiry_precision::text = 'month' AS month_precision,
                batch_expired(id, $4) AS expired
         FROM batches
         WHERE organization_id = $1 AND sku_id = $2 AND lot_key = batch_lot_key($3)",
    )
    .bind(org.as_uuid())
    .bind(sku.as_uuid())
    .bind(lot)
    .bind(site.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .map(|r| {
        Ok(FoundBatch {
            id: BatchId::from_uuid(r.try_get("id").map_err(db)?),
            expires_on: r.try_get("expires_on").map_err(db)?,
            month_precision: r.try_get("month_precision").map_err(db)?,
            expired: r
                .try_get::<Option<bool>, _>("expired")
                .map_err(db)?
                .unwrap_or(true),
        })
    })
    .transpose()
}

/// Locations of `site` among `ids`.
async fn site_locations(
    conn: &mut PgConnection,
    org: OrganizationId,
    site: BranchId,
    ids: &[Uuid],
) -> AppResult<Vec<Uuid>> {
    sqlx::query_scalar(
        "SELECT id FROM locations WHERE organization_id = $1 AND branch_id = $2 AND id = ANY($3)",
    )
    .bind(org.as_uuid())
    .bind(site.as_uuid())
    .bind(ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)
}

/// EPCIS disposition (CBV) of stock in each status.
fn disposition(bucket: StockBucket) -> &'static str {
    match bucket {
        StockBucket::Available => "sellable_accessible",
        StockBucket::Quarantine => "non_sellable_other",
        StockBucket::Damaged => "damaged",
        StockBucket::Expired => "expired",
        StockBucket::Returned => "returned",
        StockBucket::Recalled => "recalled",
        StockBucket::OnHold | StockBucket::Rejected | StockBucket::SuspectedFake => {
            "non_sellable_other"
        }
    }
}

async fn load_scan(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<ScanResult> {
    let r = sqlx::query(sqlx::AssertSqlSafe(format!("{SCAN_SELECT} AND e.id = $2")))
        .bind(org.as_uuid())
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    scan_row(&r)
}

impl ScanStore for PgDirectory {
    async fn handling(
        &self,
        organization: OrganizationId,
        product: ProductId,
    ) -> AppResult<Option<ProductHandling>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_handling(&mut conn, organization, product).await
    }

    async fn write_handling(
        &self,
        meta: &CommandMeta,
        product: ProductId,
        expected_version: i32,
        values: &HandlingValues,
    ) -> AppResult<ProductHandling> {
        const SCOPE: &str = "products.handling.write";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        // Serializes the first write (no row to lock yet).
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("product_handling:{org}:{product}"))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let before = load_handling(&mut tx, org, product)
            .await?
            .ok_or(AppError::NotFound("product"))?;
        check_version(before.version, expected_version)?;
        sqlx::query(
            "INSERT INTO product_handling (organization_id, product_id, is_controlled,
                 storage_min_tenths_c, storage_max_tenths_c, lookalike_group, slow_mover,
                 version, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, $8)
             ON CONFLICT (organization_id, product_id) DO UPDATE SET
                 is_controlled = EXCLUDED.is_controlled,
                 storage_min_tenths_c = EXCLUDED.storage_min_tenths_c,
                 storage_max_tenths_c = EXCLUDED.storage_max_tenths_c,
                 lookalike_group = EXCLUDED.lookalike_group,
                 slow_mover = EXCLUDED.slow_mover,
                 version = product_handling.version + 1,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(org.as_uuid())
        .bind(product.as_uuid())
        .bind(values.is_controlled)
        .bind(values.storage_min_tenths_c)
        .bind(values.storage_max_tenths_c)
        .bind(values.lookalike_group.as_deref())
        .bind(values.slow_mover)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = load_handling(&mut tx, org, product)
            .await?
            .ok_or_else(|| AppError::internal("a product vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "products.handling.updated",
                object_type: "product",
                object_id: Some(product.as_uuid()),
                reason: None,
                changes: json!({"before": handling_audit(&before), "after": handling_audit(&after)}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn pack_levels(
        &self,
        organization: OrganizationId,
        sku: SkuId,
    ) -> AppResult<Option<SkuPackLevels>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_pack_levels(&mut conn, organization, sku).await
    }

    async fn write_pack_levels(
        &self,
        meta: &CommandMeta,
        sku: SkuId,
        expected_version: i32,
        values: &PackLevelValues,
    ) -> AppResult<SkuPackLevels> {
        const SCOPE: &str = "skus.pack_levels.write";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(format!("sku_pack_levels:{org}:{sku}"))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let before = load_pack_levels(&mut tx, org, sku)
            .await?
            .ok_or(AppError::NotFound("sku"))?;
        check_version(before.version, expected_version)?;
        for (field, unit) in [
            ("pack_unit", Some(&values.pack_unit)),
            ("case_unit", values.case_unit.as_ref()),
            ("pallet_unit", values.pallet_unit.as_ref()),
        ] {
            if let Some(u) = unit
                && !before.units.contains(u)
            {
                return Err(AppError::field(
                    field,
                    "is not one of the SKU's approved units",
                ));
            }
        }
        sqlx::query(
            "INSERT INTO sku_pack_levels (organization_id, sku_id, pack_unit_code, case_unit_code,
                 pallet_unit_code, version, updated_by)
             VALUES ($1, $2, $3, $4, $5, 1, $6)
             ON CONFLICT (organization_id, sku_id) DO UPDATE SET
                 pack_unit_code = EXCLUDED.pack_unit_code,
                 case_unit_code = EXCLUDED.case_unit_code,
                 pallet_unit_code = EXCLUDED.pallet_unit_code,
                 version = sku_pack_levels.version + 1,
                 updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(org.as_uuid())
        .bind(sku.as_uuid())
        .bind(&values.pack_unit)
        .bind(values.case_unit.as_deref())
        .bind(values.pallet_unit.as_deref())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, _)) if c == FOREIGN_KEY_VIOLATION => {
                AppError::field("pack_unit", "is not a unit Medina knows")
            }
            _ => db(e),
        })?;
        let after = load_pack_levels(&mut tx, org, sku)
            .await?
            .ok_or_else(|| AppError::internal("a SKU vanished"))?;
        let units = |l: &SkuPackLevels| {
            json!({
                "pack": l.pack.as_ref().map(|p| &p.unit_code),
                "case": l.case.as_ref().map(|p| &p.unit_code),
                "pallet": l.pallet.as_ref().map(|p| &p.unit_code),
                "version": l.version,
            })
        };
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "skus.pack_levels.updated",
                object_type: "sku",
                object_id: Some(sku.as_uuid()),
                reason: None,
                changes: json!({"before": units(&before), "after": units(&after)}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn gaps(
        &self,
        organization: OrganizationId,
        missing: Option<&str>,
    ) -> AppResult<GapReport> {
        let rows = sqlx::query(
            "WITH sku AS (
                 SELECT s.id AS sku_id, s.product_id, s.display_label AS sku_label, s.stock_code,
                        COALESCE(p.name, p.display_label) AS product_name,
                        l.pack_unit_code, l.case_unit_code,
                        h.is_controlled, h.storage_min_tenths_c,
                        COALESCE(pp.cold_chain, false) AS cold_chain,
                        h.product_id IS NOT NULL AS has_handling
                 FROM skus s
                 JOIN products p ON p.organization_id = s.organization_id AND p.id = s.product_id
                 LEFT JOIN sku_pack_levels l
                        ON l.organization_id = s.organization_id AND l.sku_id = s.id
                 LEFT JOIN product_handling h
                        ON h.organization_id = s.organization_id AND h.product_id = s.product_id
                 LEFT JOIN product_profiles pp
                        ON pp.organization_id = s.organization_id AND pp.product_id = s.product_id
                 WHERE s.organization_id = $1 AND s.status = 'approved'
             ), checked AS (
                 SELECT sku.*, array_remove(ARRAY[
                     CASE WHEN pack_unit_code IS NULL THEN 'pack_level' END,
                     CASE WHEN NOT EXISTS (
                         SELECT 1 FROM barcodes b
                         WHERE b.organization_id = $1 AND b.sku_id = sku.sku_id
                           AND b.status = 'approved' AND b.symbology <> 'internal'
                           AND (sku.pack_unit_code IS NULL OR b.unit_code = sku.pack_unit_code))
                          THEN 'pack_gtin' END,
                     CASE WHEN case_unit_code IS NULL THEN 'case_size' END,
                     CASE WHEN is_controlled IS NULL THEN 'controlled_flag' END,
                     CASE WHEN cold_chain AND storage_min_tenths_c IS NULL
                          THEN 'temperature_limits' END
                 ], NULL) AS missing
                 FROM sku
             )
             SELECT sku_id, product_id, sku_label, stock_code, product_name, missing,
                    count(*) OVER () AS skus,
                    count(*) FILTER (WHERE cardinality(missing) = 0) OVER () AS complete
             FROM checked
             ORDER BY product_name, sku_label",
        )
        .bind(organization.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut report = GapReport {
            skus: 0,
            complete: 0,
            rows: Vec::new(),
        };
        for r in &rows {
            report.skus = r.try_get("skus").map_err(db)?;
            report.complete = r.try_get("complete").map_err(db)?;
            let gaps: Vec<String> = r.try_get("missing").map_err(db)?;
            if gaps.is_empty() || missing.is_some_and(|m| !gaps.iter().any(|g| g == m)) {
                continue;
            }
            report.rows.push(GapRow {
                product_id: ProductId::from_uuid(r.try_get("product_id").map_err(db)?),
                product_name: r.try_get("product_name").map_err(db)?,
                sku_id: SkuId::from_uuid(r.try_get("sku_id").map_err(db)?),
                sku_label: r.try_get("sku_label").map_err(db)?,
                stock_code: r.try_get("stock_code").map_err(db)?,
                missing: gaps,
            });
        }
        Ok(report)
    }

    async fn scan(&self, meta: &CommandMeta, request: &ScanRequest) -> AppResult<ScanResult> {
        const SCOPE: &str = "warehouse.scan";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let key = meta
            .idempotency
            .as_ref()
            .ok_or_else(|| AppError::internal("a scan carries an idempotency key"))?
            .key
            .clone();
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let site = scan_site(&mut tx, org, request.branch).await?;
        let code = classify(&request.raw);
        let fields = pack_fields(&code, site.today.year());

        // What the code names.
        let mut code_kind = code.kind();
        let mut sku: Option<(SkuId, String)> = None;
        let mut location: Option<(LocationId, BranchId)> = None;
        match &code {
            ScannedCode::Gs1(_) | ScannedCode::Gtin(_) => {
                if let Some(gtin) = &fields.gtin {
                    sku = barcode_sku(&mut tx, org, gtin).await?;
                }
            }
            ScannedCode::Other(text) => {
                let upper = text.to_ascii_uppercase();
                if let Some(found) = lookup_in(&mut tx, org, &upper).await? {
                    code_kind = "location";
                    location = Some((found.bin.id, found.bin.branch_id));
                } else if let Some(found) = barcode_sku(&mut tx, org, text).await? {
                    code_kind = "barcode";
                    sku = Some(found);
                } else {
                    code_kind = "unknown";
                }
            }
        }
        let batch = match (&sku, &fields.lot) {
            (Some((id, _)), Some(lot)) => {
                find_batch(&mut tx, org, *id, lot, request.branch).await?
            }
            _ => None,
        };
        let scanned_expiry = fields.expiry.as_ref().map(|(_, d)| *d);
        let expiry_mismatch = match (&batch, scanned_expiry) {
            (Some(b), Some(d)) if b.month_precision => {
                (b.expires_on.year(), b.expires_on.month()) != (d.year(), d.month())
            }
            (Some(b), Some(d)) => b.expires_on != d,
            _ => false,
        };
        let expired = batch.as_ref().is_some_and(|b| b.expired)
            || scanned_expiry.is_some_and(|d| d <= site.today);
        let facts = ScanFacts {
            code_kind,
            has_gtin: fields.gtin.is_some(),
            sku_found: sku.is_some(),
            has_lot: fields.lot.is_some(),
            batch_found: batch.is_some(),
            sscc_only: fields.sscc.is_some() && fields.gtin.is_none(),
            expired,
            expiry_mismatch,
            scanning_enabled: site.scanning,
            other_site: location.is_some_and(|(_, b)| b != request.branch),
        };
        let refused = refusal(request.action, &facts);
        let id = Uuid::now_v7();

        // An accepted move posts the bin move, in this transaction.
        let mut posting_id = None;
        if request.action == ScanAction::Move && refused.is_none() {
            let (Some((sku_id, unit)), Some(b), Some(from), Some(to), Some(quantity)) = (
                sku.as_ref(),
                batch.as_ref(),
                request.from_location,
                request.to_location,
                request.quantity,
            ) else {
                return Err(AppError::internal("an accepted move lacks its parts"));
            };
            let ids = [from.as_uuid(), to.as_uuid()];
            let found = site_locations(&mut tx, org, request.branch, &ids).await?;
            if !found.contains(&from.as_uuid()) {
                return Err(AppError::field(
                    "from_location_id",
                    "is not a location of this site",
                ));
            }
            if !found.contains(&to.as_uuid()) {
                return Err(AppError::field(
                    "to_location_id",
                    "is not a location of this site",
                ));
            }
            let unit = UnitCode::parse("unit", unit).map_err(AppError::internal)?;
            let line = |location_id: LocationId, quantity: i64| PostingLine {
                location_id,
                sku_id: *sku_id,
                batch: BatchRef::Id(b.id),
                bucket: request.bucket,
                quantity,
                unit: unit.clone(),
            };
            let posting = NewPosting {
                site: request.branch,
                kind: PostingKind::BinMove,
                source: PostingSource {
                    kind: SCAN_SOURCE.into(),
                    id,
                },
                reason: None,
                lines: vec![line(from, -quantity), line(to, quantity)],
            };
            validate(&posting)?;
            let posted = post_in(&mut tx, meta, user, &posting).await?;
            posting_id = Some(posted.id);
        }

        let moved = posting_id.is_some();
        sqlx::query(
            "INSERT INTO scan_events (id, organization_id, branch_id, user_id, device, raw, entry,
                 action, code_kind, result, refusal_code, refusal_message, gtin, lot,
                 expiry_printed, expires_on, serial, sscc, sku_id, unit_code, batch_id,
                 location_id, from_location_id, to_location_id, quantity, posting_id,
                 event_offset, site_gln, business_step, disposition, idempotency_key)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                     $18, $19, $20, $21, $22, $23, $24, $25, $26, $27, $28, $29, $30, $31)",
        )
        .bind(id)
        .bind(org.as_uuid())
        .bind(request.branch.as_uuid())
        .bind(user.as_uuid())
        .bind(request.device.as_deref())
        .bind(&request.raw)
        .bind(request.entry.as_str())
        .bind(request.action.as_str())
        .bind(code_kind)
        .bind(if refused.is_none() {
            "accepted"
        } else {
            "refused"
        })
        .bind(refused.as_ref().map(|r| r.code.as_str()))
        .bind(refused.as_ref().map(|r| r.message.as_str()))
        .bind(fields.gtin.as_deref())
        .bind(fields.lot.as_deref())
        .bind(fields.expiry.as_ref().map(|(p, _)| p.as_str()))
        .bind(scanned_expiry)
        .bind(fields.serial.as_deref())
        .bind(fields.sscc.as_deref())
        .bind(sku.as_ref().map(|(s, _)| s.as_uuid()))
        .bind(sku.as_ref().map(|(_, u)| u.as_str()))
        .bind(batch.as_ref().map(|b| b.id.as_uuid()))
        .bind(location.map(|(l, _)| l.as_uuid()))
        .bind(request.from_location.filter(|_| moved).map(|l| l.as_uuid()))
        .bind(request.to_location.filter(|_| moved).map(|l| l.as_uuid()))
        .bind(request.quantity.filter(|_| moved))
        .bind(posting_id.map(|p: PostingId| p.as_uuid()))
        .bind(&site.offset)
        .bind(site.gln.as_deref())
        .bind(moved.then_some("storing"))
        .bind(moved.then(|| disposition(request.bucket)))
        .bind(&key)
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
                code: "SCAN_KEY_USED",
                message: "this idempotency key was already used for another scan".into(),
            },
            _ => db(e),
        })?;
        let result = load_scan(&mut tx, org, id).await?;
        complete(&mut tx, meta, SCOPE, &result).await?;
        if moved {
            commit_ledger(tx).await?;
        } else {
            tx.commit().await.map_err(db)?;
        }
        Ok(result)
    }

    async fn recent_scans(
        &self,
        organization: OrganizationId,
        branch: BranchId,
        limit: i64,
    ) -> AppResult<Vec<ScanResult>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SCAN_SELECT} AND e.branch_id = $2 ORDER BY e.event_time DESC, e.id DESC LIMIT $3"
        )))
        .bind(organization.as_uuid())
        .bind(branch.as_uuid())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter().map(scan_row).collect()
    }
}
