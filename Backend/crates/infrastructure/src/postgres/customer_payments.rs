//! Customer payments in Postgres (plan `finance` phase 5.2): numbered when recorded, posted
//! through the ledger with the allocation matched in the same transaction; re-allocating and
//! reversing under the payment's row lock.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::customer_payments::{
    Allocation, CustomerOpen, CustomerPayment, CustomerPaymentStore, NewPayment, OpenInvoice,
    PayingCustomer, PaymentFilter, PaymentMatch, PaymentMethod, PaymentStatus, ReversalKind,
    Withholding,
};
use medina_application::ports::finance::NewMatch;
use medina_application::ports::payment_runs::PaymentJournal;
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::document_code;
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, FinanceAccountId, FinanceEntryId, FinanceJournalId,
    FinanceLineId, FinanceMatchId, OrganizationId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::finance::{match_in, parse_money, post_in, refused, reverse_in, unmatch_in, user};
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db,
};

fn money_of(r: &PgRow, column: &str) -> AppResult<Money> {
    let text: String = r.try_get(column).map_err(db)?;
    parse_money(&text)
}

fn payment_refused(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((_, c)) if c == "customer_payments_fixed" => {
            AppError::InvalidState("a reversed payment never changes".into())
        }
        _ => refused(e, "customer, branch, journal or invoice"),
    }
}

/// The receipt's code, as SQL, for search.
pub(super) const CODE_SQL: &str = "('RCP-' || p.year || '-' || CASE WHEN p.number < 100000
                         THEN lpad(p.number::text, 5, '0') ELSE p.number::text END)";

/// The match `m` is a refund's, not an invoice's.
pub(super) const REFUND_MATCH_SQL: &str = "EXISTS (SELECT 1 FROM customer_refunds mr
                                       WHERE mr.debit_line_id = m.debit_line_id)";

/// One payment row with its figures; `status` is worked out here so lists can filter on it.
fn select() -> String {
    format!(
        "SELECT * FROM (
           SELECT p.id, p.year, p.number, p.customer_id, p.branch_id, p.journal_id,
                  p.method::text AS method_text, p.payment_date, p.amount::text AS amount_text,
                  p.reference, p.paid_by, p.cheque_bank, p.cheque_date, p.withholding_number,
                  p.withholding_date, p.withholding_amount::text AS withholding_text, p.note,
                  p.at_counter, p.entry_id, p.recorded_by, p.recorded_at, p.reversed_at,
                  p.reverse_reason, p.reversal_kind::text AS reversal_kind_text,
                  p.reversal_entry_id, p.version, p.organization_id,
                  {CODE_SQL} AS code,
                  c.code AS customer_code, c.name AS customer_name, b.name AS branch_name,
                  j.name AS journal_name, e.year AS entry_year, e.number AS entry_number,
                  re.year AS reversal_year, re.number AS reversal_number,
                  ru.display_name AS recorded_by_name, xu.display_name AS reversed_by_name,
                  cl.id AS credit_line_id,
                  CASE WHEN p.reversed_at IS NULL THEN COALESCE(oi.balance_due, 0) ELSE 0 END
                      AS on_account,
                  CASE WHEN p.reversed_at IS NULL THEN COALESCE((
                      SELECT sum(m.amount) FROM finance_matches m
                      WHERE m.credit_line_id = cl.id AND m.undone_at IS NULL
                        AND NOT {REFUND_MATCH_SQL}), 0) ELSE 0 END
                      AS allocated,
                  COALESCE((SELECT sum(rf.amount) FROM customer_refunds rf
                            WHERE rf.payment_id = p.id AND rf.status = 'paid'), 0) AS refunded
           FROM customer_payments p
           JOIN customers c ON c.id = p.customer_id
           JOIN branches b ON b.id = p.branch_id
           JOIN finance_journals j ON j.id = p.journal_id
           JOIN finance_entries e ON e.id = p.entry_id
           LEFT JOIN finance_entries re ON re.id = p.reversal_entry_id
           JOIN users ru ON ru.id = p.recorded_by
           LEFT JOIN users xu ON xu.id = p.reversed_by
           JOIN finance_lines cl ON cl.entry_id = p.entry_id AND cl.customer_id IS NOT NULL
           LEFT JOIN finance_open_items oi ON oi.line_id = cl.id
         ) x
         CROSS JOIN LATERAL (SELECT CASE
             WHEN x.reversed_at IS NOT NULL THEN 'reversed'
             WHEN x.on_account = 0 AND x.allocated = 0 AND x.refunded > 0 THEN 'refunded'
             WHEN x.on_account = 0 THEN 'allocated'
             WHEN x.allocated = 0 THEN 'on_account'
             ELSE 'part_allocated' END AS status_text,
             x.on_account::text AS on_account_text, x.refunded::text AS refunded_text,
             x.allocated::text AS allocated_text) s"
    )
}

