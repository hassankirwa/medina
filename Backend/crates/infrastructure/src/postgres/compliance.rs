//! Compliance and codes store (warehouse plan section 9): settings with append-only history,
//! site details, feature flags, labels that keep their codes, and the go-live request.

use std::str::FromStr;

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::compliance::{
    ComplianceStore, GoLiveRequest, GoLiveStep, HistoryEntry, HistoryFilter, IssuedLabel,
    LabelFilter, OrgComplianceRecord, SettingChange, SiteRecord,
};
use medina_application::{AppError, AppResult};
use medina_domain::compliance::{
    Blocker, FeatureFlag, Gs1Mode, LabelKind, OrgCompliance, SiteCompliance, SiteForCheck,
    build_label, go_live_blockers,
};
use medina_domain::finance::payment_accounts::{PaymentAccountKind, PaymentAccounts};
use medina_domain::organization::BranchKind;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, OrganizationId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

const LABEL_SCOPE: &str = "compliance.label.issue";
const GO_LIVE_SCOPE: &str = "compliance.go_live.request";
const GO_LIVE_STEP_SCOPE: &str = "compliance.go_live.step";

fn compliance_db(e: sqlx::Error) -> AppError {
    let dup = |code, message: &str| AppError::Duplicate {
        code,
        message: message.into(),
    };
    match constraint(&e) {
        Some((c, n)) if c == UNIQUE_VIOLATION && n == "branch_compliance_gln_unique" => {
            dup("DUPLICATE_GLN", "another site already has this GLN")
        }
        Some((c, n)) if c == UNIQUE_VIOLATION && n == "branch_compliance_etims_unique" => dup(
            "DUPLICATE_ETIMS_ID",
            "another site already has this eTIMS branch ID",
        ),
        Some((c, n)) if c == UNIQUE_VIOLATION && n == "branch_compliance_site_code_unique" => dup(
            "DUPLICATE_SITE_CODE",
            "another site already has this site code",
        ),
        Some((c, n)) if c == UNIQUE_VIOLATION && n == "go_live_requests_one_pending" => {
            AppError::Precondition {
                code: "GO_LIVE_PENDING",
                message: "a go-live request is already waiting for a decision".into(),
            }
        }
        Some((_, n)) if n == "go_live_requests_four_eyes" => AppError::SelfApproval,
        Some((_, n)) if n == "organization_compliance_demo_blocks" => AppError::Precondition {
            code: "DEMO_BLOCKED",
            message: "PPB reporting and production eTIMS are blocked in demo mode".into(),
        },
        _ => db(e),
    }
}

fn decimal_of(r: &PgRow, column: &str) -> AppResult<Decimal> {
    let text: String = r.try_get(column).map_err(db)?;
    Decimal::from_str(&text).map_err(AppError::internal)
}

fn parsed<T: FromStr>(text: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    text.parse().map_err(AppError::internal)
}

macro_rules! org_select {
    () => {
        "SELECT c.gs1_mode, c.gs1_company_prefix, c.gs1_sscc_extension_digit,
        c.gs1_sscc_next_serial, c.gs1_require_pack_serial, c.ppb_reporting_mode,
        c.etims_environment, c.storage_ambient_max_c::text AS ambient, c.storage_max_humidity::text AS humidity,
        c.storage_cold_min_c::text AS cold_min, c.storage_cold_max_c::text AS cold_max,
        c.storage_readings_per_day, c.calibration_interval_months, c.mapping_repeat_months,
        c.self_inspection_per_year, c.licence_warn_days, c.expiry_warn_days,
        c.picking_round_up_percent::text AS round_up, c.records_retention_years_narcotics,
        c.records_retention_years_stock, c.records_retention_years_sales, c.layout_confirmed, c.vat_classes_required,
        c.payments_alert_repeat_minutes, c.payments_escalate_minutes,
        daily_close_start(c.organization_id) AS daily_close_from,
        c.version, u.display_name AS updated_by_name, c.updated_at
    FROM organization_compliance c LEFT JOIN users u ON u.id = c.updated_by
    WHERE c.organization_id = $1"
    };
}

