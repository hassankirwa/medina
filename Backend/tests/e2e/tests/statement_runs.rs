//! Statement runs over HTTP (finance gaps G2; design F9r): finance picks every customer who
//! owes something (or only those past due, or one home branch), the run keeps what each owed,
//! each statement is marked sent once (audited), a retry returns the same run, and who may
//! read or create runs.
//!
//! Every customer, reference and amount here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Date, Duration};
use uuid::Uuid;

const RUNS: &str = "/api/v1/finance/statement-runs";

struct Desk {
    w: World,
    head: TestUser,
    finance: TestUser,
    director: TestUser,
    agent: TestUser,
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        Self {
            head: w
                .user(
                    "head@example.test",
                    &["branch_manager"],
                    &[w.br_a.id, w.br_b.id],
                )
                .await,
            finance: w
                .user("finance@example.test", &["finance_officer"], &[])
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            w,
        }
    }

    async fn today(&self) -> Date {
        sqlx::query_scalar("SELECT (now() AT TIME ZONE 'Africa/Nairobi')::date")
            .fetch_one(&self.w.pool)
            .await
            .expect("today")
    }

    /// A customer at `branch` owing one opening invoice dated `dated` (30 days' terms).
    async fn owing(&self, name: &str, branch: Uuid, dated: Date, owed: &str) -> String {
        self.owing_with(name, branch, dated, owed, true).await
    }

    /// As `owing`; the accounts contact receives statements only when `statements`.
    async fn owing_with(
        &self,
        name: &str,
        branch: Uuid,
        dated: Date,
        owed: &str,
        statements: bool,
    ) -> String {
        let phone = format!("+2547110000{:02}", name.len());
        let (s, c) = Call::post("/api/v1/customers")
            .token(&self.head.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(json!({
                "name": name, "customer_type": "pharmacy", "home_branch_id": branch,
                "price_level": "wholesale", "payment_terms": "days30",
                "contacts": [{"name": "Accounts", "purpose": "accounts",
                              "phone": phone, "email": format!("{}@example.test", name.len()),
                              "is_primary": true, "receives_statements": statements}],
            }))
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{c}");
        let code = c["code"].as_str().expect("code");
        let file = format!(
            "customer_code,invoice_number,invoice_date,due_date,amount_owed\n\
             {code},OLD-{code},{dated},,{owed}\n"
        );
        let (s, mut file) = Call::post(format!(
            "/api/v1/finance/opening-imports?file_name={code}.csv"
        ))
        .token(&self.finance.token)
        .csv(file.as_bytes())
        .send(&self.w.app)
        .await;
        assert_eq!(s, StatusCode::CREATED, "{file}");
        assert_eq!(file["error_rows"], 0, "{file}");
        for (user, step) in [(&self.director, "approve"), (&self.finance, "apply")] {
            let (s, next) = Call::post(format!(
                "/api/v1/finance/opening-imports/{}/{step}",
                id(&file)
            ))
            .token(&user.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(json!({"expected_version": file["version"]}))
            .send(&self.w.app)
            .await;
            assert_eq!(s, StatusCode::OK, "{next}");
            file = next;
        }
        id(&c).to_owned()
    }

    async fn create(&self, user: &TestUser, key: &str, body: Value) -> (StatusCode, Value) {
        Call::post(RUNS)
            .token(&user.token)
            .idempotency(key)
            .json(body)
            .send(&self.w.app)
            .await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn statement_runs_pick_customers_and_mark_each_sent(pool: PgPool) {
    let d = Desk::new(pool).await;
    let today = d.today().await;
    let (a, b) = (d.w.br_a.id.as_uuid(), d.w.br_b.id.as_uuid());
    let late = d
        .owing(
            "Amani Late Pharmacy",
            a,
            today - Duration::days(90),
            "4000.00",
        )
        .await;
    let fresh = d
        .owing(
            "Baraka Fresh Chemist",
            a,
            today - Duration::days(1),
            "2500.00",
        )
        .await;
    let other = d
        .owing(
            "Chuo Other Branch",
            b,
            today - Duration::days(90),
            "1000.00",
        )
        .await;

    // Nobody but finance creates runs; a sales agent can't read them.
    let (s, _) = d.create(&d.director, "dir", json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = Call::get(RUNS).token(&d.agent.token).send(&d.w.app).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = d
        .create(
            &d.finance,
            "future",
            json!({"as_of": (today + Duration::days(1)).to_string()}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Everyone who owes, by name; the period defaults to the month so far.
    let (s, all) = d.create(&d.finance, "all", json!({})).await;
    assert_eq!(s, StatusCode::CREATED, "{all}");
    assert_eq!(all["code"], "SR-00001");
    assert_eq!(all["customer_count"], 3);
    assert_eq!(all["total"], "7500.00");
    assert_eq!(all["as_of"], today.to_string());
    assert_eq!(
        all["period_from"],
        today.replace_day(1).unwrap().to_string()
    );
    let names: Vec<&str> = all["customers"]
        .as_array()
        .expect("customers")
        .iter()
        .map(|c| c["customer_name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        [
            "Amani Late Pharmacy",
            "Baraka Fresh Chemist",
            "Chuo Other Branch"
        ]
    );
    assert_eq!(all["customers"][0]["overdue"], "4000.00");
    assert_eq!(all["customers"][1]["overdue"], "0.00");
    assert_eq!(all["customers"][0]["email"], "19@example.test");
    // A retry returns the same run.
    let (s, again) = d.create(&d.finance, "all", json!({})).await;
    assert_eq!(s, StatusCode::CREATED, "{again}");
    assert_eq!(again["id"], all["id"]);

    // Overdue only at branch A: just Amani.
    let (s, narrow) = d
        .create(
            &d.finance,
            "narrow",
            json!({"branch_id": a, "overdue_only": true}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{narrow}");
    assert_eq!(narrow["code"], "SR-00002");
    assert_eq!(narrow["customers"].as_array().map(Vec::len), Some(1));
    assert_eq!(narrow["customers"][0]["customer_id"], late.as_str());
    let _ = (fresh, other);

    // Marked sent once; again changes nothing; the director reads it.
    let sent = format!("{RUNS}/{}/customers/{late}/sent", id(&all));
    let (s, body) = Call::post(&sent)
        .token(&d.finance.token)
        .json(json!({"via": "carrier pigeon"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, marked) = Call::post(&sent)
        .token(&d.finance.token)
        .json(json!({"via": "whatsapp"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{marked}");
    assert_eq!(marked["sent_count"], 1);
    assert_eq!(marked["customers"][0]["sent_via"], "whatsapp");
    let first_at = marked["customers"][0]["sent_at"].clone();
    let (s, again) = Call::post(&sent)
        .token(&d.finance.token)
        .json(json!({"via": "email"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["customers"][0]["sent_via"], "whatsapp");
    assert_eq!(again["customers"][0]["sent_at"], first_at);
    let (s, _) = Call::post(&sent)
        .token(&d.director.token)
        .json(json!({"via": "email"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, list) = Call::get(RUNS)
        .token(&d.director.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["code"], "SR-00002");
    assert_eq!(list["items"][1]["sent_count"], 1);
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'finance.statement_run.sent'",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("audit");
    assert_eq!(audits, 1);

    // Review fix: a retry replays the run before picking customers again. Amani pays in
    // full, so nobody is overdue at branch A any more; the retried "narrow" still answers the
    // run first saved instead of NO_STATEMENTS_DUE.
    let (s, open) = Call::get(format!("/api/v1/finance/customers/{late}/open-invoices"))
        .token(&d.finance.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{open}");
    let line = open["invoices"][0]["line_id"]
        .as_str()
        .expect("line")
        .to_owned();
    let (s, paid) = Call::post("/api/v1/finance/payments")
        .token(&d.finance.token)
        .idempotency("pay-amani")
        .json(
            json!({"customer_id": late, "method": "cash", "amount": "4000.00",
                     "allocations": [{"line_id": line, "amount": "4000.00"}]}),
        )
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{paid}");
    let (s, body) = d
        .create(
            &d.finance,
            "narrow-now",
            json!({"branch_id": a, "overdue_only": true}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "NO_STATEMENTS_DUE");
    let (s, replayed) = d
        .create(
            &d.finance,
            "narrow",
            json!({"branch_id": a, "overdue_only": true}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{replayed}");
    assert_eq!(replayed["id"], narrow["id"]);

    // The pack's statements come a page at a time, in the run's order.
    let (s, page) = Call::get(format!("{RUNS}/{}/statements", id(&all)))
        .token(&d.director.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(
        (&page["total"], &page["page"], &page["page_size"]),
        (&json!(3), &json!(0), &json!(50))
    );
    assert_eq!(page["items"].as_array().map(Vec::len), Some(3));
    assert_eq!(page["items"][0]["customer"]["name"], "Amani Late Pharmacy");
    let (_, past) = Call::get(format!("{RUNS}/{}/statements?page=1", id(&all)))
        .token(&d.director.token)
        .send(&d.w.app)
        .await;
    assert_eq!(past["items"].as_array().map(Vec::len), Some(0), "{past}");
}

/// Review fix: a statement goes only to a contact flagged to receive statements; with none
/// flagged the run names no contact rather than whoever is primary.
#[sqlx::test(migrations = "../../migrations")]
async fn a_run_names_only_contacts_that_receive_statements(pool: PgPool) {
    let d = Desk::new(pool).await;
    let today = d.today().await;
    let a = d.w.br_a.id.as_uuid();
    d.owing_with(
        "Dawa Unflagged",
        a,
        today - Duration::days(10),
        "500.00",
        false,
    )
    .await;
    d.owing_with(
        "Elimu Flagged Chemists",
        a,
        today - Duration::days(10),
        "700.00",
        true,
    )
    .await;
    let (s, run) = d.create(&d.finance, "flags", json!({})).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    let by_name = |n: &str| {
        run["customers"]
            .as_array()
            .expect("customers")
            .iter()
            .find(|c| c["customer_name"] == n)
            .cloned()
            .expect("customer")
    };
    let unflagged = by_name("Dawa Unflagged");
    assert!(unflagged["contact_name"].is_null(), "{unflagged}");
    assert!(unflagged["email"].is_null() && unflagged["phone"].is_null());
    let flagged = by_name("Elimu Flagged Chemists");
    assert_eq!(flagged["contact_name"], "Accounts", "{flagged}");
}
