//! Shared transaction helpers: error mapping, audit events and idempotency claims.

use medina_application::AppError;
use medina_application::context::{Actor, CommandMeta};
use medina_domain::shared::ids::{AuditEventId, OrganizationId};
use serde::Serialize;
use serde::de::DeserializeOwned;
use sqlx::PgConnection;
use uuid::Uuid;

/// Postgres SQLSTATE values we translate into business errors.
pub(crate) const UNIQUE_VIOLATION: &str = "23505";
pub(crate) const FOREIGN_KEY_VIOLATION: &str = "23503";

/// Constraint name and SQLSTATE of a database error, if any.
pub(crate) fn constraint(e: &sqlx::Error) -> Option<(String, String)> {
    let db = e.as_database_error()?;
    Some((db.code()?.into_owned(), db.constraint()?.to_owned()))
}

/// Unexpected database failure: logged in full, returned as a generic internal error.
pub(crate) fn db(e: sqlx::Error) -> AppError {
    tracing::error!(error = %e, "database error");
    AppError::internal("database error")
}

pub(crate) struct AuditEntry<'a> {
    pub action: &'a str,
    pub object_type: &'a str,
    pub object_id: Option<Uuid>,
    pub reason: Option<&'a str>,
    pub changes: serde_json::Value,
}

/// Append an audit event inside the caller's transaction.
pub(crate) async fn audit(
    conn: &mut PgConnection,
    org: OrganizationId,
    actor: &Actor,
    request_id: Option<&str>,
    entry: AuditEntry<'_>,
) -> Result<(), AppError> {
    let (actor_type, user_id, label, session) = match actor {
        Actor::User {
            user_id,
            session_id,
        } => ("user", Some(user_id.as_uuid()), None, session_id.as_deref()),
        Actor::OperatorCli { label } => ("operator_cli", None, Some(label.as_str()), None),
        Actor::Service { label } => ("service", None, Some(label.as_str()), None),
    };
    sqlx::query(
        "INSERT INTO audit_events
            (id, organization_id, actor_type, actor_user_id, actor_label, session_id,
             action, object_type, object_id, reason, changes, request_id)
         VALUES ($1, $2, $3::actor_type, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(AuditEventId::new().as_uuid())
    .bind(org.as_uuid())
    .bind(actor_type)
    .bind(user_id)
    .bind(label)
    .bind(session)
    .bind(entry.action)
    .bind(entry.object_type)
    .bind(entry.object_id)
    .bind(entry.reason)
    .bind(entry.changes)
    .bind(request_id)
    .execute(conn)
    .await
    .map_err(db)?;
    Ok(())
}

pub(crate) async fn audit_meta(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    entry: AuditEntry<'_>,
) -> Result<(), AppError> {
    audit(
        conn,
        meta.organization_id,
        &meta.actor,
        meta.request_id.as_deref(),
        entry,
    )
    .await
}

/// Outcome of claiming an idempotency key.
pub(crate) enum Claim<T> {
    /// First use (or no key supplied): perform the command, then call [`complete`].
    Fresh,
    /// Already completed: return this result without doing anything.
    Replay(T),
}

/// Claim `meta.idempotency` for `scope` inside the command's transaction.
///
/// A concurrent request with the same key blocks on the primary key until this
/// transaction ends, then replays the committed result (or proceeds if it rolled back).
pub(crate) async fn claim<T: DeserializeOwned>(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    scope: &str,
) -> Result<Claim<T>, AppError> {
    let Some(key) = &meta.idempotency else {
        return Ok(Claim::Fresh);
    };
    let actor = meta.actor.user_id().map(|u| u.as_uuid());
    let inserted = sqlx::query(
        "INSERT INTO idempotency_records (organization_id, scope, key, request_hash, actor_user_id)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT DO NOTHING",
    )
    .bind(meta.organization_id.as_uuid())
    .bind(scope)
    .bind(&key.key)
    .bind(&key.request_hash)
    .bind(actor)
    .execute(&mut *conn)
    .await
    .map_err(db)?
    .rows_affected();
    if inserted == 1 {
        return Ok(Claim::Fresh);
    }

    let (hash, stored_actor, response): (String, Option<Uuid>, Option<serde_json::Value>) =
        sqlx::query_as(
            "SELECT request_hash, actor_user_id, response FROM idempotency_records
         WHERE organization_id = $1 AND scope = $2 AND key = $3",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(scope)
        .bind(&key.key)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    // A key belongs to one actor: another user reusing it must not see their result.
    if hash != key.request_hash || stored_actor != actor {
        return Err(AppError::IdempotencyConflict);
    }
    let response =
        response.ok_or_else(|| AppError::internal("idempotency record without response"))?;
    serde_json::from_value(response)
        .map(Claim::Replay)
        .map_err(AppError::internal)
}

/// The stored result of `meta.idempotency` in `scope`, read without claiming the key: `None`
/// when no key was sent, the key is unused, or its command has not finished. Same checks as
/// [`claim`]: another actor's key, or another request under the key, is a conflict.
pub(crate) async fn peek<T: DeserializeOwned>(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    scope: &str,
) -> Result<Option<T>, AppError> {
    let Some(key) = &meta.idempotency else {
        return Ok(None);
    };
    let actor = meta.actor.user_id().map(|u| u.as_uuid());
    let found: Option<(String, Option<Uuid>, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT request_hash, actor_user_id, response FROM idempotency_records
         WHERE organization_id = $1 AND scope = $2 AND key = $3",
    )
    .bind(meta.organization_id.as_uuid())
    .bind(scope)
    .bind(&key.key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let Some((hash, stored_actor, response)) = found else {
        return Ok(None);
    };
    if hash != key.request_hash || stored_actor != actor {
        return Err(AppError::IdempotencyConflict);
    }
    response
        .map(|r| serde_json::from_value(r).map_err(AppError::internal))
        .transpose()
}

/// Store the command's result against its idempotency key (same transaction).
pub(crate) async fn complete<T: Serialize>(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    scope: &str,
    result: &T,
) -> Result<(), AppError> {
    let Some(key) = &meta.idempotency else {
        return Ok(());
    };
    let response = serde_json::to_value(result).map_err(AppError::internal)?;
    sqlx::query(
        "UPDATE idempotency_records SET response = $4, completed_at = now()
         WHERE organization_id = $1 AND scope = $2 AND key = $3",
    )
    .bind(meta.organization_id.as_uuid())
    .bind(scope)
    .bind(&key.key)
    .bind(response)
    .execute(conn)
    .await
    .map_err(db)?;
    Ok(())
}

/// Fail with `VersionConflict` unless the locked row is at the expected version.
pub(crate) fn check_version(current: i32, expected: i32) -> Result<(), AppError> {
    if current == expected {
        Ok(())
    } else {
        Err(AppError::VersionConflict)
    }
}
