//! Customers over HTTP (plan `sales-customers`, phase 1): create with contacts and addresses,
//! possible duplicates, retries, stale edits, status with a reason, history, routes, and who
//! may read and write where.
//!
//! Every customer and phone number here is made up.

use axum::http::StatusCode;
use medina_application::ports::customers::CustomerStore;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct Desk {
    w: World,
    /// sales_supervisor at BR-A: keeps and holds BR-A's customers.
    supervisor: TestUser,
    /// telesales_agent at MAIN only: keeps MAIN's customers, reads every customer.
    agent: TestUser,
    /// finance_officer at every branch: reads and holds, never edits.
    finance: TestUser,
    /// director: blocks and unblocks.
    director: TestUser,
    /// warehouse_operator: no customer access.
    warehouse: TestUser,
    m2: Uuid,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let all = [w.main.id, w.br_a.id, w.br_b.id];
        let route = w
            .directory
            .ensure_route(w.org.id, w.br_a.id, "M2", "Nyali")
            .await
            .expect("route");
        Self {
            supervisor: w
                .user(
                    "supervisor@example.test",
                    &["sales_supervisor"],
                    &[w.br_a.id],
                )
                .await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.main.id])
                .await,
            finance: w
                .user("finance@example.test", &["finance_officer"], &all)
                .await,
            director: w.user("director@example.test", &["director"], &all).await,
            warehouse: w
                .user(
                    "warehouse@example.test",
                    &["warehouse_operator"],
                    &[w.main.id],
                )
                .await,
            m2: route.id.as_uuid(),
            w,
        }
    }

    fn body(&self, name: &str, branch: Uuid, phone: &str) -> Value {
        json!({
            "name": name, "customer_type": "pharmacy", "home_branch_id": branch,
            "price_level": "wholesale", "payment_terms": "days30",
            "contacts": [
                {"name": "Amina Hassan", "purpose": "orders", "phone": phone, "is_primary": true},
                {"name": "Salim Omar", "purpose": "accounts", "email": "accounts@example.test"},
            ],
            "addresses": [
                {"label": "Main shop", "address": "Links Road, Nyali", "town": "Mombasa",
                 "route_id": self.m2, "delivery_days": ["fri", "tue"]},
            ],
        })
    }

    async fn create(&self, user: &TestUser, key: &str, body: Value) -> (StatusCode, Value) {
        Call::post("/api/v1/customers")
            .token(&user.token)
            .idempotency(key)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

fn status_of<'a>(
    c: &Value,
    user: &'a TestUser,
    version: i64,
    status: &str,
    reason: &str,
) -> Call<'a> {
    Call::post(format!("{}/status", path(c)))
        .token(&user.token)
        .json(json!({"expected_version": version, "status": status, "reason": reason}))
}

