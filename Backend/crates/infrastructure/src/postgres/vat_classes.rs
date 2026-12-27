//! Product VAT classes (migration `20261226000013_vat_classes`, ADR 0021).

use std::collections::BTreeMap;
use std::str::FromStr;

use medina_application::context::CommandMeta;
use medina_application::ports::vat_classes::{
    NewVatClass, UnclassifiedProduct, VatClassFilter, VatClassRecord, VatClassSales, VatClassStore,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::vat_class::{VatClass, VatClassStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{OrganizationId, UserId};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::Date;
use uuid::Uuid;

use super::PgDirectory;
use super::support::{
    AuditEntry, Claim, FOREIGN_KEY_VIOLATION, UNIQUE_VIOLATION, audit_meta, check_version, claim,
    complete, constraint, db,
};

const SELECT: &str = "SELECT v.id, v.product_id, p.display_label AS product_name, v.vat_class,
        v.hs_code, v.kra_item_code, v.reason, v.valid_from, v.status, v.proposed_by,
        pu.display_name AS proposed_by_name, v.proposed_at, v.decided_by,
        du.display_name AS decided_by_name, v.decided_at, v.decision_note, v.version
     FROM product_vat_classes v
     JOIN products p ON p.organization_id = v.organization_id AND p.id = v.product_id
     LEFT JOIN users pu ON pu.id = v.proposed_by
     LEFT JOIN users du ON du.id = v.decided_by
     WHERE v.organization_id = $1";

fn parsed<T: FromStr>(raw: &str, what: &str) -> AppResult<T> {
    raw.parse()
        .map_err(|_| AppError::internal(format!("unknown {what} {raw}")))
}

fn record(r: &PgRow) -> AppResult<VatClassRecord> {
    let class: String = r.try_get("vat_class").map_err(db)?;
    let status: String = r.try_get("status").map_err(db)?;
    Ok(VatClassRecord {
        id: r.try_get("id").map_err(db)?,
        product_id: r.try_get("product_id").map_err(db)?,
        product_name: r.try_get("product_name").map_err(db)?,
        vat_class: parsed(&class, "VAT class")?,
        hs_code: r.try_get("hs_code").map_err(db)?,
        kra_item_code: r.try_get("kra_item_code").map_err(db)?,
        reason: r.try_get("reason").map_err(db)?,
        valid_from: r.try_get("valid_from").map_err(db)?,
        status: parsed(&status, "VAT class status")?,
        proposed_by: UserId::from_uuid(r.try_get("proposed_by").map_err(db)?),
        proposed_by_name: r.try_get("proposed_by_name").map_err(db)?,
        proposed_at: r.try_get("proposed_at").map_err(db)?,
        decided_by: r
            .try_get::<Option<Uuid>, _>("decided_by")
            .map_err(db)?
            .map(UserId::from_uuid),
        decided_by_name: r.try_get("decided_by_name").map_err(db)?,
        decided_at: r.try_get("decided_at").map_err(db)?,
        decision_note: r.try_get("decision_note").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
    })
}

async fn one(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: Uuid,
) -> AppResult<Option<VatClassRecord>> {
    sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} AND v.id = $2")))
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(conn)
        .await
        .map_err(db)?
        .as_ref()
        .map(record)
        .transpose()
}

fn store_db(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((c, n)) if c == UNIQUE_VIOLATION && n == "product_vat_classes_one_proposed" => {
            AppError::Duplicate {
                code: "VAT_CLASS_PENDING",
                message: "a class for this product already waits for a decision".into(),
            }
        }
        Some((c, n)) if c == UNIQUE_VIOLATION && n == "product_vat_classes_one_a_day" => {
            AppError::Duplicate {
                code: "VAT_CLASS_SAME_DAY",
                message: "this product already has an approved class from that date: choose \
                          another date"
                    .into(),
            }
        }
        Some((c, _)) if c == FOREIGN_KEY_VIOLATION => AppError::NotFound("product"),
        Some((_, n)) if n == "product_vat_classes_two_people" => AppError::Precondition {
            code: "SELF_APPROVAL",
            message: "a second person decides a VAT class: not the one who proposed it".into(),
        },
        _ => db(e),
    }
}

