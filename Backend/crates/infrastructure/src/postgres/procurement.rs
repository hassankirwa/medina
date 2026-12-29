//! Procurement store (increment 7, ADR 0013): suppliers, contacts and supplier items. Each
//! command is one transaction with its audit event.

use medina_application::catalogue::invalid_uom;
use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::procurement::{
    NewSupplier, NewSupplierItem, ProcurementStore, Supplier, SupplierChanges, SupplierFilter,
    SupplierItem, SupplierItemChanges, SupplierOffer,
};
use medina_application::{AppError, AppResult};
use medina_domain::procurement::Contact;
use medina_domain::shared::ids::{
    OrganizationId, SkuId, SupplierContactId, SupplierId, SupplierItemId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

const SUPPLIER_COLUMNS: &str = "id, code, name, payment_terms_days, blocked, blocked_reason, \
     synthetic, active, version, created_at, updated_at";
const ITEM_COLUMNS: &str = "id, supplier_id, sku_id, unit_code, supplier_item_code, preferred, \
     active, version, created_at, updated_at";

fn actor(meta: &CommandMeta) -> AppResult<UserId> {
    meta.actor
        .user_id()
        .ok_or_else(|| AppError::Forbidden("suppliers are kept by signed-in staff".into()))
}

fn supplier_row(row: &PgRow, contacts: Vec<Contact>) -> AppResult<Supplier> {
    Ok(Supplier {
        id: SupplierId::from_uuid(row.try_get("id").map_err(db)?),
        code: row.try_get("code").map_err(db)?,
        name: row.try_get("name").map_err(db)?,
        payment_terms_days: row.try_get("payment_terms_days").map_err(db)?,
        blocked: row.try_get("blocked").map_err(db)?,
        blocked_reason: row.try_get("blocked_reason").map_err(db)?,
        synthetic: row.try_get("synthetic").map_err(db)?,
        active: row.try_get("active").map_err(db)?,
        contacts,
        version: row.try_get("version").map_err(db)?,
        created_at: row.try_get("created_at").map_err(db)?,
        updated_at: row.try_get("updated_at").map_err(db)?,
    })
}

fn item_row(row: &PgRow) -> AppResult<SupplierItem> {
    Ok(SupplierItem {
        id: SupplierItemId::from_uuid(row.try_get("id").map_err(db)?),
        supplier_id: SupplierId::from_uuid(row.try_get("supplier_id").map_err(db)?),
        sku_id: SkuId::from_uuid(row.try_get("sku_id").map_err(db)?),
        unit_code: row.try_get("unit_code").map_err(db)?,
        supplier_item_code: row.try_get("supplier_item_code").map_err(db)?,
        preferred: row.try_get("preferred").map_err(db)?,
        active: row.try_get("active").map_err(db)?,
        version: row.try_get("version").map_err(db)?,
        created_at: row.try_get("created_at").map_err(db)?,
        updated_at: row.try_get("updated_at").map_err(db)?,
    })
}

async fn load_contacts(conn: &mut PgConnection, supplier: Uuid) -> AppResult<Vec<Contact>> {
    sqlx::query(
        "SELECT name, role, phone, email FROM supplier_contacts
         WHERE supplier_id = $1 ORDER BY position",
    )
    .bind(supplier)
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|r| {
        Ok(Contact {
            name: r.try_get("name").map_err(db)?,
            role: r.try_get("role").map_err(db)?,
            phone: r.try_get("phone").map_err(db)?,
            email: r.try_get("email").map_err(db)?,
        })
    })
    .collect()
}

