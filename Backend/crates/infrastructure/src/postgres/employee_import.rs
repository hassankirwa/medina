//! Employee list import runs (kind `employees`): the people a file invites.

use std::collections::BTreeMap;

use medina_application::AppResult;
use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::employee_import::{
    EmployeeApplyAction, EmployeeImportRun, EmployeeImportStore, EmployeeImportSummary,
    EmployeeRowOutcome, KnownEmployee, NewEmployeeImport,
};
use medina_application::ports::store::InviteMember;
use medina_domain::sales::customers::name_key;
use medina_domain::shared::ids::{ListImportRunId, OrganizationId, UserId};
use sqlx::{PgConnection, Row};

use super::PgDirectory;
use super::identity::{insert_invitation, membership_status};
use super::list_import::{self, Begin, Kind};
use super::support::db;

const KIND: Kind = Kind {
    name: "employees",
    noun: "employee import",
    scope: "users.import.apply",
    checked: "identity.member.import_checked",
    applied: "identity.member.import_applied",
};

async fn members(conn: &mut PgConnection, org: OrganizationId) -> AppResult<Vec<KnownEmployee>> {
    sqlx::query(
        "SELECT u.id, u.email, u.display_name, m.status::text AS status
         FROM memberships m JOIN users u ON u.id = m.user_id
         WHERE m.organization_id = $1 ORDER BY m.id",
    )
    .bind(org.as_uuid())
    .fetch_all(conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(KnownEmployee {
            id: UserId::from_uuid(r.try_get("id").map_err(db)?),
            email: r.try_get("email").map_err(db)?,
            name: r.try_get("display_name").map_err(db)?,
            status: membership_status(r.try_get("status").map_err(db)?)?,
        })
    })
    .collect()
}

/// People given access after the file was compared, so `known` does not hold them.
struct Since {
    emails: BTreeMap<String, String>,
    names: BTreeMap<String, String>,
}

impl Since {
    fn reason(&self, invite: &InviteMember) -> Option<String> {
        if let Some(name) = self.emails.get(&invite.email.to_lowercase()) {
            return Some(format!("{name} already has access; it is not changed"));
        }
        self.names
            .get(&name_key(&invite.display_name))
            .map(|email| format!("{email}, added since the check, has the same name"))
    }
}

impl EmployeeImportStore for PgDirectory {
    async fn known_employees(&self, organization: OrganizationId) -> AppResult<Vec<KnownEmployee>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        members(&mut conn, organization).await
    }

    async fn save_employee_import(
        &self,
        meta: &CommandMeta,
        run: &NewEmployeeImport,
    ) -> AppResult<EmployeeImportRun> {
        list_import::save(&self.pool, meta, &KIND, run).await
    }

    async fn get_employee_import(
        &self,
        organization: OrganizationId,
        id: ListImportRunId,
    ) -> AppResult<Option<EmployeeImportRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        list_import::load_run(&mut conn, organization, KIND.name, id, false).await
    }

    async fn list_employee_imports(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> AppResult<Paged<EmployeeImportSummary>> {
        list_import::list(&self.pool, organization, &KIND, page).await
    }

    async fn apply_employee_import(
        &self,
        meta: &CommandMeta,
        id: ListImportRunId,
        known: &[KnownEmployee],
        actions: &[EmployeeApplyAction],
    ) -> AppResult<EmployeeImportRun> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let mut run: EmployeeImportRun =
            match list_import::begin(&mut tx, meta, &KIND, id, actions.len()).await? {
                Begin::Apply(run) => run,
                Begin::Done(run) => {
                    tx.commit().await.map_err(db)?;
                    return Ok(run);
                }
            };
        let mut added = members(&mut tx, meta.organization_id).await?;
        added.retain(|m| !known.iter().any(|k| k.id == m.id));
        let since = Since {
            emails: added
                .iter()
                .map(|m| (m.email.to_lowercase(), m.name.clone()))
                .collect(),
            names: added
                .iter()
                .map(|m| (name_key(&m.name), m.email.clone()))
                .filter(|(key, _)| !key.is_empty())
                .collect(),
        };
        let mut created = 0u32;
        for (row, action) in run.rows.iter_mut().zip(actions) {
            row.outcome = Some(match action {
                EmployeeApplyAction::Skip { reason } => EmployeeRowOutcome::Skipped {
                    reason: reason.clone(),
                },
                EmployeeApplyAction::Invite(invite) => match since.reason(invite) {
                    Some(reason) => EmployeeRowOutcome::Skipped { reason },
                    None => {
                        let user_id = insert_invitation(
                            &mut tx,
                            meta,
                            invite,
                            Some(id.as_uuid()),
                            self.login_emails,
                        )
                        .await?;
                        created += 1;
                        EmployeeRowOutcome::Created { user_id }
                    }
                },
            });
        }
        let applied = list_import::finish(&mut tx, meta, &KIND, &run, created).await?;
        tx.commit().await.map_err(db)?;
        Ok(applied)
    }
}
