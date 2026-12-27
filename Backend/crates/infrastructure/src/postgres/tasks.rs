//! My Tasks reads (plan `sales-customers`, phase 4): one query per kind of document, each
//! reading the module's own tables for what waits for a decision and what a person decided.
//! Nothing here decides access; the application keeps what the caller may decide.

use medina_application::AppResult;
use medina_application::ports::tasks::{
    CreditTaskReach, OrderExceptionReach, StakePart, TaskDecision, TaskRow, TaskStore, TaskType,
};
use medina_domain::shared::ids::{BranchId, OrganizationId, UserId};
use sqlx::Row;
use sqlx::postgres::PgRow;
use time::OffsetDateTime;
use uuid::Uuid;

use super::PgDirectory;
use super::support::db;

/// At most this many waiting documents of one kind are read: the inbox is a work queue.
const WAITING_CAP: i64 = 500;

fn site_ids(sites: Option<&[BranchId]>) -> Option<Vec<Uuid>> {
    sites.map(|s| s.iter().map(|b| b.as_uuid()).collect())
}
/// At most this many decisions of one kind are read for the Done view.
const DONE_CAP: i64 = 500;

fn user(row: &PgRow, column: &str) -> AppResult<Option<UserId>> {
    let id: Option<Uuid> = row.try_get(column).map_err(db)?;
    Ok(id.map(UserId::from_uuid))
}

fn makers(row: &PgRow, columns: &[&str]) -> AppResult<Vec<UserId>> {
    let mut out = Vec::with_capacity(columns.len());
    for c in columns {
        if let Some(u) = user(row, c)?
            && !out.contains(&u)
        {
            out.push(u);
        }
    }
    Ok(out)
}

fn branch(row: &PgRow) -> AppResult<(Option<BranchId>, Option<String>)> {
    let id: Option<Uuid> = row.try_get("branch_id").map_err(db)?;
    let name: Option<String> = row.try_get("branch_name").map_err(db)?;
    Ok((id.map(BranchId::from_uuid), name))
}

/// The common columns every query selects: `id`, `requested_by`, `requested_by_name`,
/// `requested_at`, `branch_id`, `branch_name`, and for the Done view `decided_at`.
fn base(row: &PgRow, task_type: TaskType, title: String) -> AppResult<TaskRow> {
    let (branch_id, branch_name) = branch(row)?;
    Ok(TaskRow {
        task_type,
        document_id: row.try_get("id").map_err(db)?,
        line_no: None,
        number: None,
        title,
        collection: None,
        agreement_id: None,
        agreement_new: false,
        requested_by: user(row, "requested_by")?,
        requested_by_name: row.try_get("requested_by_name").map_err(db)?,
        requested_at: row.try_get("requested_at").map_err(db)?,
        branch_id,
        branch_name,
        makers: Vec::new(),
        stake: Vec::new(),
        decision: None,
        decided_at: None,
    })
}

fn decided_at(row: &PgRow) -> AppResult<Option<OffsetDateTime>> {
    row.try_get("decided_at").map_err(db)
}

// ---------------------------------------------------------------------------------------
// Price changes and agreement requests
// ---------------------------------------------------------------------------------------

/// `$1` organization; the caller adds the status or decider condition and the order.
const PRICE_CHANGES: &str = "
    SELECT c.id, c.number::bigint AS number, c.created_by, c.updated_by, c.submitted_by,
           c.submitted_by AS requested_by, u.display_name AS requested_by_name,
           c.submitted_at AS requested_at, c.status::text AS status, c.decided_at,
           l.kind, l.name AS list_name, l.id AS list_id,
           l.agreement_number::bigint AS agreement_number,
           COALESCE(l.branch_id, l.selling_branch_id) AS branch_id, b.name AS branch_name,
           cu.name AS customer_name,
           NOT EXISTS (SELECT 1 FROM price_changes p
                       WHERE p.organization_id = c.organization_id
                         AND p.price_list_id = c.price_list_id AND p.number < c.number)
               AS first_request,
           (SELECT count(*) FROM price_change_lines x WHERE x.price_change_id = c.id)
               AS line_count
    FROM price_changes c
    JOIN price_lists l ON l.organization_id = c.organization_id AND l.id = c.price_list_id
    LEFT JOIN branches b
           ON b.organization_id = l.organization_id
          AND b.id = COALESCE(l.branch_id, l.selling_branch_id)
    LEFT JOIN customers cu ON cu.organization_id = l.organization_id AND cu.id = l.customer_id
    LEFT JOIN users u ON u.id = c.submitted_by
    WHERE c.organization_id = $1";

