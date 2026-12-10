//! Write-off store (plan `finance` phase 8.4): request, four-eyes approval that posts and
//! matches, rejection, withdrawal, reversal that re-opens the invoices, evidence.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::finance::NewMatch;
use medina_application::ports::vat_relief::VatRelief;
use medina_application::ports::write_offs::{
    Evidence, NewEvidence, NewWriteOff, WriteOff, WriteOffFilter, WriteOffLine, WriteOffStep,
    WriteOffStore,
};
use medina_application::write_offs::evidence_limit;
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::document_code;
use medina_domain::finance::money::Money;
use medina_domain::finance::write_off::{MAX_EVIDENCE, WriteOffStatus};
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, FinanceLineId, FinanceMatchId, OrganizationId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::credit_rules::enqueue_customer_rules;
use super::finance::{match_in, parse_money, post_in, refused, reverse_in, unmatch_in, user};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db, peek,
};
use super::vat_relief::reliefs_of;

const CREATE_SCOPE: &str = "finance.write_off.create";

fn write_off_db(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, c)) if c == "write_offs_four_eyes" => AppError::SelfApproval,
        Some((_, c)) if c == "write_offs_fixed" => {
            AppError::InvalidState("the write-off can't change in its current status".into())
        }
        _ => refused(e, "write-off, customer, invoice or account"),
    }
}

const SELECT: &str = "SELECT w.id, w.status::text AS status_text, w.year, w.number,
        w.customer_id, c.code AS customer_code, c.name AS customer_name, w.branch_id, w.reason,
        w.amount::text AS amount_text, w.requested_by, ru.display_name AS requested_by_name,
        w.requested_at, w.decided_by, du.display_name AS decided_by_name, w.decided_at,
        w.decision_comment, w.write_off_date, w.entry_id, w.reversed_by, w.reversed_at,
        w.reverse_reason, w.reversal_entry_id, w.version
    FROM write_offs w
    JOIN customers c ON c.id = w.customer_id
    JOIN users ru ON ru.id = w.requested_by
    LEFT JOIN users du ON du.id = w.decided_by";

fn money_of(r: &PgRow, column: &str) -> AppResult<Money> {
    parse_money(&r.try_get::<String, _>(column).map_err(db)?)
}

async fn lines_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<WriteOffLine>> {
    sqlx::query(
        "SELECT l.line_no, l.debit_line_id, l.document, l.amount::text AS amount_text,
                oi.balance_due::text AS due_text
         FROM write_off_lines l
         LEFT JOIN finance_open_items oi ON oi.line_id = l.debit_line_id
         WHERE l.write_off_id = $1 ORDER BY l.line_no",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        let due: Option<String> = r.try_get("due_text").map_err(db)?;
        Ok(WriteOffLine {
            line_no: r.try_get("line_no").map_err(db)?,
            debit_line_id: FinanceLineId::from_uuid(r.try_get("debit_line_id").map_err(db)?),
            document: r.try_get("document").map_err(db)?,
            amount: money_of(r, "amount_text")?,
            balance_due: due.as_deref().map(parse_money).transpose()?,
        })
    })
    .collect()
}