fn method_of(text: &str) -> AppResult<PaymentMethod> {
    PaymentMethod::parse(text).ok_or_else(|| AppError::internal(format!("unknown method {text}")))
}

fn status_of(text: &str) -> AppResult<PaymentStatus> {
    Ok(match text {
        "allocated" => PaymentStatus::Allocated,
        "part_allocated" => PaymentStatus::PartAllocated,
        "on_account" => PaymentStatus::OnAccount,
        "refunded" => PaymentStatus::Refunded,
        "reversed" => PaymentStatus::Reversed,
        other => return Err(AppError::internal(format!("unknown status {other}"))),
    })
}

fn payment_row(r: &PgRow) -> AppResult<CustomerPayment> {
    let entry_year: i16 = r.try_get("entry_year").map_err(db)?;
    let entry_number: i64 = r.try_get("entry_number").map_err(db)?;
    let reversal_year: Option<i16> = r.try_get("reversal_year").map_err(db)?;
    let reversal_number: Option<i64> = r.try_get("reversal_number").map_err(db)?;
    let method: String = r.try_get("method_text").map_err(db)?;
    let status: String = r.try_get("status_text").map_err(db)?;
    let withholding_text: Option<String> = r.try_get("withholding_text").map_err(db)?;
    let withholding_number: Option<String> = r.try_get("withholding_number").map_err(db)?;
    let withholding_date: Option<Date> = r.try_get("withholding_date").map_err(db)?;
    let withholding = match (withholding_number, withholding_date, withholding_text) {
        (Some(number), Some(date), Some(amount)) => Some(Withholding {
            number,
            date,
            amount: parse_money(&amount)?,
        }),
        _ => None,
    };
    Ok(CustomerPayment {
        id: CustomerPaymentId::from_uuid(r.try_get("id").map_err(db)?),
        code: r.try_get("code").map_err(db)?,
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_code: r.try_get("customer_code").map_err(db)?,
        customer_name: r.try_get("customer_name").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        journal_id: FinanceJournalId::from_uuid(r.try_get("journal_id").map_err(db)?),
        journal_name: r.try_get("journal_name").map_err(db)?,
        method: method_of(&method)?,
        date: r.try_get("payment_date").map_err(db)?,
        amount: money_of(r, "amount_text")?,
        reference: r.try_get("reference").map_err(db)?,
        paid_by: r.try_get("paid_by").map_err(db)?,
        cheque_bank: r.try_get("cheque_bank").map_err(db)?,
        cheque_date: r.try_get("cheque_date").map_err(db)?,
        withholding,
        note: r.try_get("note").map_err(db)?,
        at_counter: r.try_get("at_counter").map_err(db)?,
        allocated: money_of(r, "allocated_text")?,
        on_account: money_of(r, "on_account_text")?,
        refunded: money_of(r, "refunded_text")?,
        status: status_of(&status)?,
        entry_id: FinanceEntryId::from_uuid(r.try_get("entry_id").map_err(db)?),
        entry_code: document_code("JE", i32::from(entry_year), entry_number),
        credit_line: FinanceLineId::from_uuid(r.try_get("credit_line_id").map_err(db)?),
        recorded_by: UserId::from_uuid(r.try_get("recorded_by").map_err(db)?),
        recorded_by_name: r.try_get("recorded_by_name").map_err(db)?,
        recorded_at: r.try_get("recorded_at").map_err(db)?,
        reversed_by_name: r.try_get("reversed_by_name").map_err(db)?,
        reversed_at: r.try_get("reversed_at").map_err(db)?,
        reverse_reason: r.try_get("reverse_reason").map_err(db)?,
        reversal_kind: r
            .try_get::<Option<String>, _>("reversal_kind_text")
            .map_err(db)?
            .map(|k| {
                ReversalKind::parse(&k)
                    .ok_or_else(|| AppError::internal(format!("stored reversal kind {k}")))
            })
            .transpose()?,
        reversal_entry_id: r
            .try_get::<Option<Uuid>, _>("reversal_entry_id")
            .map_err(db)?
            .map(FinanceEntryId::from_uuid),
        reversal_entry_code: reversal_year
            .zip(reversal_number)
            .map(|(y, n)| document_code("JE", i32::from(y), n)),
        matches: Vec::new(),
        version: r.try_get("version").map_err(db)?,
    })
}

