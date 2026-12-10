//! Payables reads in Postgres (plan `finance` phase 4.4; design P4): ageing and open items from
//! `finance_open_items` on accounts of kind `payable`.

use medina_application::ports::payables::{AgeingRow, OpenItem, PayablesStore};
use medina_application::{AppError, AppResult};
use medina_domain::finance::entry::document_code;
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{FinanceEntryId, OrganizationId, SupplierId};
use sqlx::Row;
use sqlx::postgres::PgRow;
use time::Date;

use super::PgDirectory;
use super::finance::parse_money;
use super::support::db;

fn money_of(r: &PgRow, column: &str) -> AppResult<Money> {
    let text: String = r.try_get(column).map_err(db)?;
    parse_money(&text)
}

fn band(as_of: &str, from: i32, to: Option<i32>) -> String {
    match to {
        Some(to) => format!(
            "coalesce(sum(balance_due) FILTER (WHERE side = 'credit' AND {as_of} - due BETWEEN {from} AND {to}), 0)::text"
        ),
        None => format!(
            "coalesce(sum(balance_due) FILTER (WHERE side = 'credit' AND {as_of} - due > {from}), 0)::text"
        ),
    }
}

impl PayablesStore for PgDirectory {
    async fn ageing(&self, organization: OrganizationId, as_of: Date) -> AppResult<Vec<AgeingRow>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let sql = format!(
            "WITH items AS (
                SELECT oi.supplier_id, oi.side, oi.balance_due,
                       coalesce(oi.due_date, oi.entry_date) AS due
                FROM finance_open_items oi
                JOIN finance_accounts a ON a.id = oi.account_id
                WHERE oi.organization_id = $1 AND a.kind::text = 'payable'
                  AND oi.supplier_id IS NOT NULL AND oi.balance_due > 0
             )
             SELECT s.id, s.code, s.name,
                    coalesce(sum(balance_due) FILTER (WHERE side = 'credit' AND due >= $2), 0)::text
                        AS not_due,
                    {} AS d30, {} AS d60, {} AS d90, {} AS d90plus,
                    coalesce(sum(balance_due) FILTER (WHERE side = 'debit'), 0)::text AS unallocated,
                    (coalesce(sum(balance_due) FILTER (WHERE side = 'credit'), 0)
                     - coalesce(sum(balance_due) FILTER (WHERE side = 'debit'), 0))::text AS balance
             FROM items JOIN suppliers s ON s.id = items.supplier_id
             GROUP BY s.id, s.code, s.name
             ORDER BY s.name, s.id",
            band("$2", 1, Some(30)),
            band("$2", 31, Some(60)),
            band("$2", 61, Some(90)),
            band("$2", 90, None),
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(organization.as_uuid())
            .bind(as_of)
            .fetch_all(&mut *conn)
            .await
            .map_err(db)?
            .iter()
            .map(|r| {
                let balance: String = r.try_get("balance").map_err(db)?;
                Ok(AgeingRow {
                    supplier_id: SupplierId::from_uuid(r.try_get("id").map_err(db)?),
                    supplier_code: r.try_get("code").map_err(db)?,
                    supplier_name: r.try_get("name").map_err(db)?,
                    not_due: money_of(r, "not_due")?,
                    days_1_30: money_of(r, "d30")?,
                    days_31_60: money_of(r, "d60")?,
                    days_61_90: money_of(r, "d90")?,
                    over_90: money_of(r, "d90plus")?,
                    unallocated: money_of(r, "unallocated")?,
                    balance: Decimal::from_str_exact(&balance).map_err(AppError::internal)?,
                })
            })
            .collect()
    }

    async fn open_items(
        &self,
        organization: OrganizationId,
        supplier: SupplierId,
    ) -> AppResult<Option<(String, String, Vec<OpenItem>)>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let Some(s) =
            sqlx::query("SELECT code, name FROM suppliers WHERE organization_id = $1 AND id = $2")
                .bind(organization.as_uuid())
                .bind(supplier.as_uuid())
                .fetch_optional(&mut *conn)
                .await
                .map_err(db)?
        else {
            return Ok(None);
        };
        let items = sqlx::query(
            "SELECT fl.entry_id, e.year, e.number, oi.entry_date, oi.due_date, oi.side,
                    oi.amount::text AS amount_text, oi.balance_due::text AS balance_text,
                    fl.description, sb.year AS bill_year, sb.number AS bill_number,
                    sb.supplier_invoice
             FROM finance_open_items oi
             JOIN finance_accounts a ON a.id = oi.account_id
             JOIN finance_lines fl ON fl.id = oi.line_id
             JOIN finance_entries e ON e.id = fl.entry_id
             LEFT JOIN supplier_bills sb ON sb.entry_id = e.id
             WHERE oi.organization_id = $1 AND oi.supplier_id = $2 AND a.kind::text = 'payable'
               AND oi.balance_due > 0
             ORDER BY coalesce(oi.due_date, oi.entry_date), e.year, e.number",
        )
        .bind(organization.as_uuid())
        .bind(supplier.as_uuid())
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?
        .iter()
        .map(|r| {
            let year: i16 = r.try_get("year").map_err(db)?;
            let number: i64 = r.try_get("number").map_err(db)?;
            let side: String = r.try_get("side").map_err(db)?;
            let bill_year: Option<i16> = r.try_get("bill_year").map_err(db)?;
            let bill_number: Option<i64> = r.try_get("bill_number").map_err(db)?;
            let description: Option<String> = r.try_get("description").map_err(db)?;
            Ok(OpenItem {
                entry_id: FinanceEntryId::from_uuid(r.try_get("entry_id").map_err(db)?),
                entry_code: document_code("JE", i32::from(year), number),
                entry_date: r.try_get("entry_date").map_err(db)?,
                due_date: r.try_get("due_date").map_err(db)?,
                kind: if side == "credit" { "bill" } else { "payment" }.to_owned(),
                reference: bill_year
                    .zip(bill_number)
                    .map(|(y, n)| document_code("BILL", i32::from(y), n))
                    .or(description),
                supplier_invoice: r.try_get("supplier_invoice").map_err(db)?,
                amount: money_of(r, "amount_text")?,
                balance_due: money_of(r, "balance_text")?,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
        Ok(Some((
            s.try_get("code").map_err(db)?,
            s.try_get("name").map_err(db)?,
            items,
        )))
    }
}