/// The approved class of each product on `day`; products without one are left out.
pub(crate) async fn classes_on(
    conn: &mut PgConnection,
    org: OrganizationId,
    products: &[Uuid],
    day: Date,
) -> AppResult<BTreeMap<Uuid, VatClass>> {
    let rows: Vec<(Uuid, Option<String>)> =
        sqlx::query_as("SELECT p, product_vat_class_on($1, p, $3) FROM unnest($2::uuid[]) p")
            .bind(org.as_uuid())
            .bind(products)
            .bind(day)
            .fetch_all(conn)
            .await
            .map_err(db)?;
    rows.into_iter()
        .filter_map(|(p, c)| c.map(|c| (p, c)))
        .map(|(p, c)| Ok((p, parsed(&c, "VAT class")?)))
        .collect()
}

/// Whether the organization refuses to sell or invoice unclassified products.
pub(crate) async fn classes_required(
    conn: &mut PgConnection,
    org: OrganizationId,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT vat_classes_required FROM organization_compliance WHERE organization_id = $1",
    )
    .bind(org.as_uuid())
    .fetch_optional(conn)
    .await
    .map_err(db)?
    .unwrap_or(false))
}

/// Refuses, when classes are required, any product of `products` without an approved class
/// on `day`, naming them.
pub(crate) async fn require_classified(
    conn: &mut PgConnection,
    org: OrganizationId,
    products: &[Uuid],
    day: Date,
) -> AppResult<()> {
    if !classes_required(&mut *conn, org).await? {
        return Ok(());
    }
    let classes = classes_on(&mut *conn, org, products, day).await?;
    let missing: Vec<Uuid> = products
        .iter()
        .filter(|p| !classes.contains_key(p))
        .copied()
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT display_label FROM products WHERE organization_id = $1 AND id = ANY($2)
         ORDER BY display_label",
    )
    .bind(org.as_uuid())
    .bind(&missing)
    .fetch_all(conn)
    .await
    .map_err(db)?;
    Err(AppError::Precondition {
        code: "PRODUCT_NOT_CLASSIFIED",
        message: format!(
            "no approved VAT class for {}: finance proposes one and a second person approves it",
            names.join(", ")
        ),
    })
}