fn price_change_row(row: &PgRow) -> AppResult<TaskRow> {
    let kind: String = row.try_get("kind").map_err(db)?;
    let agreement = kind == "customer";
    let customer: Option<String> = row.try_get("customer_name").map_err(db)?;
    let list_name: String = row.try_get("list_name").map_err(db)?;
    let title = if agreement {
        customer.clone().unwrap_or_default()
    } else {
        list_name
    };
    let task_type = if agreement {
        TaskType::PriceAgreement
    } else {
        TaskType::PriceChange
    };
    let mut t = base(row, task_type, title)?;
    t.number = if agreement {
        row.try_get("agreement_number").map_err(db)?
    } else {
        row.try_get("number").map_err(db)?
    };
    if agreement {
        t.agreement_id = Some(row.try_get("list_id").map_err(db)?);
        t.agreement_new = row.try_get("first_request").map_err(db)?;
    }
    t.makers = makers(row, &["created_by", "updated_by", "submitted_by"])?;
    t.stake.push(StakePart::Lines {
        count: row.try_get("line_count").map_err(db)?,
    });
    if let Some(name) = customer.filter(|_| agreement) {
        t.stake.push(StakePart::Party { name });
    }
    let status: String = row.try_get("status").map_err(db)?;
    t.decision = match status.as_str() {
        "approved" => Some(TaskDecision::Approved),
        "rejected" => Some(TaskDecision::Rejected),
        _ => None,
    };
    if t.decision.is_some() {
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

/// The price change id a price agreement task opens (its own document id is the request).
/// Kept on the row as `document_id`; the agreement as `agreement_id`.
async fn price_changes(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows =
        match decided {
            None => sqlx::query(sqlx::AssertSqlSafe(format!(
                "{PRICE_CHANGES} AND c.status = 'submitted' ORDER BY c.submitted_at, c.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await,
            Some((by, since)) => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "{PRICE_CHANGES} AND c.decided_by = $2 AND c.status IN ('approved', 'rejected')
                   AND c.decided_at >= $3
                 ORDER BY c.decided_at DESC, c.id LIMIT $4"
                )))
                .bind(org.as_uuid())
                .bind(by.as_uuid())
                .bind(since)
                .bind(DONE_CAP)
                .fetch_all(&store.pool)
                .await
            }
        }
        .map_err(db)?;
    rows.iter().map(price_change_row).collect()
}

// ---------------------------------------------------------------------------------------
// Credit limit requests
// ---------------------------------------------------------------------------------------

const CREDIT: &str = "
    SELECT r.id, r.number::bigint AS number, r.requested_by, u.display_name AS requested_by_name,
           r.requested_at, r.status::text AS status, r.decided_at,
           r.current_limit::text AS current_limit, r.requested_limit::text AS requested_limit,
           cu.code AS customer_code, cu.name AS customer_name,
           cu.home_branch_id AS branch_id, b.name AS branch_name
    FROM credit_limit_requests r
    JOIN customers cu ON cu.organization_id = r.organization_id AND cu.id = r.customer_id
    LEFT JOIN branches b ON b.organization_id = cu.organization_id AND b.id = cu.home_branch_id
    LEFT JOIN users u ON u.id = r.requested_by
    WHERE r.organization_id = $1";

fn credit_row(row: &PgRow) -> AppResult<TaskRow> {
    let code: String = row.try_get("customer_code").map_err(db)?;
    let name: String = row.try_get("customer_name").map_err(db)?;
    let mut t = base(row, TaskType::CreditLimit, format!("{code} {name}"))?;
    t.number = row.try_get("number").map_err(db)?;
    t.makers = makers(row, &["requested_by"])?;
    t.stake.push(StakePart::LimitChange {
        from: row.try_get("current_limit").map_err(db)?,
        to: row.try_get("requested_limit").map_err(db)?,
    });
    let status: String = row.try_get("status").map_err(db)?;
    t.decision = match status.as_str() {
        "approved" => Some(TaskDecision::Approved),
        "rejected" => Some(TaskDecision::Rejected),
        _ => None,
    };
    if t.decision.is_some() {
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

async fn credit_requests(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{CREDIT} AND r.status = 'submitted' ORDER BY r.requested_at, r.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{CREDIT} AND r.decided_by = $2 AND r.status IN ('approved', 'rejected')
                   AND r.decided_at >= $3
                 ORDER BY r.decided_at DESC, r.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter().map(credit_row).collect()
}

// ---------------------------------------------------------------------------------------
// Transfers
// ---------------------------------------------------------------------------------------

const TRANSFERS: &str = "
    SELECT t.id, t.number::bigint AS number, t.created_by, t.updated_by, t.submitted_by,
           t.submitted_by AS requested_by, u.display_name AS requested_by_name,
           t.submitted_at AS requested_at, t.status::text AS status, t.decided_at,
           t.from_branch_id AS branch_id, f.name AS branch_name, d.name AS to_name,
           (SELECT count(*) FROM transfer_lines x WHERE x.transfer_id = t.id) AS line_count
    FROM transfers t
    JOIN branches f ON f.organization_id = t.organization_id AND f.id = t.from_branch_id
    JOIN branches d ON d.organization_id = t.organization_id AND d.id = t.to_branch_id
    LEFT JOIN users u ON u.id = t.submitted_by
    WHERE t.organization_id = $1";

fn transfer_row(row: &PgRow) -> AppResult<TaskRow> {
    let from: String = row.try_get("branch_name").map_err(db)?;
    let to: String = row.try_get("to_name").map_err(db)?;
    let mut t = base(row, TaskType::Transfer, format!("{from} → {to}"))?;
    t.number = row.try_get("number").map_err(db)?;
    t.makers = makers(row, &["created_by", "updated_by", "submitted_by"])?;
    t.stake.push(StakePart::Lines {
        count: row.try_get("line_count").map_err(db)?,
    });
    t.stake.push(StakePart::Route { from, to });
    let status: String = row.try_get("status").map_err(db)?;
    t.decision = match status.as_str() {
        "submitted" | "draft" => None,
        "rejected" => Some(TaskDecision::Rejected),
        // Approved, and whatever followed the approval (dispatch, receipt, cancellation).
        _ => Some(TaskDecision::Approved),
    };
    if t.decision.is_some() {
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

/// `sites` limits waiting transfers to the supplying sites the caller decides at (`None`:
/// every site), before the bound.
async fn transfers(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
    sites: Option<&[BranchId]>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{TRANSFERS} AND t.status = 'submitted'
                   AND ($3::uuid[] IS NULL OR t.from_branch_id = ANY($3))
                 ORDER BY t.submitted_at, t.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .bind(site_ids(sites))
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{TRANSFERS} AND t.decided_by = $2 AND t.decided_at >= $3
                   AND t.status NOT IN ('draft', 'submitted')
                 ORDER BY t.decided_at DESC, t.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter().map(transfer_row).collect()
}

// ---------------------------------------------------------------------------------------
// Stock counts
// ---------------------------------------------------------------------------------------

const STOCK_COUNTS: &str = "
    SELECT c.id, c.number::bigint AS number, c.reference, c.submitted_by,
           c.submitted_by AS requested_by, u.display_name AS requested_by_name,
           c.submitted_at AS requested_at, c.status::text AS status,
           COALESCE(c.approved_at, c.cancelled_at) AS decided_at,
           c.branch_id, b.name AS branch_name,
           (SELECT count(*) FROM stock_count_lines l WHERE l.count_id = c.id) AS line_count,
           ARRAY(SELECT DISTINCT h.counted_by FROM stock_count_line_counts h
                 WHERE h.count_id = c.id) AS counters
    FROM stock_counts c
    JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.branch_id
    LEFT JOIN users u ON u.id = c.submitted_by
    WHERE c.organization_id = $1";

fn stock_count_row(row: &PgRow) -> AppResult<TaskRow> {
    let reference: String = row.try_get("reference").map_err(db)?;
    let mut t = base(row, TaskType::StockCount, reference)?;
    t.number = row.try_get("number").map_err(db)?;
    // Whoever counted or submitted it never reviews it (four eyes).
    t.makers = makers(row, &["submitted_by"])?;
    let counters: Vec<Uuid> = row.try_get("counters").map_err(db)?;
    for c in counters.into_iter().map(UserId::from_uuid) {
        if !t.makers.contains(&c) {
            t.makers.push(c);
        }
    }
    t.stake.push(StakePart::Lines {
        count: row.try_get("line_count").map_err(db)?,
    });
    let status: String = row.try_get("status").map_err(db)?;
    t.decision = match status.as_str() {
        "posted" => Some(TaskDecision::Approved),
        "cancelled" => Some(TaskDecision::Rejected),
        _ => None,
    };
    if t.decision.is_some() {
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

/// `sites` limits waiting counts to the sites the caller reviews at (`None`: every site),
/// before the bound. Done: counts the caller approved, or cancelled after submission.
async fn stock_counts(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
    sites: Option<&[BranchId]>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{STOCK_COUNTS} AND c.status = 'submitted'
                   AND ($3::uuid[] IS NULL OR c.branch_id = ANY($3))
                 ORDER BY c.submitted_at, c.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .bind(site_ids(sites))
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{STOCK_COUNTS}
                   AND ((c.approved_by = $2 AND c.approved_at >= $3)
                        OR (c.cancelled_by = $2 AND c.cancelled_at >= $3
                            AND c.submitted_at IS NOT NULL))
                 ORDER BY COALESCE(c.approved_at, c.cancelled_at) DESC, c.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter().map(stock_count_row).collect()
}

// ---------------------------------------------------------------------------------------
// Purchase orders
// ---------------------------------------------------------------------------------------

const ORDERS: &str = "
    SELECT o.id, o.number AS number, o.created_by, o.submitted_by,
           o.submitted_by AS requested_by, u.display_name AS requested_by_name,
           o.submitted_at AS requested_at, o.approved_at AS decided_at,
           o.branch_id, b.name AS branch_name, s.name AS supplier_name,
           (SELECT count(*) FROM purchase_order_lines x WHERE x.purchase_order_id = o.id)
               AS line_count,
           (SELECT sum(x.quantity * x.unit_price)::numeric(16,2)::text
            FROM purchase_order_lines x
            WHERE x.purchase_order_id = o.id AND x.unit_price IS NOT NULL) AS total
    FROM purchase_orders o
    JOIN suppliers s ON s.organization_id = o.organization_id AND s.id = o.supplier_id
    JOIN branches b ON b.organization_id = o.organization_id AND b.id = o.branch_id
    LEFT JOIN users u ON u.id = o.submitted_by
    WHERE o.organization_id = $1";

fn order_row(row: &PgRow, decided: bool) -> AppResult<TaskRow> {
    let supplier: String = row.try_get("supplier_name").map_err(db)?;
    let mut t = base(row, TaskType::PurchaseOrder, supplier.clone())?;
    t.number = row.try_get("number").map_err(db)?;
    t.makers = makers(row, &["created_by", "submitted_by"])?;
    if let Some(amount) = row.try_get::<Option<String>, _>("total").map_err(db)? {
        t.stake.push(StakePart::Total { amount });
    }
    t.stake.push(StakePart::Party { name: supplier });
    t.stake.push(StakePart::Lines {
        count: row.try_get("line_count").map_err(db)?,
    });
    if decided {
        t.decision = Some(TaskDecision::Approved);
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

async fn orders(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{ORDERS} AND o.status = 'submitted' ORDER BY o.submitted_at, o.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        // Only approvals are recorded with their approver; sending back is not.
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{ORDERS} AND o.approved_by = $2 AND o.approved_at >= $3
                 ORDER BY o.approved_at DESC, o.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter()
        .map(|r| order_row(r, decided.is_some()))
        .collect()
}

// ---------------------------------------------------------------------------------------
// Catalogue records
// ---------------------------------------------------------------------------------------

/// Each reviewable table: (collection, record type, label expression over `r`).
const CATALOGUE: [(&str, &str, &str, &str); 9] = [
    ("products", "product", "products", "r.display_label"),
    ("skus", "SKU", "skus", "r.display_label"),
    (
        "formulations",
        "formulation",
        "formulations",
        "r.display_label",
    ),
    ("ingredients", "ingredient", "ingredients", "r.name"),
    ("brands", "brand", "brands", "r.name"),
    ("manufacturers", "manufacturer", "manufacturers", "r.name"),
    (
        "uoms",
        "unit",
        "sku_uoms",
        "(SELECT s.display_label FROM skus s WHERE s.id = r.sku_id) || ' · ' || r.unit_code",
    ),
    ("barcodes", "barcode", "barcodes", "r.barcode"),
    ("aliases", "alias", "aliases", "r.alias"),
];

fn catalogue_select(table: &str, label: &str) -> String {
    format!(
        "SELECT r.id, {label} AS label, r.created_by, r.updated_by, r.submitted_by,
                r.submitted_by AS requested_by, u.display_name AS requested_by_name,
                r.submitted_at AS requested_at, r.approved_at AS decided_at,
                NULL::uuid AS branch_id, NULL::text AS branch_name
         FROM {table} r
         LEFT JOIN users u ON u.id = r.submitted_by
         WHERE r.organization_id = $1"
    )
}

fn catalogue_row(row: &PgRow, collection: &str, record_type: &str) -> AppResult<TaskRow> {
    let label: Option<String> = row.try_get("label").map_err(db)?;
    let mut t = base(row, TaskType::Catalogue, label.unwrap_or_default())?;
    t.collection = Some(collection.to_owned());
    t.makers = makers(row, &["created_by", "updated_by", "submitted_by"])?;
    t.stake.push(StakePart::Record {
        record_type: record_type.to_owned(),
    });
    Ok(t)
}

async fn catalogue(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let mut out = Vec::new();
    for (collection, record_type, table, label) in CATALOGUE {
        let select = catalogue_select(table, label);
        let rows = match decided {
            None => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "{select} AND r.status = 'in_review' ORDER BY r.submitted_at, r.id LIMIT $2"
                )))
                .bind(org.as_uuid())
                .bind(WAITING_CAP)
                .fetch_all(&store.pool)
                .await
            }
            // Approvals carry their approver on the record.
            Some((by, since)) => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "{select} AND r.approved_by = $2 AND r.approved_at >= $3
                     ORDER BY r.approved_at DESC, r.id LIMIT $4"
                )))
                .bind(org.as_uuid())
                .bind(by.as_uuid())
                .bind(since)
                .bind(DONE_CAP)
                .fetch_all(&store.pool)
                .await
            }
        }
        .map_err(db)?;
        for row in &rows {
            let mut t = catalogue_row(row, collection, record_type)?;
            if decided.is_some() {
                t.decision = Some(TaskDecision::Approved);
                t.decided_at = decided_at(row)?;
            }
            out.push(t);
        }
    }
    if let Some((by, since)) = decided {
        out.extend(catalogue_rejections(store, org, by, since).await?);
    }
    Ok(out)
}

/// Records sent back to draft by `by`: kept in the review trail, not on the record.
async fn catalogue_rejections(
    store: &PgDirectory,
    org: OrganizationId,
    by: UserId,
    since: OffsetDateTime,
) -> AppResult<Vec<TaskRow>> {
    let entities = [
        (
            "product",
            "products",
            "product",
            "products",
            "display_label",
        ),
        ("sku", "skus", "SKU", "skus", "display_label"),
        (
            "formulation",
            "formulations",
            "formulation",
            "formulations",
            "display_label",
        ),
        (
            "ingredient",
            "ingredients",
            "ingredient",
            "ingredients",
            "name",
        ),
        ("brand", "brands", "brand", "brands", "name"),
        (
            "manufacturer",
            "manufacturers",
            "manufacturer",
            "manufacturers",
            "name",
        ),
    ];
    let mut out = Vec::new();
    for (entity, collection, record_type, table, label) in entities {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT r.id, r.{label} AS label, r.created_by, r.updated_by, r.submitted_by,
                    v2.submitted_by AS requested_by, u.display_name AS requested_by_name,
                    COALESCE(v2.submitted_at, v.occurred_at) AS requested_at,
                    v.occurred_at AS decided_at,
                    NULL::uuid AS branch_id, NULL::text AS branch_name
             FROM catalogue_reviews v
             JOIN {table} r ON r.organization_id = v.organization_id AND r.id = v.entity_id
             LEFT JOIN LATERAL (
                 SELECT s.actor_user_id AS submitted_by, s.occurred_at AS submitted_at
                 FROM catalogue_reviews s
                 WHERE s.organization_id = v.organization_id AND s.entity = v.entity
                   AND s.entity_id = v.entity_id AND s.action = 'submit'
                   AND s.occurred_at <= v.occurred_at
                 ORDER BY s.occurred_at DESC LIMIT 1) v2 ON true
             LEFT JOIN users u ON u.id = v2.submitted_by
             WHERE v.organization_id = $1 AND v.entity = '{entity}' AND v.action = 'reject'
               AND v.actor_user_id = $2 AND v.occurred_at >= $3
             ORDER BY v.occurred_at DESC LIMIT $4"
        )))
        .bind(org.as_uuid())
        .bind(by.as_uuid())
        .bind(since)
        .bind(DONE_CAP)
        .fetch_all(&store.pool)
        .await
        .map_err(db)?;
        for row in &rows {
            let mut t = catalogue_row(row, collection, record_type)?;
            t.decision = Some(TaskDecision::Rejected);
            t.decided_at = decided_at(row)?;
            out.push(t);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Quality release
// ---------------------------------------------------------------------------------------

/// `sites` limits the receipts to the sites the caller releases at (`None`: every site),
/// before the bound.
async fn quality_waiting(
    store: &PgDirectory,
    org: OrganizationId,
    sites: Option<&[BranchId]>,
) -> AppResult<Vec<TaskRow>> {
    let rows = sqlx::query(
        "SELECT * FROM (
             SELECT g.id, r.line_no::int AS line_no, g.number::bigint AS number,
                    g.posted_by AS requested_by, u.display_name AS requested_by_name,
                    g.posted_at AS requested_at, g.branch_id, b.name AS branch_name,
                    s.display_label, s.base_unit, r.lot_number,
                    (COALESCE((SELECT e.quantity FROM inventory_entries e
                              WHERE e.posting_id = g.posting_id AND e.batch_id = r.batch_id
                                AND e.location_id = g.location_id AND e.bucket = 'quarantine'), 0)
                    -- Left in quarantine plus on hold: a hold into on_hold stays to decide.
                    - COALESCE((SELECT sum(CASE
                                    WHEN d.from_bucket = 'on_hold' THEN d.base_quantity
                                    WHEN d.bucket = 'on_hold' THEN 0
                                    ELSE d.base_quantity END)
                                FROM quality_decisions d
                                WHERE d.goods_receipt_id = r.goods_receipt_id
                                  AND d.receipt_line_no = r.line_no), 0))::bigint AS remaining
             FROM goods_receipt_lines r
             JOIN goods_receipts g ON g.id = r.goods_receipt_id
             JOIN purchase_order_lines pl
                    ON pl.purchase_order_id = r.purchase_order_id AND pl.line_no = r.order_line_no
             JOIN skus s ON s.organization_id = pl.organization_id AND s.id = pl.sku_id
             JOIN branches b ON b.organization_id = g.organization_id AND b.id = g.branch_id
             LEFT JOIN users u ON u.id = g.posted_by
             WHERE g.organization_id = $1 AND g.status = 'posted'
               AND ($3::uuid[] IS NULL OR g.branch_id = ANY($3))
         ) q
         WHERE remaining > 0
         ORDER BY requested_at, id, line_no LIMIT $2",
    )
    .bind(org.as_uuid())
    .bind(WAITING_CAP)
    .bind(site_ids(sites))
    .fetch_all(&store.pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|row| {
            let label: String = row.try_get("display_label").map_err(db)?;
            let mut t = base(row, TaskType::QualityRelease, label)?;
            t.line_no = row.try_get("line_no").map_err(db)?;
            t.number = row.try_get("number").map_err(db)?;
            t.makers = makers(row, &["requested_by"])?;
            let remaining: i64 = row.try_get("remaining").map_err(db)?;
            t.stake.push(StakePart::Quantity {
                quantity: remaining,
                unit: row.try_get("base_unit").map_err(db)?,
            });
            t.stake.push(StakePart::Batch {
                lot: row.try_get("lot_number").map_err(db)?,
            });
            Ok(t)
        })
        .collect()
}