fn org_row(r: &PgRow) -> AppResult<OrgComplianceRecord> {
    let text = |c: &str| -> AppResult<String> { r.try_get(c).map_err(db) };
    let settings = OrgCompliance {
        gs1_mode: parsed(&text("gs1_mode")?)?,
        company_prefix: text("gs1_company_prefix")?,
        sscc_extension_digit: r.try_get("gs1_sscc_extension_digit").map_err(db)?,
        sscc_next_serial: r.try_get("gs1_sscc_next_serial").map_err(db)?,
        require_pack_serial: r.try_get("gs1_require_pack_serial").map_err(db)?,
        ppb_reporting_mode: parsed(&text("ppb_reporting_mode")?)?,
        etims_environment: parsed(&text("etims_environment")?)?,
        ambient_max_c: decimal_of(r, "ambient")?,
        max_humidity: decimal_of(r, "humidity")?,
        cold_min_c: decimal_of(r, "cold_min")?,
        cold_max_c: decimal_of(r, "cold_max")?,
        readings_per_day: r.try_get("storage_readings_per_day").map_err(db)?,
        calibration_interval_months: r.try_get("calibration_interval_months").map_err(db)?,
        mapping_repeat_months: r.try_get("mapping_repeat_months").map_err(db)?,
        self_inspection_per_year: r.try_get("self_inspection_per_year").map_err(db)?,
        licence_warn_days: r.try_get("licence_warn_days").map_err(db)?,
        expiry_warn_days: r.try_get("expiry_warn_days").map_err(db)?,
        picking_round_up_percent: decimal_of(r, "round_up")?,
        retention_years_narcotics: r.try_get("records_retention_years_narcotics").map_err(db)?,
        retention_years_stock: r.try_get("records_retention_years_stock").map_err(db)?,
        retention_years_sales: r.try_get("records_retention_years_sales").map_err(db)?,
        layout_confirmed: r.try_get("layout_confirmed").map_err(db)?,
        vat_classes_required: r.try_get("vat_classes_required").map_err(db)?,
        payments_alert_repeat_minutes: r.try_get("payments_alert_repeat_minutes").map_err(db)?,
        payments_escalate_minutes: r.try_get("payments_escalate_minutes").map_err(db)?,
        daily_close_from: r.try_get("daily_close_from").map_err(db)?,
    };
    Ok(OrgComplianceRecord {
        settings,
        version: r.try_get("version").map_err(db)?,
        updated_by_name: r.try_get("updated_by_name").map_err(db)?,
        updated_at: r.try_get("updated_at").map_err(db)?,
    })
}

