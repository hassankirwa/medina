//! Refunds to customers (migration `20261226000020_customer_refunds`, ADR 0024): the money is
//! set aside when asked for, and posted, matched to the original payment and to the statement
//! only when it is sent.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::finance::NewMatch;
use medina_application::ports::refunds::{
    CREATE_SCOPE, NewRefund, NewRefundAccount, Refund, RefundAccount, RefundFilter, RefundLine,
    RefundStep, RefundStore, Sent,
};
use medina_application::refunds::check_source;
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::{EntryDraft, LineDraft, Partner, Side, Source, document_code};
use medina_domain::finance::money::Money;
use medina_domain::finance::refund::{RefundMethod, RefundStatus};
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, FinanceAccountId, FinanceEntryId, FinanceJournalId,
    FinanceLineId, FinanceMatchId, OrganizationId, StatementLineId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::customer_payments::CODE_SQL;
use super::daily_close::{account_by_code, line};
use super::finance::{match_in, parse_money, post_in, refused, reverse_in, unmatch_in, user};
use super::payment_checker::money_in;
use super::support::{
    AuditEntry, Claim, audit_meta, check_version, claim, complete, constraint, db, peek,
};

const RECEIVABLES: &str = "1100";
const BANK_CHARGES: &str = "6200";

/// A statement line that may show refund `r` leaving: open, on the account it was sent from,
/// of exactly its amount out (with or without the charge), from three days before it was sent
/// to ten after.
const FITS: &str = "s.organization_id = r.organization_id AND r.status = 'paid'
    AND s.status IN ('unmatched', 'suggested') AND s.journal_id = r.journal_id
    AND s.amount IN (-r.amount, -r.amount - r.charge)
    AND s.line_date BETWEEN r.paid_on - 3 AND r.paid_on + 10
    AND NOT EXISTS (SELECT 1 FROM customer_refund_lines x
                    WHERE x.refund_id = r.id AND x.undone_at IS NULL)
    AND NOT EXISTS (SELECT 1 FROM finance_periods fp
                    WHERE fp.organization_id = s.organization_id AND fp.status = 'closed'
                      AND fp.month = date_trunc('month', s.line_date)::date)";

const LINE_COLUMNS: &str = "s.id AS line_id, s.version, s.line_date, s.reference, s.details,
    s.amount::text AS amount";

const ACCOUNT_SELECT: &str = "SELECT a.id, a.customer_id, a.kind, a.number, a.bank_name,
       a.holder_name, a.added_by, au.display_name AS added_by_name, a.added_at,
       cu.display_name AS checked_by_name, a.checked_at, a.check_note, a.retired_at,
       a.retire_reason, a.version,
       (SELECT cc.name FROM customer_contacts cc
         WHERE cc.organization_id = a.organization_id AND cc.customer_id = a.customer_id
           AND a.kind = 'mpesa' AND cc.phone_normalized = a.number
         ORDER BY cc.position LIMIT 1) AS contact_name
     FROM customer_refund_accounts a
     JOIN users au ON au.id = a.added_by
     LEFT JOIN users cu ON cu.id = a.checked_by
     WHERE a.organization_id = $1";

fn select() -> String {
    format!(
        "SELECT r.*, r.amount::text AS amount_text, r.charge::text AS charge_text,
                c.code AS customer_code, c.name AS customer_name, b.name AS branch_name,
                se.entry_date AS source_date, p.method::text AS source_method,
                p.reference AS source_reference,
                CASE WHEN p.id IS NOT NULL THEN {CODE_SQL}
                     ELSE 'JE-' || se.year || '-' || CASE WHEN se.number < 100000
                          THEN lpad(se.number::text, 5, '0') ELSE se.number::text END
                END AS source_document,
                j.name AS journal_name, ru.display_name AS requested_by_name,
                pu.display_name AS prepared_by_name, du.display_name AS approved_by_name,
                mu.display_name AS paid_by_name, xu.display_name AS closed_by_name,
                bu.display_name AS returned_by_name,
                (SELECT COALESCE(sum(oi.balance_due), 0) FROM finance_open_items oi
                  JOIN finance_accounts oa ON oa.id = oi.account_id AND oa.kind = 'receivable'
                  WHERE oi.organization_id = r.organization_id AND oi.customer_id = r.customer_id
                    AND oi.side = 'debit')::text AS unpaid_text
         FROM customer_refunds r
         JOIN customers c ON c.id = r.customer_id
         JOIN branches b ON b.id = r.branch_id
         JOIN finance_lines sl ON sl.id = r.source_line_id
         JOIN finance_entries se ON se.id = sl.entry_id
         LEFT JOIN customer_payments p ON p.id = r.payment_id
         LEFT JOIN finance_journals j ON j.id = r.journal_id
         JOIN users ru ON ru.id = r.requested_by
         LEFT JOIN users pu ON pu.id = r.prepared_by
         LEFT JOIN users du ON du.id = r.approved_by
         LEFT JOIN users mu ON mu.id = r.paid_by
         LEFT JOIN users xu ON xu.id = r.closed_by
         LEFT JOIN users bu ON bu.id = r.returned_by
         WHERE r.organization_id = $1"
    )
}