async fn quality_decided(
    store: &PgDirectory,
    org: OrganizationId,
    by: UserId,
    since: OffsetDateTime,
) -> AppResult<Vec<TaskRow>> {
    let rows = sqlx::query(
        "SELECT g.id, d.receipt_line_no::int AS line_no, g.number::bigint AS number,
                g.posted_by AS requested_by, u.display_name AS requested_by_name,
                g.posted_at AS requested_at, max(d.decided_at) AS decided_at,
                d.outcome::text AS outcome, sum(d.base_quantity)::bigint AS quantity,
                s.base_unit AS unit_code, g.branch_id, b.name AS branch_name,
                s.display_label, r.lot_number
         FROM quality_decisions d
         JOIN goods_receipts g ON g.id = d.goods_receipt_id
         JOIN goods_receipt_lines r
                ON r.goods_receipt_id = d.goods_receipt_id AND r.line_no = d.receipt_line_no
         JOIN purchase_order_lines pl
                ON pl.purchase_order_id = r.purchase_order_id AND pl.line_no = r.order_line_no
         JOIN skus s ON s.organization_id = pl.organization_id AND s.id = pl.sku_id
         JOIN branches b ON b.organization_id = g.organization_id AND b.id = g.branch_id
         LEFT JOIN users u ON u.id = g.posted_by
         WHERE d.organization_id = $1 AND d.decided_by = $2 AND d.decided_at >= $3
         -- One row per line and outcome: a line released in two steps is one decision.
         GROUP BY g.id, d.receipt_line_no, g.number, g.posted_by, u.display_name, g.posted_at,
                  d.outcome, s.base_unit, g.branch_id, b.name, s.display_label, r.lot_number
         ORDER BY max(d.decided_at) DESC, g.id, d.receipt_line_no LIMIT $4",
    )
    .bind(org.as_uuid())
    .bind(by.as_uuid())
    .bind(since)
    .bind(DONE_CAP)
    .fetch_all(&store.pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|row| {
            let label: String = row.try_get("display_label").map_err(db)?;
            let mut t = base(row, TaskType::QualityRelease, label)?;
            t.line_no = row.try_get("line_no").map_err(db)?;
            t.number = row.try_get("number").map_err(db)?;
            t.makers = makers(row, &["requested_by"])?;
            t.stake.push(StakePart::Quantity {
                quantity: row.try_get("quantity").map_err(db)?,
                unit: row.try_get("unit_code").map_err(db)?,
            });
            t.stake.push(StakePart::Batch {
                lot: row.try_get("lot_number").map_err(db)?,
            });
            let outcome: String = row.try_get("outcome").map_err(db)?;
            t.decision = Some(match outcome.as_str() {
                "release" => TaskDecision::Released,
                "reject" => TaskDecision::Rejected,
                _ => TaskDecision::Held,
            });
            t.decided_at = decided_at(row)?;
            Ok(t)
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Sales order exceptions
// ---------------------------------------------------------------------------------------

const ORDER_EXCEPTIONS: &str = "
    SELECT o.id, e.number AS exception_number, e.kind::text AS kind, e.reason,
           e.status::text AS status, e.decided_at, o.number::bigint AS number, o.makers,
           e.requested_by, u.display_name AS requested_by_name, e.requested_at,
           o.site_id AS branch_id, b.name AS branch_name,
           COALESCE(o.customer_name, c.name) AS customer_name,
           COALESCE(o.customer_code, c.code) AS customer_code,
           (SELECT COALESCE(sum((l.quantity - l.cancelled_quantity) * l.unit_price), 0)
            FROM sales_order_lines l WHERE l.order_id = o.id)::numeric(16,2)::text AS total
    FROM sales_order_exceptions e
    JOIN sales_orders o ON o.id = e.order_id
    JOIN customers c ON c.id = o.customer_id
    JOIN branches b ON b.organization_id = o.organization_id AND b.id = o.site_id
    LEFT JOIN users u ON u.id = e.requested_by
    WHERE e.organization_id = $1";

fn order_exception_row(row: &PgRow) -> AppResult<TaskRow> {
    let code: String = row.try_get("customer_code").map_err(db)?;
    let name: String = row.try_get("customer_name").map_err(db)?;
    let kind: String = row.try_get("kind").map_err(db)?;
    let mut t = base(row, TaskType::SalesOrder, format!("{code} {name}"))?;
    t.number = row.try_get("number").map_err(db)?;
    t.line_no = Some(row.try_get("exception_number").map_err(db)?);
    t.collection = Some(kind.clone());
    let makers: Vec<Uuid> = row.try_get("makers").map_err(db)?;
    t.makers = makers.into_iter().map(UserId::from_uuid).collect();
    t.stake.push(StakePart::OrderException {
        exception_kind: kind,
        reason: row.try_get("reason").map_err(db)?,
    });
    t.stake.push(StakePart::Party { name });
    t.stake.push(StakePart::Total {
        amount: row.try_get("total").map_err(db)?,
    });
    let status: String = row.try_get("status").map_err(db)?;
    t.decision = match status.as_str() {
        "approved" => Some(TaskDecision::Approved),
        "rejected" => Some(TaskDecision::Rejected),
        _ => None,
    };
    if t.decision.is_some() {
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

/// Waiting exceptions are narrowed to what the caller may decide before the bound: the kinds in
/// `reach.at_sites` at `sites` (the selling sites they decide at), and credit exceptions at
/// every site for the director, so a head of branch's queue is not crowded out by others'.
async fn order_exceptions(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
    sites: Option<&[BranchId]>,
    reach: &OrderExceptionReach,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{ORDER_EXCEPTIONS} AND e.status = 'pending' AND o.status = 'awaiting_approval'
                   AND ((e.kind::text = ANY($4)
                         AND ($3::uuid[] IS NULL OR o.site_id = ANY($3)))
                        OR (e.kind = 'credit' AND $5))
                 ORDER BY e.requested_at, e.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .bind(site_ids(sites))
            .bind(&reach.at_sites)
            .bind(reach.credit_everywhere)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{ORDER_EXCEPTIONS} AND e.decided_by = $2 AND e.decided_at >= $3
                 ORDER BY e.decided_at DESC, e.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter().map(order_exception_row).collect()
}

// ---------------------------------------------------------------------------------------
// Warehouse notices (plan `sales-delivery`): short picks (G2) and runs left open (G13)
// ---------------------------------------------------------------------------------------

/// Days a short pick stays in the list.
const SHORT_PICK_DAYS: i32 = 3;

/// Order lines picked short in the last days, one per line (shorts on several lists summed).
async fn short_picks(
    store: &PgDirectory,
    org: OrganizationId,
    sites: Option<&[BranchId]>,
) -> AppResult<Vec<TaskRow>> {
    let rows = sqlx::query(
        "SELECT o.id, pl.order_line_no AS line_no, o.number::bigint AS number,
                o.site_id AS branch_id, b.name AS branch_name,
                (array_agg(pl.picked_by ORDER BY pl.picked_at DESC))[1] AS requested_by,
                (array_agg(u.display_name ORDER BY pl.picked_at DESC))[1] AS requested_by_name,
                max(pl.picked_at) AS requested_at,
                (array_agg(pl.short_reason::text ORDER BY pl.picked_at DESC))[1] AS short_reason,
                sum(pl.short_quantity)::bigint AS short, l.unit_code, s.display_label,
                COALESCE(o.customer_name, c.name) AS customer_name
         FROM pick_list_lines pl
         JOIN sales_orders o ON o.id = pl.order_id
         JOIN sales_order_lines l ON l.order_id = pl.order_id AND l.line_no = pl.order_line_no
         JOIN skus s ON s.id = l.sku_id
         JOIN customers c ON c.id = o.customer_id
         JOIN branches b ON b.organization_id = o.organization_id AND b.id = o.site_id
         LEFT JOIN users u ON u.id = pl.picked_by
         WHERE pl.organization_id = $1 AND pl.short_quantity > 0
           AND pl.picked_at > now() - make_interval(days => $3)
           AND ($4::uuid[] IS NULL OR o.site_id = ANY($4))
         GROUP BY o.id, pl.order_line_no, b.name, l.unit_code, s.display_label, c.name
         ORDER BY requested_at, o.id, line_no LIMIT $2",
    )
    .bind(org.as_uuid())
    .bind(WAITING_CAP)
    .bind(SHORT_PICK_DAYS)
    .bind(site_ids(sites))
    .fetch_all(&store.pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|row| {
            let label: String = row.try_get("display_label").map_err(db)?;
            let mut t = base(row, TaskType::ShortPick, label)?;
            t.line_no = row.try_get("line_no").map_err(db)?;
            t.number = row.try_get("number").map_err(db)?;
            t.collection = row.try_get("short_reason").map_err(db)?;
            t.stake.push(StakePart::Quantity {
                quantity: row.try_get("short").map_err(db)?,
                unit: row.try_get("unit_code").map_err(db)?,
            });
            t.stake.push(StakePart::Party {
                name: row.try_get("customer_name").map_err(db)?,
            });
            Ok(t)
        })
        .collect()
}

/// Runs dispatched over 24 hours ago with a stop still without an outcome.
async fn overdue_runs(
    store: &PgDirectory,
    org: OrganizationId,
    sites: Option<&[BranchId]>,
) -> AppResult<Vec<TaskRow>> {
    let rows = sqlx::query(
        "SELECT dr.id, dr.number::bigint AS number, dr.site_id AS branch_id,
                b.name AS branch_name, dr.dispatched_by AS requested_by,
                u.display_name AS requested_by_name, dr.dispatched_at AS requested_at,
                COALESCE(r.name, dr.driver, 'Delivery run') AS title,
                (SELECT count(*) FROM delivery_run_stops s
                 WHERE s.run_id = dr.id AND s.status = 'pending') AS pending
         FROM delivery_runs dr
         JOIN branches b ON b.organization_id = dr.organization_id AND b.id = dr.site_id
         LEFT JOIN delivery_routes r ON r.organization_id = dr.organization_id AND r.id = dr.route_id
         LEFT JOIN users u ON u.id = dr.dispatched_by
         WHERE dr.organization_id = $1 AND dr.status = 'dispatched'
           AND dr.dispatched_at < now() - interval '24 hours'
           AND ($3::uuid[] IS NULL OR dr.site_id = ANY($3))
         ORDER BY dr.dispatched_at, dr.id LIMIT $2",
    )
    .bind(org.as_uuid())
    .bind(WAITING_CAP)
    .bind(site_ids(sites))
    .fetch_all(&store.pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|row| {
            let title: String = row.try_get("title").map_err(db)?;
            let mut t = base(row, TaskType::DeliveryRun, title)?;
            t.number = row.try_get("number").map_err(db)?;
            t.stake.push(StakePart::Lines {
                count: row.try_get("pending").map_err(db)?,
            });
            Ok(t)
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Finance: supplier bills with accepted differences, and payment runs (plan `finance` 4.4)
// ---------------------------------------------------------------------------------------

const BILLS: &str = "
    SELECT sb.id, sb.created_by, sb.updated_by, sb.submitted_by,
           sb.submitted_by AS requested_by, u.display_name AS requested_by_name,
           sb.submitted_at AS requested_at, sb.approved_at AS decided_at,
           sb.branch_id, b.name AS branch_name, s.name AS supplier_name, sb.supplier_invoice,
           sb.total::text AS total, sb.exception_count
    FROM supplier_bills sb
    JOIN suppliers s ON s.id = sb.supplier_id
    JOIN branches b ON b.id = sb.branch_id
    LEFT JOIN users u ON u.id = sb.submitted_by
    WHERE sb.organization_id = $1";

fn bill_row(row: &PgRow, decided: bool) -> AppResult<TaskRow> {
    let supplier: String = row.try_get("supplier_name").map_err(db)?;
    let invoice: String = row.try_get("supplier_invoice").map_err(db)?;
    let mut t = base(
        row,
        TaskType::SupplierBill,
        format!("{supplier}, invoice {invoice}"),
    )?;
    t.makers = makers(row, &["created_by", "updated_by", "submitted_by"])?;
    t.stake.push(StakePart::Total {
        amount: row.try_get("total").map_err(db)?,
    });
    t.stake.push(StakePart::Party { name: supplier });
    t.stake.push(StakePart::Lines {
        count: i64::from(row.try_get::<i16, _>("exception_count").map_err(db)?),
    });
    if decided {
        t.decision = Some(TaskDecision::Approved);
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

async fn bills(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{BILLS} AND sb.status = 'awaiting_approval'
                 ORDER BY sb.submitted_at, sb.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{BILLS} AND sb.approved_by = $2 AND sb.approved_at >= $3
                 ORDER BY sb.approved_at DESC, sb.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter()
        .map(|r| bill_row(r, decided.is_some()))
        .collect()
}

const RUNS: &str = "
    SELECT pr.id, pr.number, pr.proposed_by, pr.proposed_by AS requested_by,
           u.display_name AS requested_by_name, pr.proposed_at AS requested_at,
           pr.approved_at AS decided_at, NULL::uuid AS branch_id, NULL::text AS branch_name,
           j.name AS journal_name, pr.total::text AS total, pr.pay_date, pr.year,
           (SELECT count(*) FROM payment_run_suppliers ps WHERE ps.run_id = pr.id)
               AS supplier_count
    FROM payment_runs pr
    JOIN finance_journals j ON j.id = pr.journal_id
    JOIN users u ON u.id = pr.proposed_by
    WHERE pr.organization_id = $1";

fn run_row(row: &PgRow, decided: bool) -> AppResult<TaskRow> {
    let journal: String = row.try_get("journal_name").map_err(db)?;
    let pay_date: time::Date = row.try_get("pay_date").map_err(db)?;
    let year: i16 = row.try_get("year").map_err(db)?;
    let number: i64 = row.try_get("number").map_err(db)?;
    // The title is the run's code: its number alone doesn't say the year.
    let code = medina_domain::finance::entry::document_code("PR", i32::from(year), number);
    let mut t = base(row, TaskType::PaymentRun, code)?;
    t.number = Some(number);
    t.makers = makers(row, &["proposed_by"])?;
    t.stake.push(StakePart::Total {
        amount: row.try_get("total").map_err(db)?,
    });
    t.stake.push(StakePart::Party {
        name: format!("{journal}, paying {pay_date}"),
    });
    t.stake.push(StakePart::Lines {
        count: row.try_get("supplier_count").map_err(db)?,
    });
    if decided {
        t.decision = Some(TaskDecision::Approved);
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

async fn runs(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{RUNS} AND pr.status = 'awaiting_approval'
                 ORDER BY pr.proposed_at, pr.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{RUNS} AND pr.approved_by = $2 AND pr.approved_at >= $3
                 ORDER BY pr.approved_at DESC, pr.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter().map(|r| run_row(r, decided.is_some())).collect()
}

const ADJUSTMENTS: &str = "
    SELECT a.id, a.number, a.created_by, a.created_by AS requested_by,
           u.display_name AS requested_by_name, a.created_at AS requested_at,
           a.decided_at, a.branch_id, b.name AS branch_name, a.total::text AS total,
           a.description, a.year, a.status::text AS status,
           (SELECT count(*) FROM manual_adjustment_lines l WHERE l.adjustment_id = a.id)
               AS line_count
    FROM manual_adjustments a
    JOIN branches b ON b.id = a.branch_id
    JOIN users u ON u.id = a.created_by
    WHERE a.organization_id = $1";

fn adjustment_row(row: &PgRow, decided: bool) -> AppResult<TaskRow> {
    let year: i16 = row.try_get("year").map_err(db)?;
    let number: i64 = row.try_get("number").map_err(db)?;
    let code = medina_domain::finance::entry::document_code("MA", i32::from(year), number);
    let mut t = base(row, TaskType::ManualAdjustment, code)?;
    t.number = Some(number);
    t.makers = makers(row, &["created_by"])?;
    t.stake.push(StakePart::Total {
        amount: row.try_get("total").map_err(db)?,
    });
    t.stake.push(StakePart::Party {
        name: row.try_get("description").map_err(db)?,
    });
    t.stake.push(StakePart::Lines {
        count: row.try_get("line_count").map_err(db)?,
    });
    if decided {
        let status: String = row.try_get("status").map_err(db)?;
        t.decision = Some(if status == "rejected" {
            TaskDecision::Rejected
        } else {
            TaskDecision::Approved
        });
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

async fn adjustments(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{ADJUSTMENTS} AND a.status = 'awaiting_approval'
                 ORDER BY a.created_at, a.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{ADJUSTMENTS} AND a.decided_by = $2 AND a.decided_at >= $3
                 ORDER BY a.decided_at DESC, a.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter()
        .map(|r| adjustment_row(r, decided.is_some()))
        .collect()
}

const CREDIT_NOTES: &str = "
    SELECT n.id, n.number, n.year, n.created_by, n.created_by AS requested_by,
           u.display_name AS requested_by_name, n.submitted_at AS requested_at, n.decided_at,
           n.site_id AS branch_id, b.name AS branch_name, n.gross::text AS total,
           c.name AS customer_name, n.reason::text AS reason, n.status::text AS status,
           (SELECT count(*) FROM credit_note_lines l WHERE l.credit_note_id = n.id) AS line_count
    FROM credit_notes n
    JOIN branches b ON b.id = n.site_id
    JOIN customers c ON c.id = n.customer_id
    JOIN users u ON u.id = n.created_by
    WHERE n.organization_id = $1";

fn credit_note_row(row: &PgRow, decided: bool) -> AppResult<TaskRow> {
    let year: Option<i16> = row.try_get("year").map_err(db)?;
    let number: Option<i64> = row.try_get("number").map_err(db)?;
    let customer: String = row.try_get("customer_name").map_err(db)?;
    let mut t = base(row, TaskType::CreditNote, customer.clone())?;
    t.number = number;
    if let Some((y, n)) = year.zip(number) {
        t.title = medina_domain::finance::entry::document_code("CN", i32::from(y), n);
    }
    // The reason (`damage`, `short_delivery`, `price_correction`), for the label.
    t.collection = Some(row.try_get("reason").map_err(db)?);
    t.makers = makers(row, &["created_by"])?;
    t.stake.push(StakePart::Total {
        amount: row.try_get("total").map_err(db)?,
    });
    t.stake.push(StakePart::Party { name: customer });
    t.stake.push(StakePart::Lines {
        count: row.try_get("line_count").map_err(db)?,
    });
    if decided {
        let status: String = row.try_get("status").map_err(db)?;
        t.decision = Some(if status == "sent_back" {
            TaskDecision::Rejected
        } else {
            TaskDecision::Approved
        });
        t.decided_at = decided_at(row)?;
    }
    Ok(t)
}

async fn credit_notes(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{CREDIT_NOTES} AND n.status = 'awaiting_approval'
                 ORDER BY n.submitted_at, n.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{CREDIT_NOTES} AND n.decided_by = $2 AND n.decided_at >= $3
                   AND n.status IN ('posted', 'sent_back')
                 ORDER BY n.decided_at DESC, n.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter()
        .map(|r| credit_note_row(r, decided.is_some()))
        .collect()
}

/// Orders with deliveries over a day old (Nairobi) not on an issued invoice: the age filter is
/// in the query, before the cap. Deliveries billed by the old system (on or before a recorded
/// balance) never count; with timing `per_order_complete`, nor do those of incomplete orders.
async fn deliveries_to_invoice(
    store: &PgDirectory,
    org: OrganizationId,
) -> AppResult<Vec<TaskRow>> {
    let rows = sqlx::query(
        "SELECT o.id, o.number::bigint AS number, NULL::uuid AS requested_by,
                NULL::text AS requested_by_name,
                min(d.recorded_at) AS requested_at, o.site_id AS branch_id,
                b.name AS branch_name, c.name AS customer_name, count(*) AS line_count,
                sum(d.quantity * l.unit_price)::numeric(16,2)::text AS total
         FROM sales_deliveries d
         JOIN sales_orders o ON o.id = d.order_id
         JOIN sales_order_lines l ON l.order_id = d.order_id AND l.line_no = d.line_no
         JOIN customers c ON c.id = o.customer_id
         JOIN branches b ON b.id = o.site_id
         WHERE d.organization_id = $1
           AND d.delivered_on < (now() AT TIME ZONE 'Africa/Nairobi')::date - 1
           AND NOT EXISTS (SELECT 1 FROM sales_invoice_lines il
                           JOIN sales_invoices i ON i.id = il.invoice_id
                           WHERE il.delivery_id = d.id AND il.released_at IS NULL
                             AND i.status = 'issued')
           AND NOT sales_delivery_billed_before($1, o.customer_id, d.delivered_on)
           AND (finance_invoice_timing($1) = 'per_delivery' OR sales_order_complete(o.id))
         GROUP BY o.id, o.number, o.site_id, b.name, c.name
         ORDER BY min(d.delivered_on), o.number
         LIMIT $2",
    )
    .bind(org.as_uuid())
    .bind(WAITING_CAP)
    .fetch_all(&store.pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let number: i64 = r.try_get("number").map_err(db)?;
            let mut t = base(r, TaskType::DeliveriesToInvoice, format!("SO-{number:05}"))?;
            t.number = Some(number);
            t.stake.push(StakePart::Total {
                amount: r.try_get("total").map_err(db)?,
            });
            t.stake.push(StakePart::Party {
                name: r.try_get("customer_name").map_err(db)?,
            });
            t.stake.push(StakePart::Lines {
                count: r.try_get("line_count").map_err(db)?,
            });
            Ok(t)
        })
        .collect()
}

// ---------------------------------------------------------------------------------------
// Credit control (plan `finance` 8.6)
// ---------------------------------------------------------------------------------------

/// Customers held by the credit rules, narrowed to the caller's reach before the bound.
async fn credit_holds(
    store: &PgDirectory,
    org: OrganizationId,
    reach: &CreditTaskReach,
) -> AppResult<Vec<TaskRow>> {
    if !reach.holds_everywhere && reach.hold_sites.is_empty() {
        return Ok(Vec::new());
    }
    let sites: Vec<Uuid> = reach.hold_sites.iter().map(|b| b.as_uuid()).collect();
    let rows = sqlx::query(
        "SELECT c.id, NULL::uuid AS requested_by, NULL::text AS requested_by_name,
                coalesce(h.changed_at, c.updated_at) AS requested_at,
                c.home_branch_id AS branch_id, b.name AS branch_name, c.name AS customer_name,
                c.status_reason
         FROM customers c
         LEFT JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
         LEFT JOIN LATERAL (
             SELECT h.changed_at FROM customer_status_changes h
             WHERE h.organization_id = c.organization_id AND h.customer_id = c.id
               AND h.to_status = 'on_hold'
             ORDER BY h.changed_at DESC, h.id DESC LIMIT 1) h ON true
         WHERE c.organization_id = $1 AND c.status = 'on_hold' AND c.status_source = 'credit_rule'
           AND ($2 OR c.home_branch_id = ANY($3))
         ORDER BY requested_at, c.id LIMIT $4",
    )
    .bind(org.as_uuid())
    .bind(reach.holds_everywhere)
    .bind(&sites)
    .bind(WAITING_CAP)
    .fetch_all(&store.pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let name: String = r.try_get("customer_name").map_err(db)?;
            let mut t = base(r, TaskType::CreditHold, name.clone())?;
            t.stake.push(StakePart::Party { name });
            if let Some(text) = r
                .try_get::<Option<String>, _>("status_reason")
                .map_err(db)?
            {
                t.stake.push(StakePart::Reason { text });
            }
            Ok(t)
        })
        .collect()
}

/// Auto-holds `by` released since `since`.
async fn released_holds(
    store: &PgDirectory,
    org: OrganizationId,
    by: UserId,
    since: OffsetDateTime,
) -> AppResult<Vec<TaskRow>> {
    let rows = sqlx::query(
        "SELECT c.id, NULL::uuid AS requested_by, NULL::text AS requested_by_name,
                h.changed_at AS requested_at, h.changed_at AS decided_at,
                c.home_branch_id AS branch_id, b.name AS branch_name, c.name AS customer_name,
                h.reason
         FROM customer_status_changes h
         JOIN customers c ON c.id = h.customer_id
         LEFT JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
         WHERE h.organization_id = $1 AND h.changed_by = $2 AND h.changed_at >= $3
           AND h.source = 'person' AND h.from_source = 'credit_rule'
           AND h.from_status = 'on_hold' AND h.to_status = 'active'
         ORDER BY h.changed_at DESC, h.id LIMIT $4",
    )
    .bind(org.as_uuid())
    .bind(by.as_uuid())
    .bind(since)
    .bind(DONE_CAP)
    .fetch_all(&store.pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let name: String = r.try_get("customer_name").map_err(db)?;
            let mut t = base(r, TaskType::CreditHold, name.clone())?;
            t.stake.push(StakePart::Party { name });
            t.stake.push(StakePart::Reason {
                text: r.try_get("reason").map_err(db)?,
            });
            t.decision = Some(TaskDecision::Released);
            t.decided_at = decided_at(r)?;
            Ok(t)
        })
        .collect()
}

/// Current promises stamped broken while the customer still has something overdue (Nairobi
/// today), for the assignee or everyone in reach.
async fn broken_promises(
    store: &PgDirectory,
    org: OrganizationId,
    reach: &CreditTaskReach,
) -> AppResult<Vec<TaskRow>> {
    if !reach.promises_everywhere && reach.assignee.is_none() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(
        "SELECT c.id, NULL::uuid AS requested_by, NULL::text AS requested_by_name,
                p.broken_at AS requested_at, c.home_branch_id AS branch_id,
                b.name AS branch_name, c.name AS customer_name, p.amount::text AS amount,
                p.due_on,
                payment_promise_paid(p.organization_id, p.customer_id, p.created_at, p.due_on)::text
                    AS paid
         FROM payment_promises p
         JOIN customers c ON c.id = p.customer_id
         LEFT JOIN branches b ON b.organization_id = c.organization_id AND b.id = c.home_branch_id
         LEFT JOIN collection_assignments ca
           ON ca.organization_id = p.organization_id AND ca.customer_id = p.customer_id
         WHERE p.organization_id = $1 AND p.replaced_by IS NULL AND p.broken_at IS NOT NULL
           AND ($2 OR ca.assignee_id = $3)
           AND EXISTS (
               SELECT 1 FROM finance_open_items oi
               JOIN finance_accounts a ON a.id = oi.account_id AND a.kind = 'receivable'
               WHERE oi.organization_id = p.organization_id AND oi.customer_id = p.customer_id
                 AND oi.side = 'debit' AND oi.balance_due > 0
                 AND COALESCE(oi.due_date, oi.entry_date)
                     < (now() AT TIME ZONE 'Africa/Nairobi')::date)
         ORDER BY p.broken_at, p.id LIMIT $4",
    )
    .bind(org.as_uuid())
    .bind(reach.promises_everywhere)
    .bind(reach.assignee.map(|u| u.as_uuid()))
    .bind(WAITING_CAP)
    .fetch_all(&store.pool)
    .await
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let name: String = r.try_get("customer_name").map_err(db)?;
            let amount: String = r.try_get("amount").map_err(db)?;
            let paid: String = r.try_get("paid").map_err(db)?;
            let due_on: time::Date = r.try_get("due_on").map_err(db)?;
            let mut t = base(r, TaskType::BrokenPromise, name.clone())?;
            t.stake.push(StakePart::Total {
                amount: amount.clone(),
            });
            t.stake.push(StakePart::Party { name });
            t.stake.push(StakePart::Reason {
                text: format!("Promised KES {amount} by {due_on}; paid KES {paid}"),
            });
            Ok(t)
        })
        .collect()
}

const PAYMENT_PHONES: &str = "
    SELECT d.id, d.label, d.proposed_by AS requested_by, u.display_name AS requested_by_name,
           d.proposed_at AS requested_at, d.approved_at AS decided_at, d.branch_id,
           b.name AS branch_name
    FROM payment_checker_devices d
    JOIN branches b ON b.id = d.branch_id
    JOIN users u ON u.id = d.proposed_by
    WHERE d.organization_id = $1";

/// Payment checker phones waiting for the director (plan `finance-revision` 5A.3); done: the
/// ones they approved.
async fn payment_phones(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows =
        match decided {
            None => sqlx::query(sqlx::AssertSqlSafe(format!(
                "{PAYMENT_PHONES} AND d.status = 'proposed' ORDER BY d.proposed_at, d.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await,
            Some((by, since)) => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "{PAYMENT_PHONES} AND d.approved_by = $2 AND d.approved_at >= $3
                 ORDER BY d.approved_at DESC, d.id LIMIT $4"
                )))
                .bind(org.as_uuid())
                .bind(by.as_uuid())
                .bind(since)
                .bind(DONE_CAP)
                .fetch_all(&store.pool)
                .await
            }
        }
        .map_err(db)?;
    rows.iter()
        .map(|r| {
            let mut t = base(r, TaskType::PaymentPhone, r.try_get("label").map_err(db)?)?;
            t.makers = makers(r, &["requested_by"])?;
            if decided.is_some() {
                t.decision = Some(TaskDecision::Approved);
                t.decided_at = decided_at(r)?;
            }
            Ok(t)
        })
        .collect()
}

/// Sellers stopped after five wrong payment codes today, for the head of their branch.
async fn stopped_sellers(
    store: &PgDirectory,
    org: OrganizationId,
    sites: Option<&[BranchId]>,
) -> AppResult<Vec<TaskRow>> {
    use medina_application::ports::payment_checker::PaymentCheckerStore;
    let stopped =
        PaymentCheckerStore::stopped_sellers(store, org, sites.map(<[BranchId]>::to_vec)).await?;
    Ok(stopped
        .into_iter()
        .map(|s| TaskRow {
            task_type: TaskType::StoppedSeller,
            document_id: s.user_id.as_uuid(),
            line_no: None,
            number: None,
            title: s.user_name.clone(),
            collection: None,
            agreement_id: None,
            agreement_new: false,
            requested_by: Some(s.user_id),
            requested_by_name: Some(s.user_name),
            requested_at: s.last_try_at,
            branch_id: Some(s.branch_id),
            branch_name: Some(s.branch_name),
            makers: Vec::new(),
            stake: vec![StakePart::Reason {
                text: format!("{} wrong payment codes today", s.wrong_codes),
            }],
            decision: None,
            decided_at: None,
        })
        .collect())
}

// ---------------------------------------------------------------------------------------
// Quality reviews (warehouse plan Phase 4): the second person's confirmation
// ---------------------------------------------------------------------------------------

const QUALITY_REVIEWS: &str = "
    SELECT g.id, v.receipt_line_no::int AS line_no, g.number::bigint AS number,
           v.id::text AS review_id, v.reviewed_by AS requested_by,
           u.display_name AS requested_by_name, v.reviewed_at AS requested_at,
           v.closed_at AS decided_at, v.status, v.outcome::text AS outcome,
           v.base_quantity, s.base_unit, r.lot_number, s.display_label,
           g.created_by, g.posted_by, g.branch_id, b.name AS branch_name
    FROM quality_reviews v
    JOIN goods_receipts g ON g.id = v.goods_receipt_id
    JOIN goods_receipt_lines r
           ON r.goods_receipt_id = v.goods_receipt_id AND r.line_no = v.receipt_line_no
    JOIN purchase_order_lines pl
           ON pl.purchase_order_id = r.purchase_order_id AND pl.line_no = r.order_line_no
    JOIN skus s ON s.organization_id = pl.organization_id AND s.id = pl.sku_id
    JOIN branches b ON b.organization_id = g.organization_id AND b.id = g.branch_id
    JOIN users u ON u.id = v.reviewed_by
    WHERE v.organization_id = $1";

/// Reviews waiting for a second person; done: the ones the user confirmed or refused.
async fn quality_reviews(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
    sites: Option<&[BranchId]>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{QUALITY_REVIEWS} AND v.status = 'pending'
               AND ($2::uuid[] IS NULL OR g.branch_id = ANY($2))
             ORDER BY v.reviewed_at, v.id LIMIT $3"
            )))
            .bind(org.as_uuid())
            .bind(site_ids(sites))
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{QUALITY_REVIEWS} AND v.status IN ('confirmed', 'refused')
               AND v.closed_by = $2 AND v.closed_at >= $3
             ORDER BY v.closed_at DESC, v.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter()
        .map(|row| {
            let label: String = row.try_get("display_label").map_err(db)?;
            let mut t = base(row, TaskType::QualityReview, label)?;
            t.line_no = row.try_get("line_no").map_err(db)?;
            t.number = row.try_get("number").map_err(db)?;
            t.collection = Some(row.try_get("review_id").map_err(db)?);
            // Neither the signer nor whoever drafted or posted the receipt.
            t.makers = makers(row, &["requested_by", "created_by", "posted_by"])?;
            t.stake.push(StakePart::Quantity {
                quantity: row.try_get("base_quantity").map_err(db)?,
                unit: row.try_get("base_unit").map_err(db)?,
            });
            t.stake.push(StakePart::Batch {
                lot: row.try_get("lot_number").map_err(db)?,
            });
            if decided.is_some() {
                let status: String = row.try_get("status").map_err(db)?;
                t.decision = Some(if status == "confirmed" {
                    TaskDecision::Approved
                } else {
                    TaskDecision::Rejected
                });
                t.decided_at = decided_at(row)?;
            }
            Ok(t)
        })
        .collect()
}

const BALANCE_HOLDS: &str = "
    SELECT h.id, h.requested_by, u.display_name AS requested_by_name, h.requested_at,
           h.approved_at AS decided_at, h.selling_branch_id AS branch_id, b.name AS branch_name,
           c.name AS customer_name, o.number AS order_number,
           (h.amount - h.applied_amount - h.released_amount)::text AS remaining_text,
           h.amount::text AS amount_text, h.cross_branch, h.overdue, h.request_reason,
           rb.name AS receiving_branch_name
    FROM customer_balance_holds h
    JOIN branches b ON b.id = h.selling_branch_id
    LEFT JOIN branches rb ON rb.id = h.receiving_branch_id
    JOIN users u ON u.id = h.requested_by
    JOIN customers c ON c.id = h.customer_id
    JOIN sales_orders o ON o.id = h.order_id
    WHERE h.organization_id = $1";

/// Balance holds waiting for a second person at the selling branch (plan `finance-revision`
/// 4.4, 4.2.9); done: the ones the user confirmed.
async fn balance_holds(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
    sites: Option<&[BranchId]>,
) -> AppResult<Vec<TaskRow>> {
    let site_ids: Option<Vec<Uuid>> = sites.map(|s| s.iter().map(|b| b.as_uuid()).collect());
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{BALANCE_HOLDS} AND h.status = 'awaiting_approval'
               AND ($2::uuid[] IS NULL OR h.selling_branch_id = ANY($2))
             ORDER BY h.requested_at, h.id LIMIT $3"
            )))
            .bind(org.as_uuid())
            .bind(site_ids)
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{BALANCE_HOLDS} AND h.approved_by = $2 AND h.approved_at >= $3
             ORDER BY h.approved_at DESC, h.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let customer: String = r.try_get("customer_name").map_err(db)?;
            let number: i32 = r.try_get("order_number").map_err(db)?;
            let mut t = base(
                r,
                TaskType::BalanceHold,
                format!(
                    "{customer}: {}",
                    medina_domain::sales::orders::order_code(number)
                ),
            )?;
            let cross: bool = r.try_get("cross_branch").map_err(db)?;
            let overdue: bool = r.try_get("overdue").map_err(db)?;
            let mut kinds = Vec::new();
            if cross {
                kinds.push("cross_branch");
            }
            if overdue {
                kinds.push("overdue");
                // Never one's own request.
                t.makers = makers(r, &["requested_by"])?;
            }
            t.collection = Some(kinds.join(","));
            t.stake.push(StakePart::Total {
                amount: r.try_get("remaining_text").map_err(db)?,
            });
            t.stake.push(StakePart::Party { name: customer });
            if cross {
                let from: Option<String> = r.try_get("receiving_branch_name").map_err(db)?;
                t.stake.push(StakePart::Route {
                    from: from.unwrap_or_else(|| "Unknown branch".into()),
                    to: t.branch_name.clone().unwrap_or_default(),
                });
            }
            if let Some(text) = r
                .try_get::<Option<String>, _>("request_reason")
                .map_err(db)?
            {
                t.stake.push(StakePart::Reason { text });
            }
            if decided.is_some() {
                t.decision = Some(TaskDecision::Approved);
                t.decided_at = decided_at(r)?;
            }
            Ok(t)
        })
        .collect()
}

