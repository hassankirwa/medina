//! `dev demo-seed` on a fresh database: every sales and finance stage is there, as the dev
//! user whose job it is, and a second run adds nothing.

use medina_application::context::{Actor, Page};
use medina_application::ports::sales_orders::ExceptionDecisionInput;
use medina_application::ports::store::{IdentityStore, OrganizationStore};
use medina_application::sales_orders;
use medina_domain::sales::orders::ExceptionDecision;
use medina_domain::shared::ids::{SalesOrderId, SkuId};
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;

use crate::demo::tests::LIST;

async fn counts(pool: &PgPool, sql: &str) -> Vec<(String, i64)> {
    sqlx::query_as(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_all(pool)
        .await
        .expect(sql)
}

fn rows(expected: &[(&str, i64)]) -> Vec<(String, i64)> {
    expected
        .iter()
        .map(|(k, n)| ((*k).to_owned(), *n))
        .collect()
}

/// The row count of every table: a second run must leave each alone.
async fn footprint(pool: &PgPool) -> Vec<(String, i64)> {
    let tables: Vec<(String,)> = sqlx::query_as(
        "SELECT table_name::text FROM information_schema.tables
         WHERE table_schema = 'public' AND table_type = 'BASE TABLE' ORDER BY 1",
    )
    .fetch_all(pool)
    .await
    .expect("tables");
    let mut out = Vec::new();
    for (table,) in tables {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(pool)
                .await
                .expect("count");
        out.push((table, n));
    }
    out
}

/// The whole command, as `main` runs it: the seed, optionally the synthetic product list,
/// then the demo seed. Returns the demo seed's report and the products stocked at MAIN.
async fn command(pool: &PgPool, with_list: bool) -> (crate::demo_seed::Report, Vec<SkuId>) {
    let store = PgDirectory::new(pool.clone());
    let operator = Actor::OperatorCli {
        label: "cli:test".into(),
    };
    crate::seed::run(&store, &operator).await.expect("seed");
    let org = store
        .find_organization(crate::seed::ORG_CODE)
        .await
        .expect("organization")
        .expect("organization");
    let stocked = if with_list {
        crate::demo::run(&store, &org, "list.csv", LIST.as_bytes())
            .await
            .expect("demo data")
            .stocked_at_main
    } else {
        Vec::new()
    };
    let report = crate::demo_seed::run(&store, &org, &stocked)
        .await
        .expect("demo seed");
    println!("{report}");
    (report, stocked)
}

async fn count(pool: &PgPool, sql: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_one(pool)
        .await
        .expect(sql)
}

const ORDERS: &[(&str, i64)] = &[
    ("awaiting_approval", 2),
    ("cancelled", 1),
    ("confirmed", 3),
    ("delivered", 7),
    ("dispatched", 2),
    ("draft", 2),
    ("packed", 2),
    ("picking", 3),
];

async fn assert_stages(pool: &PgPool) {
    let by_status =
        |table: &str| format!("SELECT status::text, count(*) FROM {table} GROUP BY 1 ORDER BY 1");
    assert_eq!(
        counts(pool, &by_status("sales_orders")).await,
        rows(ORDERS),
        "an order at every stage"
    );
    assert_eq!(
        counts(pool, &by_status("delivery_runs")).await,
        rows(&[("completed", 2), ("dispatched", 1), ("planned", 1)])
    );
    assert_eq!(
        counts(pool, &by_status("sales_invoices")).await,
        rows(&[("draft", 1), ("issued", 5)]),
        "five issued, one left a draft"
    );
    assert_eq!(
        counts(
            pool,
            "SELECT method::text, count(*) FROM customer_payments GROUP BY 1 ORDER BY 1"
        )
        .await,
        rows(&[
            ("bank_transfer", 1),
            ("cash", 1),
            ("cheque", 1),
            ("mpesa", 1)
        ])
    );
    assert_eq!(
        counts(pool, &by_status("credit_notes")).await,
        rows(&[("awaiting_approval", 1), ("posted", 1)])
    );
    assert_eq!(
        counts(pool, &by_status("supplier_bills")).await,
        rows(&[("awaiting_approval", 1), ("posted", 2)])
    );
    assert_eq!(
        counts(pool, &by_status("payment_runs")).await,
        rows(&[("paid", 1)])
    );
    assert_eq!(
        counts(pool, &by_status("opening_invoice_imports")).await,
        rows(&[("applied", 1)])
    );
    assert_eq!(
        counts(pool, &by_status("write_offs")).await,
        rows(&[("requested", 1)])
    );
    assert_eq!(
        counts(pool, &by_status("manual_adjustments")).await,
        rows(&[("awaiting_approval", 1)])
    );
    // The part payment's receipt is on the statement: matched as it came in. The other two
    // lines stay open: one suggests the customer whose phone paid, one has no one to suggest.
    assert_eq!(
        counts(pool, &by_status("statement_lines")).await,
        rows(&[("matched", 1), ("suggested", 1), ("unmatched", 1)])
    );
    // What sits around the records: the call and callback at Branch A, and Ngong Road's
    // collector, promise, note, statement marked sent, evidence and credit hold.
    for (what, sql, expected) in [
        ("calls", "SELECT count(*) FROM sales_calls", 1),
        ("callbacks", "SELECT count(*) FROM sales_callbacks", 1),
        (
            "collectors",
            "SELECT count(*) FROM collection_assignments",
            1,
        ),
        ("promises", "SELECT count(*) FROM payment_promises", 1),
        ("notes", "SELECT count(*) FROM collection_notes", 1),
        (
            "statements sent",
            "SELECT count(*) FROM statement_run_customers WHERE sent_at IS NOT NULL",
            1,
        ),
        ("evidence", "SELECT count(*) FROM write_off_evidence", 1),
        (
            "Ngong Road on hold",
            "SELECT count(*) FROM customers WHERE status = 'on_hold' AND name LIKE 'Ngong Road%'",
            1,
        ),
    ] {
        assert_eq!(count(pool, sql).await, expected, "{what}");
    }
    // One delivery was made after the drafts: it waits on the ready-to-invoice list.
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT d.order_id) FROM sales_deliveries d
         WHERE NOT EXISTS (SELECT 1 FROM sales_invoices i WHERE i.order_id = d.order_id)",
    )
    .fetch_one(pool)
    .await
    .expect("waiting");
    assert_eq!(waiting, 1, "one delivery waits for its invoice");
    // Sales and finance records are made by people, never by the operator.
    let by_operator: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events
         WHERE actor_type <> 'user'
           AND (action LIKE 'sales.%' OR action LIKE 'finance.%' OR action LIKE 'delivery.%')",
    )
    .fetch_one(pool)
    .await
    .expect("audit");
    assert_eq!(by_operator, 0, "every sales and finance step has a person");
    assert_warehouse_tasks(pool).await;
}

