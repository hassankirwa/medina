//! Customer store (plan `sales-customers`, phase 1): customers, contacts, delivery addresses
//! and routes. Each command is one transaction with its audit event.

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::customers::CREDIT_RULES_ACTOR;
use medina_application::ports::customers::{
    Address, CreateOutcome, Customer, CustomerFields, CustomerFilter, CustomerStore,
    CustomerSummary, DeliveryRoute, DuplicateCandidate, DuplicateProbe, DuplicateReason,
    LicenceFilter,
};
use medina_application::{AppError, AppResult};
use medina_domain::sales::customers::{Contact, CustomerStatus, StatusSource, Weekday};
use medina_domain::shared::ids::{
    AuditEventId, BranchId, CustomerAddressId, CustomerContactId, CustomerId, DeliveryRouteId,
    OrganizationId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, FOREIGN_KEY_VIOLATION, audit_meta, check_version, claim, complete,
    constraint, db,
};

const CUSTOMER_SELECT: &str = "SELECT c.id, c.code, c.name, c.customer_type::text AS customer_type,
        c.kra_pin, c.ppb_licence, c.ppb_licence_expires_on, c.home_branch_id,
        b.name AS home_branch_name,
        c.price_level::text AS price_level, c.payment_terms::text AS payment_terms,
        c.document_style::text AS document_style, c.status::text AS status, c.status_reason, c.status_source::text AS status_source, c.notes, c.legacy_code, c.synthetic,
        c.version, c.created_at, c.updated_at
     FROM customers c
     LEFT JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.home_branch_id";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("customers are kept by signed-in staff".into()))
}

/// A stored enum's text as the domain type; anything else is a bug.
fn parse<T: std::str::FromStr>(row: &PgRow, column: &str) -> AppResult<T>
where
    T::Err: std::fmt::Display,
{
    let text: String = row.try_get(column).map_err(db)?;
    text.parse().map_err(AppError::internal)
}

fn customer_row(
    row: &PgRow,
    contacts: Vec<Contact>,
    addresses: Vec<Address>,
) -> AppResult<Customer> {
    Ok(Customer {
        id: CustomerId::from_uuid(row.try_get("id").map_err(db)?),
        code: row.try_get("code").map_err(db)?,
        name: row.try_get("name").map_err(db)?,
        customer_type: parse(row, "customer_type")?,
        kra_pin: row.try_get("kra_pin").map_err(db)?,
        ppb_licence: row.try_get("ppb_licence").map_err(db)?,
        ppb_licence_expires_on: row.try_get("ppb_licence_expires_on").map_err(db)?,
        home_branch_id: row
            .try_get::<Option<Uuid>, _>("home_branch_id")
            .map_err(db)?
            .map(BranchId::from_uuid),
        home_branch_name: row.try_get("home_branch_name").map_err(db)?,
        price_level: parse(row, "price_level")?,
        payment_terms: parse(row, "payment_terms")?,
        document_style: parse(row, "document_style")?,
        status: parse(row, "status")?,
        status_reason: row.try_get("status_reason").map_err(db)?,
        status_source: parse(row, "status_source")?,
        notes: row.try_get("notes").map_err(db)?,
        legacy_code: row.try_get("legacy_code").map_err(db)?,
        synthetic: row.try_get("synthetic").map_err(db)?,
        contacts,
        addresses,
        version: row.try_get("version").map_err(db)?,
        created_at: row.try_get("created_at").map_err(db)?,
        updated_at: row.try_get("updated_at").map_err(db)?,
    })
}

async fn load_contacts(conn: &mut PgConnection, customer: Uuid) -> AppResult<Vec<Contact>> {
    sqlx::query(
        "SELECT id, name, purpose::text AS purpose, phone, phone_normalized, email, is_primary,
                receives_statements, receives_invoices
         FROM customer_contacts WHERE customer_id = $1 ORDER BY position",
    )
    .bind(customer)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(Contact {
            id: Some(CustomerContactId::from_uuid(r.try_get("id").map_err(db)?)),
            name: r.try_get("name").map_err(db)?,
            purpose: parse(r, "purpose")?,
            phone: r.try_get("phone").map_err(db)?,
            phone_normalized: r.try_get("phone_normalized").map_err(db)?,
            email: r.try_get("email").map_err(db)?,
            is_primary: r.try_get("is_primary").map_err(db)?,
            receives_statements: r.try_get("receives_statements").map_err(db)?,
            receives_invoices: r.try_get("receives_invoices").map_err(db)?,
        })
    })
    .collect()
}

