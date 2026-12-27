//! Money moved between Medina's own accounts (migration `20261226000018_daily_closing`, ADR
//! 0023): posted out into money in transit when recorded, and in when a statement line of the
//! other account is matched to it.

use medina_application::context::CommandMeta;
use medina_application::ports::money_transfers::{
    MoneyTransfer, MoneyTransferStore, NewTransfer, TransferLine, TransferSide,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::{EntryDraft, Side, Source, document_code};
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, FinanceAccountId, FinanceEntryId, FinanceJournalId, OrganizationId, StatementLineId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::daily_close::{account_by_code, line, reversal_day};
use super::finance::{post_in, refused, reverse_in, user};
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

const IN_TRANSIT: &str = "1050";
const BANK_CHARGES: &str = "6200";

/// A statement line that may be one side of transfer `t`: open, on the right account, of
/// exactly the amount (the outgoing side with or without its charge), from three days before
/// it was sent to ten after. Nothing of it stands as customers' payments.
const FITS: &str = "s.organization_id = t.organization_id
    AND s.status IN ('unmatched', 'suggested')
    AND s.line_date BETWEEN t.sent_on - 3 AND t.sent_on + 10
    AND ((s.journal_id = t.to_journal_id AND s.amount = t.amount
          AND NOT EXISTS (SELECT 1 FROM money_transfer_lines x
                          WHERE x.transfer_id = t.id AND x.side = 'in' AND x.undone_at IS NULL))
      OR (s.journal_id = t.from_journal_id AND s.amount IN (-t.amount, -t.amount - t.charge)
          AND NOT EXISTS (SELECT 1 FROM money_transfer_lines x
                          WHERE x.transfer_id = t.id AND x.side = 'out' AND x.undone_at IS NULL)))
    AND NOT EXISTS (SELECT 1 FROM statement_line_payments sp
                    WHERE sp.line_id = s.id AND sp.undone_at IS NULL)
    AND NOT EXISTS (SELECT 1 FROM finance_periods p
                    WHERE p.organization_id = s.organization_id AND p.status = 'closed'
                      AND p.month = date_trunc('month', s.line_date)::date)";

const SELECT: &str = "SELECT t.id, t.year, t.number, t.kind, t.branch_id, b.name AS branch_name,
       t.from_journal_id, fj.name AS from_name, fj.kind = 'cash' AS from_cash,
       t.to_journal_id, tj.name AS to_name, t.amount::text AS amount, t.charge::text AS charge,
       t.sent_on, t.reference, t.note, t.status, t.arrived_on, u.display_name AS recorded_by_name,
       t.recorded_at, t.cancel_reason, t.version
     FROM money_transfers t
     JOIN branches b ON b.id = t.branch_id
     JOIN finance_journals fj ON fj.id = t.from_journal_id
     JOIN finance_journals tj ON tj.id = t.to_journal_id
     JOIN users u ON u.id = t.recorded_by
     WHERE t.organization_id = $1";

fn dec(r: &PgRow, column: &str) -> AppResult<Decimal> {
    r.try_get::<String, _>(column)
        .map_err(db)?
        .parse()
        .map_err(|_| AppError::internal("bad amount in the database"))
}

fn line_row(r: &PgRow) -> AppResult<TransferLine> {
    let side: String = r.try_get("side").map_err(db)?;
    Ok(TransferLine {
        side: if side == "in" {
            TransferSide::In
        } else {
            TransferSide::Out
        },
        line_id: StatementLineId::from_uuid(r.try_get("line_id").map_err(db)?),
        line_version: r.try_get("version").map_err(db)?,
        date: r.try_get("line_date").map_err(db)?,
        reference: r.try_get("reference").map_err(db)?,
        details: r.try_get("details").map_err(db)?,
        amount: dec(r, "amount")?,
    })
}

async fn full(conn: &mut PgConnection, r: &PgRow) -> AppResult<MoneyTransfer> {
    let id: Uuid = r.try_get("id").map_err(db)?;
    let year: i16 = r.try_get("year").map_err(db)?;
    let status: String = r.try_get("status").map_err(db)?;
    let lines = sqlx::query(
        "SELECT x.side, s.id AS line_id, s.version, s.line_date, s.reference, s.details,
                s.amount::text AS amount
         FROM money_transfer_lines x JOIN statement_lines s ON s.id = x.line_id
         WHERE x.transfer_id = $1 AND x.undone_at IS NULL ORDER BY x.side DESC",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(line_row)
    .collect::<AppResult<Vec<_>>>()?;
    let suggestions = if status == "cancelled" {
        Vec::new()
    } else {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT CASE WHEN s.amount > 0 THEN 'in' ELSE 'out' END AS side, s.id AS line_id,
                    s.version, s.line_date, s.reference, s.details, s.amount::text AS amount
             FROM money_transfers t JOIN statement_lines s ON {FITS}
             WHERE t.id = $1 ORDER BY s.line_date, s.id LIMIT 10"
        )))
        .bind(id)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(line_row)
        .collect::<AppResult<Vec<_>>>()?
    };
    Ok(MoneyTransfer {
        id,
        code: document_code("TRF", i32::from(year), r.try_get("number").map_err(db)?),
        kind: r.try_get("kind").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        from_journal_id: FinanceJournalId::from_uuid(r.try_get("from_journal_id").map_err(db)?),
        from_name: r.try_get("from_name").map_err(db)?,
        from_cash: r.try_get("from_cash").map_err(db)?,
        to_journal_id: FinanceJournalId::from_uuid(r.try_get("to_journal_id").map_err(db)?),
        to_name: r.try_get("to_name").map_err(db)?,
        amount: dec(r, "amount")?,
        charge: dec(r, "charge")?,
        sent_on: r.try_get("sent_on").map_err(db)?,
        reference: r.try_get("reference").map_err(db)?,
        note: r.try_get("note").map_err(db)?,
        status,
        arrived_on: r.try_get("arrived_on").map_err(db)?,
        recorded_by_name: r.try_get("recorded_by_name").map_err(db)?,
        recorded_at: r.try_get("recorded_at").map_err(db)?,
        cancel_reason: r.try_get("cancel_reason").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
        lines,
        suggestions,
    })
}

