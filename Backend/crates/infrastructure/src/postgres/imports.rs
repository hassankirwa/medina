//! Staged import files (2d.R2), reviewed dosage-form mappings and parse results (2d.R3),
//! drafting catalogue records from a parsed run (2d.R4a-b) and reviewing them in batches
//! (2d.R4c), ADR 0011. Drafting and batch review run as queued steps (2d.R7): a request
//! keeps the step and enqueues its job; the worker runs it in one transaction with its
//! outcome. Migrations 20261123000002-3 keep rows append-only, a run's file fixed and a
//! mapping's meaning fixed.

use std::collections::{BTreeMap, HashMap};

use medina_application::catalogue::{CatalogueInput, ManufacturerInput};
use medina_application::context::{Actor, CommandMeta, Page, Paged};
use medina_application::imports::{
    IMPORT_STEP_JOB, brand_draft, branded_product_draft, decide_batch, decide_draft, decide_link,
    decide_mapping_review, decide_parse, formulation_draft, ingredient_draft, left_out_code,
    next_step, parse_rows, sale_unit_draft, sku_draft, step_error,
};
use medina_application::ports::catalogue::{CatalogueDraft, RecordRef, ReviewRequest};
use medina_application::ports::imports::{
    BatchAction, BatchReview, DraftSummary, FormMapping, FormMappingAction, FormMappingStatus,
    ImportKind, ImportRow, ImportRows, ImportRun, ImportRunStatus, ImportStep, ImportStepKind,
    ImportStepStatus, ImportStore, LeftOut, LinkSummary, NewFormMapping, NewImportRun, NotLinked,
    RowPage, RowResult, Staged, StagedRow, StepError,
};
use medina_application::ports::procurement::NewSupplierItem;
use medina_application::{AppError, AppResult};
use medina_domain::catalogue::item_import::ItemCandidate;
use medina_domain::catalogue::lifecycle::CatalogueEntity;
use medina_domain::catalogue::list_import::{Candidate, MappedForm, ReviewReason};
use medina_domain::catalogue::naming::normalize_name;
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::identity::Permission;
use medina_domain::sales::customers::name_key;
use medina_domain::shared::ids::{
    BrandId, FormMappingId, FormulationId, ImportRunId, ImportStepId, IngredientId, ManufacturerId,
    OrganizationId, ProductId, SkuId, SupplierId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{Acquire, AssertSqlSafe, PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::catalogue::{apply_review, flag_drafted, insert_import_draft, insert_unit_of_new_sku};
use super::jobs::{NewJob, PgJobQueue};
use super::procurement::insert_item;
use super::products::mark_cold_chain;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

const RUN_COLUMNS: &str = "id, kind::text AS kind, file_name, sha256, size_bytes, header, \
     row_count, status::text AS status, version, created_by, created_at, parse_summary, \
     draft_summary";

const MAPPING_COLUMNS: &str = "id, wording, wording_key, outcome::text AS outcome, \
     dosage_form::text AS dosage_form, route::text AS route, release_type::text AS release_type, \
     status::text AS status, version, created_by, created_at, approved_by, approved_at";

fn run_row(row: &PgRow) -> AppResult<ImportRun> {
    let kind: String = row.try_get("kind").map_err(db)?;
    let status: String = row.try_get("status").map_err(db)?;
    let header: serde_json::Value = row.try_get("header").map_err(db)?;
    let summary: Option<serde_json::Value> = row.try_get("parse_summary").map_err(db)?;
    let drafts: Option<serde_json::Value> = row.try_get("draft_summary").map_err(db)?;
    Ok(ImportRun {
        id: ImportRunId::from_uuid(row.try_get("id").map_err(db)?),
        kind: ImportKind::parse(&kind)
            .ok_or_else(|| AppError::internal(format!("unknown import kind {kind}")))?,
        file_name: row.try_get("file_name").map_err(db)?,
        sha256: row.try_get("sha256").map_err(db)?,
        size_bytes: row.try_get("size_bytes").map_err(db)?,
        header: serde_json::from_value(header).map_err(AppError::internal)?,
        row_count: row.try_get("row_count").map_err(db)?,
        status: ImportRunStatus::parse(&status)
            .ok_or_else(|| AppError::internal(format!("unknown import status {status}")))?,
        version: row.try_get("version").map_err(db)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        parse_summary: summary
            .map(serde_json::from_value)
            .transpose()
            .map_err(AppError::internal)?,
        draft_summary: drafts
            .map(serde_json::from_value)
            .transpose()
            .map_err(AppError::internal)?,
    })
}

const STEP_COLUMNS: &str = "id, run_id, step::text AS step, status::text AS status, \
     requested_by, requested_at, finished_at, result, error_code, error_message";

fn step_row(row: &PgRow) -> AppResult<ImportStep> {
    let step: String = row.try_get("step").map_err(db)?;
    let status: String = row.try_get("status").map_err(db)?;
    let code: Option<String> = row.try_get("error_code").map_err(db)?;
    let message: Option<String> = row.try_get("error_message").map_err(db)?;
    Ok(ImportStep {
        id: ImportStepId::from_uuid(row.try_get("id").map_err(db)?),
        run_id: ImportRunId::from_uuid(row.try_get("run_id").map_err(db)?),
        step: ImportStepKind::parse(&step)
            .ok_or_else(|| AppError::internal(format!("unknown import step {step}")))?,
        status: ImportStepStatus::parse(&status)
            .ok_or_else(|| AppError::internal(format!("unknown step status {status}")))?,
        requested_by: UserId::from_uuid(row.try_get("requested_by").map_err(db)?),
        requested_at: row.try_get("requested_at").map_err(db)?,
        finished_at: row.try_get("finished_at").map_err(db)?,
        result: row.try_get("result").map_err(db)?,
        error: code
            .zip(message)
            .map(|(code, message)| StepError { code, message }),
    })
}

/// Locks a run of the organization for a step over it.
async fn lock_run(conn: &mut PgConnection, org: Uuid, run: ImportRunId) -> AppResult<ImportRun> {
    let row = sqlx::query(AssertSqlSafe(format!(
        "SELECT {RUN_COLUMNS} FROM import_runs
         WHERE organization_id = $1 AND id = $2 FOR UPDATE"
    )))
    .bind(org)
    .bind(run.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("import run"))?;
    run_row(&row)
}

async fn step_by_id(conn: &mut PgConnection, step: Uuid) -> AppResult<ImportStep> {
    let row = sqlx::query(AssertSqlSafe(format!(
        "SELECT {STEP_COLUMNS} FROM import_steps WHERE id = $1"
    )))
    .bind(step)
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    step_row(&row)
}

/// Records how a queued step ended.
async fn finish_step(
    conn: &mut PgConnection,
    step: Uuid,
    outcome: Result<serde_json::Value, &StepError>,
) -> AppResult<ImportStep> {
    let (status, result, error) = match outcome {
        Ok(result) => ("done", Some(result), None),
        Err(error) => ("failed", None, Some(error)),
    };
    let row = sqlx::query(AssertSqlSafe(format!(
        "UPDATE import_steps
         SET status = $2::import_step_status, result = $3, error_code = $4,
             error_message = $5, finished_at = now()
         WHERE id = $1 AND status = 'queued'
         RETURNING {STEP_COLUMNS}"
    )))
    .bind(step)
    .bind(status)
    .bind(result)
    .bind(error.map(|e| e.code.as_str()))
    .bind(error.map(|e| e.message.chars().take(2000).collect::<String>()))
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    match row {
        Some(row) => step_row(&row),
        None => step_by_id(conn, step).await,
    }
}

/// Keeps a step asked for by `meta`'s person, with its job and audit event.
async fn queue_step(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    run: ImportRunId,
    step: ImportStepKind,
    expected_version: Option<i32>,
) -> AppResult<ImportStep> {
    let user = user_of(meta, "asking for an import step")?;
    let session = match &meta.actor {
        Actor::User { session_id, .. } => session_id.clone(),
        Actor::OperatorCli { .. } | Actor::Service { .. } => None,
    };
    let id = ImportStepId::new();
    let row = sqlx::query(AssertSqlSafe(format!(
        "INSERT INTO import_steps
            (id, organization_id, run_id, step, expected_version, requested_by, session_id,
             request_id)
         VALUES ($1, $2, $3, $4::import_step_kind, $5, $6, $7, $8)
         RETURNING {STEP_COLUMNS}"
    )))
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(run.as_uuid())
    .bind(step.as_str())
    .bind(match step {
        ImportStepKind::Draft => expected_version,
        ImportStepKind::Submit | ImportStepKind::Approve | ImportStepKind::Link => None,
    })
    .bind(user.as_uuid())
    .bind(session)
    .bind(meta.request_id.as_deref())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let asked = step_row(&row)?;
    PgJobQueue::enqueue(
        &mut *conn,
        &NewJob {
            dedupe_key: Some(format!("import_step:{id}")),
            ..NewJob::new(IMPORT_STEP_JOB, json!({"step_id": id}))
        },
    )
    .await
    .map_err(db)?;
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action: match step {
                ImportStepKind::Draft => "imports.run.draft_requested",
                ImportStepKind::Submit => "imports.run.submit_requested",
                ImportStepKind::Approve => "imports.run.approve_requested",
                ImportStepKind::Link => "imports.run.link_requested",
            },
            object_type: "import_run",
            object_id: Some(run.as_uuid()),
            reason: None,
            changes: json!({"step_id": id}),
        },
    )
    .await?;
    Ok(asked)
}