fn path(customer: &Value) -> String {
    format!("/api/v1/customers/{}", customer["id"].as_str().expect("id"))
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_customer_is_kept_with_contacts_and_addresses(pool: PgPool) {
    let d = Desk::new(pool).await;
    let body = d.body("Coast Care Pharmacy", d.w.br_a.id.as_uuid(), "0712 345 678");
    let (status, c) = d.create(&d.supervisor, "cus-1", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{c}");
    assert_eq!(c["code"], "CUS-00001");
    assert_eq!(c["status"], "active");
    assert_eq!(c["version"], 1);
    // Left out, documents are branded (BD-58).
    assert_eq!(c["document_style"], "branded");
    assert_eq!(c["contacts"][0]["phone_normalized"], "+254712345678");
    assert_eq!(c["addresses"][0]["route_code"], "M2");
    assert_eq!(c["addresses"][0]["delivery_days"], json!(["tue", "fri"]));
    assert_eq!(c["addresses"][0]["is_default"], true);

    // A retry with the same key is the same customer, not a duplicate of itself.
    let (status, again) = d.create(&d.supervisor, "cus-1", body.clone()).await;
    assert_eq!(
        (status, &again["id"]),
        (StatusCode::CREATED, &c["id"]),
        "{again}"
    );

    // Every reader finds it, by name, code or phone, wherever they work.
    for q in ["coast", "00001", "0712%20345", "%2B2547123"] {
        let (status, page) = d.get(&d.agent, &format!("/api/v1/customers?q={q}")).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        assert_eq!(
            page["items"].as_array().map(Vec::len),
            Some(1),
            "q={q}: {page}"
        );
    }
    let (_, page) = d.get(&d.agent, "/api/v1/customers?q=lakeview").await;
    assert_eq!(page["items"], json!([]));
    let (_, page) = d
        .get(&d.finance, &format!("/api/v1/customers?route_id={}", d.m2))
        .await;
    let row = &page["items"][0];
    assert_eq!(
        (
            &row["town"],
            &row["route_code"],
            &row["primary_phone"],
            &row["contacts_count"]
        ),
        (
            &json!("Mombasa"),
            &json!("M2"),
            &json!("0712 345 678"),
            &json!(2)
        )
    );
    let (status, _) = d.get(&d.warehouse, "/api/v1/customers").await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // History shows the creation.
    let (status, history) = d.get(&d.agent, &format!("{}/history", path(&c))).await;
    assert_eq!(status, StatusCode::OK, "{history}");
    assert_eq!(history["items"][0]["action"], "customer.created");

    // Routes are listed for pickers.
    let (_, routes) = d
        .get(
            &d.agent,
            &format!("/api/v1/delivery-routes?branch_id={}", d.w.br_a.id),
        )
        .await;
    assert_eq!(routes["items"][0]["code"], "M2");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_possible_duplicate_needs_confirming(pool: PgPool) {
    let d = Desk::new(pool).await;
    let branch = d.w.br_a.id.as_uuid();
    let (status, first) = d
        .create(
            &d.supervisor,
            "a",
            d.body("Coast Care Pharmacy", branch, "0712 345 678"),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");

    // Same phone in another form, different name.
    let other = d.body("Nyali Health Shop", branch, "+254 712 345 678");
    let (status, refused) = d.create(&d.supervisor, "b", other.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(code(&refused), "POSSIBLE_DUPLICATE");
    assert_eq!(refused["details"]["candidates"][0]["id"], first["id"]);
    assert_eq!(
        refused["details"]["candidates"][0]["reasons"],
        json!(["same_phone"])
    );
    // Same name with "Ltd": the name matches.
    let (_, found) = Call::post("/api/v1/customers/duplicates")
        .token(&d.agent.token)
        .json(json!({"name": "Coast Care Pharmacy Ltd", "phones": ["07"]}))
        .send(&d.w.app)
        .await;
    assert_eq!(found["items"][0]["reasons"], json!(["same_name"]));

    // Confirmed: saved. The same key is free, since nothing was written the first time.
    let mut confirmed = other;
    confirmed["confirm_not_duplicate"] = json!(true);
    let (status, second) = d.create(&d.supervisor, "c", confirmed).await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    assert_eq!(second["code"], "CUS-00002");
}

#[sqlx::test(migrations = "../../migrations")]
async fn edits_need_the_home_branch_and_the_current_version(pool: PgPool) {
    let d = Desk::new(pool).await;
    let branch = d.w.br_a.id.as_uuid();
    let (_, c) = d
        .create(
            &d.supervisor,
            "a",
            d.body("Coast Care Pharmacy", branch, "0712 345 678"),
        )
        .await;

    // The MAIN agent reads it but cannot create or edit at BR-A.
    let (status, _) = d.get(&d.agent, &path(&c)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, denied) = d
        .create(
            &d.agent,
            "x",
            d.body("Other Pharmacy", branch, "0722 000 001"),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
    let mut edit = d.body("Coast Care Pharmacy", branch, "0712 345 678");
    edit["expected_version"] = json!(1);
    let (status, _) = Call::put(path(&c))
        .token(&d.agent.token)
        .json(edit.clone())
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Finance reads but does not edit.
    let (status, _) = Call::put(path(&c))
        .token(&d.finance.token)
        .json(edit.clone())
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // The supervisor edits; a second edit on the old version is refused.
    edit["notes"] = json!("Prefers deliveries before 11:00.");
    edit["contacts"] = json!([]);
    edit["document_style"] = json!("plain");
    let (status, edited) = Call::put(path(&c))
        .token(&d.supervisor.token)
        .json(edit.clone())
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(
        (
            &edited["version"],
            &edited["contacts"],
            &edited["document_style"]
        ),
        (&json!(2), &json!([]), &json!("plain"))
    );
    let (status, stale) = Call::put(path(&c))
        .token(&d.supervisor.token)
        .json(edit.clone())
        .send(&d.w.app)
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );

    // An edit that leaves the document style out keeps it as it is.
    let mut without_style = edit.clone();
    without_style["expected_version"] = json!(2);
    without_style
        .as_object_mut()
        .expect("object")
        .remove("document_style");
    let (status, kept) = Call::put(path(&c))
        .token(&d.supervisor.token)
        .json(without_style)
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    assert_eq!(
        (&kept["version"], &kept["document_style"]),
        (&json!(3), &json!("plain"))
    );

    // Moving it to MAIN needs manage at MAIN too.
    edit["expected_version"] = json!(3);
    edit["home_branch_id"] = json!(d.w.main.id);
    let (status, _) = Call::put(path(&c))
        .token(&d.supervisor.token)
        .json(edit)
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Field errors are named; a non-walk-in needs a home branch.
    let mut bad = d.body(" ", branch, "12");
    bad["home_branch_id"] = Value::Null;
    bad["kra_pin"] = json!("A123");
    let (status, invalid) = d.create(&d.supervisor, "bad", bad).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let fields: Vec<&str> = invalid["details"]["fields"]
        .as_array()
        .expect("fields")
        .iter()
        .map(|f| f["field"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        fields,
        ["name", "kra_pin", "home_branch_id", "contacts[0].phone"]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn holds_and_blocks_carry_a_reason_and_the_right_permission(pool: PgPool) {
    let d = Desk::new(pool).await;
    let branch = d.w.br_a.id.as_uuid();
    let (_, c) = d
        .create(
            &d.supervisor,
            "a",
            d.body("Coast Care Pharmacy", branch, "0712 345 678"),
        )
        .await;

    let (status, body) = status_of(&c, &d.finance, 1, "on_hold", " ")
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, _) = status_of(&c, &d.agent, 1, "on_hold", "Overdue")
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "telesales cannot hold");
    let (status, held) = status_of(&c, &d.finance, 1, "on_hold", "Overdue 41 days")
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{held}");
    assert_eq!(
        (&held["status"], &held["status_reason"]),
        (&json!("on_hold"), &json!("Overdue 41 days"))
    );
    let (status, _) = status_of(&c, &d.finance, 2, "blocked", "Collections")
        .send(&d.w.app)
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "finance holds but does not block"
    );
    let (status, blocked) = status_of(&c, &d.director, 2, "blocked", "Collections")
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{blocked}");
    let (status, stale) = status_of(&c, &d.director, 2, "active", "Settled")
        .send(&d.w.app)
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );
    let (status, active) = status_of(&c, &d.director, 3, "active", "Settled")
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(active["status_reason"], Value::Null);

    let (_, history) = d.get(&d.agent, &format!("{}/history", path(&c))).await;
    let actions: Vec<&str> = history["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|e| e["action"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        actions,
        [
            "customer.unblocked",
            "customer.blocked",
            "customer.held",
            "customer.created"
        ]
    );
    assert_eq!(history["items"][1]["reason"], "Collections");
}

#[sqlx::test(migrations = "../../migrations")]
async fn walk_in_accounts_and_other_organizations(pool: PgPool) {
    let d = Desk::new(pool).await;
    let walk_in = json!({
        "name": "Cash walk-in", "customer_type": "walk_in", "price_level": "retail",
        "payment_terms": "cash",
    });
    let (status, c) = d.create(&d.agent, "w", walk_in).await;
    assert_eq!(status, StatusCode::CREATED, "{c}");
    assert_eq!(c["home_branch_id"], Value::Null);

    // Another organization's member never sees it.
    let outsider =
        d.w.user_in(
            &d.w.other_org,
            "outsider@example.test",
            &["sales_supervisor"],
            &[d.w.other_branch.id],
        )
        .await;
    let (status, _) = d.get(&outsider, &path(&c)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (_, page) = d.get(&outsider, "/api/v1/customers").await;
    assert_eq!(page["items"], json!([]));
    // A home branch of another organization is refused.
    let mut foreign = d.body(
        "Foreign Pharmacy",
        d.w.other_branch.id.as_uuid(),
        "0733 000 001",
    );
    foreign["addresses"] = json!([]);
    let (status, _) = d.create(&outsider, "f", foreign).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "their own branch is fine for them"
    );
    let mut crossing = d.body("Crossing Pharmacy", d.w.br_a.id.as_uuid(), "0733 000 002");
    crossing["addresses"] = json!([]);
    let (status, _) = d.create(&outsider, "g", crossing).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
