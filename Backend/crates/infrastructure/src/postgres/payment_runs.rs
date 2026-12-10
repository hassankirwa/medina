//! Supplier payment runs in Postgres (plan `finance` phase 4.3): numbered on proposal, steps
//! under a row lock, paying through the ledger with every bill matched in the same
//! transaction.

use std::collections::BTreeMap;
use std::str::FromStr;

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::finance::NewMatch;
use medina_application::ports::payment_runs::{
    NewRun, PayableBill, PaymentJournal, PaymentRun, PaymentRunStore, RunBill, RunStep, RunSummary,
    RunSupplier, SupplierPayment,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::document_code;
use medina_domain::finance::money::Money;
use medina_domain::finance::payment_run::RunStatus;
use medina_domain::shared::ids::{
    BranchId, FinanceAccountId, FinanceEntryId, FinanceJournalId, FinanceLineId, OrganizationId,
    PaymentRunId, SupplierBillId, SupplierId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::finance::{match_in, parse_money, post_in, refused, user};
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

fn money_of(r: &PgRow, column: &str) -> AppResult<Money> {
    let text: String = r.try_get(column).map_err(db)?;
    parse_money(&text)
}

fn status_of(text: &str) -> AppResult<RunStatus> {
    RunStatus::from_str(text).map_err(|_| AppError::internal(format!("unknown run status {text}")))
}

fn run_refused(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((state, c)) if state == UNIQUE_VIOLATION && c == "payment_run_bills_once" => {
            AppError::Duplicate {
                code: "ON_ANOTHER_RUN",
                message: "a bill went on another payment run meanwhile: reload the bills".into(),
            }
        }
        Some((_, c)) if c == "payment_runs_four_eyes" => AppError::SelfApproval,
        Some((_, c)) if c == "payment_runs_fixed" => {
            AppError::InvalidState("the run can't change in its current status".into())
        }
        _ => refused(e, "journal, supplier or bill"),
    }
}

fn balance_changed() -> AppError {
    AppError::Precondition {
        code: "RUN_BALANCE_CHANGED",
        message: "a bill on the run no longer owes what the run pays: send the run back and \
                  propose it again"
            .into(),
    }
}

const PAYABLE: &str = "
    SELECT sb.id AS bill_id, sb.year, sb.number, sb.supplier_id, s.code AS supplier_code,
           s.name AS supplier_name, sb.supplier_invoice, sb.branch_id, sb.bill_date, sb.due_date,
           fl.id AS line_id, oi.balance_due::text AS balance_text
    FROM supplier_bills sb
    JOIN suppliers s ON s.id = sb.supplier_id
    JOIN finance_lines fl
      ON fl.entry_id = sb.entry_id AND fl.supplier_id = sb.supplier_id AND fl.credit > 0
    JOIN finance_open_items oi ON oi.line_id = fl.id
    WHERE sb.organization_id = $1 AND sb.status = 'posted' AND oi.balance_due > 0
      AND ($2::date IS NULL OR sb.due_date <= $2)
      AND ($3::uuid[] IS NULL OR sb.id = ANY($3))
      AND NOT EXISTS (SELECT 1 FROM payment_run_bills rb
                      WHERE rb.bill_id = sb.id AND NOT rb.released)
    ORDER BY sb.due_date, sb.year, sb.number";

fn payable(r: &PgRow) -> AppResult<PayableBill> {
    let year: i16 = r.try_get("year").map_err(db)?;
    let number: i64 = r.try_get("number").map_err(db)?;
    Ok(PayableBill {
        bill_id: SupplierBillId::from_uuid(r.try_get("bill_id").map_err(db)?),
        code: document_code("BILL", i32::from(year), number),
        supplier_id: SupplierId::from_uuid(r.try_get("supplier_id").map_err(db)?),
        supplier_code: r.try_get("supplier_code").map_err(db)?,
        supplier_name: r.try_get("supplier_name").map_err(db)?,
        supplier_invoice: r.try_get("supplier_invoice").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        bill_date: r.try_get("bill_date").map_err(db)?,
        due_date: r.try_get("due_date").map_err(db)?,
        line_id: FinanceLineId::from_uuid(r.try_get("line_id").map_err(db)?),
        balance_due: money_of(r, "balance_text")?,
    })
}

async fn journal_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: FinanceJournalId,
) -> AppResult<Option<PaymentJournal>> {
    sqlx::query(
        "SELECT id, code, name, kind::text AS kind, branch_id, default_account_id, active
         FROM finance_journals WHERE organization_id = $1 AND id = $2",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .map(|r| {
        Ok(PaymentJournal {
            id: FinanceJournalId::from_uuid(r.try_get("id").map_err(db)?),
            code: r.try_get("code").map_err(db)?,
            name: r.try_get("name").map_err(db)?,
            kind: r.try_get("kind").map_err(db)?,
            branch_id: r
                .try_get::<Option<Uuid>, _>("branch_id")
                .map_err(db)?
                .map(BranchId::from_uuid),
            account_id: r
                .try_get::<Option<Uuid>, _>("default_account_id")
                .map_err(db)?
                .map(FinanceAccountId::from_uuid),
            active: r.try_get("active").map_err(db)?,
        })
    })
    .transpose()
}

