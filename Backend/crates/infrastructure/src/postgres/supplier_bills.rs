//! Supplier bills in Postgres (plan `finance` phase 4.1): drafts replaced as a set, steps under
//! a row lock, posting through the ledger with the bill numbered in the same transaction.

use std::str::FromStr;

use medina_application::context::{CommandMeta, Page, Paged};
use medina_application::ports::supplier_bills::{
    Bill, BillChanges, BillFilter, BillHeader, BillLine, BillLineInput, BillStep, BillSummary,
    NewBill, ReceiptLineFacts, SupplierBillStore, Worked,
};
use medina_application::{AppError, AppResult};
use medina_domain::finance::bill::{BillStatus, LineDecision, MatchStatus};
use medina_domain::finance::entry::{EntryDraft, document_code};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, FinanceEntryId, OrganizationId, SupplierBillId, SupplierId, UserId,
};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use uuid::Uuid;

use super::PgDirectory;
use super::finance::{parse_money, post_in, refused, user};
use super::support::{
    AuditEntry, Claim, UNIQUE_VIOLATION, audit_meta, check_version, claim, complete, constraint, db,
};

fn decimal(row: &PgRow, column: &str) -> AppResult<Option<Decimal>> {
    let text: Option<String> = row.try_get(column).map_err(db)?;
    text.map(|t| Decimal::from_str_exact(&t).map_err(AppError::internal))
        .transpose()
}

fn parse_enum<T: FromStr>(text: &str) -> AppResult<T> {
    T::from_str(text).map_err(|_| AppError::internal(format!("unknown stored value {text}")))
}

/// Database refusals as business codes.
fn bill_refused(e: sqlx::Error) -> AppError {
    match constraint(&e) {
        Some((state, c)) if state == UNIQUE_VIOLATION && c == "supplier_bills_invoice_once" => {
            AppError::Duplicate {
                code: "DUPLICATE_SUPPLIER_INVOICE",
                message: "this supplier invoice is already on a bill".into(),
            }
        }
        Some((state, c)) if state == UNIQUE_VIOLATION && c == "supplier_bill_lines_billed_once" => {
            AppError::Duplicate {
                code: "BILLED_ALREADY",
                message: "a receipt line went on another bill meanwhile: reload the receipts"
                    .into(),
            }
        }
        Some((_, c)) if c == "supplier_bills_four_eyes" => AppError::SelfApproval,
        Some((_, c)) if c == "supplier_bills_fixed" || c == "supplier_bill_lines_fixed" => {
            AppError::InvalidState("the bill can't change in its current status".into())
        }
        _ => refused(e, "supplier, site or receipt"),
    }
}

const FACTS: &str = "
    SELECT gr.id AS goods_receipt_id, gr.number AS receipt_number, grl.line_no AS receipt_line_no,
           gr.received_on, gr.supplier_document, gr.branch_id, b.name AS branch_name,
           po.id AS purchase_order_id, po.number AS order_number, pol.line_no AS order_line_no,
           pol.sku_id, s.display_label AS sku_name, pol.unit_code, pol.quantity AS ordered,
           grl.quantity AS received, grl.bonus_quantity AS bonus,
           pol.unit_price::text AS order_price,
           coalesce(grl.unit_price, pol.unit_price)::text AS receipt_price
    FROM goods_receipts gr
    JOIN purchase_orders po ON po.id = gr.purchase_order_id
    JOIN goods_receipt_lines grl ON grl.goods_receipt_id = gr.id
    JOIN purchase_order_lines pol
      ON pol.purchase_order_id = grl.purchase_order_id AND pol.line_no = grl.order_line_no
    JOIN skus s ON s.id = pol.sku_id
    JOIN branches b ON b.id = gr.branch_id";

