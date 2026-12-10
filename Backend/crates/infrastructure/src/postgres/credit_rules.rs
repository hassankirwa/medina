//! Credit rules store (plan `finance` phase 8.3): the facts the rules read (finance reads
//! customers, never writes them: BD-56), their state per customer and the durable job.

use std::collections::{BTreeMap, BTreeSet};

use medina_application::AppResult;
use medina_application::credit_rules::{CREDIT_RULES_JOB, today_in_nairobi};
use medina_application::customers::CREDIT_RULES_ACTOR;
use medina_application::ports::credit_rules::{
    CreditRulesStore, CustomerFacts, RuleState, RulesRun,
};
use medina_domain::finance::credit_control::{BouncedCheque, BrokenPromise, Facts, OpenInvoice};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::AuditEventId;
use medina_domain::shared::ids::{CustomerId, OrganizationId};
use serde_json::json;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::credit::FIGURES_JOINS;
use super::finance::parse_money;
use super::jobs::{NewJob, PgJobQueue};
use super::support::db;

/// Queues a run of the rules for one customer, in the caller's transaction (a payment, a
/// reversal, a credit note, a write-off), once per event.
pub(crate) async fn enqueue_customer_rules(
    conn: &mut PgConnection,
    organization: OrganizationId,
    customer: CustomerId,
    event: &str,
    event_id: Uuid,
) -> AppResult<()> {
    let run = RulesRun {
        organization,
        as_of: today_in_nairobi(),
        customer: Some(customer),
        run_after: None,
        dedupe_key: format!("credit_rules:{organization}:{customer}:{event}:{event_id}"),
    };
    enqueue(conn, &run).await
}

async fn enqueue(conn: &mut PgConnection, run: &RulesRun) -> AppResult<()> {
    PgJobQueue::enqueue(
        &mut *conn,
        &NewJob {
            dedupe_key: Some(run.dedupe_key.clone()),
            run_after: run.run_after,
            ..NewJob::new(CREDIT_RULES_JOB, run.payload())
        },
    )
    .await
    .map_err(db)?;
    Ok(())
}

fn decimal(text: &str) -> AppResult<Decimal> {
    text.parse()
        .map_err(|e| medina_application::AppError::internal(format!("stored decimal: {e}")))
}

impl CreditRulesStore for PgDirectory {
    async fn organizations(&self) -> AppResult<Vec<OrganizationId>> {
        let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM organizations ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .map_err(db)?;
        Ok(ids.into_iter().map(OrganizationId::from_uuid).collect())
    }

