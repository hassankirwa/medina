//! My Tasks over HTTP (plan `sales-customers`, phase 4; design X1): a credit limit request
//! waits for the director, not for finance who raised it nor for telesales; once approved it
//! moves to the director's "Done by me". Filters and paging are checked.
//!
//! Every customer and amount here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

async fn tasks(w: &World, user: &TestUser, query: &str) -> (StatusCode, Value) {
    Call::get(format!("/api/v1/my-tasks{query}"))
        .token(&user.token)
        .send(&w.app)
        .await
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_credit_request_waits_for_the_director_then_is_done(pool: PgPool) {
    let w = World::new(pool).await;
    let head = w
        .user("head@example.test", &["branch_manager"], &[w.br_a.id])
        .await;
    let finance = w
        .user("finance@example.test", &["finance_officer"], &[w.br_a.id])
        .await;
    let director = w.user("director@example.test", &["director"], &[]).await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;

    // Nothing waits yet.
    let (s, empty) = tasks(&w, &director, "").await;
    assert_eq!(s, StatusCode::OK, "{empty}");
    assert_eq!(empty["total"], 0);
    assert_eq!(empty["items"], json!([]));

    let (s, c) = Call::post("/api/v1/customers")
        .token(&head.token)
        .idempotency("tasks-customer")
        .json(json!({
            "name": "Example Pharmacy", "customer_type": "pharmacy", "home_branch_id": w.br_a.id,
            "price_level": "wholesale", "payment_terms": "days30",
        }))
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{c}");
    let customer = c["id"].as_str().expect("id");
    let (s, request) = Call::post(format!(
        "/api/v1/customers/{customer}/credit-limit-requests"
    ))
    .token(&finance.token)
    .idempotency("tasks-limit")
    .json(json!({"requested_limit": "75000.00", "reason": "Pays within terms"}))
    .send(&w.app)
    .await;
    assert_eq!(s, StatusCode::CREATED, "{request}");
    let request_id = request["id"].as_str().expect("id");

    // The director decides credit limits: the request waits for them.
    let (s, page) = tasks(&w, &director, "?view=waiting").await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(page["total"], 1);
    let task = &page["items"][0];
    assert_eq!(task["type"], "credit_limit");
    assert_eq!(task["document_id"], request_id);
    assert_eq!(task["number"], 1);
    assert_eq!(task["key"], format!("credit_limit:{request_id}"));
    assert_eq!(task["self_created"], false);
    assert!(
        task["title"]
            .as_str()
            .expect("title")
            .contains("Example Pharmacy")
    );
    assert!(task["requested_by"].is_string());
    assert_eq!(task["branch"]["id"], json!(w.br_a.id));
    assert_eq!(
        task["stake"],
        json!([{"kind": "limit_change", "from": null, "to": "75000.00"}])
    );
    assert_eq!(task["decision"], Value::Null);

    // Filters: by type, by branch.
    let (_, only) = tasks(&w, &director, "?type=purchase_order").await;
    assert_eq!(only["total"], 0);
    let (_, here) = tasks(&w, &director, &format!("?branch_id={}", w.br_a.id)).await;
    assert_eq!(here["total"], 1, "{here}");
    let (_, there) = tasks(&w, &director, &format!("?branch_id={}", w.br_b.id)).await;
    assert_eq!(there["total"], 0);

    // Finance raised it but holds no credit approval; telesales decides nothing.
    let (_, f) = tasks(&w, &finance, "?type=credit_limit").await;
    assert_eq!(f["total"], 0);
    let (s, a) = tasks(&w, &agent, "").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(a["total"], 0);

    // A branch filter only narrows: another branch shows nothing. Bad paging is refused.
    let (s, b) = tasks(&w, &agent, &format!("?branch_id={}", w.br_b.id)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(b["total"], 0);
    let (s, _) = tasks(&w, &director, "?limit=0").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, body) = tasks(&w, &director, "?after=credit_limit:nope").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, _) = tasks(&w, &director, "?type=nonsense").await;
    assert!(s.is_client_error());

    // Approved: no longer waiting, now in "Done by me".
    let (s, approved) = Call::post(format!(
        "/api/v1/credit-limit-requests/{request_id}/approve"
    ))
    .token(&director.token)
    .json(json!({"expected_version": 1}))
    .send(&w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{approved}");
    let (_, waiting) = tasks(&w, &director, "").await;
    assert_eq!(waiting["total"], 0);
    let (s, done) = tasks(&w, &director, "?view=done").await;
    assert_eq!(s, StatusCode::OK, "{done}");
    assert_eq!(done["total"], 1);
    assert_eq!(done["items"][0]["document_id"], request_id);
    assert_eq!(done["items"][0]["decision"], "approved");
    assert!(done["items"][0]["decided_at"].is_string());
    let (_, others) = tasks(&w, &finance, "?view=done").await;
    assert_eq!(others["total"], 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn tasks_need_a_session(pool: PgPool) {
    let w = World::new(pool).await;
    let (s, _) = Call::get("/api/v1/my-tasks").send(&w.app).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}
