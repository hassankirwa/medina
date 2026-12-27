//! Daily closing and reconciliation in Postgres (migration `20261226000018_daily_closing`,
//! ADR 0023): a branch's cash from the ledger, its counts and close under the branch's cash
//! lock, finance's morning page, its open items, and statement closing balances.

use medina_application::context::CommandMeta;
use medina_application::daily_close::closing_blockers;
use medina_application::ports::daily_close::{
    AccountDay, BranchDay, BranchReconciliation, DailyCloseStore, DayCount, DayFacts, DayNotes,
    Explanation, OpenItem, Overdue, StatementBalance,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::daily_close::CashDay;
use medina_domain::finance::entry::{EntryDraft, LineDraft, Partner, Side, Source};
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, FinanceAccountId, FinanceEntryId, FinanceJournalId, OrganizationId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::customer_payments::CODE_SQL;
use super::finance::{post_in, refused, reverse_in, user};
use super::payment_on_delivery::DUE_SQL;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

const CASH_DIFFERENCES: &str = "6910";

fn dec(r: &PgRow, column: &str) -> AppResult<Decimal> {
    opt_dec(r, column)?.ok_or_else(|| AppError::internal(format!("{column} is missing")))
}

fn opt_dec(r: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    r.try_get::<Option<String>, _>(column)
        .map_err(db)?
        .map(|t| {
            t.parse()
                .map_err(|_| AppError::internal("bad amount in the database"))
        })
        .transpose()
}

fn ids(branches: Option<Vec<BranchId>>) -> Option<Vec<Uuid>> {
    branches.map(|b| b.iter().map(|x| x.as_uuid()).collect())
}

/// An account by its code, for entries the system posts itself.
pub(super) async fn account_by_code(
    conn: &mut PgConnection,
    org: OrganizationId,
    code: &str,
) -> AppResult<FinanceAccountId> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM finance_accounts WHERE organization_id = $1 AND code = $2 AND active",
    )
    .bind(org.as_uuid())
    .bind(code)
    .fetch_optional(conn)
    .await
    .map_err(db)?
    .map(FinanceAccountId::from_uuid)
    .ok_or_else(|| AppError::Precondition {
        code: "ACCOUNT_MISSING",
        message: format!("finance account {code} is missing or inactive"),
    })
}

pub(super) fn line(account: FinanceAccountId, side: Side, amount: Money) -> LineDraft {
    LineDraft {
        account,
        partner: Partner::None,
        description: None,
        tax_code: None,
        due_date: None,
        side,
        amount,
    }
}

// ---- a branch's day ----

/// The branch's cash account for one day. A reversal counts with what it reversed.
async fn cash_in(conn: &mut PgConnection, branch: Uuid, day: Date) -> AppResult<CashDay> {
    let r = sqlx::query(
        "WITH moved AS (
           SELECT e.entry_date AS d, l.debit - l.credit AS n, o.id IS NOT NULL AS reversal,
                  COALESCE(o.source_type, e.source_type) AS source
           FROM finance_accounts a
           JOIN finance_lines l ON l.account_id = a.id
           JOIN finance_entries e ON e.id = l.entry_id
           LEFT JOIN finance_entries o ON o.id = e.reverses_entry_id
           WHERE a.branch_id = $1 AND a.kind = 'cash' AND e.entry_date <= $2)
         SELECT COALESCE(sum(n) FILTER (WHERE d < $2), 0)::text AS opening,
           COALESCE(sum(n) FILTER (WHERE d = $2 AND source = 'customer_payment' AND NOT reversal), 0)::text
             AS received,
           COALESCE(-sum(n) FILTER (WHERE d = $2 AND (source = 'customer_refund'
                                    OR (source = 'customer_payment' AND reversal))), 0)::text
             AS returned,
           COALESCE(-sum(n) FILTER (WHERE d = $2 AND source = 'money_transfer'), 0)::text AS banked,
           COALESCE(sum(n) FILTER (WHERE d = $2
                                   AND source NOT IN ('customer_payment', 'customer_refund',
                                                    'money_transfer')), 0)::text
             AS other
         FROM moved",
    )
    .bind(branch)
    .bind(day)
    .fetch_one(conn)
    .await
    .map_err(db)?;
    Ok(CashDay {
        opening: dec(&r, "opening")?,
        received: dec(&r, "received")?,
        returned: dec(&r, "returned")?,
        banked: dec(&r, "banked")?,
        other: dec(&r, "other")?,
    })
}

/// Money in recorded on the branch's accounts of a kind for a day, and what their statement
/// shows: customers' money only (transfers, charges and returned cheques are left out), once
/// imported lines reach the day. A cheque counts on the day it cleared.
const ACCOUNT_DAY_SQL: &str = "SELECT
     (SELECT COALESCE(sum(p.amount), 0) FROM customer_payments p
       JOIN finance_journals j ON j.id = p.journal_id
       WHERE j.branch_id = b.id AND j.kind::text = k.kind AND p.reversed_at IS NULL
         AND CASE WHEN p.method = 'cheque' THEN p.cleared_on ELSE p.payment_date END = $2)::text
       AS recorded,
     CASE WHEN EXISTS (SELECT 1 FROM statement_lines s JOIN finance_journals j ON j.id = s.journal_id
                       WHERE j.branch_id = b.id AND j.kind::text = k.kind AND s.line_date >= $2)
       THEN (SELECT COALESCE(sum(s.amount), 0) FROM statement_lines s
             JOIN finance_journals j ON j.id = s.journal_id
             WHERE j.branch_id = b.id AND j.kind::text = k.kind AND s.line_date = $2
               AND s.amount > 0 AND s.status IN ('unmatched', 'suggested', 'matched'))::text
     END AS statement
   FROM branches b CROSS JOIN (SELECT $3::text AS kind) k WHERE b.id = $1";