/// The invoice's number as the customer knows it: an opening invoice's old number, else the
/// entry's code.
const DOCUMENT_SQL: &str = "COALESCE(oinv.invoice_number,
    'JE-' || e.year || '-' || CASE WHEN e.number < 100000 THEN lpad(e.number::text, 5, '0')
                                   ELSE e.number::text END)";

async fn matches_of(
    conn: &mut PgConnection,
    credit_line: FinanceLineId,
) -> AppResult<Vec<PaymentMatch>> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT m.id, m.debit_line_id, m.amount::text AS amount_text, e.entry_date,
                {DOCUMENT_SQL} AS document
         FROM finance_matches m
         JOIN finance_lines dl ON dl.id = m.debit_line_id
         JOIN finance_entries e ON e.id = dl.entry_id
         LEFT JOIN opening_invoices oinv
           ON e.source_type = 'opening_invoice' AND oinv.id = e.source_id
         WHERE m.credit_line_id = $1 AND m.undone_at IS NULL AND e.reverses_entry_id IS NULL
           AND NOT {REFUND_MATCH_SQL}
         ORDER BY e.entry_date, m.matched_at, m.id"
    )))
    .bind(credit_line.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(PaymentMatch {
            id: FinanceMatchId::from_uuid(r.try_get("id").map_err(db)?),
            invoice_line: FinanceLineId::from_uuid(r.try_get("debit_line_id").map_err(db)?),
            document: r.try_get("document").map_err(db)?,
            invoice_date: r.try_get("entry_date").map_err(db)?,
            amount: money_of(r, "amount_text")?,
        })
    })
    .collect()
}

async fn load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CustomerPaymentId,
) -> AppResult<Option<CustomerPayment>> {
    let Some(r) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{} WHERE x.organization_id = $1 AND x.id = $2",
        select()
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let mut payment = payment_row(&r)?;
    if payment.status != PaymentStatus::Reversed {
        payment.matches = matches_of(conn, payment.credit_line).await?;
    }
    Ok(Some(payment))
}

async fn must_load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CustomerPaymentId,
) -> AppResult<CustomerPayment> {
    load(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("payment"))
}