/// The organization's row, made with the demo defaults if it is missing; `lock` takes it
/// FOR UPDATE (it serialises setting changes, SSCC issue and going live).
async fn load_org(
    conn: &mut PgConnection,
    org: OrganizationId,
    lock: bool,
) -> AppResult<OrgComplianceRecord> {
    sqlx::query(
        "INSERT INTO organization_compliance (organization_id) VALUES ($1) ON CONFLICT DO NOTHING",
    )
    .bind(org.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    let sql = if lock {
        concat!(org_select!(), " FOR UPDATE OF c")
    } else {
        org_select!()
    };
    let row = sqlx::query(sql)
        .bind(org.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    org_row(&row)
}

async fn write_history(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    branch: Option<BranchId>,
    changes: &[SettingChange],
    reason: &str,
) -> AppResult<()> {
    for c in changes {
        sqlx::query(
            "INSERT INTO compliance_settings_history
                (id, organization_id, branch_id, setting, old_value, new_value, reason, changed_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(Uuid::now_v7())
        .bind(meta.organization_id.as_uuid())
        .bind(branch.map(|b| b.as_uuid()))
        .bind(c.setting)
        .bind(c.old_value.as_deref())
        .bind(c.new_value.as_deref())
        .bind(reason)
        .bind(meta.actor.user_id().map(|u| u.as_uuid()))
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

fn changes_json(changes: &[SettingChange]) -> serde_json::Value {
    changes
        .iter()
        .map(|c| {
            (
                c.setting.to_owned(),
                json!({"old": c.old_value, "new": c.new_value}),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

macro_rules! site_select {
    () => {
        "SELECT b.id AS branch_id, b.code AS branch_code, b.name AS branch_name,
        b.kind::text AS kind, b.active, c.site_code, c.town, c.legal_name, c.gln, c.etims_branch_id,
        c.ppb_licence_no, c.ppb_licence_expires_on, c.facility_360_id, c.pharmacist_name,
        c.pharmacist_registration, c.practice_360_id, c.route_code, c.route_stop,
        COALESCE(c.version, 0) AS version, u.display_name AS updated_by_name, c.updated_at,
        ARRAY(SELECT f.flag FROM site_feature_flags f
              WHERE f.branch_id = b.id AND f.enabled ORDER BY f.flag) AS features
    FROM branches b
    LEFT JOIN branch_compliance c ON c.branch_id = b.id
    LEFT JOIN users u ON u.id = c.updated_by
    WHERE b.organization_id = $1"
    };
}

fn site_row(r: &PgRow) -> AppResult<SiteRecord> {
    let site_code: Option<String> = r.try_get("site_code").map_err(db)?;
    let compliance = match site_code {
        None => None,
        Some(site_code) => Some(SiteCompliance {
            site_code,
            town: r.try_get("town").map_err(db)?,
            legal_name: r.try_get("legal_name").map_err(db)?,
            gln: r.try_get("gln").map_err(db)?,
            etims_branch_id: r.try_get("etims_branch_id").map_err(db)?,
            ppb_licence_no: r.try_get("ppb_licence_no").map_err(db)?,
            ppb_licence_expires_on: r.try_get("ppb_licence_expires_on").map_err(db)?,
            facility_360_id: r.try_get("facility_360_id").map_err(db)?,
            pharmacist_name: r.try_get("pharmacist_name").map_err(db)?,
            pharmacist_registration: r.try_get("pharmacist_registration").map_err(db)?,
            practice_360_id: r.try_get("practice_360_id").map_err(db)?,
            route_code: r.try_get("route_code").map_err(db)?,
            route_stop: r.try_get("route_stop").map_err(db)?,
        }),
    };
    let kind: String = r.try_get("kind").map_err(db)?;
    let features: Vec<String> = r.try_get("features").map_err(db)?;
    Ok(SiteRecord {
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_code: r.try_get("branch_code").map_err(db)?,
        branch_name: r.try_get("branch_name").map_err(db)?,
        kind: parsed::<BranchKind>(&kind)?,
        active: r.try_get("active").map_err(db)?,
        compliance,
        version: r.try_get("version").map_err(db)?,
        updated_by_name: r.try_get("updated_by_name").map_err(db)?,
        updated_at: r.try_get("updated_at").map_err(db)?,
        features: features
            .iter()
            .map(|f| parsed::<FeatureFlag>(f))
            .collect::<AppResult<_>>()?,
    })
}

async fn load_site(
    conn: &mut PgConnection,
    org: OrganizationId,
    branch: BranchId,
) -> AppResult<Option<SiteRecord>> {
    sqlx::query(concat!(site_select!(), " AND b.id = $2"))
        .bind(org.as_uuid())
        .bind(branch.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(site_row)
        .transpose()
}

async fn blockers_in(
    conn: &mut PgConnection,
    org: &OrgCompliance,
    id: OrganizationId,
) -> AppResult<Vec<Blocker>> {
    let rows = sqlx::query(concat!(site_select!(), " ORDER BY b.kind, b.code"))
        .bind(id.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
    // Each branch's own till and Gulf account (plan `finance-revision` F1).
    let accounts = PaymentAccounts {
        accounts: super::payment_accounts::records_in(&mut *conn, id)
            .await?
            .into_iter()
            .map(|r| r.account)
            .collect(),
    };
    let number = |branch: BranchId, kind: PaymentAccountKind| {
        accounts
            .of_branch(branch.as_uuid())
            .find(|a| a.kind == kind && a.active)
            .map(|a| a.number.clone())
    };
    let sites = rows
        .iter()
        .map(|r| {
            let s = site_row(r)?;
            Ok(SiteForCheck {
                till: number(s.branch_id, PaymentAccountKind::MpesaTill),
                gulf: number(s.branch_id, PaymentAccountKind::GulfBank),
                branch_code: s.branch_code,
                active: s.active,
                // D15: the main warehouse does not sell; every branch does.
                sells: s.kind != BranchKind::MainWarehouse,
                compliance: s.compliance,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    let mut blockers = go_live_blockers(org, &sites);
    // Every approved product needs an approved VAT class (plan `finance-revision` 10B).
    let unclassified: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM products p
         WHERE p.organization_id = $1 AND p.status = 'approved'
           AND product_vat_class_on(p.organization_id, p.id, current_date) IS NULL",
    )
    .bind(id.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    if unclassified > 0 {
        blockers.push(Blocker {
            code: "PRODUCTS_UNCLASSIFIED",
            site: None,
            message: format!("{unclassified} approved products have no approved VAT class"),
        });
    }
    Ok(blockers)
}

macro_rules! label_select {
    () => {
        "SELECT l.id, l.branch_id, l.kind, l.element_string, l.site_code, l.town,
        l.zone, l.sscc, l.demo, u.display_name AS issued_by_name, l.issued_at
    FROM issued_labels l LEFT JOIN users u ON u.id = l.issued_by"
    };
}

fn label_row(r: &PgRow) -> AppResult<IssuedLabel> {
    let kind: String = r.try_get("kind").map_err(db)?;
    Ok(IssuedLabel {
        id: r.try_get("id").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        kind: parsed::<LabelKind>(&kind)?,
        element_string: r.try_get("element_string").map_err(db)?,
        site_code: r.try_get("site_code").map_err(db)?,
        town: r.try_get("town").map_err(db)?,
        zone: r.try_get("zone").map_err(db)?,
        sscc: r.try_get("sscc").map_err(db)?,
        demo: r.try_get("demo").map_err(db)?,
        issued_by_name: r.try_get("issued_by_name").map_err(db)?,
        issued_at: r.try_get("issued_at").map_err(db)?,
    })
}

macro_rules! go_live_select {
    () => {
        "SELECT g.id, g.status, g.reason, g.requested_by,
        ru.display_name AS requested_by_name, g.requested_at, du.display_name AS decided_by_name,
        g.decided_at, g.decision_comment, g.version
    FROM go_live_requests g
    JOIN users ru ON ru.id = g.requested_by
    LEFT JOIN users du ON du.id = g.decided_by"
    };
}

fn go_live_row(r: &PgRow) -> AppResult<GoLiveRequest> {
    Ok(GoLiveRequest {
        id: r.try_get("id").map_err(db)?,
        status: r.try_get("status").map_err(db)?,
        reason: r.try_get("reason").map_err(db)?,
        requested_by: r.try_get("requested_by").map_err(db)?,
        requested_by_name: r.try_get("requested_by_name").map_err(db)?,
        requested_at: r.try_get("requested_at").map_err(db)?,
        decided_by_name: r.try_get("decided_by_name").map_err(db)?,
        decided_at: r.try_get("decided_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn load_go_live(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<GoLiveRequest>> {
    sqlx::query(concat!(
        go_live_select!(),
        " WHERE g.organization_id = $1 AND g.id = $2"
    ))
    .bind(org.as_uuid())
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(go_live_row)
    .transpose()
}

fn blocked(blockers: &[Blocker]) -> AppError {
    AppError::Precondition {
        code: "GO_LIVE_BLOCKED",
        message: format!(
            "going live is refused: {} item(s) on the checklist are not met, first: {}",
            blockers.len(),
            blockers
                .first()
                .map(|b| match &b.site {
                    Some(s) => format!("{s} {}", b.message),
                    None => b.message.clone(),
                })
                .unwrap_or_default()
        ),
    }
}

impl ComplianceStore for PgDirectory {
    async fn org_compliance(&self, org: OrganizationId) -> AppResult<OrgComplianceRecord> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_org(&mut conn, org, false).await
    }

    async fn update_org_compliance(
        &self,
        meta: &CommandMeta,
        expected_version: i32,
        new: &OrgCompliance,
        changes: &[SettingChange],
        reason: &str,
    ) -> AppResult<OrgComplianceRecord> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let current = load_org(&mut tx, meta.organization_id, true).await?;
        check_version(current.version, expected_version)?;
        // Mode and the SSCC counter never change here, whatever `new` holds.
        sqlx::query(
            "UPDATE organization_compliance SET
                gs1_company_prefix = $2, gs1_sscc_extension_digit = $3, gs1_require_pack_serial = $4,
                ppb_reporting_mode = $5, etims_environment = $6, storage_ambient_max_c = $7::numeric,
                storage_max_humidity = $8::numeric, storage_cold_min_c = $9::numeric,
                storage_cold_max_c = $10::numeric, storage_readings_per_day = $11,
                calibration_interval_months = $12, mapping_repeat_months = $13,
                self_inspection_per_year = $14, licence_warn_days = $15, expiry_warn_days = $16,
                picking_round_up_percent = $17::numeric, records_retention_years_narcotics = $18,
                records_retention_years_stock = $19, records_retention_years_sales = $20,
                layout_confirmed = $21, vat_classes_required = $23,
                payments_alert_repeat_minutes = $24, payments_escalate_minutes = $25,
                daily_close_from = $26, version = version + 1,
                updated_by = $22, updated_at = now()
             WHERE organization_id = $1",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(&new.company_prefix)
        .bind(new.sscc_extension_digit)
        .bind(new.require_pack_serial)
        .bind(new.ppb_reporting_mode.as_str())
        .bind(new.etims_environment.as_str())
        .bind(new.ambient_max_c.to_string())
        .bind(new.max_humidity.to_string())
        .bind(new.cold_min_c.to_string())
        .bind(new.cold_max_c.to_string())
        .bind(new.readings_per_day)
        .bind(new.calibration_interval_months)
        .bind(new.mapping_repeat_months)
        .bind(new.self_inspection_per_year)
        .bind(&new.licence_warn_days)
        .bind(&new.expiry_warn_days)
        .bind(new.picking_round_up_percent.to_string())
        .bind(new.retention_years_narcotics)
        .bind(new.retention_years_stock)
        .bind(new.retention_years_sales)
        .bind(new.layout_confirmed)
        .bind(meta.actor.user_id().map(|u| u.as_uuid()))
        .bind(new.vat_classes_required)
        .bind(new.payments_alert_repeat_minutes)
        .bind(new.payments_escalate_minutes)
        .bind(new.daily_close_from)
        .execute(&mut *tx)
        .await
        .map_err(compliance_db)?;
        write_history(&mut tx, meta, None, changes, reason).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "compliance.settings.update",
                object_type: "organization_compliance",
                object_id: Some(meta.organization_id.as_uuid()),
                reason: Some(reason),
                changes: changes_json(changes),
            },
        )
        .await?;
        let out = load_org(&mut tx, meta.organization_id, false).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn list_sites(&self, org: OrganizationId) -> AppResult<Vec<SiteRecord>> {
        sqlx::query(concat!(site_select!(), " ORDER BY b.kind, b.code"))
            .bind(org.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db)?
            .iter()
            .map(site_row)
            .collect()
    }

    async fn get_site(
        &self,
        org: OrganizationId,
        branch: BranchId,
    ) -> AppResult<Option<SiteRecord>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_site(&mut conn, org, branch).await
    }

    async fn save_site(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        expected_version: i32,
        new: &SiteCompliance,
        changes: &[SettingChange],
        reason: &str,
    ) -> AppResult<SiteRecord> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        // Lock the branch: a first save has no compliance row to lock yet.
        let found: Option<i32> = sqlx::query_scalar(
            "SELECT COALESCE(c.version, 0) FROM branches b
             LEFT JOIN branch_compliance c ON c.branch_id = b.id
             WHERE b.organization_id = $1 AND b.id = $2 FOR UPDATE OF b",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(branch.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let current = found.ok_or(AppError::NotFound("branch"))?;
        check_version(current, expected_version)?;
        sqlx::query(
            "INSERT INTO branch_compliance
                (organization_id, branch_id, site_code, town, legal_name, gln, etims_branch_id,
                 ppb_licence_no, ppb_licence_expires_on, facility_360_id, pharmacist_name,
                 pharmacist_registration, practice_360_id, route_code, route_stop, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
             ON CONFLICT (branch_id) DO UPDATE SET
                site_code = EXCLUDED.site_code, town = EXCLUDED.town,
                legal_name = EXCLUDED.legal_name, gln = EXCLUDED.gln,
                etims_branch_id = EXCLUDED.etims_branch_id, ppb_licence_no = EXCLUDED.ppb_licence_no,
                ppb_licence_expires_on = EXCLUDED.ppb_licence_expires_on,
                facility_360_id = EXCLUDED.facility_360_id, pharmacist_name = EXCLUDED.pharmacist_name,
                pharmacist_registration = EXCLUDED.pharmacist_registration,
                practice_360_id = EXCLUDED.practice_360_id, route_code = EXCLUDED.route_code,
                route_stop = EXCLUDED.route_stop, updated_by = EXCLUDED.updated_by,
                version = branch_compliance.version + 1, updated_at = now()",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(branch.as_uuid())
        .bind(&new.site_code)
        .bind(&new.town)
        .bind(new.legal_name.as_deref())
        .bind(new.gln.as_deref())
        .bind(new.etims_branch_id.as_deref())
        .bind(new.ppb_licence_no.as_deref())
        .bind(new.ppb_licence_expires_on)
        .bind(new.facility_360_id.as_deref())
        .bind(new.pharmacist_name.as_deref())
        .bind(new.pharmacist_registration.as_deref())
        .bind(new.practice_360_id.as_deref())
        .bind(new.route_code.as_deref())
        .bind(new.route_stop)
        .bind(meta.actor.user_id().map(|u| u.as_uuid()))
        .execute(&mut *tx)
        .await
        .map_err(compliance_db)?;
        write_history(&mut tx, meta, Some(branch), changes, reason).await?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "compliance.site.update",
                object_type: "branch",
                object_id: Some(branch.as_uuid()),
                reason: Some(reason),
                changes: changes_json(changes),
            },
        )
        .await?;
        let out = load_site(&mut tx, meta.organization_id, branch)
            .await?
            .ok_or(AppError::NotFound("branch"))?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn set_feature(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        flag: FeatureFlag,
        enabled: bool,
        reason: &str,
    ) -> AppResult<SiteRecord> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before: Option<bool> = sqlx::query_scalar(
            "SELECT f.enabled FROM branches b
             LEFT JOIN site_feature_flags f ON f.branch_id = b.id AND f.flag = $3
             WHERE b.organization_id = $1 AND b.id = $2 FOR UPDATE OF b",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(branch.as_uuid())
        .bind(flag.as_str())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("branch"))?;
        let was = before.unwrap_or(false);
        if was != enabled {
            sqlx::query(
                "INSERT INTO site_feature_flags (organization_id, branch_id, flag, enabled, updated_by)
                 VALUES ($1, $2, $3, $4, $5)
                 ON CONFLICT (branch_id, flag) DO UPDATE SET
                    enabled = EXCLUDED.enabled, updated_by = EXCLUDED.updated_by, updated_at = now()",
            )
            .bind(meta.organization_id.as_uuid())
            .bind(branch.as_uuid())
            .bind(flag.as_str())
            .bind(enabled)
            .bind(meta.actor.user_id().map(|u| u.as_uuid()))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            let change = SettingChange {
                setting: flag.history_key(),
                old_value: Some(was.to_string()),
                new_value: Some(enabled.to_string()),
            };
            write_history(
                &mut tx,
                meta,
                Some(branch),
                std::slice::from_ref(&change),
                reason,
            )
            .await?;
            audit_meta(
                &mut tx,
                meta,
                AuditEntry {
                    action: "compliance.feature.set",
                    object_type: "branch",
                    object_id: Some(branch.as_uuid()),
                    reason: Some(reason),
                    changes: json!({"flag": flag.as_str(), "enabled": enabled}),
                },
            )
            .await?;
        }
        let out = load_site(&mut tx, meta.organization_id, branch)
            .await?
            .ok_or(AppError::NotFound("branch"))?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn history(
        &self,
        org: OrganizationId,
        filter: &HistoryFilter,
        page: Page,
    ) -> AppResult<Paged<HistoryEntry>> {
        let rows = sqlx::query(
            "SELECT h.id, h.branch_id, b.code AS branch_code, h.setting, h.old_value, h.new_value,
                    h.reason, u.display_name AS changed_by_name, h.changed_at
             FROM compliance_settings_history h
             LEFT JOIN branches b ON b.id = h.branch_id
             LEFT JOIN users u ON u.id = h.changed_by
             WHERE h.organization_id = $1
               AND ($2::uuid IS NULL OR h.branch_id = $2)
               AND ($3::text IS NULL OR h.setting = $3)
               AND ($4::uuid IS NULL OR h.id < $4)
             ORDER BY h.id DESC LIMIT $5",
        )
        .bind(org.as_uuid())
        .bind(filter.branch_id.map(|b| b.as_uuid()))
        .bind(filter.setting.as_deref())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| {
                let branch: Option<Uuid> = r.try_get("branch_id").map_err(db)?;
                Ok(HistoryEntry {
                    id: r.try_get("id").map_err(db)?,
                    branch_id: branch.map(BranchId::from_uuid),
                    branch_code: r.try_get("branch_code").map_err(db)?,
                    setting: r.try_get("setting").map_err(db)?,
                    old_value: r.try_get("old_value").map_err(db)?,
                    new_value: r.try_get("new_value").map_err(db)?,
                    reason: r.try_get("reason").map_err(db)?,
                    changed_by_name: r.try_get("changed_by_name").map_err(db)?,
                    changed_at: r.try_get("changed_at").map_err(db)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        Ok(page_of(&mut items, page, |e| e.id))
    }

    async fn issue_label(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        kind: LabelKind,
        zone: Option<&str>,
    ) -> AppResult<IssuedLabel> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim::<IssuedLabel>(&mut tx, meta, LABEL_SCOPE).await? {
            return Ok(done);
        }
        let org = load_org(&mut tx, meta.organization_id, true).await?;
        let site = load_site(&mut tx, meta.organization_id, branch)
            .await?
            .ok_or(AppError::NotFound("branch"))?;
        let details = site.compliance.ok_or_else(|| {
            AppError::field("branch_id", "the site has no compliance details yet")
        })?;
        let serial = org.settings.sscc_next_serial;
        let content = build_label(kind, &org.settings, &details, zone, serial)?;
        if kind == LabelKind::Sscc {
            sqlx::query(
                "UPDATE organization_compliance SET gs1_sscc_next_serial = gs1_sscc_next_serial + 1
                 WHERE organization_id = $1",
            )
            .bind(meta.organization_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO issued_labels
                (id, organization_id, branch_id, kind, element_string, site_code, town, zone, sscc,
                 demo, issued_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(id)
        .bind(meta.organization_id.as_uuid())
        .bind(branch.as_uuid())
        .bind(kind.as_str())
        .bind(&content.element_string)
        .bind(&details.site_code)
        .bind(&details.town)
        .bind(
            (kind == LabelKind::Zone)
                .then(|| zone.map(str::trim))
                .flatten(),
        )
        .bind(content.sscc.as_deref())
        .bind(org.settings.gs1_mode == Gs1Mode::Demo)
        .bind(meta.actor.user_id().map(|u| u.as_uuid()))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "compliance.label.issue",
                object_type: "issued_label",
                object_id: Some(id),
                reason: None,
                changes: json!({"kind": kind.as_str(), "element_string": content.element_string}),
            },
        )
        .await?;
        let row = sqlx::query(concat!(label_select!(), " WHERE l.id = $1"))
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let label = label_row(&row)?;
        complete(&mut tx, meta, LABEL_SCOPE, &label).await?;
        tx.commit().await.map_err(db)?;
        Ok(label)
    }

    async fn get_label(&self, org: OrganizationId, id: Uuid) -> AppResult<Option<IssuedLabel>> {
        sqlx::query(concat!(
            label_select!(),
            " WHERE l.organization_id = $1 AND l.id = $2"
        ))
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .as_ref()
        .map(label_row)
        .transpose()
    }

    async fn list_labels(
        &self,
        org: OrganizationId,
        filter: &LabelFilter,
        page: Page,
    ) -> AppResult<Paged<IssuedLabel>> {
        let rows = sqlx::query(concat!(
            label_select!(),
            " WHERE l.organization_id = $1
               AND ($2::uuid IS NULL OR l.branch_id = $2)
               AND (NOT $3 OR l.demo)
               AND ($4::uuid IS NULL OR l.id < $4)
             ORDER BY l.id DESC LIMIT $5"
        ))
        .bind(org.as_uuid())
        .bind(filter.branch_id.map(|b| b.as_uuid()))
        .bind(filter.demo_only)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(label_row).collect::<AppResult<Vec<_>>>()?;
        Ok(page_of(&mut items, page, |l| l.id))
    }

    async fn go_live_blockers(&self, org: OrganizationId) -> AppResult<Vec<Blocker>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let settings = load_org(&mut conn, org, false).await?.settings;
        blockers_in(&mut conn, &settings, org).await
    }

    async fn pending_go_live(&self, org: OrganizationId) -> AppResult<Option<GoLiveRequest>> {
        sqlx::query(concat!(
            go_live_select!(),
            " WHERE g.organization_id = $1 AND g.status = 'pending'"
        ))
        .bind(org.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .as_ref()
        .map(go_live_row)
        .transpose()
    }

    async fn request_go_live(&self, meta: &CommandMeta, reason: &str) -> AppResult<GoLiveRequest> {
        let user = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::Forbidden("going live needs a signed-in person".into()))?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim::<GoLiveRequest>(&mut tx, meta, GO_LIVE_SCOPE).await? {
            return Ok(done);
        }
        let org = load_org(&mut tx, meta.organization_id, true).await?;
        if org.settings.gs1_mode == Gs1Mode::Live {
            return Err(AppError::InvalidState(
                "the organization is already live".into(),
            ));
        }
        let blockers = blockers_in(&mut tx, &org.settings, meta.organization_id).await?;
        if !blockers.is_empty() {
            return Err(blocked(&blockers));
        }
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO go_live_requests (id, organization_id, reason, requested_by)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(meta.organization_id.as_uuid())
        .bind(reason)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(compliance_db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "compliance.go_live.request",
                object_type: "go_live_request",
                object_id: Some(id),
                reason: Some(reason),
                changes: json!({}),
            },
        )
        .await?;
        let out = load_go_live(&mut tx, meta.organization_id, id)
            .await?
            .ok_or_else(|| AppError::internal("go-live request vanished"))?;
        complete(&mut tx, meta, GO_LIVE_SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn decide_go_live(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: GoLiveStep,
        comment: Option<&str>,
    ) -> AppResult<GoLiveRequest> {
        let user = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::Forbidden("going live needs a signed-in person".into()))?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) =
            claim::<GoLiveRequest>(&mut tx, meta, GO_LIVE_STEP_SCOPE).await?
        {
            return Ok(done);
        }
        // Organization first, then the request: the same order as `request_go_live`.
        let org = load_org(&mut tx, meta.organization_id, true).await?;
        let found: Option<(String, Uuid, i32)> = sqlx::query_as(
            "SELECT status, requested_by, version FROM go_live_requests
             WHERE organization_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let (status, requested_by, version) = found.ok_or(AppError::NotFound("go-live request"))?;
        check_version(version, expected_version)?;
        if status != "pending" {
            return Err(AppError::InvalidState(format!(
                "the request is already {status}"
            )));
        }
        let new_status = match step {
            GoLiveStep::Withdraw => {
                if requested_by != user.as_uuid() {
                    return Err(AppError::Forbidden(
                        "only the requester can withdraw it".into(),
                    ));
                }
                "withdrawn"
            }
            GoLiveStep::Approve | GoLiveStep::Reject if requested_by == user.as_uuid() => {
                return Err(AppError::SelfApproval);
            }
            GoLiveStep::Reject => "rejected",
            GoLiveStep::Approve => {
                let blockers = blockers_in(&mut tx, &org.settings, meta.organization_id).await?;
                if !blockers.is_empty() {
                    return Err(blocked(&blockers));
                }
                "approved"
            }
        };
        sqlx::query(
            "UPDATE go_live_requests SET status = $3, decided_by = $4, decided_at = now(),
                decision_comment = $5, version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(id)
        .bind(new_status)
        .bind(user.as_uuid())
        .bind(comment)
        .execute(&mut *tx)
        .await
        .map_err(compliance_db)?;
        if new_status == "approved" {
            sqlx::query(
                "UPDATE organization_compliance SET gs1_mode = 'live', version = version + 1,
                    updated_by = $2, updated_at = now()
                 WHERE organization_id = $1",
            )
            .bind(meta.organization_id.as_uuid())
            .bind(user.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(compliance_db)?;
            let change = SettingChange {
                setting: "gs1.mode",
                old_value: Some("demo".into()),
                new_value: Some("live".into()),
            };
            write_history(
                &mut tx,
                meta,
                None,
                std::slice::from_ref(&change),
                comment.unwrap_or("go-live approved"),
            )
            .await?;
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "compliance.go_live.decide",
                object_type: "go_live_request",
                object_id: Some(id),
                reason: comment,
                changes: json!({"status": new_status}),
            },
        )
        .await?;
        let out = load_go_live(&mut tx, meta.organization_id, id)
            .await?
            .ok_or_else(|| AppError::internal("go-live request vanished"))?;
        complete(&mut tx, meta, GO_LIVE_STEP_SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }
}

/// Trims the extra row fetched to detect a next page.
fn page_of<T>(items: &mut Vec<T>, page: Page, id: impl Fn(&T) -> Uuid) -> Paged<T> {
    let more = items.len() > page.limit as usize;
    items.truncate(page.limit as usize);
    Paged {
        next_cursor: if more { items.last().map(&id) } else { None },
        items: std::mem::take(items),
    }
}
