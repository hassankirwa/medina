//! Credit notes in Postgres (plan `finance` phase 7.5).
//!
//! Lock order, always the same so two commands never wait on each other in a circle:
//! 1. the idempotency record (`claim`);
//! 2. raise and edit: the invoice row, `FOR UPDATE`, so two notes on one invoice check what is
//!    left to credit one after the other (the `credit_note_lines_within` trigger backs it up);
//! 3. the credit note row, `FOR UPDATE`;
//! 4. approve only: the `CN` number counter, the ledger's own locks inside `post_in`, then the
//!    invoice's open item, matched inside `match_in`.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::credit_notes::{
    CreditNote, CreditNoteDraft, CreditNoteFilter, CreditNoteLine, CreditNoteStore, CreditStep,
};
use medina_application::ports::finance::NewMatch;
use medina_application::{AppError, AppResult};
use std::collections::BTreeMap;

use medina_domain::finance::credit_note::{CreditNoteStatus, Credited};
use medina_domain::finance::entry::document_code;
use medina_domain::finance::money::Money;
use medina_domain::finance::settings::TaxKind;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, FinanceLineId, OrganizationId, SalesInvoiceId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::finance::{match_in, parse_money, post_in, refused, user};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db, peek,
};

fn credit_db(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, c)) if c == "credit_note_lines_within" => AppError::Precondition {
            code: "CREDIT_EXCEEDS_INVOICE",
            message: "this credits more than is left on an invoice line, counting the other \
                      credit notes on it"
                .into(),
        },
        Some((_, c)) if c == "credit_notes_four_eyes" => AppError::SelfApproval,
        Some((_, c)) if c == "credit_notes_fixed" || c == "credit_note_lines_fixed" => {
            AppError::InvalidState("the credit note can't change in its current status".into())
        }
        _ => refused(e, "credit note, invoice or account"),
    }
}

fn parse<T: std::str::FromStr>(text: &str, what: &str) -> AppResult<T> {
    text.parse::<T>()
        .map_err(|_| AppError::internal(format!("unknown {what} {text}")))
}

const SELECT: &str = "SELECT n.id, n.status::text AS status_text, n.year, n.number, n.invoice_id,
        i.year AS invoice_year, i.number AS invoice_number, n.customer_id,
        c.name AS customer_name, n.site_id, b.name AS site_name, n.reason::text AS reason_text,
        n.note, n.net::text AS net_text, n.vat::text AS vat_text, n.gross::text AS gross_text,
        n.created_by, cu.display_name AS created_by_name, n.created_at, n.submitted_at,
        n.decided_by, du.display_name AS decided_by_name, n.decided_at, n.decision_comment,
        n.credit_date, n.entry_id, e.year AS entry_year, e.number AS entry_number,
        n.applied::text AS applied_text, n.cancel_reason, n.version
    FROM credit_notes n
    JOIN sales_invoices i ON i.id = n.invoice_id
    JOIN customers c ON c.id = n.customer_id
    JOIN branches b ON b.id = n.site_id
    JOIN users cu ON cu.id = n.created_by
    LEFT JOIN users du ON du.id = n.decided_by
    LEFT JOIN finance_entries e ON e.id = n.entry_id";

