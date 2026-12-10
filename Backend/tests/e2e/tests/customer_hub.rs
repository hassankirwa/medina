//! The customer page as the hub over HTTP (plan `customer-hub`, H1): the summary per role,
//! licence expiry, contacts one at a time, and documents.
//!
//! Every customer, person and number here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

struct Desk {
    w: World,
    /// branch_manager at BR-A: keeps BR-A's customers and agreements.
    head: TestUser,
    /// finance_officer at BR-A: records balances, sees the age bands, never edits customers.
    finance: TestUser,
    /// director: approves limits.
    director: TestUser,
    /// telesales_agent at BR-A: reads and keeps customers, no age bands.
    agent: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        Self {
            head: w
                .user("head@example.test", &["branch_manager"], &[w.br_a.id])
                .await,
            finance: w
                .user("finance@example.test", &["finance_officer"], &[w.br_a.id])
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            w,
        }
    }

    async fn customer(&self, extra: Value) -> Value {
        let mut body = json!({
            "name": "Coast Care Pharmacy", "customer_type": "pharmacy",
            "home_branch_id": self.w.br_a.id, "price_level": "wholesale",
            "payment_terms": "days30",
            "contacts": [
                {"name": "Amina Hassan", "purpose": "orders", "phone": "0712 345 678",
                 "is_primary": true},
            ],
        });
        for (k, v) in extra.as_object().expect("object") {
            body[k] = v.clone();
        }
        let (s, c) = Call::post("/api/v1/customers")
            .token(&self.head.token)
            .idempotency(&uuid::Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{c}");
        c
    }

    async fn summary(&self, user: &TestUser, id: &str) -> Value {
        let (s, body) = Call::get(format!("/api/v1/customers/{id}/summary"))
            .token(&user.token)
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
        body
    }
}

fn id(c: &Value) -> &str {
    c["id"].as_str().expect("id")
}

