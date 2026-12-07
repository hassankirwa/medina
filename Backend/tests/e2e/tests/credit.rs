//! Customer credit over HTTP (plan `sales-customers`, phase 2; BD-48, BD-51): a limit
//! requested by finance and approved by a director, never the requester; balances by hand
//! (the latest in force) and from a file applied once; who sees which credit figures.
//!
//! Every customer, code and amount here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

struct Desk {
    w: World,
    /// branch_manager at BR-A: keeps customers, imports them.
    head: TestUser,
    /// finance_officer: requests limits, records balances (`customers.credit.manage`).
    finance: TestUser,
    /// director: approves limits (`customers.credit.approve`).
    director: TestUser,
    /// telesales_agent at BR-A: reads customers, no credit detail.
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

    /// A new customer at BR-A: (id, code).
    async fn customer(&self, name: &str) -> (String, String) {
        let (s, c) = Call::post("/api/v1/customers")
            .token(&self.head.token)
            .idempotency(&format!("customer-{}", name.replace(' ', "-")))
            .json(json!({
                "name": name, "customer_type": "pharmacy", "home_branch_id": self.w.br_a.id,
                "price_level": "wholesale", "payment_terms": "days30",
            }))
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{c}");
        (
            c["id"].as_str().expect("id").into(),
            c["code"].as_str().expect("code").into(),
        )
    }

    async fn request(
        &self,
        user: &TestUser,
        customer: &str,
        key: &str,
        limit: &str,
    ) -> (StatusCode, Value) {
        Call::post(format!(
            "/api/v1/customers/{customer}/credit-limit-requests"
        ))
        .token(&user.token)
        .idempotency(key)
        .json(json!({"requested_limit": limit, "reason": "Pays within terms"}))
        .send(&self.w.app)
        .await
    }