async fn transfer_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<MoneyTransfer>> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} AND t.id = $2")))
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
    match row {
        Some(r) => Ok(Some(full(conn, &r).await?)),
        None => Ok(None),
    }
}

/// The transfer, locked at its version.
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
    expected_version: i32,
) -> AppResult<MoneyTransfer> {
    let version: i32 = sqlx::query_scalar(
        "SELECT version FROM money_transfers WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("transfer"))?;
    check_version(version, expected_version)?;
    transfer_in(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("transfer"))
}

async fn account_of(
    conn: &mut PgConnection,
    journal: FinanceJournalId,
) -> AppResult<FinanceAccountId> {
    sqlx::query_scalar::<_, Uuid>("SELECT default_account_id FROM finance_journals WHERE id = $1")
        .bind(journal.as_uuid())
        .fetch_one(conn)
        .await
        .map_err(db)
        .map(FinanceAccountId::from_uuid)
}

async fn audit_transfer(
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
            object_type: "money_transfer",
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

/// Matches a fitting line to one side of the transfer; an arrival is posted on its date.
async fn match_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    t: &MoneyTransfer,
    l: &TransferLine,
) -> AppResult<()> {
    let org = meta.organization_id;
    let by = user(meta)?;
    let changed = sqlx::query(
        "UPDATE statement_lines SET status = 'transfer', customer_id = NULL, match_reason = NULL,
             confidence = NULL, payment_id = NULL, decided_by = $4, decided_at = now(),
             version = version + 1
         WHERE organization_id = $1 AND id = $2 AND version = $3
           AND status IN ('unmatched', 'suggested')",
    )
    .bind(org.as_uuid())
    .bind(l.line_id.as_uuid())
    .bind(l.line_version)
    .bind(by.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?
    .rows_affected();
    if changed == 0 {
        return Err(AppError::VersionConflict);
    }
    let id = Uuid::now_v7();
    let entry = if l.side == TransferSide::In {
        let amount = Money::from_decimal("amount", t.amount).map_err(AppError::internal)?;
        let to = account_of(conn, t.to_journal_id).await?;
        let transit = account_by_code(conn, org, IN_TRANSIT).await?;
        let branch: Option<Uuid> =
            sqlx::query_scalar("SELECT branch_id FROM finance_journals WHERE id = $1")
                .bind(t.to_journal_id.as_uuid())
                .fetch_one(&mut *conn)
                .await
                .map_err(db)?;
        let draft = EntryDraft {
            branch: branch.map_or(t.branch_id, BranchId::from_uuid),
            journal: t.to_journal_id,
            date: l.date,
            source: Source {
                kind: "money_transfer_arrival".into(),
                id,
            },
            description: Some(format!("{} arrived from {}", t.code, t.from_name)),
            approved_by: None,
            lines: vec![
                line(to, Side::Debit, amount),
                line(transit, Side::Credit, amount),
            ],
        };
        Some(post_in(conn, meta, &draft, None).await?)
    } else {
        None
    };
    sqlx::query(
        "INSERT INTO money_transfer_lines (id, organization_id, transfer_id, side, line_id,
             entry_id, matched_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(org.as_uuid())
    .bind(t.id)
    .bind(l.side.as_str())
    .bind(l.line_id.as_uuid())
    .bind(entry.map(|e| e.as_uuid()))
    .bind(by.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(|e| match constraint(&e) {
        Some((c, _)) if c == UNIQUE_VIOLATION => {
            AppError::InvalidState("that side of the transfer is already matched".into())
        }
        _ => db(e),
    })?;
    sqlx::query(
        "UPDATE money_transfers SET version = version + 1,
             status = CASE WHEN $2::date IS NULL THEN status ELSE 'arrived' END,
             arrived_on = COALESCE($2, arrived_on)
         WHERE id = $1",
    )
    .bind(t.id)
    .bind((l.side == TransferSide::In).then_some(l.date))
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    audit_transfer(
        conn,
        meta,
        "finance.money_transfer_matched",
        t.id,
        None,
        json!({"side": l.side.as_str(), "line_id": l.line_id.as_uuid(),
               "entry_id": entry.map(|e| e.as_uuid())}),
    )
    .await
}

/// Matches every open line that carries a transfer's own reference (six characters or more,
/// so a short slip number inside other text proves nothing) and its exact amount, when there
/// is no second candidate either way. Called after an import and when a transfer is recorded.
pub(super) async fn auto_match_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    only: Option<Uuid>,
) -> AppResult<()> {
    let org = meta.organization_id;
    let found: Vec<(Uuid, Uuid)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "WITH pairs AS (
           SELECT t.id AS transfer_id, s.id AS line_id, s.amount > 0 AS arriving
           FROM money_transfers t JOIN statement_lines s ON {FITS}
           WHERE t.organization_id = $1 AND t.status <> 'cancelled' AND s.status = 'unmatched'
             AND t.reference IS NOT NULL
             AND (upper(btrim(s.reference)) = upper(btrim(t.reference))
                  OR (length(btrim(t.reference)) >= 6
                      AND position(upper(btrim(t.reference)) IN upper(COALESCE(s.details, ''))) > 0)))
         SELECT transfer_id, line_id FROM pairs p
         WHERE ($2::uuid IS NULL OR transfer_id = $2)
           AND (SELECT count(*) FROM pairs q WHERE q.line_id = p.line_id) = 1
           AND (SELECT count(*) FROM pairs q WHERE q.transfer_id = p.transfer_id
                                              AND q.arriving = p.arriving) = 1
         ORDER BY transfer_id, arriving"
    )))
    .bind(org.as_uuid())
    .bind(only)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for (transfer, line_id) in found {
        sqlx::query("SELECT 1 FROM money_transfers WHERE id = $1 FOR UPDATE")
            .bind(transfer)
            .execute(&mut *conn)
            .await
            .map_err(db)?;
        let Some(t) = transfer_in(conn, org, transfer).await? else {
            continue;
        };
        // Read again under the lock: someone may have matched it meanwhile.
        let fits = t
            .suggestions
            .iter()
            .find(|l| l.line_id.as_uuid() == line_id)
            .cloned();
        if let Some(l) = fits {
            match_in(conn, meta, &t, &l).await?;
        }
    }
    Ok(())
}

