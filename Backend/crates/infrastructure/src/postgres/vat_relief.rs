//! VAT bad-debt relief store (finance gaps G4): request under the write-off's lock, four-eyes
//! approval that posts VR-YYYY-NNNNN, rejection, withdrawal, KRA's refund or refusal.

use medina_application::context::CommandMeta;
use medina_application::ports::vat_relief::{
    NewVatRelief, ReliefBasis, VatRelief, VatReliefLine, VatReliefStep, VatReliefStore,
};
use medina_application::vat_relief::live_claim;
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::{EntryDraft, document_code};
use medina_domain::finance::vat_relief::VatReliefStatus;
use medina_domain::shared::ids::{FinanceEntryId, OrganizationId, UserId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::finance::{parse_money, post_in, refused, reverse_in, user};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db, peek,
};

const CREATE_SCOPE: &str = "finance.vat_relief.create";
const STEP_SCOPE: &str = "finance.vat_relief.step";

fn relief_db(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, c)) if c == "vat_relief_four_eyes" => AppError::SelfApproval,
        Some((_, c)) if c == "vat_relief_live_idx" => live_claim(),
        Some((_, c)) if c == "vat_relief_fixed" => {
            AppError::InvalidState("the claim can't change in its current status".into())
        }
        _ => refused(e, "VAT relief claim, write-off or account"),
    }
}

const SELECT: &str = "SELECT v.id, v.write_off_id, v.ground, v.note, v.amount::text AS amount_text,
        v.status::text AS status_text, v.requested_by, ru.display_name AS requested_by_name,
        v.requested_at, du.display_name AS decided_by_name, v.decided_at, v.decision_comment,
        v.year, v.number, v.entry_id, ou.display_name AS outcome_by_name, v.outcome_at,
        v.outcome_note, v.outcome_entry_id, v.version
    FROM vat_relief_claims v
    JOIN users ru ON ru.id = v.requested_by
    LEFT JOIN users du ON du.id = v.decided_by
    LEFT JOIN users ou ON ou.id = v.outcome_by";

fn money_of(r: &PgRow, column: &str) -> AppResult<medina_domain::finance::money::Money> {
    parse_money(&r.try_get::<String, _>(column).map_err(db)?)
}

async fn lines_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<VatReliefLine>> {
    sqlx::query(
        "SELECT line_no, document, invoice_date, invoice_gross::text AS gross_text,
                invoice_vat::text AS vat_text, written_off::text AS written_text,
                vat::text AS relief_text
         FROM vat_relief_lines WHERE claim_id = $1 ORDER BY line_no",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(VatReliefLine {
            basis: ReliefBasis {
                line_no: r.try_get("line_no").map_err(db)?,
                document: r.try_get("document").map_err(db)?,
                invoice_date: r.try_get("invoice_date").map_err(db)?,
                invoice_gross: money_of(r, "gross_text")?,
                invoice_vat: money_of(r, "vat_text")?,
                written_off: money_of(r, "written_text")?,
            },
            vat: money_of(r, "relief_text")?,
        })
    })
    .collect()
}