async fn account_day_in(
    conn: &mut PgConnection,
    branch: Uuid,
    day: Date,
    kind: &str,
) -> AppResult<AccountDay> {
    let r = sqlx::query(ACCOUNT_DAY_SQL)
        .bind(branch)
        .bind(day)
        .bind(kind)
        .fetch_one(conn)
        .await
        .map_err(db)?;
    Ok(AccountDay {
        recorded: dec(&r, "recorded")?,
        statement: opt_dec(&r, "statement")?,
    })
}

const DAY_SELECT: &str = "SELECT d.id, d.branch_id, b.name AS branch_name, d.day, d.status,
       d.opening::text AS opening, d.received::text AS received, d.returned::text AS returned,
       d.banked::text AS banked, d.other::text AS other, d.counted::text AS counted,
       d.difference_reason, d.till_stated::text AS till_stated, d.till_explanation,
       d.gulf_explanation, d.counted_by, cu.display_name AS counted_by_name, d.counted_at,
       xu.display_name AS closed_by_name, d.closed_at, ru.display_name AS reopened_by_name,
       d.reopened_at, d.reopen_reason, d.difference_entry_id, d.version
     FROM branch_days d
     JOIN branches b ON b.id = d.branch_id
     JOIN users cu ON cu.id = d.counted_by
     LEFT JOIN users xu ON xu.id = d.closed_by
     LEFT JOIN users ru ON ru.id = d.reopened_by
     WHERE d.organization_id = $1";

fn day_row(r: &PgRow) -> AppResult<BranchDay> {
    Ok(BranchDay {
        id: r.try_get("id").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        day: r.try_get("day").map_err(db)?,
        status: r.try_get("status").map_err(db)?,
        cash: CashDay {
            opening: dec(r, "opening")?,
            received: dec(r, "received")?,
            returned: dec(r, "returned")?,
            banked: dec(r, "banked")?,
            other: dec(r, "other")?,
        },
        counted: dec(r, "counted")?,
        difference_reason: r.try_get("difference_reason").map_err(db)?,
        till_stated: opt_dec(r, "till_stated")?,
        till_explanation: r.try_get("till_explanation").map_err(db)?,
        gulf_explanation: r.try_get("gulf_explanation").map_err(db)?,
        counted_by: UserId::from_uuid(r.try_get("counted_by").map_err(db)?),
        counted_by_name: r.try_get("counted_by_name").map_err(db)?,
        counted_at: r.try_get("counted_at").map_err(db)?,
        closed_by_name: r.try_get("closed_by_name").map_err(db)?,
        closed_at: r.try_get("closed_at").map_err(db)?,
        reopened_by_name: r.try_get("reopened_by_name").map_err(db)?,
        reopened_at: r.try_get("reopened_at").map_err(db)?,
        reopen_reason: r.try_get("reopen_reason").map_err(db)?,
        difference_entry_id: r
            .try_get::<Option<Uuid>, _>("difference_entry_id")
            .map_err(db)?
            .map(FinanceEntryId::from_uuid),
        version: r.try_get("version").map_err(db)?,
        counts: Vec::new(),
    })
}

async fn day_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<BranchDay>> {
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!("{DAY_SELECT} AND d.id = $2")))
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
    else {
        return Ok(None);
    };
    let mut day = day_row(&row)?;
    day.counts = sqlx::query(
        "SELECT c.counted::text AS counted, c.expected::text AS expected, c.reason,
                u.display_name, c.counted_at
         FROM branch_day_counts c JOIN users u ON u.id = c.counted_by
         WHERE c.branch_day_id = $1 ORDER BY c.counted_at, c.id",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(DayCount {
            counted: dec(r, "counted")?,
            expected: dec(r, "expected")?,
            reason: r.try_get("reason").map_err(db)?,
            counted_by_name: r.try_get("display_name").map_err(db)?,
            counted_at: r.try_get("counted_at").map_err(db)?,
        })
    })
    .collect::<AppResult<_>>()?;
    Ok(Some(day))
}

async fn must_day(conn: &mut PgConnection, org: OrganizationId, id: Uuid) -> AppResult<BranchDay> {
    day_in(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("branch day"))
}

async fn facts_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    branch: BranchId,
    day: Date,
) -> AppResult<Option<DayFacts>> {
    let b = branch.as_uuid();
    let Some(r) = sqlx::query(
        "SELECT b.name,
                (SELECT d.id FROM branch_days d WHERE d.branch_id = b.id AND d.day = $3) AS record,
                (SELECT max(d.day) FROM branch_days d
                  WHERE d.branch_id = b.id AND d.status = 'closed') AS last_closed,
                (SELECT min(t.day) FROM branch_trading_days($1, daily_close_start($1), $3 - 1) t
                  WHERE t.branch_id = b.id
                    AND NOT EXISTS (SELECT 1 FROM branch_days d
                                    WHERE d.branch_id = b.id AND d.day = t.day
                                      AND d.status = 'closed')) AS earlier_open
         FROM branches b WHERE b.organization_id = $1 AND b.id = $2",
    )
    .bind(org.as_uuid())
    .bind(b)
    .bind(day)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let record = match r.try_get::<Option<Uuid>, _>("record").map_err(db)? {
        Some(id) => day_in(conn, org, id).await?,
        None => None,
    };
    Ok(Some(DayFacts {
        branch_id: branch,
        branch_name: r.try_get("name").map_err(db)?,
        day,
        record,
        cash: cash_in(conn, b, day).await?,
        till: account_day_in(conn, b, day, "mpesa").await?,
        gulf: account_day_in(conn, b, day, "bank").await?,
        earlier_open: r.try_get("earlier_open").map_err(db)?,
        last_closed: r.try_get("last_closed").map_err(db)?,
    }))
}