/// The database's refusals of a refund, as the API says them.
fn refund_refused(e: sqlx::Error) -> AppError {
    let Some((_, c)) = constraint(&e) else {
        return db(e);
    };
    match c.as_str() {
        "customer_refunds_two_people" | "customer_refund_accounts_second_person" => {
            AppError::SelfApproval
        }
        "customer_balance_holds_within" => AppError::Precondition {
            code: "BALANCE_TAKEN",
            message: "someone else has just used this money: look again at what is available"
                .into(),
        },
        "customer_refunds_checked_account" => AppError::Precondition {
            code: "ACCOUNT_NOT_CHECKED",
            message: "the number or account is not checked, or is no longer used".into(),
        },
        "customer_refunds_own_account" => {
            AppError::field("refund_account_id", "is not this customer's")
        }
        "customer_refunds_reference_once" => AppError::Duplicate {
            code: "REFERENCE_USED",
            message: "another refund was already sent with this reference".into(),
        },
        "customer_refund_accounts_once" => AppError::Duplicate {
            code: "ACCOUNT_SAVED",
            message: "this number or account is already saved for the customer".into(),
        },
        _ => refused(e, "customer, account or journal"),
    }
}

fn method_of(text: &str) -> AppResult<RefundMethod> {
    RefundMethod::parse(text).ok_or_else(|| AppError::internal("unknown refund method"))
}

fn uuid_opt(r: &PgRow, column: &str) -> AppResult<Option<Uuid>> {
    r.try_get(column).map_err(db)
}

fn account_row(r: &PgRow) -> AppResult<RefundAccount> {
    Ok(RefundAccount {
        id: r.try_get("id").map_err(db)?,
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        kind: method_of(&r.try_get::<String, _>("kind").map_err(db)?)?,
        number: r.try_get("number").map_err(db)?,
        bank_name: r.try_get("bank_name").map_err(db)?,
        holder_name: r.try_get("holder_name").map_err(db)?,
        contact_name: r.try_get("contact_name").map_err(db)?,
        added_by: UserId::from_uuid(r.try_get("added_by").map_err(db)?),
        added_by_name: r.try_get("added_by_name").map_err(db)?,
        added_at: r.try_get("added_at").map_err(db)?,
        checked_by_name: r.try_get("checked_by_name").map_err(db)?,
        checked_at: r.try_get("checked_at").map_err(db)?,
        check_note: r.try_get("check_note").map_err(db)?,
        retired_at: r.try_get("retired_at").map_err(db)?,
        retire_reason: r.try_get("retire_reason").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn account_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<RefundAccount>> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{ACCOUNT_SELECT} AND a.id = $2"
    )))
    .bind(org.as_uuid())
    .bind(id)
    .fetch_optional(conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(account_row)
    .transpose()
}

fn line_row(r: &PgRow) -> AppResult<RefundLine> {
    Ok(RefundLine {
        line_id: StatementLineId::from_uuid(r.try_get("line_id").map_err(db)?),
        line_version: r.try_get("version").map_err(db)?,
        date: r.try_get("line_date").map_err(db)?,
        reference: r.try_get("reference").map_err(db)?,
        details: r.try_get("details").map_err(db)?,
        amount: r
            .try_get::<String, _>("amount")
            .map_err(db)?
            .parse()
            .map_err(|_| AppError::internal("bad amount in the database"))?,
    })
}

