//! The payment checker and confirmed money (migration `20261226000009_payment_checker`).

use medina_application::context::{Actor, CommandMeta};
use medina_application::payment_checker::not_found_outcome;
use medina_application::ports::payment_checker::{
    AccountKind, CheckResult, CheckerDevice, CodeCheck, CodeCheckOutcome, Confirmation, CreditLine,
    CustomerMoney, DeviceApproval, DeviceConfig, DeviceSession, DeviceStatus, HandCheck,
    MessageOutcome, MessagePattern, MessageResult, NewDevice, NewReceipt, NewUnread, PatternValues,
    PaymentCheckerStore, Receipt, ReceiptStatus, Sender, StoppedSeller, UnreadMessage,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::money::Money;
use medina_domain::finance::payment_checker::{MAX_WRONG_CODES, SILENT_MINUTES};
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, FinanceLineId, OrganizationId, PaymentCheckerDeviceId,
    PaymentMessagePatternId, PaymentReceiptId, UnreadPaymentMessageId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use super::PgDirectory;
use super::customer_payments::{CODE_SQL, record_in};
use super::finance::{parse_money, user};
use super::support::{
    AuditEntry, Claim, audit, audit_meta, check_version, claim, complete, constraint, db,
};

/// The day sellers' wrong codes are counted in.
const DAY_ZONE: &str = "Africa/Nairobi";
const WRONG: &str = "('not_seen', 'used', 'unreadable')";

fn money_of(r: &PgRow, column: &str) -> AppResult<Money> {
    parse_money(&r.try_get::<String, _>(column).map_err(db)?)
}

fn kind_of(r: &PgRow) -> AppResult<AccountKind> {
    let text: String = r.try_get("account_kind").map_err(db)?;
    AccountKind::parse(&text).ok_or_else(|| AppError::internal("unknown account kind"))
}

fn device_select() -> String {
    format!(
        "SELECT d.id, d.branch_id, b.name AS branch_name, d.label, d.status, d.opens_at,
                d.closes_at, d.proposed_by, pu.display_name AS proposed_by_name, d.proposed_at,
                au.display_name AS approved_by_name, d.approved_at, d.pairing_expires_at,
                d.paired_at, d.app_version, d.last_seen_at, d.cancelled_at, d.cancel_reason,
                d.version,
                (d.status = 'paired'
                 AND (now() AT TIME ZONE b.timezone)::time BETWEEN d.opens_at AND d.closes_at
                 AND (d.last_seen_at IS NULL
                      OR d.last_seen_at < now() - make_interval(mins => {SILENT_MINUTES})))
                    AS silent
         FROM payment_checker_devices d
         JOIN branches b ON b.id = d.branch_id
         JOIN users pu ON pu.id = d.proposed_by
         LEFT JOIN users au ON au.id = d.approved_by"
    )
}

fn device_row(r: &PgRow) -> AppResult<CheckerDevice> {
    let status: String = r.try_get("status").map_err(db)?;
    Ok(CheckerDevice {
        id: PaymentCheckerDeviceId::from_uuid(r.try_get("id").map_err(db)?),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        label: r.try_get("label").map_err(db)?,
        status: DeviceStatus::parse(&status)
            .ok_or_else(|| AppError::internal("unknown device status"))?,
        opens_at: r.try_get("opens_at").map_err(db)?,
        closes_at: r.try_get("closes_at").map_err(db)?,
        proposed_by: UserId::from_uuid(r.try_get("proposed_by").map_err(db)?),
        proposed_by_name: r.try_get("proposed_by_name").map_err(db)?,
        proposed_at: r.try_get("proposed_at").map_err(db)?,
        approved_by_name: r.try_get("approved_by_name").map_err(db)?,
        approved_at: r.try_get("approved_at").map_err(db)?,
        pairing_expires_at: r.try_get("pairing_expires_at").map_err(db)?,
        paired_at: r.try_get("paired_at").map_err(db)?,
        app_version: r.try_get("app_version").map_err(db)?,
        last_seen_at: r.try_get("last_seen_at").map_err(db)?,
        silent: r.try_get("silent").map_err(db)?,
        cancelled_at: r.try_get("cancelled_at").map_err(db)?,
        cancel_reason: r.try_get("cancel_reason").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn load_device(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PaymentCheckerDeviceId,
) -> AppResult<Option<CheckerDevice>> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "{} WHERE d.organization_id = $1 AND d.id = $2",
        device_select()
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)?
    .as_ref()
    .map(device_row)
    .transpose()
}

async fn must_device(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PaymentCheckerDeviceId,
) -> AppResult<CheckerDevice> {
    load_device(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("payment checker phone"))
}

/// Locks the phone's row: its status and version.
async fn lock_device(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: PaymentCheckerDeviceId,
) -> AppResult<(String, i32)> {
    sqlx::query_as(
        "SELECT status, version FROM payment_checker_devices
         WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("payment checker phone"))
}

async fn audit_device(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: PaymentCheckerDeviceId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "payment_checker_device",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

fn phone_actor(session: &DeviceSession) -> Actor {
    Actor::Service {
        label: format!(
            "payment checker {}: {}",
            session.device,
            session.label.chars().take(100).collect::<String>()
        ),
    }
}

fn session_row(r: &PgRow) -> AppResult<DeviceSession> {
    Ok(DeviceSession {
        organization: OrganizationId::from_uuid(r.try_get("organization_id").map_err(db)?),
        device: PaymentCheckerDeviceId::from_uuid(r.try_get("id").map_err(db)?),
        branch: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        label: r.try_get("label").map_err(db)?,
    })
}

fn pattern_row(r: &PgRow) -> AppResult<MessagePattern> {
    Ok(MessagePattern {
        id: PaymentMessagePatternId::from_uuid(r.try_get("id").map_err(db)?),
        name: r.try_get("name").map_err(db)?,
        sender: r.try_get("sender").map_err(db)?,
        account_kind: kind_of(r)?,
        pattern: r.try_get("pattern").map_err(db)?,
        date_order: r.try_get("date_order").map_err(db)?,
        active: r.try_get("active").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
        updated_at: r.try_get("updated_at").map_err(db)?,
    })
}

const PATTERN_SELECT: &str = "SELECT id, name, sender, account_kind, pattern, date_order, active,
        version, updated_at FROM payment_message_patterns";

async fn senders_in(conn: &mut PgConnection, org: OrganizationId) -> AppResult<Vec<Sender>> {
    sqlx::query_as::<_, (String, bool)>(
        "SELECT sender, active FROM payment_checker_senders
         WHERE organization_id = $1 ORDER BY sender",
    )
    .bind(org.as_uuid())
    .fetch_all(conn)
    .await
    .map_err(db)
    .map(|rows| {
        rows.into_iter()
            .map(|(sender, active)| Sender { sender, active })
            .collect()
    })
}

fn receipt_select() -> String {
    format!(
        "SELECT r.id, r.branch_id, b.name AS branch_name, r.account_kind, r.account_ref, r.source,
                r.code, r.amount::text AS amount_text, r.received_at,
                (r.received_at AT TIME ZONE b.timezone)::date AS received_on, r.payer_name,
                r.status, r.customer_id, c.name AS customer_name, r.payment_id,
                CASE WHEN p.id IS NULL THEN NULL ELSE {CODE_SQL} END AS payment_code,
                u.display_name AS confirmed_by_name, r.confirmed_at
         FROM payment_receipts r
         JOIN branches b ON b.id = r.branch_id
         LEFT JOIN customers c ON c.id = r.customer_id
         LEFT JOIN customer_payments p ON p.id = r.payment_id
         LEFT JOIN users u ON u.id = r.confirmed_by"
    )
}

fn receipt_row(r: &PgRow) -> AppResult<Receipt> {
    let status: String = r.try_get("status").map_err(db)?;
    Ok(Receipt {
        id: PaymentReceiptId::from_uuid(r.try_get("id").map_err(db)?),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        account_kind: kind_of(r)?,
        account_ref: r.try_get("account_ref").map_err(db)?,
        source: r.try_get("source").map_err(db)?,
        code: r.try_get("code").map_err(db)?,
        amount: money_of(r, "amount_text")?,
        received_at: r.try_get("received_at").map_err(db)?,
        received_on: r.try_get("received_on").map_err(db)?,
        payer_name: r.try_get("payer_name").map_err(db)?,
        status: if status == "confirmed" {
            ReceiptStatus::Confirmed
        } else {
            ReceiptStatus::Waiting
        },
        customer_id: r
            .try_get::<Option<Uuid>, _>("customer_id")
            .map_err(db)?
            .map(CustomerId::from_uuid),
        customer_name: r.try_get("customer_name").map_err(db)?,
        payment_id: r
            .try_get::<Option<Uuid>, _>("payment_id")
            .map_err(db)?
            .map(CustomerPaymentId::from_uuid),
        payment_code: r.try_get("payment_code").map_err(db)?,
        confirmed_by_name: r.try_get("confirmed_by_name").map_err(db)?,
        confirmed_at: r.try_get("confirmed_at").map_err(db)?,
    })
}

fn unread_select() -> &'static str {
    "SELECT m.id, m.branch_id, b.name AS branch_name, d.label AS device_label, m.sender, m.text,
            m.received_at, u.display_name AS resolved_by_name, m.resolved_at, m.resolve_note
     FROM payment_unread_messages m
     JOIN branches b ON b.id = m.branch_id
     JOIN payment_checker_devices d ON d.id = m.device_id
     LEFT JOIN users u ON u.id = m.resolved_by"
}

fn unread_row(r: &PgRow) -> AppResult<UnreadMessage> {
    Ok(UnreadMessage {
        id: UnreadPaymentMessageId::from_uuid(r.try_get("id").map_err(db)?),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        device_label: r.try_get("device_label").map_err(db)?,
        sender: r.try_get("sender").map_err(db)?,
        text: r.try_get("text").map_err(db)?,
        received_at: r.try_get("received_at").map_err(db)?,
        resolved_by_name: r.try_get("resolved_by_name").map_err(db)?,
        resolved_at: r.try_get("resolved_at").map_err(db)?,
        resolve_note: r.try_get("resolve_note").map_err(db)?,
    })
}

/// Today's attempts made after the seller's last confirmed code or cleared stop: wrong codes
/// are counted from there.
fn wrong_since_sql() -> String {
    format!(
        "a.created_at >= date_trunc('day', now() AT TIME ZONE '{DAY_ZONE}') AT TIME ZONE '{DAY_ZONE}'
         AND a.seq > COALESCE((SELECT max(x.seq) FROM payment_code_attempts x
                               WHERE x.organization_id = a.organization_id
                                 AND x.user_id = a.user_id
                                 AND x.outcome IN ('confirmed', 'cleared')), 0)"
    )
}

async fn wrong_in(conn: &mut PgConnection, org: OrganizationId, user: UserId) -> AppResult<i64> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM payment_code_attempts a
         WHERE a.organization_id = $1 AND a.user_id = $2 AND a.outcome IN {WRONG}
           AND {}",
        wrong_since_sql()
    )))
    .bind(org.as_uuid())
    .bind(user.as_uuid())
    .fetch_one(conn)
    .await
    .map_err(db)
}