const REFUNDS: &str = "
    SELECT r.id, r.requested_by, r.prepared_by, u.display_name AS requested_by_name,
           r.requested_at, COALESCE(r.approved_at, r.closed_at) AS decided_at, r.branch_id,
           b.name AS branch_name, r.amount::text AS total, c.name AS customer_name, r.reason,
           r.approved_at IS NOT NULL AS approved,
           CASE WHEN r.status = 'prepared' THEN 'approve'
                WHEN r.status = 'approved' AND r.method = 'cash' THEN 'hand_over'
                WHEN r.status = 'approved' THEN 'send'
                WHEN r.small_cash THEN 'small_cash'
                ELSE 'prepare' END AS stage
    FROM customer_refunds r
    JOIN branches b ON b.id = r.branch_id
    JOIN customers c ON c.id = r.customer_id
    JOIN users u ON u.id = r.requested_by
    WHERE r.organization_id = $1";

/// Refunds waiting for their next step (plan `finance-revision` 8); done: the ones the user
/// approved or refused. `sites` is not applied before the bound: finance and the director
/// decide them for every branch, and open refunds are few.
async fn refunds(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{REFUNDS} AND r.status IN ('requested', 'prepared', 'approved')
             ORDER BY r.requested_at, r.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{REFUNDS} AND ((r.approved_by = $2 AND r.approved_at >= $3)
                    OR (r.status = 'rejected' AND r.closed_by = $2 AND r.closed_at >= $3))
             ORDER BY COALESCE(r.approved_at, r.closed_at) DESC, r.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let customer: String = r.try_get("customer_name").map_err(db)?;
            let mut t = base(r, TaskType::Refund, customer.clone())?;
            let stage: String = r.try_get("stage").map_err(db)?;
            // Only an approval is never one's own.
            if matches!(stage.as_str(), "approve" | "small_cash") {
                t.makers = makers(r, &["requested_by", "prepared_by"])?;
            }
            t.stake.push(StakePart::Total {
                amount: r.try_get("total").map_err(db)?,
            });
            t.stake.push(StakePart::Party { name: customer });
            t.stake.push(StakePart::Reason {
                text: r.try_get("reason").map_err(db)?,
            });
            if decided.is_some() {
                t.decision = Some(if r.try_get("approved").map_err(db)? {
                    TaskDecision::Approved
                } else {
                    TaskDecision::Rejected
                });
                t.decided_at = decided_at(r)?;
            } else {
                t.collection = Some(stage);
            }
            Ok(t)
        })
        .collect()
}

