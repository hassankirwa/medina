//! Zones, bins and old location codes (migration `20261226000006_bins_and_zones`).

use std::str::FromStr;

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::bins::{
    Bin, BinFilter, BinSite, BinStore, GenerateOutcome, LocationMatch, ZoneSummary,
};
use medina_application::{AppError, AppResult};
use medina_domain::bins::{GeneratedBin, ZoneType};
use medina_domain::organization::BranchKind;
use medina_domain::shared::ids::{BranchId, LocationId, OrganizationId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

const SELECT: &str =
    "SELECT l.id, l.branch_id, l.code, l.name, l.location_type::text AS location_type,
        l.zone_type, l.hall, l.zone_code, l.aisle, l.bay, l.level, l.position, l.pick_sequence,
        l.max_units, l.single_sku, l.active, l.version,
        EXISTS (SELECT 1 FROM stock_balances s
                WHERE s.organization_id = l.organization_id AND s.location_id = l.id
                  AND s.quantity <> 0) AS has_stock,
        COALESCE((SELECT array_agg(a.alias ORDER BY a.alias) FROM location_code_aliases a
                  WHERE a.organization_id = l.organization_id AND a.location_id = l.id),
                 '{}') AS aliases
     FROM locations l
     WHERE l.organization_id = $1";

/// The zone as printed: `H1-QUAR`, `NBO-PICK`; an old location's own code.
const ZONE_EXPR: &str = "CASE WHEN l.zone_code IS NULL THEN l.code
     ELSE split_part(l.code, '-', 1) || '-' || l.zone_code END";

fn bin(r: &PgRow) -> AppResult<Bin> {
    let zone_type: String = r.try_get("zone_type").map_err(db)?;
    Ok(Bin {
        id: LocationId::from_uuid(r.try_get("id").map_err(db)?),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        code: r.try_get("code").map_err(db)?,
        name: r.try_get("name").map_err(db)?,
        location_type: r.try_get("location_type").map_err(db)?,
        zone_type: ZoneType::from_str(&zone_type)
            .map_err(|_| AppError::internal(format!("unknown zone type {zone_type}")))?,
        hall: r.try_get("hall").map_err(db)?,
        zone_code: r.try_get("zone_code").map_err(db)?,
        aisle: r.try_get("aisle").map_err(db)?,
        bay: r.try_get("bay").map_err(db)?,
        level: r.try_get("level").map_err(db)?,
        position: r.try_get("position").map_err(db)?,
        pick_sequence: r.try_get("pick_sequence").map_err(db)?,
        max_units: r.try_get("max_units").map_err(db)?,
        single_sku: r.try_get("single_sku").map_err(db)?,
        active: r.try_get("active").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
        has_stock: r.try_get("has_stock").map_err(db)?,
        aliases: r.try_get("aliases").map_err(db)?,
    })
}

/// The location a scanned or typed code names: an active location's code first, then an old
/// code mapped to a bin, then a retired location's code.
pub(crate) async fn lookup_in(
    conn: &mut PgConnection,
    organization: OrganizationId,
    code: &str,
) -> AppResult<Option<LocationMatch>> {
    let direct = |active: bool| {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} AND l.code = $2 AND l.active = $3"
        )))
        .bind(organization.as_uuid())
        .bind(code.to_owned())
        .bind(active)
    };
    if let Some(r) = direct(true).fetch_optional(&mut *conn).await.map_err(db)? {
        return Ok(Some(LocationMatch {
            bin: bin(&r)?,
            via_alias: None,
        }));
    }
    let target: Option<Uuid> = sqlx::query_scalar(
        "SELECT location_id FROM location_code_aliases WHERE organization_id = $1 AND alias = $2",
    )
    .bind(organization.as_uuid())
    .bind(code)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    if let Some(id) = target {
        return Ok(
            bin_by_id(&mut *conn, organization, LocationId::from_uuid(id))
                .await?
                .map(|b| LocationMatch {
                    bin: b,
                    via_alias: Some(code.to_owned()),
                }),
        );
    }
    direct(false)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .map(|r| {
            Ok(LocationMatch {
                bin: bin(&r)?,
                via_alias: None,
            })
        })
        .transpose()
}