fn note_row(r: &PgRow, lines: Vec<CreditNoteLine>) -> AppResult<CreditNote> {
    let text = |c: &str| r.try_get::<String, _>(c).map_err(db);
    let code = |y: &str, n: &str, prefix: &str| -> AppResult<Option<String>> {
        let year: Option<i16> = r.try_get(y).map_err(db)?;
        let number: Option<i64> = r.try_get(n).map_err(db)?;
        Ok(year
            .zip(number)
            .map(|(y, n)| document_code(prefix, i32::from(y), n)))
    };
    let applied: Option<String> = r.try_get("applied_text").map_err(db)?;
    Ok(CreditNote {
        id: r.try_get("id").map_err(db)?,
        status: parse(&text("status_text")?, "credit note status")?,
        code: code("year", "number", "CN")?,
        invoice_id: SalesInvoiceId::from_uuid(r.try_get("invoice_id").map_err(db)?),
        invoice_code: code("invoice_year", "invoice_number", "INV")?,
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_name: text("customer_name")?,
        site_id: BranchId::from_uuid(r.try_get("site_id").map_err(db)?),
        site_name: text("site_name")?,
        reason: parse(&text("reason_text")?, "credit reason")?,
        note: text("note")?,
        net: parse_money(&text("net_text")?)?,
        vat: parse_money(&text("vat_text")?)?,
        gross: parse_money(&text("gross_text")?)?,
        created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
        created_by_name: text("created_by_name")?,
        created_at: r.try_get("created_at").map_err(db)?,
        submitted_at: r.try_get("submitted_at").map_err(db)?,
        decided_by: r
            .try_get::<Option<Uuid>, _>("decided_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        decided_by_name: r.try_get("decided_by_name").map_err(db)?,
        decided_at: r.try_get("decided_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        credit_date: r.try_get("credit_date").map_err(db)?,
        entry_id: r
            .try_get::<Option<Uuid>, _>("entry_id")
            .map_err(db)?
            .map(FinanceEntryId::from_uuid),
        entry_code: code("entry_year", "entry_number", "JE")?,
        applied: applied.map(|a| parse_money(&a)).transpose()?,
        cancel_reason: r.try_get("cancel_reason").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
        lines,
    })
}

async fn lines_of(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<CreditNoteLine>> {
    let rows = sqlx::query(
        "SELECT l.line_no, l.invoice_line_no, p.display_label AS product_name, il.unit_code,
                l.quantity, l.net::text AS net_text, l.vat::text AS vat_text,
                l.gross::text AS gross_text, l.tax_code, l.tax_kind,
                l.tax_rate::text AS rate_text
         FROM credit_note_lines l
         JOIN sales_invoice_lines il
           ON il.invoice_id = l.invoice_id AND il.line_no = l.invoice_line_no
         JOIN products p ON p.id = il.product_id
         WHERE l.credit_note_id = $1 ORDER BY l.line_no",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let text = |c: &str| r.try_get::<String, _>(c).map_err(db);
            Ok(CreditNoteLine {
                line_no: r.try_get("line_no").map_err(db)?,
                invoice_line_no: r.try_get("invoice_line_no").map_err(db)?,
                product_name: text("product_name")?,
                unit_code: text("unit_code")?,
                quantity: r.try_get("quantity").map_err(db)?,
                net: parse_money(&text("net_text")?)?,
                vat: parse_money(&text("vat_text")?)?,
                gross: parse_money(&text("gross_text")?)?,
                tax_code: text("tax_code")?,
                tax_kind: parse::<TaxKind>(&text("tax_kind")?, "tax kind")?,
                tax_rate: r
                    .try_get::<Option<String>, _>("rate_text")
                    .map_err(db)?
                    .map(|t| Decimal::from_str_exact(&t).map_err(AppError::internal))
                    .transpose()?,
            })
        })
        .collect()
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<CreditNote>> {
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} WHERE n.organization_id = $1 AND n.id = $2"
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
    note_row(&row, lines).map(Some)
}

async fn must_load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<CreditNote> {
    load(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("credit note"))
}

/// Lock 2: the issued invoice; its customer and site.
async fn lock_invoice(
    conn: &mut PgConnection,
    org: OrganizationId,
    invoice: Uuid,
) -> AppResult<(Uuid, Uuid, Option<Uuid>)> {
    let row = sqlx::query(
        "SELECT status, customer_id, site_id, entry_id FROM sales_invoices
         WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(invoice)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("invoice"))?;
    let status: String = row.try_get("status").map_err(db)?;
    if status != "issued" {
        return Err(AppError::InvalidState(format!(
            "a {status} invoice can't be credited; only an issued one"
        )));
    }
    Ok((
        row.try_get("customer_id").map_err(db)?,
        row.try_get("site_id").map_err(db)?,
        row.try_get("entry_id").map_err(db)?,
    ))
}

/// Lock 3: the note's status, invoice, maker and gross.
async fn lock_note(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
    expected_version: i32,
) -> AppResult<(CreditNoteStatus, Uuid, Uuid, Money)> {
    let row = sqlx::query(
        "SELECT status::text AS status_text, version, invoice_id, customer_id,
                gross::text AS gross_text
         FROM credit_notes WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("credit note"))?;
    check_version(row.try_get("version").map_err(db)?, expected_version)?;
    let status: String = row.try_get("status_text").map_err(db)?;
    Ok((
        parse(&status, "credit note status")?,
        row.try_get("invoice_id").map_err(db)?,
        row.try_get("customer_id").map_err(db)?,
        parse_money(&row.try_get::<String, _>("gross_text").map_err(db)?)?,
    ))
}

async fn audit_note(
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
            object_type: "credit_note",
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

fn totals(draft: &CreditNoteDraft) -> AppResult<(Money, Money, Money)> {
    let sum = |f: fn(&medina_application::ports::credit_notes::NewCreditLine) -> Money| {
        draft
            .lines
            .iter()
            .try_fold(Money::ZERO, |acc, l| acc.checked_add(f(l)))
            .ok_or_else(|| AppError::field("lines", "the credit note's total is too large"))
    };
    Ok((
        sum(|l| l.figures.net)?,
        sum(|l| l.figures.vat)?,
        sum(|l| l.figures.gross)?,
    ))
}

async fn insert_lines(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
    invoice: Uuid,
    draft: &CreditNoteDraft,
) -> AppResult<()> {
    for (i, l) in draft.lines.iter().enumerate() {
        sqlx::query(
            "INSERT INTO credit_note_lines (credit_note_id, line_no, organization_id, invoice_id,
                 invoice_line_no, quantity, net, vat, gross, tax_code, tax_kind, tax_rate)
             VALUES ($1, $2, $3, $4, $5, $6, $7::numeric, $8::numeric, $9::numeric, $10, $11,
                     $12::numeric)",
        )
        .bind(id)
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(org.as_uuid())
        .bind(invoice)
        .bind(l.invoice_line_no)
        .bind(l.figures.quantity)
        .bind(l.figures.net.to_string())
        .bind(l.figures.vat.to_string())
        .bind(l.figures.gross.to_string())
        .bind(&l.tax_code)
        .bind(l.tax_kind.as_str())
        .bind(l.tax_rate.map(|r| r.to_string()))
        .execute(&mut *conn)
        .await
        .map_err(credit_db)?;
    }
    Ok(())
}

fn wrong_status(status: CreditNoteStatus, step: &str) -> AppError {
    AppError::InvalidState(format!("a {status} credit note can't be {step}"))
}

/// Approves and posts: numbered, posted, applied to the invoice up to what is still due.
#[allow(clippy::too_many_arguments)]
async fn post_note(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    id: Uuid,
    invoice: Uuid,
    customer: Uuid,
    gross: Money,
    entry: &medina_domain::finance::entry::EntryDraft,
    comment: Option<&str>,
) -> AppResult<()> {
    let org = meta.organization_id;
    let approver = user(meta)?;
    let year = entry.date.year();
    let number: i64 = sqlx::query_scalar("SELECT next_finance_number($1, 'CN', $2)")
        .bind(org.as_uuid())
        .bind(year)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    let code = document_code("CN", year, number);
    let mut posted = entry.clone();
    posted.description = Some(match &entry.description {
        Some(d) => format!("{code}: {d}"),
        None => code.clone(),
    });
    let entry_id = post_in(conn, meta, &posted, None).await?;
    // The invoice's receivable line, still open, and this note's receivable credit.
    let open = sqlx::query(
        "SELECT fl.id, oi.balance_due::text AS due_text
         FROM sales_invoices i
         JOIN finance_lines fl ON fl.entry_id = i.entry_id AND fl.customer_id = i.customer_id
         JOIN finance_open_items oi ON oi.line_id = fl.id AND oi.side = 'debit'
         WHERE i.id = $1 AND fl.customer_id = $2
         ORDER BY fl.line_no LIMIT 1",
    )
    .bind(invoice)
    .bind(customer)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?;
    let credit_line: Uuid = sqlx::query_scalar(
        "SELECT fl.id FROM finance_lines fl
         JOIN finance_open_items oi ON oi.line_id = fl.id AND oi.side = 'credit'
         WHERE fl.entry_id = $1 ORDER BY fl.line_no LIMIT 1",
    )
    .bind(entry_id.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let mut applied = Money::ZERO;
    if let Some(row) = open {
        let due = parse_money(&row.try_get::<String, _>("due_text").map_err(db)?)?;
        applied = if due < gross { due } else { gross };
        if !applied.is_zero() {
            match_in(
                conn,
                meta,
                &NewMatch {
                    debit_line: FinanceLineId::from_uuid(row.try_get("id").map_err(db)?),
                    credit_line: FinanceLineId::from_uuid(credit_line),
                    amount: applied,
                },
            )
            .await?;
        }
    }
    sqlx::query(
        "UPDATE credit_notes
         SET status = 'posted', decided_by = $2, decided_at = now(), decision_comment = $3,
             credit_date = $4, year = $5, number = $6, entry_id = $7, applied = $8::numeric,
             version = version + 1
         WHERE id = $1",
    )
    .bind(id)
    .bind(approver.as_uuid())
    .bind(comment)
    .bind(entry.date)
    .bind(i16::try_from(year).map_err(AppError::internal)?)
    .bind(number)
    .bind(entry_id.as_uuid())
    .bind(applied.to_string())
    .execute(&mut *conn)
    .await
    .map_err(credit_db)?;
    // The credit rules look at the customer again (plan `finance` phase 8.3).
    super::credit_rules::enqueue_customer_rules(
        conn,
        org,
        CustomerId::from_uuid(customer),
        "credit_note",
        id,
    )
    .await?;
    audit_note(
        conn,
        meta,
        "finance.credit_note_posted",
        id,
        comment,
        json!({"code": code, "entry_id": entry_id.as_uuid(), "applied": applied.to_string(),
               "on_account": gross.checked_sub(applied).map(|m| m.to_string())}),
    )
    .await
}

impl CreditNoteStore for PgDirectory {
    async fn replayed_credit_note(&self, meta: &CommandMeta) -> AppResult<Option<CreditNote>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        match peek::<Uuid>(&mut conn, meta, "finance.credit_note.create").await? {
            None => Ok(None),
            Some(id) => load(&mut conn, meta.organization_id, id).await,
        }
    }

    async fn credited_on_invoice(
        &self,
        organization: OrganizationId,
        invoice: SalesInvoiceId,
        except: Option<Uuid>,
    ) -> AppResult<BTreeMap<i16, Credited>> {
        let rows = sqlx::query(
            "SELECT l.invoice_line_no, sum(l.quantity)::bigint AS quantity,
                    sum(l.net)::text AS net_text, sum(l.vat)::text AS vat_text
             FROM credit_note_lines l JOIN credit_notes n ON n.id = l.credit_note_id
             WHERE n.organization_id = $1 AND l.invoice_id = $2
               AND n.status NOT IN ('cancelled', 'reversed')
               AND ($3::uuid IS NULL OR n.id <> $3)
             GROUP BY l.invoice_line_no",
        )
        .bind(organization.as_uuid())
        .bind(invoice.as_uuid())
        .bind(except)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                Ok((
                    r.try_get::<i16, _>("invoice_line_no").map_err(db)?,
                    Credited {
                        quantity: r.try_get("quantity").map_err(db)?,
                        net: parse_money(&r.try_get::<String, _>("net_text").map_err(db)?)?,
                        vat: parse_money(&r.try_get::<String, _>("vat_text").map_err(db)?)?,
                    },
                ))
            })
            .collect()
    }

    async fn create_credit_note(
        &self,
        meta: &CommandMeta,
        invoice: SalesInvoiceId,
        draft: &CreditNoteDraft,
    ) -> AppResult<CreditNote> {
        const SCOPE: &str = "finance.credit_note.create";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let maker = user(meta)?;
                let (customer, site, _) = lock_invoice(&mut tx, org, invoice.as_uuid()).await?;
                let (net, vat, gross) = totals(draft)?;
                let id = Uuid::now_v7();
                sqlx::query(
                    "INSERT INTO credit_notes (id, organization_id, invoice_id, customer_id,
                         site_id, reason, note, net, vat, gross, created_by)
                     VALUES ($1, $2, $3, $4, $5, $6::credit_note_reason, $7, $8::numeric,
                             $9::numeric, $10::numeric, $11)",
                )
                .bind(id)
                .bind(org.as_uuid())
                .bind(invoice.as_uuid())
                .bind(customer)
                .bind(site)
                .bind(draft.reason.as_str())
                .bind(&draft.note)
                .bind(net.to_string())
                .bind(vat.to_string())
                .bind(gross.to_string())
                .bind(maker.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(credit_db)?;
                insert_lines(&mut tx, org, id, invoice.as_uuid(), draft).await?;
                audit_note(
                    &mut tx,
                    meta,
                    "finance.credit_note_raised",
                    id,
                    Some(&draft.note),
                    json!({"invoice_id": invoice.as_uuid(), "reason": draft.reason.as_str(),
                           "lines": draft.lines.len(), "gross": gross.to_string()}),
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &id).await?;
                id
            }
        };
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(credit_db)?;
        Ok(saved)
    }

    async fn update_credit_note(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        draft: &CreditNoteDraft,
    ) -> AppResult<CreditNote> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let invoice: Uuid = sqlx::query_scalar(
            "SELECT invoice_id FROM credit_notes WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("credit note"))?;
        lock_invoice(&mut tx, org, invoice).await?;
        let (status, _, _, _) = lock_note(&mut tx, org, id, expected_version).await?;
        if !status.editable() {
            return Err(wrong_status(status, "edited"));
        }
        sqlx::query("DELETE FROM credit_note_lines WHERE credit_note_id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(credit_db)?;
        let (net, vat, gross) = totals(draft)?;
        sqlx::query(
            "UPDATE credit_notes
             SET reason = $2::credit_note_reason, note = $3, net = $4::numeric,
                 vat = $5::numeric, gross = $6::numeric, version = version + 1
             WHERE id = $1",
        )
        .bind(id)
        .bind(draft.reason.as_str())
        .bind(&draft.note)
        .bind(net.to_string())
        .bind(vat.to_string())
        .bind(gross.to_string())
        .execute(&mut *tx)
        .await
        .map_err(credit_db)?;
        insert_lines(&mut tx, org, id, invoice, draft).await?;
        audit_note(
            &mut tx,
            meta,
            "finance.credit_note_edited",
            id,
            None,
            json!({"reason": draft.reason.as_str(), "lines": draft.lines.len(),
                   "gross": gross.to_string()}),
        )
        .await?;
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(credit_db)?;
        Ok(saved)
    }

    async fn step_credit_note(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: CreditStep<'_>,
    ) -> AppResult<CreditNote> {
        const SCOPE: &str = "finance.credit_note.step";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let actor = user(meta)?;
            // Submitting and approving re-check, under the invoice's lock (taken before the
            // note's, as raise and edit do), that the invoice is still issued: a reversed
            // invoice is never credited.
            if matches!(step, CreditStep::Submit | CreditStep::Approve { .. }) {
                let invoice: Uuid = sqlx::query_scalar(
                    "SELECT invoice_id FROM credit_notes WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(AppError::NotFound("credit note"))?;
                lock_invoice(&mut tx, org, invoice).await?;
            }
            let (status, invoice, customer, gross) =
                lock_note(&mut tx, org, id, expected_version).await?;
            match step {
                CreditStep::Submit => {
                    if !status.editable() {
                        return Err(wrong_status(status, "submitted"));
                    }
                    sqlx::query(
                        "UPDATE credit_notes
                         SET status = 'awaiting_approval', submitted_at = now(), decided_by = NULL,
                             decided_at = NULL, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .map_err(credit_db)?;
                    audit_note(
                        &mut tx,
                        meta,
                        "finance.credit_note_submitted",
                        id,
                        None,
                        json!({}),
                    )
                    .await?;
                }
                CreditStep::SendBack { comment } => {
                    if status != CreditNoteStatus::AwaitingApproval {
                        return Err(wrong_status(status, "sent back"));
                    }
                    sqlx::query(
                        "UPDATE credit_notes
                         SET status = 'sent_back', decided_by = $2, decided_at = now(),
                             decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(credit_db)?;
                    audit_note(
                        &mut tx,
                        meta,
                        "finance.credit_note_sent_back",
                        id,
                        Some(comment),
                        json!({}),
                    )
                    .await?;
                }
                CreditStep::Cancel { reason } => {
                    if !matches!(
                        status,
                        CreditNoteStatus::Draft
                            | CreditNoteStatus::AwaitingApproval
                            | CreditNoteStatus::SentBack
                    ) {
                        return Err(wrong_status(status, "cancelled"));
                    }
                    sqlx::query(
                        "UPDATE credit_notes
                         SET status = 'cancelled', cancelled_by = $2, cancelled_at = now(),
                             cancel_reason = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id)
                    .bind(actor.as_uuid())
                    .bind(reason)
                    .execute(&mut *tx)
                    .await
                    .map_err(credit_db)?;
                    audit_note(
                        &mut tx,
                        meta,
                        "finance.credit_note_cancelled",
                        id,
                        Some(reason),
                        json!({}),
                    )
                    .await?;
                }
                CreditStep::Approve { entry, comment } => {
                    if status != CreditNoteStatus::AwaitingApproval {
                        return Err(wrong_status(status, "approved"));
                    }
                    let entry = entry.ok_or_else(|| wrong_status(status, "approved"))?;
                    post_note(&mut tx, meta, id, invoice, customer, gross, entry, comment).await?;
                }
            }
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(credit_db)?;
        Ok(saved)
    }

    async fn get_credit_note(
        &self,
        organization: OrganizationId,
        id: Uuid,
    ) -> AppResult<Option<CreditNote>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id).await
    }

    async fn list_credit_notes(
        &self,
        organization: OrganizationId,
        filter: &CreditNoteFilter,
        page: Page,
    ) -> AppResult<Paged<CreditNote>> {
        let sites: Option<Vec<Uuid>> = filter
            .sites
            .as_ref()
            .map(|s| s.iter().map(|b| b.as_uuid()).collect());
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT}
             WHERE n.organization_id = $1
               AND ($2::text IS NULL OR n.status::text = $2)
               AND ($3::uuid IS NULL OR n.customer_id = $3)
               AND ($4::uuid IS NULL OR n.invoice_id = $4)
               AND ($5::uuid[] IS NULL OR n.site_id = ANY($5))
               AND ($6::uuid IS NULL OR (n.created_at, n.id) <
                    (SELECT created_at, id FROM credit_notes
                     WHERE organization_id = $1 AND id = $6))
             ORDER BY n.created_at DESC, n.id DESC
             LIMIT $7"
        )))
        .bind(organization.as_uuid())
        .bind(filter.status.map(CreditNoteStatus::as_str))
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(filter.invoice.map(|i| i.as_uuid()))
        .bind(sites)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| note_row(r, Vec::new()))
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        Ok(Paged {
            next_cursor: more.then(|| items.last().map(|i| i.id)).flatten(),
            items,
        })
    }
}
