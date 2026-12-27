//! Statement matching in Postgres (plan `finance` phase 6): imported M-Pesa and bank lines, what
//! each was matched to, and the cheque register's banked and cleared dates.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::customer_payments::{NewPayment, ReversalKind, StatementLink};
use medina_application::ports::statement_matching::{
    CandidateCustomer, CandidatePayment, Candidates, Cheque, ChequeStep, LineFilter, LinePart,
    LineStatus, MatchReason, NewStatementImport, StatementImport, StatementLine, StatementStore,
};
use medina_application::statement_files::{SkippedRow, StatementSource};
use medina_application::{AppError, AppResult};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    CustomerId, CustomerPaymentId, FinanceJournalId, OrganizationId, StatementImportId,
    StatementLineId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::customer_payments::CODE_SQL;
use super::finance::user;
use super::support::{AuditEntry, Claim, audit_meta, check_version, claim, complete, db};

fn decimal_of(r: &PgRow, column: &str) -> AppResult<Decimal> {
    let text: String = r.try_get(column).map_err(db)?;
    text.parse()
        .map_err(|_| AppError::internal("bad amount in the database"))
}

fn source_of(text: &str) -> AppResult<StatementSource> {
    StatementSource::parse(text).ok_or_else(|| AppError::internal("unknown statement source"))
}

const LINE_SELECT: &str = "SELECT l.id, l.import_id, l.journal_id, j.name AS journal_name,
       l.source::text AS source_text, l.row_no, l.line_date, l.line_time, l.reference, l.details,
       l.payer_phone, l.payer_name, l.account_ref, l.amount::text AS amount_text,
       l.status::text AS status_text, l.customer_id, c.code AS customer_code,
       c.name AS customer_name, l.match_reason, l.confidence, l.payment_id,
       CASE WHEN p.id IS NULL THEN NULL ELSE ('RCP-' || p.year || '-' || CASE WHEN p.number < 100000
            THEN lpad(p.number::text, 5, '0') ELSE p.number::text END) END AS payment_code,
       l.set_aside_reason, du.display_name AS decided_by_name, l.decided_at, l.version,
       (SELECT coalesce(json_agg(json_build_object(
                    'payment_id', sp.payment_id,
                    'payment_code', 'RCP-' || pp.year || '-' || CASE WHEN pp.number < 100000
                        THEN lpad(pp.number::text, 5, '0') ELSE pp.number::text END,
                    'customer_id', sp.customer_id, 'customer_name', sc.name,
                    'amount', sp.amount::text, 'undone_at', sp.undone_at)
                    ORDER BY sp.created_at, sp.payment_id), '[]'::json)
          FROM statement_line_payments sp
          JOIN customer_payments pp ON pp.id = sp.payment_id
          JOIN customers sc ON sc.id = sp.customer_id
         WHERE sp.organization_id = l.organization_id AND sp.line_id = l.id) AS parts_json
     FROM statement_lines l
     JOIN finance_journals j ON j.id = l.journal_id
     LEFT JOIN customers c ON c.id = l.customer_id
     LEFT JOIN customer_payments p ON p.id = l.payment_id
     LEFT JOIN users du ON du.id = l.decided_by";

fn line_row(r: &PgRow) -> AppResult<StatementLine> {
    let status: String = r.try_get("status_text").map_err(db)?;
    let reason: Option<String> = r.try_get("match_reason").map_err(db)?;
    let row: i32 = r.try_get("row_no").map_err(db)?;
    Ok(StatementLine {
        id: StatementLineId::from_uuid(r.try_get("id").map_err(db)?),
        import_id: StatementImportId::from_uuid(r.try_get("import_id").map_err(db)?),
        journal_id: FinanceJournalId::from_uuid(r.try_get("journal_id").map_err(db)?),
        journal_name: r.try_get("journal_name").map_err(db)?,
        source: source_of(&r.try_get::<String, _>("source_text").map_err(db)?)?,
        row: u32::try_from(row).map_err(AppError::internal)?,
        date: r.try_get("line_date").map_err(db)?,
        time: r.try_get("line_time").map_err(db)?,
        reference: r.try_get("reference").map_err(db)?,
        details: r.try_get("details").map_err(db)?,
        payer_phone: r.try_get("payer_phone").map_err(db)?,
        payer_name: r.try_get("payer_name").map_err(db)?,
        account_ref: r.try_get("account_ref").map_err(db)?,
        amount: decimal_of(r, "amount_text")?,
        status: LineStatus::parse(&status)
            .ok_or_else(|| AppError::internal("unknown statement line status"))?,
        customer_id: r
            .try_get::<Option<Uuid>, _>("customer_id")
            .map_err(db)?
            .map(CustomerId::from_uuid),
        customer_code: r.try_get("customer_code").map_err(db)?,
        customer_name: r.try_get("customer_name").map_err(db)?,
        reason: reason.as_deref().and_then(MatchReason::parse),
        confidence: r.try_get("confidence").map_err(db)?,
        payment_id: r
            .try_get::<Option<Uuid>, _>("payment_id")
            .map_err(db)?
            .map(CustomerPaymentId::from_uuid),
        payment_code: r.try_get("payment_code").map_err(db)?,
        set_aside_reason: r.try_get("set_aside_reason").map_err(db)?,
        decided_by_name: r.try_get("decided_by_name").map_err(db)?,
        decided_at: r.try_get("decided_at").map_err(db)?,
        parts: parts_of(r)?,
        version: r.try_get("version").map_err(db)?,
    })
}