async fn evidence_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Evidence>> {
    sqlx::query(
        "SELECT e.id, e.file_name, e.content_type, e.size_bytes, e.uploaded_by,
                u.display_name AS uploaded_by_name, e.uploaded_at
         FROM write_off_evidence e JOIN users u ON u.id = e.uploaded_by
         WHERE e.write_off_id = $1 ORDER BY e.uploaded_at, e.id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(evidence_row)
    .collect()
}

fn evidence_row(r: &PgRow) -> AppResult<Evidence> {
    Ok(Evidence {
        id: r.try_get("id").map_err(db)?,
        file_name: r.try_get("file_name").map_err(db)?,
        content_type: r.try_get("content_type").map_err(db)?,
        size_bytes: r.try_get("size_bytes").map_err(db)?,
        uploaded_by: UserId::from_uuid(r.try_get("uploaded_by").map_err(db)?),
        uploaded_by_name: r.try_get("uploaded_by_name").map_err(db)?,
        uploaded_at: r.try_get("uploaded_at").map_err(db)?,
    })
}

fn row(
    r: &PgRow,
    lines: Vec<WriteOffLine>,
    evidence: Vec<Evidence>,
    relief: Vec<VatRelief>,
) -> AppResult<WriteOff> {
    let year: Option<i16> = r.try_get("year").map_err(db)?;
    let number: Option<i64> = r.try_get("number").map_err(db)?;
    let status: String = r.try_get("status_text").map_err(db)?;
    Ok(WriteOff {
        id: r.try_get("id").map_err(db)?,
        code: year
            .zip(number)
            .map(|(y, n)| document_code("WO", i32::from(y), n)),
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_code: r.try_get("customer_code").map_err(db)?,
        customer_name: r.try_get("customer_name").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        reason: r.try_get("reason").map_err(db)?,
        amount: money_of(r, "amount_text")?,
        status: status.parse().map_err(AppError::internal)?,
        requested_by: UserId::from_uuid(r.try_get("requested_by").map_err(db)?),
        requested_by_name: r.try_get("requested_by_name").map_err(db)?,
        requested_at: r.try_get("requested_at").map_err(db)?,
        decided_by: r
            .try_get::<Option<Uuid>, _>("decided_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        decided_by_name: r.try_get("decided_by_name").map_err(db)?,
        decided_at: r.try_get("decided_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        write_off_date: r.try_get("write_off_date").map_err(db)?,
        entry_id: r
            .try_get::<Option<Uuid>, _>("entry_id")
            .map_err(db)?
            .map(FinanceEntryId::from_uuid),
        reversed_by: r
            .try_get::<Option<Uuid>, _>("reversed_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        reversed_at: r.try_get("reversed_at").map_err(db)?,
        reverse_reason: r.try_get("reverse_reason").map_err(db)?,
        reversal_entry_id: r
            .try_get::<Option<Uuid>, _>("reversal_entry_id")
            .map_err(db)?
            .map(FinanceEntryId::from_uuid),
        lines,
        evidence,
        relief,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<WriteOff>> {
    let Some(r) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE w.organization_id = $1 AND w.id = $2"
    )))
    .bind(org.as_uuid())
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let lines = lines_of(conn, id).await?;
    let evidence = evidence_of(conn, id).await?;
    let relief = reliefs_of(conn, id).await?;
    row(&r, lines, evidence, relief).map(Some)
}

async fn must_load(conn: &mut PgConnection, org: OrganizationId, id: Uuid) -> AppResult<WriteOff> {
    load(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("write-off"))
}

/// Locks the write-off and checks its version: its status, customer and entry.
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
    expected_version: Option<i32>,
) -> AppResult<(WriteOffStatus, CustomerId, Option<Uuid>, Uuid)> {
    let r = sqlx::query(
        "SELECT status::text AS status_text, customer_id, entry_id, requested_by, version
         FROM write_offs WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("write-off"))?;
    if let Some(v) = expected_version {
        check_version(r.try_get("version").map_err(db)?, v)?;
    }
    let status: String = r.try_get("status_text").map_err(db)?;
    Ok((
        status.parse().map_err(AppError::internal)?,
        CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        r.try_get("entry_id").map_err(db)?,
        r.try_get("requested_by").map_err(db)?,
    ))
}

fn wrong_status(status: WriteOffStatus, step: &str) -> AppError {
    AppError::InvalidState(format!("a {status} write-off can't be {step}"))
}

async fn audit(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: Uuid,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "write_off",
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

/// Posts an approved write-off: numbered, posted, each invoice matched after checking, under
/// the open items' lock, that the amount is still due.
async fn post(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    id: Uuid,
    customer: CustomerId,
    entry: &medina_domain::finance::entry::EntryDraft,
    comment: Option<&str>,
) -> AppResult<()> {
    let org = meta.organization_id;
    let approver = user(meta)?;
    let lines = lines_of(conn, id).await?;
    let ids: Vec<Uuid> = lines.iter().map(|l| l.debit_line_id.as_uuid()).collect();
    let dues: std::collections::BTreeMap<Uuid, String> = sqlx::query(
        "SELECT line_id, balance_due::text AS due_text FROM finance_open_items
         WHERE organization_id = $1 AND line_id = ANY($2) ORDER BY line_id FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok((
            r.try_get("line_id").map_err(db)?,
            r.try_get("due_text").map_err(db)?,
        ))
    })
    .collect::<AppResult<_>>()?;
    for l in &lines {
        let due = match dues.get(&l.debit_line_id.as_uuid()) {
            Some(d) => parse_money(d)?,
            None => Money::ZERO,
        };
        if l.amount > due {
            return Err(AppError::Precondition {
                code: "WRITE_OFF_EXCEEDS_DUE",
                message: format!(
                    "{} now has {due} due, less than the {} to write off: reject this one and \
                     ask again",
                    l.document, l.amount
                ),
            });
        }
    }
    let year = entry.date.year();
    let number: i64 = sqlx::query_scalar("SELECT next_finance_number($1, 'WO', $2)")
        .bind(org.as_uuid())
        .bind(year)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    let code = document_code("WO", year, number);
    let mut posted = entry.clone();
    posted.description = Some(match &entry.description {
        Some(d) => format!("{code}: {d}"),
        None => code.clone(),
    });
    let entry_id = post_in(conn, meta, &posted, None).await?;
    // The entry's receivable credits, in the order of the write-off's lines.
    let credits: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM finance_lines WHERE entry_id = $1 AND customer_id IS NOT NULL
         ORDER BY line_no",
    )
    .bind(entry_id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    if credits.len() != lines.len() {
        return Err(AppError::internal(
            "write-off entry lines do not match its invoices",
        ));
    }
    for (l, credit) in lines.iter().zip(&credits) {
        match_in(
            conn,
            meta,
            &NewMatch {
                debit_line: l.debit_line_id,
                credit_line: FinanceLineId::from_uuid(*credit),
                amount: l.amount,
            },
        )
        .await?;
        sqlx::query(
            "UPDATE write_off_lines SET credit_line_id = $3 WHERE write_off_id = $1 AND line_no = $2",
        )
        .bind(id)
        .bind(l.line_no)
        .bind(credit)
        .execute(&mut *conn)
        .await
        .map_err(write_off_db)?;
    }
    sqlx::query(
        "UPDATE write_offs
         SET status = 'posted', decided_by = $2, decided_at = now(), decision_comment = $3,
             write_off_date = $4, year = $5, number = $6, entry_id = $7, version = version + 1
         WHERE id = $1",
    )
    .bind(id)
    .bind(approver.as_uuid())
    .bind(comment)
    .bind(entry.date)
    .bind(i16::try_from(year).map_err(AppError::internal)?)
    .bind(number)
    .bind(entry_id.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(write_off_db)?;
    enqueue_customer_rules(conn, org, customer, "write_off", id).await?;
    audit(
        conn,
        meta,
        "finance.write_off_posted",
        id,
        comment,
        json!({"code": code, "entry_id": entry_id.as_uuid()}),
    )
    .await
}

impl WriteOffStore for PgDirectory {
    async fn replayed_write_off(&self, meta: &CommandMeta) -> AppResult<Option<WriteOff>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        match peek::<Uuid>(&mut conn, meta, CREATE_SCOPE).await? {
            None => Ok(None),
            Some(id) => load(&mut conn, meta.organization_id, id).await,
        }
    }

    async fn create_write_off(&self, meta: &CommandMeta, new: &NewWriteOff) -> AppResult<WriteOff> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<Uuid>(&mut tx, meta, CREATE_SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let requester = user(meta)?;
                sqlx::query(
                    "INSERT INTO write_offs (id, organization_id, customer_id, branch_id, reason,
                         amount, requested_by)
                     VALUES ($1, $2, $3, $4, $5, $6::numeric, $7)",
                )
                .bind(new.id)
                .bind(org.as_uuid())
                .bind(new.customer.as_uuid())
                .bind(new.branch.as_uuid())
                .bind(&new.reason)
                .bind(new.amount.to_string())
                .bind(requester.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(write_off_db)?;
                for (i, l) in new.lines.iter().enumerate() {
                    sqlx::query(
                        "INSERT INTO write_off_lines (write_off_id, line_no, organization_id,
                             debit_line_id, document, amount)
                         VALUES ($1, $2, $3, $4, $5, $6::numeric)",
                    )
                    .bind(new.id)
                    .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
                    .bind(org.as_uuid())
                    .bind(l.debit_line_id.as_uuid())
                    .bind(&l.document)
                    .bind(l.amount.to_string())
                    .execute(&mut *tx)
                    .await
                    .map_err(write_off_db)?;
                }
                audit(
                    &mut tx,
                    meta,
                    "finance.write_off_requested",
                    new.id,
                    Some(&new.reason),
                    json!({"customer_id": new.customer.as_uuid(),
                           "amount": new.amount.to_string(),
                           "lines": new.lines.iter().map(|l| json!({
                               "line_id": l.debit_line_id.as_uuid(), "document": l.document,
                               "amount": l.amount.to_string()})).collect::<Vec<_>>()}),
                )
                .await?;
                complete(&mut tx, meta, CREATE_SCOPE, &new.id).await?;
                new.id
            }
        };
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(write_off_db)?;
        Ok(saved)
    }

    async fn step_write_off(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: WriteOffStep<'_>,
    ) -> AppResult<WriteOff> {
        const SCOPE: &str = "finance.write_off.step";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let actor = user(meta)?;
            let (status, customer, _, _) = lock(&mut tx, org, id, Some(expected_version)).await?;
            if status != WriteOffStatus::Requested {
                let step = match step {
                    WriteOffStep::Approve { .. } => "approved",
                    WriteOffStep::Reject { .. } => "rejected",
                    WriteOffStep::Withdraw { .. } => "withdrawn",
                };
                return Err(wrong_status(status, step));
            }
            match step {
                WriteOffStep::Approve { entry, comment } => {
                    let entry = entry.ok_or_else(|| wrong_status(status, "approved"))?;
                    post(&mut tx, meta, id, customer, entry, comment).await?;
                }
                WriteOffStep::Reject { comment } => {
                    sqlx::query(
                        "UPDATE write_offs
                         SET status = 'rejected', decided_by = $2, decided_at = now(),
                             decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(write_off_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "finance.write_off_rejected",
                        id,
                        Some(comment),
                        json!({}),
                    )
                    .await?;
                }
                WriteOffStep::Withdraw { comment } => {
                    sqlx::query(
                        "UPDATE write_offs
                         SET status = 'withdrawn', decided_by = $2, decided_at = now(),
                             decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(write_off_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "finance.write_off_withdrawn",
                        id,
                        comment,
                        json!({}),
                    )
                    .await?;
                }
            }
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(write_off_db)?;
        Ok(saved)
    }

    async fn reverse_write_off(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        date: Date,
        reason: &str,
    ) -> AppResult<WriteOff> {
        const SCOPE: &str = "finance.write_off.reverse";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let reverser = user(meta)?;
            let (status, customer, entry, _) =
                lock(&mut tx, org, id, Some(expected_version)).await?;
            let (WriteOffStatus::Posted, Some(entry)) = (status, entry) else {
                return Err(wrong_status(status, "reversed"));
            };
            // Undo each invoice's match, then post the mirror: the invoices are open again.
            let matches: Vec<Uuid> = sqlx::query_scalar(
                "SELECT m.id FROM finance_matches m
                 JOIN write_off_lines l ON l.credit_line_id = m.credit_line_id
                 WHERE l.write_off_id = $1 AND m.undone_at IS NULL ORDER BY m.id",
            )
            .bind(id)
            .fetch_all(&mut *tx)
            .await
            .map_err(db)?;
            for m in &matches {
                unmatch_in(&mut tx, meta, FinanceMatchId::from_uuid(*m), reason).await?;
            }
            let reversal = reverse_in(
                &mut tx,
                meta,
                FinanceEntryId::from_uuid(entry),
                date,
                reason,
            )
            .await?;
            // The ledger's trigger marked it reversed; name who and why.
            sqlx::query(
                "UPDATE write_offs SET reversed_by = $2, reverse_reason = $3 WHERE id = $1",
            )
            .bind(id)
            .bind(reverser.as_uuid())
            .bind(reason)
            .execute(&mut *tx)
            .await
            .map_err(write_off_db)?;
            enqueue_customer_rules(&mut tx, org, customer, "write_off_reversal", id).await?;
            audit(
                &mut tx,
                meta,
                "finance.write_off_reversed",
                id,
                Some(reason),
                json!({"reversal_entry_id": reversal.as_uuid(), "date": date.to_string(),
                       "undone": matches}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(write_off_db)?;
        Ok(saved)
    }

    async fn add_evidence(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        evidence: &NewEvidence,
    ) -> AppResult<WriteOff> {
        let org = meta.organization_id;
        let uploader = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let (status, _, _, _) = lock(&mut tx, org, id, None).await?;
        if !matches!(status, WriteOffStatus::Requested | WriteOffStatus::Posted) {
            return Err(wrong_status(status, "given more evidence"));
        }
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM write_off_evidence WHERE write_off_id = $1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
        if count >= MAX_EVIDENCE as i64 {
            return Err(evidence_limit());
        }
        let evidence_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO write_off_evidence (id, organization_id, write_off_id, file_name,
                 content_type, size_bytes, body, uploaded_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(evidence_id)
        .bind(org.as_uuid())
        .bind(id)
        .bind(&evidence.file_name)
        .bind(evidence.content_type)
        .bind(i32::try_from(evidence.body.len()).map_err(AppError::internal)?)
        .bind(&evidence.body)
        .bind(uploader.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(write_off_db)?;
        audit(
            &mut tx,
            meta,
            "finance.write_off_evidence_added",
            id,
            None,
            json!({"evidence_id": evidence_id, "file_name": evidence.file_name,
                   "content_type": evidence.content_type, "size_bytes": evidence.body.len()}),
        )
        .await?;
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(write_off_db)?;
        Ok(saved)
    }

    async fn evidence_content(
        &self,
        organization: OrganizationId,
        id: Uuid,
        evidence: Uuid,
    ) -> AppResult<Option<(Evidence, Vec<u8>)>> {
        let Some(r) = sqlx::query(
            "SELECT e.id, e.file_name, e.content_type, e.size_bytes, e.uploaded_by,
                    u.display_name AS uploaded_by_name, e.uploaded_at, e.body
             FROM write_off_evidence e JOIN users u ON u.id = e.uploaded_by
             WHERE e.organization_id = $1 AND e.write_off_id = $2 AND e.id = $3",
        )
        .bind(organization.as_uuid())
        .bind(id)
        .bind(evidence)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        else {
            return Ok(None);
        };
        Ok(Some((evidence_row(&r)?, r.try_get("body").map_err(db)?)))
    }

    async fn get_write_off(
        &self,
        organization: OrganizationId,
        id: Uuid,
    ) -> AppResult<Option<WriteOff>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id).await
    }

    async fn list_write_offs(
        &self,
        organization: OrganizationId,
        filter: &WriteOffFilter,
        page: Page,
    ) -> AppResult<Paged<WriteOff>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} WHERE w.organization_id = $1
               AND ($2::uuid IS NULL OR w.customer_id = $2)
               AND ($3::text IS NULL OR w.status::text = $3)
               AND ($4::uuid IS NULL OR w.id < $4)
             ORDER BY w.id DESC LIMIT $5"
        )))
        .bind(organization.as_uuid())
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(filter.status.map(|s| s.as_str()))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let more = rows.len() > page.limit as usize;
        let mut items = Vec::with_capacity(rows.len().min(page.limit as usize));
        for r in rows.iter().take(page.limit as usize) {
            let id: Uuid = r.try_get("id").map_err(db)?;
            let lines = lines_of(&mut conn, id).await?;
            let evidence = evidence_of(&mut conn, id).await?;
            let relief = reliefs_of(&mut conn, id).await?;
            items.push(row(r, lines, evidence, relief)?);
        }
        let next_cursor = if more {
            items.last().map(|w| w.id)
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }
}