async fn write_contacts(
    conn: &mut PgConnection,
    org: OrganizationId,
    supplier: Uuid,
    contacts: &[Contact],
) -> AppResult<()> {
    sqlx::query("DELETE FROM supplier_contacts WHERE supplier_id = $1")
        .bind(supplier)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    for (i, c) in contacts.iter().enumerate() {
        sqlx::query(
            "INSERT INTO supplier_contacts
                (id, organization_id, supplier_id, position, name, role, phone, email)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(SupplierContactId::new().as_uuid())
        .bind(org.as_uuid())
        .bind(supplier)
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(&c.name)
        .bind(&c.role)
        .bind(&c.phone)
        .bind(&c.email)
        .execute(&mut *conn)
        .await
        .map_err(db)?;
    }
    Ok(())
}

async fn load_supplier(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SupplierId,
    lock: bool,
) -> AppResult<Option<Supplier>> {
    let lock = if lock { " FOR UPDATE" } else { "" };
    let Some(row) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {SUPPLIER_COLUMNS} FROM suppliers WHERE organization_id = $1 AND id = $2{lock}"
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
    supplier_row(&row, contacts).map(Some)
}

/// Maps a supplier item's unique indexes to business errors.
fn item_conflict(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((c, name)) if c == UNIQUE_VIOLATION => match name.as_str() {
            "supplier_items_one_active" => AppError::Duplicate {
                code: "DUPLICATE_SUPPLIER_ITEM",
                message: "the supplier already sells this SKU in this unit".into(),
            },
            "supplier_items_code_unique" => AppError::Duplicate {
                code: "DUPLICATE_CODE",
                message: "the supplier already uses this item code".into(),
            },
            "supplier_items_one_preferred" => AppError::Duplicate {
                code: "PREFERRED_SUPPLIER_EXISTS",
                message: "another supplier is already preferred for this SKU and unit; \
                          unmark it first"
                    .into(),
            },
            _ => db(e),
        },
        _ => db(e),
    }
}

/// The SKU must be approved and `unit` one of its approved units that can be bought.
async fn check_purchase_unit(
    conn: &mut PgConnection,
    org: OrganizationId,
    sku: SkuId,
    unit: &str,
) -> AppResult<()> {
    let status: Option<String> =
        sqlx::query_scalar("SELECT status::text FROM skus WHERE organization_id = $1 AND id = $2")
            .bind(org.as_uuid())
            .bind(sku.as_uuid())
            .fetch_optional(&mut *conn)
            .await
            .map_err(db)?;
    match status.as_deref() {
        None => return Err(AppError::NotFound("sku")),
        Some("approved") => {}
        Some(_) => {
            return Err(AppError::Precondition {
                code: "UNVERIFIED_SKU",
                message: "only an approved SKU can be bought".into(),
            });
        }
    }
    match super::catalogue::approved_uom(conn, org, sku, unit).await? {
        Some(uom) if uom.can_purchase => Ok(()),
        Some(_) => Err(invalid_uom(
            "unit_code",
            format!("the SKU's `{unit}` is not a purchase unit"),
        )),
        None => Err(invalid_uom(
            "unit_code",
            format!("the SKU has no approved unit `{unit}`"),
        )),
    }
}

/// Adds a supplier item inside the caller's transaction, with its rules and audit event:
/// an approved SKU, in a unit approved for buying.
pub(super) async fn insert_item(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    user: UserId,
    new: &NewSupplierItem,
) -> AppResult<SupplierItem> {
    load_supplier(conn, meta.organization_id, new.supplier, true)
        .await?
        .ok_or(AppError::NotFound("supplier"))?;
    check_purchase_unit(conn, meta.organization_id, new.sku, new.unit.as_str()).await?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO supplier_items (id, organization_id, supplier_id, sku_id, unit_code,
                                     supplier_item_code, preferred, created_by, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8)
         RETURNING {ITEM_COLUMNS}"
    )))
    .bind(SupplierItemId::new().as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(new.supplier.as_uuid())
    .bind(new.sku.as_uuid())
    .bind(new.unit.as_str())
    .bind(new.supplier_item_code.as_deref())
    .bind(new.preferred)
    .bind(user.as_uuid())
    .fetch_one(&mut *conn)
    .await
    .map_err(item_conflict)?;
    let item = item_row(&row)?;
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action: "procurement.supplier_item.created",
            object_type: "supplier_item",
            object_id: Some(item.id.as_uuid()),
            reason: None,
            changes: json!({"after": item_audit(&item)}),
        },
    )
    .await?;
    Ok(item)
}