fn row(r: &PgRow, lines: Vec<VatReliefLine>) -> AppResult<VatRelief> {
    let year: Option<i16> = r.try_get("year").map_err(db)?;
    let number: Option<i64> = r.try_get("number").map_err(db)?;
    let status: String = r.try_get("status_text").map_err(db)?;
    let ground: String = r.try_get("ground").map_err(db)?;
    let entry = |c: &str| -> AppResult<Option<FinanceEntryId>> {
        Ok(r.try_get::<Option<Uuid>, _>(c)
            .map_err(db)?
            .map(FinanceEntryId::from_uuid))
    };
    Ok(VatRelief {
        id: r.try_get("id").map_err(db)?,
        write_off_id: r.try_get("write_off_id").map_err(db)?,
        code: year
            .zip(number)
            .map(|(y, n)| document_code("VR", i32::from(y), n)),
        ground: ground.parse().map_err(AppError::internal)?,
        note: r.try_get("note").map_err(db)?,
        amount: money_of(r, "amount_text")?,
        status: status.parse().map_err(AppError::internal)?,
        requested_by: UserId::from_uuid(r.try_get("requested_by").map_err(db)?),
        requested_by_name: r.try_get("requested_by_name").map_err(db)?,
        requested_at: r.try_get("requested_at").map_err(db)?,
        decided_by_name: r.try_get("decided_by_name").map_err(db)?,
        decided_at: r.try_get("decided_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        entry_id: entry("entry_id")?,
        outcome_by_name: r.try_get("outcome_by_name").map_err(db)?,
        outcome_at: r.try_get("outcome_at").map_err(db)?,
        outcome_note: r.try_get("outcome_note").map_err(db)?,
        outcome_entry_id: entry("outcome_entry_id")?,
        lines,
        version: r.try_get("version").map_err(db)?,
    })
}

/// A write-off's claims, newest first.
pub(crate) async fn reliefs_of(
    conn: &mut PgConnection,
    write_off: Uuid,
) -> AppResult<Vec<VatRelief>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE v.write_off_id = $1 ORDER BY v.requested_at DESC, v.id DESC"
    )))
    .bind(write_off)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut out = Vec::with_capacity(rows.len());
    for r in &rows {
        let id: Uuid = r.try_get("id").map_err(db)?;
        let lines = lines_of(conn, id).await?;
        out.push(row(r, lines)?);
    }
    Ok(out)
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<VatRelief>> {
    let Some(r) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE v.organization_id = $1 AND v.id = $2"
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
    row(&r, lines).map(Some)
}