/// My Tasks lists the same orders the warehouse board holds at each stage: one row per order
/// to pick, to pack and to send out.
async fn assert_warehouse_tasks(pool: &PgPool) {
    use medina_application::ports::tasks::{TaskStore, TaskType};
    let store = PgDirectory::new(pool.clone());
    let org = store
        .find_organization(crate::seed::ORG_CODE)
        .await
        .expect("organization")
        .expect("organization");
    let tasks = store
        .waiting_tasks(
            org.id,
            &[
                TaskType::OrderPick,
                TaskType::OrderPack,
                TaskType::OrderDispatch,
            ],
            None,
            &Default::default(),
            &Default::default(),
        )
        .await
        .expect("warehouse tasks");
    assert!(!tasks.is_empty(), "the seed leaves warehouse work");
    const OPEN: &str = "o.status IN ('confirmed', 'picking', 'packed', 'dispatched', \
                        'partly_delivered')";
    for (task_type, lines) in [
        (
            TaskType::OrderPick,
            "EXISTS (SELECT 1 FROM sales_order_lines l \
                     WHERE l.order_id = o.id AND l.reserved_quantity > 0) \
             OR EXISTS (SELECT 1 FROM pick_list_lines pl \
                        WHERE pl.order_id = o.id AND pl.status = 'pending')",
        ),
        (
            TaskType::OrderPack,
            "EXISTS (SELECT 1 FROM sales_order_lines l \
                     WHERE l.order_id = o.id AND l.staged_quantity > 0)",
        ),
        (
            TaskType::OrderDispatch,
            "EXISTS (SELECT 1 FROM sales_order_lines l \
                     WHERE l.order_id = o.id AND l.packed_quantity > 0)",
        ),
    ] {
        let listed = tasks.iter().filter(|t| t.task_type == task_type).count() as i64;
        let held = count(
            pool,
            &format!("SELECT count(*) FROM sales_orders o WHERE {OPEN} AND ({lines})"),
        )
        .await;
        assert_eq!(listed, held, "{}", task_type.as_str());
    }
    // Packing shuts out whoever picked the order, so the pickers come with the task.
    assert!(
        tasks
            .iter()
            .filter(|t| t.task_type == TaskType::OrderPack)
            .all(|t| !t.makers.is_empty())
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn demo_seed_leaves_every_sales_and_finance_stage_and_runs_again(pool: PgPool) {
    let (report, stocked) = command(&pool, true).await;
    assert_stages(&pool).await;
    // Products of the list are priced and sold, not only the seed's four.
    assert!(report.priced > 4, "{} products priced", report.priced);
    let sold: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT sku_id) FROM sales_order_lines WHERE sku_id = ANY($1)",
    )
    .bind(stocked.iter().map(|s| s.as_uuid()).collect::<Vec<_>>())
    .fetch_one(&pool)
    .await
    .expect("sold");
    assert!(sold > 0, "no product of the list is on an order");

    // The whole command again, the way a second `dev demo-seed` runs it.
    let before = footprint(&pool).await;
    command(&pool, true).await;
    let after = footprint(&pool).await;
    let changed: Vec<_> = before.iter().zip(&after).filter(|(b, a)| b != a).collect();
    assert!(changed.is_empty(), "a second run adds nothing: {changed:?}");
    assert_stages(&pool).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn demo_seed_works_without_the_product_list(pool: PgPool) {
    let (report, _) = command(&pool, false).await;
    assert_eq!(report.priced, 4, "only the seed's four products");
    assert_stages(&pool).await;
}

/// A database seeded before the branches were named after cities gets the new names; a
/// name an administrator chose stays.
#[sqlx::test(migrations = "../../migrations")]
async fn seed_renames_only_branches_with_their_old_seeded_name(pool: PgPool) {
    let store = PgDirectory::new(pool.clone());
    let operator = Actor::OperatorCli {
        label: "cli:test".into(),
    };
    crate::seed::run(&store, &operator).await.expect("seed");
    sqlx::query(
        "UPDATE branches SET name = CASE code
             WHEN 'MAIN' THEN 'Main Warehouse (dev)'
             WHEN 'BR-A' THEN 'Branch A (dev)'
             WHEN 'BR-B' THEN 'Coast (chosen)'
             WHEN 'NAROK' THEN 'Mara (chosen)'
             ELSE name END",
    )
    .execute(&pool)
    .await
    .expect("old names");
    crate::seed::run(&store, &operator).await.expect("again");
    // The name BR-A had for a few days, between the two seeds.
    sqlx::query("UPDATE branches SET name = 'Kisumu (dev)' WHERE code = 'BR-A'")
        .execute(&pool)
        .await
        .expect("second old name");
    crate::seed::run(&store, &operator).await.expect("third");
    let names: Vec<(String, String)> =
        sqlx::query_as("SELECT code::text, name::text FROM branches ORDER BY code")
            .fetch_all(&pool)
            .await
            .expect("names");
    let names: Vec<(&str, &str)> = names.iter().map(|(c, n)| (&**c, &**n)).collect();
    assert_eq!(
        names,
        [
            ("BOMET", "Bomet (dev)"),
            ("BR-A", "Kakamega (dev)"),
            ("BR-B", "Coast (chosen)"),
            ("GARISSA", "Garissa (dev)"),
            ("KERICHO", "Kericho (dev)"),
            ("MAIN", "Nairobi (dev)"),
            ("MALINDI", "Malindi (dev)"),
            ("MIGORI", "Migori (dev)"),
            ("NAKURU", "Nakuru (dev)"),
            ("NANDI", "Nandi (dev)"),
            ("NAROK", "Mara (chosen)")
        ]
    );
}

/// What people do to the demo between two runs must not stop the second one: a head
/// rejects one waiting order (it goes back to a draft), and the other's four-hour stock
/// hold runs out.
#[sqlx::test(migrations = "../../migrations")]
async fn demo_seed_runs_again_after_a_rejection_and_an_expired_hold(pool: PgPool) {
    command(&pool, false).await;
    let store = PgDirectory::new(pool.clone());
    let org = store
        .find_organization(crate::seed::ORG_CODE)
        .await
        .expect("organization")
        .expect("organization");
    let members = store
        .list_members(
            org.id,
            Page::new(Some(Page::MAX_LIMIT), None).expect("page"),
        )
        .await
        .expect("members")
        .items;
    let head = crate::prototype::act_as(&store, &org, &members, "head.main@medina.test")
        .await
        .expect("head.main");
    let rejected: uuid::Uuid = sqlx::query_scalar(
        "SELECT id FROM sales_orders WHERE source_reference = 'DEMO w-awaiting'",
    )
    .fetch_one(&pool)
    .await
    .expect("the order waiting at MAIN");
    let id = SalesOrderId::from_uuid(rejected);
    let view = sales_orders::get(&store, &head, id).await.expect("order");
    sales_orders::decide(
        &store,
        &head,
        &head.command(None, Some(crate::prototype::prefixed_key("test", "reject"))),
        id,
        &ExceptionDecisionInput {
            expected_version: view.order.version,
            exception: view.decidable[0],
            decision: ExceptionDecision::Reject,
            comment: Some("Too far under the list price".into()),
        },
    )
    .await
    .expect("reject");
    sqlx::query(
        "UPDATE sales_orders SET hold_expires_at = now() - interval '1 hour'
         WHERE status = 'awaiting_approval'",
    )
    .execute(&pool)
    .await
    .expect("expire the hold");

    command(&pool, false).await;

    // The rejected order stays a draft; the other one waits again, with a fresh hold.
    let by_reference = |reference: &str| {
        format!("SELECT count(*) FROM sales_orders WHERE source_reference = '{reference}' AND ")
    };
    assert_eq!(
        count(
            &pool,
            &(by_reference("DEMO w-awaiting") + "status = 'draft'")
        )
        .await,
        1,
        "a rejected order is left as the head decided"
    );
    assert_eq!(
        count(
            &pool,
            &(by_reference("DEMO a-awaiting")
                + "status = 'awaiting_approval' AND hold_expires_at > now()")
        )
        .await,
        1,
        "an expired hold is taken again"
    );
    assert_eq!(count(&pool, "SELECT count(*) FROM sales_orders").await, 22);
}