fn supplier_audit(s: &Supplier) -> serde_json::Value {
    json!({
        "code": s.code, "name": s.name, "payment_terms_days": s.payment_terms_days,
        "blocked": s.blocked, "blocked_reason": s.blocked_reason, "synthetic": s.synthetic,
        "active": s.active, "contacts": s.contacts, "version": s.version,
    })
}

fn item_audit(i: &SupplierItem) -> serde_json::Value {
    json!({
        "supplier_id": i.supplier_id, "sku_id": i.sku_id, "unit_code": i.unit_code,
        "supplier_item_code": i.supplier_item_code, "preferred": i.preferred,
        "active": i.active, "version": i.version,
    })
}

/// Creates a supplier with its contacts and audit event, inside the caller's transaction.
/// `import_run` is the list import it came from, if one.
pub(super) async fn insert_supplier(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    new: &NewSupplier,
    active: bool,
    import_run: Option<Uuid>,
) -> AppResult<Supplier> {
    let user = actor(meta)?;
    let id = SupplierId::new();
    sqlx::query(
        "INSERT INTO suppliers (id, organization_id, code, name, payment_terms_days,
                                synthetic, active, import_run_id, created_by, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9)",
    )
    .bind(id.as_uuid())
    .bind(meta.organization_id.as_uuid())
    .bind(new.code.as_str())
    .bind(&new.name)
    .bind(new.payment_terms_days)
    .bind(new.synthetic)
    .bind(active)
    .bind(import_run)
    .bind(user.as_uuid())
    .execute(&mut *conn)
    .await
    .map_err(|e| match constraint(&e) {
        Some((c, name)) if c == UNIQUE_VIOLATION && name == "suppliers_code_unique" => {
            AppError::Duplicate {
                code: "DUPLICATE_CODE",
                message: format!("supplier code {} is already used", new.code.as_str()),
            }
        }
        _ => db(e),
    })?;
    write_contacts(
        &mut *conn,
        meta.organization_id,
        id.as_uuid(),
        &new.contacts,
    )
    .await?;
    let supplier = load_supplier(&mut *conn, meta.organization_id, id, false)
        .await?
        .ok_or_else(|| AppError::internal("supplier vanished"))?;
    let mut changes = json!({"after": supplier_audit(&supplier)});
    if let Some(run) = import_run {
        changes["import_run_id"] = json!(run);
    }
    audit_meta(
        &mut *conn,
        meta,
        AuditEntry {
            action: "procurement.supplier.created",
            object_type: "supplier",
            object_id: Some(id.as_uuid()),
            reason: None,
            changes,
        },
    )
    .await?;
    Ok(supplier)
}

