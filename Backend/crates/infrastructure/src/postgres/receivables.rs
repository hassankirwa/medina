//! Receivables reads in Postgres (plan `finance` phase 5.4; designs F9, F10): statements and
//! ageing from `finance_lines` and `finance_open_items` on accounts of kind `receivable`.

use medina_application::ports::receivables::{
    AccountLine, LineKind, ReceivablesAgeingRow, ReceivablesStore, StatementCustomer, StatementData,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::document_code;
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, FinanceLineId, OrganizationId,
};
use sqlx::Row;
use sqlx::postgres::PgRow;
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::customer_payments::{CODE_SQL, REFUND_MATCH_SQL};
use super::finance::parse_money;
use super::support::db;

fn money_of(r: &PgRow, column: &str) -> AppResult<Money> {
    let text: String = r.try_get(column).map_err(db)?;
    parse_money(&text)
}

fn decimal_of(r: &PgRow, column: &str) -> AppResult<Decimal> {
    let text: String = r.try_get(column).map_err(db)?;
    Decimal::from_str_exact(&text).map_err(AppError::internal)
}

fn band(from: i32, to: Option<i32>) -> String {
    match to {
        Some(to) => format!(
            "coalesce(sum(balance_due) FILTER (WHERE side = 'debit' AND $2 - due BETWEEN {from} AND {to}), 0)::text"
        ),
        None => format!(
            "coalesce(sum(balance_due) FILTER (WHERE side = 'debit' AND $2 - due > {from}), 0)::text"
        ),
    }
}

/// The lines of a customer's receivable account, with the document each came from. `$1` is
/// the organization, `$2` the customer; `{filter}` narrows them.
fn lines_sql(filter: &str) -> String {
    format!(
        "SELECT fl.id AS line_id, fl.entry_id, e.year, e.number, e.entry_date, fl.due_date,
                fl.debit::text AS debit_text, fl.credit::text AS credit_text,
                oi.balance_due::text AS open_text, e.source_type, e.description,
                e.reverses_entry_id IS NOT NULL AS reversal, e.reason,
                oinv.invoice_number, p.year AS payment_year, p.number AS payment_number,
                p.method::text AS payment_method, p.reference AS payment_reference,
                rf.year AS refund_year, rf.number AS refund_number, rf.method AS refund_method,
                rf.reference AS refund_reference,
                (SELECT {CODE_SQL} FROM customer_payments p WHERE p.id = rf.payment_id)
                    AS refunded_payment
         FROM finance_lines fl
         JOIN finance_accounts a ON a.id = fl.account_id AND a.kind::text = 'receivable'
         JOIN finance_entries e ON e.id = fl.entry_id
         JOIN finance_open_items oi ON oi.line_id = fl.id
         LEFT JOIN opening_invoices oinv
           ON e.source_type = 'opening_invoice' AND oinv.id = e.source_id
         LEFT JOIN customer_payments p
           ON e.source_type = 'customer_payment' AND p.id = e.source_id
         LEFT JOIN customer_refunds rf
           ON e.source_type = 'customer_refund' AND rf.id = e.source_id
         WHERE fl.organization_id = $1 AND fl.customer_id = $2 AND {filter}"
    )
}

fn method_label(method: &str) -> &str {
    match method {
        "mpesa" => "M-Pesa",
        "bank" => "Bank transfer",
        "cheque" => "Cheque",
        "cash" => "Cash",
        other => other,
    }
}

