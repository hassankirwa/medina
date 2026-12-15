//! Telesales over HTTP (plan `sales-orders`, phase 4; rule 10): call records entered by hand,
//! one call at a time per agent, ending a call with the order taken in it, callbacks from open
//! to completed (scheduling the next) or cancelled, stale edits, who may do what, and the call
//! desk's buckets.
//!
//! Fixtures are synthetic ("Synthcall").

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

const CALLS: &str = "/api/v1/calls";
const CALLBACKS: &str = "/api/v1/callbacks";
const DESK: &str = "/api/v1/telesales/desk";

fn id(v: &Value) -> String {
    v["id"].as_str().expect("id").to_owned()
}

fn at(offset: Duration) -> String {
    (OffsetDateTime::now_utc() + offset)
        .format(&Rfc3339)
        .expect("rfc3339")
}

struct Desk {
    w: World,
    customer: String,
    other_customer: String,
    /// telesales_agent at MAIN.
    agent: TestUser,
    /// another telesales_agent at MAIN.
    agent2: TestUser,
    /// telesales_agent at BR-A only.
    agent_a: TestUser,
    /// sales_clerk at MAIN: no sales.callback.manage.
    clerk: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let main = [w.main.id];
        let head = w
            .user("head@example.test", &["branch_manager"], &main)
            .await;
        let mut customers = Vec::new();
        for (n, name) in ["Synthcall Pharmacy", "Synthcall Clinic"]
            .iter()
            .enumerate()
        {
            let (s, c) = Call::post("/api/v1/customers")
                .token(&head.token)
                .idempotency(&format!("customer-{n}"))
                .json(json!({
                    "name": name, "customer_type": "pharmacy",
                    "home_branch_id": w.main.id, "price_level": "wholesale",
                    "payment_terms": "cash",
                }))
                .send(&w.app)
                .await;
            assert_eq!(s, StatusCode::CREATED, "{c}");
            customers.push(id(&c));
        }
        Self {
            customer: customers[0].clone(),
            other_customer: customers[1].clone(),
            agent: w
                .user("agent@example.test", &["telesales_agent"], &main)
                .await,
            agent2: w
                .user("agent2@example.test", &["telesales_agent"], &main)
                .await,
            agent_a: w
                .user("agent.a@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            clerk: w.user("clerk@example.test", &["sales_clerk"], &main).await,
            w,
        }
    }

    async fn user_id(&self, email: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
            .bind(email)
            .fetch_one(&self.w.pool)
            .await
            .expect("user id")
    }

    async fn start(&self, who: &TestUser, key: &str, customer: &str) -> (StatusCode, Value) {
        Call::post(CALLS)
            .token(&who.token)
            .idempotency(key)
            .json(json!({"site_id": self.w.main.id, "customer_id": customer,
                         "direction": "inbound", "phone": "0700 000 000"}))
            .send(&self.w.app)
            .await
    }