fn facts(r: &PgRow, prefix: &str) -> AppResult<ReceiptLineFacts> {
    let col = |c: &str| format!("{prefix}{c}");
    Ok(ReceiptLineFacts {
        goods_receipt_id: r.try_get(col("goods_receipt_id").as_str()).map_err(db)?,
        receipt_number: r.try_get(col("receipt_number").as_str()).map_err(db)?,
        receipt_line_no: r.try_get(col("receipt_line_no").as_str()).map_err(db)?,
        received_on: r.try_get(col("received_on").as_str()).map_err(db)?,
        supplier_document: r.try_get(col("supplier_document").as_str()).map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get(col("branch_id").as_str()).map_err(db)?),
        branch_name: r.try_get(col("branch_name").as_str()).map_err(db)?,
        purchase_order_id: r.try_get(col("purchase_order_id").as_str()).map_err(db)?,
        order_number: r.try_get(col("order_number").as_str()).map_err(db)?,
        order_line_no: r.try_get(col("order_line_no").as_str()).map_err(db)?,
        sku_id: r.try_get(col("sku_id").as_str()).map_err(db)?,
        sku_name: r.try_get(col("sku_name").as_str()).map_err(db)?,
        unit_code: r.try_get(col("unit_code").as_str()).map_err(db)?,
        ordered: r.try_get(col("ordered").as_str()).map_err(db)?,
        received: r.try_get(col("received").as_str()).map_err(db)?,
        bonus: r.try_get(col("bonus").as_str()).map_err(db)?,
        order_price: decimal(r, &col("order_price"))?,
        receipt_price: decimal(r, &col("receipt_price"))?,
    })
}

async fn unbilled_in(
    conn: &mut PgConnection,
    org: OrganizationId,
    supplier: SupplierId,
    receipts: Option<&[Uuid]>,
) -> AppResult<Vec<ReceiptLineFacts>> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{FACTS}
         WHERE gr.organization_id = $1 AND po.supplier_id = $2 AND gr.status = 'posted'
           AND grl.quantity > 0
           AND NOT EXISTS (SELECT 1 FROM inventory_postings r
                           WHERE r.reverses_posting_id = gr.posting_id)
           AND NOT EXISTS (SELECT 1 FROM supplier_bill_lines bl
                           WHERE bl.goods_receipt_id = grl.goods_receipt_id
                             AND bl.receipt_line_no = grl.line_no AND NOT bl.released)
           AND ($3::uuid[] IS NULL OR gr.id = ANY($3))
         ORDER BY gr.number, grl.line_no"
    )))
    .bind(org.as_uuid())
    .bind(supplier.as_uuid())
    .bind(receipts.map(<[Uuid]>::to_vec))
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?;
    rows.iter().map(|r| facts(r, "")).collect()
}

async fn insert_lines(
    conn: &mut PgConnection,
    org: OrganizationId,
    bill: SupplierBillId,
    lines: &[BillLineInput],
) -> AppResult<()> {
    for (i, l) in lines.iter().enumerate() {
        let f = &l.facts;
        sqlx::query(
            "INSERT INTO supplier_bill_lines
                 (bill_id, line_no, organization_id, goods_receipt_id, receipt_line_no,
                  purchase_order_id, order_line_no, sku_id, ordered_quantity, received_quantity,
                  bonus_quantity, order_price, receipt_price, quantity, unit_price, tax_code,
                  decision, decision_note)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12::numeric, $13::numeric,
                     $14, $15::numeric, $16, $17::supplier_bill_decision, $18)",
        )
        .bind(bill.as_uuid())
        .bind(i16::try_from(i + 1).map_err(AppError::internal)?)
        .bind(org.as_uuid())
        .bind(f.goods_receipt_id)
        .bind(f.receipt_line_no)
        .bind(f.purchase_order_id)
        .bind(f.order_line_no)
        .bind(f.sku_id)
        .bind(f.ordered)
        .bind(f.received)
        .bind(f.bonus)
        .bind(f.order_price.map(|d| d.to_string()))
        .bind(f.receipt_price.map(|d| d.to_string()))
        .bind(l.quantity)
        .bind(l.unit_price.to_string())
        .bind(&l.tax_code)
        .bind(l.decision.map(LineDecision::as_str))
        .bind(l.decision_note.as_deref())
        .execute(&mut *conn)
        .await
        .map_err(bill_refused)?;
    }
    Ok(())
}

fn worked_json(w: &Worked) -> serde_json::Value {
    json!({
        "match_status": w.match_status.as_str(),
        "exceptions": w.exception_count,
        "goods": w.totals.goods.to_string(),
        "tax": w.totals.tax.to_string(),
        "total": w.totals.total.to_string(),
    })
}

async fn audit_bill(
    conn: &mut PgConnection,
    meta: &CommandMeta,
    action: &'static str,
    id: SupplierBillId,
    reason: Option<&str>,
    changes: serde_json::Value,
) -> AppResult<()> {
    audit_meta(
        conn,
        meta,
        AuditEntry {
            action,
            object_type: "supplier_bill",
            object_id: Some(id.as_uuid()),
            reason,
            changes,
        },
    )
    .await
}

