//! Receivables over HTTP (plan `finance` phase 5.4; designs F9, F9a, F10): a customer's credit
//! moves from the recorded balance (BD-48) to the ledger once it has posted entries, after
//! which recorded balances and balance files are refused for it; the statement with its
//! running balance, ageing and open items; receivables ageing; who may read them.
//!
//! Every customer, reference and amount here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Date, Duration};
use uuid::Uuid;

struct Desk {
    w: World,
    head: TestUser,
    finance: TestUser,
    director: TestUser,
    auditor: TestUser,
    agent: TestUser,
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn texts(list: &Value, field: &str) -> Vec<String> {
    list.as_array()
        .expect("list")
        .iter()
        .map(|i| i[field].as_str().expect(field).to_owned())
        .collect()
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let desk = Self {
            head: w
                .user(
                    "head@example.test",
                    &["branch_manager"],
                    &[w.br_a.id, w.br_b.id],
                )
                .await,
            finance: w
                .user("finance@example.test", &["finance_officer"], &[w.br_a.id])
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            auditor: w.user("auditor@example.test", &["auditor"], &[]).await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            w,
        };
        approve_payment_accounts(&desk.w.app, &desk.finance.token, &desk.director.token).await;
        desk
    }

    async fn today(&self) -> Date {
        let d: Date = sqlx::query_scalar("SELECT (now() AT TIME ZONE 'Africa/Nairobi')::date")
            .fetch_one(&self.w.pool)
            .await
            .expect("today");
        d
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn credit(&self, customer: &str) -> Value {
        let (s, c) = self
            .get(&self.finance, &format!("/api/v1/customers/{customer}"))
            .await;
        assert_eq!(s, StatusCode::OK, "{c}");
        c["credit"].clone()
    }

    async fn record(&self, body: Value) -> Value {
        let (s, p) = Call::post("/api/v1/finance/payments")
            .token(&self.finance.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        p
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn credit_moves_to_the_ledger_and_the_statement_runs_from_it(pool: PgPool) {
    let d = Desk::new(pool).await;
    let today = d.today().await;
    let day = |offset: i64| (today + Duration::days(offset)).to_string();

    let (s, c) = Call::post("/api/v1/customers")
        .token(&d.head.token)
        .idempotency(&Uuid::new_v4().to_string())
        .json(json!({
            "name": "Synthetic Harbour Chemists", "customer_type": "pharmacy",
            "home_branch_id": d.w.br_a.id, "price_level": "wholesale",
            "payment_terms": "days30",
        }))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{c}");
    let customer = id(&c).to_owned();
    let code = c["code"].as_str().expect("code").to_owned();

    // Before the ledger: the balance finance recorded is in force.
    let (s, b) = Call::post(format!("/api/v1/customers/{customer}/balances"))
        .token(&d.finance.token)
        .idempotency("b-1")
        .json(json!({"as_of": today.to_string(), "balance": "999.00"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let credit = d.credit(&customer).await;
    assert_eq!(credit["balance"], "999.00");
    assert_eq!(credit["balance_from_ledger"], false);

    // Opening invoices put the customer on the ledger.
    let file = format!(
        "customer_code,invoice_number,invoice_date,due_date,amount_owed\n\
         {code},OLD-1,2025-01-01,2025-01-31,3000.00\n\
         {code},OLD-2,{},{},4000.00\n\
         {code},OLD-3,{},{},6000.00\n",
        day(-80),
        day(-45),
        day(-20),
        day(10),
    );
    let (s, checked) = Call::post("/api/v1/finance/opening-imports?file_name=harbour.csv")
        .token(&d.finance.token)
        .csv(file.as_bytes())
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{checked}");
    assert_eq!(checked["error_rows"], 0, "{checked}");
    let mut run = checked;
    for (user, step) in [(&d.director, "approve"), (&d.finance, "apply")] {
        let (s, next) = Call::post(format!(
            "/api/v1/finance/opening-imports/{}/{step}",
            id(&run)
        ))
        .token(&user.token)
        .idempotency(&Uuid::new_v4().to_string())
        .json(json!({"expected_version": run["version"]}))
        .send(&d.w.app)
        .await;
        assert_eq!(s, StatusCode::OK, "{next}");
        run = next;
    }
    let credit = d.credit(&customer).await;
    assert_eq!(credit["balance_from_ledger"], true, "{credit}");
    assert_eq!(credit["balance"], "13000.00");
    assert_eq!(credit["balance_as_of"], today.to_string());
    assert_eq!(credit["used"], "13000.00");
    assert_eq!(credit["overdue"], "7000.00");
    assert_eq!(credit["ageing"]["not_due"], "6000.00");
    assert_eq!(credit["ageing"]["days_31_60"], "4000.00");
    assert_eq!(credit["ageing"]["days_90_plus"], "3000.00");

    // Recorded balances no longer apply to it, by hand or from a file.
    let (s, refused) = Call::post(format!("/api/v1/customers/{customer}/balances"))
        .token(&d.finance.token)
        .idempotency("b-2")
        .json(json!({"as_of": today.to_string(), "balance": "1.00"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["code"], "BALANCE_ON_LEDGER");
    let (s, upload) = Call::post("/api/v1/balance-uploads?file_name=balances.csv")
        .token(&d.finance.token)
        .csv(format!("Account Code,Balance\n{code},1.00\n").as_bytes())
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{upload}");
    assert_eq!(upload["error_rows"], 1, "{upload}");
    assert!(
        upload["rows"][0]["errors"][0]["message"]
            .as_str()
            .is_some_and(|m| m.contains("on the ledger")),
        "{upload}"
    );

    // Paid: oldest first, then a payment kept on account.
    let first = d
        .record(
            json!({"customer_id": customer, "method": "mpesa", "amount": "7000.00",
                       "reference": "QH7XSYNTH1"}),
        )
        .await;
    assert_eq!(first["allocated"], "7000.00", "{first}");
    let second = d
        .record(
            json!({"customer_id": customer, "method": "bank_transfer", "amount": "500.00",
                       "reference": "FTSYNTH0002", "allocations": []}),
        )
        .await;
    assert_eq!(second["on_account"], "500.00", "{second}");
    let credit = d.credit(&customer).await;
    assert_eq!(credit["balance"], "5500.00");
    assert_eq!(credit["overdue"], "0.00");

    // The statement: brought forward, a running balance, closing; what is open.
    let path = format!(
        "/api/v1/finance/receivables/customers/{customer}/statement?from={}&to={}",
        day(-90),
        today
    );
    let (s, st) = d.get(&d.finance, &path).await;
    assert_eq!(s, StatusCode::OK, "{st}");
    assert_eq!(st["customer"]["code"], code.as_str());
    assert_eq!(st["opening_balance"], "3000.00");
    let lines = &st["lines"];
    assert_eq!(
        texts(lines, "kind"),
        ["invoice", "invoice", "payment", "payment"],
        "{st}"
    );
    assert_eq!(&texts(lines, "document")[..2], ["OLD-2", "OLD-3"]);
    assert_eq!(lines[2]["document"], first["code"]);
    assert!(
        lines[2]["detail"]
            .as_str()
            .is_some_and(|t| t.contains("QH7XSYNTH1")),
        "{st}"
    );
    assert_eq!(
        texts(lines, "balance"),
        ["7000.00", "13000.00", "6000.00", "5500.00"]
    );
    assert_eq!(st["closing_balance"], "5500.00");
    assert_eq!(st["ageing"]["not_due"], "6000.00");
    assert_eq!(st["ageing"]["days_31_60"], "0.00");
    assert_eq!(st["ageing"]["unallocated"], "500.00");
    assert_eq!(st["ageing"]["total_due"], "5500.00");
    assert_eq!(texts(&st["open_invoices"], "document"), ["OLD-3"]);
    assert_eq!(st["open_invoices"][0]["balance_due"], "6000.00");
    assert_eq!(
        texts(&st["unmatched"], "document"),
        [second["code"].as_str().expect("code")]
    );

    // The default period: from the first of last month to today.
    let (s, st) = d
        .get(
            &d.finance,
            &format!("/api/v1/finance/receivables/customers/{customer}/statement"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{st}");
    assert_eq!(st["to"], today.to_string());
    assert!(st["from"].as_str().is_some_and(|f| f.ends_with("-01")));
    assert_eq!(st["closing_balance"], "5500.00");

    // Checked periods; an unknown customer.
    let (s, _) = d
        .get(
            &d.finance,
            &format!(
                "/api/v1/finance/receivables/customers/{customer}/statement?from={}&to={}",
                today,
                day(-1)
            ),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _) = d
        .get(
            &d.finance,
            &format!(
                "/api/v1/finance/receivables/customers/{customer}/statement?from=2024-01-01&to={}",
                today
            ),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _) = d
        .get(
            &d.finance,
            &format!(
                "/api/v1/finance/receivables/customers/{}/statement",
                Uuid::new_v4()
            ),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Receivables ageing.
    let (s, ageing) = d
        .get(&d.auditor, "/api/v1/finance/receivables/ageing")
        .await;
    assert_eq!(s, StatusCode::OK, "{ageing}");
    let row = ageing["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["customer_id"] == customer.as_str())
        .expect("the customer")
        .clone();
    assert_eq!(row["not_due"], "6000.00");
    assert_eq!(row["over_90"], "0.00");
    assert_eq!(row["unallocated"], "500.00");
    assert_eq!(row["balance"], "5500.00");
    assert_eq!(row["last_payment_amount"], "500.00");
    assert!(row["average_days_to_pay"].as_i64().is_some(), "{row}");
    assert_eq!(row["status"], "active");
    let (s, other) = d
        .get(
            &d.finance,
            &format!(
                "/api/v1/finance/receivables/ageing?branch_id={}",
                d.w.br_b.id
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(other["rows"], json!([]));

    // Sales read the customer's credit, not the books.
    for path in [
        "/api/v1/finance/receivables/ageing".to_owned(),
        format!("/api/v1/finance/receivables/customers/{customer}/statement"),
    ] {
        let (s, _) = d.get(&d.agent, &path).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{path}");
    }
    let (s, c) = d
        .get(&d.agent, &format!("/api/v1/customers/{customer}"))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(c["credit"]["balance"], "5500.00");
    assert_eq!(c["credit"]["ageing"], Value::Null);
}