async fn load_addresses(conn: &mut PgConnection, customer: Uuid) -> AppResult<Vec<Address>> {
    sqlx::query(
        "SELECT a.label, a.address, a.town, a.route_id, r.code AS route_code,
                r.name AS route_name, a.delivery_days, a.is_default
         FROM customer_addresses a
         LEFT JOIN delivery_routes r ON r.organization_id = a.organization_id AND r.id = a.route_id
         WHERE a.customer_id = $1 ORDER BY a.position",
    )
    .bind(customer)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        let days: Vec<String> = r.try_get("delivery_days").map_err(db)?;
        Ok(Address {
            label: r.try_get("label").map_err(db)?,
            address: r.try_get("address").map_err(db)?,
            town: r.try_get("town").map_err(db)?,
            route_id: r
                .try_get::<Option<Uuid>, _>("route_id")
                .map_err(db)?
                .map(DeliveryRouteId::from_uuid),
            route_code: r.try_get("route_code").map_err(db)?,
            route_name: r.try_get("route_name").map_err(db)?,
            delivery_days: days
                .iter()
                .map(|d| d.parse::<Weekday>().map_err(AppError::internal))
                .collect::<AppResult<_>>()?,
            is_default: r.try_get("is_default").map_err(db)?,
        })
    })
    .collect()
}

async fn load_customer(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: CustomerId,
    lock: bool,
) -> AppResult<Option<Customer>> {
    let lock = if lock { " FOR UPDATE OF c" } else { "" };
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{CUSTOMER_SELECT} WHERE c.organization_id = $1 AND c.id = $2{lock}"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let contacts = load_contacts(conn, id.as_uuid()).await?;
    let addresses = load_addresses(conn, id.as_uuid()).await?;
    customer_row(&row, contacts, addresses).map(Some)
}

/// One line of the hold history (plan `finance` phase 8.1), in the status change's
/// transaction: a person (`by`) or the credit rules (`facts`).
async fn record_change(
    conn: &mut PgConnection,
    before: &Customer,
    to: CustomerStatus,
    source: StatusSource,
    reason: &str,
    by: Option<UserId>,
    facts: Option<&serde_json::Value>,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO customer_status_changes (id, organization_id, customer_id, from_status,
             to_status, from_source, source, reason, facts, changed_by, actor_label)
         SELECT $1, organization_id, id, $2::customer_status, $3::customer_status,
                $4::customer_status_source, $5::customer_status_source, $6, $7, $8, $9
         FROM customers WHERE id = $10",
    )
    .bind(Uuid::now_v7())
    .bind(before.status.as_str())
    .bind(to.as_str())
    .bind(before.status_source.as_str())
    .bind(source.as_str())
    .bind(reason)
    .bind(facts)
    .bind(by.map(|u| u.as_uuid()))
    .bind((source == StatusSource::CreditRule).then_some(CREDIT_RULES_ACTOR))
    .bind(before.id.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(db)?;
    Ok(())
}

/// The home branch, or a route, is not one of this organization's.
fn unknown_reference(e: sqlx::Error, field: String) -> AppError {
    match constraint(&e) {
        Some((c, _)) if c == FOREIGN_KEY_VIOLATION => {
            AppError::field(field, "no such branch or route in this organization")
        }
        _ => db(e),
    }
}