/// The day's branch and date, its row locked and the branch's cash held still.
async fn lock_day(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
    expected_version: i32,
) -> AppResult<(BranchId, Date, String)> {
    let r = sqlx::query("SELECT branch_id FROM branch_days WHERE organization_id = $1 AND id = $2")
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("branch day"))?;
    let branch: Uuid = r.try_get("branch_id").map_err(db)?;
    lock_cash(conn, branch).await?;
    let r = sqlx::query("SELECT day, status, version FROM branch_days WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
    check_version(r.try_get("version").map_err(db)?, expected_version)?;
    Ok((
        BranchId::from_uuid(branch),
        r.try_get("day").map_err(db)?,
        r.try_get("status").map_err(db)?,
    ))
}

async fn lock_cash(conn: &mut PgConnection, branch: Uuid) -> AppResult<()> {
    sqlx::query("SELECT lock_branch_cash($1, true)")
        .bind(branch)
        .execute(conn)
        .await
        .map_err(db)?;
    Ok(())
}

async fn audit_day(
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
            object_type: "branch_day",
            object_id: Some(id),
            reason,
            changes,
        },
    )
    .await
}

async fn cash_journal(
    conn: &mut PgConnection,
    branch: BranchId,
) -> AppResult<(FinanceJournalId, FinanceAccountId)> {
    let (journal, account): (Uuid, Uuid) = sqlx::query_as(
        "SELECT id, default_account_id FROM finance_journals
         WHERE branch_id = $1 AND kind = 'cash' AND active ORDER BY code LIMIT 1",
    )
    .bind(branch.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)?
    .ok_or_else(|| AppError::Precondition {
        code: "NO_BRANCH_ACCOUNT",
        message: "the branch has no active cash till".into(),
    })?;
    Ok((
        FinanceJournalId::from_uuid(journal),
        FinanceAccountId::from_uuid(account),
    ))
}

// ---- open items ----