#[derive(serde::Deserialize)]
struct PartJson {
    payment_id: Uuid,
    payment_code: String,
    customer_id: Uuid,
    customer_name: String,
    amount: String,
    #[serde(with = "time::serde::rfc3339::option", default)]
    undone_at: Option<time::OffsetDateTime>,
}

fn parts_of(r: &PgRow) -> AppResult<Vec<LinePart>> {
    let raw: serde_json::Value = r.try_get("parts_json").map_err(db)?;
    let parts: Vec<PartJson> = serde_json::from_value(raw).map_err(AppError::internal)?;
    parts
        .into_iter()
        .map(|p| {
            Ok(LinePart {
                payment_id: CustomerPaymentId::from_uuid(p.payment_id),
                payment_code: p.payment_code,
                customer_id: CustomerId::from_uuid(p.customer_id),
                customer_name: p.customer_name,
                amount: p
                    .amount
                    .parse()
                    .map_err(|_| AppError::internal("bad part amount in the database"))?,
                undone_at: p.undone_at,
            })
        })
        .collect()
}

const IMPORT_SELECT: &str = "SELECT i.id, i.source::text AS source_text, i.journal_id,
       j.name AS journal_name, i.file_name, i.lines_read, i.lines_new, i.lines_skipped,
       i.rows_unreadable, i.imported_by, u.display_name AS imported_by_name, i.imported_at
     FROM statement_imports i
     JOIN finance_journals j ON j.id = i.journal_id
     JOIN users u ON u.id = i.imported_by";

fn count(r: &PgRow, column: &str) -> AppResult<u32> {
    let n: i32 = r.try_get(column).map_err(db)?;
    u32::try_from(n).map_err(AppError::internal)
}