pub(crate) async fn attempt(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    branch: BranchId,
    code: Option<&str>,
    outcome: &str,
) -> AppResult<()> {
    let user = user(meta)?;
    sqlx::query(
        "INSERT INTO payment_code_attempts (id, organization_id, branch_id, user_id, code_tried,
             outcome)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(meta.organization_id.as_uuid())
    .bind(branch.as_uuid())
    .bind(user.as_uuid())
    .bind(code.map(|c| c.chars().take(20).collect::<String>()))
    .bind(outcome)
    .execute(conn)
    .await
    .map_err(db)?;
    Ok(())
}

const CONFIRMATION_SQL: &str = "CASE
        WHEN p.id IS NULL THEN 'credit'
        WHEN p.method = 'cash' THEN 'cash'
        WHEN p.method = 'cheque' THEN
            CASE WHEN p.cleared_on IS NOT NULL THEN 'cheque_cleared' ELSE 'waiting' END
        WHEN EXISTS (SELECT 1 FROM payment_receipts r
                     WHERE r.organization_id = p.organization_id AND r.payment_id = p.id)
            THEN 'receipt'
        WHEN EXISTS (SELECT 1 FROM statement_line_payments s
                     WHERE s.organization_id = p.organization_id AND s.payment_id = p.id
                       AND s.undone_at IS NULL)
            THEN 'statement'
        WHEN hc.payment_id IS NOT NULL THEN 'hand_checked'
        ELSE 'waiting' END";

