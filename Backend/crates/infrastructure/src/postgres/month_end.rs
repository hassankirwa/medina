//! Month-end in Postgres (plan `finance` phase 9): periods closed under the period row's lock
//! (a posting holds it FOR SHARE, so a close and a posting never cross), the close checklist's
//! figures, the journal summary and its exports, manual adjustments trial-posted when sent and
//! posted once approved.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::month_end::step_refusal;
use medina_application::opening_invoices::ADJUSTMENTS_JOURNAL;
use medina_application::ports::month_end::{
    Adjustment, AdjustmentLine, AdjustmentStatus, AdjustmentStep, FinanceExport, MonthEndStore,
    MonthFigures, NewAdjustment, NewExport, Period, PeriodEvent, PeriodStatus, PeriodStep,
    SummaryRow,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::{EntryDraft, LineDraft, Partner, Side, Source, document_code};
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceAccountId, FinanceEntryId, FinanceExportId, FinanceJournalId,
    ManualAdjustmentId, OrganizationId, PeriodEventId, StatementLineId, SupplierId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::finance::{post_in, refused, user};
use super::support::{AuditEntry, Claim, audit_meta, claim, complete, db};

fn decimal_of(r: &PgRow, column: &str) -> AppResult<Decimal> {
    let text: String = r.try_get(column).map_err(db)?;
    text.parse()
        .map_err(|_| AppError::internal("bad amount in the database"))
}

fn status_of(text: &str) -> AppResult<PeriodStatus> {
    PeriodStatus::parse(text).ok_or_else(|| AppError::internal("unknown period status"))
}

// ---- periods ----

const PERIOD_SELECT: &str = "SELECT p.month, p.status::text AS status_text, p.requested_by,
       ru.display_name AS requested_by_name, p.requested_at, cu.display_name AS changed_by_name,
       p.changed_at, p.version
     FROM finance_periods p
     LEFT JOIN users ru ON ru.id = p.requested_by
     JOIN users cu ON cu.id = p.changed_by";

fn period_row(r: &PgRow) -> AppResult<Period> {
    Ok(Period {
        month: r.try_get("month").map_err(db)?,
        status: status_of(&r.try_get::<String, _>("status_text").map_err(db)?)?,
        requested_by: r
            .try_get::<Option<Uuid>, _>("requested_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        requested_by_name: r.try_get("requested_by_name").map_err(db)?,
        requested_at: r.try_get("requested_at").map_err(db)?,
        changed_by_name: Some(r.try_get("changed_by_name").map_err(db)?),
        changed_at: Some(r.try_get("changed_at").map_err(db)?),
        events: Vec::new(),
        version: r.try_get("version").map_err(db)?,
    })
}

async fn period_in(
    conn: &mut PgConnection,
    organization: OrganizationId,
    month: Date,
) -> AppResult<Period> {
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{PERIOD_SELECT} WHERE p.organization_id = $1 AND p.month = $2"
    )))
    .bind(organization.as_uuid())
    .bind(month)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(Period::untouched(month));
    };
    let mut period = period_row(&row)?;
    period.events = sqlx::query(
        "SELECT e.action, u.display_name, e.at, e.comment
         FROM finance_period_events e JOIN users u ON u.id = e.by_user
         WHERE e.organization_id = $1 AND e.month = $2 ORDER BY e.at, e.id",
    )
    .bind(organization.as_uuid())
    .bind(month)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(PeriodEvent {
            action: r.try_get("action").map_err(db)?,
            by_name: r.try_get("display_name").map_err(db)?,
            at: r.try_get("at").map_err(db)?,
            comment: r.try_get("comment").map_err(db)?,
        })
    })
    .collect::<AppResult<_>>()?;
    Ok(period)
}