const WRITE_OFFS: &str = "
    SELECT w.id, w.requested_by, u.display_name AS requested_by_name,
           w.requested_at, w.decided_at, w.branch_id, b.name AS branch_name,
           w.amount::text AS total, c.name AS customer_name, w.status::text AS status,
           (SELECT count(*) FROM write_off_lines l WHERE l.write_off_id = w.id) AS line_count
    FROM write_offs w
    JOIN branches b ON b.id = w.branch_id
    JOIN customers c ON c.id = w.customer_id
    JOIN users u ON u.id = w.requested_by
    WHERE w.organization_id = $1";

async fn write_offs(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows = match decided {
        None => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{WRITE_OFFS} AND w.status = 'requested' ORDER BY w.requested_at, w.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await
        }
        Some((by, since)) => {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "{WRITE_OFFS} AND w.decided_by = $2 AND w.decided_at >= $3
                   AND w.status IN ('posted', 'reversed', 'rejected')
                 ORDER BY w.decided_at DESC, w.id LIMIT $4"
            )))
            .bind(org.as_uuid())
            .bind(by.as_uuid())
            .bind(since)
            .bind(DONE_CAP)
            .fetch_all(&store.pool)
            .await
        }
    }
    .map_err(db)?;
    rows.iter()
        .map(|r| {
            let customer: String = r.try_get("customer_name").map_err(db)?;
            let mut t = base(r, TaskType::WriteOff, customer.clone())?;
            t.makers = makers(r, &["requested_by"])?;
            t.stake.push(StakePart::Total {
                amount: r.try_get("total").map_err(db)?,
            });
            t.stake.push(StakePart::Party { name: customer });
            t.stake.push(StakePart::Lines {
                count: r.try_get("line_count").map_err(db)?,
            });
            if decided.is_some() {
                let status: String = r.try_get("status").map_err(db)?;
                t.decision = Some(if status == "rejected" {
                    TaskDecision::Rejected
                } else {
                    TaskDecision::Approved
                });
                t.decided_at = decided_at(r)?;
            }
            Ok(t)
        })
        .collect()
}