/// Everything open up to `$2`: payments overdue since `$3`, transfers since `$4`. Only what
/// happened from the start of daily closing, except money in with no customer.
fn items_sql() -> String {
    format!(
        "WITH start AS (SELECT daily_close_start($1) AS d),
         on_line AS (
           SELECT l.payment_id FROM statement_lines l
            WHERE l.organization_id = $1 AND l.status IN ('matched', 'bounced')
              AND l.payment_id IS NOT NULL
           UNION SELECT sp.payment_id FROM statement_line_payments sp
            WHERE sp.organization_id = $1 AND sp.undone_at IS NULL),
         -- Live payments no statement line stands for, on a branch's own till or Gulf account.
         loose AS (
           SELECT p.id, p.journal_id, j.branch_id, p.payment_date, p.amount, p.reference,
                  c.name AS customer, {CODE_SQL} AS code
           FROM customer_payments p
           JOIN finance_journals j ON j.id = p.journal_id
           JOIN customers c ON c.id = p.customer_id, start
           WHERE p.organization_id = $1 AND p.reversed_at IS NULL
             AND p.method IN ('mpesa', 'bank_transfer') AND j.branch_id IS NOT NULL
             AND p.payment_date >= start.d AND p.payment_date <= $2
             AND NOT EXISTS (SELECT 1 FROM on_line x WHERE x.payment_id = p.id)),
         open_lines AS (
           SELECT s.id, s.journal_id, j.branch_id, s.line_date, s.reference, s.payer_name,
                  s.amount, s.amount - COALESCE((SELECT sum(sp.amount) FROM statement_line_payments sp
                                       WHERE sp.line_id = s.id AND sp.undone_at IS NULL), 0) AS open
           FROM statement_lines s JOIN finance_journals j ON j.id = s.journal_id
           WHERE s.organization_id = $1 AND s.status IN ('unmatched', 'suggested')
             AND s.amount > 0 AND s.line_date <= $2),
         differs AS (
           SELECT DISTINCT ON (s.id) s.id AS line_id, p.id AS payment_id, s.branch_id,
                  s.line_date, s.amount, p.amount AS recorded, s.reference, p.customer
           FROM open_lines s JOIN loose p ON p.journal_id = s.journal_id
            AND upper(btrim(p.reference)) = upper(btrim(s.reference)) AND p.amount <> s.amount
           ORDER BY s.id, p.id),
         twice AS (
           SELECT upper(btrim(p.reference)) AS ref, (array_agg(p.id ORDER BY p.id DESC))[1] AS id,
                  (array_agg(p.branch_id ORDER BY p.id DESC))[1] AS branch_id,
                  max(p.payment_date) AS d, max(p.amount) AS amount,
                  string_agg(DISTINCT c.name, ' and ') AS who
           FROM customer_payments p JOIN customers c ON c.id = p.customer_id, start
           WHERE p.organization_id = $1 AND p.reversed_at IS NULL
             AND p.method IN ('mpesa', 'bank_transfer') AND p.reference IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM statement_line_payments sp
                             WHERE sp.payment_id = p.id AND sp.undone_at IS NULL)
           GROUP BY 1
           HAVING count(DISTINCT p.customer_id) > 1 AND max(p.payment_date) >= min(start.d)
              AND max(p.payment_date) <= $2),
         item AS (
           SELECT 'no_customer' AS kind, s.id AS object_id, s.branch_id, s.line_date AS d,
                  s.open AS amount, NULL::numeric AS other_amount, s.reference, s.payer_name AS who
           FROM open_lines s WHERE NOT EXISTS (SELECT 1 FROM differs x WHERE x.line_id = s.id)
           UNION ALL
           SELECT 'amount_differs', line_id, branch_id, line_date, amount, recorded, reference,
                  customer FROM differs
           UNION ALL
           SELECT 'not_on_statement', p.id, p.branch_id, p.payment_date, p.amount, NULL,
                  COALESCE(p.reference, p.code), p.customer
           FROM loose p WHERE p.payment_date <= $3
             AND NOT EXISTS (SELECT 1 FROM differs x WHERE x.payment_id = p.id)
           UNION ALL
           SELECT 'code_used_twice', id, branch_id, d, amount, NULL, ref, who FROM twice
           UNION ALL
           SELECT 'transfer_late', t.id, t.branch_id, t.sent_on, t.amount, NULL,
                  'TRF-' || t.year || '-' || lpad(t.number::text, greatest(5, length(t.number::text)), '0'),
                  NULL
           FROM money_transfers t
           WHERE t.organization_id = $1 AND t.status = 'in_transit' AND t.sent_on <= LEAST($2, $4)
           UNION ALL
           SELECT 'refund_late', r.id, r.branch_id, r.paid_on, r.amount, NULL,
                  'RFD-' || r.year || '-' || lpad(r.number::text, greatest(5, length(r.number::text)), '0'),
                  c.name
           FROM customer_refunds r JOIN customers c ON c.id = r.customer_id, start
           WHERE r.organization_id = $1 AND r.status = 'paid' AND r.method <> 'cash'
             AND r.paid_on >= start.d AND r.paid_on <= LEAST($2, $3)
             AND NOT EXISTS (SELECT 1 FROM customer_refund_lines x
                             WHERE x.refund_id = r.id AND x.undone_at IS NULL)
           UNION ALL
           SELECT 'released_unpaid', x.id, x.site_id, x.d, x.due + x.owed, NULL,
                  'SO-' || lpad(x.number::text, greatest(5, length(x.number::text)), '0'), x.customer
           FROM (SELECT r.id, o.site_id, (r.released_at AT TIME ZONE b.timezone)::date AS d,
                        o.number, c.name AS customer, {DUE_SQL} AS due,
                        COALESCE((SELECT sum(oi.balance_due) FROM sales_invoices i
                                   JOIN finance_lines fl ON fl.entry_id = i.entry_id
                                   JOIN finance_open_items oi ON oi.line_id = fl.id
                                   WHERE i.order_id = o.id AND i.status = 'issued'
                                     AND oi.side = 'debit'), 0) AS owed
                 FROM order_payment_releases r
                 JOIN sales_orders o ON o.id = r.order_id
                 JOIN customers c ON c.id = o.customer_id
                 JOIN branches b ON b.id = o.site_id
                 WHERE r.organization_id = $1 AND o.status <> 'cancelled') x, start
           WHERE x.d >= start.d AND x.d <= $2 AND x.due + x.owed > 0
           UNION ALL
           SELECT 'not_invoiced', o.id, o.site_id, x.d,
                  sales_order_uninvoiced_value(o.organization_id, o.id), NULL,
                  'SO-' || lpad(o.number::text, greatest(5, length(o.number::text)), '0'), c.name
           FROM (SELECT order_id, max(delivered_on) AS d FROM sales_deliveries
                  WHERE organization_id = $1 GROUP BY order_id) x
           JOIN sales_orders o ON o.id = x.order_id
           JOIN customers c ON c.id = o.customer_id, start
           WHERE x.d >= start.d AND x.d <= $2
             AND sales_order_uninvoiced_value(o.organization_id, o.id) > 0 AND {DUE_SQL} = 0
           UNION ALL
           SELECT 'cash_with_driver', x.stop_id, x.site_id, x.d, x.amount - x.taken, NULL,
                  'SO-' || lpad(x.number::text, greatest(5, length(x.number::text)), '0'),
                  concat_ws(' · ', x.driver, x.customer)
           FROM (SELECT k.stop_id, r.site_id, (k.recorded_at AT TIME ZONE b.timezone)::date AS d,
                        k.amount, o.number, r.driver, c.name AS customer,
                        COALESCE((SELECT sum(tl.amount) FROM payment_takings t
                                   JOIN payment_taking_lines tl ON tl.taking_id = t.id
                                   WHERE t.order_id = k.order_id AND t.status = 'taken'
                                     AND tl.method = 'cash' AND t.taken_at >= k.recorded_at), 0)
                          AS taken
                 FROM delivery_stop_collections k
                 JOIN delivery_runs r ON r.id = k.run_id
                 JOIN branches b ON b.id = r.site_id
                 JOIN sales_orders o ON o.id = k.order_id
                 JOIN customers c ON c.id = o.customer_id
                 WHERE k.organization_id = $1 AND k.method = 'cash') x, start
           WHERE x.d >= start.d AND x.d <= $2 AND x.amount > x.taken)
         SELECT i.kind, i.object_id, i.branch_id, b.name AS branch_name, i.d,
                i.amount::text AS amount, i.other_amount::text AS other_amount, i.reference,
                i.who, e.reason, u.display_name AS explained_by, e.explained_at
         FROM item i
         LEFT JOIN branches b ON b.id = i.branch_id
         LEFT JOIN reconciliation_explanations e
           ON e.organization_id = $1 AND e.kind = i.kind AND e.object_id = i.object_id
         LEFT JOIN users u ON u.id = e.explained_by
         ORDER BY (e.id IS NOT NULL), i.d, i.kind, i.object_id"
    )
}

pub(super) async fn items_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    day: Date,
    overdue: Overdue,
) -> AppResult<Vec<OpenItem>> {
    sqlx::query(sqlx::AssertSqlSafe(items_sql()))
        .bind(org.as_uuid())
        .bind(day)
        .bind(overdue.payments)
        .bind(overdue.transfers)
        .fetch_all(conn)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            let reason: Option<String> = r.try_get("reason").map_err(db)?;
            Ok(OpenItem {
                kind: r.try_get("kind").map_err(db)?,
                object_id: r.try_get("object_id").map_err(db)?,
                branch_id: r
                    .try_get::<Option<Uuid>, _>("branch_id")
                    .map_err(db)?
                    .map(BranchId::from_uuid),
                branch_name: r.try_get("branch_name").map_err(db)?,
                date: r.try_get("d").map_err(db)?,
                amount: dec(r, "amount")?,
                other_amount: opt_dec(r, "other_amount")?,
                reference: r.try_get("reference").map_err(db)?,
                who: r.try_get("who").map_err(db)?,
                explanation: match reason {
                    Some(reason) => Some(Explanation {
                        reason,
                        by_name: r.try_get("explained_by").map_err(db)?,
                        at: r.try_get("explained_at").map_err(db)?,
                    }),
                    None => None,
                },
            })
        })
        .collect()
}