/// Locks the payment, checks the version the caller read, and refuses a reversed one.
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CustomerPaymentId,
    expected: i32,
) -> AppResult<(FinanceEntryId, FinanceLineId)> {
    let row = sqlx::query(
        "SELECT p.version, p.reversed_at, p.entry_id, cl.id AS credit_line
         FROM customer_payments p
         JOIN finance_lines cl ON cl.entry_id = p.entry_id AND cl.customer_id IS NOT NULL
         WHERE p.organization_id = $1 AND p.id = $2
         FOR UPDATE OF p",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("payment"))?;
    check_version(row.try_get("version").map_err(db)?, expected)?;
    let reversed: Option<time::OffsetDateTime> = row.try_get("reversed_at").map_err(db)?;
    if reversed.is_some() {
        return Err(AppError::InvalidState("the payment is reversed".into()));
    }
    Ok((
        FinanceEntryId::from_uuid(row.try_get("entry_id").map_err(db)?),
        FinanceLineId::from_uuid(row.try_get("credit_line").map_err(db)?),
    ))
}

/// Undoes the payment's matches to invoices. What was refunded stays refunded.
async fn unmatch_all(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    credit_line: FinanceLineId,
    reason: &str,
) -> AppResult<usize> {
    let live: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT m.id FROM finance_matches m
         WHERE m.credit_line_id = $1 AND m.undone_at IS NULL AND NOT {REFUND_MATCH_SQL}
         ORDER BY m.matched_at, m.id FOR UPDATE OF m"
    )))
    .bind(credit_line.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for id in &live {
        unmatch_in(conn, meta, FinanceMatchId::from_uuid(*id), reason).await?;
    }
    Ok(live.len())
}

async fn allocate(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    credit_line: FinanceLineId,
    allocations: &[Allocation],
) -> AppResult<()> {
    for a in allocations {
        match_in(
            conn,
            meta,
            &NewMatch {
                debit_line: a.line,
                credit_line,
                amount: a.amount,
            },
        )
        .await?;
    }
    Ok(())
}

fn allocation_json(allocations: &[Allocation]) -> serde_json::Value {
    json!(
        allocations
            .iter()
            .map(|a| json!({"line_id": a.line.as_uuid(), "amount": a.amount.to_string()}))
            .collect::<Vec<_>>()
    )
}

async fn audit_payment(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: CustomerPaymentId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "customer_payment",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

/// Records a checked payment inside `tx`: its entry, row, matches, the statement line it was
/// recorded from, audit and the credit rules' run. The caller claims and completes the
/// command's idempotency.
pub(crate) async fn record_in(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    meta: &CommandMeta,
    payment: &NewPayment,
) -> AppResult<()> {
    let org = meta.organization_id;
    let recorder = user(meta)?;
    let year = payment.date.year();
    let number: i64 = sqlx::query_scalar("SELECT next_finance_number($1, 'RCP', $2)")
        .bind(org.as_uuid())
        .bind(year)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
    let entry = post_in(tx, meta, &payment.entry, None).await?;
    sqlx::query(
        "INSERT INTO customer_payments (id, organization_id, year, number,
             customer_id, branch_id, journal_id, method, payment_date, amount,
             reference, paid_by, cheque_bank, cheque_date, withholding_number,
             withholding_date, withholding_amount, note, at_counter, entry_id,
             recorded_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8::customer_payment_method, $9,
                 $10::numeric, $11, $12, $13, $14, $15, $16, $17::numeric, $18, $19,
                 $20, $21)",
    )
    .bind(payment.id.as_uuid())
    .bind(org.as_uuid())
    .bind(i16::try_from(year).map_err(AppError::internal)?)
    .bind(number)
    .bind(payment.customer.as_uuid())
    .bind(payment.branch.as_uuid())
    .bind(payment.journal.as_uuid())
    .bind(payment.method.as_str())
    .bind(payment.date)
    .bind(payment.amount.to_string())
    .bind(payment.reference.as_deref())
    .bind(payment.paid_by.as_deref())
    .bind(payment.cheque_bank.as_deref())
    .bind(payment.cheque_date)
    .bind(payment.withholding.as_ref().map(|w| w.number.as_str()))
    .bind(payment.withholding.as_ref().map(|w| w.date))
    .bind(payment.withholding.as_ref().map(|w| w.amount.to_string()))
    .bind(payment.note.as_deref())
    .bind(payment.at_counter)
    .bind(entry.as_uuid())
    .bind(recorder.as_uuid())
    .execute(&mut **tx)
    .await
    .map_err(payment_refused)?;
    let credit_line: Uuid = sqlx::query_scalar(
        "SELECT id FROM finance_lines WHERE entry_id = $1 AND customer_id IS NOT NULL",
    )
    .bind(entry.as_uuid())
    .fetch_one(&mut **tx)
    .await
    .map_err(db)?;
    allocate(
        tx,
        meta,
        FinanceLineId::from_uuid(credit_line),
        &payment.allocations,
    )
    .await?;
    if let Some(link) = &payment.statement_line {
        super::statement_matching::match_line_in(tx, meta, link, payment.id, payment.customer)
            .await?;
    }
    audit_payment(
        tx,
        meta,
        "finance.customer_payment_recorded",
        payment.id,
        None,
        json!({
            "code": document_code("RCP", year, number),
            "customer_id": payment.customer.as_uuid(),
            "method": payment.method.as_str(),
            "amount": payment.amount.to_string(),
            "reference": payment.reference,
            "withholding": payment.withholding.as_ref().map(|w| json!({
                "number": w.number, "amount": w.amount.to_string(),
            })),
            "at_counter": payment.at_counter,
            "allocations": allocation_json(&payment.allocations),
        }),
    )
    .await?;
    // The credit rules look at the customer again (plan `finance` phase 8.3).
    super::credit_rules::enqueue_customer_rules(
        tx,
        org,
        payment.customer,
        "payment",
        payment.id.as_uuid(),
    )
    .await?;
    Ok(())
}