    async fn decide(
        &self,
        user: &TestUser,
        request: &Value,
        step: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let id = request["id"].as_str().expect("id");
        Call::post(format!("/api/v1/credit-limit-requests/{id}/{step}"))
            .token(&user.token)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn balance(&self, customer: &str, key: &str, body: Value) -> (StatusCode, Value) {
        Call::post(format!("/api/v1/customers/{customer}/balances"))
            .token(&self.finance.token)
            .idempotency(key)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn credit_of(&self, user: &TestUser, customer: &str) -> Value {
        let (s, c) = Call::get(format!("/api/v1/customers/{customer}"))
            .token(&user.token)
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{c}");
        c["credit"].clone()
    }
}

/// Today in the organization's time zone, as the API dates balances.
async fn today(w: &World) -> String {
    let d: String = sqlx::query_scalar(
        "SELECT COALESCE(max((now() AT TIME ZONE timezone)::date),
                         (now() AT TIME ZONE 'Africa/Nairobi')::date)::text
         FROM branches WHERE organization_id = $1 AND active",
    )
    .bind(w.org.id.as_uuid())
    .fetch_one(&w.pool)
    .await
    .expect("today");
    d
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_limit_is_requested_then_approved_by_a_director(pool: PgPool) {
    let d = Desk::new(pool).await;
    let (id, _) = d.customer("Example Pharmacy").await;

    // Cash only until a limit is approved.
    let credit = d.credit_of(&d.agent, &id).await;
    assert_eq!(credit["credit_limit"], Value::Null);
    assert_eq!(credit["used"], "0.00");
    assert_eq!(credit["open_orders"], "0.00");

    // Telesales cannot request a limit.
    let (s, _) = d.request(&d.agent, &id, "r-agent", "100000.00").await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, request) = d.request(&d.finance, &id, "r-1", "100,000").await;
    assert_eq!(s, StatusCode::CREATED, "{request}");
    assert_eq!(request["code"], "CLR-00001");
    assert_eq!(request["status"], "submitted");
    assert_eq!(request["current_limit"], Value::Null);
    assert_eq!(request["requested_limit"], "100000.00");
    assert_eq!(request["change"], "100000.00");
    // The same key replays the request.
    let (s, again) = d.request(&d.finance, &id, "r-1", "100,000").await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(again["id"], request["id"]);
    // One open request per customer.
    let (s, open) = d.request(&d.finance, &id, "r-2", "120000.00").await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(open["code"], "LIMIT_REQUEST_OPEN");
    assert_eq!(
        d.credit_of(&d.agent, &id).await["pending_limit_request"]["code"],
        "CLR-00001"
    );

    // Finance cannot approve; a director can, but must name the version and a reject reason.
    let (s, _) = d
        .decide(
            &d.finance,
            &request,
            "approve",
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = d
        .decide(
            &d.director,
            &request,
            "reject",
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "comment");
    let (s, _) = d
        .decide(
            &d.director,
            &request,
            "approve",
            json!({"expected_version": 9}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, approved) = d
        .decide(
            &d.director,
            &request,
            "approve",
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    assert!(approved["decided_by_name"].is_string());
    let (s, body) = d
        .decide(
            &d.director,
            &approved,
            "reject",
            json!({"expected_version": 2, "comment": "late"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    let credit = d.credit_of(&d.agent, &id).await;
    assert_eq!(credit["credit_limit"], "100000.00");
    assert_eq!(credit["available"], "100000.00");
    assert_eq!(credit["pending_limit_request"], Value::Null);
    // The same limit again would change nothing.
    let (s, same) = d.request(&d.finance, &id, "r-3", "100000").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{same}");

    // Only the requester withdraws.
    let (s, raise) = d.request(&d.finance, &id, "r-4", "130000.00").await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(raise["code"], "CLR-00002");
    assert_eq!(raise["current_limit"], "100000.00");
    assert_eq!(raise["change"], "30000.00");
    let (s, _) = d
        .decide(
            &d.director,
            &raise,
            "withdraw",
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, withdrawn) = d
        .decide(
            &d.finance,
            &raise,
            "withdraw",
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{withdrawn}");
    assert_eq!(withdrawn["status"], "withdrawn");

    // The requests, newest first, filtered by status; the customer's history shows them.
    let (s, list) = Call::get("/api/v1/credit-limit-requests?status=approved")
        .token(&d.director.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list["items"].as_array().expect("items").len(), 1);
    let (_, history) = Call::get(format!("/api/v1/customers/{id}/history"))
        .token(&d.head.token)
        .send(&d.w.app)
        .await;
    let actions: Vec<&str> = history["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|e| e["action"].as_str())
        .collect();
    assert!(
        actions.contains(&"customer.credit_limit_approved"),
        "{actions:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn nobody_approves_their_own_request(pool: PgPool) {
    let d = Desk::new(pool).await;
    let (id, _) = d.customer("Example Chemists").await;
    // A super admin holds both credit permissions, yet cannot approve or reject their own.
    let owner = d.w.user("owner@example.test", &["super_admin"], &[]).await;
    let (s, request) = d.request(&owner, &id, "own-1", "50000.00").await;
    assert_eq!(s, StatusCode::CREATED, "{request}");
    let (s, body) = d
        .decide(&owner, &request, "approve", json!({"expected_version": 1}))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "SELF_APPROVAL");
    let (s, body) = d
        .decide(
            &owner,
            &request,
            "reject",
            json!({"expected_version": 1, "comment": "no"}),
        )
        .await;
    assert_eq!(body["code"], "SELF_APPROVAL", "{s}");

    // The database refuses it too.
    let refused = sqlx::query(
        "UPDATE credit_limit_requests SET status = 'approved', decided_by = requested_by,
             decided_at = now() WHERE id = $1::uuid",
    )
    .bind(request["id"].as_str().expect("id"))
    .execute(&d.w.pool)
    .await;
    assert!(refused.is_err());
    // And a limit cannot be set without an approved request.
    let refused = sqlx::query(
        "UPDATE customers SET credit_limit = 1.00, credit_limit_request_id = $2::uuid
         WHERE id = $1::uuid",
    )
    .bind(&id)
    .bind(request["id"].as_str().expect("id"))
    .execute(&d.w.pool)
    .await;
    assert!(refused.is_err());
}

#[sqlx::test(migrations = "../../migrations")]
async fn balances_give_the_credit_summary_and_only_credit_staff_see_ageing(pool: PgPool) {
    let d = Desk::new(pool).await;
    let (id, _) = d.customer("Example Pharmacy").await;
    let (_, request) = d.request(&d.finance, &id, "r-1", "100000.00").await;
    let (s, _) = d
        .decide(
            &d.director,
            &request,
            "approve",
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let today = today(&d.w).await;

    // Bands must add up to the balance.
    let (s, body) = d
        .balance(
            &id,
            "b-bad",
            json!({"as_of": today, "balance": "94800.00",
                                       "not_due": "80000.00", "days_31_60": "12400.00"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["details"]["fields"][0]["field"], "balance");
    // Not dated in the future.
    let (s, _) = d
        .balance(
            &id,
            "b-future",
            json!({"as_of": "2999-01-01", "balance": "1.00"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    // Telesales cannot record one.
    let (s, _) = Call::post(format!("/api/v1/customers/{id}/balances"))
        .token(&d.agent.token)
        .idempotency("b-agent")
        .json(json!({"as_of": today, "balance": "1.00"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, balance) = d
        .balance(
            &id,
            "b-1",
            json!({"as_of": today, "balance": "94,800",
                                     "not_due": "82400", "days_31_60": "12400.00"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{balance}");
    assert_eq!(balance["source"], "manual");
    assert_eq!(balance["overdue"], "12400.00");
    // An older balance recorded later does not replace it.
    let (s, _) = d
        .balance(
            &id,
            "b-old",
            json!({"as_of": "2026-01-01", "balance": "500.00"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);

    // Telesales: limit, used, available, overdue; no age bands.
    let credit = d.credit_of(&d.agent, &id).await;
    assert_eq!(credit["balance"], "94800.00");
    assert_eq!(credit["balance_as_of"], today.as_str());
    assert_eq!(credit["used"], "94800.00");
    assert_eq!(credit["available"], "5200.00");
    assert_eq!(credit["overdue"], "12400.00");
    assert_eq!(credit["used_percent"], "94.8");
    assert_eq!(credit["over_limit"], false);
    assert_eq!(credit["ageing"], Value::Null);
    for path in [
        format!("/api/v1/customers/{id}/balances"),
        "/api/v1/customers/credit".to_string(),
        "/api/v1/credit-limit-requests".to_string(),
        "/api/v1/balance-uploads".to_string(),
    ] {
        let (s, _) = Call::get(&path).token(&d.agent.token).send(&d.w.app).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{path}");
    }
    // Finance sees the bands and the history, the one in force first.
    let credit = d.credit_of(&d.finance, &id).await;
    assert_eq!(credit["ageing"]["days_31_60"], "12400.00");
    assert_eq!(credit["ageing"]["not_due"], "82400.00");
    let (s, history) = Call::get(format!("/api/v1/customers/{id}/balances"))
        .token(&d.finance.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(history["items"][0]["balance"], "94800.00");
    assert_eq!(history["items"][1]["balance"], "500.00");

    // A newer balance over the limit: over_limit in the list, the summary and credit control.
    let (s, _) = d
        .balance(
            &id,
            "b-2",
            json!({"as_of": today, "balance": "120000.00",
                                     "days_1_30": "20000.00"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let (other, _) = d.customer("Example Clinic").await;
    let (s, list) = Call::get("/api/v1/customers?over_limit=true")
        .token(&d.agent.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    let items = list["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], id.as_str());
    assert_eq!(items[0]["credit"]["available"], "-20000.00");
    assert_eq!(items[0]["credit"]["over_limit"], true);
    assert_eq!(items[0]["credit"]["used_percent"], "120.0");
    let (_, all) = Call::get("/api/v1/customers")
        .token(&d.agent.token)
        .send(&d.w.app)
        .await;
    let cash = all["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|c| c["id"] == other.as_str())
        .expect("other");
    assert_eq!(cash["credit"]["credit_limit"], Value::Null);
    assert_eq!(cash["credit"]["balance"], Value::Null);

    let (s, control) = Call::get("/api/v1/customers/credit?over_limit=true")
        .token(&d.director.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{control}");
    assert_eq!(control["items"].as_array().expect("items").len(), 1);
    assert_eq!(
        control["items"][0]["credit"]["ageing"]["days_1_30"],
        "20000.00"
    );
    let (_, overdue) = Call::get("/api/v1/customers/credit?overdue_30_plus=true")
        .token(&d.finance.token)
        .send(&d.w.app)
        .await;
    assert_eq!(overdue["items"].as_array().expect("items").len(), 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_balance_file_is_previewed_then_applied_once(pool: PgPool) {
    let d = Desk::new(pool).await;
    let (id, code) = d.customer("Example Pharmacy").await;
    let file = format!(
        "Account Code,Balance,Current,1-30,31-60,61-90,Over 90,As at\n\
         {code},94800.00,82400.00,0,12400.00,0,0,\n\
         CUS-99999,10.00,,,,,,\n\
         {code},1.00,,,,,,\n"
    );
    fn check<'a>(user: &'a TestUser, name: &str, file: &'a str) -> Call<'a> {
        Call::post(format!("/api/v1/balance-uploads?file_name={name}"))
            .token(&user.token)
            .csv(file.as_bytes())
    }
    let (s, _) = check(&d.agent, "balances.csv", &file).send(&d.w.app).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let (s, run) = check(&d.finance, "balances.csv", &file)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    assert_eq!(run["status"], "checked");
    assert_eq!(run["total_rows"], 3);
    assert_eq!(run["ok_rows"], 1, "{run}");
    assert_eq!(run["error_rows"], 2);
    assert_eq!(run["rows"][0]["customer_id"], id.as_str());
    assert_eq!(run["rows"][0]["checked"]["days_31_60"], "12400.00");
    assert_eq!(run["rows"][1]["errors"][0]["field"], "customer_code");
    // Nothing is recorded by the check.
    assert_eq!(d.credit_of(&d.finance, &id).await["balance"], Value::Null);

    let run_id = run["id"].as_str().expect("id");
    let (s, applied) = Call::post(format!("/api/v1/balance-uploads/{run_id}/apply"))
        .token(&d.finance.token)
        .idempotency("apply-1")
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    assert_eq!(applied["status"], "applied");
    assert_eq!(applied["applied_rows"], 1);
    let credit = d.credit_of(&d.finance, &id).await;
    assert_eq!(credit["balance"], "94800.00");
    assert_eq!(credit["overdue"], "12400.00");
    let (_, history) = Call::get(format!("/api/v1/customers/{id}/balances"))
        .token(&d.finance.token)
        .send(&d.w.app)
        .await;
    assert_eq!(history["items"][0]["source"], "upload");
    assert_eq!(history["items"][0]["upload_run_id"], run_id);

    // The same file again: checked, but applying it is refused.
    let (s, second) = check(&d.finance, "balances-again.csv", &file)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED);
    let second_id = second["id"].as_str().expect("id");
    let (s, refused) = Call::post(format!("/api/v1/balance-uploads/{second_id}/apply"))
        .token(&d.finance.token)
        .idempotency("apply-2")
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["code"], "FILE_ALREADY_IMPORTED");

    let (s, runs) = Call::get("/api/v1/balance-uploads")
        .token(&d.director.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(runs["items"].as_array().expect("items").len(), 2);
    let (s, _, bytes) = Call::get("/api/v1/balance-uploads/template")
        .token(&d.finance.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        String::from_utf8(bytes)
            .expect("utf8")
            .starts_with("customer_code,balance")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_imports_credit_limits_become_requests(pool: PgPool) {
    let d = Desk::new(pool).await;
    let file = "legacy_code,name,customer_type,home_branch_code,price_level,payment_terms,credit_limit\n\
                L1,Example Pharmacy,Pharmacy,BR-A,Wholesale,30 days,100000.00\n\
                L2,Example Clinic,Clinic,BR-A,Retail,Cash,\n";
    let (s, run) = Call::post("/api/v1/customer-imports?file_name=customers.csv")
        .token(&d.head.token)
        .csv(file.as_bytes())
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    let run_id = run["id"].as_str().expect("id");
    let (s, applied) = Call::post(format!("/api/v1/customer-imports/{run_id}/apply"))
        .token(&d.head.token)
        .idempotency("apply-1")
        .json(json!({"confirm_rows": []}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{applied}");

    let raise = || {
        Call::post(format!("/api/v1/customer-imports/{run_id}/limit-requests"))
            .token(&d.finance.token)
    };
    let (s, limits) = raise().send(&d.w.app).await;
    assert_eq!(s, StatusCode::OK, "{limits}");
    assert_eq!(limits["raised"].as_array().expect("raised").len(), 1);
    assert_eq!(limits["raised"][0]["requested_limit"], "100000.00");
    assert_eq!(limits["raised"][0]["import_run_id"], run_id);
    // Again: the customer has an open request now.
    let (_, again) = raise().send(&d.w.app).await;
    assert_eq!(again["raised"].as_array().expect("raised").len(), 0);
    assert_eq!(again["skipped"].as_array().expect("skipped").len(), 1);
}