async fn full(conn: &mut PgConnection, org: OrganizationId, r: &PgRow) -> AppResult<Refund> {
    let id: Uuid = r.try_get("id").map_err(db)?;
    let status: String = r.try_get("status").map_err(db)?;
    let status =
        RefundStatus::parse(&status).ok_or_else(|| AppError::internal("unknown refund status"))?;
    let method = method_of(&r.try_get::<String, _>("method").map_err(db)?)?;
    let account = match uuid_opt(r, "refund_account_id")? {
        Some(a) => account_in(conn, org, a).await?,
        None => None,
    };
    let mut matched = None;
    let mut suggestions = Vec::new();
    if method != RefundMethod::Cash && status == RefundStatus::Paid {
        matched = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {LINE_COLUMNS} FROM customer_refund_lines x
             JOIN statement_lines s ON s.id = x.line_id
             WHERE x.refund_id = $1 AND x.undone_at IS NULL"
        )))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(line_row)
        .transpose()?;
        if matched.is_none() {
            suggestions = sqlx::query(sqlx::AssertSqlSafe(format!(
                "SELECT {LINE_COLUMNS} FROM customer_refunds r JOIN statement_lines s ON {FITS}
                 WHERE r.id = $1 ORDER BY s.line_date, s.id LIMIT 10"
            )))
            .bind(id)
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?
            .iter()
            .map(line_row)
            .collect::<AppResult<Vec<_>>>()?;
        }
    }
    let year: i16 = r.try_get("year").map_err(db)?;
    let money = |column: &str| -> AppResult<Money> {
        parse_money(&r.try_get::<String, _>(column).map_err(db)?)
    };
    Ok(Refund {
        id,
        code: document_code("RFD", i32::from(year), r.try_get("number").map_err(db)?),
        customer_id: CustomerId::from_uuid(r.try_get("customer_id").map_err(db)?),
        customer_code: r.try_get("customer_code").map_err(db)?,
        customer_name: r.try_get("customer_name").map_err(db)?,
        source_line_id: FinanceLineId::from_uuid(r.try_get("source_line_id").map_err(db)?),
        source_document: r.try_get("source_document").map_err(db)?,
        source_date: r.try_get("source_date").map_err(db)?,
        source_method: r.try_get("source_method").map_err(db)?,
        source_reference: r.try_get("source_reference").map_err(db)?,
        payment_id: uuid_opt(r, "payment_id")?.map(CustomerPaymentId::from_uuid),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        amount: money("amount_text")?,
        method,
        account,
        reason: r.try_get("reason").map_err(db)?,
        method_reason: r.try_get("method_reason").map_err(db)?,
        unpaid_reason: r.try_get("unpaid_reason").map_err(db)?,
        unpaid_now: money("unpaid_text")?,
        small_cash: r.try_get("small_cash").map_err(db)?,
        status,
        requested_by: UserId::from_uuid(r.try_get("requested_by").map_err(db)?),
        requested_by_name: r.try_get("requested_by_name").map_err(db)?,
        requested_at: r.try_get("requested_at").map_err(db)?,
        prepared_by: uuid_opt(r, "prepared_by")?.map(UserId::from_uuid),
        prepared_by_name: r.try_get("prepared_by_name").map_err(db)?,
        prepared_at: r.try_get("prepared_at").map_err(db)?,
        prepare_note: r.try_get("prepare_note").map_err(db)?,
        journal_id: uuid_opt(r, "journal_id")?.map(FinanceJournalId::from_uuid),
        journal_name: r.try_get("journal_name").map_err(db)?,
        approved_by_name: r.try_get("approved_by_name").map_err(db)?,
        approved_at: r.try_get("approved_at").map_err(db)?,
        approval_note: r.try_get("approval_note").map_err(db)?,
        paid_by_name: r.try_get("paid_by_name").map_err(db)?,
        paid_at: r.try_get("paid_at").map_err(db)?,
        paid_on: r.try_get("paid_on").map_err(db)?,
        reference: r.try_get("reference").map_err(db)?,
        received_by: r.try_get("received_by").map_err(db)?,
        charge: money("charge_text")?,
        entry_id: uuid_opt(r, "entry_id")?.map(FinanceEntryId::from_uuid),
        closed_by_name: r.try_get("closed_by_name").map_err(db)?,
        closed_at: r.try_get("closed_at").map_err(db)?,
        close_reason: r.try_get("close_reason").map_err(db)?,
        returned_by_name: r.try_get("returned_by_name").map_err(db)?,
        returned_at: r.try_get("returned_at").map_err(db)?,
        return_reason: r.try_get("return_reason").map_err(db)?,
        reversal_entry_id: uuid_opt(r, "reversal_entry_id")?.map(FinanceEntryId::from_uuid),
        line: matched,
        suggestions,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn refund_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<Refund>> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{} AND r.id = $2", select())))
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?;
    match row {
        Some(r) => Ok(Some(full(conn, org, &r).await?)),
        None => Ok(None),
    }
}

async fn must_refund(conn: &mut PgConnection, org: OrganizationId, id: Uuid) -> AppResult<Refund> {
    refund_in(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("refund"))
}

/// The refund, locked at its version.
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
    expected_version: i32,
) -> AppResult<Refund> {
    let version: i32 = sqlx::query_scalar(
        "SELECT version FROM customer_refunds WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("refund"))?;
    check_version(version, expected_version)?;
    must_refund(conn, org, id).await
}

/// The refund that stands against a credit line, sent or on its way: its code.
pub(super) async fn live_on_line(
    conn: &mut PgConnection,
    source: FinanceLineId,
) -> AppResult<Option<String>> {
    let row: Option<(i16, i64)> = sqlx::query_as(
        "SELECT year, number FROM customer_refunds
         WHERE source_line_id = $1 AND status IN ('requested', 'prepared', 'approved', 'paid')
         ORDER BY id DESC LIMIT 1",
    )
    .bind(source.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)?;
    Ok(row.map(|(y, n)| document_code("RFD", i32::from(y), n)))
}

/// See [`RefundStore::received_left`].
async fn received_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    customer: CustomerId,
) -> AppResult<Vec<(FinanceLineId, Money)>> {
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT l.id, GREATEST(p.amount - COALESCE((
                    SELECT sum(r.amount) FROM customer_refunds r
                    WHERE r.payment_id = p.id
                      AND r.status IN ('requested', 'prepared', 'approved', 'paid')), 0), 0)::text
         FROM customer_payments p
         JOIN finance_lines l ON l.entry_id = p.entry_id AND l.customer_id IS NOT NULL
         JOIN finance_open_items oi ON oi.line_id = l.id AND oi.balance_due > 0
         WHERE p.organization_id = $1 AND p.customer_id = $2 AND p.reversed_at IS NULL",
    )
    .bind(org.as_uuid())
    .bind(customer.as_uuid())
    .fetch_all(conn)
    .await
    .map_err(db)?;
    rows.into_iter()
        .map(|(id, m)| Ok((FinanceLineId::from_uuid(id), parse_money(&m)?)))
        .collect()
}