/// Queues what follows a finished step by itself (`next_step`), if anything.
async fn queue_next(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    done: &ImportStep,
) -> AppResult<()> {
    let run = lock_run(conn, meta.organization_id.as_uuid(), done.run_id).await?;
    let Some(next) = next_step(run.kind, done) else {
        return Ok(());
    };
    let mut meta = meta.clone();
    if next == ImportStepKind::Link {
        let Some(actor) = may_link(conn, done).await? else {
            return Ok(());
        };
        meta.actor = actor;
    }
    queue_step(conn, &meta, done.run_id, next, None).await?;
    Ok(())
}

/// Who an approval's links are made as: whoever drafted the run, else whoever approved it,
/// if they hold the permissions `request_link` needs today.
async fn may_link(conn: &mut PgConnection, approval: &ImportStep) -> AppResult<Option<Actor>> {
    let needs = [Permission::ImportStage, Permission::SupplierManage].map(Permission::code);
    let row: Option<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT s.requested_by, s.session_id
         FROM import_steps s
         JOIN users u ON u.id = s.requested_by AND u.status = 'active'
         JOIN memberships m ON m.user_id = s.requested_by
              AND m.organization_id = s.organization_id AND m.status = 'active'
         WHERE s.run_id = $1 AND ((s.step = 'draft' AND s.status = 'done') OR s.id = $2)
           AND (SELECT count(DISTINCT rp.permission_code)
                FROM membership_roles r
                JOIN role_permissions rp ON rp.role_code = r.role_code
                WHERE r.membership_id = m.id AND rp.permission_code = ANY($3)) = cardinality($3)
         ORDER BY s.step = 'draft' DESC LIMIT 1",
    )
    .bind(approval.run_id.as_uuid())
    .bind(approval.id.as_uuid())
    .bind(&needs[..])
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    Ok(row.map(|(user, session_id)| Actor::User {
        user_id: UserId::from_uuid(user),
        session_id,
    }))
}

fn mapping_row(row: &PgRow) -> AppResult<FormMapping> {
    let text = |column: &str| -> AppResult<Option<String>> { row.try_get(column).map_err(db) };
    let outcome = text("outcome")?.unwrap_or_default();
    let form = match outcome.as_str() {
        "medicine" => {
            let parsed = |column: &str| -> AppResult<String> {
                text(column)?
                    .ok_or_else(|| AppError::internal(format!("medicine mapping without {column}")))
            };
            MappedForm::Medicine {
                dosage_form: parsed("dosage_form")?.parse().map_err(AppError::internal)?,
                route: parsed("route")?.parse().map_err(AppError::internal)?,
                release_type: parsed("release_type")?
                    .parse()
                    .map_err(AppError::internal)?,
            }
        }
        "device" => MappedForm::Device,
        "other" => MappedForm::Other,
        "review" => MappedForm::Review,
        other => return Err(AppError::internal(format!("unknown outcome {other}"))),
    };
    let status = text("status")?.unwrap_or_default();
    let approved_by: Option<uuid::Uuid> = row.try_get("approved_by").map_err(db)?;
    Ok(FormMapping {
        id: FormMappingId::from_uuid(row.try_get("id").map_err(db)?),
        wording: row.try_get("wording").map_err(db)?,
        wording_key: row.try_get("wording_key").map_err(db)?,
        form,
        status: FormMappingStatus::parse(&status)
            .ok_or_else(|| AppError::internal(format!("unknown mapping status {status}")))?,
        version: row.try_get("version").map_err(db)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        approved_by: approved_by.map(UserId::from_uuid),
        approved_at: row.try_get("approved_at").map_err(db)?,
    })
}

/// Columns of a mapping's form, as the database stores them.
fn form_columns(
    form: MappedForm,
) -> (&'static str, Option<String>, Option<String>, Option<String>) {
    match form {
        MappedForm::Medicine {
            dosage_form,
            route,
            release_type,
        } => (
            "medicine",
            Some(dosage_form.to_string()),
            Some(route.to_string()),
            Some(release_type.to_string()),
        ),
        MappedForm::Device => ("device", None, None, None),
        MappedForm::Other => ("other", None, None, None),
        MappedForm::Review => ("review", None, None, None),
    }
}