fn account_line(r: &PgRow) -> AppResult<AccountLine> {
    let year: i16 = r.try_get("year").map_err(db)?;
    let number: i64 = r.try_get("number").map_err(db)?;
    let entry_code = document_code("JE", i32::from(year), number);
    let debit = money_of(r, "debit_text")?;
    let credit = money_of(r, "credit_text")?;
    let source: String = r.try_get("source_type").map_err(db)?;
    let description: Option<String> = r.try_get("description").map_err(db)?;
    let invoice: Option<String> = r.try_get("invoice_number").map_err(db)?;
    let payment = r
        .try_get::<Option<i16>, _>("payment_year")
        .map_err(db)?
        .zip(r.try_get::<Option<i64>, _>("payment_number").map_err(db)?)
        .map(|(y, n)| document_code("RCP", i32::from(y), n));
    let refund = r
        .try_get::<Option<i16>, _>("refund_year")
        .map_err(db)?
        .zip(r.try_get::<Option<i64>, _>("refund_number").map_err(db)?)
        .map(|(y, n)| document_code("RFD", i32::from(y), n));
    let reversal: bool = r.try_get("reversal").map_err(db)?;
    let (kind, document, detail) = if reversal {
        let reason: Option<String> = r.try_get("reason").map_err(db)?;
        (
            LineKind::Reversal,
            entry_code.clone(),
            reason.or(description),
        )
    } else if let Some(number) = invoice {
        (
            LineKind::Invoice,
            number,
            Some("Opening invoice".to_owned()),
        )
    } else if let Some(code) = payment {
        let method: String = r.try_get("payment_method").map_err(db)?;
        let reference: Option<String> = r.try_get("payment_reference").map_err(db)?;
        let label = method_label(&method);
        let detail = match reference {
            Some(reference) => format!("{label} {reference}"),
            None => label.to_owned(),
        };
        (LineKind::Payment, code, Some(detail))
    } else if let Some(code) = refund {
        let method: String = r.try_get("refund_method").map_err(db)?;
        let reference: Option<String> = r.try_get("refund_reference").map_err(db)?;
        let of: Option<String> = r.try_get("refunded_payment").map_err(db)?;
        let mut detail = method_label(&method).to_owned();
        if let Some(reference) = reference {
            detail.push_str(&format!(" {reference}"));
        }
        if let Some(of) = of {
            detail.push_str(&format!(", refund of {of}"));
        }
        (LineKind::Refund, code, Some(detail))
    } else if source == "customer_invoice" {
        (LineKind::Invoice, entry_code.clone(), description)
    } else {
        (LineKind::Other, entry_code.clone(), description)
    };
    Ok(AccountLine {
        line_id: FinanceLineId::from_uuid(r.try_get("line_id").map_err(db)?),
        entry_id: FinanceEntryId::from_uuid(r.try_get("entry_id").map_err(db)?),
        entry_code,
        date: r.try_get("entry_date").map_err(db)?,
        due_date: r.try_get("due_date").map_err(db)?,
        kind,
        document,
        detail,
        debit,
        credit,
        balance_due: money_of(r, "open_text")?,
    })
}