/// One location by id, with its bin fields.
pub(crate) async fn bin_by_id(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: LocationId,
) -> AppResult<Option<Bin>> {
    sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} AND l.id = $2")))
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(bin)
        .transpose()
}

/// The filter's SQL after `$1` (organization) and `$2` (branch), starting at `$3`.
fn filtered(filter: &BinFilter) -> String {
    let mut sql = format!("{SELECT} AND l.branch_id = $2");
    sql.push_str(&format!(" AND ($3::text IS NULL OR {ZONE_EXPR} = $3)"));
    sql.push_str(" AND ($4::text IS NULL OR l.aisle = $4)");
    sql.push_str(" AND ($5::boolean IS NULL OR l.active = $5)");
    sql.push_str(" AND ($6::text IS NULL OR strpos(l.code, $6) > 0)");
    let _ = filter;
    sql
}

fn upper(v: &Option<String>) -> Option<String> {
    v.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase)
}

impl BinStore for PgDirectory {
    async fn bin_site(
        &self,
        organization: OrganizationId,
        branch: BranchId,
    ) -> AppResult<Option<BinSite>> {
        let row = sqlx::query(
            "SELECT b.id, b.code, b.name, b.kind::text AS kind, c.site_code, c.town, c.gln
             FROM branches b
             LEFT JOIN branch_compliance c ON c.organization_id = b.organization_id AND c.branch_id = b.id
             WHERE b.organization_id = $1 AND b.id = $2",
        )
        .bind(organization.as_uuid())
        .bind(branch.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.map(|r| {
            let kind: String = r.try_get("kind").map_err(db)?;
            Ok(BinSite {
                branch_id: BranchId::from_uuid(r.try_get("id").map_err(db)?),
                branch_code: r.try_get("code").map_err(db)?,
                branch_name: r.try_get("name").map_err(db)?,
                kind: BranchKind::from_str(&kind)
                    .map_err(|_| AppError::internal(format!("unknown branch kind {kind}")))?,
                site_code: r.try_get("site_code").map_err(db)?,
                town: r.try_get("town").map_err(db)?,
                gln: r.try_get("gln").map_err(db)?,
            })
        })
        .transpose()
    }

    async fn generate_bins(
        &self,
        meta: &CommandMeta,
        site: &BinSite,
        bins: &[GeneratedBin],
    ) -> AppResult<GenerateOutcome> {
        const SCOPE: &str = "warehouse.bins.generate";
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(outcome) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(outcome);
        }
        // UUIDv7 in walking order: lists that page by id keep that order.
        let ids: Vec<Uuid> = bins.iter().map(|_| Uuid::now_v7()).collect();
        let codes: Vec<String> = bins.iter().map(|b| b.code.to_string()).collect();
        let names: Vec<String> = bins.iter().map(GeneratedBin::name).collect();
        let types: Vec<&str> = bins.iter().map(|b| b.zone_type.as_str()).collect();
        let halls: Vec<Option<i16>> = bins.iter().map(|b| b.code.hall().map(i16::from)).collect();
        let zones: Vec<&str> = bins.iter().map(|b| b.code.zone.as_str()).collect();
        let aisles: Vec<String> = bins.iter().map(|b| b.code.aisle.to_string()).collect();
        let bays: Vec<i16> = bins.iter().map(|b| i16::from(b.code.bay)).collect();
        let levels: Vec<i16> = bins.iter().map(|b| i16::from(b.code.level)).collect();
        let positions: Vec<String> = bins.iter().map(|b| b.code.position.to_string()).collect();
        let sequences: Vec<i32> = bins.iter().map(|b| b.pick_sequence).collect();
        let maxes: Vec<Option<i32>> = bins.iter().map(|b| b.max_units).collect();
        let singles: Vec<bool> = bins.iter().map(|b| b.single_sku).collect();
        let actives: Vec<bool> = bins.iter().map(|b| b.active).collect();
        let created = sqlx::query(
            "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type,
                 zone_type, hall, zone_code, aisle, bay, level, position, pick_sequence,
                 max_units, single_sku, active)
             SELECT t.id, $1, $2, t.code, t.name, 'bin', t.zone_type, t.hall, t.zone_code,
                 t.aisle, t.bay, t.level, t.position, t.pick_sequence, t.max_units,
                 t.single_sku, t.active
             FROM unnest($3::uuid[], $4::text[], $5::text[], $6::text[], $7::int2[], $8::text[],
                         $9::text[], $10::int2[], $11::int2[], $12::text[], $13::int4[],
                         $14::int4[], $15::bool[], $16::bool[])
                  AS t(id, code, name, zone_type, hall, zone_code, aisle, bay, level, position,
                       pick_sequence, max_units, single_sku, active)
             ON CONFLICT (organization_id, code) DO NOTHING",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(site.branch_id.as_uuid())
        .bind(&ids)
        .bind(&codes)
        .bind(&names)
        .bind(&types)
        .bind(&halls)
        .bind(&zones)
        .bind(&aisles)
        .bind(&bays)
        .bind(&levels)
        .bind(&positions)
        .bind(&sequences)
        .bind(&maxes)
        .bind(&singles)
        .bind(&actives)
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected() as u32;
        let outcome = GenerateOutcome {
            created,
            already_there: bins.len() as u32 - created,
        };
        let zone_list: std::collections::BTreeSet<String> =
            bins.iter().map(|b| b.code.zone_extension()).collect();
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "warehouse.bins.generated",
                object_type: "branch",
                object_id: Some(site.branch_id.as_uuid()),
                reason: None,
                changes: json!({
                    "created": outcome.created,
                    "already_there": outcome.already_there,
                    "zones": zone_list,
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &outcome).await?;
        tx.commit().await.map_err(db)?;
        Ok(outcome)
    }

    async fn zones(
        &self,
        organization: OrganizationId,
        branch: BranchId,
    ) -> AppResult<Vec<ZoneSummary>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ZONE_EXPR} AS zone, l.zone_type, l.hall, l.zone_code,
                    count(*) AS bins,
                    count(*) FILTER (WHERE l.active) AS active,
                    count(*) FILTER (WHERE EXISTS (
                        SELECT 1 FROM stock_balances s
                        WHERE s.organization_id = l.organization_id AND s.location_id = l.id
                          AND s.quantity <> 0)) AS with_stock
             FROM locations l
             WHERE l.organization_id = $1 AND l.branch_id = $2
             GROUP BY 1, 2, 3, 4
             ORDER BY l.hall NULLS LAST, 1"
        )))
        .bind(organization.as_uuid())
        .bind(branch.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let zone_type: String = r.try_get("zone_type").map_err(db)?;
                Ok(ZoneSummary {
                    zone: r.try_get("zone").map_err(db)?,
                    zone_type: ZoneType::from_str(&zone_type).map_err(|_| {
                        AppError::internal(format!("unknown zone type {zone_type}"))
                    })?,
                    hall: r.try_get("hall").map_err(db)?,
                    zone_code: r.try_get("zone_code").map_err(db)?,
                    bins: r.try_get("bins").map_err(db)?,
                    active: r.try_get("active").map_err(db)?,
                    with_stock: r.try_get("with_stock").map_err(db)?,
                })
            })
            .collect()
    }

    async fn bins(
        &self,
        organization: OrganizationId,
        branch: BranchId,
        filter: &BinFilter,
        page: Page,
    ) -> AppResult<Paged<Bin>> {
        let sql = format!(
            "{} AND ($7::uuid IS NULL OR l.id > $7) ORDER BY l.id LIMIT $8",
            filtered(filter)
        );
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(organization.as_uuid())
            .bind(branch.as_uuid())
            .bind(upper(&filter.zone))
            .bind(upper(&filter.aisle))
            .bind(filter.active)
            .bind(upper(&filter.code))
            .bind(page.after)
            .bind(i64::from(page.limit) + 1)
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        let mut items = rows.iter().map(bin).collect::<AppResult<Vec<_>>>()?;
        let next_cursor = if items.len() > page.limit as usize {
            items.truncate(page.limit as usize);
            items.last().map(|b| b.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn bins_for_labels(
        &self,
        organization: OrganizationId,
        branch: BranchId,
        filter: &BinFilter,
        limit: u32,
    ) -> AppResult<Vec<Bin>> {
        let sql = format!("{} ORDER BY l.code LIMIT $7", filtered(filter));
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(organization.as_uuid())
            .bind(branch.as_uuid())
            .bind(upper(&filter.zone))
            .bind(upper(&filter.aisle))
            .bind(filter.active)
            .bind(upper(&filter.code))
            .bind(i64::from(limit))
            .fetch_all(&self.pool)
            .await
            .map_err(db)?
            .iter()
            .map(bin)
            .collect()
    }

    async fn get_bin(
        &self,
        organization: OrganizationId,
        id: LocationId,
    ) -> AppResult<Option<Bin>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        bin_by_id(&mut conn, organization, id).await
    }

    async fn set_bin_active(
        &self,
        meta: &CommandMeta,
        id: LocationId,
        active: bool,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<Bin> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let org = meta.organization_id;
        let row = sqlx::query(
            "SELECT version, active FROM locations
             WHERE organization_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("location"))?;
        let version: i32 = row.try_get("version").map_err(db)?;
        let was: bool = row.try_get("active").map_err(db)?;
        check_version(version, expected_version)?;
        if was == active {
            return Err(AppError::field(
                "active",
                if active {
                    "the location is already open"
                } else {
                    "the location is already retired"
                },
            ));
        }
        if !active {
            // Postings hold the location FOR SHARE (inventory.rs), so with this row
            // locked FOR UPDATE no posting lands between this check and the update.
            let stock: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM stock_balances
                                WHERE organization_id = $1 AND location_id = $2 AND quantity <> 0)",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            if stock {
                return Err(AppError::Precondition {
                    code: "BIN_HAS_STOCK",
                    message: "the location still holds stock: move it out first".into(),
                });
            }
        }
        sqlx::query(
            "UPDATE locations SET active = $3, version = version + 1, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(active)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: if active {
                    "warehouse.bin.reopened"
                } else {
                    "warehouse.bin.retired"
                },
                object_type: "location",
                object_id: Some(id.as_uuid()),
                reason: Some(reason),
                changes: json!({"active": {"old": was, "new": active}}),
            },
        )
        .await?;
        let out = bin_by_id(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("location"))?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn add_alias(
        &self,
        meta: &CommandMeta,
        alias: &str,
        location: LocationId,
        reason: &str,
    ) -> AppResult<Bin> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let org = meta.organization_id;
        sqlx::query(
            "INSERT INTO location_code_aliases (organization_id, alias, location_id, reason, created_by)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(org.as_uuid())
        .bind(alias)
        .bind(location.as_uuid())
        .bind(reason)
        .bind(meta.actor.user_id().map(|u| u.as_uuid()))
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
                code: "DUPLICATE_ALIAS",
                message: format!("{alias} already leads to a location"),
            },
            Some((_, n)) if n == "location_code_aliases_not_live" => AppError::Precondition {
                code: "ALIAS_IS_LIVE",
                message: format!(
                    "{alias} is an open location's code: retire that location first"
                ),
            },
            _ => db(e),
        })?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "warehouse.location_alias.added",
                object_type: "location",
                object_id: Some(location.as_uuid()),
                reason: Some(reason),
                changes: json!({"alias": alias}),
            },
        )
        .await?;
        let out = bin_by_id(&mut tx, org, location)
            .await?
            .ok_or(AppError::NotFound("location"))?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn lookup_code(
        &self,
        organization: OrganizationId,
        code: &str,
    ) -> AppResult<Option<LocationMatch>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        lookup_in(&mut conn, organization, code).await
    }

    async fn record_print(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        what: &str,
        count: usize,
    ) -> AppResult<()> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "warehouse.labels.printed",
                object_type: "branch",
                object_id: Some(branch.as_uuid()),
                reason: None,
                changes: json!({"what": what, "count": count}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }
}