async fn figures_in(
    conn: &mut PgConnection,
    organization: OrganizationId,
    month: Date,
) -> AppResult<MonthFigures> {
    let r = sqlx::query(
        "WITH m AS (SELECT $2::date AS start, ($2::date + interval '1 month')::date AS stop),
         -- The month's deliveries still to invoice: not on an issued invoice and not billed by
         -- the old system (dated on or before a recorded balance); `due` unless timing is
         -- per_order_complete and the order still has something to deliver.
         x AS (SELECT finance_invoice_timing($1) = 'per_delivery' OR sales_order_complete(d.order_id)
                        AS due
               FROM sales_deliveries d JOIN sales_orders o ON o.id = d.order_id, m
               WHERE d.organization_id = $1 AND d.delivered_on >= m.start
                 AND d.delivered_on < m.stop
                 AND NOT EXISTS (SELECT 1 FROM sales_invoice_lines il
                                 JOIN sales_invoices i ON i.id = il.invoice_id
                                 WHERE il.delivery_id = d.id AND il.released_at IS NULL
                                   AND i.status = 'issued')
                 AND NOT sales_delivery_billed_before($1, o.customer_id, d.delivered_on))
         SELECT
           (SELECT count(*) FROM finance_entries e, m
             WHERE e.organization_id = $1 AND e.entry_date >= m.start AND e.entry_date < m.stop)
             AS entries,
           (SELECT coalesce(sum(l.debit), 0)::text FROM finance_lines l
             JOIN finance_entries e ON e.id = l.entry_id, m
             WHERE e.organization_id = $1 AND e.entry_date >= m.start AND e.entry_date < m.stop)
             AS debits,
           (SELECT coalesce(sum(l.credit), 0)::text FROM finance_lines l
             JOIN finance_entries e ON e.id = l.entry_id, m
             WHERE e.organization_id = $1 AND e.entry_date >= m.start AND e.entry_date < m.stop)
             AS credits,
           (SELECT count(*) FROM statement_lines s, m
             WHERE s.organization_id = $1 AND s.status IN ('unmatched', 'suggested')
               AND s.line_date >= m.start AND s.line_date < m.stop) AS statement_lines_open,
           (SELECT count(*) FROM supplier_bills b, m
             WHERE b.organization_id = $1 AND b.status IN ('draft', 'awaiting_approval', 'approved')
               AND b.bill_date >= m.start AND b.bill_date < m.stop) AS bills_not_posted,
           (SELECT count(*) FROM payment_runs r, m
             WHERE r.organization_id = $1 AND r.status IN ('awaiting_approval', 'approved')
               AND r.pay_date >= m.start AND r.pay_date < m.stop) AS runs_not_paid,
           (SELECT count(*) FROM manual_adjustments a, m
             WHERE a.organization_id = $1 AND a.status IN ('awaiting_approval', 'approved')
               AND a.entry_date >= m.start AND a.entry_date < m.stop) AS adjustments_not_posted,
           (SELECT count(*) FROM transfers t
             WHERE t.organization_id = $1 AND t.status = 'dispatched') AS transfers_in_transit,
           (SELECT count(*) FILTER (WHERE x.due) FROM x) AS deliveries_not_invoiced,
           (SELECT count(*) FILTER (WHERE NOT x.due) FROM x) AS deliveries_waiting_for_order,
           (SELECT count(*) FROM credit_notes n, m
             WHERE n.organization_id = $1
               AND n.status IN ('draft', 'awaiting_approval', 'sent_back')
               AND (n.created_at AT TIME ZONE 'Africa/Nairobi')::date >= m.start
               AND (n.created_at AT TIME ZONE 'Africa/Nairobi')::date < m.stop)
             AS credit_notes_not_posted,
           (SELECT count(*) FROM write_offs w, m
             WHERE w.organization_id = $1 AND w.status = 'requested'
               AND (w.requested_at AT TIME ZONE 'Africa/Nairobi')::date < m.stop)
             AS write_offs_waiting,
           (SELECT count(*) FROM customer_refunds r, m
             WHERE r.organization_id = $1 AND r.status IN ('requested', 'prepared', 'approved')
               AND (r.requested_at AT TIME ZONE 'Africa/Nairobi')::date < m.stop)
             AS refunds_open,
           (SELECT count(*) FROM vat_relief_claims v, m
             WHERE v.organization_id = $1 AND v.status = 'requested'
               AND (v.requested_at AT TIME ZONE 'Africa/Nairobi')::date < m.stop)
             AS vat_relief_waiting,
           (SELECT count(*) FROM write_offs w, m
             WHERE w.organization_id = $1 AND w.status = 'posted'
               AND w.write_off_date >= m.start AND w.write_off_date < m.stop)
             AS written_off_count,
           (SELECT coalesce(sum(w.amount), 0)::text FROM write_offs w, m
             WHERE w.organization_id = $1 AND w.status = 'posted'
               AND w.write_off_date >= m.start AND w.write_off_date < m.stop)
             AS written_off,
           (SELECT count(*) FROM stock_counts c, m
             WHERE c.organization_id = $1 AND c.status = 'posted'
               AND (c.approved_at AT TIME ZONE 'Africa/Nairobi')::date >= m.start
               AND (c.approved_at AT TIME ZONE 'Africa/Nairobi')::date < m.stop)
             AS stock_counts_posted,
           (SELECT coalesce(sum(l.debit - l.credit), 0)::text FROM finance_lines l
             JOIN finance_entries e ON e.id = l.entry_id
             JOIN finance_accounts a ON a.id = l.account_id, m
             WHERE e.organization_id = $1 AND e.source_type = 'stock_count'
               AND a.code = '5150' AND e.entry_date >= m.start AND e.entry_date < m.stop)
             AS stock_count_differences,
           (SELECT count(*) FROM stock_counts c
             WHERE c.organization_id = $1 AND c.status IN ('counting', 'submitted'))
             AS stock_counts_open,
           (SELECT min(date_trunc('month', e.entry_date))::date FROM finance_entries e
             WHERE e.organization_id = $1 AND e.entry_date < $2
               AND NOT EXISTS (SELECT 1 FROM finance_periods p
                               WHERE p.organization_id = $1 AND p.status = 'closed'
                                 AND p.month = date_trunc('month', e.entry_date)::date))
             AS earlier_open,
           (SELECT max(p.month) FROM finance_periods p
             WHERE p.organization_id = $1 AND p.status = 'closed' AND p.month > $2)
             AS later_closed",
    )
    .bind(organization.as_uuid())
    .bind(month)
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let closing = super::daily_close::closing_figures_in(conn, organization, month).await?;
    Ok(MonthFigures {
        branch_days_open: closing.days_open,
        items_unexplained: closing.items_unexplained,
        statement_balances_open: closing.balances_open,
        refunds_open: r.try_get("refunds_open").map_err(db)?,
        entries: r.try_get("entries").map_err(db)?,
        debits: decimal_of(&r, "debits")?,
        credits: decimal_of(&r, "credits")?,
        statement_lines_open: r.try_get("statement_lines_open").map_err(db)?,
        bills_not_posted: r.try_get("bills_not_posted").map_err(db)?,
        runs_not_paid: r.try_get("runs_not_paid").map_err(db)?,
        adjustments_not_posted: r.try_get("adjustments_not_posted").map_err(db)?,
        transfers_in_transit: r.try_get("transfers_in_transit").map_err(db)?,
        deliveries_not_invoiced: r.try_get("deliveries_not_invoiced").map_err(db)?,
        credit_notes_not_posted: r.try_get("credit_notes_not_posted").map_err(db)?,
        write_offs_waiting: r.try_get("write_offs_waiting").map_err(db)?,
        vat_relief_waiting: r.try_get("vat_relief_waiting").map_err(db)?,
        written_off_count: r.try_get("written_off_count").map_err(db)?,
        written_off: decimal_of(&r, "written_off")?,
        stock_counts_posted: r.try_get("stock_counts_posted").map_err(db)?,
        stock_count_differences: decimal_of(&r, "stock_count_differences")?,
        stock_counts_open: r.try_get("stock_counts_open").map_err(db)?,
        deliveries_waiting_for_order: r.try_get("deliveries_waiting_for_order").map_err(db)?,
        earlier_open: r.try_get("earlier_open").map_err(db)?,
        later_closed: r.try_get("later_closed").map_err(db)?,
    })
}