async fn audit_refund(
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
            object_type: "customer_refund",
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

async fn insert(conn: &mut PgConnection, meta: &CommandMeta, new: &NewRefund) -> AppResult<()> {
    let org = meta.organization_id;
    // Locked before it is read: two requests for the same money queue here.
    sqlx::query(
        "SELECT 1 FROM finance_open_items WHERE organization_id = $1 AND line_id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(new.source_line.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    let money = money_in(conn, org, new.customer).await?;
    let credit = money
        .credits
        .iter()
        .find(|c| c.line_id == new.source_line)
        .ok_or_else(|| {
            AppError::field("source_line_id", "has no money left on account to refund")
        })?;
    let received = received_in(conn, org, new.customer)
        .await?
        .into_iter()
        .find(|(l, _)| *l == new.source_line)
        .map(|(_, m)| m);
    check_source(credit, received, new.amount)?;
    let branch = credit
        .branch_id
        .ok_or_else(|| AppError::internal("credit without a branch"))?;
    let year = medina_application::credit_rules::today_in_nairobi().year();
    let number: i64 = sqlx::query_scalar("SELECT next_finance_number($1, 'RFD', $2)")
        .bind(org.as_uuid())
        .bind(year)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    sqlx::query(
        "INSERT INTO customer_refunds (id, organization_id, year, number, customer_id,
             source_line_id, payment_id, branch_id, amount, method, refund_account_id, reason,
             method_reason, unpaid_reason, small_cash, requested_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::numeric, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(new.id)
    .bind(org.as_uuid())
    .bind(i16::try_from(year).map_err(AppError::internal)?)
    .bind(number)
    .bind(new.customer.as_uuid())
    .bind(new.source_line.as_uuid())
    .bind(credit.payment_id.map(|p| p.as_uuid()))
    .bind(branch.as_uuid())
    .bind(new.amount.to_string())
    .bind(new.method.as_str())
    .bind(new.account)
    .bind(&new.reason)
    .bind(new.method_reason.as_deref())
    .bind(new.unpaid_reason.as_deref())
    .bind(new.small_cash)
    .bind(user(meta)?.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(refund_refused)?;
    audit_refund(
        conn,
        meta,
        "finance.refund_requested",
        new.id,
        Some(&new.reason),
        json!({"code": document_code("RFD", year, number), "customer_id": new.customer.as_uuid(),
               "source": credit.document, "source_line_id": new.source_line.as_uuid(),
               "amount": new.amount.to_string(), "method": new.method.as_str(),
               "refund_account_id": new.account, "method_reason": new.method_reason,
               "unpaid_reason": new.unpaid_reason, "small_cash": new.small_cash}),
    )
    .await
}

fn must_be(refund: &Refund, allowed: &[RefundStatus], what: &str) -> AppResult<()> {
    if allowed.contains(&refund.status) {
        Ok(())
    } else {
        Err(AppError::InvalidState(format!(
            "{} is {}: {what}",
            refund.code, refund.status
        )))
    }
}

/// Posts a sent refund, matches it to the original payment and to its statement line.
async fn pay(conn: &mut PgConnection, meta: &CommandMeta, r: &Refund, s: &Sent) -> AppResult<()> {
    let org = meta.organization_id;
    let journal = r
        .journal_id
        .ok_or_else(|| AppError::internal("approved refund without an account"))?;
    let account: Uuid =
        sqlx::query_scalar("SELECT default_account_id FROM finance_journals WHERE id = $1")
            .bind(journal.as_uuid())
            .fetch_one(&mut *conn)
            .await
            .map_err(db)?;
    let mut lines = vec![LineDraft {
        partner: Partner::Customer(r.customer_id),
        ..line(
            account_by_code(conn, org, RECEIVABLES).await?,
            Side::Debit,
            r.amount,
        )
    }];
    if !s.charge.is_zero() {
        let charges = account_by_code(conn, org, BANK_CHARGES).await?;
        lines.push(line(charges, Side::Debit, s.charge));
    }
    let leaves = r
        .amount
        .checked_add(s.charge)
        .ok_or_else(|| AppError::field("charge", "is too large"))?;
    lines.push(line(
        FinanceAccountId::from_uuid(account),
        Side::Credit,
        leaves,
    ));
    let entry = post_in(
        conn,
        meta,
        &EntryDraft {
            branch: r.branch_id,
            journal,
            date: s.on,
            source: Source {
                kind: "customer_refund".into(),
                id: r.id,
            },
            description: Some(format!(
                "{} to {}, refund of {}",
                r.code, r.customer_name, r.source_document
            )),
            approved_by: None,
            lines,
        },
        None,
    )
    .await?;
    let debit: Uuid = sqlx::query_scalar(
        "SELECT id FROM finance_lines WHERE entry_id = $1 AND customer_id IS NOT NULL",
    )
    .bind(entry.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    // Sent before it is matched: the money stops being set aside, and is used at once.
    sqlx::query(
        "UPDATE customer_refunds SET status = 'paid', paid_by = $2, paid_at = now(), paid_on = $3,
             reference = $4, received_by = $5, charge = $6::numeric, entry_id = $7,
             debit_line_id = $8, version = version + 1
         WHERE id = $1",
    )
    .bind(r.id)
    .bind(user(meta)?.as_uuid())
    .bind(s.on)
    .bind(s.reference.as_deref())
    .bind(s.received_by.as_deref())
    .bind(s.charge.to_string())
    .bind(entry.as_uuid())
    .bind(debit)
    .execute(&mut *conn)
    .await
    .map_err(refund_refused)?;
    match_in(
        conn,
        meta,
        &NewMatch {
            debit_line: FinanceLineId::from_uuid(debit),
            credit_line: r.source_line_id,
            amount: r.amount,
        },
    )
    .await?;
    super::credit_rules::enqueue_customer_rules(conn, org, r.customer_id, "refund", r.id).await?;
    audit_refund(
        conn,
        meta,
        "finance.refund_paid",
        r.id,
        None,
        json!({"code": r.code, "on": s.on.to_string(), "reference": s.reference,
               "received_by": s.received_by, "charge": s.charge.to_string(),
               "entry_id": entry.as_uuid()}),
    )
    .await?;
    if r.method != RefundMethod::Cash {
        auto_match_in(conn, meta, Some(r.id)).await?;
    }
    Ok(())
}

/// Reverses a sent refund that came back: the original payment has its money again.
async fn give_back(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    r: &Refund,
    on: Date,
    reason: &str,
) -> AppResult<()> {
    let org = meta.organization_id;
    if r.line.is_some() {
        return Err(AppError::Precondition {
            code: "REFUND_ON_STATEMENT",
            message: "a statement line shows this refund leaving: undo that match first, then set \
                      that line and the one bringing it back aside together"
                .into(),
        });
    }
    let entry = r
        .entry_id
        .ok_or_else(|| AppError::internal("sent refund without an entry"))?;
    sqlx::query(
        "UPDATE customer_refunds SET status = 'returned', returned_by = $2, returned_at = now(),
             return_reason = $3, version = version + 1
         WHERE id = $1",
    )
    .bind(r.id)
    .bind(user(meta)?.as_uuid())
    .bind(reason)
    .execute(&mut *conn)
    .await
    .map_err(refund_refused)?;
    let matches: Vec<Uuid> = sqlx::query_scalar(
        "SELECT m.id FROM finance_matches m JOIN customer_refunds r ON r.debit_line_id = m.debit_line_id
         WHERE r.id = $1 AND m.undone_at IS NULL",
    )
    .bind(r.id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for m in matches {
        unmatch_in(conn, meta, FinanceMatchId::from_uuid(m), reason).await?;
    }
    let reversal = reverse_in(conn, meta, entry, on, reason).await?;
    sqlx::query("UPDATE customer_refunds SET reversal_entry_id = $2 WHERE id = $1")
        .bind(r.id)
        .bind(reversal.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(refund_refused)?;
    super::credit_rules::enqueue_customer_rules(conn, org, r.customer_id, "refund_return", r.id)
        .await?;
    audit_refund(
        conn,
        meta,
        "finance.refund_returned",
        r.id,
        Some(reason),
        json!({"code": r.code, "on": on.to_string(), "reversal_entry_id": reversal.as_uuid()}),
    )
    .await
}

async fn close(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    r: &Refund,
    status: RefundStatus,
    reason: &str,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE customer_refunds SET status = $2, closed_by = $3, closed_at = now(),
             close_reason = $4, version = version + 1
         WHERE id = $1",
    )
    .bind(r.id)
    .bind(status.as_str())
    .bind(user(meta)?.as_uuid())
    .bind(reason)
    .execute(&mut *conn)
    .await
    .map_err(refund_refused)?;
    audit_refund(
        conn,
        meta,
        if status == RefundStatus::Rejected {
            "finance.refund_rejected"
        } else {
            "finance.refund_withdrawn"
        },
        r.id,
        Some(reason),
        json!({"code": r.code, "was": r.status.as_str()}),
    )
    .await
}

/// Refuses a small cash refund that takes the customer's cash refunds of today over the limit.
async fn check_cash_limit(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    r: &Refund,
    limit: Money,
) -> AppResult<()> {
    // Two approvals for one customer queue here.
    sqlx::query("SELECT 1 FROM customers WHERE id = $1 FOR NO KEY UPDATE")
        .bind(r.customer_id.as_uuid())
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    let today: String = sqlx::query_scalar(
        "SELECT COALESCE(sum(amount), 0)::text FROM customer_refunds
         WHERE organization_id = $1 AND customer_id = $2 AND small_cash AND prepared_by IS NULL
           AND status IN ('approved', 'paid')
           AND (approved_at AT TIME ZONE 'Africa/Nairobi')::date = $3",
    )
    .bind(meta.organization_id.as_uuid())
    .bind(r.customer_id.as_uuid())
    .bind(medina_application::credit_rules::today_in_nairobi())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let total = parse_money(&today)?.checked_add(r.amount);
    if total.is_none_or(|t| t > limit) {
        return Err(AppError::Precondition {
            code: "OVER_CASH_LIMIT",
            message: format!(
                "{} already got KES {today} in cash refunds today: with this one it passes the \
                 branch's limit of KES {limit}. Finance prepares it and the director approves",
                r.customer_name
            ),
        });
    }
    Ok(())
}

async fn step_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    r: &Refund,
    step: &RefundStep,
) -> AppResult<()> {
    use RefundStatus::{Approved, Paid, Prepared, Rejected, Requested, Withdrawn};
    let by = user(meta)?.as_uuid();
    match step {
        RefundStep::Prepare {
            account,
            journal,
            note,
        } => {
            must_be(r, &[Requested], "only one just asked for is prepared")?;
            sqlx::query(
                "UPDATE customer_refunds SET status = 'prepared', prepared_by = $2,
                     prepared_at = now(), prepare_note = $3, journal_id = $4,
                     refund_account_id = $5, version = version + 1
                 WHERE id = $1",
            )
            .bind(r.id)
            .bind(by)
            .bind(note.as_deref())
            .bind(journal.as_uuid())
            .bind(*account)
            .execute(&mut *conn)
            .await
            .map_err(refund_refused)?;
            audit_refund(
                conn,
                meta,
                "finance.refund_prepared",
                r.id,
                note.as_deref(),
                json!({"code": r.code, "journal_id": journal.as_uuid(),
                       "refund_account_id": account}),
            )
            .await
        }
        RefundStep::Approve { note } => {
            must_be(r, &[Prepared], "finance prepares it first")?;
            approve(conn, meta, r, None, note.as_deref()).await
        }
        RefundStep::ApproveCash {
            journal,
            limit,
            note,
        } => {
            must_be(r, &[Requested], "only one just asked for is approved here")?;
            check_cash_limit(conn, meta, r, *limit).await?;
            approve(conn, meta, r, Some(*journal), note.as_deref()).await
        }
        RefundStep::Reject { reason } => {
            must_be(
                r,
                &[Requested, Prepared, Approved],
                "it can no longer be refused",
            )?;
            close(conn, meta, r, Rejected, reason).await
        }
        RefundStep::Withdraw { reason } => {
            must_be(
                r,
                &[Requested, Prepared, Approved],
                "it can no longer be withdrawn",
            )?;
            close(conn, meta, r, Withdrawn, reason).await
        }
        RefundStep::Pay(sent) => {
            must_be(r, &[Approved], "only an approved refund is sent")?;
            pay(conn, meta, r, sent).await
        }
        RefundStep::Return { on, reason } => {
            must_be(r, &[Paid], "only a sent refund comes back")?;
            give_back(conn, meta, r, *on, reason).await
        }
    }
}

async fn approve(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    r: &Refund,
    journal: Option<FinanceJournalId>,
    note: Option<&str>,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE customer_refunds SET status = 'approved', approved_by = $2, approved_at = now(),
             approval_note = $3, journal_id = COALESCE($4, journal_id), version = version + 1
         WHERE id = $1",
    )
    .bind(r.id)
    .bind(user(meta)?.as_uuid())
    .bind(note)
    .bind(journal.map(|j| j.as_uuid()))
    .execute(&mut *conn)
    .await
    .map_err(refund_refused)?;
    audit_refund(
        conn,
        meta,
        "finance.refund_approved",
        r.id,
        note,
        json!({"code": r.code, "amount": r.amount.to_string(), "at_branch": journal.is_some()}),
    )
    .await
}

/// Matches a fitting statement line to a sent refund.
async fn match_line_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    refund: Uuid,
    l: &RefundLine,
) -> AppResult<()> {
    let org = meta.organization_id;
    let by = user(meta)?;
    let changed = sqlx::query(
        "UPDATE statement_lines SET status = 'refund', customer_id = NULL, match_reason = NULL,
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
    sqlx::query(
        "INSERT INTO customer_refund_lines (id, organization_id, refund_id, line_id, matched_by)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(Uuid::now_v7())
    .bind(org.as_uuid())
    .bind(refund)
    .bind(l.line_id.as_uuid())
    .bind(by.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    sqlx::query("UPDATE customer_refunds SET version = version + 1 WHERE id = $1")
        .bind(refund)
        .execute(&mut *conn)
        .await
        .map_err(refund_refused)?;
    audit_refund(
        conn,
        meta,
        "finance.refund_matched",
        refund,
        None,
        json!({"line_id": l.line_id.as_uuid(), "line_reference": l.reference}),
    )
    .await
}

/// Matches every open line that carries a refund's own reference (six characters or more
/// inside other text) and its exact amount out, when there is no second candidate either way.
/// Called after an import and when a refund is sent.
pub(super) async fn auto_match_in(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    only: Option<Uuid>,
) -> AppResult<()> {
    let found: Vec<(Uuid, Uuid)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "WITH pairs AS (
           SELECT r.id AS refund_id, s.id AS line_id
           FROM customer_refunds r JOIN statement_lines s ON {FITS}
           WHERE r.organization_id = $1 AND s.status = 'unmatched'
             AND (upper(btrim(s.reference)) = upper(btrim(r.reference))
                  OR (length(btrim(r.reference)) >= 6
                      AND position(upper(btrim(r.reference)) IN upper(COALESCE(s.details, ''))) > 0)))
         SELECT refund_id, line_id FROM pairs p
         WHERE ($2::uuid IS NULL OR refund_id = $2)
           AND (SELECT count(*) FROM pairs q WHERE q.line_id = p.line_id) = 1
           AND (SELECT count(*) FROM pairs q WHERE q.refund_id = p.refund_id) = 1
         ORDER BY refund_id"
    )))
    .bind(meta.organization_id.as_uuid())
    .bind(only)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    for (refund, line_id) in found {
        sqlx::query("SELECT 1 FROM customer_refunds WHERE id = $1 FOR UPDATE")
            .bind(refund)
            .execute(&mut *conn)
            .await
            .map_err(db)?;
        // Read again under the lock: someone may have matched or returned it meanwhile.
        if let Some(l) = fitting(conn, refund, StatementLineId::from_uuid(line_id)).await? {
            match_line_in(conn, meta, refund, &l).await?;
        }
    }
    Ok(())
}

async fn fitting(
    conn: &mut PgConnection,
    refund: Uuid,
    line: StatementLineId,
) -> AppResult<Option<RefundLine>> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {LINE_COLUMNS} FROM customer_refunds r JOIN statement_lines s ON {FITS}
         WHERE r.id = $1 AND s.id = $2"
    )))
    .bind(refund)
    .bind(line.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(line_row)
    .transpose()
}