impl VatClassStore for PgDirectory {
    async fn list_vat_classes(
        &self,
        organization: OrganizationId,
        filter: &VatClassFilter,
    ) -> AppResult<Vec<VatClassRecord>> {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "{SELECT} AND ($2::text IS NULL OR v.status = $2)
               AND ($3::uuid IS NULL OR v.product_id = $3)
             ORDER BY v.proposed_at DESC, v.id DESC LIMIT $4"
        )))
        .bind(organization.as_uuid())
        .bind(filter.status.map(|s| s.as_str()))
        .bind(filter.product_id)
        .bind(filter.limit)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?
        .iter()
        .map(record)
        .collect()
    }

    async fn get_vat_class(
        &self,
        organization: OrganizationId,
        id: Uuid,
    ) -> AppResult<Option<VatClassRecord>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        one(&mut conn, organization, id).await
    }

    async fn unclassified_products(
        &self,
        organization: OrganizationId,
        on: Date,
    ) -> AppResult<Vec<UnclassifiedProduct>> {
        let rows = sqlx::query(
            "SELECT p.id, p.display_label,
                    (SELECT v.vat_class FROM product_vat_classes v
                     WHERE v.organization_id = p.organization_id AND v.product_id = p.id
                       AND v.status = 'proposed') AS proposed
             FROM products p
             WHERE p.organization_id = $1 AND p.status = 'approved'
               AND product_vat_class_on(p.organization_id, p.id, $2) IS NULL
             ORDER BY p.display_label, p.id",
        )
        .bind(organization.as_uuid())
        .bind(on)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        rows.iter()
            .map(|r| {
                let proposed: Option<String> = r.try_get("proposed").map_err(db)?;
                Ok(UnclassifiedProduct {
                    product_id: r.try_get("id").map_err(db)?,
                    product_name: r.try_get("display_label").map_err(db)?,
                    proposed: proposed
                        .map(|c| parsed::<VatClass>(&c, "VAT class"))
                        .transpose()?,
                })
            })
            .collect()
    }

    async fn propose_vat_classes(
        &self,
        meta: &CommandMeta,
        proposals: &[NewVatClass],
    ) -> AppResult<Vec<VatClassRecord>> {
        const SCOPE: &str = "finance.vat_class.propose";
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let user = meta
            .actor
            .user_id()
            .ok_or_else(|| AppError::internal("a proposal needs a person"))?;
        let mut out = Vec::with_capacity(proposals.len());
        for p in proposals {
            let id = Uuid::now_v7();
            sqlx::query(
                "INSERT INTO product_vat_classes (id, organization_id, product_id, vat_class,
                     hs_code, kra_item_code, reason, valid_from, proposed_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
            )
            .bind(id)
            .bind(meta.organization_id.as_uuid())
            .bind(p.product_id)
            .bind(p.vat_class.as_str())
            .bind(&p.hs_code)
            .bind(p.kra_item_code.as_deref())
            .bind(&p.reason)
            .bind(p.valid_from)
            .bind(user.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(store_db)?;
            audit_meta(
                &mut tx,
                meta,
                AuditEntry {
                    action: "finance.vat_class.propose",
                    object_type: "product",
                    object_id: Some(p.product_id),
                    reason: Some(&p.reason),
                    changes: json!({
                        "vat_class_id": id, "vat_class": p.vat_class.as_str(),
                        "hs_code": p.hs_code, "kra_item_code": p.kra_item_code,
                        "valid_from": p.valid_from.to_string(),
                    }),
                },
            )
            .await?;
            out.push(
                one(&mut tx, meta.organization_id, id)
                    .await?
                    .ok_or(AppError::NotFound("VAT class"))?,
            );
        }
        complete(&mut tx, meta, SCOPE, &out).await?;
        tx.commit().await.map_err(db)?;
        Ok(out)
    }

    async fn decide_vat_class(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        decision: VatClassStatus,
        note: Option<&str>,
    ) -> AppResult<VatClassRecord> {
        const SCOPE: &str = "finance.vat_class.decide";
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Replay(done) = claim(&mut tx, meta, SCOPE).await? {
            return Ok(done);
        }
        let org = meta.organization_id;
        let current: Option<(i32, String)> = sqlx::query_as(
            "SELECT version, status FROM product_vat_classes
             WHERE organization_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(org.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let (version, status) = current.ok_or(AppError::NotFound("VAT class"))?;
        check_version(version, expected_version)?;
        if status != VatClassStatus::Proposed.as_str() {
            return Err(AppError::Precondition {
                code: "VAT_CLASS_DECIDED",
                message: format!("this class is already {status}"),
            });
        }
        let decider = (decision != VatClassStatus::Withdrawn)
            .then(|| meta.actor.user_id().map(|u| u.as_uuid()))
            .flatten();
        sqlx::query(
            "UPDATE product_vat_classes SET status = $3, decided_by = $4,
                 decided_at = CASE WHEN $4::uuid IS NULL THEN NULL ELSE now() END,
                 decision_note = $5, version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id)
        .bind(decision.as_str())
        .bind(decider)
        .bind(note)
        .execute(&mut *tx)
        .await
        .map_err(store_db)?;
        let after = one(&mut tx, org, id)
            .await?
            .ok_or(AppError::NotFound("VAT class"))?;
        audit_meta(
            &mut tx,
            meta,
            AuditEntry {
                action: match decision {
                    VatClassStatus::Approved => "finance.vat_class.approve",
                    VatClassStatus::Rejected => "finance.vat_class.reject",
                    _ => "finance.vat_class.withdraw",
                },
                object_type: "product",
                object_id: Some(after.product_id),
                reason: note,
                changes: json!({
                    "vat_class_id": id, "vat_class": after.vat_class.as_str(),
                    "valid_from": after.valid_from.to_string(),
                }),
            },
        )
        .await?;
        complete(&mut tx, meta, SCOPE, &after).await?;
        tx.commit().await.map_err(db)?;
        Ok(after)
    }

    async fn sales_by_vat_class(
        &self,
        organization: OrganizationId,
        from: Date,
        to: Date,
    ) -> AppResult<Vec<VatClassSales>> {
        let rows: Vec<(String, i64, String, String, String)> = sqlx::query_as(
            "SELECT l.tax_kind, count(*), sum(l.net)::text, sum(l.vat)::text, sum(l.gross)::text
             FROM sales_invoice_lines l
             JOIN sales_invoices i ON i.id = l.invoice_id
             WHERE i.organization_id = $1 AND i.status = 'issued'
               AND i.invoice_date BETWEEN $2 AND $3
             GROUP BY l.tax_kind ORDER BY l.tax_kind",
        )
        .bind(organization.as_uuid())
        .bind(from)
        .bind(to)
        .fetch_all(&self.pool)
        .await
        .map_err(db)?;
        let money = |s: &str| Decimal::from_str_exact(s).map_err(AppError::internal);
        rows.into_iter()
            .map(|(tax_kind, lines, net, vat, gross)| {
                Ok(VatClassSales {
                    tax_kind,
                    lines,
                    net: money(&net)?,
                    vat: money(&vat)?,
                    gross: money(&gross)?,
                })
            })
            .collect()
    }
}