impl CustomerPaymentStore for PgDirectory {
    async fn paying_customer(
        &self,
        organization: OrganizationId,
        id: CustomerId,
    ) -> AppResult<Option<PayingCustomer>> {
        sqlx::query(
            "SELECT id, code, name, home_branch_id FROM customers
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .map(|r| {
            Ok(PayingCustomer {
                id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                code: r.try_get("code").map_err(db)?,
                name: r.try_get("name").map_err(db)?,
                home_branch: r
                    .try_get::<Option<Uuid>, _>("home_branch_id")
                    .map_err(db)?
                    .map(BranchId::from_uuid),
            })
        })
        .transpose()
    }

    async fn customer_open(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> AppResult<CustomerOpen> {
        let invoices = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT oi.line_id, l.entry_id, oi.entry_date, oi.due_date,
                    oi.amount::text AS amount_text, oi.balance_due::text AS balance_text,
                    {DOCUMENT_SQL} AS document
             FROM finance_open_items oi
             JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
             JOIN finance_lines l ON l.id = oi.line_id
             JOIN finance_entries e ON e.id = l.entry_id
             LEFT JOIN opening_invoices oinv
               ON e.source_type = 'opening_invoice' AND oinv.id = e.source_id
             WHERE oi.organization_id = $1 AND oi.customer_id = $2 AND oi.side = 'debit'
               AND oi.balance_due > 0
             ORDER BY COALESCE(oi.due_date, oi.entry_date), oi.entry_date, e.year, e.number"
        )))
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(OpenInvoice {
                line_id: FinanceLineId::from_uuid(r.try_get("line_id").map_err(db)?),
                entry_id: FinanceEntryId::from_uuid(r.try_get("entry_id").map_err(db)?),
                document: r.try_get("document").map_err(db)?,
                date: r.try_get("entry_date").map_err(db)?,
                due_date: r.try_get("due_date").map_err(db)?,
                amount: money_of(r, "amount_text")?,
                balance_due: money_of(r, "balance_text")?,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
        let on_account: String = sqlx::query_scalar(
            "SELECT COALESCE(sum(oi.balance_due), 0)::text
             FROM finance_open_items oi
             JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
             WHERE oi.organization_id = $1 AND oi.customer_id = $2 AND oi.side = 'credit'",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db)?;
        Ok(CustomerOpen {
            invoices,
            on_account: parse_money(&on_account)?,
        })
    }

    async fn money_journals(&self, organization: OrganizationId) -> AppResult<Vec<PaymentJournal>> {
        sqlx::query(
            "SELECT id, code, name, kind::text AS kind, branch_id, default_account_id, active
             FROM finance_journals
             WHERE organization_id = $1 AND kind IN ('mpesa', 'bank', 'cash') AND active
             ORDER BY code",
        )
        .bind(organization.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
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
        .collect()
    }

    async fn with_reference(
        &self,
        organization: OrganizationId,
        reference: &str,
    ) -> AppResult<Vec<CustomerPayment>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} WHERE x.organization_id = $1 AND upper(btrim(x.reference)) = upper(btrim($2))
             ORDER BY x.id DESC LIMIT 20",
            select()
        )))
        .bind(organization.as_uuid())
        .bind(reference)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(payment_row)
        .collect()
    }

    async fn record_payment(
        &self,
        meta: &CommandMeta,
        payment: &NewPayment,
    ) -> AppResult<CustomerPayment> {
        const SCOPE: &str = "finance.customer_payment.record";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<CustomerPaymentId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                record_in(&mut tx, meta, payment).await?;
                complete(&mut tx, meta, SCOPE, &payment.id).await?;
                payment.id
            }
        };
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(payment_refused)?;
        Ok(saved)
    }

    async fn reallocate(
        &self,
        meta: &CommandMeta,
        id: CustomerPaymentId,
        expected_version: i32,
        allocations: &[Allocation],
        reason: &str,
    ) -> AppResult<CustomerPayment> {
        const SCOPE: &str = "finance.customer_payment.reallocate";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<CustomerPaymentId>(&mut tx, meta, SCOPE).await? {
            let (_, credit_line) = lock(&mut tx, org, id, expected_version).await?;
            let undone = unmatch_all(&mut tx, meta, credit_line, reason).await?;
            allocate(&mut tx, meta, credit_line, allocations).await?;
            sqlx::query("UPDATE customer_payments SET version = version + 1 WHERE id = $1")
                .bind(id.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(payment_refused)?;
            audit_payment(
                &mut tx,
                meta,
                "finance.customer_payment_reallocated",
                id,
                Some(reason),
                json!({"undone": undone, "allocations": allocation_json(allocations)}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(payment_refused)?;
        Ok(saved)
    }

    async fn reverse_payment(
        &self,
        meta: &CommandMeta,
        id: CustomerPaymentId,
        expected_version: i32,
        date: Date,
        reason: &str,
        kind: ReversalKind,
        release_holds: bool,
    ) -> AppResult<CustomerPayment> {
        const SCOPE: &str = "finance.customer_payment.reverse";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<CustomerPaymentId>(&mut tx, meta, SCOPE).await? {
            let reverser = user(meta)?;
            let (entry, credit_line) = lock(&mut tx, org, id, expected_version).await?;
            // Its money went back to the customer, or is about to (finance F6).
            if let Some(refund) = super::refunds::live_on_line(&mut tx, credit_line).await? {
                return Err(AppError::Precondition {
                    code: "PAYMENT_HAS_REFUND",
                    message: format!(
                        "{refund} refunds this payment: reject it, or record that the money came \
                         back, before reversing the payment"
                    ),
                });
            }
            // Money held for orders (finance F3, 4.2.8): finance confirms ending the holds.
            let holds = super::balance_holds::live_on_line(&mut tx, credit_line).await?;
            if !holds.is_empty() && !release_holds {
                let orders: Vec<&str> = holds.iter().map(|(_, o)| o.as_str()).collect();
                return Err(AppError::Precondition {
                    code: "PAYMENT_HAS_HOLDS",
                    message: format!(
                        "this payment's money is held for {}: confirm to end those holds",
                        orders.join(", ")
                    ),
                });
            }
            for (hold, _) in &holds {
                super::balance_holds::release_in(
                    &mut tx,
                    meta,
                    *hold,
                    &format!("the payment was reversed: {reason}")
                        .chars()
                        .take(500)
                        .collect::<String>(),
                )
                .await?;
            }
            let undone = unmatch_all(&mut tx, meta, credit_line, reason).await?;
            let reversal = reverse_in(&mut tx, meta, entry, date, reason).await?;
            sqlx::query(
                "UPDATE customer_payments
                 SET reversed_by = $2, reversed_at = now(), reverse_reason = $3,
                     reversal_entry_id = $4, reversal_kind = $5::payment_reversal_kind,
                     version = version + 1
                 WHERE id = $1",
            )
            .bind(id.as_uuid())
            .bind(reverser.as_uuid())
            .bind(reason)
            .bind(reversal.as_uuid())
            .bind(kind.as_str())
            .execute(&mut *tx)
            .await
            .map_err(payment_refused)?;
            // A mistaken payment leaves its statement line's money to match again (G3); a
            // bounced cheque leaves the line alone: the bank did pay it in.
            let reopened = if kind == ReversalKind::EnteredInError {
                super::statement_matching::reopen_lines_in(&mut tx, meta, id).await?
            } else {
                Vec::new()
            };
            audit_payment(
                &mut tx,
                meta,
                "finance.customer_payment_reversed",
                id,
                Some(reason),
                json!({"undone": undone, "reversal_entry_id": reversal.as_uuid(),
                       "date": date.to_string(), "kind": kind.as_str(),
                       "statement_lines_reopened": reopened}),
            )
            .await?;
            // A bounced cheque or a mistaken payment: the credit rules look again (phase 8.3).
            let customer: Uuid =
                sqlx::query_scalar("SELECT customer_id FROM customer_payments WHERE id = $1")
                    .bind(id.as_uuid())
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
            super::credit_rules::enqueue_customer_rules(
                &mut tx,
                org,
                CustomerId::from_uuid(customer),
                "payment_reversal",
                id.as_uuid(),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(payment_refused)?;
        Ok(saved)
    }

    async fn get_payment(
        &self,
        organization: OrganizationId,
        id: CustomerPaymentId,
    ) -> AppResult<Option<CustomerPayment>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load(&mut conn, organization, id).await
    }

    async fn list_payments(
        &self,
        organization: OrganizationId,
        filter: &PaymentFilter,
        page: Page,
    ) -> AppResult<Paged<CustomerPayment>> {
        let search = filter
            .search
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                format!(
                    "%{}%",
                    s.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            });
        let within: Option<Vec<Uuid>> = filter
            .within
            .as_ref()
            .map(|b| b.iter().map(|b| b.as_uuid()).collect());
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} WHERE x.organization_id = $1
               AND ($2::text IS NULL OR x.code ILIKE $2 OR x.reference ILIKE $2
                    OR x.customer_name ILIKE $2 OR x.customer_code ILIKE $2)
               AND ($3::text IS NULL OR x.method_text = $3)
               AND ($4::text IS NULL OR s.status_text = $4)
               AND ($5::uuid IS NULL OR x.customer_id = $5)
               AND ($6::uuid IS NULL OR x.branch_id = $6)
               AND ($7::date IS NULL OR x.payment_date >= $7)
               AND ($8::date IS NULL OR x.payment_date <= $8)
               AND ($9::uuid[] IS NULL OR x.branch_id = ANY($9))
               AND ($10::uuid IS NULL OR x.id < $10)
             ORDER BY x.id DESC LIMIT $11",
            select()
        )))
        .bind(organization.as_uuid())
        .bind(search)
        .bind(filter.method.map(PaymentMethod::as_str))
        .bind(filter.status.map(PaymentStatus::as_str))
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(filter.branch.map(|b| b.as_uuid()))
        .bind(filter.from)
        .bind(filter.to)
        .bind(within)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(payment_row)
            .collect::<AppResult<Vec<_>>>()?;
        let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
        let next_cursor = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|i| i.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }
}