const BILL: &str = "
    SELECT sb.*, sb.status::text AS status_text, sb.match_status::text AS match_text,
           sb.goods_total::text AS goods_text, sb.tax_total::text AS tax_text,
           sb.total::text AS total_text, s.code AS supplier_code, s.name AS supplier_name,
           br.name AS branch_name, e.year AS entry_year, e.number AS entry_number,
           (SELECT oi.balance_due::text FROM finance_lines fl
            JOIN finance_open_items oi ON oi.line_id = fl.id
            WHERE fl.entry_id = sb.entry_id AND fl.supplier_id = sb.supplier_id
            LIMIT 1) AS balance_text,
           cu.display_name AS created_by_name, uu.display_name AS updated_by_name,
           su.display_name AS submitted_by_name, au.display_name AS approved_by_name,
           pu.display_name AS posted_by_name, xu.display_name AS cancelled_by_name
    FROM supplier_bills sb
    JOIN suppliers s ON s.id = sb.supplier_id
    JOIN branches br ON br.id = sb.branch_id
    LEFT JOIN finance_entries e ON e.id = sb.entry_id
    JOIN users cu ON cu.id = sb.created_by
    JOIN users uu ON uu.id = sb.updated_by
    LEFT JOIN users su ON su.id = sb.submitted_by
    LEFT JOIN users au ON au.id = sb.approved_by
    LEFT JOIN users pu ON pu.id = sb.posted_by
    LEFT JOIN users xu ON xu.id = sb.cancelled_by";

fn money_of(r: &PgRow, column: &str) -> AppResult<medina_domain::finance::money::Money> {
    let text: String = r.try_get(column).map_err(db)?;
    parse_money(&text)
}