fn user_of(meta: &CommandMeta, what: &str) -> AppResult<UserId> {
    // Drafts and approvals need a person to hold to the four-eyes rule.
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::internal(format!("{what} needs a user")))
}

/// One catalogue record an imported row became (`import_row_records`).
struct RowRecord {
    entity: CatalogueEntity,
    /// The ingredient's place in the row; 1 for every other kind.
    position: i16,
    id: Uuid,
    legacy_code: Option<String>,
    /// The record was already there; nothing was drafted for it.
    linked: bool,
}

/// Finds or drafts the records for a run's rows, inside the drafting transaction.
struct Drafter<'a> {
    conn: &'a mut PgConnection,
    meta: &'a CommandMeta,
    user: UserId,
    created: &'a mut BTreeMap<String, i64>,
}

impl Drafter<'_> {
    fn org(&self) -> Uuid {
        self.meta.organization_id.as_uuid()
    }

    /// Links `known` if there is one, else inserts `draft` through the catalogue store, so
    /// duplicate flags and audit are those of any other draft.
    async fn link_or_draft(
        &mut self,
        known: Option<Uuid>,
        draft: &CatalogueDraft,
        position: i16,
        legacy_code: Option<String>,
    ) -> AppResult<RowRecord> {
        let entity = draft.entity();
        let (id, linked) = match known {
            Some(id) => (id, true),
            None => {
                let record = insert_import_draft(self.conn, self.meta, self.user, draft).await?;
                *self.created.entry(entity.to_string()).or_default() += 1;
                (record.record_ref().uuid(), false)
            }
        };
        Ok(RowRecord {
            entity,
            position,
            id,
            legacy_code,
            linked,
        })
    }

    /// The record with this identity key that is still in use, approved ones first, else
    /// the oldest. Other matches are left to the duplicate flags.
    async fn by_identity(&mut self, entity: CatalogueEntity, key: &str) -> AppResult<Option<Uuid>> {
        let table = match entity {
            CatalogueEntity::Formulation => "formulations",
            CatalogueEntity::Product => "products",
            CatalogueEntity::Sku => "skus",
            other => {
                return Err(AppError::internal(format!(
                    "no identity lookup for {other}"
                )));
            }
        };
        sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT id FROM {table}
             WHERE organization_id = $1 AND identity_key = $2 AND status <> 'inactive'
             ORDER BY status = 'approved' DESC, id LIMIT 1"
        )))
        .bind(self.org())
        .bind(key)
        .fetch_optional(&mut *self.conn)
        .await
        .map_err(db)
    }

    /// A manufacturer row: the record its code became before, else the manufacturer with
    /// the same name, else a new draft (2d.R4a).
    async fn manufacturer(&mut self, code: &str, name: &str) -> AppResult<RowRecord> {
        let known = match self.by_code(CatalogueEntity::Manufacturer, code).await? {
            Some(id) => Some(id),
            None => self.manufacturer_named(name).await?,
        };
        self.manufacturer_or_draft(known, name, Some(code.to_owned()))
            .await
    }

    /// The record an earlier row with this legacy code became.
    async fn by_code(&mut self, entity: CatalogueEntity, code: &str) -> AppResult<Option<Uuid>> {
        sqlx::query_scalar(
            "SELECT record_id FROM import_row_records
             WHERE organization_id = $1 AND entity = $2::catalogue_entity
               AND lower(legacy_code) = lower($3)
             ORDER BY created_at, run_id, row_number LIMIT 1",
        )
        .bind(self.org())
        .bind(entity.as_str())
        .bind(code)
        .fetch_optional(&mut *self.conn)
        .await
        .map_err(db)
    }

    async fn manufacturer_named(&mut self, name: &str) -> AppResult<Option<Uuid>> {
        sqlx::query_scalar(
            "SELECT id FROM manufacturers WHERE organization_id = $1 AND normalized_name = $2",
        )
        .bind(self.org())
        .bind(normalize_name(name))
        .fetch_optional(&mut *self.conn)
        .await
        .map_err(db)
    }

    async fn manufacturer_or_draft(
        &mut self,
        known: Option<Uuid>,
        name: &str,
        code: Option<String>,
    ) -> AppResult<RowRecord> {
        let draft = CatalogueInput::Manufacturer(ManufacturerInput {
            name: name.to_owned(),
            country_code: None,
        })
        .validate()?;
        self.link_or_draft(known, &draft, 1, code).await
    }

    /// A template row: the stock item its code became before, and nothing else; or else its
    /// manufacturer and brand (by name), its product, the stock item and the one unit it is
    /// sold in, each found or drafted. A stock item that was already there keeps the units
    /// it has.
    async fn item(&mut self, item: &ItemCandidate) -> AppResult<Vec<RowRecord>> {
        let code = Some(item.code.clone());
        if let Some(id) = self.by_code(CatalogueEntity::Sku, &item.code).await? {
            return Ok(vec![RowRecord {
                entity: CatalogueEntity::Sku,
                position: 1,
                id,
                legacy_code: code,
                linked: true,
            }]);
        }
        let mut records = Vec::new();
        let mut manufacturer = None;
        if let Some(name) = &item.manufacturer {
            let known = self.manufacturer_named(name).await?;
            let record = self.manufacturer_or_draft(known, name, None).await?;
            manufacturer = Some(ManufacturerId::from_uuid(record.id));
            records.push(record);
        }
        let mut brand = None;
        if let Some(name) = &item.brand {
            // A brand name is one record per manufacturer, or one with none known.
            let known: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM brands
                 WHERE organization_id = $1 AND normalized_name = $2
                   AND manufacturer_id IS NOT DISTINCT FROM $3",
            )
            .bind(self.org())
            .bind(normalize_name(name))
            .bind(manufacturer.map(|m| m.as_uuid()))
            .fetch_optional(&mut *self.conn)
            .await
            .map_err(db)?;
            let draft = brand_draft(name, manufacturer)?;
            let record = self.link_or_draft(known, &draft, 1, None).await?;
            brand = Some(BrandId::from_uuid(record.id));
            records.push(record);
        }
        records.extend(self.product(&item.product, manufacturer, brand).await?);
        let product = records
            .last()
            .map(|r| ProductId::from_uuid(r.id))
            .ok_or_else(|| AppError::internal("an item without its product"))?;
        if item.cold_chain {
            mark_cold_chain(self.conn, self.meta, self.user, product).await?;
        }
        let (new, key) = sku_draft(product, &item.pack)?;
        let known = self.by_identity(CatalogueEntity::Sku, &key).await?;
        let sku = self
            .link_or_draft(known, &CatalogueDraft::Sku(new), 1, code)
            .await?;
        let (sku_id, drafted) = (SkuId::from_uuid(sku.id), !sku.linked);
        records.push(sku);
        if drafted {
            let entity = CatalogueEntity::SkuUom;
            let unit = sale_unit_draft(sku_id, &item.pack)?;
            let unit = insert_unit_of_new_sku(self.conn, self.meta, self.user, &unit).await?;
            *self.created.entry(entity.to_string()).or_default() += 1;
            records.push(RowRecord {
                entity,
                position: 1,
                id: unit.record_ref().uuid(),
                legacy_code: None,
                linked: false,
            });
        }
        Ok(records)
    }

    /// A product-list row: for a medicine its ingredients (by name) and formulation (by
    /// identity), then the product (by identity: shape plus maker or source wording, and
    /// brand), each found or drafted. Returned in that order, the product last.
    async fn product(
        &mut self,
        candidate: &Candidate,
        manufacturer: Option<ManufacturerId>,
        brand: Option<BrandId>,
    ) -> AppResult<Vec<RowRecord>> {
        let mut records = Vec::new();
        let mut formulation = None;
        if let Candidate::Medicine { ingredients, .. } = candidate {
            let mut ids = Vec::with_capacity(ingredients.len());
            for (position, part) in (1_i16..).zip(ingredients) {
                let draft = ingredient_draft(&part.name)?;
                let CatalogueDraft::Ingredient(new) = &draft else {
                    return Err(AppError::internal("an ingredient input made another kind"));
                };
                // Names are unique per organization, so the same name is the same record.
                let known: Option<Uuid> = sqlx::query_scalar(
                    "SELECT id FROM ingredients WHERE organization_id = $1 AND normalized_name = $2",
                )
                .bind(self.org())
                .bind(&new.normalized_name)
                .fetch_optional(&mut *self.conn)
                .await
                .map_err(db)?;
                let record = self.link_or_draft(known, &draft, position, None).await?;
                ids.push(IngredientId::from_uuid(record.id));
                records.push(record);
            }
            let new = formulation_draft(candidate, &ids)?;
            let known = self
                .by_identity(CatalogueEntity::Formulation, &new.identity.key())
                .await?;
            let record = self
                .link_or_draft(known, &CatalogueDraft::Formulation(new), 1, None)
                .await?;
            formulation = Some(FormulationId::from_uuid(record.id));
            records.push(record);
        }
        let (new, key) = branded_product_draft(candidate, formulation, manufacturer, brand)?;
        let known = self.by_identity(CatalogueEntity::Product, &key).await?;
        records.push(
            self.link_or_draft(known, &CatalogueDraft::Product(new), 1, None)
                .await?,
        );
        Ok(records)
    }
}

