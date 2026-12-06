//! Governed settings store (ADR 0007): proposals, their steps, and the version in force.

use medina_application::context::CommandMeta;
use medina_application::ports::settings::{
    NewProposal, ProposalChanges, ProposalPage, ProposalStep, SettingProposal, SettingsStore,
};
use medina_application::{AppError, AppResult};
use medina_domain::settings::{ProposalAction, ProposalStatus, SettingKey};
use medina_domain::shared::ids::{OrganizationId, SettingProposalId, UserId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{AssertSqlSafe, PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

const COLUMNS: &str = "id, key, number, status::text AS status, value, comment, created_by, \
     created_at, updated_by, updated_at, submitted_by, submitted_at, decided_by, decided_at, \
     decision_comment, effective_from, replaces_id, version";

const OBJECT: &str = "setting_proposal";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("settings are changed by a signed-in person".into()))
}

fn proposal_row(row: &PgRow) -> AppResult<SettingProposal> {
    let key: String = row.try_get("key").map_err(db)?;
    let status: String = row.try_get("status").map_err(db)?;
    let user = |c: &str| -> AppResult<Option<UserId>> {
        let id: Option<Uuid> = row.try_get(c).map_err(db)?;
        Ok(id.map(UserId::from_uuid))
    };
    let replaces: Option<Uuid> = row.try_get("replaces_id").map_err(db)?;
    Ok(SettingProposal {
        id: SettingProposalId::from_uuid(row.try_get("id").map_err(db)?),
        key: key.parse().map_err(AppError::internal)?,
        number: row.try_get("number").map_err(db)?,
        status: status.parse().map_err(AppError::internal)?,
        value: row.try_get("value").map_err(db)?,
        comment: row.try_get("comment").map_err(db)?,
        created_by: UserId::from_uuid(row.try_get("created_by").map_err(db)?),
        created_at: row.try_get("created_at").map_err(db)?,
        updated_by: UserId::from_uuid(row.try_get("updated_by").map_err(db)?),
        updated_at: row.try_get("updated_at").map_err(db)?,
        submitted_by: user("submitted_by")?,
        submitted_at: row.try_get("submitted_at").map_err(db)?,
        decided_by: user("decided_by")?,
        decided_at: row.try_get("decided_at").map_err(db)?,
        decision_comment: row.try_get("decision_comment").map_err(db)?,
        effective_from: row.try_get("effective_from").map_err(db)?,
        replaces_id: replaces.map(SettingProposalId::from_uuid),
        version: row.try_get("version").map_err(db)?,
    })
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SettingProposalId,
    lock: bool,
) -> AppResult<Option<SettingProposal>> {
    let lock = if lock { " FOR UPDATE" } else { "" };
    sqlx::query(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM setting_proposals WHERE organization_id = $1 AND id = $2{lock}"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(proposal_row)
    .transpose()
}

pub(super) async fn effective_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    key: SettingKey,
) -> AppResult<Option<SettingProposal>> {
    sqlx::query(AssertSqlSafe(format!(
        "SELECT {COLUMNS} FROM setting_proposals
         WHERE organization_id = $1 AND key = $2 AND status = 'approved'
         ORDER BY effective_from DESC, number DESC LIMIT 1"
    )))
    .bind(org.as_uuid())
    .bind(key.as_str())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(proposal_row)
    .transpose()
}

fn pending_conflict(key: SettingKey) -> AppError {
    AppError::Precondition {
        code: "PROPOSAL_PENDING",
        message: format!(
            "a change to the {key} settings is already under way; edit, decide or withdraw it \
             first"
        ),
    }
}