async fn load_bill(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SupplierBillId,
) -> AppResult<Option<Bill>> {
    let Some(r) = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{BILL} WHERE sb.organization_id = $1 AND sb.id = $2"
    )))
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    else {
        return Ok(None);
    };
    let lines = sqlx::query(
        "SELECT l.line_no, l.quantity, l.unit_price::text AS billed_price, l.tax_code,
                l.decision::text AS decision, l.decision_note,
                gr.id AS goods_receipt_id, gr.number AS receipt_number,
                l.receipt_line_no, gr.received_on, gr.supplier_document, gr.branch_id,
                b.name AS branch_name, po.id AS purchase_order_id, po.number AS order_number,
                l.order_line_no, l.sku_id, s.display_label AS sku_name, pol.unit_code,
                l.ordered_quantity AS ordered, l.received_quantity AS received,
                l.bonus_quantity AS bonus, l.order_price::text AS order_price,
                l.receipt_price::text AS receipt_price
         FROM supplier_bill_lines l
         JOIN goods_receipts gr ON gr.id = l.goods_receipt_id
         JOIN purchase_orders po ON po.id = l.purchase_order_id
         JOIN purchase_order_lines pol
           ON pol.purchase_order_id = l.purchase_order_id AND pol.line_no = l.order_line_no
         JOIN skus s ON s.id = l.sku_id
         JOIN branches b ON b.id = gr.branch_id
         WHERE l.bill_id = $1
         ORDER BY l.line_no",
    )
    .bind(id.as_uuid())
    .fetch_all(&mut *conn)
    .await
    .map_err(db)?
    .iter()
    .map(|l| {
        let decision: Option<String> = l.try_get("decision").map_err(db)?;
        Ok(BillLine {
            line_no: l.try_get("line_no").map_err(db)?,
            facts: facts(l, "")?,
            quantity: l.try_get("quantity").map_err(db)?,
            unit_price: decimal(l, "billed_price")?.unwrap_or_default().normalize(),
            tax_code: l.try_get("tax_code").map_err(db)?,
            decision: decision.as_deref().map(parse_enum).transpose()?,
            decision_note: l.try_get("decision_note").map_err(db)?,
        })
    })
    .collect::<AppResult<Vec<_>>>()?;
    let status: String = r.try_get("status_text").map_err(db)?;
    let matched: String = r.try_get("match_text").map_err(db)?;
    let year: Option<i16> = r.try_get("year").map_err(db)?;
    let number: Option<i64> = r.try_get("number").map_err(db)?;
    let entry_year: Option<i16> = r.try_get("entry_year").map_err(db)?;
    let entry_number: Option<i64> = r.try_get("entry_number").map_err(db)?;
    let balance: Option<String> = r.try_get("balance_text").map_err(db)?;
    let entry_id: Option<Uuid> = r.try_get("entry_id").map_err(db)?;
    let uid = |c: &str| -> AppResult<Option<UserId>> {
        let v: Option<Uuid> = r.try_get(c).map_err(db)?;
        Ok(v.map(UserId::from_uuid))
    };
    Ok(Some(Bill {
        id,
        code: year
            .zip(number)
            .map(|(y, n)| document_code("BILL", i32::from(y), n)),
        supplier_id: SupplierId::from_uuid(r.try_get("supplier_id").map_err(db)?),
        supplier_code: r.try_get("supplier_code").map_err(db)?,
        supplier_name: r.try_get("supplier_name").map_err(db)?,
        branch_id: BranchId::from_uuid(r.try_get("branch_id").map_err(db)?),
        branch_name: r.try_get("branch_name").map_err(db)?,
        header: BillHeader {
            supplier_invoice: r.try_get("supplier_invoice").map_err(db)?,
            bill_date: r.try_get("bill_date").map_err(db)?,
            due_date: r.try_get("due_date").map_err(db)?,
            notes: r.try_get("notes").map_err(db)?,
        },
        status: parse_enum::<BillStatus>(&status)?,
        match_status: parse_enum::<MatchStatus>(&matched)?,
        exception_count: r.try_get("exception_count").map_err(db)?,
        goods_total: money_of(&r, "goods_text")?,
        tax_total: money_of(&r, "tax_text")?,
        total: money_of(&r, "total_text")?,
        balance_due: balance.map(|b| parse_money(&b)).transpose()?,
        entry_id: entry_id.map(FinanceEntryId::from_uuid),
        entry_code: entry_year
            .zip(entry_number)
            .map(|(y, n)| document_code("JE", i32::from(y), n)),
        created_by: uid("created_by")?.ok_or_else(|| AppError::internal("no maker"))?,
        created_by_name: r.try_get("created_by_name").map_err(db)?,
        created_at: r.try_get("created_at").map_err(db)?,
        updated_by: uid("updated_by")?.ok_or_else(|| AppError::internal("no editor"))?,
        updated_by_name: r.try_get("updated_by_name").map_err(db)?,
        updated_at: r.try_get("updated_at").map_err(db)?,
        submitted_by: uid("submitted_by")?,
        submitted_by_name: r.try_get("submitted_by_name").map_err(db)?,
        submitted_at: r.try_get("submitted_at").map_err(db)?,
        approved_by: uid("approved_by")?,
        approved_by_name: r.try_get("approved_by_name").map_err(db)?,
        approved_at: r.try_get("approved_at").map_err(db)?,
        decision_comment: r.try_get("decision_comment").map_err(db)?,
        posted_by_name: r.try_get("posted_by_name").map_err(db)?,
        posted_at: r.try_get("posted_at").map_err(db)?,
        cancelled_by_name: r.try_get("cancelled_by_name").map_err(db)?,
        cancelled_at: r.try_get("cancelled_at").map_err(db)?,
        cancel_reason: r.try_get("cancel_reason").map_err(db)?,
        version: r.try_get("version").map_err(db)?,
        lines,
    }))
}

async fn must_load(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SupplierBillId,
) -> AppResult<Bill> {
    load_bill(conn, org, id)
        .await?
        .ok_or(AppError::NotFound("supplier bill"))
}