async fn must_load(conn: &mut PgConnection, org: OrganizationId, id: Uuid) -> AppResult<VatRelief> {
    load(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("VAT relief claim"))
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
            object_type: "vat_relief_claim",
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

fn wrong_status(status: VatReliefStatus, step: &str) -> AppError {
    AppError::InvalidState(format!("a {status} VAT relief claim can't be {step}"))
}

/// Posts `entry` with its description led by `code`.
async fn post_coded(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    entry: &EntryDraft,
    code: &str,
) -> AppResult<FinanceEntryId> {
    let mut posted = entry.clone();
    posted.description = Some(match &entry.description {
        Some(d) => format!("{code}: {d}"),
        None => code.to_owned(),
    });
    post_in(conn, meta, &posted, None).await
}

impl VatReliefStore for PgDirectory {
    async fn relief_basis(
        &self,
        organization: OrganizationId,
        write_off: Uuid,
    ) -> AppResult<Vec<ReliefBasis>> {
        sqlx::query(
            "SELECT l.line_no, l.document, l.amount::text AS written_text,
                    COALESCE(si.invoice_date, oi.invoice_date, e.entry_date) AS invoice_date,
                    COALESCE(GREATEST(si.gross - cn.gross, 0), oi.amount, d.debit)::text AS gross_text,
                    COALESCE(GREATEST(si.vat - cn.vat, 0), 0)::text AS vat_text
             FROM write_off_lines l
             JOIN finance_lines d ON d.id = l.debit_line_id
             JOIN finance_entries e ON e.id = d.entry_id
             LEFT JOIN sales_invoices si ON si.entry_id = d.entry_id
             LEFT JOIN opening_invoices oi ON oi.entry_id = d.entry_id
             -- Posted credit notes took their VAT back already: the basis is what the
             -- invoice still carries, gross and VAT, after them.
             LEFT JOIN LATERAL (
               SELECT COALESCE(sum(n.gross), 0) AS gross, COALESCE(sum(n.vat), 0) AS vat
               FROM credit_notes n
               WHERE n.organization_id = si.organization_id AND n.invoice_id = si.id
                 AND n.status = 'posted') cn ON si.id IS NOT NULL
             WHERE l.organization_id = $1 AND l.write_off_id = $2
             ORDER BY l.line_no",
        )
        .bind(organization.as_uuid())
        .bind(write_off)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(ReliefBasis {
                line_no: r.try_get("line_no").map_err(db)?,
                document: r.try_get("document").map_err(db)?,
                invoice_date: r.try_get("invoice_date").map_err(db)?,
                invoice_gross: money_of(r, "gross_text")?,
                invoice_vat: money_of(r, "vat_text")?,
                written_off: money_of(r, "written_text")?,
            })
        })
        .collect()
    }

    async fn replayed_relief(&self, meta: &CommandMeta) -> AppResult<Option<VatRelief>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        match peek::<Uuid>(&mut conn, meta, CREATE_SCOPE).await? {
            None => Ok(None),
            Some(id) => load(&mut conn, meta.organization_id, id).await,
        }
    }

    async fn create_relief(&self, meta: &CommandMeta, new: &NewVatRelief) -> AppResult<VatRelief> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<Uuid>(&mut tx, meta, CREATE_SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let requester = user(meta)?;
                // The write-off's lock: its status can't change under the request.
                let status: Option<String> = sqlx::query_scalar(
                    "SELECT status::text FROM write_offs
                     WHERE organization_id = $1 AND id = $2 FOR UPDATE",
                )
                .bind(org.as_uuid())
                .bind(new.write_off_id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
                match status.as_deref() {
                    None => return Err(AppError::NotFound("write-off")),
                    Some("posted") => {}
                    Some(s) => {
                        return Err(AppError::InvalidState(format!(
                            "a {s} write-off has no VAT to relieve"
                        )));
                    }
                }
                sqlx::query(
                    "INSERT INTO vat_relief_claims (id, organization_id, write_off_id, ground, note,
                         amount, requested_by)
                     VALUES ($1, $2, $3, $4, $5, $6::numeric, $7)",
                )
                .bind(new.id)
                .bind(org.as_uuid())
                .bind(new.write_off_id)
                .bind(new.ground.as_str())
                .bind(new.note.as_deref())
                .bind(new.amount.to_string())
                .bind(requester.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(relief_db)?;
                for l in &new.lines {
                    let b = &l.basis;
                    sqlx::query(
                        "INSERT INTO vat_relief_lines (claim_id, line_no, document, invoice_date,
                             invoice_gross, invoice_vat, written_off, vat)
                         VALUES ($1, $2, $3, $4, $5::numeric, $6::numeric, $7::numeric, $8::numeric)",
                    )
                    .bind(new.id)
                    .bind(b.line_no)
                    .bind(&b.document)
                    .bind(b.invoice_date)
                    .bind(b.invoice_gross.to_string())
                    .bind(b.invoice_vat.to_string())
                    .bind(b.written_off.to_string())
                    .bind(l.vat.to_string())
                    .execute(&mut *tx)
                    .await
                    .map_err(relief_db)?;
                }
                audit(
                    &mut tx,
                    meta,
                    "finance.vat_relief_requested",
                    new.id,
                    new.note.as_deref(),
                    json!({"write_off_id": new.write_off_id, "ground": new.ground.as_str(),
                           "amount": new.amount.to_string(),
                           "lines": new.lines.iter().map(|l| json!({
                               "document": l.basis.document,
                               "invoice_date": l.basis.invoice_date.to_string(),
                               "invoice_gross": l.basis.invoice_gross.to_string(),
                               "invoice_vat": l.basis.invoice_vat.to_string(),
                               "written_off": l.basis.written_off.to_string(),
                               "vat": l.vat.to_string()})).collect::<Vec<_>>()}),
                )
                .await?;
                complete(&mut tx, meta, CREATE_SCOPE, &new.id).await?;
                new.id
            }
        };
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(relief_db)?;
        Ok(saved)
    }

    async fn step_relief(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: VatReliefStep<'_>,
    ) -> AppResult<VatRelief> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, STEP_SCOPE).await? {
            let actor = user(meta)?;
            let r = sqlx::query(
                "SELECT status::text AS status_text, entry_id, version FROM vat_relief_claims
                 WHERE organization_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(org.as_uuid())
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .ok_or(AppError::NotFound("VAT relief claim"))?;
            check_version(r.try_get("version").map_err(db)?, expected_version)?;
            let status: VatReliefStatus = r
                .try_get::<String, _>("status_text")
                .map_err(db)?
                .parse()
                .map_err(AppError::internal)?;
            let entry_id: Option<Uuid> = r.try_get("entry_id").map_err(db)?;
            let (needs, verb) = match step {
                VatReliefStep::Approve { .. } => (VatReliefStatus::Requested, "approved"),
                VatReliefStep::Reject { .. } => (VatReliefStatus::Requested, "rejected"),
                VatReliefStep::Withdraw { .. } => (VatReliefStatus::Requested, "withdrawn"),
                VatReliefStep::Refund { .. } => (VatReliefStatus::Claimed, "refunded"),
                VatReliefStep::Refuse { .. } => (VatReliefStatus::Claimed, "refused"),
            };
            if status != needs {
                return Err(wrong_status(status, verb));
            }
            match step {
                VatReliefStep::Approve { entry, comment } => {
                    let entry = entry.ok_or_else(|| wrong_status(status, verb))?;
                    let year = entry.date.year();
                    let number: i64 =
                        sqlx::query_scalar("SELECT next_finance_number($1, 'VR', $2)")
                            .bind(org.as_uuid())
                            .bind(year)
                            .fetch_one(&mut *tx)
                            .await
                            .map_err(db)?;
                    let code = document_code("VR", year, number);
                    let posted = post_coded(&mut tx, meta, entry, &code).await?;
                    sqlx::query(
                        "UPDATE vat_relief_claims
                         SET status = 'claimed', decided_by = $2, decided_at = now(),
                             decision_comment = $3, year = $4, number = $5, entry_id = $6,
                             version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .bind(i16::try_from(year).map_err(AppError::internal)?)
                    .bind(number)
                    .bind(posted.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(relief_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "finance.vat_relief_claimed",
                        id,
                        comment,
                        json!({"code": code, "entry_id": posted.as_uuid()}),
                    )
                    .await?;
                }
                VatReliefStep::Reject { comment } => {
                    sqlx::query(
                        "UPDATE vat_relief_claims
                         SET status = 'rejected', decided_by = $2, decided_at = now(),
                             decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(relief_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "finance.vat_relief_rejected",
                        id,
                        Some(comment),
                        json!({}),
                    )
                    .await?;
                }
                VatReliefStep::Withdraw { comment } => {
                    sqlx::query(
                        "UPDATE vat_relief_claims
                         SET status = 'withdrawn', decided_by = $2, decided_at = now(),
                             decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(relief_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "finance.vat_relief_withdrawn",
                        id,
                        comment,
                        json!({}),
                    )
                    .await?;
                }
                VatReliefStep::Refund { entry, note } => {
                    let entry = entry.ok_or_else(|| wrong_status(status, verb))?;
                    let code: String = must_load(&mut tx, org, id).await?.code.unwrap_or_default();
                    let posted = post_coded(&mut tx, meta, entry, &code).await?;
                    sqlx::query(
                        "UPDATE vat_relief_claims
                         SET status = 'refunded', outcome_by = $2, outcome_at = now(),
                             outcome_note = $3, outcome_entry_id = $4, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(note)
                    .bind(posted.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(relief_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "finance.vat_relief_refunded",
                        id,
                        note,
                        json!({"entry_id": posted.as_uuid(), "date": entry.date.to_string()}),
                    )
                    .await?;
                }
                VatReliefStep::Refuse { date, note } => {
                    let entry = entry_id.ok_or_else(|| wrong_status(status, verb))?;
                    // The ledger's trigger marks it refused; name who and why.
                    let reversal =
                        reverse_in(&mut tx, meta, FinanceEntryId::from_uuid(entry), date, note)
                            .await?;
                    sqlx::query(
                        "UPDATE vat_relief_claims SET outcome_by = $2, outcome_note = $3
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(note)
                    .execute(&mut *tx)
                    .await
                    .map_err(relief_db)?;
                    audit(
                        &mut tx,
                        meta,
                        "finance.vat_relief_refused",
                        id,
                        Some(note),
                        json!({"reversal_entry_id": reversal.as_uuid(), "date": date.to_string()}),
                    )
                    .await?;
                }
            }
            complete(&mut tx, meta, STEP_SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(relief_db)?;
        Ok(saved)
    }

    async fn get_relief(
        &self,
        organization: OrganizationId,
        id: Uuid,
    ) -> AppResult<Option<VatRelief>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id).await
    }
}