const VAT_RELIEFS: &str = "
    SELECT v.write_off_id AS id, v.requested_by, u.display_name AS requested_by_name,
           v.requested_at, v.decided_at, w.branch_id, b.name AS branch_name,
           v.amount::text AS total, c.name AS customer_name, v.status::text AS status,
           v.ground
    FROM vat_relief_claims v
    JOIN write_offs w ON w.id = v.write_off_id
    JOIN branches b ON b.id = w.branch_id
    JOIN customers c ON c.id = w.customer_id
    JOIN users u ON u.id = v.requested_by
    WHERE v.organization_id = $1";

async fn vat_reliefs(
    store: &PgDirectory,
    org: OrganizationId,
    decided: Option<(UserId, OffsetDateTime)>,
) -> AppResult<Vec<TaskRow>> {
    let rows =
        match decided {
            None => sqlx::query(sqlx::AssertSqlSafe(format!(
                "{VAT_RELIEFS} AND v.status = 'requested' ORDER BY v.requested_at, v.id LIMIT $2"
            )))
            .bind(org.as_uuid())
            .bind(WAITING_CAP)
            .fetch_all(&store.pool)
            .await,
            Some((by, since)) => {
                sqlx::query(sqlx::AssertSqlSafe(format!(
                    "{VAT_RELIEFS} AND v.decided_by = $2 AND v.decided_at >= $3
                   AND v.status IN ('claimed', 'refunded', 'refused', 'rejected')
                 ORDER BY v.decided_at DESC, v.id LIMIT $4"
                )))
                .bind(org.as_uuid())
                .bind(by.as_uuid())
                .bind(since)
                .bind(DONE_CAP)
                .fetch_all(&store.pool)
                .await
            }
        }
        .map_err(db)?;
    rows.iter()
        .map(|r| {
            let customer: String = r.try_get("customer_name").map_err(db)?;
            let ground: String = r.try_get("ground").map_err(db)?;
            let mut t = base(r, TaskType::VatRelief, customer.clone())?;
            t.makers = makers(r, &["requested_by"])?;
            t.stake.push(StakePart::Total {
                amount: r.try_get("total").map_err(db)?,
            });
            t.stake.push(StakePart::Party { name: customer });
            t.stake.push(StakePart::Reason {
                text: if ground == "insolvency" {
                    "VAT relief: the customer is insolvent".into()
                } else {
                    "VAT relief: the invoices are old enough".into()
                },
            });
            if decided.is_some() {
                let status: String = r.try_get("status").map_err(db)?;
                t.decision = Some(if status == "rejected" {
                    TaskDecision::Rejected
                } else {
                    TaskDecision::Approved
                });
                t.decided_at = decided_at(r)?;
            }
            Ok(t)
        })
        .collect()
}