/// Locks the bill and checks the version the caller read.
async fn lock(
    conn: &mut PgConnection,
    org: OrganizationId,
    id: SupplierBillId,
    expected: i32,
) -> AppResult<BillStatus> {
    let row = sqlx::query(
        "SELECT status::text AS status, version FROM supplier_bills
         WHERE organization_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(org.as_uuid())
    .bind(id.as_uuid())
    .fetch_optional(&mut *conn)
    .await
    .map_err(db)?
    .ok_or(AppError::NotFound("supplier bill"))?;
    check_version(row.try_get("version").map_err(db)?, expected)?;
    let status: String = row.try_get("status").map_err(db)?;
    parse_enum(&status)
}

fn wrong_status(status: BillStatus, what: &str) -> AppError {
    AppError::InvalidState(format!(
        "a {} bill can't be {what}",
        status.as_str().replace('_', " ")
    ))
}

impl SupplierBillStore for PgDirectory {
    async fn unbilled_lines(
        &self,
        organization: OrganizationId,
        supplier: SupplierId,
        receipts: Option<&[Uuid]>,
    ) -> AppResult<Vec<ReceiptLineFacts>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        unbilled_in(&mut conn, organization, supplier, receipts).await
    }

    async fn create_bill(&self, meta: &CommandMeta, bill: &NewBill) -> AppResult<Bill> {
        const SCOPE: &str = "finance.bill.create";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let id = match claim::<SupplierBillId>(&mut tx, meta, SCOPE).await? {
            Claim::Replay(id) => id,
            Claim::Fresh => {
                let maker = user(meta)?;
                // Receipts reversed since the service read them leave nothing to bill.
                let receipts: Vec<Uuid> = bill
                    .lines
                    .iter()
                    .map(|l| l.facts.goods_receipt_id)
                    .collect();
                let still = unbilled_in(&mut tx, org, bill.supplier, Some(&receipts)).await?;
                if bill.lines.iter().any(|l| {
                    !still.iter().any(|s| {
                        s.goods_receipt_id == l.facts.goods_receipt_id
                            && s.receipt_line_no == l.facts.receipt_line_no
                    })
                }) {
                    return Err(AppError::Duplicate {
                        code: "BILLED_ALREADY",
                        message:
                            "a receipt line was billed or reversed meanwhile: reload the receipts"
                                .into(),
                    });
                }
                let id = SupplierBillId::new();
                let w = &bill.worked;
                sqlx::query(
                    "INSERT INTO supplier_bills
                         (id, organization_id, supplier_id, branch_id, supplier_invoice, bill_date,
                          due_date, notes, match_status, exception_count, goods_total, tax_total,
                          total, created_by, updated_by)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::supplier_bill_match, $10,
                             $11::numeric, $12::numeric, $13::numeric, $14, $14)",
                )
                .bind(id.as_uuid())
                .bind(org.as_uuid())
                .bind(bill.supplier.as_uuid())
                .bind(bill.branch.as_uuid())
                .bind(bill.header.supplier_invoice.trim())
                .bind(bill.header.bill_date)
                .bind(bill.header.due_date)
                .bind(bill.header.notes.as_deref())
                .bind(w.match_status.as_str())
                .bind(w.exception_count)
                .bind(w.totals.goods.to_string())
                .bind(w.totals.tax.to_string())
                .bind(w.totals.total.to_string())
                .bind(maker.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(bill_refused)?;
                insert_lines(&mut tx, org, id, &bill.lines).await?;
                audit_bill(
                    &mut tx,
                    meta,
                    "finance.bill_created",
                    id,
                    None,
                    json!({
                        "supplier_id": bill.supplier.as_uuid(),
                        "supplier_invoice": bill.header.supplier_invoice,
                        "bill_date": bill.header.bill_date.to_string(),
                        "due_date": bill.header.due_date.to_string(),
                        "receipts": receipts.iter().collect::<std::collections::BTreeSet<_>>(),
                        "lines": bill.lines.len(),
                        "worked": worked_json(w),
                    }),
                )
                .await?;
                complete(&mut tx, meta, SCOPE, &id).await?;
                id
            }
        };
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(bill_refused)?;
        Ok(saved)
    }

    async fn update_bill(
        &self,
        meta: &CommandMeta,
        id: SupplierBillId,
        expected_version: i32,
        changes: &BillChanges,
    ) -> AppResult<Bill> {
        let org = meta.organization_id;
        let editor = user(meta)?;
        let mut tx = self.pool.begin().await.map_err(db)?;
        let status = lock(&mut tx, org, id, expected_version).await?;
        if status != BillStatus::Draft {
            return Err(wrong_status(status, "edited"));
        }
        let before = must_load(&mut tx, org, id).await?;
        let w = &changes.worked;
        sqlx::query(
            "UPDATE supplier_bills
             SET supplier_invoice = $3, bill_date = $4, due_date = $5, notes = $6,
                 match_status = $7::supplier_bill_match, exception_count = $8,
                 goods_total = $9::numeric, tax_total = $10::numeric, total = $11::numeric,
                 updated_by = $12, updated_at = now(), version = version + 1
             WHERE organization_id = $1 AND id = $2",
        )
        .bind(org.as_uuid())
        .bind(id.as_uuid())
        .bind(changes.header.supplier_invoice.trim())
        .bind(changes.header.bill_date)
        .bind(changes.header.due_date)
        .bind(changes.header.notes.as_deref())
        .bind(w.match_status.as_str())
        .bind(w.exception_count)
        .bind(w.totals.goods.to_string())
        .bind(w.totals.tax.to_string())
        .bind(w.totals.total.to_string())
        .bind(editor.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(bill_refused)?;
        sqlx::query("DELETE FROM supplier_bill_lines WHERE bill_id = $1")
            .bind(id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(bill_refused)?;
        insert_lines(&mut tx, org, id, &changes.lines).await?;
        let line_view = |l: &BillLineInput| {
            json!({
                "receipt": l.facts.goods_receipt_id, "receipt_line": l.facts.receipt_line_no,
                "quantity": l.quantity, "unit_price": l.unit_price.to_string(),
                "tax_code": l.tax_code, "decision": l.decision.map(LineDecision::as_str),
                "decision_note": l.decision_note,
            })
        };
        let old_lines: Vec<_> = before
            .lines
            .iter()
            .map(|l| {
                line_view(&BillLineInput {
                    facts: l.facts.clone(),
                    quantity: l.quantity,
                    unit_price: l.unit_price,
                    tax_code: l.tax_code.clone(),
                    decision: l.decision,
                    decision_note: l.decision_note.clone(),
                })
            })
            .collect();
        audit_bill(
            &mut tx,
            meta,
            "finance.bill_updated",
            id,
            None,
            json!({
                "before": {
                    "supplier_invoice": before.header.supplier_invoice,
                    "bill_date": before.header.bill_date.to_string(),
                    "due_date": before.header.due_date.to_string(),
                    "lines": old_lines,
                },
                "after": {
                    "supplier_invoice": changes.header.supplier_invoice,
                    "bill_date": changes.header.bill_date.to_string(),
                    "due_date": changes.header.due_date.to_string(),
                    "lines": changes.lines.iter().map(line_view).collect::<Vec<_>>(),
                },
                "worked": worked_json(w),
            }),
        )
        .await?;
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(bill_refused)?;
        Ok(saved)
    }

    async fn step_bill(
        &self,
        meta: &CommandMeta,
        id: SupplierBillId,
        expected_version: i32,
        step: BillStep<'_>,
    ) -> AppResult<Bill> {
        let scope = match step {
            BillStep::Submit => "finance.bill.submit",
            BillStep::Approve { .. } => "finance.bill.approve",
            BillStep::Reject { .. } => "finance.bill.reject",
            BillStep::Cancel { .. } => "finance.bill.cancel",
        };
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<SupplierBillId>(&mut tx, meta, scope).await? {
            let actor = user(meta)?;
            let status = lock(&mut tx, org, id, expected_version).await?;
            let (sql, action, reason, from): (&str, &str, Option<&str>, &[BillStatus]) = match step
            {
                BillStep::Submit => (
                    "status = 'awaiting_approval', submitted_by = $3, submitted_at = now()",
                    "finance.bill_submitted",
                    None,
                    &[BillStatus::Draft],
                ),
                BillStep::Approve { comment } => (
                    "status = 'approved', approved_by = $3, approved_at = now(),
                         decision_comment = $4",
                    "finance.bill_approved",
                    comment,
                    &[BillStatus::AwaitingApproval],
                ),
                BillStep::Reject { comment } => (
                    "status = 'draft', submitted_by = NULL, submitted_at = NULL,
                         decision_comment = $4",
                    "finance.bill_rejected",
                    Some(comment),
                    &[BillStatus::AwaitingApproval],
                ),
                BillStep::Cancel { reason } => (
                    "status = 'cancelled', cancelled_by = $3, cancelled_at = now(),
                         cancel_reason = $4",
                    "finance.bill_cancelled",
                    Some(reason),
                    &[
                        BillStatus::Draft,
                        BillStatus::AwaitingApproval,
                        BillStatus::Approved,
                    ],
                ),
            };
            if !from.contains(&status) {
                let what = match step {
                    BillStep::Submit => "submitted",
                    BillStep::Approve { .. } => "approved",
                    BillStep::Reject { .. } => "sent back",
                    BillStep::Cancel { .. } => "cancelled",
                };
                return Err(wrong_status(status, what));
            }
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE supplier_bills SET {sql}, version = version + 1
                 WHERE organization_id = $1 AND id = $2"
            )))
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(actor.as_uuid())
            .bind(reason)
            .execute(&mut *tx)
            .await
            .map_err(bill_refused)?;
            if matches!(step, BillStep::Cancel { .. }) {
                sqlx::query("UPDATE supplier_bill_lines SET released = true WHERE bill_id = $1")
                    .bind(id.as_uuid())
                    .execute(&mut *tx)
                    .await
                    .map_err(bill_refused)?;
            }
            audit_bill(
                &mut tx,
                meta,
                action,
                id,
                reason,
                json!({"from": status.as_str()}),
            )
            .await?;
            complete(&mut tx, meta, scope, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(bill_refused)?;
        Ok(saved)
    }

    async fn post_bill(
        &self,
        meta: &CommandMeta,
        id: SupplierBillId,
        expected_version: i32,
        entry: Option<(&EntryDraft, &Worked)>,
    ) -> AppResult<Bill> {
        const SCOPE: &str = "finance.bill.post";
        let org = meta.organization_id;
        let mut tx = self.pool.begin().await.map_err(db)?;
        if let Claim::Fresh = claim::<SupplierBillId>(&mut tx, meta, SCOPE).await? {
            let Some((entry, w)) = entry else {
                return Err(AppError::InvalidState("the bill is already posted".into()));
            };
            let poster = user(meta)?;
            let status = lock(&mut tx, org, id, expected_version).await?;
            if !matches!(status, BillStatus::Draft | BillStatus::Approved) {
                return Err(wrong_status(status, "posted"));
            }
            let entry_id = post_in(&mut tx, meta, entry, None).await?;
            let year = i16::try_from(entry.date.year()).map_err(AppError::internal)?;
            let number: i64 = sqlx::query_scalar("SELECT next_finance_number($1, 'BILL', $2)")
                .bind(org.as_uuid())
                .bind(i32::from(year))
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
            sqlx::query(
                "UPDATE supplier_bills
                 SET status = 'posted', year = $3, number = $4, entry_id = $5, posted_by = $6,
                     posted_at = now(), match_status = $7::supplier_bill_match,
                     exception_count = $8, goods_total = $9::numeric, tax_total = $10::numeric,
                     total = $11::numeric, version = version + 1
                 WHERE organization_id = $1 AND id = $2",
            )
            .bind(org.as_uuid())
            .bind(id.as_uuid())
            .bind(year)
            .bind(number)
            .bind(entry_id.as_uuid())
            .bind(poster.as_uuid())
            .bind(w.match_status.as_str())
            .bind(w.exception_count)
            .bind(w.totals.goods.to_string())
            .bind(w.totals.tax.to_string())
            .bind(w.totals.total.to_string())
            .execute(&mut *tx)
            .await
            .map_err(bill_refused)?;
            audit_bill(
                &mut tx,
                meta,
                "finance.bill_posted",
                id,
                None,
                json!({
                    "code": document_code("BILL", i32::from(year), number),
                    "entry_id": entry_id.as_uuid(),
                    "worked": worked_json(w),
                }),
            )
            .await?;
            complete(&mut tx, meta, SCOPE, &id).await?;
        }
        let saved = must_load(&mut tx, org, id).await?;
        tx.commit().await.map_err(|e| refused(e, "account"))?;
        Ok(saved)
    }

    async fn get_bill(
        &self,
        organization: OrganizationId,
        id: SupplierBillId,
    ) -> AppResult<Option<Bill>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        load_bill(&mut conn, organization, id).await
    }

    async fn list_bills(
        &self,
        organization: OrganizationId,
        filter: &BillFilter,
        page: Page,
    ) -> AppResult<Paged<BillSummary>> {
        let mut conn = self.pool.acquire().await.map_err(db)?;
        let search = filter
            .search
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| {
                format!(
                    "%{}%",
                    q.replace('\\', "\\\\")
                        .replace('%', "\\%")
                        .replace('_', "\\_")
                )
            });
        let rows = sqlx::query(
            "SELECT sb.id, sb.year, sb.number, sb.supplier_id, s.name AS supplier_name,
                    sb.supplier_invoice, br.name AS branch_name, sb.bill_date, sb.due_date,
                    sb.total::text AS total_text, sb.status::text AS status_text,
                    sb.match_status::text AS match_text, sb.exception_count,
                    (SELECT oi.balance_due::text FROM finance_lines fl
                     JOIN finance_open_items oi ON oi.line_id = fl.id
                     WHERE fl.entry_id = sb.entry_id AND fl.supplier_id = sb.supplier_id
                     LIMIT 1) AS balance_text,
                    (SELECT array_agg(DISTINCT gr.number ORDER BY gr.number)
                     FROM supplier_bill_lines l JOIN goods_receipts gr ON gr.id = l.goods_receipt_id
                     WHERE l.bill_id = sb.id) AS receipt_numbers,
                    (SELECT array_agg(DISTINCT po.number ORDER BY po.number)
                     FROM supplier_bill_lines l JOIN purchase_orders po ON po.id = l.purchase_order_id
                     WHERE l.bill_id = sb.id) AS order_numbers
             FROM supplier_bills sb
             JOIN suppliers s ON s.id = sb.supplier_id
             JOIN branches br ON br.id = sb.branch_id
             WHERE sb.organization_id = $1
               AND ($2::uuid IS NULL OR sb.supplier_id = $2)
               AND ($3::text IS NULL OR sb.status::text = $3)
               AND ($4::date IS NULL OR (sb.status = 'posted' AND sb.due_date <= $4
                    AND EXISTS (SELECT 1 FROM finance_lines fl
                                JOIN finance_open_items oi ON oi.line_id = fl.id
                                WHERE fl.entry_id = sb.entry_id AND oi.balance_due > 0)))
               AND (NOT $5 OR (sb.status <> 'cancelled'
                               AND sb.match_status IN ('undecided', 'held', 'disputed')))
               AND ($6::text IS NULL OR sb.supplier_invoice ILIKE $6 OR s.name ILIKE $6
                    OR ('BILL-' || sb.year || '-' || lpad(sb.number::text, 5, '0')) ILIKE $6)
               AND ($7::uuid IS NULL OR (sb.created_at, sb.id) <
                    (SELECT created_at, id FROM supplier_bills
                     WHERE organization_id = $1 AND id = $7))
             ORDER BY sb.created_at DESC, sb.id DESC
             LIMIT $8",
        )
        .bind(organization.as_uuid())
        .bind(filter.supplier.map(|s| s.as_uuid()))
        .bind(filter.status.map(BillStatus::as_str))
        .bind(filter.due_by)
        .bind(filter.exceptions)
        .bind(search)
        .bind(page.after)
        .bind(i64::from(page.limit) + 1)
        .fetch_all(&mut *conn)
        .await
        .map_err(db)?;
        let mut items = rows
            .iter()
            .map(|r| {
                let year: Option<i16> = r.try_get("year").map_err(db)?;
                let number: Option<i64> = r.try_get("number").map_err(db)?;
                let status: String = r.try_get("status_text").map_err(db)?;
                let matched: String = r.try_get("match_text").map_err(db)?;
                let balance: Option<String> = r.try_get("balance_text").map_err(db)?;
                let receipts: Option<Vec<i64>> = r.try_get("receipt_numbers").map_err(db)?;
                let orders: Option<Vec<i64>> = r.try_get("order_numbers").map_err(db)?;
                Ok(BillSummary {
                    id: SupplierBillId::from_uuid(r.try_get("id").map_err(db)?),
                    code: year
                        .zip(number)
                        .map(|(y, n)| document_code("BILL", i32::from(y), n)),
                    supplier_id: SupplierId::from_uuid(r.try_get("supplier_id").map_err(db)?),
                    supplier_name: r.try_get("supplier_name").map_err(db)?,
                    supplier_invoice: r.try_get("supplier_invoice").map_err(db)?,
                    branch_name: r.try_get("branch_name").map_err(db)?,
                    receipt_numbers: receipts.unwrap_or_default(),
                    order_numbers: orders.unwrap_or_default(),
                    bill_date: r.try_get("bill_date").map_err(db)?,
                    due_date: r.try_get("due_date").map_err(db)?,
                    total: money_of(r, "total_text")?,
                    balance_due: balance.map(|b| parse_money(&b)).transpose()?,
                    status: parse_enum(&status)?,
                    match_status: parse_enum(&matched)?,
                    exception_count: r.try_get("exception_count").map_err(db)?,
                })
            })
            .collect::<AppResult<Vec<_>>>()?;
        let more = items.len() > page.limit as usize;
        items.truncate(page.limit as usize);
        Ok(Paged {
            next_cursor: more.then(|| items.last().map(|i| i.id.as_uuid())).flatten(),
            items,
        })
    }
}