    /// A draft order of `customer`, written straight into the table (orders have their own
    /// tests; a call only links to one).
    async fn order(&self, customer: &str, number: i32) -> Uuid {
        let user = self.user_id("agent@example.test").await;
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO sales_orders (id, organization_id, number, customer_id, site_id, channel,
                 fulfilment, makers, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, 'phone', 'collect', ARRAY[$6::uuid], $6, $6)",
        )
        .bind(id)
        .bind(self.w.org.id.as_uuid())
        .bind(number)
        .bind(customer.parse::<Uuid>().expect("uuid"))
        .bind(self.w.main.id.as_uuid())
        .bind(user)
        .execute(&self.w.pool)
        .await
        .expect("order");
        id
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_call_is_started_ended_with_its_order_and_listed(pool: PgPool) {
    let d = Desk::new(pool).await;
    let (s, call) = d.start(&d.agent, "call-1", &d.customer).await;
    assert_eq!(s, StatusCode::CREATED, "{call}");
    assert_eq!(call["reference"], "CALL-00001");
    assert_eq!(call["status"], "in_progress");
    assert_eq!(call["customer_name"], "Synthcall Pharmacy");

    // A retry with the same key returns the same call; a second call while on one is refused.
    let (s, again) = d.start(&d.agent, "call-1", &d.customer).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(again["id"], call["id"]);
    let (s, busy) = d.start(&d.agent, "call-2", &d.customer).await;
    assert_eq!(busy["code"], "CALL_IN_PROGRESS", "{s} {busy}");

    // The desk shows the call in progress.
    let (s, desk) = Call::get(DESK).token(&d.agent.token).send(&d.w.app).await;
    assert_eq!(s, StatusCode::OK, "{desk}");
    assert_eq!(desk["open_call"]["id"], call["id"]);

    let end = format!("{CALLS}/{}/end", id(&call));
    // Order taken needs the order; an order of another customer is refused.
    let (s, e) = Call::post(&end)
        .token(&d.agent.token)
        .idempotency("end-0")
        .json(json!({"expected_version": 1, "outcome": "order_taken"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    let foreign = d.order(&d.other_customer, 1).await;
    let (s, e) = Call::post(&end)
        .token(&d.agent.token)
        .idempotency("end-1")
        .json(json!({"expected_version": 1, "outcome": "order_taken", "order_id": foreign}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    // Only the agent on the call ends it.
    let order = d.order(&d.customer, 2).await;
    let (s, e) = Call::post(&end)
        .token(&d.agent2.token)
        .idempotency("end-2")
        .json(json!({"expected_version": 1, "outcome": "order_taken", "order_id": order}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{e}");
    // A stale version is 409.
    let (s, e) = Call::post(&end)
        .token(&d.agent.token)
        .idempotency("end-3")
        .json(json!({"expected_version": 7, "outcome": "order_taken", "order_id": order}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{e}");
    let (s, ended) = Call::post(&end)
        .token(&d.agent.token)
        .idempotency("end-4")
        .json(
            json!({"expected_version": 1, "outcome": "order_taken", "order_id": order,
                     "notes": "Wants delivery on Friday", "duration_seconds": 245}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{ended}");
    assert_eq!(ended["status"], "ended");
    assert_eq!(ended["duration_seconds"], 245);
    assert_eq!(ended["order_reference"], "SO-00002");
    // The order names the call that took it.
    let (s, linked) = Call::get(format!("/api/v1/sales-orders/{order}"))
        .token(&d.agent.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{linked}");
    assert_eq!(linked["calls"][0]["reference"], "CALL-00001", "{linked}");
    assert_eq!(linked["calls"][0]["direction"], "inbound");
    assert_eq!(linked["calls"][0]["outcome"], "order_taken");
    assert_eq!(linked["calls"][0]["agent_name"], "Test User");
    assert_eq!(linked["calls"][0]["callback_reason"], Value::Null);
    let (s, e) = Call::post(&end)
        .token(&d.agent.token)
        .idempotency("end-5")
        .json(json!({"expected_version": 2, "outcome": "information"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "already ended: {e}");

    // A call already made is recorded with its start time; duration from start to now.
    let (s, past) = Call::post(CALLS)
        .token(&d.agent.token)
        .idempotency("call-past")
        .json(json!({"site_id": d.w.main.id, "customer_id": d.customer,
                     "direction": "outbound", "started_at": at(Duration::minutes(-10))}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{past}");
    let (s, past) = Call::post(format!("{CALLS}/{}/end", id(&past)))
        .token(&d.agent.token)
        .idempotency("end-past")
        .json(json!({"expected_version": 1, "outcome": "no_answer"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{past}");
    let secs = past["duration_seconds"].as_i64().expect("duration");
    assert!((590..=700).contains(&secs), "{secs}");

    // The customer's Calls tab lists both, newest first; the other customer's is empty.
    let (s, list) = Call::get(format!("{CALLS}?customer_id={}", d.customer))
        .token(&d.agent2.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let refs: Vec<&str> = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|c| c["reference"].as_str().expect("ref"))
        .collect();
    // The refused second call took no number.
    assert_eq!(refs, ["CALL-00002", "CALL-00001"]);
    let (_, mine) = Call::get(format!("{CALLS}?mine=true"))
        .token(&d.agent2.token)
        .send(&d.w.app)
        .await;
    assert_eq!(mine["items"].as_array().expect("items").len(), 0);

    // Audit trail.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_type = 'sales_call' ORDER BY seq",
    )
    .fetch_all(&d.w.pool)
    .await
    .expect("audit");
    assert_eq!(
        actions,
        [
            "sales.call.started",
            "sales.call.ended",
            "sales.call.started",
            "sales.call.ended"
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn who_works_calls_where(pool: PgPool) {
    let d = Desk::new(pool).await;
    // A sales clerk holds no sales.callback.manage.
    let (s, e) = d.start(&d.clerk, "clerk-call", &d.customer).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{e}");
    let (s, _) = Call::get(DESK).token(&d.clerk.token).send(&d.w.app).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // An agent at BR-A cannot record a call at MAIN, nor see MAIN's calls.
    let (s, e) = d.start(&d.agent_a, "a-call", &d.customer).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{e}");
    let (_, call) = d.start(&d.agent, "main-call", &d.customer).await;
    let (s, _) = Call::get(format!("{CALLS}/{}", id(&call)))
        .token(&d.agent_a.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // A callback cannot be given to someone who does not take callbacks at the site.
    let clerk = d.user_id("clerk@example.test").await;
    let (s, e) = Call::post(CALLBACKS)
        .token(&d.agent.token)
        .idempotency("cb-clerk")
        .json(
            json!({"site_id": d.w.main.id, "customer_id": d.customer, "assignee_id": clerk,
                     "due_at": at(Duration::hours(1)), "reason": "Price list"}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    let agent_a = d.user_id("agent.a@example.test").await;
    let (s, e) = Call::post(CALLBACKS)
        .token(&d.agent.token)
        .idempotency("cb-agent-a")
        .json(
            json!({"site_id": d.w.main.id, "customer_id": d.customer, "assignee_id": agent_a,
                     "due_at": at(Duration::hours(1)), "reason": "Price list"}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    // In the past is refused.
    let (s, e) = Call::post(CALLBACKS)
        .token(&d.agent.token)
        .idempotency("cb-past")
        .json(json!({"site_id": d.w.main.id, "customer_id": d.customer,
                     "due_at": at(Duration::hours(-1)), "reason": "Price list"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn callbacks_run_from_open_to_completed_and_fill_the_desk(pool: PgPool) {
    let d = Desk::new(pool).await;
    let agent2 = d.user_id("agent2@example.test").await;
    let mut ids = Vec::new();
    // Overdue, due now, later (within the hour: still today in Nairobi unless near midnight),
    // and next week.
    for (n, (offset, reason)) in [
        (Duration::minutes(-4), "Due now"),
        (Duration::minutes(50), "Later"),
        (Duration::days(8), "Next week"),
    ]
    .into_iter()
    .enumerate()
    {
        let (s, cb) = Call::post(CALLBACKS)
            .token(&d.agent.token)
            .idempotency(&format!("cb-{n}"))
            .json(json!({"site_id": d.w.main.id, "customer_id": d.customer,
                         "due_at": at(offset), "reason": reason}))
            .send(&d.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{cb}");
        assert_eq!(cb["status"], "open");
        ids.push(id(&cb));
    }
    // One made overdue directly (the API refuses a due time in the past).
    sqlx::query("UPDATE sales_callbacks SET due_at = now() - interval '2 hours' WHERE id = $1")
        .bind(ids[1].parse::<Uuid>().expect("uuid"))
        .execute(&d.w.pool)
        .await
        .expect("overdue");

    let (s, desk) = Call::get(DESK).token(&d.agent.token).send(&d.w.app).await;
    assert_eq!(s, StatusCode::OK, "{desk}");
    let reasons = |k: &str| -> Vec<String> {
        desk[k]
            .as_array()
            .expect(k)
            .iter()
            .map(|c| c["reason"].as_str().expect("reason").to_owned())
            .collect()
    };
    assert_eq!(reasons("overdue"), ["Later"]);
    assert_eq!(reasons("due_now"), ["Due now"]);
    assert_eq!(reasons("upcoming"), ["Next week"]);
    // agent2's desk is empty.
    let (_, other) = Call::get(DESK).token(&d.agent2.token).send(&d.w.app).await;
    assert_eq!(other["due_now"].as_array().expect("due_now").len(), 0);

    // Reschedule and reassign; a stale version is 409.
    let cb = format!("{CALLBACKS}/{}", ids[2]);
    let (s, e) = Call::put(&cb)
        .token(&d.agent.token)
        .idempotency("move-stale")
        .json(json!({"expected_version": 5, "due_at": at(Duration::days(9)), "reason": "Moved"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{e}");
    let (s, moved) = Call::put(&cb)
        .token(&d.agent.token)
        .idempotency("move")
        .json(
            json!({"expected_version": 1, "due_at": at(Duration::days(9)),
                     "reason": "Moved", "assignee_id": agent2}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{moved}");
    assert_eq!(moved["assignee_id"], json!(agent2));
    assert_eq!(moved["version"], 2);

    // Start, then complete with the call that did it and the next callback.
    let due = format!("{CALLBACKS}/{}", ids[0]);
    let (s, started) = Call::post(format!("{due}/start"))
        .token(&d.agent.token)
        .idempotency("start")
        .json(json!({"expected_version": 1}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{started}");
    assert_eq!(started["status"], "in_progress");
    let (_, call) = Call::post(CALLS)
        .token(&d.agent.token)
        .idempotency("cb-call")
        .json(json!({"site_id": d.w.main.id, "customer_id": d.customer,
                     "direction": "outbound", "callback_id": ids[0]}))
        .send(&d.w.app)
        .await;
    let (s, done) = Call::post(format!("{due}/complete"))
        .token(&d.agent.token)
        .idempotency("complete")
        .json(
            json!({"expected_version": 2, "outcome": "Will order after stock count",
                     "call_id": id(&call),
                     "next": {"due_at": at(Duration::days(2)), "reason": "Take the order"}}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "completed");
    assert_eq!(done["completed_call_id"], call["id"]);
    let next = done["next_callback_id"].as_str().expect("next");
    let (s, next) = Call::get(format!("{CALLBACKS}/{next}"))
        .token(&d.agent.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(next["reason"], "Take the order");
    assert_eq!(next["source_call_id"], call["id"]);
    // A completed callback cannot be cancelled.
    let (s, e) = Call::post(format!("{due}/cancel"))
        .token(&d.agent.token)
        .idempotency("cancel-done")
        .json(json!({"expected_version": 3, "reason": "No"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{e}");

    // Cancel the overdue one with a reason.
    let (s, cancelled) = Call::post(format!("{CALLBACKS}/{}/cancel", ids[1]))
        .token(&d.agent.token)
        .idempotency("cancel")
        .json(json!({"expected_version": 1, "reason": "Customer closed for December"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["outcome"], "Customer closed for December");

    // The customer's callbacks: open ones first, earliest due.
    let (s, list) = Call::get(format!("{CALLBACKS}?customer_id={}&state=open", d.customer))
        .token(&d.agent.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let open: Vec<&str> = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|c| c["reason"].as_str().expect("reason"))
        .collect();
    assert_eq!(open, ["Take the order", "Moved"]);
    let (_, closed) = Call::get(format!(
        "{CALLBACKS}?customer_id={}&state=closed",
        d.customer
    ))
    .token(&d.agent.token)
    .send(&d.w.app)
    .await;
    assert_eq!(closed["items"].as_array().expect("items").len(), 2);
}