impl ImportStore for PgDirectory {
    async fn stage(&self, meta: &CommandMeta, run: &NewImportRun) -> AppResult<Staged> {
        let user = user_of(meta, "staging an import")?;
        let org = meta.organization_id.as_uuid();
        let row_count = i32::try_from(run.rows.len()).map_err(AppError::internal)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        // A second caller with the same file waits here for the first to commit, then finds
        // its run below.
        let inserted = sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO import_runs
                (id, organization_id, kind, file_name, sha256, size_bytes, header, row_count,
                 created_by)
             VALUES ($1, $2, $3::import_kind, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (organization_id, kind, sha256) DO NOTHING
             RETURNING {RUN_COLUMNS}"
        )))
        .bind(ImportRunId::new().as_uuid())
        .bind(org)
        .bind(run.kind.as_str())
        .bind(&run.file_name)
        .bind(&run.sha256)
        .bind(run.size_bytes)
        .bind(json!(run.header))
        .bind(row_count)
        .bind(user.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;

        let Some(inserted) = inserted else {
            let existing = sqlx::query(AssertSqlSafe(format!(
                "SELECT {RUN_COLUMNS} FROM import_runs
                 WHERE organization_id = $1 AND kind = $2::import_kind AND sha256 = $3"
            )))
            .bind(org)
            .bind(run.kind.as_str())
            .bind(&run.sha256)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            tx.commit().await.map_err(db)?;
            return Ok(Staged {
                run: run_row(&existing)?,
                created: false,
            });
        };
        let staged = run_row(&inserted)?;

        let rows: Vec<serde_json::Value> = run
            .rows
            .iter()
            .map(|r| json!({ "n": r.row_number, "line": r.line, "cells": r.cells }))
            .collect();
        sqlx::query(
            "INSERT INTO import_rows (organization_id, run_id, row_number, line, raw_cells)
             SELECT $1, $2, (r->>'n')::int, (r->>'line')::int, r->'cells'
             FROM jsonb_array_elements($3) AS r",
        )
        .bind(org)
        .bind(staged.id.as_uuid())
        .bind(serde_json::Value::Array(rows))
        .execute(&mut *tx)
        .await
        .map_err(db)?;

        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "imports.run.staged",
                object_type: "import_run",
                object_id: Some(staged.id.as_uuid()),
                reason: None,
                changes: json!({
                    "kind": staged.kind,
                    "file_name": staged.file_name,
                    "sha256": staged.sha256,
                    "size_bytes": staged.size_bytes,
                    "row_count": staged.row_count,
                }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(Staged {
            run: staged,
            created: true,
        })
    }

    async fn get_run(&self, org: OrganizationId, run: ImportRunId) -> AppResult<Option<ImportRun>> {
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {RUN_COLUMNS} FROM import_runs WHERE organization_id = $1 AND id = $2"
        )))
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.as_ref().map(run_row).transpose()
    }

    async fn list_runs(&self, org: OrganizationId, page: Page) -> AppResult<Paged<ImportRun>> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {RUN_COLUMNS} FROM import_runs
             WHERE organization_id = $1 AND ($2::uuid IS NULL OR id < $2)
             ORDER BY id DESC LIMIT $3"
        )))
        .bind(org.as_uuid())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(run_row).collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_cursor = if more {
            items.last().map(|r| r.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn propose_form_mapping(
        &self,
        meta: &CommandMeta,
        mapping: &NewFormMapping,
    ) -> AppResult<FormMapping> {
        const SCOPE: &str = "imports.form_mappings.create";
        let user = user_of(meta, "proposing a mapping")?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(existing) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(existing);
        }
        let (outcome, dosage_form, route, release_type) = form_columns(mapping.form);
        let row = sqlx::query(AssertSqlSafe(format!(
            "INSERT INTO import_form_mappings
                (id, organization_id, wording_key, wording, outcome, dosage_form, route,
                 release_type, created_by)
             VALUES ($1, $2, $3, $4, $5::form_mapping_outcome, $6::dosage_form,
                     $7::administration_route, $8::release_type, $9)
             RETURNING {MAPPING_COLUMNS}"
        )))
        .bind(FormMappingId::new().as_uuid())
        .bind(meta.organization_id.as_uuid())
        .bind(&mapping.wording_key)
        .bind(&mapping.wording)
        .bind(outcome)
        .bind(dosage_form)
        .bind(route)
        .bind(release_type)
        .bind(user.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((code, name))
                if code == UNIQUE_VIOLATION && name == "import_form_mappings_one_live" =>
            {
                AppError::Duplicate {
                    code: "FORM_MAPPING_EXISTS",
                    message: format!(
                        "\"{}\" already has a mapping; retire it before proposing another",
                        mapping.wording
                    ),
                }
            }
            _ => db(e),
        })?;
        let created = mapping_row(&row)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "imports.form_mapping.proposed",
                object_type: "import_form_mapping",
                object_id: Some(created.id.as_uuid()),
                reason: None,
                changes: json!({ "wording": created.wording, "form": created.form }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &created).await?;
        tx.commit().await.map_err(db)?;
        Ok(created)
    }

    async fn review_form_mapping(
        &self,
        meta: &CommandMeta,
        mapping: FormMappingId,
        expected_version: i32,
        action: FormMappingAction,
    ) -> AppResult<FormMapping> {
        let user = user_of(meta, "reviewing a mapping")?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {MAPPING_COLUMNS} FROM import_form_mappings
             WHERE organization_id = $1 AND id = $2 FOR UPDATE"
        )))
        .bind(meta.organization_id.as_uuid())
        .bind(mapping.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("form mapping"))?;
        let current = mapping_row(&row)?;
        check_version(current.version, expected_version)?;
        decide_mapping_review(&current, user, action)?;
        let (sql, verb) = match action {
            FormMappingAction::Approve => (
                "status = 'approved', approved_by = $3, approved_at = now()",
                "approved",
            ),
            FormMappingAction::Retire => (
                "status = 'retired', retired_by = $3, retired_at = now()",
                "retired",
            ),
        };
        let row = sqlx::query(AssertSqlSafe(format!(
            "UPDATE import_form_mappings SET {sql}, version = version + 1
             WHERE organization_id = $1 AND id = $2
             RETURNING {MAPPING_COLUMNS}"
        )))
        .bind(meta.organization_id.as_uuid())
        .bind(mapping.as_uuid())
        .bind(user.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let updated = mapping_row(&row)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: &format!("imports.form_mapping.{verb}"),
                object_type: "import_form_mapping",
                object_id: Some(updated.id.as_uuid()),
                reason: None,
                changes: json!({ "wording": updated.wording, "status": updated.status }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(updated)
    }

    async fn list_form_mappings(
        &self,
        org: OrganizationId,
        statuses: &[FormMappingStatus],
        page: Page,
    ) -> AppResult<Paged<FormMapping>> {
        let statuses: Vec<&str> = statuses.iter().map(|s| s.as_str()).collect();
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {MAPPING_COLUMNS} FROM import_form_mappings
             WHERE organization_id = $1 AND status::text = ANY($2)
               AND ($3::uuid IS NULL OR id > $3)
             ORDER BY id LIMIT $4"
        )))
        .bind(org.as_uuid())
        .bind(statuses)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(mapping_row)
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_cursor = if more {
            items.last().map(|m| m.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn parse_run(
        &self,
        meta: &CommandMeta,
        run: ImportRunId,
        expected_version: i32,
    ) -> AppResult<ImportRun> {
        let org = meta.organization_id.as_uuid();
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {RUN_COLUMNS} FROM import_runs
             WHERE organization_id = $1 AND id = $2 FOR UPDATE"
        )))
        .bind(org)
        .bind(run.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("import run"))?;
        let current = run_row(&row)?;
        check_version(current.version, expected_version)?;
        decide_parse(&current)?;

        // Approved mappings as of this transaction; one approved later needs another parse.
        let mappings = sqlx::query(AssertSqlSafe(format!(
            "SELECT {MAPPING_COLUMNS} FROM import_form_mappings
             WHERE organization_id = $1 AND status = 'approved'"
        )))
        .bind(org)
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?
        .iter()
        .map(mapping_row)
        .collect::<AppResult<Vec<_>>>()?;
        let rows = sqlx::query(
            "SELECT row_number, line, raw_cells FROM import_rows
             WHERE organization_id = $1 AND run_id = $2 ORDER BY row_number",
        )
        .bind(org)
        .bind(run.as_uuid())
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?
        .iter()
        .map(import_row)
        .collect::<AppResult<Vec<_>>>()?;

        let (results, summary) = parse_rows(current.kind, &current.header, &rows, &mappings)?;

        sqlx::query("DELETE FROM import_row_results WHERE organization_id = $1 AND run_id = $2")
            .bind(org)
            .bind(run.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let results: Vec<serde_json::Value> = rows
            .iter()
            .zip(&results)
            .map(|(row, result)| {
                json!({
                    "n": row.row_number,
                    "candidate": result.candidate,
                    "reasons": result.reasons,
                })
            })
            .collect();
        sqlx::query(
            "INSERT INTO import_row_results (organization_id, run_id, row_number, candidate, reasons)
             SELECT $1, $2, (r->>'n')::int, NULLIF(r->'candidate', 'null'::jsonb),
                    ARRAY(SELECT jsonb_array_elements_text(r->'reasons'))
             FROM jsonb_array_elements($3) AS r",
        )
        .bind(org)
        .bind(run.as_uuid())
        .bind(serde_json::Value::Array(results))
        .execute(&mut *tx)
        .await
        .map_err(db)?;

        let summary_json = serde_json::to_value(&summary).map_err(AppError::internal)?;
        let row = sqlx::query(AssertSqlSafe(format!(
            "UPDATE import_runs
             SET status = 'parsed', parse_summary = $3, version = version + 1, updated_at = now()
             WHERE organization_id = $1 AND id = $2
             RETURNING {RUN_COLUMNS}"
        )))
        .bind(org)
        .bind(run.as_uuid())
        .bind(&summary_json)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let parsed = run_row(&row)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "imports.run.parsed",
                object_type: "import_run",
                object_id: Some(parsed.id.as_uuid()),
                reason: None,
                changes: json!({
                    "candidates": summary.candidates,
                    "in_review": summary.in_review,
                    "mappings_used": mappings.len(),
                }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(parsed)
    }

    async fn request_step(
        &self,
        meta: &CommandMeta,
        run: ImportRunId,
        step: ImportStepKind,
        expected_version: Option<i32>,
    ) -> AppResult<ImportStep> {
        let org = meta.organization_id.as_uuid();
        let scope = format!("imports.run.{step}");
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(asked) = claim::<ImportStep>(&mut tx, meta, &scope).await? {
            // The same step, as it is now.
            return step_by_id(&mut tx, asked.id.as_uuid()).await;
        }
        // Locked, so two requests over one run take turns.
        let current = lock_run(&mut tx, org, run).await?;
        match step {
            ImportStepKind::Draft => {
                let expected = expected_version
                    .ok_or_else(|| AppError::internal("a draft step needs the run version"))?;
                check_version(current.version, expected)?;
                decide_draft(&current)?;
            }
            ImportStepKind::Submit | ImportStepKind::Approve => decide_batch(&current)?,
            ImportStepKind::Link => decide_link(&current)?,
        }
        let queued: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM import_steps WHERE run_id = $1 AND status = 'queued')",
        )
        .bind(run.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        if queued {
            return Err(AppError::Precondition {
                code: "STEP_IN_PROGRESS",
                message: "another step of this import is still running; wait for it to finish"
                    .into(),
            });
        }
        let asked = queue_step(&mut tx, meta, run, step, expected_version).await?;
        complete(&mut tx, meta, &scope, &asked).await?;
        tx.commit().await.map_err(db)?;
        Ok(asked)
    }

    async fn run_step(&self, step: ImportStepId) -> AppResult<ImportStep> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {STEP_COLUMNS}, organization_id, expected_version, session_id, request_id
             FROM import_steps WHERE id = $1 FOR UPDATE"
        )))
        .bind(step.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("import step"))?;
        let asked = step_row(&row)?;
        if asked.status != ImportStepStatus::Queued {
            return Ok(asked);
        }
        let expected_version: Option<i32> = row.try_get("expected_version").map_err(db)?;
        // The worker acts as the person who asked, as the request would have.
        let meta = CommandMeta {
            organization_id: OrganizationId::from_uuid(row.try_get("organization_id").map_err(db)?),
            actor: Actor::User {
                user_id: asked.requested_by,
                session_id: row.try_get("session_id").map_err(db)?,
            },
            request_id: row.try_get("request_id").map_err(db)?,
            idempotency: None,
        };
        // A savepoint: a refused step's work is undone, and the refusal kept.
        let mut work = (&mut *tx).begin().await.map_err(db)?;
        let outcome = match asked.step.batch() {
            None if asked.step == ImportStepKind::Link => link_in(&mut work, &meta, asked.run_id)
                .await
                .and_then(|s| serde_json::to_value(s).map_err(AppError::internal)),
            None => {
                let expected = expected_version
                    .ok_or_else(|| AppError::internal("a draft step without the run version"))?;
                draft_in(&mut work, &meta, asked.run_id, expected)
                    .await
                    .and_then(|s| serde_json::to_value(s).map_err(AppError::internal))
            }
            Some(action) => review_in(&mut work, &meta, asked.run_id, action)
                .await
                .and_then(|r| serde_json::to_value(r).map_err(AppError::internal)),
        };
        let finished = match outcome {
            Ok(result) => {
                work.commit().await.map_err(db)?;
                let done = finish_step(&mut tx, step.as_uuid(), Ok(result)).await?;
                queue_next(&mut tx, &meta, &done).await?;
                done
            }
            Err(error) => {
                let Some(refused) = step_error(&error) else {
                    return Err(error);
                };
                work.rollback().await.map_err(db)?;
                finish_step(&mut tx, step.as_uuid(), Err(&refused)).await?
            }
        };
        tx.commit().await.map_err(db)?;
        Ok(finished)
    }

    async fn fail_step(&self, step: ImportStepId, error: &StepError) -> AppResult<ImportStep> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let failed = finish_step(&mut tx, step.as_uuid(), Err(error)).await?;
        tx.commit().await.map_err(db)?;
        Ok(failed)
    }

    async fn get_step(
        &self,
        org: OrganizationId,
        run: ImportRunId,
        step: ImportStepId,
    ) -> AppResult<Option<ImportStep>> {
        let row = sqlx::query(AssertSqlSafe(format!(
            "SELECT {STEP_COLUMNS} FROM import_steps
             WHERE organization_id = $1 AND run_id = $2 AND id = $3"
        )))
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(step.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?;
        row.as_ref().map(step_row).transpose()
    }

    async fn list_steps(
        &self,
        org: OrganizationId,
        run: ImportRunId,
        page: Page,
    ) -> AppResult<Paged<ImportStep>> {
        if self.get_run(org, run).await?.is_none() {
            return Err(AppError::NotFound("import run"));
        }
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {STEP_COLUMNS} FROM import_steps
             WHERE organization_id = $1 AND run_id = $2 AND ($3::uuid IS NULL OR id < $3)
             ORDER BY id DESC LIMIT $4"
        )))
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(step_row).collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_cursor = if more {
            items.last().map(|s| s.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn list_rows(
        &self,
        org: OrganizationId,
        run: ImportRunId,
        page: RowPage,
    ) -> AppResult<Option<ImportRows>> {
        if self.get_run(org, run).await?.is_none() {
            return Ok(None);
        }
        let rows = sqlx::query(
            "SELECT r.row_number, r.line, r.raw_cells,
                    x.row_number IS NOT NULL AS parsed, x.candidate, x.reasons
             FROM import_rows r
             LEFT JOIN import_row_results x
               ON x.run_id = r.run_id AND x.row_number = r.row_number
             WHERE r.organization_id = $1 AND r.run_id = $2 AND r.row_number > $3
               AND ($5::text IS NULL OR $5 = ANY(x.reasons))
             ORDER BY r.row_number LIMIT $4",
        )
        .bind(org.as_uuid())
        .bind(run.as_uuid())
        .bind(page.after.unwrap_or(0))
        .bind(i64::from(page.limit) + 1)
        .bind(page.reason.map(ReviewReason::as_str))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(staged_row).collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        let next_after = if more {
            items.last().map(|r| r.row_number)
        } else {
            None
        };
        Ok(Some(ImportRows { items, next_after }))
    }
}

/// Drafts from a parsed run inside the step's transaction (see `ImportStore::run_step`).
async fn draft_in(
    tx: &mut PgConnection,
    meta: &CommandMeta,
    run: ImportRunId,
    expected_version: i32,
) -> AppResult<DraftSummary> {
    let user = user_of(meta, "drafting from an import")?;
    let org = meta.organization_id.as_uuid();
    let current = lock_run(tx, org, run).await?;
    check_version(current.version, expected_version)?;
    decide_draft(&current)?;

    let candidates = sqlx::query(
        "SELECT row_number, candidate FROM import_row_results
             WHERE organization_id = $1 AND run_id = $2 AND candidate IS NOT NULL
             ORDER BY row_number",
    )
    .bind(org)
    .bind(run.as_uuid())
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    let mut summary = DraftSummary {
        in_review: i64::from(current.row_count)
            - i64::try_from(candidates.len()).map_err(AppError::internal)?,
        ..DraftSummary::default()
    };
    let mut drafter = Drafter {
        conn: &mut *tx,
        meta,
        user,
        created: &mut summary.created,
    };
    let mut drafted = Vec::new();
    for row in &candidates {
        let row_number: i32 = row.try_get("row_number").map_err(db)?;
        let candidate: serde_json::Value = row.try_get("candidate").map_err(db)?;
        let candidate: Candidate = serde_json::from_value(candidate).map_err(AppError::internal)?;
        let records = match (&candidate, current.kind) {
            (Candidate::Manufacturer { code, name }, ImportKind::ManufacturerList) => {
                vec![drafter.manufacturer(code, name).await?]
            }
            (Candidate::Item(item), ImportKind::ProductTemplate) => drafter.item(item).await?,
            (Candidate::Manufacturer { .. } | Candidate::Item(_), _)
            | (_, ImportKind::ManufacturerList | ImportKind::ProductTemplate) => {
                return Err(AppError::internal(format!(
                    "row {row_number} does not fit a {} run",
                    current.kind
                )));
            }
            _ => drafter.product(&candidate, None, None).await?,
        };
        // The row's own record (manufacturer, product or stock item) comes last, but for
        // the unit drafted with a stock item.
        let main = records
            .iter()
            .rfind(|r| r.entity != CatalogueEntity::SkuUom)
            .ok_or_else(|| AppError::internal("a drafted row with no record"))?;
        if main.linked {
            summary.linked += 1;
        } else {
            summary.drafted += 1;
        }
        for record in &records {
            sqlx::query(
                "INSERT INTO import_row_records
                        (organization_id, run_id, row_number, entity, position, record_id,
                         legacy_code, linked_existing)
                     VALUES ($1, $2, $3, $4::catalogue_entity, $5, $6, $7, $8)",
            )
            .bind(org)
            .bind(run.as_uuid())
            .bind(row_number)
            .bind(record.entity.as_str())
            .bind(record.position)
            .bind(record.id)
            .bind(record.legacy_code.as_deref())
            .bind(record.linked)
            .execute(&mut *drafter.conn)
            .await
            .map_err(db)?;
            if !record.linked {
                drafted.push(RecordRef::new(record.entity, record.id));
            }
        }
    }

    let summary_json = serde_json::to_value(&summary).map_err(AppError::internal)?;
    let row = sqlx::query(AssertSqlSafe(format!(
        "UPDATE import_runs
             SET status = 'drafted', draft_summary = $3, version = version + 1, updated_at = now()
             WHERE organization_id = $1 AND id = $2
             RETURNING {RUN_COLUMNS}"
    )))
    .bind(org)
    .bind(run.as_uuid())
    .bind(&summary_json)
    .fetch_one(&mut *tx)
    .await
    .map_err(db)?;
    let after = run_row(&row)?;
    audit_meta(
        tx,
        meta,
        AuditEntry {
            action: "imports.run.drafted",
            object_type: "import_run",
            object_id: Some(after.id.as_uuid()),
            reason: None,
            changes: summary_json,
        },
    )
    .await?;
    // Last, since it holds up everyone else adding to the catalogue until the commit.
    flag_drafted(tx, meta.organization_id, &drafted).await?;
    Ok(summary)
}

/// Takes a batch step over a run's drafts inside the step's transaction (see
/// `ImportStore::run_step`).
async fn review_in(
    tx: &mut PgConnection,
    meta: &CommandMeta,
    run: ImportRunId,
    action: BatchAction,
) -> AppResult<BatchReview> {
    let user = user_of(meta, "reviewing an import's records")?;
    let org = meta.organization_id.as_uuid();
    // Locked, so two batches over one run take turns.
    decide_batch(&lock_run(tx, org, run).await?)?;

    // Only what this run drafted: linked records have their own makers and review.
    // Parents first, so a record's parents are approved before it is tried.
    let records: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT entity::text, record_id FROM import_row_records
             WHERE organization_id = $1 AND run_id = $2 AND NOT linked_existing
             ORDER BY CASE entity WHEN 'manufacturer' THEN 1 WHEN 'brand' THEN 2
                                  WHEN 'ingredient' THEN 3 WHEN 'formulation' THEN 4
                                  WHEN 'product' THEN 5 WHEN 'sku' THEN 6 ELSE 7 END,
                      row_number, position",
    )
    .bind(org)
    .bind(run.as_uuid())
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;
    let request = ReviewRequest {
        actor: user,
        action: action.review_action(),
        comment: None,
    };
    let mut done = BatchReview {
        run_id: run,
        action,
        reviewed: BTreeMap::new(),
        already: 0,
        left_out: Vec::new(),
    };
    for (entity, id) in records {
        let entity: CatalogueEntity = entity.parse().map_err(AppError::internal)?;
        let table = match entity {
            CatalogueEntity::Manufacturer => "manufacturers",
            CatalogueEntity::Brand => "brands",
            CatalogueEntity::Ingredient => "ingredients",
            CatalogueEntity::Formulation => "formulations",
            CatalogueEntity::Product => "products",
            CatalogueEntity::Sku => "skus",
            CatalogueEntity::SkuUom => "sku_uoms",
            other => {
                return Err(AppError::internal(format!(
                    "an import does not draft {other}"
                )));
            }
        };
        let status: String = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT status::text FROM {table} WHERE organization_id = $1 AND id = $2"
        )))
        .bind(org)
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let past = match action {
            BatchAction::Submit => status == "in_review" || status == "approved",
            BatchAction::Approve => status == "approved",
        };
        if past {
            done.already += 1;
            continue;
        }
        // A savepoint per record: one refused record is undone alone.
        let mut step = (&mut *tx).begin().await.map_err(db)?;
        match apply_review(&mut step, meta, user, RecordRef::new(entity, id), &request).await {
            Ok(_) => {
                step.commit().await.map_err(db)?;
                *done.reviewed.entry(entity.to_string()).or_default() += 1;
            }
            Err(error) => {
                let Some(code) = left_out_code(&error) else {
                    return Err(error);
                };
                step.rollback().await.map_err(db)?;
                done.left_out.push(LeftOut {
                    entity,
                    record_id: id,
                    code: code.to_owned(),
                    message: error.to_string(),
                });
            }
        }
    }

    audit_meta(
        tx,
        meta,
        AuditEntry {
            action: match action {
                BatchAction::Submit => "imports.run.submitted",
                BatchAction::Approve => "imports.run.approved",
            },
            object_type: "import_run",
            object_id: Some(run.as_uuid()),
            reason: None,
            changes: json!({
                "reviewed": done.reviewed,
                "already": done.already,
                "left_out": done.left_out.len(),
            }),
        },
    )
    .await?;
    Ok(done)
}