fn import_row(r: &PgRow) -> AppResult<StatementImport> {
    let unreadable: serde_json::Value = r.try_get("rows_unreadable").map_err(db)?;
    let unreadable = unreadable
        .as_array()
        .map(|rows| {
            rows.iter()
                .map(|x| SkippedRow {
                    row: x["row"]
                        .as_u64()
                        .and_then(|n| u32::try_from(n).ok())
                        .unwrap_or(0),
                    reason: x["reason"].as_str().unwrap_or_default().to_owned(),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(StatementImport {
        id: StatementImportId::from_uuid(r.try_get("id").map_err(db)?),
        source: source_of(&r.try_get::<String, _>("source_text").map_err(db)?)?,
        journal_id: FinanceJournalId::from_uuid(r.try_get("journal_id").map_err(db)?),
        journal_name: r.try_get("journal_name").map_err(db)?,
        file_name: r.try_get("file_name").map_err(db)?,
        lines_read: count(r, "lines_read")?,
        lines_new: count(r, "lines_new")?,
        lines_skipped: count(r, "lines_skipped")?,
        unreadable,
        imported_by: UserId::from_uuid(r.try_get("imported_by").map_err(db)?),
        imported_by_name: r.try_get("imported_by_name").map_err(db)?,
        imported_at: r.try_get("imported_at").map_err(db)?,
    })
}

fn page_out<T>(mut items: Vec<T>, page: Page, id: impl Fn(&T) -> Uuid) -> AppResult<Paged<T>> {
    let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
    let next_cursor = if items.len() > limit {
        items.truncate(limit);
        items.last().map(&id)
    } else {
        None
    };
    Ok(Paged { items, next_cursor })
}

async fn line_in(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: StatementLineId,
) -> AppResult<Option<StatementLine>> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{LINE_SELECT} WHERE l.organization_id = $1 AND l.id = $2"
    )))
    .bind(organization.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(line_row)
    .transpose()
}

/// Why an update that changed no row did nothing.
async fn not_changed(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: StatementLineId,
    expected_version: i32,
) -> AppError {
    match line_in(conn, organization, id).await {
        Ok(None) => AppError::NotFound("statement line"),
        Ok(Some(l)) if l.version != expected_version => AppError::VersionConflict,
        Ok(Some(l)) => AppError::InvalidState(format!(
            "this line is already {}",
            l.status.as_str().replace('_', " ")
        )),
        Err(e) => e,
    }
}

/// Decides an open (unmatched or suggested) line, at its version, and audits it.
#[allow(clippy::too_many_arguments)]
async fn decide_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    id: StatementLineId,
    expected_version: i32,
    status: LineStatus,
    payment: Option<CustomerPaymentId>,
    customer: Option<CustomerId>,
    reason: Option<MatchReason>,
    set_aside_reason: Option<&str>,
    action: &'static str,
) -> AppResult<()> {
    let by = user(meta)?;
    let changed = sqlx::query(
        "UPDATE statement_lines
         SET status = $4::statement_line_status,
             payment_id = COALESCE($5, payment_id),
             customer_id = COALESCE($6, customer_id),
             match_reason = COALESCE($7, match_reason),
             confidence = COALESCE($8, confidence),
             set_aside_reason = $9,
             decided_by = $10, decided_at = now(), version = version + 1
         WHERE organization_id = $1 AND id = $2 AND version = $3
           AND status IN ('unmatched', 'suggested')",
    )
    .bind(meta.organization_id.as_uuid())
    .bind(id.as_uuid())
    .bind(expected_version)
    .bind(status.as_str())
    .bind(payment.map(|p| p.as_uuid()))
    .bind(customer.map(|c| c.as_uuid()))
    .bind(reason.map(MatchReason::as_str))
    .bind(reason.map(MatchReason::confidence))
    .bind(set_aside_reason)
    .bind(by.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(|e| match super::support::constraint(&e) {
        Some((_, c)) if c == "statement_lines_payment_once" => AppError::Precondition {
            code: "PAYMENT_ALREADY_MATCHED",
            message: "that payment already stands for another statement line".into(),
        },
        _ => db(e),
    })?
    .rows_affected();
    if changed == 0 {
        return Err(not_changed(conn, meta.organization_id, id, expected_version).await);
    }
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "statement_line",
            object_id: Some(id.as_uuid()),
            reason: set_aside_reason,
            changes: json!({
                "status": status.as_str(),
                "payment_id": payment.map(|p| p.as_uuid()),
                "customer_id": customer.map(|c| c.as_uuid()),
                "reason": reason.map(MatchReason::as_str),
            }),
        },
    )
    .await
}

/// Marks a line matched to a payment recorded from it, in the payment's transaction.
/// Puts back to unmatched every line a payment reversed as entered in error stood for: a
/// split part is undone (kept as history) and its line reopened for what is now open; a
/// plain match is cleared. Inside the reversal's transaction.
pub(crate) async fn reopen_lines_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    payment: CustomerPaymentId,
) -> AppResult<Vec<Uuid>> {
    let by = user(meta)?;
    let org = meta.organization_id.as_uuid();
    let mut lines: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE statement_line_payments SET undone_at = now(), undone_by = $3
         WHERE organization_id = $1 AND payment_id = $2 AND undone_at IS NULL
         RETURNING line_id",
    )
    .bind(org)
    .bind(payment.as_uuid())
    .bind(by.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    let plain: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM statement_lines
         WHERE organization_id = $1 AND payment_id = $2 AND status = 'matched'",
    )
    .bind(org)
    .bind(payment.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    lines.extend(plain);
    lines.sort();
    lines.dedup();
    let mut reopened = Vec::new();
    for line in lines {
        let changed = sqlx::query(
            "UPDATE statement_lines
             SET status = 'unmatched', payment_id = NULL, customer_id = NULL,
                 match_reason = NULL, confidence = NULL, decided_by = NULL, decided_at = NULL,
                 version = version + 1
             WHERE organization_id = $1 AND id = $2 AND status = 'matched'",
        )
        .bind(org)
        .bind(line)
        .execute(&mut *conn)
        .await
        .map_err(db)?
        .rows_affected();
        if changed == 0 {
            continue;
        }
        audit_meta(
            conn,
            meta,
            AuditEntry {
                action: "finance.statement_line_reopened",
                object_type: "statement_line",
                object_id: Some(line),
                reason: None,
                changes: json!({"status": "unmatched",
                                "reversed_payment_id": payment.as_uuid()}),
            },
        )
        .await?;
        reopened.push(line);
    }
    Ok(reopened)
}