async fn audit_account(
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
            object_type: "customer_refund_account",
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

/// Checks or retires a saved account under its version.
async fn change_account(
    store: &PgDirectory,
    meta: &CommandMeta,
    id: Uuid,
    expected_version: i32,
    text: &str,
    retire: bool,
) -> AppResult<RefundAccount> {
    let (scope, action, set) = if retire {
        (
            "finance.refund_account.retire",
            "finance.refund_account_retired",
            "retired_by = $2, retired_at = now(), retire_reason = $3",
        )
    } else {
        (
            "finance.refund_account.check",
            "finance.refund_account_checked",
            "checked_by = $2, checked_at = now(), check_note = $3",
        )
    };
    let org = meta.organization_id;
    let mut tx = store.pool.begin().await.map_err(db)?;
    if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, scope).await? {
        let version: i32 = sqlx::query_scalar(
            "SELECT version FROM customer_refund_accounts
             WHERE organization_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("refund account"))?;
        check_version(version, expected_version)?;
        let a = account_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("refund account"))?;
        if a.retired_at.is_some() {
            return Err(AppError::InvalidState("it is no longer used".into()));
        }
        if !retire && a.checked_at.is_some() {
            return Err(AppError::InvalidState("it is already checked".into()));
        }
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE customer_refund_accounts SET {set}, version = version + 1 WHERE id = $1"
        )))
        .bind(id)
        .bind(user(meta)?.as_uuid())
        .bind(text)
        .execute(&mut *tx)
        .await
        .map_err(refund_refused)?;
        audit_account(
            &mut tx,
            meta,
            action,
            id,
            Some(text),
            json!({"customer_id": a.customer_id.as_uuid(), "kind": a.kind.as_str()}),
        )
        .await?;
        complete(&mut tx, meta, scope, &id).await?;
    }
    let saved = account_in(&mut tx, org, id)
        .await?
        .ok_or(AppError::NotFound("refund account"))?;
    tx.commit().await.map_err(refund_refused)?;
    Ok(saved)
}

