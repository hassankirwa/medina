//! Customer list import over HTTP (plan `sales-customers`, phase 1b): a checked file with ok
//! rows, errors, possible duplicates (in Medina and in the file) and rows already imported;
//! applying it once; who may check and apply.
//!
//! Every customer, code and phone number here is made up.

use axum::http::StatusCode;
use medina_application::ports::customers::CustomerStore;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

struct Desk {
    w: World,
    /// branch_manager at BR-A: checks (imports.stage, customers.manage) and applies
    /// (imports.approve).
    head: TestUser,
    /// telesales_agent at BR-A: keeps customers, does not stage imports.
    agent: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        w.directory
            .ensure_route(w.org.id, w.br_a.id, "M2", "Nyali")
            .await
            .expect("route");
        Self {
            head: w
                .user("head@example.test", &["branch_manager"], &[w.br_a.id])
                .await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            w,
        }
    }

    async fn check(&self, user: &TestUser, name: &str, csv: &str) -> (StatusCode, Value) {
        Call::post(format!("/api/v1/customer-imports?file_name={name}"))
            .token(&user.token)
            .csv(csv.as_bytes())
            .send(&self.w.app)
            .await
    }

    async fn apply(&self, id: &str, key: &str, confirm: &[u32]) -> (StatusCode, Value) {
        Call::post(format!("/api/v1/customer-imports/{id}/apply"))
            .token(&self.head.token)
            .idempotency(key)
            .json(json!({ "confirm_rows": confirm }))
            .send(&self.w.app)
            .await
    }
}