/// Writes the customer's contacts and addresses, replacing any it had.
async fn write_parts(
    conn: &mut PgConnection,
    org: OrganizationId,
    customer: Uuid,
    fields: &CustomerFields,
) -> AppResult<()> {
    for table in ["customer_contacts", "customer_addresses"] {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "DELETE FROM {table} WHERE customer_id = $1"
        )))
        .bind(customer)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    for (i, c) in fields.contacts.iter().enumerate() {
        sqlx::query(
            "INSERT INTO customer_contacts (id, organization_id, customer_id, position, name,
                 purpose, phone, phone_normalized, email, is_primary, receives_statements,
                 receives_invoices)
             VALUES ($1, $2, $3, $4, $5, $6::contact_purpose, $7, $8, $9, $10, $11, $12)",
        )
        .bind(c.id.unwrap_or_else(CustomerContactId::new).as_uuid())
        .bind(org.as_uuid())
        .bind(customer)
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(&c.name)
        .bind(c.purpose.as_str())
        .bind(&c.phone)
        .bind(&c.phone_normalized)
        .bind(&c.email)
        .bind(c.is_primary)
        .bind(c.receives_statements)
        .bind(c.receives_invoices)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    for (i, a) in fields.addresses.iter().enumerate() {
        let days: Vec<&str> = a.lines.delivery_days.iter().map(|d| d.as_str()).collect();
        sqlx::query(
            "INSERT INTO customer_addresses (id, organization_id, customer_id, position, label,
                 address, town, route_id, delivery_days, is_default)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(CustomerAddressId::new().as_uuid())
        .bind(org.as_uuid())
        .bind(customer)
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(&a.lines.label)
        .bind(&a.lines.address)
        .bind(&a.lines.town)
        .bind(a.route_id.map(|r| r.as_uuid()))
        .bind(&days)
        .bind(a.is_default)
        .execute(&mut *conn)
        .await
        .map_err(|e| unknown_reference(e, format!("addresses[{i}].route_id")))?;
    }
    Ok(())
}

pub(super) async fn duplicates(
    conn: &mut PgConnection,
    org: OrganizationId,
    probe: &DuplicateProbe,
) -> AppResult<Vec<DuplicateCandidate>> {
    let rows = sqlx::query(
        "WITH phone_matches AS (
             SELECT DISTINCT customer_id FROM customer_contacts
             WHERE organization_id = $1 AND phone_normalized = ANY($3)
         )
         SELECT c.id, c.code, c.name, b.name AS home_branch_name, c.status::text AS status,
                ($2 <> '' AND c.name_key = $2) AS same_name,
                (c.id IN (SELECT customer_id FROM phone_matches)) AS same_phone,
                (c.kra_pin IS NOT NULL AND c.kra_pin = $4) AS same_kra_pin
         FROM customers c
         LEFT JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
         WHERE c.organization_id = $1
           AND ($5::uuid IS NULL OR c.id <> $5)
           AND (($2 <> '' AND c.name_key = $2)
                OR c.kra_pin = $4
                OR c.id IN (SELECT customer_id FROM phone_matches))
         ORDER BY c.number LIMIT 10",
    )
    .bind(org.as_uuid())
    .bind(&probe.name_key)
    .bind(&probe.phones)
    .bind(&probe.kra_pin)
    .bind(probe.exclude.map(|c| c.as_uuid()))
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let mut reasons = Vec::new();
            for (column, reason) in [
                ("same_name", DuplicateReason::SameName),
                ("same_phone", DuplicateReason::SamePhone),
                ("same_kra_pin", DuplicateReason::SameKraPin),
            ] {
                if r.try_get::<bool, _>(column).map_err(db)? {
                    reasons.push(reason);
                }
            }
            Ok(DuplicateCandidate {
                id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                code: r.try_get("code").map_err(db)?,
                name: r.try_get("name").map_err(db)?,
                home_branch_name: r.try_get("home_branch_name").map_err(db)?,
                status: parse(r, "status")?,
                reasons,
            })
        })
        .collect()
}

fn customer_audit(c: &Customer) -> serde_json::Value {
    json!({
        "code": c.code, "name": c.name, "customer_type": c.customer_type,
        "kra_pin": c.kra_pin, "ppb_licence": c.ppb_licence,
        "ppb_licence_expires_on": c.ppb_licence_expires_on, "home_branch_id": c.home_branch_id,
        "price_level": c.price_level, "payment_terms": c.payment_terms, "document_style": c.document_style,
        "status": c.status,
        "status_reason": c.status_reason, "notes": c.notes, "legacy_code": c.legacy_code,
        "synthetic": c.synthetic, "contacts": c.contacts, "addresses": c.addresses,
        "version": c.version,
    })
}

fn route_row(r: &PgRow) -> AppResult<DeliveryRoute> {
    Ok(DeliveryRoute {
        id: DeliveryRouteId::from_uuid(r.try_get("id").map_err(db)?),
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        code: r.try_get("code").map_err(db)?,
        name: r.try_get("name").map_err(db)?,
        active: r.try_get("active").map_err(db)?,
    })
}