pub(crate) async fn match_line_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    link: &StatementLink,
    payment: CustomerPaymentId,
    customer: CustomerId,
) -> AppResult<()> {
    decide_in(
        conn,
        meta,
        link.id,
        link.expected_version,
        LineStatus::Matched,
        Some(payment),
        Some(customer),
        Some(link.reason),
        None,
        "finance.statement_line_matched",
    )
    .await
}

impl PgDirectory {
    #[allow(clippy::too_many_arguments)]
    async fn decide(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        status: LineStatus,
        payment: Option<CustomerPaymentId>,
        customer: Option<CustomerId>,
        reason: Option<MatchReason>,
        set_aside_reason: Option<&str>,
        action: &'static str,
    ) -> AppResult<StatementLine> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        decide_in(
            &mut tx,
            meta,
            id,
            expected_version,
            status,
            payment,
            customer,
            reason,
            set_aside_reason,
            action,
        )
        .await?;
        let line = line_in(&mut tx, meta.organization_id, id)
            .await?
            .ok_or(AppError::NotFound("statement line"))?;
        tx.commit().await.map_err(db)?;
        Ok(line)
    }
}

const CHEQUE_SELECT: &str = "SELECT p.id, p.reference, p.cheque_bank, p.customer_id,
       c.name AS customer_name, p.amount::text AS amount_text, p.payment_date, p.banked_on,
       p.cleared_on, p.reversed_at, p.reversal_kind::text AS reversal_kind_text, p.version,
       p.method::text AS method_text";

fn cheque_row(r: &PgRow) -> AppResult<Cheque> {
    Ok(Cheque {
        payment_id: CustomerPaymentId::from_uuid(r.try_get("id").map_err(db)?),
        payment_code: r.try_get("code").map_err(db)?,
        number: r
            .try_get::<Option<String>, _>("reference")
            .map_err(db)?
            .unwrap_or_default(),
        bank: r.try_get("cheque_bank").map_err(db)?,
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_name: r.try_get("customer_name").map_err(db)?,
        amount: decimal_of(r, "amount_text")?,
        received_on: r.try_get("payment_date").map_err(db)?,
        banked_on: r.try_get("banked_on").map_err(db)?,
        cleared_on: r.try_get("cleared_on").map_err(db)?,
        reversed_at: r.try_get("reversed_at").map_err(db)?,
        reversal_kind: r
            .try_get::<Option<String>, _>("reversal_kind_text")
            .map_err(db)?
            .map(|k| {
                ReversalKind::parse(&k)
                    .ok_or_else(|| AppError::internal(format!("stored reversal kind {k}")))
            })
            .transpose()?,
        version: r.try_get("version").map_err(db)?,
    })
}

fn cheque_sql(tail: &str) -> String {
    format!(
        "{CHEQUE_SELECT}, {CODE_SQL} AS code
         FROM customer_payments p JOIN customers c ON c.id = p.customer_id
         WHERE p.organization_id = $1 AND p.method = 'cheque' {tail}"
    )
}

impl StatementStore for PgDirectory {
    async fn payments_on_lines(
        &self,
        organization: OrganizationId,
        payments: &[CustomerPaymentId],
    ) -> AppResult<Vec<CustomerPaymentId>> {
        let ids: Vec<Uuid> = payments.iter().map(|p| p.as_uuid()).collect();
        let on: Vec<Uuid> = sqlx::query_scalar(
            "SELECT p FROM unnest($2::uuid[]) AS p
             WHERE EXISTS (SELECT 1 FROM statement_lines l
                           WHERE l.organization_id = $1 AND l.payment_id = p
                             AND l.status IN ('matched', 'bounced'))
                OR EXISTS (SELECT 1 FROM statement_line_payments sp
                           WHERE sp.organization_id = $1 AND sp.payment_id = p
                             AND sp.undone_at IS NULL)",
        )
        .bind(organization.as_uuid())
        .bind(&ids)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        Ok(on.into_iter().map(CustomerPaymentId::from_uuid).collect())
    }