/// Everyone who drafted, edited or submitted the proposal.
async fn makers(
    conn: &mut PgConnection,
    org: OrganizationId,
    p: &SettingProposal,
) -> AppResult<Vec<UserId>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT actor_user_id FROM audit_events
         WHERE organization_id = $1 AND object_type = $2 AND object_id = $3
           AND action = ANY($4) AND actor_user_id IS NOT NULL",
    )
    .bind(org.as_uuid())
    .bind(OBJECT)
    .bind(p.id.as_uuid())
    .bind(
        ["created", "updated", "submitted"]
            .map(|s| format!("settings.proposal.{s}"))
            .to_vec(),
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut makers: Vec<UserId> = ids.into_iter().map(UserId::from_uuid).collect();
    makers.push(p.created_by);
    makers.push(p.updated_by);
    makers.extend(p.submitted_by);
    Ok(makers)
}

fn past(action: ProposalAction) -> &'static str {
    match action {
        ProposalAction::Submit => "submitted",
        ProposalAction::Approve => "approved",
        ProposalAction::Reject => "rejected",
        ProposalAction::Withdraw => "withdrawn",
    }
}

impl SettingsStore for PgDirectory {
    async fn create_proposal(
        &self,
        meta: &CommandMeta,
        new: &NewProposal,
    ) -> AppResult<SettingProposal> {
        const SCOPE: &str = "settings.proposal.create";
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(p) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(p);
        }
        let number: i32 = sqlx::query_scalar(
            "INSERT INTO setting_proposal_numbers (organization_id, key, last_number)
             VALUES ($1, $2, 1)
             ON CONFLICT (organization_id, key)
             DO UPDATE SET last_number = setting_proposal_numbers.last_number + 1
             RETURNING last_number",
        )
        .bind(org.as_uuid())
        .bind(new.key.as_str())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let id = SettingProposalId::new();
        sqlx::query(
            "INSERT INTO setting_proposals (id, organization_id, key, number, value, comment,
                 created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $7)",
        )
        .bind(id.as_uuid())
        .bind(org.as_uuid())
        .bind(new.key.as_str())
        .bind(number)
        .bind(&new.value)
        .bind(&new.comment)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((c, name)) if c == UNIQUE_VIOLATION && name == "setting_proposals_one_pending" => {
                pending_conflict(new.key)
            }
            _ => db(e),
        })?;
        let p = load(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("setting proposal vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "settings.proposal.created",
                object_type: OBJECT,
                object_id: Some(id.as_uuid()),
                reason: Some(&p.comment),
                changes: json!({"key": p.key, "number": p.number, "after": p.value}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &p).await?;
        tx.commit().await.map_err(db)?;
        Ok(p)
    }

    async fn update_proposal(
        &self,
        meta: &CommandMeta,
        id: SettingProposalId,
        expected_version: i32,
        changes: &ProposalChanges,
    ) -> AppResult<SettingProposal> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("setting proposal"))?;
        check_version(before.version, expected_version)?;
        if before.status != ProposalStatus::Draft {
            return Err(AppError::InvalidState(format!(
                "proposal {} is {}; only a draft is edited",
                before.number, before.status
            )));
        }
        sqlx::query(
            "UPDATE setting_proposals SET value = COALESCE($3, value),
                 comment = COALESCE($4, comment), updated_by = $5, updated_at = now(),
                 version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(changes.value.as_ref())
        .bind(changes.comment.as_deref())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = load(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("setting proposal vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "settings.proposal.updated",
                object_type: OBJECT,
                object_id: Some(id.as_uuid()),
                reason: Some(&after.comment),
                changes: json!({
                    "key": after.key, "number": after.number,
                    "before": before.value, "after": after.value,
                    "comment_before": before.comment, "version": after.version,
                }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn step_proposal(
        &self,
        meta: &CommandMeta,
        id: SettingProposalId,
        step: &ProposalStep,
    ) -> AppResult<SettingProposal> {
        let scope = format!("settings.proposal.{}", step.action);
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(p) = claim(&mut tx, meta, &scope).await? {
            return Ok(p);
        }
        let before = load(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("setting proposal"))?;
        let next = step.action.next(before.status).ok_or_else(|| {
            AppError::InvalidState(format!(
                "proposal {} is {}; it cannot be {}",
                before.number,
                before.status,
                past(step.action)
            ))
        })?;
        // Four eyes (ADR 0007, ADR 0009): no maker decides their own proposal.
        if step.action.is_decision() && makers(&mut tx, org, &before).await?.contains(&user) {
            return Err(AppError::SelfApproval);
        }
        let replaces = if step.action == ProposalAction::Approve {
            effective_in(&mut tx, org, before.key).await?.map(|p| p.id)
        } else {
            None
        };
        let query = match step.action {
            ProposalAction::Submit => {
                "UPDATE setting_proposals SET status = $3::setting_proposal_status,
                     submitted_by = $4, submitted_at = now(), version = version + 1
                 WHERE organization_id = $1 AND id = $2"
            }
            ProposalAction::Approve => {
                "UPDATE setting_proposals SET status = $3::setting_proposal_status,
                     decided_by = $4, decided_at = now(), decision_comment = $5,
                     effective_from = now(), replaces_id = $6, version = version + 1
                 WHERE organization_id = $1 AND id = $2"
            }
            ProposalAction::Reject | ProposalAction::Withdraw => {
                "UPDATE setting_proposals SET status = $3::setting_proposal_status,
                     decided_by = $4, decided_at = now(), decision_comment = $5,
                     version = version + 1
                 WHERE organization_id = $1 AND id = $2"
            }
        };
        let mut q = sqlx::query(query)
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(next.as_str())
            .bind(user.as_uuid());
        if step.action != ProposalAction::Submit {
            q = q.bind(step.comment.as_deref());
        }
        if step.action == ProposalAction::Approve {
            q = q.bind(replaces.map(|r| r.as_uuid()));
        }
        q.execute(&mut *tx).await.map_err(db)?;
        let after = load(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("setting proposal vanished"))?;
        let mut changes = json!({
            "key": after.key, "number": after.number, "from": before.status, "to": next,
        });
        if step.action == ProposalAction::Approve {
            changes["value"] = after.value.clone();
            changes["replaces_id"] = json!(replaces);
        }
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: &format!("settings.proposal.{}", past(step.action)),
                object_type: OBJECT,
                object_id: Some(id.as_uuid()),
                reason: step.comment.as_deref(),
                changes,
            },
        )
        .await?;
        complete(&mut tx, meta, &scope, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn get_proposal(
        &self,
        organization: OrganizationId,
        id: SettingProposalId,
    ) -> AppResult<Option<SettingProposal>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id, false).await
    }

    async fn effective(
        &self,
        organization: OrganizationId,
        key: SettingKey,
    ) -> AppResult<Option<SettingProposal>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        effective_in(&mut conn, organization, key).await
    }

    async fn pending(
        &self,
        organization: OrganizationId,
        key: SettingKey,
    ) -> AppResult<Vec<SettingProposal>> {
        sqlx::query(AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM setting_proposals
             WHERE organization_id = $1 AND key = $2 AND status IN ('draft', 'submitted')
             ORDER BY number"
        )))
        .bind(organization.as_uuid())
        .bind(key.as_str())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(proposal_row)
        .collect()
    }

    async fn history(
        &self,
        organization: OrganizationId,
        key: SettingKey,
        before: Option<SettingProposalId>,
        limit: u32,
    ) -> AppResult<ProposalPage> {
        let rows = sqlx::query(AssertSqlSafe(format!(
            "SELECT {COLUMNS} FROM setting_proposals
             WHERE organization_id = $1 AND key = $2
               AND ($3::uuid IS NULL OR number < (SELECT number FROM setting_proposals
                                                  WHERE organization_id = $1 AND id = $3))
             ORDER BY number DESC LIMIT $4"
        )))
        .bind(organization.as_uuid())
        .bind(key.as_str())
        .bind(before.map(|b| b.as_uuid()))
        .bind(i64::from(limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(proposal_row)
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > limit as usize;
        items.truncate(limit as usize);
        let next_before = if more {
            items.last().map(|p| p.id)
        } else {
            None
        };
        Ok(ProposalPage { items, next_before })
    }
}