/// Today at the organization's branches, as the API reads it.
async fn today(w: &World) -> time::Date {
    sqlx::query_scalar(
        "SELECT COALESCE(max((now() AT TIME ZONE timezone)::date),
                         (now() AT TIME ZONE 'Africa/Nairobi')::date)
         FROM branches WHERE organization_id = $1 AND active",
    )
    .bind(w.org.id.as_uuid())
    .fetch_one(&w.pool)
    .await
    .expect("today")
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_summary_carries_credit_licence_and_counts_per_role(pool: PgPool) {
    let d = Desk::new(pool).await;
    let today = today(&d.w).await;
    let expires = today + time::Duration::days(10);
    let c = d
        .customer(json!({"ppb_licence": "PPB/R/2026/0118",
                         "ppb_licence_expires_on": expires.to_string()}))
        .await;
    let cid = id(&c);
    assert_eq!(c["ppb_licence_expires_on"], expires.to_string());

    // A limit of 100,000.00 approved, then a balance with 12,400.00 overdue.
    let (s, request) = Call::post(format!("/api/v1/customers/{cid}/credit-limit-requests"))
        .token(&d.finance.token)
        .idempotency("limit-1")
        .json(json!({"requested_limit": "100000.00", "reason": "Pays within terms"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{request}");
    let (s, body) = Call::post(format!(
        "/api/v1/credit-limit-requests/{}/approve",
        id(&request)
    ))
    .token(&d.director.token)
    .json(json!({"expected_version": 1}))
    .send(&d.w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body) = Call::post(format!("/api/v1/customers/{cid}/balances"))
        .token(&d.finance.token)
        .idempotency("balance-1")
        .json(json!({"as_of": today.to_string(), "balance": "94800.00",
                     "not_due": "82400.00", "days_31_60": "12400.00"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");

    let finance = d.summary(&d.finance, cid).await;
    assert_eq!(finance["code"], c["code"]);
    assert_eq!(finance["licence_status"], "expiring");
    assert_eq!(finance["licence_days_left"], 10);
    assert_eq!(finance["balance_source"], "recorded");
    let credit = &finance["credit"];
    assert_eq!(credit["credit_limit"], "100000.00");
    assert_eq!(credit["balance"], "94800.00");
    assert_eq!(credit["open_orders"], "0.00");
    assert_eq!(credit["used"], "94800.00");
    assert_eq!(credit["available"], "5200.00");
    assert_eq!(credit["overdue"], "12400.00");
    assert_eq!(credit["ageing"]["days_31_60"], "12400.00");
    assert_eq!(finance["counts"]["contacts"], 1);
    assert_eq!(finance["counts"]["documents"], 0);
    assert_eq!(finance["counts"]["open_limit_request"], false);

    // Sales see the figures, not the age bands (BD-51).
    let agent = d.summary(&d.agent, cid).await;
    assert_eq!(agent["credit"]["available"], "5200.00");
    assert_eq!(agent["credit"]["overdue"], "12400.00");
    assert!(agent["credit"]["ageing"].is_null());
    assert_eq!(agent["counts"]["active_agreements"], 0);

    // The list finds it as expiring; not as expired.
    for (filter, found) in [("expiring", 1), ("expired", 0)] {
        let (s, page) = Call::get(format!("/api/v1/customers?licence={filter}"))
            .token(&d.agent.token)
            .send(&d.w.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{page}");
        assert_eq!(
            page["items"].as_array().expect("items").len(),
            found,
            "{filter}"
        );
    }

    // Someone without customer access reads nothing.
    let outsider =
        d.w.user(
            "warehouse@example.test",
            &["warehouse_operator"],
            &[d.w.main.id],
        )
        .await;
    let (s, _) = Call::get(format!("/api/v1/customers/{cid}/summary"))
        .token(&outsider.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_expired_licence_and_a_bad_date(pool: PgPool) {
    let d = Desk::new(pool).await;
    let (s, body) = Call::post("/api/v1/customers")
        .token(&d.head.token)
        .idempotency("bad-date")
        .json(
            json!({"name": "Ridge Chemists", "customer_type": "pharmacy",
                     "home_branch_id": d.w.br_a.id, "price_level": "wholesale",
                     "payment_terms": "cash", "ppb_licence_expires_on": "31/12/2026"}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["details"]["fields"][0]["field"],
        "ppb_licence_expires_on"
    );
    let c = d
        .customer(json!({"ppb_licence_expires_on": "2020-01-31"}))
        .await;
    let summary = d.summary(&d.head, id(&c)).await;
    assert_eq!(summary["licence_status"], "expired");
    let none = d
        .customer(json!({"name": "Hill Clinic", "customer_type": "clinic",
                                 "contacts": []}))
        .await;
    assert_eq!(
        d.summary(&d.head, id(&none)).await["licence_status"],
        "none"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn contacts_are_added_edited_and_removed_one_at_a_time(pool: PgPool) {
    let d = Desk::new(pool).await;
    let c = d.customer(json!({})).await;
    let cid = id(&c);
    let contacts = format!("/api/v1/customers/{cid}/contacts");
    let first = c["contacts"][0]["id"]
        .as_str()
        .expect("contact id")
        .to_owned();

    let (s, added) = Call::post(&contacts)
        .token(&d.head.token)
        .json(
            json!({"expected_version": 1, "name": "Salim Omar", "purpose": "accounts",
                     "email": "accounts@example.test", "is_primary": true,
                     "receives_statements": true, "receives_invoices": true}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{added}");
    assert_eq!(added["version"], 2);
    assert_eq!(added["contacts"][1]["receives_statements"], true);
    assert_eq!(
        added["contacts"][0]["id"],
        first.as_str(),
        "others keep their ids"
    );
    let salim = added["contacts"][1]["id"].as_str().expect("id").to_owned();

    // A stale version is refused.
    let (s, body) = Call::post(&contacts)
        .token(&d.head.token)
        .json(json!({"expected_version": 1, "name": "Late", "purpose": "orders"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "VERSION_CONFLICT");

    // Field errors name the contact's own fields.
    let (s, body) = Call::put(format!("{contacts}/{salim}"))
        .token(&d.head.token)
        .json(
            json!({"expected_version": 2, "name": "Salim Omar", "purpose": "accounts",
                     "phone": "12"}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "phone");

    let (s, edited) = Call::put(format!("{contacts}/{salim}"))
        .token(&d.head.token)
        .json(
            json!({"expected_version": 2, "name": "Salim Omar Said", "purpose": "accounts",
                     "receives_statements": true}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{edited}");
    assert_eq!(edited["contacts"][1]["id"], salim.as_str());
    assert_eq!(edited["contacts"][1]["name"], "Salim Omar Said");
    assert_eq!(edited["contacts"][1]["receives_invoices"], false);

    // Customers are found by any contact's name.
    let (_, page) = Call::get("/api/v1/customers?q=salim")
        .token(&d.agent.token)
        .send(&d.w.app)
        .await;
    assert_eq!(page["items"][0]["id"], cid);

    // Finance read but do not keep contacts.
    let (s, _) = Call::delete(format!("{contacts}/{salim}?expected_version=3"))
        .token(&d.finance.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, removed) = Call::delete(format!("{contacts}/{salim}?expected_version=3"))
        .token(&d.head.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{removed}");
    assert_eq!(removed["contacts"].as_array().expect("contacts").len(), 1);
    let (s, _) = Call::delete(format!("{contacts}/{salim}?expected_version=4"))
        .token(&d.head.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // The whole-customer edit still works and keeps ids sent back.
    let mut body = json!({
        "expected_version": 4, "name": "Coast Care Pharmacy", "customer_type": "pharmacy",
        "home_branch_id": d.w.br_a.id, "price_level": "wholesale", "payment_terms": "days30",
        "contacts": [{"id": first, "name": "Amina H.", "purpose": "orders", "is_primary": true}],
    });
    let (s, put) = Call::put(format!("/api/v1/customers/{cid}"))
        .token(&d.head.token)
        .json(body.clone())
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{put}");
    assert_eq!(put["contacts"][0]["id"], first.as_str());

    // Up to 200 contacts.
    body["expected_version"] = json!(5);
    body["contacts"] = json!(
        (0..201)
            .map(|i| json!({"name": format!("Person {i}"), "purpose": "orders"}))
            .collect::<Vec<_>>()
    );
    let (s, err) = Call::put(format!("/api/v1/customers/{cid}"))
        .token(&d.head.token)
        .json(body.clone())
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{err}");
    body["contacts"].as_array_mut().expect("contacts").pop();
    let (s, many) = Call::put(format!("/api/v1/customers/{cid}"))
        .token(&d.head.token)
        .json(body)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{many}");
    assert_eq!(many["contacts"].as_array().expect("contacts").len(), 200);
}

const PDF: &[u8] = b"%PDF-1.4\n% synthetic test licence\n%%EOF\n";

#[sqlx::test(migrations = "../../migrations")]
async fn documents_are_uploaded_downloaded_and_removed_by_their_uploader(pool: PgPool) {
    let d = Desk::new(pool).await;
    let c = d.customer(json!({})).await;
    let cid = id(&c);
    let docs = format!("/api/v1/customers/{cid}/documents");
    fn upload<'a>(docs: &str, user: &'a TestUser, bytes: &[u8]) -> Call<'a> {
        Call::post(format!(
            "{docs}?kind=licence&file_name=C%3A%5Cscans%5Clicence.pdf&note=2027%20renewal"
        ))
        .token(&user.token)
        .bytes("application/octet-stream", bytes)
    }
    // Not a PDF, JPEG or PNG.
    let (s, body) = upload(&docs, &d.head, b"<html></html>")
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "file");
    // Finance read customers but do not keep their documents.
    let (s, _) = upload(&docs, &d.finance, PDF).send(&d.w.app).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, doc) = upload(&docs, &d.head, PDF).send(&d.w.app).await;
    assert_eq!(s, StatusCode::CREATED, "{doc}");
    assert_eq!(doc["file_name"], "licence.pdf");
    assert_eq!(doc["content_type"], "application/pdf");
    assert_eq!(doc["can_remove"], true);
    let (s, body) = upload(&docs, &d.head, PDF).send(&d.w.app).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "DUPLICATE_DOCUMENT");

    let (s, list) = Call::get(&docs).token(&d.agent.token).send(&d.w.app).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["can_remove"], false);
    let doc_id = doc["id"].as_str().expect("id");
    let (s, headers, bytes) = Call::get(format!("{docs}/{doc_id}/content"))
        .token(&d.agent.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(bytes, PDF);
    assert_eq!(headers["content-type"], "application/pdf");
    assert!(
        headers["content-disposition"]
            .to_str()
            .expect("header")
            .contains("licence.pdf")
    );
    assert_eq!(d.summary(&d.agent, cid).await["counts"]["documents"], 1);

    // Only the uploader or a super administrator removes it.
    let (s, _) = Call::delete(format!("{docs}/{doc_id}"))
        .token(&d.agent.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let owner =
        d.w.user("owner@example.test", &["super_admin"], &[d.w.main.id])
            .await;
    let (s, _) = Call::delete(format!("{docs}/{doc_id}"))
        .token(&owner.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (_, list) = Call::get(&docs).token(&d.head.token).send(&d.w.app).await;
    assert_eq!(list["items"].as_array().expect("items").len(), 0);

    // Both are in the customer's history.
    let (_, history) = Call::get(format!("/api/v1/customers/{cid}/history"))
        .token(&d.head.token)
        .send(&d.w.app)
        .await;
    let actions: Vec<&str> = history["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|e| e["action"].as_str())
        .collect();
    assert!(actions.contains(&"customer.document_added"), "{actions:?}");
    assert!(
        actions.contains(&"customer.document_removed"),
        "{actions:?}"
    );
}