/// Numbers and writes a new customer with its contacts and addresses, and audits it, in the
/// caller's transaction.
pub(super) async fn insert_customer(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    fields: &CustomerFields,
    synthetic: bool,
    import_run: Option<Uuid>,
) -> AppResult<Customer> {
    let user = actor(meta)?;
    let org = meta.organization_id;
    let number: i32 = sqlx::query_scalar(
        "INSERT INTO customer_numbers (organization_id, last_number) VALUES ($1, 1)
             ON CONFLICT (organization_id)
             DO UPDATE SET last_number = customer_numbers.last_number + 1
             RETURNING last_number",
    )
    .bind(org.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(db)?;
    let id = CustomerId::new();
    sqlx::query(
        "INSERT INTO customers (id, organization_id, number, name, name_key, customer_type,
                 kra_pin, ppb_licence, home_branch_id, price_level, payment_terms, notes,
                 legacy_code, synthetic, created_by, updated_by, import_run_id,
                 ppb_licence_expires_on, document_style)
             VALUES ($1, $2, $3, $4, $5, $6::customer_type, $7, $8, $9, $10::price_level,
                     $11::customer_payment_terms, $12, $13, $14, $15, $15, $16, $17,
                     $18::customer_document_style)",
    )
    .bind(id.as_uuid())
    .bind(org.as_uuid())
    .bind(number)
    .bind(&fields.name)
    .bind(&fields.name_key)
    .bind(fields.customer_type.as_str())
    .bind(&fields.kra_pin)
    .bind(&fields.ppb_licence)
    .bind(fields.home_branch_id.map(|b| b.as_uuid()))
    .bind(fields.price_level.as_str())
    .bind(fields.payment_terms.as_str())
    .bind(&fields.notes)
    .bind(&fields.legacy_code)
    .bind(synthetic)
    .bind(user.as_uuid())
    .bind(import_run)
    .bind(fields.ppb_licence_expires_on)
    .bind(fields.document_style.as_str())
    .execute(&mut *conn)
    .await
    .map_err(|e| match constraint(&e) {
        Some((_, name)) if name == "customers_legacy_code_unique" => AppError::Duplicate {
            code: "DUPLICATE_CODE",
            message: "another customer has this legacy code".into(),
        },
        _ => unknown_reference(e, "home_branch_id".into()),
    })?;
    write_parts(&mut *conn, org, id.as_uuid(), fields).await?;
    let customer = load_customer(&mut *conn, org, id, false)
        .await?
        .ok_or_else(|| AppError::internal("customer vanished"))?;
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "customer.created",
            object_type: "customer",
            object_id: Some(id.as_uuid()),
            reason: None,
            changes: json!({"after": customer_audit(&customer), "import_run_id": import_run}),
        },
    )
    .await?;
    Ok(customer)
}