fn confirmation_of(text: &str) -> AppResult<Confirmation> {
    Ok(match text {
        "credit" => Confirmation::Credit,
        "cash" => Confirmation::Cash,
        "cheque_cleared" => Confirmation::ChequeCleared,
        "receipt" => Confirmation::Receipt,
        "statement" => Confirmation::Statement,
        "hand_checked" => Confirmation::HandChecked,
        "waiting" => Confirmation::Waiting,
        _ => return Err(AppError::internal("unknown confirmation")),
    })
}

pub(crate) async fn money_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    customer: CustomerId,
) -> AppResult<CustomerMoney> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT oi.line_id, oi.entry_date, oi.balance_due::text AS open_text,
                customer_balance_held_on(oi.line_id)::text AS held_text,
                customer_refunding_on(oi.line_id)::text AS refunding_text, p.id AS payment_id,
                p.method::text AS method, COALESCE(p.branch_id, e.branch_id) AS branch_id,
                b.name AS branch_name, p.recorded_by,
                CASE WHEN p.id IS NOT NULL THEN {CODE_SQL}
                     ELSE 'JE-' || e.year || '-' || CASE WHEN e.number < 100000
                          THEN lpad(e.number::text, 5, '0') ELSE e.number::text END
                END AS document,
                {CONFIRMATION_SQL} AS confirmation,
                hu.display_name AS checked_by_name
         FROM finance_open_items oi
         JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
         JOIN finance_lines l ON l.id = oi.line_id
         JOIN finance_entries e ON e.id = l.entry_id
         LEFT JOIN customer_payments p
           ON e.source_type = 'customer_payment' AND p.id = e.source_id
         LEFT JOIN branches b ON b.id = COALESCE(p.branch_id, e.branch_id)
         LEFT JOIN customer_payment_checks hc
           ON hc.organization_id = p.organization_id AND hc.payment_id = p.id
         LEFT JOIN users hu ON hu.id = hc.checked_by
         WHERE oi.organization_id = $1 AND oi.customer_id = $2 AND oi.side = 'credit'
           AND oi.balance_due > 0
         ORDER BY oi.entry_date, e.year, e.number"
    )))
    .bind(org.as_uuid())
    .bind(customer.as_uuid())
    .fetch_all(conn)
    .await
    .map_err(db)?;
    let mut available = Money::ZERO;
    let mut held_total = Money::ZERO;
    let mut waiting = Money::ZERO;
    let mut credits = Vec::new();
    let overflow = || AppError::internal("customer money overflow");
    for r in &rows {
        let open = money_of(r, "open_text")?;
        let held = money_of(r, "held_text")?;
        let free = open.checked_sub(held).ok_or_else(overflow)?;
        let confirmation = confirmation_of(&r.try_get::<String, _>("confirmation").map_err(db)?)?;
        let total = if confirmation == Confirmation::Waiting {
            &mut waiting
        } else {
            &mut available
        };
        *total = total.checked_add(free).ok_or_else(overflow)?;
        held_total = held_total.checked_add(held).ok_or_else(overflow)?;
        credits.push(CreditLine {
            line_id: FinanceLineId::from_uuid(r.try_get("line_id").map_err(db)?),
            payment_id: r
                .try_get::<Option<Uuid>, _>("payment_id")
                .map_err(db)?
                .map(CustomerPaymentId::from_uuid),
            document: r.try_get("document").map_err(db)?,
            date: r.try_get("entry_date").map_err(db)?,
            method: r.try_get("method").map_err(db)?,
            branch_id: r
                .try_get::<Option<Uuid>, _>("branch_id")
                .map_err(db)?
                .map(BranchId::from_uuid),
            branch_name: r.try_get("branch_name").map_err(db)?,
            recorded_by: r
                .try_get::<Option<Uuid>, _>("recorded_by")
                .map_err(db)?
                .map(UserId::from_uuid),
            open,
            held,
            refunding: money_of(r, "refunding_text")?,
            confirmation,
            checked_by_name: r.try_get("checked_by_name").map_err(db)?,
        });
    }
    Ok(CustomerMoney {
        customer_id: customer,
        available,
        held: held_total,
        waiting,
        credits,
    })
}