/// Links a run's stock items to the suppliers its rows name, inside the step's transaction
/// (see `ImportStore::run_step`).
async fn link_in(
    tx: &mut PgConnection,
    meta: &CommandMeta,
    run: ImportRunId,
) -> AppResult<LinkSummary> {
    let user = user_of(meta, "linking suppliers")?;
    let org = meta.organization_id.as_uuid();
    decide_link(&lock_run(tx, org, run).await?)?;

    // Suppliers by the name they are compared on; two with one name are not chosen between.
    let mut suppliers: HashMap<String, Vec<(Uuid, bool)>> = HashMap::new();
    let all: Vec<(Uuid, String, bool)> =
        sqlx::query_as("SELECT id, name, active FROM suppliers WHERE organization_id = $1")
            .bind(org)
            .fetch_all(&mut *tx)
            .await
            .map_err(db)?;
    for (id, name, active) in all {
        suppliers
            .entry(name_key(&name))
            .or_default()
            .push((id, active));
    }
    let rows: Vec<(i32, i32, serde_json::Value, Uuid)> = sqlx::query_as(
        "SELECT r.row_number, r.line, x.candidate, k.record_id
         FROM import_rows r
         JOIN import_row_results x ON x.run_id = r.run_id AND x.row_number = r.row_number
         JOIN import_row_records k
           ON k.run_id = r.run_id AND k.row_number = r.row_number AND k.entity = 'sku'
         WHERE r.organization_id = $1 AND r.run_id = $2
         ORDER BY r.row_number",
    )
    .bind(org)
    .bind(run.as_uuid())
    .fetch_all(&mut *tx)
    .await
    .map_err(db)?;

    let mut done = LinkSummary {
        run_id: run,
        linked: 0,
        already: 0,
        without_supplier: 0,
        not_linked: Vec::new(),
    };
    for (row_number, line, candidate, sku) in rows {
        let candidate: Candidate = serde_json::from_value(candidate).map_err(AppError::internal)?;
        let Candidate::Item(item) = candidate else {
            return Err(AppError::internal(format!(
                "row {row_number} is not a template row"
            )));
        };
        let Some(name) = item.supplier else {
            done.without_supplier += 1;
            continue;
        };
        let named = suppliers
            .get(&name_key(&name))
            .map_or(&[][..], Vec::as_slice);
        let active: Vec<Uuid> = named.iter().filter(|s| s.1).map(|s| s.0).collect();
        let refused = match active.as_slice() {
            [supplier] => {
                // A savepoint per row: one refused link is undone alone.
                let mut step = (&mut *tx).begin().await.map_err(db)?;
                let unit = &item.pack.sale_unit;
                match link_item(&mut step, meta, user, *supplier, sku, unit).await {
                    Ok(new) => {
                        step.commit().await.map_err(db)?;
                        *(if new {
                            &mut done.linked
                        } else {
                            &mut done.already
                        }) += 1;
                        continue;
                    }
                    Err(
                        AppError::Precondition { code, message }
                        | AppError::InvalidValue { code, message, .. },
                    ) => {
                        step.rollback().await.map_err(db)?;
                        (code, message)
                    }
                    Err(error) => return Err(error),
                }
            }
            [] if named.is_empty() => (
                "SUPPLIER_NOT_FOUND",
                "no supplier has this name; add it, or load the supplier list first".into(),
            ),
            [] => (
                "SUPPLIER_INACTIVE",
                "the supplier with this name is no longer active".into(),
            ),
            _ => (
                "SUPPLIER_AMBIGUOUS",
                "several suppliers have this name; link this item by hand".into(),
            ),
        };
        done.not_linked.push(NotLinked {
            row_number,
            line,
            code: item.code,
            supplier: name,
            reason: refused.0.to_owned(),
            message: refused.1,
        });
    }

    audit_meta(
        tx,
        meta,
        AuditEntry {
            action: "imports.run.linked",
            object_type: "import_run",
            object_id: Some(run.as_uuid()),
            reason: None,
            changes: json!({
                "linked": done.linked,
                "already": done.already,
                "without_supplier": done.without_supplier,
                "not_linked": done.not_linked.len(),
            }),
        },
    )
    .await?;
    Ok(done)
}