// ---- manual adjustments ----

const ADJUSTMENT_SELECT: &str = "SELECT a.id, a.year, a.number, a.branch_id, b.name AS branch_name,
       a.entry_date, a.description, a.statement_line_id, sl.reference AS statement_reference,
       a.total::text AS total_text, a.status::text AS status_text, a.created_by,
       cu.display_name AS created_by_name, a.created_at, a.decided_by,
       du.display_name AS decided_by_name, a.decided_at, a.decision_comment,
       pu.display_name AS posted_by_name, a.posted_at, a.entry_id, e.year AS entry_year,
       e.number AS entry_number, a.version
     FROM manual_adjustments a
     JOIN branches b ON b.id = a.branch_id
     JOIN users cu ON cu.id = a.created_by
     LEFT JOIN users du ON du.id = a.decided_by
     LEFT JOIN users pu ON pu.id = a.posted_by
     LEFT JOIN finance_entries e ON e.id = a.entry_id
     LEFT JOIN statement_lines sl ON sl.id = a.statement_line_id";

fn adjustment_row(r: &PgRow) -> AppResult<Adjustment> {
    let year: i16 = r.try_get("year").map_err(db)?;
    let number: i64 = r.try_get("number").map_err(db)?;
    let status: String = r.try_get("status_text").map_err(db)?;
    let entry_year: Option<i16> = r.try_get("entry_year").map_err(db)?;
    let entry_number: Option<i64> = r.try_get("entry_number").map_err(db)?;
    Ok(Adjustment {
        id: ManualAdjustmentId::from_uuid(r.try_get("id").map_err(db)?),
        code: document_code("MA", i32::from(year), number),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        date: r.try_get("entry_date").map_err(db)?,
        description: r.try_get("description").map_err(db)?,
        statement_line_id: r
            .try_get::<Option<Uuid>, _>("statement_line_id")
            .map_err(db)?
            .map(StatementLineId::from_uuid),
        statement_reference: r.try_get("statement_reference").map_err(db)?,
        total: decimal_of(r, "total_text")?,
        status: AdjustmentStatus::parse(&status)
            .ok_or_else(|| AppError::internal("unknown adjustment status"))?,
        created_by: UserId::from_uuid(r.try_get("created_by").map_err(db)?),
        created_by_name: r.try_get("created_by_name").map_err(db)?,
        created_at: r.try_get("created_at").map_err(db)?,
        decided_by: r
            .try_get::<Option<Uuid>, _>("decided_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        decided_by_name: r.try_get("decided_by_name").map_err(db)?,
        decided_at: r.try_get("decided_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        posted_by_name: r.try_get("posted_by_name").map_err(db)?,
        posted_at: r.try_get("posted_at").map_err(db)?,
        entry_id: r
            .try_get::<Option<Uuid>, _>("entry_id")
            .map_err(db)?
            .map(FinanceEntryId::from_uuid),
        entry_code: entry_year
            .zip(entry_number)
            .map(|(y, n)| document_code("JE", i32::from(y), n)),
        lines: Vec::new(),
        version: r.try_get("version").map_err(db)?,
    })
}

async fn adjustment_in(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: ManualAdjustmentId,
) -> AppResult<Option<Adjustment>> {
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{ADJUSTMENT_SELECT} WHERE a.organization_id = $1 AND a.id = $2"
    )))
    .bind(organization.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let mut a = adjustment_row(&row)?;
    a.lines = sqlx::query(
        "SELECT l.account_id, ac.code AS account_code, ac.name AS account_name, l.customer_id,
                c.name AS customer_name, l.supplier_id, s.name AS supplier_name, l.description,
                l.side, l.amount::text AS amount_text
         FROM manual_adjustment_lines l
         JOIN finance_accounts ac ON ac.id = l.account_id
         LEFT JOIN customers c ON c.id = l.customer_id
         LEFT JOIN suppliers s ON s.id = l.supplier_id
         WHERE l.adjustment_id = $1 ORDER BY l.line_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        let side: String = r.try_get("side").map_err(db)?;
        Ok(AdjustmentLine {
            account_id: FinanceAccountId::from_uuid(r.try_get("account_id").map_err(db)?),
            account_code: r.try_get("account_code").map_err(db)?,
            account_name: r.try_get("account_name").map_err(db)?,
            customer_id: r
                .try_get::<Option<Uuid>, _>("customer_id")
                .map_err(db)?
                .map(CustomerId::from_uuid),
            customer_name: r.try_get("customer_name").map_err(db)?,
            supplier_id: r
                .try_get::<Option<Uuid>, _>("supplier_id")
                .map_err(db)?
                .map(SupplierId::from_uuid),
            supplier_name: r.try_get("supplier_name").map_err(db)?,
            description: r.try_get("description").map_err(db)?,
            side: if side == "debit" {
                Side::Debit
            } else {
                Side::Credit
            },
            amount: decimal_of(r, "amount_text")?,
        })
    })
    .collect::<AppResult<_>>()?;
    Ok(Some(a))
}