impl PaymentCheckerStore for PgDirectory {
    async fn list_devices(
        &self,
        org: OrganizationId,
        branch: Option<BranchId>,
    ) -> AppResult<Vec<CheckerDevice>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} WHERE d.organization_id = $1 AND ($2::uuid IS NULL OR d.branch_id = $2)
             ORDER BY d.status = 'cancelled', b.name, d.proposed_at DESC",
            device_select()
        )))
        .bind(org.as_uuid())
        .bind(branch.map(|b| b.as_uuid()))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(device_row)
        .collect()
    }

    async fn get_device(
        &self,
        org: OrganizationId,
        id: PaymentCheckerDeviceId,
    ) -> AppResult<Option<CheckerDevice>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_device(&mut conn, org, id).await
    }

    async fn propose_device(
        &self,
        meta: &CommandMeta,
        device: &NewDevice,
    ) -> AppResult<CheckerDevice> {
        const SCOPE: &str = "payments.checker_device.propose";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<PaymentCheckerDeviceId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let by = user(meta)?;
                sqlx::query(
                    "INSERT INTO payment_checker_devices (id, organization_id, branch_id, label,
                         status, opens_at, closes_at, proposed_by)
                     VALUES ($1, $2, $3, $4, 'proposed', $5, $6, $7)",
                )
                .bind(device.id.as_uuid())
                .bind(org.as_uuid())
                .bind(device.branch.as_uuid())
                .bind(&device.label)
                .bind(device.opens_at)
                .bind(device.closes_at)
                .bind(by.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(db)?;
                audit_device(
                    &mut tx,
                    meta,
                    "payments.checker_device.propose",
                    device.id,
                    None,
                    json!({"branch_id": device.branch, "label": device.label,
                           "opens_at": device.opens_at.to_string(),
                           "closes_at": device.closes_at.to_string()}),
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &device.id).await?;
                device.id
            }
        };
        let out = must_device(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn approve_device(
        &self,
        meta: &CommandMeta,
        id: PaymentCheckerDeviceId,
        expected_version: i32,
        code: &str,
        code_hash: &str,
        expires: OffsetDateTime,
    ) -> AppResult<DeviceApproval> {
        const SCOPE: &str = "payments.checker_device.approve";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        // The code is kept with the idempotency record only, so a retried approval shows it
        // again; the phone's row keeps its hash.
        let code = match claim::<String>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(code) => code,
            Claim::Fresh => {
                let by = user(meta)?;
                let (status, version) = lock_device(&mut tx, org, id).await?;
                check_version(version, expected_version)?;
                if status != "proposed" {
                    return Err(AppError::InvalidState(format!(
                        "the phone is {status}: only a proposed phone is approved"
                    )));
                }
                sqlx::query(
                    "UPDATE payment_checker_devices
                     SET status = 'approved', approved_by = $3, approved_at = now(),
                         pairing_code_hash = $4, pairing_expires_at = $5, version = version + 1
                     WHERE organization_id = $1 AND id = $2",
                )
                .bind(org.as_uuid())
                .bind(id.as_uuid())
                .bind(by.as_uuid())
                .bind(code_hash)
                .bind(expires)
                .execute(&mut *tx)
                .await
                .map_err(|e| match constraint(&e) {
                    Some((_, c)) if c == "payment_checker_devices_four_eyes" => {
                        AppError::Precondition {
                            code: "SELF_APPROVAL",
                            message: "someone other than who proposed the phone approves it".into(),
                        }
                    }
                    _ => db(e),
                })?;
                audit_device(
                    &mut tx,
                    meta,
                    "payments.checker_device.approve",
                    id,
                    None,
                    json!({"pairing_expires_at": expires.to_string()}),
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &code).await?;
                code.to_owned()
            }
        };
        let device = must_device(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(DeviceApproval {
            device,
            pairing_code: code,
        })
    }

    async fn cancel_device(
        &self,
        meta: &CommandMeta,
        id: PaymentCheckerDeviceId,
        expected_version: i32,
        reason: &str,
    ) -> AppResult<CheckerDevice> {
        const SCOPE: &str = "payments.checker_device.cancel";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<bool>(&mut tx, meta, SCOPE).await? {
            let by = user(meta)?;
            let (status, version) = lock_device(&mut tx, org, id).await?;
            check_version(version, expected_version)?;
            if status == "cancelled" {
                return Err(AppError::InvalidState(
                    "the phone is already cancelled".into(),
                ));
            }
            sqlx::query(
                "UPDATE payment_checker_devices
                 SET status = 'cancelled', cancelled_by = $3, cancelled_at = now(),
                     cancel_reason = $4, pairing_code_hash = NULL, pairing_expires_at = NULL,
                     token_hash = NULL, version = version + 1
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(by.as_uuid())
            .bind(reason)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_device(
                &mut tx,
                meta,
                "payments.checker_device.cancel",
                id,
                Some(reason),
                json!({"was": status}),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &true).await?;
        }
        let device = must_device(&mut tx, org, id).await?;
        tx.commit().await.map_err(db)?;
        Ok(device)
    }

    async fn pair_device(
        &self,
        code_hash: &str,
        token_hash: &str,
        app_version: Option<&str>,
    ) -> AppResult<Option<DeviceSession>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(
            "UPDATE payment_checker_devices
             SET status = 'paired', token_hash = $2, paired_at = now(), last_seen_at = now(),
                 pairing_code_hash = NULL, pairing_expires_at = NULL, app_version = $3,
                 version = version + 1
             WHERE id = (SELECT id FROM payment_checker_devices
                         WHERE pairing_code_hash = $1 AND status = 'approved'
                           AND pairing_expires_at > now()
                         LIMIT 1 FOR UPDATE)
             RETURNING id, organization_id, branch_id, label",
        )
        .bind(code_hash)
        .bind(token_hash)
        .bind(app_version)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let session = session_row(&row)?;
        audit(
            &mut tx,
            session.organization,
            &phone_actor(&session),
            None,
            AuditEntry {
                action: "payments.checker_device.pair",
                object_type: "payment_checker_device",
                object_id: Some(session.device.as_uuid()),
                reason: None,
                changes: json!({"app_version": app_version}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(Some(session))
    }

    async fn device_by_token(
        &self,
        token_hash: &str,
        app_version: Option<&str>,
    ) -> AppResult<Option<DeviceSession>> {
        sqlx::query(
            "UPDATE payment_checker_devices
             SET last_seen_at = now(), app_version = COALESCE($2, app_version)
             WHERE token_hash = $1 AND status = 'paired'
             RETURNING id, organization_id, branch_id, label",
        )
        .bind(token_hash)
        .bind(app_version)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .as_ref()
        .map(session_row)
        .transpose()
    }

    async fn device_config(&self, session: &DeviceSession) -> AppResult<DeviceConfig> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let org = session.organization;
        let branch_name: String =
            sqlx::query_scalar("SELECT name FROM branches WHERE organization_id = $1 AND id = $2")
                .bind(org.as_uuid())
                .bind(session.branch.as_uuid())
                .fetch_one(&mut *conn)
                .await
                .map_err(db)?;
        let senders = senders_in(&mut conn, org)
            .await?
            .into_iter()
            .filter(|s| s.active)
            .map(|s| s.sender)
            .collect();
        let patterns = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{PATTERN_SELECT} WHERE organization_id = $1 AND active ORDER BY name"
        )))
        .bind(org.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(pattern_row)
        .collect::<AppResult<Vec<_>>>()?;
        Ok(DeviceConfig {
            device_id: session.device,
            branch_id: session.branch,
            branch_name,
            senders,
            patterns,
        })
    }

    async fn list_senders(&self, org: OrganizationId) -> AppResult<Vec<Sender>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        senders_in(&mut conn, org).await
    }

    async fn write_sender(
        &self,
        meta: &CommandMeta,
        sender: &str,
        active: bool,
    ) -> AppResult<Vec<Sender>> {
        const SCOPE: &str = "payments.checker_sender.write";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<bool>(&mut tx, meta, SCOPE).await? {
            let by = user(meta)?;
            sqlx::query(
                "INSERT INTO payment_checker_senders (organization_id, sender, active, added_by)
                 VALUES ($1, $2, $3, $4)
                 ON CONFLICT (organization_id, sender) DO UPDATE SET active = EXCLUDED.active",
            )
            .bind(org.as_uuid())
            .bind(sender)
            .bind(active)
            .bind(by.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_meta(
                &mut tx,
                meta,
                AuditEntry {
                    action: "payments.checker_sender.write",
                    object_type: "payment_checker_sender",
                    object_id: None,
                    reason: None,
                    changes: json!({"sender": sender, "active": active}),
                },
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &true).await?;
        }
        let out = senders_in(&mut tx, org).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn list_patterns(&self, org: OrganizationId) -> AppResult<Vec<MessagePattern>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{PATTERN_SELECT} WHERE organization_id = $1 ORDER BY active DESC, name"
        )))
        .bind(org.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(pattern_row)
        .collect()
    }

    async fn write_pattern(
        &self,
        meta: &CommandMeta,
        id: PaymentMessagePatternId,
        expected_version: Option<i32>,
        values: &PatternValues,
    ) -> AppResult<MessagePattern> {
        const SCOPE: &str = "payments.checker_pattern.write";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<PaymentMessagePatternId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let by = user(meta)?;
                let refused = |e: sqlx::Error| match constraint(&e) {
                    Some((_, c)) if c.contains("sender") => AppError::field(
                        "sender",
                        "is not one of the approved senders: add it first",
                    ),
                    _ => db(e),
                };
                match expected_version {
                    None => {
                        sqlx::query(
                            "INSERT INTO payment_message_patterns (id, organization_id, name,
                                 sender, account_kind, pattern, date_order, active, updated_by)
                             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
                        )
                        .bind(id.as_uuid())
                        .bind(org.as_uuid())
                        .bind(&values.name)
                        .bind(&values.sender)
                        .bind(values.account_kind.as_str())
                        .bind(&values.pattern)
                        .bind(&values.date_order)
                        .bind(values.active)
                        .bind(by.as_uuid())
                        .execute(&mut *tx)
                        .await
                        .map_err(refused)?;
                    }
                    Some(expected) => {
                        let version: i32 = sqlx::query_scalar(
                            "SELECT version FROM payment_message_patterns
                             WHERE organization_id = $1 AND id = $2 FOR UPDATE",
                        )
                        .bind(org.as_uuid())
                        .bind(id.as_uuid())
                        .fetch_optional(&mut *tx)
                        .await
                        .map_err(db)?
                        .ok_or(AppError::NotFound("message pattern"))?;
                        check_version(version, expected)?;
                        sqlx::query(
                            "UPDATE payment_message_patterns
                             SET name = $3, sender = $4, account_kind = $5, pattern = $6,
                                 date_order = $7, active = $8, updated_by = $9,
                                 updated_at = now(), version = version + 1
                             WHERE organization_id = $1 AND id = $2",
                        )
                        .bind(org.as_uuid())
                        .bind(id.as_uuid())
                        .bind(&values.name)
                        .bind(&values.sender)
                        .bind(values.account_kind.as_str())
                        .bind(&values.pattern)
                        .bind(&values.date_order)
                        .bind(values.active)
                        .bind(by.as_uuid())
                        .execute(&mut *tx)
                        .await
                        .map_err(refused)?;
                    }
                }
                audit_meta(
                    &mut tx,
                    meta,
                    AuditEntry {
                        action: "payments.checker_pattern.write",
                        object_type: "payment_message_pattern",
                        object_id: Some(id.as_uuid()),
                        reason: None,
                        changes: json!({"name": values.name, "sender": values.sender,
                                        "account_kind": values.account_kind.as_str(),
                                        "pattern": values.pattern,
                                        "date_order": values.date_order,
                                        "active": values.active}),
                    },
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &id).await?;
                id
            }
        };
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{PATTERN_SELECT} WHERE organization_id = $1 AND id = $2"
        )))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let out = pattern_row(&row)?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn record_messages(
        &self,
        session: &DeviceSession,
        receipts: &[NewReceipt],
        unread: &[NewUnread],
    ) -> AppResult<Vec<MessageResult>> {
        let org = session.organization;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let mut results = Vec::new();
        let mut recorded = Vec::new();
        for r in receipts {
            // The message's own time is the branch's; without one, when the phone got it.
            let inserted: Option<Uuid> = sqlx::query_scalar(
                "INSERT INTO payment_receipts (id, organization_id, branch_id, account_kind,
                     account_ref, source, device_id, client_message_id, code, amount,
                     received_at, payer_name, pattern_id)
                 SELECT $1, $2, b.id, $4, $5, 'phone', $6, $7, $8, $9::numeric,
                        COALESCE($10::timestamp AT TIME ZONE b.timezone, $11), $12, $13
                 FROM branches b WHERE b.organization_id = $2 AND b.id = $3
                 ON CONFLICT DO NOTHING
                 RETURNING id",
            )
            .bind(r.id.as_uuid())
            .bind(org.as_uuid())
            .bind(session.branch.as_uuid())
            .bind(r.account_kind.as_str())
            .bind(r.account_ref.as_deref())
            .bind(session.device.as_uuid())
            .bind(&r.client_message_id)
            .bind(r.code.as_deref())
            .bind(r.amount.to_string())
            .bind(r.at_local)
            .bind(r.received_at)
            .bind(r.payer.as_deref())
            .bind(r.pattern.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            let outcome = if inserted.is_some() {
                recorded.push(json!({"receipt_id": r.id, "amount": r.amount,
                                     "account_kind": r.account_kind.as_str()}));
                MessageOutcome::Recorded
            } else {
                MessageOutcome::AlreadyHad
            };
            results.push(MessageResult {
                client_message_id: r.client_message_id.clone(),
                outcome,
            });
        }
        let mut not_understood = 0;
        for m in unread {
            let inserted: Option<Uuid> = sqlx::query_scalar(
                "INSERT INTO payment_unread_messages (id, organization_id, branch_id, device_id,
                     client_message_id, sender, text, received_at)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT DO NOTHING
                 RETURNING id",
            )
            .bind(m.id.as_uuid())
            .bind(org.as_uuid())
            .bind(session.branch.as_uuid())
            .bind(session.device.as_uuid())
            .bind(&m.client_message_id)
            .bind(&m.sender)
            .bind(&m.text)
            .bind(m.received_at)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            if inserted.is_some() {
                not_understood += 1;
            }
            results.push(MessageResult {
                client_message_id: m.client_message_id.clone(),
                outcome: if inserted.is_some() {
                    MessageOutcome::NotUnderstood
                } else {
                    MessageOutcome::AlreadyHad
                },
            });
        }
        if !recorded.is_empty() || not_understood > 0 {
            audit(
                &mut tx,
                org,
                &phone_actor(session),
                None,
                AuditEntry {
                    action: "payments.checker_messages",
                    object_type: "payment_checker_device",
                    object_id: Some(session.device.as_uuid()),
                    reason: None,
                    changes: json!({"receipts": recorded, "not_understood": not_understood}),
                },
            )
            .await?;
        }
        tx.commit().await.map_err(db)?;
        Ok(results)
    }

    async fn list_receipts(
        &self,
        org: OrganizationId,
        branch: Option<BranchId>,
        status: Option<ReceiptStatus>,
        limit: u32,
    ) -> AppResult<Vec<Receipt>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} WHERE r.organization_id = $1 AND ($2::uuid IS NULL OR r.branch_id = $2)
               AND ($3::text IS NULL OR r.status = $3)
             ORDER BY r.received_at DESC LIMIT $4",
            receipt_select()
        )))
        .bind(org.as_uuid())
        .bind(branch.map(|b| b.as_uuid()))
        .bind(status.map(|s| match s {
            ReceiptStatus::Waiting => "waiting",
            ReceiptStatus::Confirmed => "confirmed",
        }))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(receipt_row)
        .collect()
    }

    async fn receipt_by_code(&self, org: OrganizationId, code: &str) -> AppResult<Option<Receipt>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} WHERE r.organization_id = $1 AND r.code = $2",
            receipt_select()
        )))
        .bind(org.as_uuid())
        .bind(code)
        .fetch_optional(&self.pool)
        .await
        .map_err(db)?
        .as_ref()
        .map(receipt_row)
        .transpose()
    }

    async fn list_unread(
        &self,
        org: OrganizationId,
        open_only: bool,
    ) -> AppResult<Vec<UnreadMessage>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} WHERE m.organization_id = $1 AND (NOT $2 OR m.resolved_at IS NULL)
             ORDER BY m.received_at DESC LIMIT 200",
            unread_select()
        )))
        .bind(org.as_uuid())
        .bind(open_only)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(unread_row)
        .collect()
    }

    async fn resolve_unread(
        &self,
        meta: &CommandMeta,
        id: UnreadPaymentMessageId,
        note: &str,
    ) -> AppResult<UnreadMessage> {
        const SCOPE: &str = "payments.checker_unread.resolve";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<bool>(&mut tx, meta, SCOPE).await? {
            let by = user(meta)?;
            let done: Option<Option<OffsetDateTime>> = sqlx::query_scalar(
                "SELECT resolved_at FROM payment_unread_messages
                 WHERE organization_id = $1 AND id = $2 FOR UPDATE",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?;
            match done {
                None => return Err(AppError::NotFound("message")),
                Some(Some(_)) => {
                    return Err(AppError::InvalidState(
                        "the message is already dealt with".into(),
                    ));
                }
                Some(None) => {}
            }
            sqlx::query(
                "UPDATE payment_unread_messages
                 SET resolved_by = $3, resolved_at = now(), resolve_note = $4
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(by.as_uuid())
            .bind(note)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_meta(
                &mut tx,
                meta,
                AuditEntry {
                    action: "payments.checker_unread.resolve",
                    object_type: "payment_unread_message",
                    object_id: Some(id.as_uuid()),
                    reason: Some(note),
                    changes: json!({}),
                },
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &true).await?;
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "{} WHERE m.organization_id = $1 AND m.id = $2",
            unread_select()
        )))
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        let out = unread_row(&row)?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn wrong_codes(&self, org: OrganizationId, user: UserId) -> AppResult<i64> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        wrong_in(&mut conn, org, user).await
    }

    async fn check_code(
        &self,
        meta: &CommandMeta,
        check: &CodeCheck,
    ) -> AppResult<CodeCheckOutcome> {
        const SCOPE: &str = "payments.checker_code.check";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim::<CodeCheckOutcome>(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let seller = user(meta)?;
        let wrong = wrong_in(&mut tx, org, seller).await?;
        if wrong >= MAX_WRONG_CODES {
            return Err(AppError::Precondition {
                code: "CODES_STOPPED",
                message: format!(
                    "{MAX_WRONG_CODES} wrong codes today: the head of branch has been told and \
                     can let you try again"
                ),
            });
        }
        let left_after_wrong = MAX_WRONG_CODES - wrong - 1;
        let outcome = match &check.code {
            None => {
                attempt(&mut tx, meta, check.branch, None, "unreadable").await?;
                not_found_outcome(CheckResult::Unreadable, left_after_wrong, false)
            }
            Some(code) => {
                let found = sqlx::query(
                    "SELECT r.id, r.status, r.branch_id, b.name AS branch_name,
                            r.amount::text AS amount_text, r.confirmed_at,
                            u.display_name AS confirmed_by_name, c.name AS customer_name
                     FROM payment_receipts r
                     JOIN branches b ON b.id = r.branch_id
                     LEFT JOIN users u ON u.id = r.confirmed_by
                     LEFT JOIN customers c ON c.id = r.customer_id
                     WHERE r.organization_id = $1 AND r.code = $2
                     FOR UPDATE OF r",
                )
                .bind(org.as_uuid())
                .bind(code)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?;
                match found {
                    None => {
                        attempt(&mut tx, meta, check.branch, Some(code), "not_seen").await?;
                        not_found_outcome(
                            CheckResult::NotSeen,
                            left_after_wrong,
                            check.from_message,
                        )
                    }
                    Some(r) if r.try_get::<String, _>("status").map_err(db)? == "confirmed" => {
                        attempt(&mut tx, meta, check.branch, Some(code), "used").await?;
                        let by: Option<String> = r.try_get("confirmed_by_name").map_err(db)?;
                        let at: Option<OffsetDateTime> = r.try_get("confirmed_at").map_err(db)?;
                        let customer: Option<String> = r.try_get("customer_name").map_err(db)?;
                        let mut out =
                            not_found_outcome(CheckResult::CodeUsed, left_after_wrong, false);
                        out.message = format!(
                            "Code already used{}{}{}. Refused.",
                            by.as_deref()
                                .map(|b| format!(" by {b}"))
                                .unwrap_or_default(),
                            at.map(|a| format!(" on {}", a.date())).unwrap_or_default(),
                            customer
                                .as_deref()
                                .map(|c| format!(" for {c}"))
                                .unwrap_or_default(),
                        );
                        out.used_by = by;
                        out.used_at = at;
                        out
                    }
                    Some(r) => {
                        let receipt = PaymentReceiptId::from_uuid(r.try_get("id").map_err(db)?);
                        let Some((prepared_for, payment)) = &check.receipt else {
                            return Err(AppError::InvalidState(
                                "the payment has just arrived: check the code again".into(),
                            ));
                        };
                        if *prepared_for != receipt {
                            return Err(AppError::InvalidState(
                                "the payment changed while checking: check the code again".into(),
                            ));
                        }
                        let amount = money_of(&r, "amount_text")?;
                        let received_branch =
                            BranchId::from_uuid(r.try_get("branch_id").map_err(db)?);
                        let branch_name: String = r.try_get("branch_name").map_err(db)?;
                        record_in(&mut tx, meta, payment).await?;
                        sqlx::query(
                            "UPDATE payment_receipts
                             SET status = 'confirmed', customer_id = $3, payment_id = $4,
                                 confirmed_by = $5, confirmed_at = now()
                             WHERE organization_id = $1 AND id = $2",
                        )
                        .bind(org.as_uuid())
                        .bind(receipt.as_uuid())
                        .bind(check.customer.as_uuid())
                        .bind(payment.id.as_uuid())
                        .bind(seller.as_uuid())
                        .execute(&mut *tx)
                        .await
                        .map_err(db)?;
                        attempt(&mut tx, meta, check.branch, Some(code), "confirmed").await?;
                        let payment_code: String = sqlx::query_scalar(sqlx::AssertSqlSafe(
                            format!("SELECT {CODE_SQL} FROM customer_payments p WHERE p.id = $1"),
                        ))
                        .bind(payment.id.as_uuid())
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(db)?;
                        let differs = check.expected.filter(|e| *e != amount);
                        let elsewhere = (received_branch != check.branch).then_some(branch_name);
                        let mut message =
                            format!("Confirmed: KES {amount} recorded as {payment_code}.");
                        if let Some(e) = differs {
                            message.push_str(&format!(
                                " The customer said KES {e}; KES {amount} arrived, and that is \
                                 what counts."
                            ));
                        }
                        if let Some(b) = &elsewhere {
                            message.push_str(&format!(
                                " It was paid to {b}'s account and still counts for the customer."
                            ));
                        }
                        CodeCheckOutcome {
                            result: CheckResult::Confirmed,
                            message,
                            receipt_id: Some(receipt),
                            payment_id: Some(payment.id),
                            payment_code: Some(payment_code),
                            amount: Some(amount),
                            expected: differs,
                            received_at_branch: elsewhere,
                            used_by: None,
                            used_at: None,
                            tries_left: MAX_WRONG_CODES,
                        }
                    }
                }
            }
        };
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "payments.checker_code.check",
                object_type: "payment_receipt",
                object_id: outcome.receipt_id.map(|r| r.as_uuid()),
                reason: None,
                changes: json!({"customer_id": check.customer, "branch_id": check.branch,
                                "result": outcome.result, "from_message": check.from_message,
                                "payment_id": outcome.payment_id}),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &outcome).await?;
        tx.commit().await.map_err(db)?;
        Ok(outcome)
    }

    async fn stopped_sellers(
        &self,
        org: OrganizationId,
        branches: Option<Vec<BranchId>>,
    ) -> AppResult<Vec<StoppedSeller>> {
        let branches: Option<Vec<Uuid>> =
            branches.map(|b| b.into_iter().map(|b| b.as_uuid()).collect());
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "WITH wrong AS (
                 SELECT a.user_id, count(*) AS wrong_codes, max(a.created_at) AS last_try_at,
                        (array_agg(a.branch_id ORDER BY a.created_at DESC))[1] AS branch_id
                 FROM payment_code_attempts a
                 WHERE a.organization_id = $1 AND a.outcome IN {WRONG}
                   AND {}
                 GROUP BY a.user_id
                 HAVING count(*) >= $2)
             SELECT w.user_id, u.display_name AS user_name, w.branch_id, b.name AS branch_name,
                    w.wrong_codes, w.last_try_at
             FROM wrong w
             JOIN users u ON u.id = w.user_id
             JOIN branches b ON b.id = w.branch_id
             WHERE $3::uuid[] IS NULL OR w.branch_id = ANY($3)
             ORDER BY w.last_try_at DESC",
            wrong_since_sql()
        )))
        .bind(org.as_uuid())
        .bind(MAX_WRONG_CODES)
        .bind(branches)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            Ok(StoppedSeller {
                user_id: UserId::from_uuid(r.try_get("user_id").map_err(db)?),
                user_name: r.try_get("user_name").map_err(db)?,
                branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
                branch_name: r.try_get("branch_name").map_err(db)?,
                wrong_codes: r.try_get("wrong_codes").map_err(db)?,
                last_try_at: r.try_get("last_try_at").map_err(db)?,
            })
        })
        .collect()
    }

    async fn clear_stop(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        seller: UserId,
    ) -> AppResult<()> {
        const SCOPE: &str = "payments.checker_stop.clear";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<bool>(&mut tx, meta, SCOPE).await? {
            let by = user(meta)?;
            if wrong_in(&mut tx, org, seller).await? < MAX_WRONG_CODES {
                return Err(AppError::InvalidState("this seller is not stopped".into()));
            }
            sqlx::query(
                "INSERT INTO payment_code_attempts (id, organization_id, branch_id, user_id,
                     outcome, cleared_user_id)
                 VALUES ($1, $2, $3, $4, 'cleared', $5)",
            )
            .bind(Uuid::now_v7())
            .bind(org.as_uuid())
            .bind(branch.as_uuid())
            .bind(seller.as_uuid())
            .bind(by.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
            audit_meta(
                &mut tx,
                meta,
                AuditEntry {
                    action: "payments.checker_stop.clear",
                    object_type: "user",
                    object_id: Some(seller.as_uuid()),
                    reason: None,
                    changes: json!({"branch_id": branch}),
                },
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &true).await?;
        }
        tx.commit().await.map_err(db)?;
        Ok(())
    }

    async fn customer_money(
        &self,
        org: OrganizationId,
        customer: CustomerId,
    ) -> AppResult<CustomerMoney> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM customers WHERE organization_id = $1 AND id = $2)",
        )
        .bind(org.as_uuid())
        .bind(customer.as_uuid())
        .fetch_one(&mut *conn)
        .await
        .map_err(db)?;
        if !exists {
            return Err(AppError::NotFound("customer"));
        }
        money_in(&mut conn, org, customer).await
    }

    async fn check_by_hand(
        &self,
        meta: &CommandMeta,
        check: &HandCheck,
    ) -> AppResult<CustomerMoney> {
        const SCOPE: &str = "payments.checker_hand_check";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let customer = match claim::<CustomerId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(c) => c,
            Claim::Fresh => {
                let by = user(meta)?;
                let row = sqlx::query(
                    "SELECT customer_id, method::text AS method, reversed_at
                     FROM customer_payments WHERE organization_id = $1 AND id = $2 FOR UPDATE",
                )
                .bind(org.as_uuid())
                .bind(check.payment.as_uuid())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or(AppError::NotFound("customer payment"))?;
                let method: String = row.try_get("method").map_err(db)?;
                let reversed: Option<OffsetDateTime> = row.try_get("reversed_at").map_err(db)?;
                if reversed.is_some() {
                    return Err(AppError::InvalidState("the payment was reversed".into()));
                }
                match method.as_str() {
                    "cash" => {
                        return Err(AppError::Precondition {
                            code: "NOT_NEEDED",
                            message: "cash counts once the branch records it".into(),
                        });
                    }
                    "cheque" => {
                        return Err(AppError::Precondition {
                            code: "CHEQUE_CLEARS",
                            message: "a cheque counts only when it is marked cleared".into(),
                        });
                    }
                    _ => {}
                }
                sqlx::query(
                    "INSERT INTO customer_payment_checks (organization_id, payment_id, checked_by,
                         note)
                     VALUES ($1, $2, $3, $4)",
                )
                .bind(org.as_uuid())
                .bind(check.payment.as_uuid())
                .bind(by.as_uuid())
                .bind(&check.note)
                .execute(&mut *tx)
                .await
                .map_err(|e| match constraint(&e) {
                    Some((_, c)) if c == "customer_payment_checks_not_own" => {
                        AppError::Precondition {
                            code: "SELF_CHECK",
                            message: "someone other than who recorded the payment checks it".into(),
                        }
                    }
                    Some((_, c)) if c == "customer_payment_checks_pkey" => AppError::Duplicate {
                        code: "ALREADY_CHECKED",
                        message: "this payment is already checked".into(),
                    },
                    _ => db(e),
                })?;
                audit_meta(
                    &mut tx,
                    meta,
                    AuditEntry {
                        action: "payments.hand_check",
                        object_type: "customer_payment",
                        object_id: Some(check.payment.as_uuid()),
                        reason: Some(&check.note),
                        changes: json!({}),
                    },
                )
                .await?;
                let customer = CustomerId::from_uuid(row.try_get("customer_id").map_err(db)?);
                complete(&mut tx, meta, SCOPE, &customer).await?;
                customer
            }
        };
        let out = money_in(&mut tx, org, customer).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }
}