impl ReceivablesStore for PgDirectory {
    async fn receivables_ageing(
        &self,
        organization: OrganizationId,
        as_of: Date,
        branch: Option<BranchId>,
    ) -> AppResult<Vec<ReceivablesAgeingRow>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let sql = format!(
            "WITH items AS (
                SELECT oi.customer_id, oi.side, oi.balance_due,
                       coalesce(oi.due_date, oi.entry_date) AS due
                FROM finance_open_items oi
                JOIN finance_accounts a ON a.id = oi.account_id
                WHERE oi.organization_id = $1 AND a.kind::text = 'receivable'
                  AND oi.customer_id IS NOT NULL AND oi.balance_due > 0
             )
             SELECT c.id, c.code, c.name, c.home_branch_id, b.name AS branch_name,
                    c.status::text AS status, c.credit_limit::text AS credit_limit,
                    coalesce(sum(balance_due) FILTER (WHERE side = 'debit' AND due >= $2), 0)::text
                        AS not_due,
                    {} AS d30, {} AS d60, {} AS d90, {} AS d90plus,
                    coalesce(sum(balance_due) FILTER (WHERE side = 'credit'), 0)::text AS unallocated,
                    (coalesce(sum(balance_due) FILTER (WHERE side = 'debit'), 0)
                     - coalesce(sum(balance_due) FILTER (WHERE side = 'credit'), 0))::text AS balance,
                    (SELECT round(sum(m.amount * (pe.entry_date - ie.entry_date)) / sum(m.amount))::int
                     FROM finance_matches m
                     JOIN finance_lines il ON il.id = m.debit_line_id
                     JOIN finance_entries ie ON ie.id = il.entry_id
                     JOIN finance_lines pl ON pl.id = m.credit_line_id
                     JOIN finance_entries pe ON pe.id = pl.entry_id
                     WHERE il.customer_id = c.id AND m.undone_at IS NULL
                       AND NOT {REFUND_MATCH_SQL}) AS days_to_pay,
                    lp.entry_date AS last_payment_date, lp.amount::text AS last_payment_amount
             FROM items
             JOIN customers c ON c.id = items.customer_id
             LEFT JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
             LEFT JOIN LATERAL (
                 SELECT p.payment_date AS entry_date, p.amount FROM customer_payments p
                 WHERE p.organization_id = c.organization_id AND p.customer_id = c.id
                   AND p.reversed_at IS NULL
                 ORDER BY p.payment_date DESC, p.year DESC, p.number DESC LIMIT 1) lp ON true
             WHERE ($3::uuid IS NULL OR c.home_branch_id = $3)
             GROUP BY c.id, c.code, c.name, c.home_branch_id, b.name, c.status, c.credit_limit,
                      lp.entry_date, lp.amount
             ORDER BY c.name, c.id",
            band(1, Some(30)),
            band(31, Some(60)),
            band(61, Some(90)),
            band(90, None),
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(organization.as_uuid())
            .bind(as_of)
            .bind(branch.map(|b| b.as_uuid()))
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?
            .iter()
            .map(|r| {
                let limit: Option<String> = r.try_get("credit_limit").map_err(db)?;
                let last: Option<String> = r.try_get("last_payment_amount").map_err(db)?;
                Ok(ReceivablesAgeingRow {
                    customer_id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                    customer_code: r.try_get("code").map_err(db)?,
                    customer_name: r.try_get("name").map_err(db)?,
                    home_branch_id: r
                        .try_get::<Option<Uuid>, _>("home_branch_id")
                        .map_err(db)?
                        .map(BranchId::from_uuid),
                    home_branch_name: r.try_get("branch_name").map_err(db)?,
                    status: r.try_get("status").map_err(db)?,
                    credit_limit: limit
                        .map(|l| Decimal::from_str_exact(&l).map_err(AppError::internal))
                        .transpose()?,
                    not_due: money_of(r, "not_due")?,
                    days_1_30: money_of(r, "d30")?,
                    days_31_60: money_of(r, "d60")?,
                    days_61_90: money_of(r, "d90")?,
                    over_90: money_of(r, "d90plus")?,
                    unallocated: money_of(r, "unallocated")?,
                    balance: decimal_of(r, "balance")?,
                    average_days_to_pay: r.try_get("days_to_pay").map_err(db)?,
                    last_payment_date: r.try_get("last_payment_date").map_err(db)?,
                    last_payment_amount: last.map(|a| parse_money(&a)).transpose()?,
                })
            })
            .collect()
    }

    async fn statement(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        from: Date,
        to: Date,
    ) -> AppResult<Option<StatementData>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let Some(c) = sqlx::query(
            "SELECT c.id, c.code, c.name, k.name AS contact_name, k.phone, k.email
             FROM customers c
             LEFT JOIN LATERAL (
                 SELECT name, phone, email FROM customer_contacts
                 WHERE customer_id = c.id
                 ORDER BY (purpose = 'accounts') DESC, is_primary DESC, position LIMIT 1) k ON true
             WHERE c.organization_id = $1 AND c.id = $2",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        else {
            return Ok(None);
        };
        let opening: String = sqlx::query_scalar(
            "SELECT coalesce(sum(fl.debit - fl.credit), 0)::text
             FROM finance_lines fl
             JOIN finance_accounts a ON a.id = fl.account_id AND a.kind::text = 'receivable'
             JOIN finance_entries e ON e.id = fl.entry_id
             WHERE fl.organization_id = $1 AND fl.customer_id = $2 AND e.entry_date < $3",
        )
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(from)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
        let lines = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} ORDER BY e.entry_date, e.year, e.number, fl.line_no",
            lines_sql("e.entry_date BETWEEN $3 AND $4")
        )))
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .bind(from)
        .bind(to)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(account_line)
        .collect::<AppResult<Vec<_>>>()?;
        let open = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} ORDER BY coalesce(fl.due_date, e.entry_date), e.year, e.number, fl.line_no",
            lines_sql("oi.balance_due > 0")
        )))
        .bind(organization.as_uuid())
        .bind(customer.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(account_line)
        .collect::<AppResult<Vec<_>>>()?;
        Ok(Some(StatementData {
            customer: StatementCustomer {
                id: CustomerId::from_uuid(c.try_get("id").map_err(db)?),
                code: c.try_get("code").map_err(db)?,
                name: c.try_get("name").map_err(db)?,
                contact_name: c.try_get("contact_name").map_err(db)?,
                phone: c.try_get("phone").map_err(db)?,
                email: c.try_get("email").map_err(db)?,
            },
            opening: Decimal::from_str_exact(&opening).map_err(AppError::internal)?,
            lines,
            open,
        }))
    }
}