impl RefundStore for PgDirectory {
    async fn replayed_refund(
        &self,
        meta: &CommandMeta,
        scope: &'static str,
    ) -> AppResult<Option<Refund>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        match peek::<Uuid>(&mut conn, meta, scope).await? {
            Some(id) => refund_in(&mut conn, meta.organization_id, id).await,
            None => Ok(None),
        }
    }

    async fn received_left(
        &self,
        org: OrganizationId,
        customer: CustomerId,
    ) -> AppResult<Vec<(FinanceLineId, Money)>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        received_in(&mut conn, org, customer).await
    }

    async fn create_refund(&self, meta: &CommandMeta, refund: &NewRefund) -> AppResult<Refund> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<Uuid>(&mut tx, meta, CREATE_SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                insert(&mut tx, meta, refund).await?;
                complete(&mut tx, meta, CREATE_SCOPE, &refund.id).await?;
                refund.id
            }
        };
        let saved = must_refund(&mut tx, meta.organization_id, id).await?;
        tx.commit().await.map_err(refund_refused)?;
        Ok(saved)
    }

    async fn step_refund(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: &RefundStep,
    ) -> AppResult<Refund> {
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, step.scope()).await? {
            let r = lock(&mut tx, org, id, expected_version).await?;
            step_in(&mut tx, meta, &r, step).await?;
            complete(&mut tx, meta, step.scope(), &id).await?;
        }
        let saved = must_refund(&mut tx, org, id).await?;
        tx.commit().await.map_err(refund_refused)?;
        Ok(saved)
    }

    async fn match_refund_line(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        line: StatementLineId,
        line_version: i32,
    ) -> AppResult<Refund> {
        const SCOPE: &str = "finance.refund.match";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            lock(&mut tx, org, id, expected_version).await?;
            let l = fitting(&mut tx, id, line)
                .await?
                .ok_or_else(|| AppError::Precondition {
                    code: "LINE_DOES_NOT_FIT",
                    message: "the refund is not sent or is already matched, or the statement \
                              line is not open, or its account, amount or date is not this \
                              refund's"
                        .into(),
                })?;
            check_version(l.line_version, line_version)?;
            match_line_in(&mut tx, meta, id, &l).await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_refund(&mut tx, org, id).await?;
        tx.commit().await.map_err(refund_refused)?;
        Ok(saved)
    }

    async fn unmatch_refund_line(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<Refund> {
        const SCOPE: &str = "finance.refund.unmatch";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            lock(&mut tx, org, id, expected_version).await?;
            let line: Uuid = sqlx::query_scalar(
                "UPDATE customer_refund_lines SET undone_by = $2, undone_at = now()
                 WHERE refund_id = $1 AND undone_at IS NULL RETURNING line_id",
            )
            .bind(id)
            .bind(user(meta)?.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .ok_or_else(|| {
                AppError::InvalidState("no statement line is matched to this refund".into())
            })?;
            sqlx::query(
                "UPDATE statement_lines SET status = 'unmatched', decided_by = NULL,
                     decided_at = NULL, version = version + 1
                 WHERE id = $1 AND status = 'refund'",
            )
            .bind(line)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            sqlx::query("UPDATE customer_refunds SET version = version + 1 WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await
                .map_err(refund_refused)?;
            audit_refund(
                &mut tx,
                meta,
                "finance.refund_unmatched",
                id,
                Some(reason),
                json!({"line_id": line}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_refund(&mut tx, org, id).await?;
        tx.commit().await.map_err(refund_refused)?;
        Ok(saved)
    }

    async fn get_refund(&self, org: OrganizationId, id: Uuid) -> AppResult<Option<Refund>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        refund_in(&mut conn, org, id).await
    }

    async fn list_refunds(
        &self,
        org: OrganizationId,
        filter: &RefundFilter,
        page: Page,
    ) -> AppResult<Paged<Refund>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let mut rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} AND ($2::uuid IS NULL OR r.customer_id = $2)
               AND ($3::uuid IS NULL OR r.payment_id = $3)
               AND ($4::text IS NULL OR r.status = $4)
               AND (NOT $5 OR r.status IN ('requested', 'prepared', 'approved'))
               AND ($6::uuid[] IS NULL OR r.branch_id = ANY($6))
               AND ($7::uuid IS NULL OR r.id < $7)
             ORDER BY r.id DESC LIMIT $8",
            select()
        )))
        .bind(org.as_uuid())
        .bind(filter.customer.map(|c| c.as_uuid()))
        .bind(filter.payment.map(|p| p.as_uuid()))
        .bind(filter.status.map(RefundStatus::as_str))
        .bind(filter.open)
        .bind(
            filter
                .branches
                .as_ref()
                .map(|b| b.iter().map(|x| x.as_uuid()).collect::<Vec<_>>()),
        )
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
        let more = rows.len() > limit;
        rows.truncate(limit);
        let mut items = Vec::with_capacity(rows.len());
        for r in &rows {
            items.push(full(&mut conn, org, r).await?);
        }
        Ok(Paged {
            next_cursor: more.then(|| items.last().map(|i| i.id)).flatten(),
            items,
        })
    }

    async fn refund_accounts(
        &self,
        org: OrganizationId,
        customer: CustomerId,
    ) -> AppResult<Vec<RefundAccount>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{ACCOUNT_SELECT} AND a.customer_id = $2
             ORDER BY (a.retired_at IS NOT NULL), a.kind DESC, a.id"
        )))
        .bind(org.as_uuid())
        .bind(customer.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(account_row)
        .collect()
    }

    async fn get_refund_account(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> AppResult<Option<RefundAccount>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        account_in(&mut conn, org, id).await
    }

    async fn add_refund_account(
        &self,
        meta: &CommandMeta,
        account: &NewRefundAccount,
    ) -> AppResult<RefundAccount> {
        const SCOPE: &str = "finance.refund_account.add";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                sqlx::query(
                    "INSERT INTO customer_refund_accounts (id, organization_id, customer_id, kind,
                         number, bank_name, holder_name, added_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
                )
                .bind(account.id)
                .bind(org.as_uuid())
                .bind(account.customer.as_uuid())
                .bind(account.kind.as_str())
                .bind(&account.number)
                .bind(account.bank_name.as_deref())
                .bind(&account.holder_name)
                .bind(user(meta)?.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(refund_refused)?;
                audit_account(
                    &mut tx,
                    meta,
                    "finance.refund_account_added",
                    account.id,
                    None,
                    json!({"customer_id": account.customer.as_uuid(),
                           "kind": account.kind.as_str(), "number": account.number,
                           "bank_name": account.bank_name, "holder_name": account.holder_name}),
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &account.id).await?;
                account.id
            }
        };
        let saved = account_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("refund account"))?;
        tx.commit().await.map_err(refund_refused)?;
        Ok(saved)
    }

    async fn check_refund_account(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        note: &str,
    ) -> AppResult<RefundAccount> {
        change_account(self, meta, id, expected_version, note, false).await
    }

    async fn retire_refund_account(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<RefundAccount> {
        change_account(self, meta, id, expected_version, reason, true).await
    }
}