    async fn customer_facts(
        &self,
        organization: OrganizationId,
        as_of: Date,
        customer: Option<CustomerId>,
    ) -> AppResult<Vec<CustomerFacts>> {
        let org = organization.as_uuid();
        let only = customer.map(|c| c.as_uuid());
        // Customers that are not blocked: status, limit, credit used (the balance in force plus
        // open orders, as the credit figures), the latest status change and the rules' state.
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT c.id, c.status::text AS status, c.status_source::text AS status_source,
                    c.credit_limit::text AS credit_limit,
                    (COALESCE(lb.balance, 0) + customer_open_orders(c.organization_id, c.id))::text
                        AS used,
                    (lc.source = 'person' AND lc.from_source = 'credit_rule'
                     AND lc.from_status = 'on_hold' AND lc.to_status = 'active') AS person_release,
                    (lc.changed_at AT TIME ZONE 'Africa/Nairobi')::date AS changed_on,
                    lc.id AS last_change,
                    COALESCE(st.hold_keys, '{{}}') AS hold_keys
             FROM customers c
             {FIGURES_JOINS}
             LEFT JOIN LATERAL (
                 SELECT h.id, h.source, h.from_source, h.from_status, h.to_status, h.changed_at
                 FROM customer_status_changes h
                 WHERE h.organization_id = c.organization_id AND h.customer_id = c.id
                 ORDER BY h.changed_at DESC, h.id DESC LIMIT 1) lc ON true
             LEFT JOIN credit_rule_states st
               ON st.organization_id = c.organization_id AND st.customer_id = c.id
             WHERE c.organization_id = $1 AND c.status <> 'blocked'
               AND ($2::uuid IS NULL OR c.id = $2)
             ORDER BY c.id"
        )))
        .bind(org)
        .bind(only)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        // Open receivable debits with what is still due, and their document.
        let mut invoices: BTreeMap<Uuid, Vec<OpenInvoice>> = BTreeMap::new();
        for r in sqlx::query(
            "SELECT oi.customer_id, oi.line_id, COALESCE(oi.due_date, oi.entry_date) AS due,
                    oi.balance_due::text AS due_text,
                    COALESCE('INV-' || si.year || '-' || lpad(si.number::text, 5, '0'),
                             oinv.invoice_number,
                             'JE-' || e.year || '-' || lpad(e.number::text, 5, '0')) AS document
             FROM finance_open_items oi
             JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
             JOIN finance_lines l ON l.id = oi.line_id
             JOIN finance_entries e ON e.id = l.entry_id
             LEFT JOIN sales_invoices si
               ON e.source_type = 'sales_invoice' AND si.id = e.source_id
             LEFT JOIN opening_invoices oinv
               ON e.source_type = 'opening_invoice' AND oinv.id = e.source_id
             WHERE oi.organization_id = $1 AND oi.side = 'debit' AND oi.balance_due > 0
               AND ($2::uuid IS NULL OR oi.customer_id = $2)
             ORDER BY oi.customer_id, due, oi.line_id",
        )
        .bind(org)
        .bind(only)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        {
            invoices
                .entry(r.try_get("customer_id").map_err(db)?)
                .or_default()
                .push(OpenInvoice {
                    id: r.try_get("line_id").map_err(db)?,
                    document: r.try_get("document").map_err(db)?,
                    due_date: r.try_get("due").map_err(db)?,
                    balance_due: parse_money(&r.try_get::<String, _>("due_text").map_err(db)?)?,
                });
        }
        // Cheques reversed as bounced in the last year (not a payment reversed as entered in
        // error); the rule's window is in the setting.
        let mut bounced: BTreeMap<Uuid, Vec<BouncedCheque>> = BTreeMap::new();
        for r in sqlx::query(
            "SELECT customer_id, id, year, number, amount::text AS amount_text,
                    (reversed_at AT TIME ZONE 'Africa/Nairobi')::date AS bounced_on
             FROM customer_payments
             WHERE organization_id = $1 AND reversal_kind = 'bounced'
               AND (reversed_at AT TIME ZONE 'Africa/Nairobi')::date BETWEEN $3::date - 366 AND $3
               AND ($2::uuid IS NULL OR customer_id = $2)
             ORDER BY customer_id, reversed_at, id",
        )
        .bind(org)
        .bind(only)
        .bind(as_of)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        {
            let year: i16 = r.try_get("year").map_err(db)?;
            let number: i64 = r.try_get("number").map_err(db)?;
            bounced
                .entry(r.try_get("customer_id").map_err(db)?)
                .or_default()
                .push(BouncedCheque {
                    id: r.try_get("id").map_err(db)?,
                    document: medina_domain::finance::entry::document_code(
                        "RCP",
                        i32::from(year),
                        number,
                    ),
                    bounced_on: r.try_get("bounced_on").map_err(db)?,
                    amount: parse_money(&r.try_get::<String, _>("amount_text").map_err(db)?)?,
                });
        }
        // Current promises stamped broken while the customer still has something overdue.
        let mut promises: BTreeMap<Uuid, Vec<BrokenPromise>> = BTreeMap::new();
        for r in sqlx::query(
            "SELECT p.customer_id, p.id, p.due_on, p.amount::text AS amount_text
             FROM payment_promises p
             WHERE p.organization_id = $1 AND p.replaced_by IS NULL AND p.broken_at IS NOT NULL
               AND ($2::uuid IS NULL OR p.customer_id = $2)
               AND EXISTS (
                   SELECT 1 FROM finance_open_items oi
                   JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
                   WHERE oi.organization_id = p.organization_id
                     AND oi.customer_id = p.customer_id AND oi.side = 'debit'
                     AND oi.balance_due > 0 AND COALESCE(oi.due_date, oi.entry_date) < $3)
             ORDER BY p.customer_id",
        )
        .bind(org)
        .bind(only)
        .bind(as_of)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        {
            promises
                .entry(r.try_get("customer_id").map_err(db)?)
                .or_default()
                .push(BrokenPromise {
                    id: r.try_get("id").map_err(db)?,
                    due_date: r.try_get("due_on").map_err(db)?,
                    amount: parse_money(&r.try_get::<String, _>("amount_text").map_err(db)?)?,
                });
        }
        rows.iter()
            .map(|r| {
                let id: Uuid = r.try_get("id").map_err(db)?;
                let parse = |c: &str| -> AppResult<String> { r.try_get(c).map_err(db) };
                let limit: Option<String> = r.try_get("credit_limit").map_err(db)?;
                let person_release: Option<bool> = r.try_get("person_release").map_err(db)?;
                let keys: Vec<String> = r.try_get("hold_keys").map_err(db)?;
                Ok(CustomerFacts {
                    facts: Facts {
                        customer: CustomerId::from_uuid(id),
                        open_invoices: invoices.remove(&id).unwrap_or_default(),
                        credit_limit: limit.as_deref().map(parse_money).transpose()?,
                        credit_used: decimal(&parse("used")?)?,
                        bounced_cheques: bounced.remove(&id).unwrap_or_default(),
                        broken_promises: promises.remove(&id).unwrap_or_default(),
                    },
                    status: parse("status")?
                        .parse()
                        .map_err(medina_application::AppError::internal)?,
                    source: parse("status_source")?
                        .parse()
                        .map_err(medina_application::AppError::internal)?,
                    person_released_on: if person_release == Some(true) {
                        r.try_get("changed_on").map_err(db)?
                    } else {
                        None
                    },
                    hold_keys: keys.into_iter().collect::<BTreeSet<_>>(),
                    last_change: r.try_get("last_change").map_err(db)?,
                })
            })
            .collect()
    }

    async fn mark_broken_promises(
        &self,
        organization: OrganizationId,
        as_of: Date,
        customer: Option<CustomerId>,
    ) -> AppResult<u64> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        // A concurrent run waits on the row and re-checks `broken_at`: stamped once.
        let rows = sqlx::query(
            "UPDATE payment_promises p SET broken_at = now()
             WHERE p.organization_id = $1 AND p.replaced_by IS NULL AND p.broken_at IS NULL
               AND p.due_on < $2 AND ($3::uuid IS NULL OR p.customer_id = $3)
               AND payment_promise_paid(p.organization_id, p.customer_id, p.created_at, p.due_on)
                   < p.amount
             RETURNING p.id, p.customer_id, p.amount::text AS amount, p.due_on,
                       payment_promise_paid(p.organization_id, p.customer_id, p.created_at,
                                            p.due_on)::text AS paid",
        )
        .bind(organization.as_uuid())
        .bind(as_of)
        .bind(customer.map(|c| c.as_uuid()))
        .fetch_all(&mut *tx)
        .await
        .map_err(db)?;
        for r in &rows {
            let id: Uuid = r.try_get("id").map_err(db)?;
            let due_on: Date = r.try_get("due_on").map_err(db)?;
            sqlx::query(
                "INSERT INTO audit_events (id, organization_id, actor_type, actor_label, action,
                     object_type, object_id, changes)
                 VALUES ($1, $2, 'service', $3, 'finance.promise.broken', 'payment_promise', $4,
                         $5)",
            )
            .bind(AuditEventId::new().as_uuid())
            .bind(organization.as_uuid())
            .bind(CREDIT_RULES_ACTOR)
            .bind(id)
            .bind(json!({
                "customer_id": r.try_get::<Uuid, _>("customer_id").map_err(db)?,
                "amount": r.try_get::<String, _>("amount").map_err(db)?,
                "due_on": due_on.to_string(),
                "paid": r.try_get::<String, _>("paid").map_err(db)?,
                "as_of": as_of.to_string(),
            }))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        }
        tx.commit().await.map_err(db)?;
        Ok(rows.len() as u64)
    }

    async fn save_rule_state(
        &self,
        organization: OrganizationId,
        state: &RuleState,
    ) -> AppResult<()> {
        let keys: Vec<&String> = state.hold_keys.iter().collect();
        // Rewritten only when something differs, so a rerun leaves the row as it was.
        sqlx::query(
            "INSERT INTO credit_rule_states AS s (organization_id, customer_id, as_of, exempt,
                 holds, warnings, waived, hold_keys)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (organization_id, customer_id) DO UPDATE
             SET as_of = EXCLUDED.as_of, evaluated_at = now(), exempt = EXCLUDED.exempt,
                 holds = EXCLUDED.holds, warnings = EXCLUDED.warnings,
                 waived = EXCLUDED.waived, hold_keys = EXCLUDED.hold_keys
             WHERE (s.as_of, s.exempt, s.holds, s.warnings, s.waived, s.hold_keys)
                   IS DISTINCT FROM (EXCLUDED.as_of, EXCLUDED.exempt, EXCLUDED.holds,
                                     EXCLUDED.warnings, EXCLUDED.waived, EXCLUDED.hold_keys)",
        )
        .bind(organization.as_uuid())
        .bind(state.customer.as_uuid())
        .bind(state.as_of)
        .bind(state.exempt)
        .bind(json!(state.holds))
        .bind(json!(state.warnings))
        .bind(json!(state.waived))
        .bind(&keys)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        Ok(())
    }

    async fn schedule_rules(&self, run: &RulesRun) -> AppResult<()> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        enqueue(&mut conn, run).await
    }
}