fn row(run: &Value, n: u64) -> &Value {
    run["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["row"] == n)
        .expect("row")
}

const FILE: &str = "\
legacy_code,name,customer_type,home_branch_code,price_level,payment_terms,kra_pin,phone,address,town,route_code,credit_limit
L1,Example Pharmacy,Pharmacy,BR-A,Wholesale,30 days,P051234567X,0700 000 101,Links Road,Mombasa,M2,100000.00
L2,Bad Pin Chemists,Pharmacy,BR-A,Retail,Cash,P05,0700 000 102,,,,
L3,Shared Phone Clinic,Clinic,BR-A,,,,0700 000 999,,,,
L4,Example Pharmacy Ltd,Pharmacy,BR-A,Wholesale,30,,0700 000 104,,,,
L5,Counter Sales,Walk-in,,Retail,cash,,,,,,
";

#[sqlx::test(migrations = "../../migrations")]
async fn a_file_is_checked_then_applied_once(pool: PgPool) {
    let d = Desk::new(pool).await;
    // A customer already in Medina with the number row 4 (L3) uses.
    let (s, _) = Call::post("/api/v1/customers")
        .token(&d.head.token)
        .idempotency("existing-1")
        .json(json!({
            "name": "Old Clinic", "customer_type": "clinic", "home_branch_id": d.w.br_a.id,
            "price_level": "retail", "payment_terms": "cash",
            "contacts": [{"name": "Front desk", "purpose": "orders", "phone": "0700000999",
                          "is_primary": true}],
        }))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED);

    let (s, run) = d.check(&d.head, "customers.csv", FILE).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    assert_eq!(run["status"], "checked");
    assert_eq!(
        run["counts"],
        json!({"total": 5, "ok": 2, "duplicate": 2, "existing": 0, "error": 1,
               "created": null, "skipped": null})
    );
    assert_eq!(row(&run, 2)["status"], "ok");
    assert!(
        row(&run, 2)["notes"][0]
            .as_str()
            .expect("note")
            .contains("100000.00")
    );
    assert_eq!(row(&run, 3)["status"], "error");
    assert_eq!(row(&run, 3)["errors"][0]["field"], "kra_pin");
    assert_eq!(row(&run, 4)["status"], "duplicate");
    assert_eq!(
        row(&run, 4)["candidates"][0]["reasons"],
        json!(["same_phone"])
    );
    // "Example Pharmacy Ltd" is row 2's business once the legal word is dropped.
    assert_eq!(row(&run, 5)["status"], "duplicate");
    assert_eq!(row(&run, 5)["same_as_row"], 2);
    assert_eq!(row(&run, 6)["status"], "ok");
    let id = run["id"].as_str().expect("id").to_string();

    // Confirming a row that is not a possible duplicate is refused.
    let (s, _) = d.apply(&id, "apply-bad", &[2]).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Row 5 is confirmed as a different customer; row 4 is not.
    let (s, applied) = d.apply(&id, "apply-1", &[5]).await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    assert_eq!(applied["status"], "applied");
    assert_eq!(applied["counts"]["created"], 3);
    assert_eq!(applied["counts"]["skipped"], 2);
    assert_eq!(row(&applied, 2)["outcome"]["kind"], "created");
    assert_eq!(row(&applied, 4)["outcome"]["kind"], "skipped");
    assert_eq!(row(&applied, 3)["outcome"]["kind"], "skipped");
    let code = row(&applied, 2)["outcome"]["customer_code"]
        .as_str()
        .expect("code");
    let (_, list) = Call::get("/api/v1/customers?q=example")
        .token(&d.head.token)
        .send(&d.w.app)
        .await;
    let first = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|c| c["code"] == code)
        .expect("created customer");
    assert_eq!(first["route_code"], "M2");
    assert_eq!(first["payment_terms"], "days30");
    let in_run: i64 =
        sqlx::query_scalar("SELECT count(*) FROM customers WHERE import_run_id = $1::uuid")
            .bind(&id)
            .fetch_one(&d.w.pool)
            .await
            .expect("count");
    assert_eq!(in_run, 3);

    // Applying again (a new key) returns the applied run and creates nothing.
    let (s, again) = d.apply(&id, "apply-2", &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(again["counts"]["created"], 3);

    // The same file checked again: its rows are already imported, and applying it is refused.
    let (s, second) = d.check(&d.head, "customers-again.csv", FILE).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(row(&second, 2)["status"], "existing");
    assert_eq!(row(&second, 2)["existing"]["code"], code);
    let (s, refused) = d
        .apply(second["id"].as_str().expect("id"), "apply-3", &[])
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "FILE_ALREADY_IMPORTED");

    // History, newest first.
    let (s, runs) = Call::get("/api/v1/customer-imports")
        .token(&d.head.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(runs["items"].as_array().expect("items").len(), 2);
    assert_eq!(runs["items"][1]["status"], "applied");
}

#[sqlx::test(migrations = "../../migrations")]
async fn who_may_check_and_apply(pool: PgPool) {
    let d = Desk::new(pool).await;
    // Keeping customers is not enough to stage an import.
    let (s, _) = d.check(&d.agent, "customers.csv", FILE).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = Call::get("/api/v1/customer-imports/template")
        .token(&d.agent.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _, template) = Call::get("/api/v1/customer-imports/template")
        .token(&d.head.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        String::from_utf8(template.clone())
            .expect("utf-8")
            .starts_with("legacy_code,name,")
    );
    // The template left as it is loads nobody: its example row is refused.
    let (s, untouched) = Call::post("/api/v1/customer-imports?file_name=template.csv")
        .token(&d.head.token)
        .csv(&template)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{untouched}");
    assert_eq!(row(&untouched, 2)["status"], "error");

    let (_, run) = d.check(&d.head, "customers.csv", FILE).await;
    let id = run["id"].as_str().expect("id");
    let (s, _) = Call::post(format!("/api/v1/customer-imports/{id}/apply"))
        .token(&d.agent.token)
        .idempotency("agent-apply")
        .json(json!({}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // A file without a name column is refused, naming its columns.
    let (s, err) = d
        .check(&d.head, "bad.csv", "code,phone\nC1,0700000001\n")
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(err["details"]["fields"][0]["field"], "columns.name");
}