fn committed(e: sqlx::Error) -> AppError {
    refused(e, "account or journal")
}

impl MoneyTransferStore for PgDirectory {
    async fn record_transfer(
        &self,
        meta: &CommandMeta,
        t: &NewTransfer,
    ) -> AppResult<MoneyTransfer> {
        const SCOPE: &str = "finance.money_transfer.record";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let year = t.sent_on.year();
                let number: i64 = sqlx::query_scalar("SELECT next_finance_number($1, 'TRF', $2)")
                    .bind(org.as_uuid())
                    .bind(year)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
                let code = document_code("TRF", year, number);
                let from = account_of(&mut tx, t.from_journal).await?;
                let transit = account_by_code(&mut tx, org, IN_TRANSIT).await?;
                let leaves = t
                    .amount
                    .checked_add(t.charge)
                    .ok_or_else(|| AppError::field("amount", "is too large"))?;
                let mut lines = vec![line(transit, Side::Debit, t.amount)];
                if !t.charge.is_zero() {
                    let charges = account_by_code(&mut tx, org, BANK_CHARGES).await?;
                    lines.push(line(charges, Side::Debit, t.charge));
                }
                lines.push(line(from, Side::Credit, leaves));
                let draft = EntryDraft {
                    branch: t.branch,
                    journal: t.from_journal,
                    date: t.sent_on,
                    source: Source {
                        kind: "money_transfer".into(),
                        id: t.id,
                    },
                    description: Some(match &t.reference {
                        Some(r) => format!("{code}, reference {r}"),
                        None => code.clone(),
                    }),
                    approved_by: None,
                    lines,
                };
                let entry = post_in(&mut tx, meta, &draft, None).await?;
                sqlx::query(
                    "INSERT INTO money_transfers (id, organization_id, year, number, kind,
                         branch_id, from_journal_id, to_journal_id, amount, charge, sent_on,
                         reference, note, out_entry_id, recorded_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::numeric, $10::numeric, $11, $12,
                         $13, $14, $15)",
                )
                .bind(t.id)
                .bind(org.as_uuid())
                .bind(i16::try_from(year).map_err(AppError::internal)?)
                .bind(number)
                .bind(t.kind)
                .bind(t.branch.as_uuid())
                .bind(t.from_journal.as_uuid())
                .bind(t.to_journal.as_uuid())
                .bind(t.amount.to_string())
                .bind(t.charge.to_string())
                .bind(t.sent_on)
                .bind(t.reference.as_deref())
                .bind(t.note.as_deref())
                .bind(entry.as_uuid())
                .bind(user(meta)?.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(|e| match constraint(&e) {
                    Some((_, c)) if c == "money_transfers_slip_once" => AppError::Duplicate {
                        code: "SLIP_USED",
                        message: "this deposit slip is already recorded".into(),
                    },
                    _ => db(e),
                })?;
                audit_transfer(
                    &mut tx,
                    meta,
                    "finance.money_transfer_recorded",
                    t.id,
                    None,
                    json!({"code": code, "kind": t.kind, "amount": t.amount.to_string(),
                           "charge": t.charge.to_string(), "reference": t.reference,
                           "from_journal_id": t.from_journal.as_uuid(),
                           "to_journal_id": t.to_journal.as_uuid()}),
                )
                .await?;
                auto_match_in(&mut tx, meta, Some(t.id)).await?;
                complete(&mut tx, meta, SCOPE, &t.id).await?;
                t.id
            }
        };
        let saved = transfer_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        tx.commit().await.map_err(committed)?;
        Ok(saved)
    }

    async fn get_transfer(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> AppResult<Option<MoneyTransfer>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        transfer_in(&mut conn, org, id).await
    }

    async fn list_transfers(
        &self,
        org: OrganizationId,
        branches: Option<Vec<BranchId>>,
        open: bool,
        limit: i64,
    ) -> AppResult<Vec<MoneyTransfer>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} AND ($2::uuid[] IS NULL OR t.branch_id = ANY($2))
               AND (NOT $3 OR t.status = 'in_transit'
                    OR (t.status = 'arrived' AND fj.kind <> 'cash'
                        AND NOT EXISTS (SELECT 1 FROM money_transfer_lines x
                                        WHERE x.transfer_id = t.id AND x.side = 'out'
                                          AND x.undone_at IS NULL)))
             ORDER BY t.id DESC LIMIT $4"
        )))
        .bind(org.as_uuid())
        .bind(branches.map(|b| b.iter().map(|x| x.as_uuid()).collect::<Vec<_>>()))
        .bind(open)
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            out.push(full(&mut conn, r).await?);
        }
        Ok(out)
    }

    async fn match_transfer_line(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        line_id: StatementLineId,
        line_version: i32,
    ) -> AppResult<MoneyTransfer> {
        const SCOPE: &str = "finance.money_transfer.match";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let t = lock(&mut tx, org, id, expected_version).await?;
            // Asked for by id, so the ten suggestions shown never limit it.
            let row = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT CASE WHEN s.amount > 0 THEN 'in' ELSE 'out' END AS side, s.id AS line_id,
                        s.version, s.line_date, s.reference, s.details, s.amount::text AS amount
                 FROM money_transfers t JOIN statement_lines s ON {FITS}
                 WHERE t.id = $1 AND t.status <> 'cancelled' AND s.id = $2"
            )))
            .bind(id)
            .bind(line_id.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .ok_or_else(|| AppError::Precondition {
                code: "LINE_DOES_NOT_FIT",
                message: "the statement line is not open, or its account, amount or date is not \
                          this transfer's"
                    .into(),
            })?;
            let l = line_row(&row)?;
            check_version(l.line_version, line_version)?;
            match_in(&mut tx, meta, &t, &l).await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = transfer_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        tx.commit().await.map_err(committed)?;
        Ok(saved)
    }

    async fn unmatch_transfer_line(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        line_id: StatementLineId,
        reason: &str,
    ) -> AppResult<MoneyTransfer> {
        const SCOPE: &str = "finance.money_transfer.unmatch";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let t = lock(&mut tx, org, id, expected_version).await?;
            let l = t
                .lines
                .iter()
                .find(|l| l.line_id == line_id)
                .ok_or(AppError::NotFound("statement line of this transfer"))?;
            let entry: Option<Uuid> = sqlx::query_scalar(
                "UPDATE money_transfer_lines SET undone_by = $3, undone_at = now()
                 WHERE transfer_id = $1 AND line_id = $2 AND undone_at IS NULL RETURNING entry_id",
            )
            .bind(id)
            .bind(line_id.as_uuid())
            .bind(user(meta)?.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            if let Some(e) = entry {
                let day: Date = reversal_day(&mut tx, org, t.branch_id, l.date, false).await?;
                reverse_in(&mut tx, meta, FinanceEntryId::from_uuid(e), day, reason).await?;
            }
            sqlx::query(
                "UPDATE statement_lines SET status = 'unmatched', decided_by = NULL,
                     decided_at = NULL, version = version + 1
                 WHERE id = $1 AND status = 'transfer'",
            )
            .bind(line_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            sqlx::query(
                "UPDATE money_transfers SET version = version + 1,
                     status = CASE WHEN $2 THEN 'in_transit' ELSE status END,
                     arrived_on = CASE WHEN $2 THEN NULL ELSE arrived_on END
                 WHERE id = $1",
            )
            .bind(id)
            .bind(l.side == TransferSide::In)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_transfer(
                &mut tx,
                meta,
                "finance.money_transfer_unmatched",
                id,
                Some(reason),
                json!({"side": l.side.as_str(), "line_id": line_id.as_uuid(),
                       "reversed_entry_id": entry}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = transfer_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        tx.commit().await.map_err(committed)?;
        Ok(saved)
    }

    async fn cancel_transfer(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<MoneyTransfer> {
        const SCOPE: &str = "finance.money_transfer.cancel";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let t = lock(&mut tx, org, id, expected_version).await?;
            if t.status != "in_transit" || !t.lines.is_empty() {
                return Err(AppError::InvalidState(if t.status == "cancelled" {
                    "the transfer is already cancelled".into()
                } else {
                    "a statement shows this transfer: undo its match first".into()
                }));
            }
            let entry: Uuid =
                sqlx::query_scalar("SELECT out_entry_id FROM money_transfers WHERE id = $1")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
            let day = reversal_day(&mut tx, org, t.branch_id, t.sent_on, t.from_cash).await?;
            reverse_in(&mut tx, meta, FinanceEntryId::from_uuid(entry), day, reason).await?;
            sqlx::query(
                "UPDATE money_transfers SET status = 'cancelled', cancelled_by = $2,
                     cancelled_at = now(), cancel_reason = $3, version = version + 1
                 WHERE id = $1",
            )
            .bind(id)
            .bind(user(meta)?.as_uuid())
            .bind(reason)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_transfer(
                &mut tx,
                meta,
                "finance.money_transfer_cancelled",
                id,
                Some(reason),
                json!({"code": t.code}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = transfer_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("transfer"))?;
        tx.commit().await.map_err(committed)?;
        Ok(saved)
    }
}