impl TaskStore for PgDirectory {
    async fn waiting_tasks(
        &self,
        organization: OrganizationId,
        types: &[TaskType],
        sites: Option<&[BranchId]>,
        reach: &OrderExceptionReach,
        credit: &CreditTaskReach,
    ) -> AppResult<Vec<TaskRow>> {
        let wants = |t: TaskType| types.contains(&t);
        let mut out = Vec::new();
        if wants(TaskType::PriceChange) || wants(TaskType::PriceAgreement) {
            out.extend(
                price_changes(self, organization, None)
                    .await?
                    .into_iter()
                    .filter(|t| wants(t.task_type)),
            );
        }
        if wants(TaskType::CreditLimit) {
            out.extend(credit_requests(self, organization, None).await?);
        }
        if wants(TaskType::Transfer) {
            out.extend(transfers(self, organization, None, sites).await?);
        }
        if wants(TaskType::PurchaseOrder) {
            out.extend(orders(self, organization, None).await?);
        }
        if wants(TaskType::Catalogue) {
            out.extend(catalogue(self, organization, None).await?);
        }
        if wants(TaskType::QualityRelease) {
            out.extend(quality_waiting(self, organization, sites).await?);
        }
        if wants(TaskType::SalesOrder) {
            out.extend(order_exceptions(self, organization, None, sites, reach).await?);
        }
        if wants(TaskType::ShortPick) {
            out.extend(short_picks(self, organization, sites).await?);
        }
        if wants(TaskType::DeliveryRun) {
            out.extend(overdue_runs(self, organization, sites).await?);
        }
        if wants(TaskType::SupplierBill) {
            out.extend(bills(self, organization, None).await?);
        }
        if wants(TaskType::PaymentRun) {
            out.extend(runs(self, organization, None).await?);
        }
        if wants(TaskType::ManualAdjustment) {
            out.extend(adjustments(self, organization, None).await?);
        }
        if wants(TaskType::CreditNote) {
            out.extend(credit_notes(self, organization, None).await?);
        }
        if wants(TaskType::DeliveriesToInvoice) {
            out.extend(deliveries_to_invoice(self, organization).await?);
        }
        if wants(TaskType::CreditHold) {
            out.extend(credit_holds(self, organization, credit).await?);
        }
        if wants(TaskType::BrokenPromise) {
            out.extend(broken_promises(self, organization, credit).await?);
        }
        if wants(TaskType::WriteOff) {
            out.extend(write_offs(self, organization, None).await?);
        }
        if wants(TaskType::VatRelief) {
            out.extend(vat_reliefs(self, organization, None).await?);
        }
        if wants(TaskType::StockCount) {
            out.extend(stock_counts(self, organization, None, sites).await?);
        }
        if wants(TaskType::PaymentPhone) {
            out.extend(payment_phones(self, organization, None).await?);
        }
        if wants(TaskType::StoppedSeller) {
            out.extend(stopped_sellers(self, organization, sites).await?);
        }
        if wants(TaskType::BalanceHold) {
            out.extend(balance_holds(self, organization, None, sites).await?);
        }
        if wants(TaskType::QualityReview) {
            out.extend(quality_reviews(self, organization, None, sites).await?);
        }
        if wants(TaskType::Refund) {
            out.extend(refunds(self, organization, None).await?);
        }
        Ok(out)
    }

