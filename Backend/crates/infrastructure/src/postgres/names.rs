//! Names for what procurement records point at. Every query is scoped to the organization,
//! so an ID from another organization is simply not named.

use std::collections::HashMap;

use medina_application::AppResult;
use medina_application::ports::names::{
    CodeName, NameRequest, NameStore, Names, OrderName, SkuName,
};
use medina_domain::catalogue::naming::StockCode;
use medina_domain::shared::ids::{
    LocationId, OrganizationId, PurchaseOrderId, SkuId, SupplierId, UserId,
};
use sqlx::Row;
use uuid::Uuid;

use super::PgDirectory;
use super::support::db;

fn uuids<T: Copy>(ids: impl IntoIterator<Item = T>, f: impl Fn(T) -> Uuid) -> Vec<Uuid> {
    ids.into_iter().map(f).collect()
}

impl NameStore for PgDirectory {
    async fn names(&self, organization: OrganizationId, request: &NameRequest) -> AppResult<Names> {
        let org = organization.as_uuid();
        let mut names = Names::default();
        let mut conn = self.pool.acquire().await.map_err(db)?;

        if !request.orders.is_empty() {
            let rows = sqlx::query(
                "SELECT id, number, supplier_id FROM purchase_orders
                 WHERE organization_id = $1 AND id = ANY($2)",
            )
            .bind(org)
            .bind(uuids(request.orders.iter().copied(), |o| o.as_uuid()))
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?;
            for row in rows {
                names.orders.insert(
                    PurchaseOrderId::from_uuid(row.try_get("id").map_err(db)?),
                    OrderName {
                        number: row.try_get("number").map_err(db)?,
                        supplier_id: SupplierId::from_uuid(row.try_get("supplier_id").map_err(db)?),
                    },
                );
            }
        }

        // A receipt shows its order's supplier.
        let suppliers: Vec<Uuid> = request
            .suppliers
            .iter()
            .copied()
            .chain(names.orders.values().map(|o| o.supplier_id))
            .map(|s| s.as_uuid())
            .collect();
        if !suppliers.is_empty() {
            names.suppliers = code_names(
                &mut conn,
                "SELECT id, code, name FROM suppliers WHERE organization_id = $1 AND id = ANY($2)",
                org,
                suppliers,
            )
            .await?
            .into_iter()
            .map(|(id, n)| (SupplierId::from_uuid(id), n))
            .collect();
        }

        if !request.locations.is_empty() {
            names.locations = code_names(
                &mut conn,
                "SELECT id, code, name FROM locations WHERE organization_id = $1 AND id = ANY($2)",
                org,
                uuids(request.locations.iter().copied(), |l| l.as_uuid()),
            )
            .await?
            .into_iter()
            .map(|(id, n)| (LocationId::from_uuid(id), n))
            .collect();
        }

        if !request.users.is_empty() {
            // Users are shared across organizations; only members of this one are named.
            let rows = sqlx::query(
                "SELECT u.id, u.display_name FROM users u
                 JOIN memberships m ON m.user_id = u.id AND m.organization_id = $1
                 WHERE u.id = ANY($2)",
            )
            .bind(org)
            .bind(uuids(request.users.iter().copied(), |u| u.as_uuid()))
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?;
            for row in rows {
                names.users.insert(
                    UserId::from_uuid(row.try_get("id").map_err(db)?),
                    row.try_get("display_name").map_err(db)?,
                );
            }
        }

        if !request.skus.is_empty() {
            let rows = sqlx::query(
                "SELECT id, stock_code, display_label FROM skus
                 WHERE organization_id = $1 AND id = ANY($2)",
            )
            .bind(org)
            .bind(uuids(request.skus.iter().copied(), |s| s.as_uuid()))
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?;
            for row in rows {
                let sequence: i64 = row.try_get("stock_code").map_err(db)?;
                let stock_code = u64::try_from(sequence)
                    .ok()
                    .and_then(|n| StockCode::from_sequence(n).ok())
                    .ok_or_else(|| {
                        medina_application::AppError::internal(format!(
                            "stock code {sequence} out of range"
                        ))
                    })?;
                names.skus.insert(
                    SkuId::from_uuid(row.try_get("id").map_err(db)?),
                    SkuName {
                        stock_code,
                        display_label: row.try_get("display_label").map_err(db)?,
                    },
                );
            }
        }

        Ok(names)
    }
}

async fn code_names(
    conn: &mut sqlx::PgConnection,
    sql: &'static str,
    org: Uuid,
    ids: Vec<Uuid>,
) -> AppResult<HashMap<Uuid, CodeName>> {
    let rows = sqlx::query(sql)
        .bind(org)
        .bind(ids)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
    rows.into_iter()
        .map(|row| {
            Ok((
                row.try_get("id").map_err(db)?,
                CodeName {
                    code: row.try_get("code").map_err(db)?,
                    name: row.try_get("name").map_err(db)?,
                },
            ))
        })
        .collect()
}