async fn load_run(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PaymentRunId,
) -> AppResult<Option<PaymentRun>> {
    let Some(r) = sqlx::query(
        "SELECT pr.*, pr.status::text AS status_text, pr.total::text AS total_text,
                o.name AS organization_name,
                pu.display_name AS proposed_by_name, au.display_name AS approved_by_name,
                du.display_name AS paid_by_name, xu.display_name AS cancelled_by_name
         FROM payment_runs pr
         JOIN organizations o ON o.id = pr.organization_id
         JOIN users pu ON pu.id = pr.proposed_by
         LEFT JOIN users au ON au.id = pr.approved_by
         LEFT JOIN users du ON du.id = pr.paid_by
         LEFT JOIN users xu ON xu.id = pr.cancelled_by
         WHERE pr.organization_id = $1 AND pr.id = $2",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let journal_id = FinanceJournalId::from_uuid(r.try_get("journal_id").map_err(db)?);
    let journal = journal_in(conn, org, journal_id)
        .await?
        .ok_or_else(|| AppError::internal("a payment run's journal is missing"))?;
    let suppliers = sqlx::query(
        "SELECT ps.id, ps.supplier_id, s.code AS supplier_code, s.name AS supplier_name,
                ps.amount::text AS amount_text, ps.entry_id, ps.reference, e.year AS entry_year,
                e.number AS entry_number
         FROM payment_run_suppliers ps
         JOIN suppliers s ON s.id = ps.supplier_id
         LEFT JOIN finance_entries e ON e.id = ps.entry_id
         WHERE ps.run_id = $1
         ORDER BY s.name, ps.id",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let bills = sqlx::query(
        "SELECT rb.supplier_id, rb.bill_id, sb.year, sb.number, sb.supplier_invoice, sb.bill_date,
                sb.due_date, sb.branch_id, rb.line_id, rb.amount::text AS amount_text,
                oi.balance_due::text AS balance_text
         FROM payment_run_bills rb
         JOIN supplier_bills sb ON sb.id = rb.bill_id
         JOIN finance_open_items oi ON oi.line_id = rb.line_id
         WHERE rb.run_id = $1
         ORDER BY sb.due_date, sb.year, sb.number",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let mut by_supplier: BTreeMap<Uuid, Vec<RunBill>> = BTreeMap::new();
    for b in &bills {
        let year: i16 = b.try_get("year").map_err(db)?;
        let number: i64 = b.try_get("number").map_err(db)?;
        by_supplier
            .entry(b.try_get("supplier_id").map_err(db)?)
            .or_default()
            .push(RunBill {
                bill_id: SupplierBillId::from_uuid(b.try_get("bill_id").map_err(db)?),
                bill_code: document_code("BILL", i32::from(year), number),
                supplier_invoice: b.try_get("supplier_invoice").map_err(db)?,
                bill_date: b.try_get("bill_date").map_err(db)?,
                due_date: b.try_get("due_date").map_err(db)?,
                branch_id: BranchId::from_uuid(b.try_get("branch_id").map_err(db)?),
                line_id: FinanceLineId::from_uuid(b.try_get("line_id").map_err(db)?),
                amount: money_of(b, "amount_text")?,
                balance_due: money_of(b, "balance_text")?,
            });
    }
    let suppliers = suppliers
        .iter()
        .map(|s| {
            let supplier: Uuid = s.try_get("supplier_id").map_err(db)?;
            let year: Option<i16> = s.try_get("entry_year").map_err(db)?;
            let number: Option<i64> = s.try_get("entry_number").map_err(db)?;
            Ok(RunSupplier {
                id: s.try_get("id").map_err(db)?,
                supplier_id: SupplierId::from_uuid(supplier),
                supplier_code: s.try_get("supplier_code").map_err(db)?,
                supplier_name: s.try_get("supplier_name").map_err(db)?,
                amount: money_of(s, "amount_text")?,
                entry_id: s
                    .try_get::<Option<Uuid>, _>("entry_id")
                    .map_err(db)?
                    .map(FinanceEntryId::from_uuid),
                entry_code: year
                    .zip(number)
                    .map(|(y, n)| document_code("JE", i32::from(y), n)),
                reference: s.try_get("reference").map_err(db)?,
                bills: by_supplier.remove(&supplier).unwrap_or_default(),
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    let year: i16 = r.try_get("year").map_err(db)?;
    let number: i64 = r.try_get("number").map_err(db)?;
    let status: String = r.try_get("status_text").map_err(db)?;
    let user_opt = |c: &str| -> AppResult<Option<UserId>> {
        Ok(r.try_get::<Option<Uuid>, _>(c)
            .map_err(db)?
            .map(UserId::from_uuid))
    };
    Ok(Some(PaymentRun {
        id,
        code: document_code("PR", i32::from(year), number),
        status: status_of(&status)?,
        journal,
        pay_date: r.try_get("pay_date").map_err(db)?,
        due_by: r.try_get("due_by").map_err(db)?,
        note: r.try_get("note").map_err(db)?,
        total: money_of(&r, "total_text")?,
        organization_name: r.try_get("organization_name").map_err(db)?,
        proposed_by: UserId::from_uuid(r.try_get("proposed_by").map_err(db)?),
        proposed_by_name: r.try_get("proposed_by_name").map_err(db)?,
        proposed_at: r.try_get("proposed_at").map_err(db)?,
        approved_by: user_opt("approved_by")?,
        approved_by_name: r.try_get("approved_by_name").map_err(db)?,
        approved_at: r.try_get("approved_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        paid_by_name: r.try_get("paid_by_name").map_err(db)?,
        paid_at: r.try_get("paid_at").map_err(db)?,
        cancelled_by_name: r.try_get("cancelled_by_name").map_err(db)?,
        cancelled_at: r.try_get("cancelled_at").map_err(db)?,
        cancel_reason: r.try_get("cancel_reason").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
        suppliers,
    }))
}

async fn must_load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PaymentRunId,
) -> AppResult<PaymentRun> {
    load_run(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("payment run"))
}

/// Locks the run and checks the version the caller read.
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PaymentRunId,
    expected: i32,
) -> AppResult<RunStatus> {
    let row = sqlx::query(
        "SELECT status::text AS status, version FROM payment_runs
         WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("payment run"))?;
    check_version(row.try_get("version").map_err(db)?, expected)?;
    let status: String = row.try_get("status").map_err(db)?;
    status_of(&status)
}

fn wrong_status(status: RunStatus, what: &str) -> AppError {
    AppError::InvalidState(format!(
        "a {} run can't be {what}",
        status.as_str().replace('_', " ")
    ))
}

async fn audit_run(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: PaymentRunId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "payment_run",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

async fn release(conn: &mut PgConnection, id: PaymentRunId) -> AppResult<()> {
    sqlx::query("UPDATE payment_run_bills SET released = true WHERE run_id = $1 AND NOT released")
        .bind(id.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(run_refused)?;
    Ok(())
}

/// Locks the open items of the run's bills; refuses when one no longer owes what the run pays.
async fn check_balances(conn: &mut PgConnection, id: PaymentRunId) -> AppResult<()> {
    let rows = sqlx::query(
        "SELECT rb.amount::text AS amount_text, oi.balance_due::text AS balance_text
         FROM payment_run_bills rb
         JOIN finance_open_items oi ON oi.line_id = rb.line_id
         WHERE rb.run_id = $1
         FOR UPDATE OF oi",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for r in &rows {
        if money_of(r, "amount_text")? != money_of(r, "balance_text")? {
            return Err(balance_changed());
        }
    }
    Ok(())
}

impl PaymentRunStore for PgDirectory {
    async fn payable_bills(
        &self,
        organization: OrganizationId,
        due_by: Option<Date>,
        bills: Option<&[SupplierBillId]>,
    ) -> AppResult<Vec<PayableBill>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let ids: Option<Vec<Uuid>> = bills.map(|b| b.iter().map(|i| i.as_uuid()).collect());
        sqlx::query(PAYABLE)
            .bind(organization.as_uuid())
            .bind(due_by)
            .bind(ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?
            .iter()
            .map(payable)
            .collect()
    }

    async fn payment_journal(
        &self,
        organization: OrganizationId,
        id: FinanceJournalId,
    ) -> AppResult<Option<PaymentJournal>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        journal_in(&mut conn, organization, id).await
    }

    async fn create_run(&self, meta: &CommandMeta, run: &NewRun) -> AppResult<PaymentRun> {
        const SCOPE: &str = "finance.payment_run.create";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<PaymentRunId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let id = PaymentRunId::new();
                let proposer = user(meta)?;
                let year = run.pay_date.year();
                let number: i64 = sqlx::query_scalar("SELECT next_finance_number($1, 'PR', $2)")
                    .bind(org.as_uuid())
                    .bind(year)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
                sqlx::query(
                    "INSERT INTO payment_runs (id, organization_id, year, number, journal_id,
                                               pay_date, due_by, note, total, proposed_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::numeric, $10)",
                )
                .bind(id.as_uuid())
                .bind(org.as_uuid())
                .bind(i16::try_from(year).map_err(AppError::internal)?)
                .bind(number)
                .bind(run.journal.as_uuid())
                .bind(run.pay_date)
                .bind(run.due_by)
                .bind(run.note.as_deref())
                .bind(run.total.to_string())
                .bind(proposer.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(run_refused)?;
                let mut totals: BTreeMap<SupplierId, Money> = BTreeMap::new();
                for b in &run.bills {
                    let t = totals.entry(b.supplier_id).or_insert(Money::ZERO);
                    *t = t
                        .checked_add(b.balance_due)
                        .ok_or_else(|| AppError::internal("run total out of range"))?;
                }
                for (supplier, amount) in &totals {
                    sqlx::query(
                        "INSERT INTO payment_run_suppliers (id, organization_id, run_id,
                                                            supplier_id, amount)
                         VALUES ($1, $2, $3, $4, $5::numeric)",
                    )
                    .bind(Uuid::now_v7())
                    .bind(org.as_uuid())
                    .bind(id.as_uuid())
                    .bind(supplier.as_uuid())
                    .bind(amount.to_string())
                    .execute(&mut *tx)
                    .await
                    .map_err(run_refused)?;
                }
                for b in &run.bills {
                    sqlx::query(
                        "INSERT INTO payment_run_bills (run_id, bill_id, organization_id,
                                                        supplier_id, line_id, amount)
                         VALUES ($1, $2, $3, $4, $5, $6::numeric)",
                    )
                    .bind(id.as_uuid())
                    .bind(b.bill_id.as_uuid())
                    .bind(org.as_uuid())
                    .bind(b.supplier_id.as_uuid())
                    .bind(b.line_id.as_uuid())
                    .bind(b.balance_due.to_string())
                    .execute(&mut *tx)
                    .await
                    .map_err(run_refused)?;
                }
                // A payment or another run may have settled a bill since it was read.
                check_balances(&mut tx, id).await?;
                audit_run(
                    &mut tx,
                    meta,
                    "finance.payment_run_proposed",
                    id,
                    None,
                    json!({
                        "code": document_code("PR", year, number),
                        "journal_id": run.journal.as_uuid(),
                        "pay_date": run.pay_date.to_string(),
                        "due_by": run.due_by.to_string(),
                        "total": run.total.to_string(),
                        "bills": run.bills.iter().map(|b| json!({
                            "bill_id": b.bill_id.as_uuid(),
                            "amount": b.balance_due.to_string(),
                        })).collect::<Vec<_>>(),
                    }),
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &id).await?;
                id
            }
        };
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(run_refused)?;
        Ok(saved)
    }

    async fn step_run(
        &self,
        meta: &CommandMeta,
        id: PaymentRunId,
        expected_version: i32,
        step: RunStep<'_>,
    ) -> AppResult<PaymentRun> {
        let org = meta.organization_id;
        let scope = match step {
            RunStep::Approve { .. } => "finance.payment_run.approve",
            RunStep::Reject { .. } => "finance.payment_run.reject",
            RunStep::Cancel { .. } => "finance.payment_run.cancel",
        };
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<PaymentRunId>(&mut tx, meta, scope).await? {
            let actor = user(meta)?;
            let status = lock(&mut tx, org, id, expected_version).await?;
            match step {
                RunStep::Approve { comment } => {
                    if status != RunStatus::AwaitingApproval {
                        return Err(wrong_status(status, "approved"));
                    }
                    sqlx::query(
                        "UPDATE payment_runs
                         SET status = 'approved', approved_by = $2, approved_at = now(),
                             decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(run_refused)?;
                    audit_run(
                        &mut tx,
                        meta,
                        "finance.payment_run_approved",
                        id,
                        comment,
                        json!({}),
                    )
                    .await?;
                }
                RunStep::Reject { comment } => {
                    if status != RunStatus::AwaitingApproval {
                        return Err(wrong_status(status, "sent back"));
                    }
                    release(&mut tx, id).await?;
                    sqlx::query(
                        "UPDATE payment_runs
                         SET status = 'rejected', decision_comment = $2, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(run_refused)?;
                    audit_run(
                        &mut tx,
                        meta,
                        "finance.payment_run_rejected",
                        id,
                        Some(comment),
                        json!({}),
                    )
                    .await?;
                }
                RunStep::Cancel { reason } => {
                    if !status.is_open() {
                        return Err(wrong_status(status, "cancelled"));
                    }
                    release(&mut tx, id).await?;
                    sqlx::query(
                        "UPDATE payment_runs
                         SET status = 'cancelled', cancelled_by = $2, cancelled_at = now(),
                             cancel_reason = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(actor.as_uuid())
                    .bind(reason)
                    .execute(&mut *tx)
                    .await
                    .map_err(run_refused)?;
                    audit_run(
                        &mut tx,
                        meta,
                        "finance.payment_run_cancelled",
                        id,
                        Some(reason),
                        json!({"from": status.as_str()}),
                    )
                    .await?;
                }
            }
            complete(&mut tx, meta, scope, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(run_refused)?;
        Ok(saved)
    }

    async fn pay_run(
        &self,
        meta: &CommandMeta,
        id: PaymentRunId,
        expected_version: i32,
        payments: Option<&[SupplierPayment]>,
    ) -> AppResult<PaymentRun> {
        const SCOPE: &str = "finance.payment_run.pay";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<PaymentRunId>(&mut tx, meta, SCOPE).await? {
            let Some(payments) = payments else {
                return Err(AppError::InvalidState("the run is already paid".into()));
            };
            let payer = user(meta)?;
            let status = lock(&mut tx, org, id, expected_version).await?;
            if status != RunStatus::Approved {
                return Err(wrong_status(status, "paid"));
            }
            check_balances(&mut tx, id).await?;
            let mut entries = Vec::new();
            for p in payments {
                let entry_id = post_in(&mut tx, meta, &p.entry, None).await?;
                let debit: Uuid = sqlx::query_scalar(
                    "SELECT id FROM finance_lines WHERE entry_id = $1 AND line_no = 1",
                )
                .bind(entry_id.as_uuid())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                let bills = sqlx::query(
                    "SELECT rb.line_id, rb.amount::text AS amount_text
                     FROM payment_run_bills rb
                     JOIN payment_run_suppliers ps
                       ON ps.run_id = rb.run_id AND ps.supplier_id = rb.supplier_id
                     WHERE ps.id = $1",
                )
                .bind(p.supplier_row)
                .fetch_all(&mut *tx)
                .await
                .map_err(db)?;
                for b in &bills {
                    match_in(
                        &mut tx,
                        meta,
                        &NewMatch {
                            debit_line: FinanceLineId::from_uuid(debit),
                            credit_line: FinanceLineId::from_uuid(
                                b.try_get("line_id").map_err(db)?,
                            ),
                            amount: money_of(b, "amount_text")?,
                        },
                    )
                    .await?;
                }
                sqlx::query(
                    "UPDATE payment_run_suppliers SET entry_id = $2, reference = $3 WHERE id = $1",
                )
                .bind(p.supplier_row)
                .bind(entry_id.as_uuid())
                .bind(p.reference.as_deref())
                .execute(&mut *tx)
                .await
                .map_err(run_refused)?;
                entries.push(entry_id.as_uuid());
            }
            release(&mut tx, id).await?;
            sqlx::query(
                "UPDATE payment_runs
                 SET status = 'paid', paid_by = $2, paid_at = now(), version = version + 1
                 WHERE id = $1",
            )
            .bind(id.as_uuid())
            .bind(payer.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(run_refused)?;
            audit_run(
                &mut tx,
                meta,
                "finance.payment_run_paid",
                id,
                None,
                json!({"entries": entries}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(|e| refused(e, "account"))?;
        Ok(saved)
    }

    async fn get_run(
        &self,
        organization: OrganizationId,
        id: PaymentRunId,
    ) -> AppResult<Option<PaymentRun>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_run(&mut conn, organization, id).await
    }

    async fn list_runs(
        &self,
        organization: OrganizationId,
        status: Option<RunStatus>,
        page: Page,
    ) -> AppResult<Paged<RunSummary>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(
            "SELECT pr.id, pr.year, pr.number, pr.status::text AS status_text,
                    j.name AS journal_name, pr.pay_date, pr.due_by, pr.total::text AS total_text,
                    (SELECT count(*) FROM payment_run_suppliers ps WHERE ps.run_id = pr.id)
                        AS supplier_count,
                    (SELECT count(*) FROM payment_run_bills rb WHERE rb.run_id = pr.id)
                        AS bill_count,
                    u.display_name AS proposed_by_name, pr.proposed_at
             FROM payment_runs pr
             JOIN finance_journals j ON j.id = pr.journal_id
             JOIN users u ON u.id = pr.proposed_by
             WHERE pr.organization_id = $1
               AND ($2::text IS NULL OR pr.status::text = $2)
               AND ($3::uuid IS NULL OR (pr.proposed_at, pr.id) <
                    (SELECT proposed_at, id FROM payment_runs
                     WHERE organization_id = $1 AND id = $3))
             ORDER BY pr.proposed_at DESC, pr.id DESC
             LIMIT $4",
        )
        .bind(organization.as_uuid())
        .bind(status.map(RunStatus::as_str))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| {
                let year: i16 = r.try_get("year").map_err(db)?;
                let number: i64 = r.try_get("number").map_err(db)?;
                let status: String = r.try_get("status_text").map_err(db)?;
                Ok(RunSummary {
                    id: PaymentRunId::from_uuid(r.try_get("id").map_err(db)?),
                    code: document_code("PR", i32::from(year), number),
                    status: status_of(&status)?,
                    journal_name: r.try_get("journal_name").map_err(db)?,
                    pay_date: r.try_get("pay_date").map_err(db)?,
                    due_by: r.try_get("due_by").map_err(db)?,
                    total: money_of(r, "total_text")?,
                    supplier_count: r.try_get("supplier_count").map_err(db)?,
                    bill_count: r.try_get("bill_count").map_err(db)?,
                    proposed_by_name: r.try_get("proposed_by_name").map_err(db)?,
                    proposed_at: r.try_get("proposed_at").map_err(db)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        Ok(Paged {
            next_cursor: more.then(|| items.last().map(|i| i.id.as_uuid())).flatten(),
            items,
        })
    }
}