    async fn decided_tasks(
        &self,
        organization: OrganizationId,
        user: UserId,
        types: &[TaskType],
        since: OffsetDateTime,
    ) -> AppResult<Vec<TaskRow>> {
        let wants = |t: TaskType| types.contains(&t);
        let by = Some((user, since));
        let mut out = Vec::new();
        if wants(TaskType::PriceChange) || wants(TaskType::PriceAgreement) {
            out.extend(
                price_changes(self, organization, by)
                    .await?
                    .into_iter()
                    .filter(|t| wants(t.task_type)),
            );
        }
        if wants(TaskType::CreditLimit) {
            out.extend(credit_requests(self, organization, by).await?);
        }
        if wants(TaskType::Transfer) {
            out.extend(transfers(self, organization, by, None).await?);
        }
        if wants(TaskType::PurchaseOrder) {
            out.extend(orders(self, organization, by).await?);
        }
        if wants(TaskType::Catalogue) {
            out.extend(catalogue(self, organization, by).await?);
        }
        if wants(TaskType::QualityRelease) {
            out.extend(quality_decided(self, organization, user, since).await?);
        }
        if wants(TaskType::SalesOrder) {
            out.extend(
                order_exceptions(
                    self,
                    organization,
                    by,
                    None,
                    &OrderExceptionReach::default(),
                )
                .await?,
            );
        }
        if wants(TaskType::SupplierBill) {
            out.extend(bills(self, organization, by).await?);
        }
        if wants(TaskType::PaymentRun) {
            out.extend(runs(self, organization, by).await?);
        }
        if wants(TaskType::ManualAdjustment) {
            out.extend(adjustments(self, organization, by).await?);
        }
        if wants(TaskType::CreditNote) {
            out.extend(credit_notes(self, organization, by).await?);
        }
        if wants(TaskType::CreditHold) {
            out.extend(released_holds(self, organization, user, since).await?);
        }
        if wants(TaskType::WriteOff) {
            out.extend(write_offs(self, organization, by).await?);
        }
        if wants(TaskType::VatRelief) {
            out.extend(vat_reliefs(self, organization, by).await?);
        }
        if wants(TaskType::StockCount) {
            out.extend(stock_counts(self, organization, by, None).await?);
        }
        if wants(TaskType::PaymentPhone) {
            out.extend(payment_phones(self, organization, by).await?);
        }
        if wants(TaskType::BalanceHold) {
            out.extend(balance_holds(self, organization, by, None).await?);
        }
        if wants(TaskType::QualityReview) {
            out.extend(quality_reviews(self, organization, by, None).await?);
        }
        if wants(TaskType::Refund) {
            out.extend(refunds(self, organization, by).await?);
        }
        Ok(out)
    }
}