// ---- statement balances ----

pub(super) async fn balances_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    month: Date,
) -> AppResult<Vec<StatementBalance>> {
    sqlx::query(
        "WITH m AS (SELECT $2::date AS start, ($2::date + interval '1 month')::date AS stop)
         SELECT j.id, j.name, b.name AS branch_name, bal.ledger::text AS ledger,
                s.closing_balance::text AS closing, (s.closing_balance - bal.ledger)::text AS difference,
                s.explanation, s.difference::text AS explained_difference,
                u.display_name AS recorded_by_name, s.recorded_at
         FROM m CROSS JOIN finance_journals j
         JOIN branches b ON b.id = j.branch_id
         CROSS JOIN LATERAL (
           SELECT COALESCE(sum(l.debit - l.credit), 0) AS ledger,
                  COALESCE(bool_or(e.entry_date >= m.start), false) AS moved
           FROM finance_lines l JOIN finance_entries e ON e.id = l.entry_id
           WHERE l.organization_id = $1 AND l.account_id = j.default_account_id
             AND e.entry_date < m.stop) bal
         LEFT JOIN account_statement_balances s
           ON s.organization_id = $1 AND s.journal_id = j.id AND s.month = m.start
         LEFT JOIN users u ON u.id = s.recorded_by
         WHERE j.organization_id = $1 AND j.kind IN ('mpesa', 'bank')
           AND (bal.moved OR s.journal_id IS NOT NULL
                OR EXISTS (SELECT 1 FROM statement_lines x WHERE x.journal_id = j.id
                             AND x.line_date >= m.start AND x.line_date < m.stop))
         ORDER BY b.name, j.kind::text DESC, j.code",
    )
    .bind(org.as_uuid())
    .bind(month)
    .fetch_all(conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(StatementBalance {
            journal_id: FinanceJournalId::from_uuid(r.try_get("id").map_err(db)?),
            journal_name: r.try_get("name").map_err(db)?,
            branch_name: r.try_get("branch_name").map_err(db)?,
            ledger_balance: dec(r, "ledger")?,
            closing_balance: opt_dec(r, "closing")?,
            difference: opt_dec(r, "difference")?,
            explanation: r.try_get("explanation").map_err(db)?,
            explained_difference: opt_dec(r, "explained_difference")?,
            recorded_by_name: r.try_get("recorded_by_name").map_err(db)?,
            recorded_at: r.try_get("recorded_at").map_err(db)?,
        })
    })
    .collect()
}

/// What month end asks of daily closing: trading days not closed, items not explained, and
/// accounts not agreed with their statements. All zero for a month before the start.
pub(super) struct ClosingFigures {
    pub days_open: i64,
    pub items_unexplained: i64,
    pub balances_open: i64,
}

pub(super) async fn closing_figures_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    month: Date,
) -> AppResult<ClosingFigures> {
    let r = sqlx::query(
        "SELECT GREATEST(daily_close_start($1), $2::date) AS first,
                ($2::date + interval '1 month')::date - 1 AS last",
    )
    .bind(org.as_uuid())
    .bind(month)
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let first: Date = r.try_get("first").map_err(db)?;
    let last: Date = r.try_get("last").map_err(db)?;
    if first > last {
        return Ok(ClosingFigures {
            days_open: 0,
            items_unexplained: 0,
            balances_open: 0,
        });
    }
    let days_open = sqlx::query_scalar(
        "SELECT count(*) FROM branch_trading_days($1, $2, $3) t
         WHERE NOT EXISTS (SELECT 1 FROM branch_days d WHERE d.branch_id = t.branch_id
                             AND d.day = t.day AND d.status = 'closed')",
    )
    .bind(org.as_uuid())
    .bind(first)
    .bind(last)
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let items = items_in(
        conn,
        org,
        last,
        medina_application::daily_close::overdue_now(),
    )
    .await?;
    // Lines with no customer have their own check.
    let unexplained = items
        .iter()
        .filter(|i| i.kind != "no_customer" && i.explanation.is_none() && i.date >= first)
        .count();
    let balances = balances_in(conn, org, month).await?;
    Ok(ClosingFigures {
        days_open,
        items_unexplained: i64::try_from(unexplained).map_err(AppError::internal)?,
        balances_open: i64::try_from(balances.iter().filter(|b| !b.settled()).count())
            .map_err(AppError::internal)?,
    })
}

