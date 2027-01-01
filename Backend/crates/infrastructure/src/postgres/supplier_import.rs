//! Supplier list import runs (kind `suppliers`): the suppliers a file creates.

use std::collections::BTreeMap;

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::procurement::NewSupplier;
use medina_application::ports::supplier_import::{
    ImportedSupplier, KnownSupplier, NewSupplierImport, SupplierApplyAction, SupplierImportRun,
    SupplierImportStore, SupplierImportSummary, SupplierRowOutcome,
};
use medina_application::{AppError, AppResult};
use medina_domain::organization::Code;
use medina_domain::sales::customers::name_key;
use medina_domain::shared::ids::{ListImportRunId, OrganizationId, SupplierId};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::list_import::{self, Begin, Kind};
use super::procurement::insert_supplier;
use super::support::db;

const KIND: Kind = Kind {
    name: "suppliers",
    noun: "supplier import",
    scope: "procurement.supplier.import.apply",
    checked: "procurement.supplier.import_checked",
    applied: "procurement.supplier.import_applied",
};

/// The next free `SUP-0001`, after the highest such code in use. The caller holds the
/// organization's supplier import lock.
async fn next_code(conn: &mut PgConnection, org: OrganizationId) -> AppResult<Code> {
    let next: i64 = sqlx::query_scalar(
        "SELECT COALESCE(max(substring(code FROM 5)::bigint), 0) + 1 FROM suppliers
         WHERE organization_id = $1 AND code ~ '^SUP-[0-9]{1,9}$'",
    )
    .bind(org.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    Code::parse("code", &format!("SUP-{next:04}")).map_err(AppError::internal)
}

/// Suppliers added after `known` was read (another import, or by hand): name key to code.
async fn added_since(
    conn: &mut PgConnection,
    org: OrganizationId,
    known: &[KnownSupplier],
) -> AppResult<BTreeMap<String, String>> {
    let ids: Vec<Uuid> = known.iter().map(|k| k.id.as_uuid()).collect();
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, code FROM suppliers WHERE organization_id = $1 AND id <> ALL($2)",
    )
    .bind(org.as_uuid())
    .bind(ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    Ok(rows
        .into_iter()
        .map(|(name, code)| (name_key(&name), code))
        .filter(|(key, _)| !key.is_empty())
        .collect())
}

/// Creates one row's supplier, or says why not.
async fn create(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    id: ListImportRunId,
    since: &BTreeMap<String, String>,
    s: &ImportedSupplier,
) -> AppResult<SupplierRowOutcome> {
    let org = meta.organization_id;
    if let Some(code) = since.get(&name_key(&s.name)) {
        return Ok(SupplierRowOutcome::Skipped {
            reason: format!("{code}, added since the check, has the same name"),
        });
    }
    let code = match &s.code {
        Some(code) => {
            let taken: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM suppliers WHERE organization_id = $1 AND code = $2)",
            )
            .bind(org.as_uuid())
            .bind(code.as_str())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
            if taken {
                return Ok(SupplierRowOutcome::Skipped {
                    reason: format!("already in Medina as {}", code.as_str()),
                });
            }
            code.clone()
        }
        None => next_code(&mut *conn, org).await?,
    };
    let new = NewSupplier {
        code,
        name: s.name.clone(),
        payment_terms_days: s.payment_terms_days,
        synthetic: false,
        contacts: s.contacts.clone(),
    };
    let supplier = insert_supplier(conn, meta, &new, s.active, Some(id.as_uuid())).await?;
    Ok(SupplierRowOutcome::Created {
        supplier_id: supplier.id,
        code: supplier.code,
    })
}

impl SupplierImportStore for PgDirectory {
    async fn known_suppliers(&self, organization: OrganizationId) -> AppResult<Vec<KnownSupplier>> {
        sqlx::query("SELECT id, code, name FROM suppliers WHERE organization_id = $1 ORDER BY code")
            .bind(organization.as_uuid())
            .fetch_all(&self.pool)
            .await
            .map_err(db)?
            .iter()
            .map(|r| {
                Ok(KnownSupplier {
                    id: SupplierId::from_uuid(r.try_get("id").map_err(db)?),
                    code: r.try_get("code").map_err(db)?,
                    name: r.try_get("name").map_err(db)?,
                })
            })
            .collect()
    }

    async fn save_supplier_import(
        &self,
        meta: &CommandMeta,
        run: &NewSupplierImport,
    ) -> AppResult<SupplierImportRun> {
        list_import::save(&self.pool, meta, &KIND, run).await
    }

    async fn get_supplier_import(
        &self,
        organization: OrganizationId,
        id: ListImportRunId,
    ) -> AppResult<Option<SupplierImportRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        list_import::load_run(&mut conn, organization, KIND.name, id, false).await
    }

    async fn list_supplier_imports(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> AppResult<Paged<SupplierImportSummary>> {
        list_import::list(&self.pool, organization, &KIND, page).await
    }

    async fn apply_supplier_import(
        &self,
        meta: &CommandMeta,
        id: ListImportRunId,
        known: &[KnownSupplier],
        actions: &[SupplierApplyAction],
    ) -> AppResult<SupplierImportRun> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let mut run: SupplierImportRun =
            match list_import::begin(&mut tx, meta, &KIND, id, actions.len()).await? {
                Begin::Apply(run) => run,
                Begin::Done(run) => {
                    tx.commit().await.map_err(db)?;
                    return Ok(run);
                }
            };
        let since = added_since(&mut tx, meta.organization_id, known).await?;

        // Rows with a code of their own first, so a code given to another row is never one
        // the file uses further down.
        let mut created = 0u32;
        for given in [false, true] {
            for (row, action) in run.rows.iter_mut().zip(actions) {
                match action {
                    SupplierApplyAction::Create(s) if s.code.is_none() == given => {
                        let outcome = create(&mut tx, meta, id, &since, s).await?;
                        if matches!(outcome, SupplierRowOutcome::Created { .. }) {
                            created += 1;
                        }
                        row.outcome = Some(outcome);
                    }
                    SupplierApplyAction::Create(_) => {}
                    SupplierApplyAction::Skip { reason } => {
                        row.outcome = Some(SupplierRowOutcome::Skipped {
                            reason: reason.clone(),
                        });
                    }
                }
            }
        }
        let applied = list_import::finish(&mut tx, meta, &KIND, &run, created).await?;
        tx.commit().await.map_err(db)?;
        Ok(applied)
    }
}