impl ProcurementStore for PgDirectory {
    async fn create_supplier(&self, meta: &CommandMeta, new: &NewSupplier) -> AppResult<Supplier> {
        const SCOPE: &str = "procurement.supplier.create";
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(supplier) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(supplier);
        }
        let supplier = insert_supplier(&mut tx, meta, new, true, None).await?;
        complete(&mut tx, meta, SCOPE, &supplier).await?;
        tx.commit().await.map_err(db)?;
        Ok(supplier)
    }

    async fn update_supplier(
        &self,
        meta: &CommandMeta,
        id: SupplierId,
        expected_version: i32,
        changes: &SupplierChanges,
    ) -> AppResult<Supplier> {
        let user = actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let before = load_supplier(&mut tx, meta.organization_id, id, true)
            .await?
            .ok_or(AppError::NotFound("supplier"))?;
        check_version(before.version, expected_version)?;
        let (blocked, reason) = match &changes.block {
            Some((blocked, reason)) => (*blocked, reason.clone()),
            None => (before.blocked, before.blocked_reason.clone()),
        };
        sqlx::query(
            "UPDATE suppliers SET
                name = COALESCE($3, name),
                payment_terms_days = COALESCE($4, payment_terms_days),
                blocked = $5, blocked_reason = $6,
                active = COALESCE($7, active),
                version = version + 1, updated_by = $8, updated_at = now()
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(meta.organization_id.as_uuid())
        .bind(id.as_uuid())
        .bind(changes.name.as_deref())
        .bind(changes.payment_terms_days)
        .bind(blocked)
        .bind(reason.as_deref())
        .bind(changes.active)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        if let Some(contacts) = &changes.contacts {
            write_contacts(&mut tx, meta.organization_id, id.as_uuid(), contacts).await?;
        }
        let after = load_supplier(&mut tx, meta.organization_id, id, false)
            .await?
            .ok_or_else(|| AppError::internal("supplier vanished"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: if after.blocked && !before.blocked {
                    "procurement.supplier.blocked"
                } else {
                    "procurement.supplier.updated"
                },
                object_type: "supplier",
                object_id: Some(id.as_uuid()),
                reason: after.blocked_reason.as_deref().filter(|_| !before.blocked),
                changes: json!({"before": supplier_audit(&before), "after": supplier_audit(&after)}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn get_supplier(
        &self,
        organization: OrganizationId,
        id: SupplierId,
    ) -> AppResult<Option<Supplier>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_supplier(&mut conn, organization, id, false).await
    }

    async fn list_suppliers(
        &self,
        organization: OrganizationId,
        filter: &SupplierFilter,
        page: Page,
    ) -> AppResult<Paged<Supplier>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {SUPPLIER_COLUMNS} FROM suppliers
             WHERE organization_id = $1
               AND ($2::boolean IS NULL OR active = $2)
               AND ($3::boolean IS NULL OR blocked = $3)
               AND ($4::uuid IS NULL
                    OR code > (SELECT code FROM suppliers
                               WHERE organization_id = $1 AND id = $4))
               AND ($6::text IS NULL
                    OR (' ' || catalogue_search_text(code || ' ' || name))
                       LIKE '% ' || catalogue_search_text($6) || '%')
             ORDER BY code LIMIT $5"
        )))
        .bind(organization.as_uuid())
        .bind(filter.active)
        .bind(filter.blocked)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .bind(filter.text.as_deref())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows.iter().take(page.limit as usize) {
            let id: Uuid = row.try_get("id").map_err(db)?;
            let contacts = load_contacts(&mut conn, id).await?;
            items.push(supplier_row(row, contacts)?);
        }
        let next_cursor = (rows.len() > page.limit as usize)
            .then(|| items.last().map(|s: &Supplier| s.id.as_uuid()))
            .flatten();
        Ok(Paged { items, next_cursor })
    }

    async fn create_item(
        &self,
        meta: &CommandMeta,
        new: &NewSupplierItem,
    ) -> AppResult<SupplierItem> {
        const SCOPE: &str = "procurement.supplier_item.create";
        let user = actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(item) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(item);
        }
        let item = insert_item(&mut tx, meta, user, new).await?;
        complete(&mut tx, meta, SCOPE, &item).await?;
        tx.commit().await.map_err(db)?;
        Ok(item)
    }

    async fn update_item(
        &self,
        meta: &CommandMeta,
        supplier: SupplierId,
        item: SupplierItemId,
        expected_version: i32,
        changes: &SupplierItemChanges,
    ) -> AppResult<SupplierItem> {
        let user = actor(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ITEM_COLUMNS} FROM supplier_items
             WHERE organization_id = $1 AND supplier_id = $2 AND id = $3 FOR UPDATE"
        )))
        .bind(meta.organization_id.as_uuid())
        .bind(supplier.as_uuid())
        .bind(item.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?
        .ok_or(AppError::NotFound("supplier item"))?;
        let before = item_row(&row)?;
        check_version(before.version, expected_version)?;
        // Reactivating sells through the unit again: it must still be approved for buying.
        if changes.active == Some(true) && !before.active {
            check_purchase_unit(
                &mut tx,
                meta.organization_id,
                before.sku_id,
                &before.unit_code,
            )
            .await?;
        }
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE supplier_items SET
                supplier_item_code = COALESCE($4, supplier_item_code),
                preferred = COALESCE($5, preferred),
                active = COALESCE($6, active),
                version = version + 1, updated_by = $7, updated_at = now()
             WHERE organization_id = $1 AND supplier_id = $2 AND id = $3
             RETURNING {ITEM_COLUMNS}"
        )))
        .bind(meta.organization_id.as_uuid())
        .bind(supplier.as_uuid())
        .bind(item.as_uuid())
        .bind(changes.supplier_item_code.as_deref())
        .bind(changes.preferred)
        .bind(changes.active)
        .bind(user.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(item_conflict)?;
        let after = item_row(&row)?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: "procurement.supplier_item.updated",
                object_type: "supplier_item",
                object_id: Some(item.as_uuid()),
                reason: None,
                changes: json!({"before": item_audit(&before), "after": item_audit(&after)}),
            },
        )
        .await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn list_items(
        &self,
        organization: OrganizationId,
        supplier: SupplierId,
        sku: Option<SkuId>,
        page: Page,
    ) -> AppResult<Paged<SupplierItem>> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {ITEM_COLUMNS} FROM supplier_items
             WHERE organization_id = $1 AND supplier_id = $2
               AND ($3::uuid IS NULL OR sku_id = $3)
               AND ($4::uuid IS NULL OR id > $4)
             ORDER BY id LIMIT $5"
        )))
        .bind(organization.as_uuid())
        .bind(supplier.as_uuid())
        .bind(sku.map(|s| s.as_uuid()))
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let mut items = rows.iter().map(item_row).collect::<AppResult<Vec<_>>>()?;
        let next_cursor = if items.len() > page.limit as usize {
            items.truncate(page.limit as usize);
            items.last().map(|i| i.id.as_uuid())
        } else {
            None
        };
        Ok(Paged { items, next_cursor })
    }

    async fn search_offers(
        &self,
        organization: OrganizationId,
        words: &[String],
        limit: u32,
    ) -> AppResult<Vec<SupplierOffer>> {
        let columns = ITEM_COLUMNS
            .split(", ")
            .map(|c| format!("i.{c}"))
            .collect::<Vec<_>>()
            .join(", ");
        // `strpos`, not LIKE: a typed % or _ is only itself.
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {columns}, s.code AS supplier_code, s.name AS supplier_name
             FROM supplier_items i
             JOIN suppliers s ON s.organization_id = i.organization_id AND s.id = i.supplier_id
             JOIN skus k ON k.organization_id = i.organization_id AND k.id = i.sku_id
             WHERE i.organization_id = $1 AND i.active AND s.active AND NOT s.blocked
               AND k.status = 'approved'
               AND NOT EXISTS (
                   SELECT 1 FROM unnest($2::text[]) AS w
                   WHERE NOT CASE
                       WHEN w ~ '^sku-?[0-9]{{1,18}}$'
                           THEN k.stock_code = substring(w FROM '[0-9]+$')::bigint
                       ELSE strpos(lower(concat_ws(' ', k.display_label, i.supplier_item_code,
                                                   i.unit_code)), w) > 0
                   END)
             ORDER BY starts_with(lower(k.display_label), array_to_string($2, ' ')) DESC,
                      k.display_label, i.unit_code, i.preferred DESC, s.code
             LIMIT $3"
        )))
        .bind(organization.as_uuid())
        .bind(words)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|row| {
                Ok(SupplierOffer {
                    supplier_code: row.try_get("supplier_code").map_err(db)?,
                    supplier_name: row.try_get("supplier_name").map_err(db)?,
                    item: item_row(row)?,
                })
            })
            .collect()
    }
}