impl DailyCloseStore for PgDirectory {
    async fn day_facts(
        &self,
        org: OrganizationId,
        branch: BranchId,
        day: Date,
    ) -> AppResult<Option<DayFacts>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        facts_in(&mut conn, org, branch, day).await
    }

    async fn branch_day(&self, org: OrganizationId, id: Uuid) -> AppResult<Option<BranchDay>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        day_in(&mut conn, org, id).await
    }

    async fn recent_days(
        &self,
        org: OrganizationId,
        branches: Option<Vec<BranchId>>,
        limit: i64,
    ) -> AppResult<Vec<BranchDay>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{DAY_SELECT} AND ($2::uuid[] IS NULL OR d.branch_id = ANY($2))
             ORDER BY d.day DESC, b.name LIMIT $3"
        )))
        .bind(org.as_uuid())
        .bind(ids(branches))
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(day_row)
        .collect()
    }

    async fn count_cash(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        day: Date,
        counted: Money,
        reason: Option<&str>,
    ) -> AppResult<BranchDay> {
        const SCOPE: &str = "finance.branch_day.count";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let by = user(meta)?.as_uuid();
                lock_cash(&mut tx, branch.as_uuid()).await?;
                let facts = facts_in(&mut tx, org, branch, day)
                    .await?
                    .ok_or(AppError::NotFound("branch"))?;
                if let Some(last) = facts.last_closed
                    && last >= day
                {
                    return Err(AppError::Precondition {
                        code: "DAY_CLOSED",
                        message: format!("the branch is closed up to {last}"),
                    });
                }
                if facts.record.as_ref().is_some_and(|r| r.status == "counted") && reason.is_none()
                {
                    return Err(AppError::field("reason", "say why it is counted again"));
                }
                let count = Uuid::now_v7();
                let c = facts.cash;
                // A new count is a new difference: its reason is given again.
                let id: Uuid = sqlx::query_scalar(
                    "INSERT INTO branch_days (id, organization_id, branch_id, day, status, count_id,
                         counted_by, opening, received, returned, banked, other, counted)
                     VALUES ($1, $2, $3, $4, 'counted', $5, $6, $7::numeric, $8::numeric,
                         $9::numeric, $10::numeric, $11::numeric, $12::numeric)
                     ON CONFLICT ON CONSTRAINT branch_days_once DO UPDATE SET
                         status = 'counted', count_id = EXCLUDED.count_id,
                         counted_by = EXCLUDED.counted_by, counted_at = now(),
                         opening = EXCLUDED.opening, received = EXCLUDED.received,
                         returned = EXCLUDED.returned, banked = EXCLUDED.banked,
                         other = EXCLUDED.other, counted = EXCLUDED.counted,
                         difference_reason = NULL, version = branch_days.version + 1
                     RETURNING id",
                )
                .bind(Uuid::now_v7())
                .bind(org.as_uuid())
                .bind(branch.as_uuid())
                .bind(day)
                .bind(count)
                .bind(by)
                .bind(c.opening.to_string())
                .bind(c.received.to_string())
                .bind(c.returned.to_string())
                .bind(c.banked.to_string())
                .bind(c.other.to_string())
                .bind(counted.to_string())
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                sqlx::query(
                    "INSERT INTO branch_day_counts (id, organization_id, branch_day_id, counted,
                         expected, reason, counted_by)
                     VALUES ($1, $2, $3, $4::numeric, $5::numeric, $6, $7)",
                )
                .bind(count)
                .bind(org.as_uuid())
                .bind(id)
                .bind(counted.to_string())
                .bind(c.expected().to_string())
                .bind(reason)
                .bind(by)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                audit_day(
                    &mut tx,
                    meta,
                    "finance.branch_day_counted",
                    id,
                    reason,
                    json!({"branch_id": branch.as_uuid(), "day": day.to_string(),
                           "counted": counted.to_string(), "expected": c.expected().to_string()}),
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &id).await?;
                id
            }
        };
        let saved = must_day(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn note_day(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        notes: &DayNotes,
    ) -> AppResult<BranchDay> {
        const SCOPE: &str = "finance.branch_day.note";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let (_, _, status) = lock_day(&mut tx, org, id, expected_version).await?;
            if status != "counted" {
                return Err(AppError::InvalidState(format!("the day is {status}")));
            }
            sqlx::query(
                "UPDATE branch_days SET
                     difference_reason = COALESCE($2, difference_reason),
                     till_stated = COALESCE($3::numeric, till_stated),
                     till_explanation = COALESCE($4, till_explanation),
                     gulf_explanation = COALESCE($5, gulf_explanation),
                     version = version + 1
                 WHERE id = $1",
            )
            .bind(id)
            .bind(notes.difference_reason.as_deref())
            .bind(notes.till_stated.map(|t| t.to_string()))
            .bind(notes.till_explanation.as_deref())
            .bind(notes.gulf_explanation.as_deref())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_day(
                &mut tx,
                meta,
                "finance.branch_day_noted",
                id,
                notes.difference_reason.as_deref(),
                json!({"till_stated": notes.till_stated.map(|t| t.to_string()),
                       "till_explanation": notes.till_explanation,
                       "gulf_explanation": notes.gulf_explanation}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_day(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }

    async fn close_day(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
    ) -> AppResult<BranchDay> {
        const SCOPE: &str = "finance.branch_day.close";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let by = user(meta)?;
            let (branch, day, status) = lock_day(&mut tx, org, id, expected_version).await?;
            if status == "closed" {
                return Err(AppError::InvalidState("the day is already closed".into()));
            }
            let facts = facts_in(&mut tx, org, branch, day)
                .await?
                .ok_or(AppError::NotFound("branch"))?;
            if let Some(b) = closing_blockers(&facts, Some(by)).into_iter().next() {
                return Err(AppError::Precondition {
                    code: b.code,
                    message: b.message,
                });
            }
            let record = facts
                .record
                .as_ref()
                .ok_or(AppError::NotFound("branch day"))?;
            let difference = record.cash.difference(record.counted);
            let entry = if difference.is_zero() {
                None
            } else {
                let (journal, cash) = cash_journal(&mut tx, branch).await?;
                let losses = account_by_code(&mut tx, org, CASH_DIFFERENCES).await?;
                let amount = Money::from_decimal("difference", difference.abs())
                    .map_err(AppError::internal)?;
                // Short: an expense. Over: the other way round.
                let (debit, credit) = if difference < Decimal::ZERO {
                    (losses, cash)
                } else {
                    (cash, losses)
                };
                // The count is the source: a day reopened and counted again posts again.
                let count: Uuid =
                    sqlx::query_scalar("SELECT count_id FROM branch_days WHERE id = $1")
                        .bind(id)
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db)?;
                let draft = EntryDraft {
                    branch,
                    journal,
                    date: day,
                    source: Source {
                        kind: "cash_difference".into(),
                        id: count,
                    },
                    description: Some(
                        format!(
                            "Cash {} at closing: {}",
                            if difference < Decimal::ZERO {
                                "short"
                            } else {
                                "over"
                            },
                            record.difference_reason.as_deref().unwrap_or_default()
                        )
                        .chars()
                        .take(500)
                        .collect(),
                    ),
                    approved_by: None,
                    lines: vec![
                        line(debit, Side::Debit, amount),
                        line(credit, Side::Credit, amount),
                    ],
                };
                Some(post_in(&mut tx, meta, &draft, None).await?)
            };
            sqlx::query(
                "UPDATE branch_days SET status = 'closed', closed_by = $2, closed_at = now(),
                     difference_entry_id = $3, till_recorded = $4::numeric,
                     till_statement = $5::numeric, gulf_recorded = $6::numeric,
                     gulf_statement = $7::numeric, version = version + 1
                 WHERE id = $1",
            )
            .bind(id)
            .bind(by.as_uuid())
            .bind(entry.map(|e| e.as_uuid()))
            .bind(facts.till.recorded.to_string())
            .bind(
                facts
                    .till
                    .compared_with(record.till_stated)
                    .map(|s| s.to_string()),
            )
            .bind(facts.gulf.recorded.to_string())
            .bind(facts.gulf.statement.map(|s| s.to_string()))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_day(
                &mut tx,
                meta,
                "finance.branch_day_closed",
                id,
                record.difference_reason.as_deref(),
                json!({"day": day.to_string(), "difference": difference.to_string(),
                       "entry_id": entry.map(|e| e.as_uuid())}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_day(&mut tx, org, id).await?;
        tx.commit()
            .await
            .map_err(|e| refused(e, "account or journal"))?;
        Ok(saved)
    }

    async fn reopen_day(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<BranchDay> {
        const SCOPE: &str = "finance.branch_day.reopen";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let by = user(meta)?;
            let (branch, day, status) = lock_day(&mut tx, org, id, expected_version).await?;
            if status != "closed" {
                return Err(AppError::InvalidState("the day is not closed".into()));
            }
            let last: Option<Date> = sqlx::query_scalar(
                "SELECT max(day) FROM branch_days WHERE branch_id = $1 AND status = 'closed'",
            )
            .bind(branch.as_uuid())
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            if let Some(last) = last
                && last > day
            {
                return Err(AppError::Precondition {
                    code: "LATER_DAY_CLOSED",
                    message: format!("reopen {last} first: days are closed in order"),
                });
            }
            // The month's close was checked with this day closed.
            let month_closed: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM finance_periods WHERE organization_id = $1
                    AND month = date_trunc('month', $2::date)::date AND status = 'closed')",
            )
            .bind(org.as_uuid())
            .bind(day)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
            if month_closed {
                return Err(AppError::Precondition {
                    code: "PERIOD_CLOSED",
                    message: "the day's month is closed".into(),
                });
            }
            let entry: Option<Uuid> =
                sqlx::query_scalar("SELECT difference_entry_id FROM branch_days WHERE id = $1")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(db)?;
            // Open first: the reversal is a cash entry on this day.
            sqlx::query(
                "UPDATE branch_days SET status = 'reopened', closed_by = NULL, closed_at = NULL,
                     difference_entry_id = NULL, reopened_by = $2, reopened_at = now(),
                     reopen_reason = $3, version = version + 1
                 WHERE id = $1",
            )
            .bind(id)
            .bind(by.as_uuid())
            .bind(reason)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            if let Some(e) = entry {
                reverse_in(&mut tx, meta, FinanceEntryId::from_uuid(e), day, reason).await?;
            }
            audit_day(
                &mut tx,
                meta,
                "finance.branch_day_reopened",
                id,
                Some(reason),
                json!({"day": day.to_string(), "reversed_entry_id": entry}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_day(&mut tx, org, id).await?;
        tx.commit()
            .await
            .map_err(|e| refused(e, "account or journal"))?;
        Ok(saved)
    }

    async fn reconciliation(
        &self,
        org: OrganizationId,
        day: Date,
        overdue: Overdue,
    ) -> AppResult<(Vec<BranchReconciliation>, Vec<OpenItem>)> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let items = items_in(&mut conn, org, day, overdue).await?;
        // Every selling branch, and any other site that took money.
        let rows = sqlx::query(
            "SELECT b.id, b.code, b.name, COALESCE(d.status,
                        CASE WHEN t.day IS NULL THEN 'no_trade' ELSE 'not_counted' END) AS day_status,
                    CASE WHEN d.status <> 'reopened' THEN d.counted END::text AS counted,
                    CASE WHEN d.status <> 'reopened' THEN d.difference END::text AS difference,
                    d.till_stated::text AS till_stated
             FROM branches b
             LEFT JOIN branch_days d ON d.branch_id = b.id AND d.day = $2
             LEFT JOIN branch_trading_days($1, $2, $2) t ON t.branch_id = b.id
             WHERE b.organization_id = $1 AND b.active
               AND (b.kind = 'branch' OR d.id IS NOT NULL OR t.day IS NOT NULL
                    OR EXISTS (SELECT 1 FROM customer_payments p WHERE p.branch_id = b.id))
             ORDER BY b.name, b.code",
        )
        .bind(org.as_uuid())
        .bind(day)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut branches = Vec::with_capacity(rows.len());
        for r in &rows {
            let id: Uuid = r.try_get("id").map_err(db)?;
            let branch = BranchId::from_uuid(id);
            let mine = |kind: &str| {
                items
                    .iter()
                    .filter(|i| {
                        i.branch_id == Some(branch) && i.kind == kind && i.explanation.is_none()
                    })
                    .collect::<Vec<_>>()
            };
            let unmatched = mine("no_customer");
            branches.push(BranchReconciliation {
                branch_id: branch,
                branch_code: r.try_get("code").map_err(db)?,
                branch_name: r.try_get("name").map_err(db)?,
                day_status: r.try_get("day_status").map_err(db)?,
                counted: opt_dec(r, "counted")?,
                difference: opt_dec(r, "difference")?,
                till: account_day_in(&mut conn, id, day, "mpesa").await?,
                till_stated: opt_dec(r, "till_stated")?,
                gulf: account_day_in(&mut conn, id, day, "bank").await?,
                unmatched_lines: i64::try_from(unmatched.len()).map_err(AppError::internal)?,
                unmatched_amount: unmatched.iter().map(|i| i.amount).sum(),
                not_on_statement: i64::try_from(mine("not_on_statement").len())
                    .map_err(AppError::internal)?,
            });
        }
        Ok((branches, items))
    }

    async fn explain(
        &self,
        meta: &CommandMeta,
        kind: &str,
        object: Uuid,
        reason: &str,
        day: Date,
        overdue: Overdue,
    ) -> AppResult<()> {
        const SCOPE: &str = "finance.reconciliation.explain";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let items = items_in(&mut tx, org, day, overdue).await?;
            if !items
                .iter()
                .any(|i| i.kind == kind && i.object_id == object)
            {
                return Err(AppError::NotFound("open item"));
            }
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO reconciliation_explanations (id, organization_id, kind, object_id,
                     reason, explained_by)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(id)
            .bind(org.as_uuid())
            .bind(kind)
            .bind(object)
            .bind(reason)
            .bind(user(meta)?.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(|e| match constraint(&e) {
                Some((c, _)) if c == UNIQUE_VIOLATION => AppError::Duplicate {
                    code: "ALREADY_EXPLAINED",
                    message: "this was already explained".into(),
                },
                _ => db(e),
            })?;
            audit_meta(
                &mut tx,
                meta,
                AuditEntry {
                    action: "finance.reconciliation_explained",
                    object_type: "reconciliation_item",
                    object_id: Some(object),
                    reason: Some(reason),
                    changes: json!({"kind": kind}),
                },
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        tx.commit().await.map_err(db)
    }

    async fn statement_balances(
        &self,
        org: OrganizationId,
        month: Date,
    ) -> AppResult<Vec<StatementBalance>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        balances_in(&mut conn, org, month).await
    }

    async fn record_statement_balance(
        &self,
        meta: &CommandMeta,
        journal: FinanceJournalId,
        month: Date,
        closing: Decimal,
        explanation: Option<&str>,
    ) -> AppResult<StatementBalance> {
        const SCOPE: &str = "finance.statement_balance.record";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<Uuid>(&mut tx, meta, SCOPE).await? {
            let row = balances_in(&mut tx, org, month)
                .await?
                .into_iter()
                .find(|b| b.journal_id == journal)
                .ok_or(AppError::NotFound("account that moved in the month"))?;
            let difference = closing - row.ledger_balance;
            if !difference.is_zero() && explanation.is_none() {
                return Err(AppError::field(
                    "explanation",
                    format!(
                        "the ledger has KES {:.2}, a difference of KES {difference:.2}: explain it",
                        row.ledger_balance
                    ),
                ));
            }
            let explanation = explanation.filter(|_| !difference.is_zero());
            sqlx::query(
                "INSERT INTO account_statement_balances (organization_id, journal_id, month,
                     closing_balance, difference, explanation, recorded_by)
                 VALUES ($1, $2, $3, $4::numeric, $5::numeric, $6, $7)
                 ON CONFLICT (organization_id, journal_id, month) DO UPDATE SET
                     closing_balance = EXCLUDED.closing_balance,
                     difference = EXCLUDED.difference, explanation = EXCLUDED.explanation,
                     recorded_by = EXCLUDED.recorded_by, recorded_at = now()",
            )
            .bind(org.as_uuid())
            .bind(journal.as_uuid())
            .bind(month)
            .bind(closing.to_string())
            .bind(difference.normalize().to_string())
            .bind(explanation)
            .bind(user(meta)?.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_meta(
                &mut tx,
                meta,
                AuditEntry {
                    action: "finance.statement_balance_recorded",
                    object_type: "finance_journal",
                    object_id: Some(journal.as_uuid()),
                    reason: explanation,
                    changes: json!({"month": month.to_string(), "closing_balance": closing.to_string(),
                                    "difference": difference.to_string()}),
                },
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &journal.as_uuid()).await?;
        }
        let saved = balances_in(&mut tx, org, month)
            .await?
            .into_iter()
            .find(|b| b.journal_id == journal)
            .ok_or(AppError::NotFound("account that moved in the month"))?;
        tx.commit().await.map_err(db)?;
        Ok(saved)
    }
}

/// The day a cancelled movement is reversed on: its own, unless the branch's cash or the month
/// has closed since; then today.
pub(super) async fn reversal_day(
    conn: &mut PgConnection,
    org: OrganizationId,
    branch: BranchId,
    day: Date,
    cash: bool,
) -> AppResult<Date> {
    let shut: bool = sqlx::query_scalar(
        "SELECT ($4 AND EXISTS (SELECT 1 FROM branch_days
                                WHERE branch_id = $2 AND status = 'closed' AND day >= $3))
             OR EXISTS (SELECT 1 FROM finance_periods WHERE organization_id = $1
                        AND month = date_trunc('month', $3::date)::date AND status = 'closed')",
    )
    .bind(org.as_uuid())
    .bind(branch.as_uuid())
    .bind(day)
    .bind(cash)
    .fetch_one(conn)
    .await
    .map_err(db)?;
    let today = medina_application::credit_rules::today_in_nairobi();
    Ok(if shut { today.max(day) } else { day })
}