/// Adds the stock item to the supplier unless the supplier has it already, in use or
/// stopped by a person (`false`). Preferred unless another supplier is.
async fn link_item(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    supplier: Uuid,
    sku: Uuid,
    unit: &str,
) -> AppResult<bool> {
    let (there, preferred): (bool, bool) = sqlx::query_as(
        "SELECT COALESCE(bool_or(supplier_id = $2), false),
                COALESCE(bool_or(preferred AND active), false)
         FROM supplier_items WHERE organization_id = $1 AND sku_id = $3 AND unit_code = $4",
    )
    .bind(meta.organization_id.as_uuid())
    .bind(supplier)
    .bind(sku)
    .bind(unit)
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    if there {
        return Ok(false);
    }
    let item = NewSupplierItem {
        supplier: SupplierId::from_uuid(supplier),
        sku: SkuId::from_uuid(sku),
        unit: UnitCode::parse("unit_code", unit)?,
        supplier_item_code: None,
        preferred: !preferred,
    };
    insert_item(conn, meta, user, &item).await?;
    Ok(true)
}

fn import_row(row: &PgRow) -> AppResult<ImportRow> {
    let cells: serde_json::Value = row.try_get("raw_cells").map_err(db)?;
    Ok(ImportRow {
        row_number: row.try_get("row_number").map_err(db)?,
        line: row.try_get("line").map_err(db)?,
        cells: serde_json::from_value(cells).map_err(AppError::internal)?,
    })
}

fn staged_row(row: &PgRow) -> AppResult<StagedRow> {
    let raw = import_row(row)?;
    let parsed: bool = row.try_get("parsed").map_err(db)?;
    let result = if parsed {
        let candidate: Option<serde_json::Value> = row.try_get("candidate").map_err(db)?;
        let reasons: Vec<String> = row.try_get("reasons").map_err(db)?;
        Some(RowResult {
            candidate: candidate
                .map(serde_json::from_value)
                .transpose()
                .map_err(AppError::internal)?,
            reasons: reasons
                .iter()
                .map(|r| r.parse().map_err(AppError::internal))
                .collect::<AppResult<Vec<_>>>()?,
        })
    } else {
        None
    };
    Ok(StagedRow {
        row_number: raw.row_number,
        line: raw.line,
        cells: raw.cells,
        result,
    })
}