    async fn candidates(
        &self,
        organization: OrganizationId,
        code_keys: &[String],
        phones: &[String],
        details: &[String],
        references: &[String],
    ) -> AppResult<Candidates> {
        let customer = |r: &PgRow| -> AppResult<CandidateCustomer> {
            Ok(CandidateCustomer {
                id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                code: r.try_get("code").map_err(db)?,
                name: r.try_get("name").map_err(db)?,
            })
        };
        let by_code = sqlx::query(
            "SELECT k.key, c.id, c.code, c.name
             FROM unnest($2::text[]) AS k(key)
             JOIN customers c ON c.organization_id = $1
              AND (upper(regexp_replace(c.code, '[^A-Za-z0-9]', '', 'g')) = k.key
                   OR upper(regexp_replace(c.legacy_code, '[^A-Za-z0-9]', '', 'g')) = k.key)",
        )
        .bind(organization.as_uuid())
        .bind(code_keys)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| Ok((r.try_get("key").map_err(db)?, customer(r)?)))
        .collect::<AppResult<Vec<_>>>()?;
        let by_phone = sqlx::query(
            "SELECT DISTINCT k.phone, c.id, c.code, c.name
             FROM unnest($2::text[]) AS k(phone)
             JOIN customer_contacts cc ON cc.organization_id = $1
              AND cc.phone_normalized = k.phone
             JOIN customers c ON c.id = cc.customer_id",
        )
        .bind(organization.as_uuid())
        .bind(phones)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| Ok((r.try_get("phone").map_err(db)?, customer(r)?)))
        .collect::<AppResult<Vec<_>>>()?;
        // A customer's name (legal endings dropped, five letters or more) inside the details.
        let by_name = sqlx::query(
            "SELECT d.i, c.id, c.code, c.name
             FROM unnest($2::text[]) WITH ORDINALITY AS d(text, i)
             JOIN LATERAL (
               SELECT c.id, c.code, c.name,
                      regexp_replace(upper(btrim(c.name)),
                          '[[:space:]]+(LTD|LIMITED|CO|COMPANY|PLC)\\.?$', '') AS short
               FROM customers c WHERE c.organization_id = $1
             ) c ON length(c.short) >= 5 AND d.text <> ''
                AND position(c.short IN upper(d.text)) > 0",
        )
        .bind(organization.as_uuid())
        .bind(details)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            let i: i64 = r.try_get("i").map_err(db)?;
            Ok((
                usize::try_from(i - 1).map_err(AppError::internal)?,
                customer(r)?,
            ))
        })
        .collect::<AppResult<Vec<_>>>()?;
        // Payments by reference; cheques also by the number's digits. A payment another
        // line already stands for is not offered again.
        let payments = sqlx::query(
            "WITH refs AS (
               SELECT upper(btrim(r)) AS upper_ref,
                      ltrim(regexp_replace(r, '[^0-9]', '', 'g'), '0') AS digits
               FROM unnest($2::text[]) AS r)
             SELECT p.id, p.reference, p.amount::text AS amount_text,
                    p.method = 'cheque' AS cheque, p.reversed_at IS NOT NULL AS reversed,
                    c.id AS customer_id, c.code, c.name
             FROM customer_payments p
             JOIN customers c ON c.id = p.customer_id
             WHERE p.organization_id = $1 AND p.reference IS NOT NULL
               AND (upper(btrim(p.reference)) IN (SELECT upper_ref FROM refs)
                    OR (p.method = 'cheque'
                        AND ltrim(regexp_replace(p.reference, '[^0-9]', '', 'g'), '0')
                            IN (SELECT digits FROM refs WHERE digits <> '')))
               AND NOT EXISTS (SELECT 1 FROM statement_lines l
                               WHERE l.payment_id = p.id AND l.status IN ('matched', 'bounced'))
               AND NOT EXISTS (SELECT 1 FROM statement_line_payments sp
                               WHERE sp.organization_id = p.organization_id
                                 AND sp.payment_id = p.id AND sp.undone_at IS NULL)
             ORDER BY p.id DESC LIMIT 2000",
        )
        .bind(organization.as_uuid())
        .bind(references)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(CandidatePayment {
                id: CustomerPaymentId::from_uuid(r.try_get("id").map_err(db)?),
                customer: CandidateCustomer {
                    id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
                    code: r.try_get("code").map_err(db)?,
                    name: r.try_get("name").map_err(db)?,
                },
                reference: r.try_get("reference").map_err(db)?,
                amount: decimal_of(r, "amount_text")?,
                cheque: r.try_get("cheque").map_err(db)?,
                reversed: r.try_get("reversed").map_err(db)?,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
        Ok(Candidates {
            by_code,
            by_phone,
            by_name,
            payments,
        })
    }

    async fn save_import(
        &self,
        meta: &CommandMeta,
        import: &NewStatementImport,
    ) -> AppResult<(StatementImport, Vec<StatementLine>)> {
        let by = user(meta)?;
        let org = meta.organization_id.as_uuid();
        let read = i32::try_from(import.lines.len()).map_err(AppError::internal)?;
        let unreadable = json!(
            import
                .unreadable
                .iter()
                .map(|s| json!({"row": s.row, "reason": s.reason}))
                .collect::<Vec<_>>()
        );
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query(
            "INSERT INTO statement_imports (id, organization_id, source, journal_id, file_name,
               file_sha256, lines_read, lines_new, lines_skipped, rows_unreadable, imported_by)
             VALUES ($1, $2, $3::statement_source, $4, $5, $6, $7, $7, 0, $8, $9)",
        )
        .bind(import.id.as_uuid())
        .bind(org)
        .bind(import.source.as_str())
        .bind(import.journal_id.as_uuid())
        .bind(&import.file_name)
        .bind(&import.file_sha256)
        .bind(read)
        .bind(&unreadable)
        .bind(by.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let mut kept = 0_i32;
        for l in &import.lines {
            let decided = l.status == LineStatus::Matched;
            let inserted = sqlx::query(
                "INSERT INTO statement_lines (id, organization_id, import_id, journal_id, source,
                   row_no, line_date, line_time, reference, details, payer_phone, payer_name,
                   account_ref, amount, status, customer_id, match_reason, confidence,
                   payment_id, decided_by, decided_at)
                 VALUES ($1, $2, $3, $4, $5::statement_source, $6, $7, $8, $9, $10, $11, $12,
                   $13, $14::numeric, $15::statement_line_status, $16, $17, $18, $19, $20,
                   CASE WHEN $20::uuid IS NULL THEN NULL ELSE now() END)
                 ON CONFLICT (organization_id, journal_id, upper(btrim(reference)), line_date,
                              amount) DO NOTHING",
            )
            .bind(l.id.as_uuid())
            .bind(org)
            .bind(import.id.as_uuid())
            .bind(import.journal_id.as_uuid())
            .bind(import.source.as_str())
            .bind(i32::try_from(l.row).map_err(AppError::internal)?)
            .bind(l.date)
            .bind(l.time)
            .bind(&l.reference)
            .bind(
                l.details
                    .as_deref()
                    .map(|d| d.chars().take(500).collect::<String>()),
            )
            .bind(&l.payer_phone)
            .bind(
                l.payer_name
                    .as_deref()
                    .map(|d| d.chars().take(200).collect::<String>()),
            )
            .bind(
                l.account_ref
                    .as_deref()
                    .map(|d| d.chars().take(100).collect::<String>()),
            )
            .bind(l.amount.to_string())
            .bind(l.status.as_str())
            .bind(l.customer_id.map(|c| c.as_uuid()))
            .bind(l.reason.map(MatchReason::as_str))
            .bind(l.reason.map(MatchReason::confidence))
            .bind(l.payment_id.map(|p| p.as_uuid()))
            .bind(decided.then(|| by.as_uuid()))
            .execute(&mut *tx)
            .await
            .map_err(db)?
            .rows_affected();
            if inserted > 0 {
                kept += 1;
            }
        }
        sqlx::query(
            "UPDATE statement_imports SET lines_new = $2, lines_skipped = lines_read - $2
             WHERE id = $1",
        )
        .bind(import.id.as_uuid())
        .bind(kept)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.statement_imported",
                object_type: "statement_import",
                object_id: Some(import.id.as_uuid()),
                reason: None,
                changes: json!({
                    "journal_id": import.journal_id.as_uuid(),
                    "file_name": import.file_name,
                    "file_sha256": import.file_sha256,
                    "lines_read": read,
                    "lines_new": kept,
                }),
            },
        )
        .await?;
        super::money_transfers::auto_match_in(&mut tx, meta, None).await?;
        super::refunds::auto_match_in(&mut tx, meta, None).await?;
        let saved = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{IMPORT_SELECT} WHERE i.id = $1"
        )))
        .bind(import.id.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let saved = import_row(&saved)?;
        let lines = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{LINE_SELECT} WHERE l.import_id = $1 ORDER BY l.row_no"
        )))
        .bind(import.id.as_uuid())
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?
        .iter()
        .map(line_row)
        .collect::<AppResult<Vec<_>>>()?;
        tx.commit().await.map_err(db)?;
        Ok((saved, lines))
    }

    async fn get_import(
        &self,
        organization: OrganizationId,
        id: StatementImportId,
    ) -> AppResult<Option<StatementImport>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{IMPORT_SELECT} WHERE i.organization_id = $1 AND i.id = $2"
        )))
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .as_ref()
        .map(import_row)
        .transpose()
    }

    async fn list_imports(
        &self,
        organization: OrganizationId,
        journal: Option<FinanceJournalId>,
        page: Page,
    ) -> AppResult<Paged<StatementImport>> {
        let items = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{IMPORT_SELECT} WHERE i.organization_id = $1
               AND ($2::uuid IS NULL OR i.journal_id = $2)
               AND ($3::uuid IS NULL OR i.id < $3)
             ORDER BY i.id DESC LIMIT $4"
        )))
        .bind(organization.as_uuid())
        .bind(journal.map(|j| j.as_uuid()))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(import_row)
        .collect::<AppResult<Vec<_>>>()?;
        page_out(items, page, |i| i.id.as_uuid())
    }

    async fn get_line(
        &self,
        organization: OrganizationId,
        id: StatementLineId,
    ) -> AppResult<Option<StatementLine>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        line_in(&mut conn, organization, id).await
    }

    async fn list_lines(
        &self,
        organization: OrganizationId,
        filter: &LineFilter,
        page: Page,
    ) -> AppResult<Paged<StatementLine>> {
        let items = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{LINE_SELECT} WHERE l.organization_id = $1
               AND ($2::uuid IS NULL OR l.journal_id = $2)
               AND ($3::uuid IS NULL OR l.import_id = $3)
               AND ($4::text IS NULL OR l.status::text = $4)
               AND ($5::uuid IS NULL OR l.id < $5)
             ORDER BY l.id DESC LIMIT $6"
        )))
        .bind(organization.as_uuid())
        .bind(filter.journal.map(|j| j.as_uuid()))
        .bind(filter.import.map(|i| i.as_uuid()))
        .bind(filter.status.map(LineStatus::as_str))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(line_row)
        .collect::<AppResult<Vec<_>>>()?;
        page_out(items, page, |l| l.id.as_uuid())
    }

    async fn link_line(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        payment: CustomerPaymentId,
        customer: CustomerId,
        reason: MatchReason,
    ) -> AppResult<StatementLine> {
        self.decide(
            meta,
            id,
            expected_version,
            LineStatus::Matched,
            Some(payment),
            Some(customer),
            Some(reason),
            None,
            "finance.statement_line_matched",
        )
        .await
    }

    async fn split_line(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        parts: &[NewPayment],
    ) -> AppResult<StatementLine> {
        const SCOPE: &str = "finance.statement_line.split";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<StatementLineId>(&mut tx, meta, SCOPE).await? {
            let by = user(meta)?;
            // The line first: concurrent splits or matches of it wait here.
            let line = sqlx::query(
                "SELECT status::text AS status_text, version FROM statement_lines
                 WHERE organization_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .ok_or(AppError::NotFound("statement line"))?;
            check_version(line.try_get("version").map_err(db)?, expected_version)?;
            let status: String = line.try_get("status_text").map_err(db)?;
            if !matches!(status.as_str(), "unmatched" | "suggested") {
                return Err(AppError::Precondition {
                    code: "INVALID_STATE",
                    message: format!("this line is already {}", status.replace('_', " ")),
                });
            }
            for part in parts {
                super::customer_payments::record_in(&mut tx, meta, part).await?;
                sqlx::query(
                    "INSERT INTO statement_line_payments (organization_id, line_id, payment_id,
                         customer_id, amount, created_by)
                     VALUES ($1, $2, $3, $4, $5::numeric, $6)",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(part.id.as_uuid())
                .bind(part.customer.as_uuid())
                .bind(part.amount.to_string())
                .bind(by.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
            }
            let first = parts
                .first()
                .ok_or_else(|| AppError::internal("a split with no parts"))?;
            decide_in(
                &mut tx,
                meta,
                id,
                expected_version,
                LineStatus::Matched,
                Some(first.id),
                Some(first.customer),
                Some(MatchReason::ByHand),
                None,
                "finance.statement_line_split",
            )
            .await?;
            // Everything recorded for the line adds up to it (the parts' trigger checks the
            // ceiling; the application checked the sum against what was open).
            let short: bool = sqlx::query_scalar(
                "SELECT l.amount <> (SELECT coalesce(sum(amount), 0) FROM statement_line_payments
                                      WHERE organization_id = l.organization_id
                                        AND line_id = l.id AND undone_at IS NULL)
                 FROM statement_lines l WHERE l.organization_id = $1 AND l.id = $2",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            if short {
                return Err(AppError::Precondition {
                    code: "SPLIT_NOT_WHOLE",
                    message: "the parts must add up to the statement line".into(),
                });
            }
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let line = line_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("statement line"))?;
        tx.commit().await.map_err(db)?;
        Ok(line)
    }

    async fn bounce_line(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        payment: CustomerPaymentId,
        customer: CustomerId,
    ) -> AppResult<StatementLine> {
        self.decide(
            meta,
            id,
            expected_version,
            LineStatus::Bounced,
            Some(payment),
            Some(customer),
            Some(MatchReason::Bounce),
            None,
            "finance.statement_line_bounced",
        )
        .await
    }

    async fn set_aside(
        &self,
        meta: &CommandMeta,
        id: StatementLineId,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<StatementLine> {
        self.decide(
            meta,
            id,
            expected_version,
            LineStatus::SetAside,
            None,
            None,
            None,
            Some(reason),
            "finance.statement_line_set_aside",
        )
        .await
    }

    async fn cheques(
        &self,
        organization: OrganizationId,
        open: bool,
        page: Page,
    ) -> AppResult<Paged<Cheque>> {
        let items = sqlx::query(sqlx::AssertSqlSafe(cheque_sql(
            "AND (NOT $2 OR (p.cleared_on IS NULL AND p.reversed_at IS NULL))
             AND ($3::uuid IS NULL OR p.id < $3)
             ORDER BY p.id DESC LIMIT $4",
        )))
        .bind(organization.as_uuid())
        .bind(open)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(cheque_row)
        .collect::<AppResult<Vec<_>>>()?;
        page_out(items, page, |c| c.payment_id.as_uuid())
    }

    async fn cheque_step(
        &self,
        meta: &CommandMeta,
        payment: CustomerPaymentId,
        expected_version: i32,
        step: ChequeStep,
        on: Date,
    ) -> AppResult<Cheque> {
        let org = meta.organization_id.as_uuid();
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(
            "SELECT p.method::text AS method_text, p.payment_date, p.banked_on, p.cleared_on,
                    p.reversed_at, p.version
             FROM customer_payments p
             WHERE p.organization_id = $1 AND p.id = $2 FOR UPDATE",
        )
        .bind(org)
        .bind(payment.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("cheque"))?;
        let method: String = row.try_get("method_text").map_err(db)?;
        if method != "cheque" {
            return Err(AppError::NotFound("cheque"));
        }
        check_version(row.try_get("version").map_err(db)?, expected_version)?;
        let reversed: Option<time::OffsetDateTime> = row.try_get("reversed_at").map_err(db)?;
        if reversed.is_some() {
            return Err(AppError::InvalidState(
                "this cheque payment was reversed".into(),
            ));
        }
        let received: Date = row.try_get("payment_date").map_err(db)?;
        let banked: Option<Date> = row.try_get("banked_on").map_err(db)?;
        let cleared: Option<Date> = row.try_get("cleared_on").map_err(db)?;
        if cleared.is_some() {
            return Err(AppError::InvalidState("this cheque has cleared".into()));
        }
        let (banked, cleared, action) = match step {
            ChequeStep::Banked => {
                if on < received {
                    return Err(AppError::field("date", "is before the cheque was received"));
                }
                (on, None, "finance.cheque_banked")
            }
            ChequeStep::Cleared => {
                let Some(banked) = banked else {
                    return Err(AppError::Precondition {
                        code: "NOT_BANKED",
                        message: "bank the cheque before it clears".into(),
                    });
                };
                if on < banked {
                    return Err(AppError::field("date", "is before the cheque was banked"));
                }
                (banked, Some(on), "finance.cheque_cleared")
            }
        };
        sqlx::query(
            "UPDATE customer_payments SET banked_on = $3, cleared_on = $4, version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org)
        .bind(payment.as_uuid())
        .bind(banked)
        .bind(cleared)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action,
                object_type: "customer_payment",
                object_id: Some(payment.as_uuid()),
                reason: None,
                changes: json!({"banked_on": banked.to_string(), "cleared_on": cleared.map(|d| d.to_string())}),
            },
        )
        .await?;
        let cheque = sqlx::query(sqlx::AssertSqlSafe(cheque_sql("AND p.id = $2")))
            .bind(org)
            .bind(payment.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let cheque = cheque_row(&cheque)?;
        tx.commit().await.map_err(db)?;
        Ok(cheque)
    }
}