async fn adjustments_journal(
    conn: &mut PgConnection,
    organization: OrganizationId,
) -> AppResult<FinanceJournalId> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM finance_journals WHERE organization_id = $1 AND code = $2 AND active",
    )
    .bind(organization.as_uuid())
    .bind(ADJUSTMENTS_JOURNAL)
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .map(FinanceJournalId::from_uuid)
    .ok_or_else(|| AppError::Precondition {
        code: "ADJUSTMENT_JOURNAL",
        message: "the Adjustments journal (ADJ) is missing or inactive".into(),
    })
}

/// The adjustment as a ledger entry in the Adjustments journal.
fn draft_of(
    id: ManualAdjustmentId,
    journal: FinanceJournalId,
    branch: BranchId,
    date: Date,
    description: &str,
    approved_by: Option<UserId>,
    lines: Vec<LineDraft>,
) -> EntryDraft {
    EntryDraft {
        branch,
        journal,
        date,
        source: Source {
            kind: "manual_adjustment".into(),
            id: id.as_uuid(),
        },
        description: Some(description.to_owned()),
        approved_by,
        lines,
    }
}

fn line_drafts(lines: &[AdjustmentLine]) -> AppResult<Vec<LineDraft>> {
    lines
        .iter()
        .map(|l| {
            Ok(LineDraft {
                account: l.account_id,
                partner: match (l.customer_id, l.supplier_id) {
                    (Some(c), _) => Partner::Customer(c),
                    (None, Some(s)) => Partner::Supplier(s),
                    (None, None) => Partner::None,
                },
                description: l.description.clone(),
                tax_code: None,
                due_date: None,
                side: l.side,
                amount: Money::from_decimal("amount", l.amount).map_err(AppError::internal)?,
            })
        })
        .collect()
}