impl CustomerStore for PgDirectory {
    async fn create_customer(
        &self,
        meta: &CommandMeta,
        fields: &CustomerFields,
        synthetic: bool,
        probe: Option<&DuplicateProbe>,
    ) -> AppResult<CreateOutcome> {
        const SCOPE: &str = "customers.create";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(customer) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(CreateOutcome::Created(Box::new(customer)));
        }
        if let Some(probe) = probe {
            let found = duplicates(&mut tx, org, probe).await?;
            if !found.is_empty() {
                // Rolled back with the transaction: the key stays free for the confirmed retry.
                return Ok(CreateOutcome::PossibleDuplicates(found));
            }
        }
        let customer = insert_customer(&mut tx, meta, fields, synthetic, None).await?;
        complete(&mut tx, meta, SCOPE, &customer).await?;
        tx.commit().await.map_err(db)?;
        Ok(CreateOutcome::Created(Box::new(customer)))
    }

    async fn update_customer(
        &self,
        meta: &CommandMeta,
        id: CustomerId,
        expected_version: i32,
        fields: &CustomerFields,
    ) -> AppResult<Customer> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load_customer(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("customer"))?;
        check_version(before.version, expected_version)?;
        sqlx::query(
            "UPDATE customers SET name = $3, name_key = $4, customer_type = $5::customer_type,
                 kra_pin = $6, ppb_licence = $7, home_branch_id = $8,
                 price_level = $9::price_level, payment_terms = $10::customer_payment_terms,
                 notes = $11, legacy_code = $12, ppb_licence_expires_on = $14,
                 document_style = $15::customer_document_style,
                 version = version + 1, updated_by = $13, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(&fields.name)
        .bind(&fields.name_key)
        .bind(fields.customer_type.as_str())
        .bind(&fields.kra_pin)
        .bind(&fields.ppb_licence)
        .bind(fields.home_branch_id.map(|b| b.as_uuid()))
        .bind(fields.price_level.as_str())
        .bind(fields.payment_terms.as_str())
        .bind(&fields.notes)
        .bind(&fields.legacy_code)
        .bind(user.as_uuid())
        .bind(fields.ppb_licence_expires_on)
        .bind(fields.document_style.as_str())
        .execute(&mut *tx)
        .await
        .map_err(|e| match constraint(&e) {
            Some((_, name)) if name == "customers_legacy_code_unique" => AppError::Duplicate {
                code: "DUPLICATE_CODE",
                message: "another customer has this legacy code".into(),
            },
            _ => unknown_reference(e, "home_branch_id".into()),
        })?;
        write_parts(&mut tx, org, id.as_uuid(), fields).await?;
        let after = load_customer(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("customer vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "customer.updated",
                object_type: "customer",
                object_id: Some(id.as_uuid()),
                reason: None,
                changes: json!({"before": customer_audit(&before), "after": customer_audit(&after)}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn set_status(
        &self,
        meta: &CommandMeta,
        id: CustomerId,
        expected_version: i32,
        status: CustomerStatus,
        reason: &str,
    ) -> AppResult<Customer> {
        let user = actor(meta)?;
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load_customer(&mut tx, org, id, true)
            .await?
            .ok_or(AppError::NotFound("customer"))?;
        check_version(before.version, expected_version)?;
        let stored_reason = (status != CustomerStatus::Active).then_some(reason);
        sqlx::query(
            "UPDATE customers SET status = $3::customer_status, status_reason = $4,
                 status_source = 'person', version = version + 1, updated_by = $5,
                 updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(status.as_str())
        .bind(stored_reason)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        let after = load_customer(&mut tx, org, id, false)
            .await?
            .ok_or_else(|| AppError::internal("customer vanished"))?;
        record_change(
            &mut tx,
            &before,
            status,
            StatusSource::Person,
            reason,
            Some(user),
            None,
        )
        .await?;
        let action = match (before.status, status) {
            (_, CustomerStatus::Blocked) => "customer.blocked",
            (CustomerStatus::Blocked, _) => "customer.unblocked",
            (_, CustomerStatus::OnHold) => "customer.held",
            _ => "customer.released",
        };
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action,
                object_type: "customer",
                object_id: Some(id.as_uuid()),
                reason: Some(reason),
                changes: json!({
                    "before": {"status": before.status, "status_reason": before.status_reason},
                    "after": {"status": after.status, "status_reason": after.status_reason},
                }),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn apply_credit_rule_status(
        &self,
        organization: OrganizationId,
        id: CustomerId,
        to: CustomerStatus,
        reason: &str,
        facts: &serde_json::Value,
        seen: Option<Uuid>,
    ) -> AppResult<Option<Customer>> {
        let mut tx = self.pool.begin().await.map_err(db)?;
        let Some(before) = load_customer(&mut tx, organization, id, true).await? else {
            return Err(AppError::NotFound("customer"));
        };
        // A status change after the rules read the facts (a person's release, another run)
        // wins: the next run looks again.
        let latest: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM customer_status_changes
             WHERE organization_id = $1 AND customer_id = $2
             ORDER BY changed_at DESC, id DESC LIMIT 1",
        )
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        if latest != seen {
            return Ok(None);
        }
        // Hold an active customer; release only a hold the rules placed (rule 2).
        let applies = match to {
            CustomerStatus::OnHold => before.status == CustomerStatus::Active,
            CustomerStatus::Active => {
                before.status == CustomerStatus::OnHold
                    && before.status_source == StatusSource::CreditRule
            }
            CustomerStatus::Blocked => false,
        };
        if !applies {
            return Ok(None);
        }
        let stored_reason = (to != CustomerStatus::Active).then_some(reason);
        // `updated_by` stays the last person's: the rules are no user.
        sqlx::query(
            "UPDATE customers SET status = $3::customer_status, status_reason = $4,
                 status_source = 'credit_rule', version = version + 1, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(organization.as_uuid())
        .bind(id.as_uuid())
        .bind(to.as_str())
        .bind(stored_reason)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        record_change(
            &mut tx,
            &before,
            to,
            StatusSource::CreditRule,
            reason,
            None,
            Some(facts),
        )
        .await?;
        let after = load_customer(&mut tx, organization, id, false)
            .await?
            .ok_or_else(|| AppError::internal("customer vanished"))?;
        let action = if to == CustomerStatus::OnHold {
            "customer.held"
        } else {
            "customer.released"
        };
        sqlx::query(
            "INSERT INTO audit_events (id, organization_id, actor_type, actor_label, action,
                 object_type, object_id, reason, changes)
             VALUES ($1, $2, 'service', $3, $4, 'customer', $5, $6, $7)",
        )
        .bind(AuditEventId::new().as_uuid())
        .bind(organization.as_uuid())
        .bind(CREDIT_RULES_ACTOR)
        .bind(action)
        .bind(id.as_uuid())
        .bind(reason)
        .bind(json!({
            "before": {"status": before.status, "status_reason": before.status_reason,
                       "status_source": before.status_source},
            "after": {"status": after.status, "status_reason": after.status_reason,
                      "status_source": after.status_source},
            "facts": facts,
        }))
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(Some(after))
    }

    async fn get_customer(
        &self,
        organization: OrganizationId,
        id: CustomerId,
    ) -> AppResult<Option<Customer>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_customer(&mut conn, organization, id, false).await
    }

    async fn list_customers(
        &self,
        organization: OrganizationId,
        filter: &CustomerFilter,
        page: Page,
    ) -> AppResult<Paged<CustomerSummary>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(
            "SELECT c.id, c.code, c.name, c.customer_type::text AS customer_type,
                    c.home_branch_id, b.name AS home_branch_name,
                    c.price_level::text AS price_level, c.payment_terms::text AS payment_terms,
                    c.status::text AS status, c.status_reason, c.synthetic,
                    c.ppb_licence_expires_on, a.town, r.code AS route_code, r.name AS route_name,
                    (SELECT k.phone FROM customer_contacts k
                     WHERE k.customer_id = c.id AND k.phone IS NOT NULL
                     ORDER BY (k.purpose = 'orders' AND k.is_primary) DESC, k.position
                     LIMIT 1) AS primary_phone,
                    (SELECT count(*) FROM customer_contacts k WHERE k.customer_id = c.id)
                        AS contacts_count
             FROM customers c
             LEFT JOIN branches b
                    ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
             LEFT JOIN customer_addresses a ON a.customer_id = c.id AND a.is_default
             LEFT JOIN delivery_routes r
                    ON r.organization_id = a.organization_id AND r.id = a.route_id
             WHERE c.organization_id = $1
               AND ($2::uuid IS NULL OR c.home_branch_id = $2)
               AND ($3::text IS NULL OR c.customer_type::text = $3)
               AND ($4::uuid IS NULL OR EXISTS (
                        SELECT 1 FROM customer_addresses x
                        WHERE x.customer_id = c.id AND x.route_id = $4))
               AND ($5::text IS NULL OR c.status::text = $5)
               AND ($6::text IS NULL
                    OR (' ' || catalogue_search_text(c.code || ' ' || c.name))
                       LIKE '% ' || catalogue_search_text($6) || '%'
                    OR EXISTS (
                        SELECT 1 FROM customer_contacts n
                        WHERE n.customer_id = c.id
                          AND (' ' || catalogue_search_text(n.name))
                              LIKE '% ' || catalogue_search_text($6) || '%')
                    OR ($7::text IS NOT NULL AND c.id IN (
                        SELECT k.customer_id FROM customer_contacts k
                        WHERE k.organization_id = $1
                          AND k.phone_normalized LIKE '%' || $7 || '%')))
               AND ($8::uuid IS NULL
                    OR (c.name, c.id) > (SELECT name, id FROM customers
                                         WHERE organization_id = $1 AND id = $8))
               AND (NOT $10 OR (c.credit_limit IS NOT NULL AND COALESCE((
                        SELECT x.balance FROM customer_balances x WHERE x.customer_id = c.id
                        ORDER BY x.as_of DESC, x.recorded_at DESC, x.id DESC LIMIT 1), 0)
                        > c.credit_limit))
             AND ($11::text IS NULL
                  OR ($11 = 'expired' AND c.ppb_licence_expires_on < $12::date)
                  OR ($11 = 'expiring' AND c.ppb_licence_expires_on >= $12::date
                      AND c.ppb_licence_expires_on <= $12::date + 30))
             ORDER BY c.name, c.id LIMIT $9",
        )
        .bind(organization.as_uuid())
        .bind(filter.home_branch.map(|b| b.as_uuid()))
        .bind(filter.customer_type.map(|t| t.as_str()))
        .bind(filter.route.map(|r| r.as_uuid()))
        .bind(filter.status.map(|s| s.as_str()))
        .bind(filter.text.as_deref())
        .bind(filter.phone_digits.as_deref())
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .bind(filter.over_limit)
        .bind(filter.licence.map(|l| match l {
            LicenceFilter::Expiring => "expiring",
            LicenceFilter::Expired => "expired",
        }))
        .bind(filter.today)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut items = Vec::with_capacity(rows.len());
        for r in rows.iter().take(page.limit as usize) {
            items.push(CustomerSummary {
                id: CustomerId::from_uuid(r.try_get("id").map_err(db)?),
                code: r.try_get("code").map_err(db)?,
                name: r.try_get("name").map_err(db)?,
                customer_type: parse(r, "customer_type")?,
                home_branch_id: r
                    .try_get::<Option<Uuid>, _>("home_branch_id")
                    .map_err(db)?
                    .map(BranchId::from_uuid),
                home_branch_name: r.try_get("home_branch_name").map_err(db)?,
                price_level: parse(r, "price_level")?,
                payment_terms: parse(r, "payment_terms")?,
                status: parse(r, "status")?,
                status_reason: r.try_get("status_reason").map_err(db)?,
                town: r.try_get("town").map_err(db)?,
                route_code: r.try_get("route_code").map_err(db)?,
                route_name: r.try_get("route_name").map_err(db)?,
                primary_phone: r.try_get("primary_phone").map_err(db)?,
                contacts_count: r.try_get("contacts_count").map_err(db)?,
                ppb_licence_expires_on: r.try_get("ppb_licence_expires_on").map_err(db)?,
                synthetic: r.try_get("synthetic").map_err(db)?,
            });
        }
        let next_cursor = (rows.len() > page.limit as usize)
            .then(|| items.last().map(|c: &CustomerSummary| c.id.as_uuid()))
            .flatten();
        Ok(Paged { items, next_cursor })
    }

    async fn find_duplicates(
        &self,
        organization: OrganizationId,
        probe: &DuplicateProbe,
    ) -> AppResult<Vec<DuplicateCandidate>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        duplicates(&mut conn, organization, probe).await
    }

    async fn list_routes(
        &self,
        organization: OrganizationId,
        branch: Option<BranchId>,
    ) -> AppResult<Vec<DeliveryRoute>> {
        sqlx::query(
            "SELECT id, branch_id, code, name, active FROM delivery_routes
             WHERE organization_id = $1 AND ($2::uuid IS NULL OR branch_id = $2)
             ORDER BY code",
        )
        .bind(organization.as_uuid())
        .bind(branch.map(|b| b.as_uuid()))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(route_row)
        .collect()
    }

    async fn ensure_route(
        &self,
        organization: OrganizationId,
        branch: BranchId,
        code: &str,
        name: &str,
    ) -> AppResult<DeliveryRoute> {
        sqlx::query(
            "INSERT INTO delivery_routes (id, organization_id, branch_id, code, name)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (organization_id, code) DO NOTHING",
        )
        .bind(DeliveryRouteId::new().as_uuid())
        .bind(organization.as_uuid())
        .bind(branch.as_uuid())
        .bind(code)
        .bind(name)
        .execute(&self.pool)
        .await
        .map_err(db)?;
        let row = sqlx::query(
            "SELECT id, branch_id, code, name, active FROM delivery_routes
             WHERE organization_id = $1 AND code = $2",
        )
        .bind(organization.as_uuid())
        .bind(code)
        .fetch_one(&self.pool)
        .await
        .map_err(db)?;
        route_row(&row)
    }
}