async fn audit_adjustment(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: ManualAdjustmentId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "manual_adjustment",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

fn adjustment_refused(e: sqlx::Error) -> AppError {
    refused(e, "branch, account, customer, supplier or statement line")
}

impl MonthEndStore for PgDirectory {
    async fn periods(
        &self,
        organization: OrganizationId,
        from: Date,
        to: Date,
    ) -> AppResult<Vec<Period>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{PERIOD_SELECT} WHERE p.organization_id = $1 AND p.month BETWEEN $2 AND $3
             ORDER BY p.month"
        )))
        .bind(organization.as_uuid())
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(period_row)
        .collect()
    }

    async fn period(&self, organization: OrganizationId, month: Date) -> AppResult<Period> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        period_in(&mut conn, organization, month).await
    }

    async fn first_entry_month(&self, organization: OrganizationId) -> AppResult<Option<Date>> {
        sqlx::query_scalar(
            "SELECT min(date_trunc('month', entry_date))::date FROM finance_entries
             WHERE organization_id = $1",
        )
        .bind(organization.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(db)
    }

    async fn figures(&self, organization: OrganizationId, month: Date) -> AppResult<MonthFigures> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        figures_in(&mut conn, organization, month).await
    }

    async fn step_period(
        &self,
        meta: &CommandMeta,
        month: Date,
        expected_version: i32,
        step: PeriodStep<'_>,
    ) -> AppResult<Period> {
        const SCOPE: &str = "finance.period.step";
        let org = meta.organization_id;
        let by = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(month) = claim::<Date>(&mut tx, meta, SCOPE).await? {
            tx.commit().await.map_err(db)?;
            return self.period(org, month).await;
        }
        // A month never touched gets its row now: callers saw it at version 0, so this step makes
        // it version 1.
        let inserted = sqlx::query(
            "INSERT INTO finance_periods (organization_id, month, status, changed_by)
             VALUES ($1, $2, 'open', $3) ON CONFLICT DO NOTHING",
        )
        .bind(org.as_uuid())
        .bind(month)
        .bind(by.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?
        .rows_affected()
            > 0;
        let row = sqlx::query(
            "SELECT status::text AS status_text, version FROM finance_periods
             WHERE organization_id = $1 AND month = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(month)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let current: i32 = if inserted {
            0
        } else {
            row.try_get("version").map_err(db)?
        };
        if current != expected_version {
            return Err(AppError::VersionConflict);
        }
        let status = status_of(&row.try_get::<String, _>("status_text").map_err(db)?)?;
        let figures = figures_in(&mut tx, org, month).await?;
        if let Some(refusal) = step_refusal(month, status, &step, &figures) {
            return Err(refusal);
        }
        let (to, action, comment) = match step {
            PeriodStep::RequestClose => (PeriodStatus::Closing, "close_requested", None),
            PeriodStep::Close => (PeriodStatus::Closed, "closed", None),
            PeriodStep::SendBack { comment } => (PeriodStatus::Open, "sent_back", Some(comment)),
            PeriodStep::Reopen { reason } => (PeriodStatus::Open, "reopened", Some(reason)),
        };
        let requesting = to == PeriodStatus::Closing;
        sqlx::query(
            "UPDATE finance_periods
             SET status = $3::finance_period_status,
                 requested_by = CASE WHEN $4 THEN $5::uuid END,
                 requested_at = CASE WHEN $4 THEN now() END,
                 changed_by = $5, changed_at = now(), reason = $6,
                 version = CASE WHEN $7 THEN 1 ELSE version + 1 END
             WHERE organization_id = $1 AND month = $2",
        )
        .bind(org.as_uuid())
        .bind(month)
        .bind(to.as_str())
        .bind(requesting)
        .bind(by.as_uuid())
        .bind(comment)
        .bind(inserted)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "INSERT INTO finance_period_events (id, organization_id, month, action, by_user, comment)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(PeriodEventId::new().as_uuid())
        .bind(org.as_uuid())
        .bind(month)
        .bind(action)
        .bind(by.as_uuid())
        .bind(comment)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: match action {
                    "close_requested" => "finance.period_close_requested",
                    "closed" => "finance.period_closed",
                    "sent_back" => "finance.period_sent_back",
                    _ => "finance.period_reopened",
                },
                object_type: "finance_period",
                object_id: None,
                reason: comment,
                changes: json!({"month": month.to_string(), "from": status.as_str(), "to": to.as_str()}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &month).await?;
        let period = period_in(&mut tx, org, month).await?;
        tx.commit().await.map_err(db)?;
        Ok(period)
    }

    async fn summary(
        &self,
        organization: OrganizationId,
        month: Date,
    ) -> AppResult<Vec<SummaryRow>> {
        sqlx::query(
            "SELECT j.id AS journal_id, j.code AS journal_code, j.name AS journal_name,
                    a.id AS account_id, a.code AS account_code, a.name AS account_name,
                    sum(l.debit)::text AS debit_text, sum(l.credit)::text AS credit_text,
                    count(DISTINCT e.id) AS entries
             FROM finance_lines l
             JOIN finance_entries e ON e.id = l.entry_id
             JOIN finance_journals j ON j.id = e.journal_id
             JOIN finance_accounts a ON a.id = l.account_id
             WHERE e.organization_id = $1
               AND e.entry_date >= $2 AND e.entry_date < ($2::date + interval '1 month')::date
             GROUP BY j.id, j.code, j.name, a.id, a.code, a.name
             ORDER BY j.code, a.code",
        )
        .bind(organization.as_uuid())
        .bind(month)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(SummaryRow {
                journal_id: FinanceJournalId::from_uuid(r.try_get("journal_id").map_err(db)?),
                journal_code: r.try_get("journal_code").map_err(db)?,
                journal_name: r.try_get("journal_name").map_err(db)?,
                account_id: FinanceAccountId::from_uuid(r.try_get("account_id").map_err(db)?),
                account_code: r.try_get("account_code").map_err(db)?,
                account_name: r.try_get("account_name").map_err(db)?,
                debit: decimal_of(r, "debit_text")?,
                credit: decimal_of(r, "credit_text")?,
                entries: r.try_get("entries").map_err(db)?,
            })
        })
        .collect()
    }

    async fn record_export(
        &self,
        meta: &CommandMeta,
        export: &NewExport,
    ) -> AppResult<FinanceExport> {
        let by = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        sqlx::query(
            "INSERT INTO finance_exports (id, organization_id, month, format, period_status, rows,
               debits, credits, file_sha256, exported_by)
             VALUES ($1, $2, $3, $4, $5::finance_period_status, $6, $7::numeric, $8::numeric, $9, $10)",
        )
        .bind(export.id.as_uuid())
        .bind(meta.organization_id.as_uuid())
        .bind(export.month)
        .bind(export.format)
        .bind(export.period_status.as_str())
        .bind(export.rows)
        .bind(export.debits.to_string())
        .bind(export.credits.to_string())
        .bind(&export.file_sha256)
        .bind(by.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "finance.journals_exported",
                object_type: "finance_export",
                object_id: Some(export.id.as_uuid()),
                reason: None,
                changes: json!({
                    "month": export.month.to_string(), "format": export.format,
                    "rows": export.rows, "file_sha256": export.file_sha256,
                }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        let all = self.exports(meta.organization_id, export.month).await?;
        all.into_iter()
            .find(|e| e.id == export.id)
            .ok_or_else(|| AppError::internal("export just kept is missing"))
    }

    async fn exports(
        &self,
        organization: OrganizationId,
        month: Date,
    ) -> AppResult<Vec<FinanceExport>> {
        sqlx::query(
            "SELECT x.id, x.month, x.format, x.period_status::text AS status_text, x.rows,
                    x.debits::text AS debits_text, x.credits::text AS credits_text,
                    u.display_name, x.exported_at
             FROM finance_exports x JOIN users u ON u.id = x.exported_by
             WHERE x.organization_id = $1 AND x.month = $2
             ORDER BY x.exported_at DESC, x.id DESC LIMIT 100",
        )
        .bind(organization.as_uuid())
        .bind(month)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(FinanceExport {
                id: FinanceExportId::from_uuid(r.try_get("id").map_err(db)?),
                month: r.try_get("month").map_err(db)?,
                format: r.try_get("format").map_err(db)?,
                period_status: status_of(&r.try_get::<String, _>("status_text").map_err(db)?)?,
                rows: r.try_get("rows").map_err(db)?,
                debits: decimal_of(r, "debits_text")?,
                credits: decimal_of(r, "credits_text")?,
                exported_by_name: r.try_get("display_name").map_err(db)?,
                exported_at: r.try_get("exported_at").map_err(db)?,
            })
        })
        .collect()
    }

    async fn create_adjustment(
        &self,
        meta: &CommandMeta,
        adjustment: &NewAdjustment,
    ) -> AppResult<Adjustment> {
        const SCOPE: &str = "finance.manual_adjustment.create";
        let org = meta.organization_id;
        let by = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<ManualAdjustmentId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let a = adjustment;
                let journal = adjustments_journal(&mut tx, org).await?;
                let year = a.date.year();
                sqlx::query(
                    "INSERT INTO manual_adjustments (id, organization_id, year, number, branch_id,
                       entry_date, description, statement_line_id, total, created_by)
                     VALUES ($1, $2, $3, next_finance_number($2, 'MA', $3::smallint), $4, $5, $6,
                       $7, $8::numeric, $9)",
                )
                .bind(a.id.as_uuid())
                .bind(org.as_uuid())
                .bind(i16::try_from(year).map_err(AppError::internal)?)
                .bind(a.branch.as_uuid())
                .bind(a.date)
                .bind(&a.description)
                .bind(a.statement_line.map(|s| s.as_uuid()))
                .bind(a.total.as_decimal().to_string())
                .bind(by.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(adjustment_refused)?;
                for (i, l) in a.lines.iter().enumerate() {
                    sqlx::query(
                        "INSERT INTO manual_adjustment_lines (adjustment_id, line_no, account_id,
                           customer_id, supplier_id, description, side, amount)
                         VALUES ($1, $2, $3, $4, $5, $6, $7, $8::numeric)",
                    )
                    .bind(a.id.as_uuid())
                    .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
                    .bind(l.account.as_uuid())
                    .bind(l.customer.map(|c| c.as_uuid()))
                    .bind(l.supplier.map(|s| s.as_uuid()))
                    .bind(l.description.as_deref())
                    .bind(l.side.as_str())
                    .bind(l.amount.as_decimal().to_string())
                    .execute(&mut *tx)
                    .await
                    .map_err(adjustment_refused)?;
                }
                // Trial posting: the ledger's own rules (accounts, partners, the month open)
                // run now, then nothing of it stays.
                let draft = draft_of(
                    a.id,
                    journal,
                    a.branch,
                    a.date,
                    &a.description,
                    None,
                    a.lines
                        .iter()
                        .map(|l| LineDraft {
                            account: l.account,
                            partner: match (l.customer, l.supplier) {
                                (Some(c), _) => Partner::Customer(c),
                                (None, Some(s)) => Partner::Supplier(s),
                                (None, None) => Partner::None,
                            },
                            description: l.description.clone(),
                            tax_code: None,
                            due_date: None,
                            side: l.side,
                            amount: l.amount,
                        })
                        .collect(),
                );
                {
                    let mut trial = sqlx::Acquire::begin(&mut *tx).await.map_err(db)?;
                    post_in(&mut trial, meta, &draft, None).await?;
                    sqlx::query("SET CONSTRAINTS finance_entries_rules IMMEDIATE")
                        .execute(&mut *trial)
                        .await
                        .map_err(|e| refused(e, "account, customer or supplier"))?;
                    trial.rollback().await.map_err(db)?;
                }
                sqlx::query("SET CONSTRAINTS finance_entries_rules DEFERRED")
                    .execute(&mut *tx)
                    .await
                    .map_err(db)?;
                audit_adjustment(
                    &mut tx,
                    meta,
                    "finance.manual_adjustment_sent",
                    a.id,
                    None,
                    json!({
                        "date": a.date.to_string(), "total": a.total.as_decimal().to_string(),
                        "lines": a.lines.len(), "statement_line_id": a.statement_line.map(|s| s.as_uuid()),
                    }),
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &a.id).await?;
                a.id
            }
        };
        let saved = adjustment_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("manual adjustment"))?;
        tx.commit().await.map_err(adjustment_refused)?;
        Ok(saved)
    }

    async fn get_adjustment(
        &self,
        organization: OrganizationId,
        id: ManualAdjustmentId,
    ) -> AppResult<Option<Adjustment>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        adjustment_in(&mut conn, organization, id).await
    }

    async fn list_adjustments(
        &self,
        organization: OrganizationId,
        status: Option<AdjustmentStatus>,
        page: Page,
    ) -> AppResult<Paged<Adjustment>> {
        let mut items = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{ADJUSTMENT_SELECT} WHERE a.organization_id = $1
               AND ($2::text IS NULL OR a.status::text = $2)
               AND ($3::uuid IS NULL OR a.id < $3)
             ORDER BY a.id DESC LIMIT $4"
        )))
        .bind(organization.as_uuid())
        .bind(status.map(AdjustmentStatus::as_str))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(adjustment_row)
        .collect::<AppResult<Vec<_>>>()?;
        let limit = usize::try_from(page.limit).map_err(AppError::internal)?;
        let next_cursor = if items.len() > limit {
            items.truncate(limit);
            items.last().map(|a| a.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn step_adjustment(
        &self,
        meta: &CommandMeta,
        id: ManualAdjustmentId,
        expected_version: i32,
        step: AdjustmentStep<'_>,
    ) -> AppResult<Adjustment> {
        const SCOPE: &str = "finance.manual_adjustment.step";
        let org = meta.organization_id;
        let by = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<ManualAdjustmentId>(&mut tx, meta, SCOPE).await? {
            let row = sqlx::query(
                "SELECT status::text AS status_text, version FROM manual_adjustments
                 WHERE organization_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
            .ok_or(AppError::NotFound("manual adjustment"))?;
            let version: i32 = row.try_get("version").map_err(db)?;
            if version != expected_version {
                return Err(AppError::VersionConflict);
            }
            let status =
                AdjustmentStatus::parse(&row.try_get::<String, _>("status_text").map_err(db)?)
                    .ok_or_else(|| AppError::internal("unknown adjustment status"))?;
            let wrong = |what: &str| {
                AppError::InvalidState(format!(
                    "this adjustment is {}: it can't be {what}",
                    status.as_str().replace('_', " ")
                ))
            };
            let (action, reason) = match step {
                AdjustmentStep::Approve { comment } => {
                    if status != AdjustmentStatus::AwaitingApproval {
                        return Err(wrong("approved"));
                    }
                    sqlx::query(
                        "UPDATE manual_adjustments SET status = 'approved', decided_by = $2,
                           decided_at = now(), decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(by.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(adjustment_refused)?;
                    ("finance.manual_adjustment_approved", comment)
                }
                AdjustmentStep::Reject { comment } => {
                    if status != AdjustmentStatus::AwaitingApproval {
                        return Err(wrong("sent back"));
                    }
                    sqlx::query(
                        "UPDATE manual_adjustments SET status = 'rejected', decided_by = $2,
                           decided_at = now(), decision_comment = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(by.as_uuid())
                    .bind(comment)
                    .execute(&mut *tx)
                    .await
                    .map_err(adjustment_refused)?;
                    ("finance.manual_adjustment_rejected", Some(comment))
                }
                AdjustmentStep::Cancel => {
                    if !matches!(
                        status,
                        AdjustmentStatus::AwaitingApproval | AdjustmentStatus::Approved
                    ) {
                        return Err(wrong("cancelled"));
                    }
                    sqlx::query(
                        "UPDATE manual_adjustments SET status = 'cancelled', decided_by = NULL,
                           decided_at = NULL, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(adjustment_refused)?;
                    ("finance.manual_adjustment_cancelled", None)
                }
                AdjustmentStep::Post => {
                    if status != AdjustmentStatus::Approved {
                        return Err(wrong("posted"));
                    }
                    let a = adjustment_in(&mut tx, org, id)
                        .await?
                        .ok_or(AppError::NotFound("manual adjustment"))?;
                    let journal = adjustments_journal(&mut tx, org).await?;
                    let draft = draft_of(
                        id,
                        journal,
                        a.branch_id,
                        a.date,
                        &format!("{}: {}", a.code, a.description),
                        a.decided_by,
                        line_drafts(&a.lines)?,
                    );
                    let entry = post_in(&mut tx, meta, &draft, None).await?;
                    sqlx::query(
                        "UPDATE manual_adjustments SET status = 'posted', posted_by = $2,
                           posted_at = now(), entry_id = $3, version = version + 1
                         WHERE id = $1",
                    )
                    .bind(id.as_uuid())
                    .bind(by.as_uuid())
                    .bind(entry.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(adjustment_refused)?;
                    ("finance.manual_adjustment_posted", None)
                }
            };
            audit_adjustment(
                &mut tx,
                meta,
                action,
                id,
                reason,
                json!({"from": status.as_str()}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = adjustment_in(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("manual adjustment"))?;
        tx.commit()
            .await
            .map_err(|e| refused(e, "account, customer or supplier"))?;
        Ok(saved)
    }
}
