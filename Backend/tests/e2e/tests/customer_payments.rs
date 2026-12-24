//! Customer payments over HTTP (plan `finance` phase 5.2; designs F5, F5s, F5c, F6): a payment
//! allocated oldest first with the rest on account, a duplicate reference refused until
//! confirmed, a withholding certificate, a reversal that re-opens the invoices, re-allocation,
//! the counter, and who may do what.
//!
//! Every customer, reference and amount here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const PAYMENTS: &str = "/api/v1/finance/payments";

struct Desk {
    w: World,
    head: TestUser,
    finance: TestUser,
    director: TestUser,
    auditor: TestUser,
    /// sales_clerk at BR-A: records at the counter (`finance.counter`).
    clerk: TestUser,
    agent: TestUser,
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn fields(body: &Value) -> Vec<String> {
    body["details"]["fields"]
        .as_array()
        .map(|f| {
            f.iter()
                .map(|f| f["field"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn amounts(payment: &Value) -> Vec<(String, String)> {
    payment["matches"]
        .as_array()
        .expect("matches")
        .iter()
        .map(|m| {
            (
                m["document"].as_str().expect("document").to_owned(),
                m["amount"].as_str().expect("amount").to_owned(),
            )
        })
        .collect()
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
            auditor: w.user("auditor@example.test", &["auditor"], &[]).await,
            clerk: w
                .user("clerk@example.test", &["sales_clerk"], &[w.br_a.id])
                .await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            w,
        }
    }

    /// A customer at a branch on 30 days, with opening invoices `(number, date, due, amount)`
    /// brought in from a file.
    async fn customer(
        &self,
        name: &str,
        branch: Uuid,
        invoices: &[(&str, &str, &str, &str)],
    ) -> String {
        let (s, c) = Call::post("/api/v1/customers")
            .token(&self.head.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(json!({
                "name": name, "customer_type": "pharmacy", "home_branch_id": branch,
                "price_level": "wholesale", "payment_terms": "days30",
            }))
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{c}");
        let code = c["code"].as_str().expect("code");
        let mut file =
            String::from("customer_code,invoice_number,invoice_date,due_date,amount_owed\n");
        for (number, date, due, amount) in invoices {
            file.push_str(&format!("{code},{number},{date},{due},{amount}\n"));
        }
        let (s, checked) = Call::post(format!(
            "/api/v1/finance/opening-imports?file_name={code}.csv"
        ))
        .token(&self.finance.token)
        .csv(file.as_bytes())
        .send(&self.w.app)
        .await;
        assert_eq!(s, StatusCode::CREATED, "{checked}");
        assert_eq!(checked["error_rows"], 0, "{checked}");
        let mut file = checked;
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

    async fn record(&self, user: &TestUser, body: Value) -> (StatusCode, Value) {
        Call::post(PAYMENTS)
            .token(&user.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn open(&self, customer: &str) -> Value {
        let (s, open) = self
            .get(
                &self.finance,
                &format!("/api/v1/finance/customers/{customer}/open-invoices"),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{open}");
        open
    }

    async fn step(&self, payment: &Value, step: &str, body: Value) -> (StatusCode, Value) {
        let mut body = body;
        body["expected_version"] = payment["version"].clone();
        Call::post(format!("{PAYMENTS}/{}/{step}", id(payment)))
            .token(&self.finance.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_payment_goes_oldest_first_is_reversed_and_reallocated(pool: PgPool) {
    let d = Desk::new(pool).await;
    let coast = d
        .customer(
            "Synthetic Coast Pharmacy",
            d.w.br_a.id.as_uuid(),
            &[
                ("OLD-205", "2025-11-25", "2025-12-25", "26000.00"),
                ("OLD-168", "2025-09-27", "2025-10-27", "12400.00"),
                ("OLD-197", "2025-11-21", "2025-12-21", "11400.00"),
            ],
        )
        .await;
    let open = d.open(&coast).await;
    let docs: Vec<&str> = open["invoices"]
        .as_array()
        .expect("invoices")
        .iter()
        .map(|i| i["document"].as_str().expect("document"))
        .collect();
    assert_eq!(docs, ["OLD-168", "OLD-197", "OLD-205"], "oldest due first");
    assert_eq!(open["owed"], "49800.00");

    // Checked before anything is posted.
    let (s, body) = d
        .record(
            &d.finance,
            json!({"customer_id": coast, "method": "mpesa", "amount": "10"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["reference"]);
    let (s, body) = d
        .record(
            &d.finance,
            json!({"customer_id": coast, "method": "cash", "amount": "0", "reference": "X",
                   "date": "2099-01-01"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["amount", "date", "reference"]);
    for user in [&d.auditor, &d.director, &d.agent] {
        let (s, _) = d
            .record(
                user,
                json!({"customer_id": coast, "method": "mpesa", "amount": "10",
                       "reference": "QX1"}),
            )
            .await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{}", user.email);
    }

    // Oldest first: two invoices settled, the third in part.
    let (s, first) = d
        .record(
            &d.finance,
            json!({"customer_id": coast, "method": "mpesa", "amount": "30000.00",
                   "reference": "QL3M8XYZ1A", "paid_by": "+254 700 000 412"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{first}");
    assert!(
        first["code"]
            .as_str()
            .is_some_and(|c| c.starts_with("RCP-")),
        "{first}"
    );
    assert_eq!(first["status"], "allocated");
    assert_eq!(first["allocated"], "30000.00");
    assert_eq!(first["on_account"], "0.00");
    assert_eq!(first["journal_name"], "M-Pesa till: BR-A (test)");
    assert_eq!(
        first["branch_name"], "BR-A (test)",
        "the customer's home branch"
    );
    assert_eq!(
        amounts(&first),
        [
            ("OLD-168".to_owned(), "12400.00".to_owned()),
            ("OLD-197".to_owned(), "11400.00".to_owned()),
            ("OLD-205".to_owned(), "6200.00".to_owned()),
        ]
    );
    let lines: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT a.code, l.debit::text, l.credit::text FROM finance_lines l
         JOIN finance_accounts a ON a.id = l.account_id
         WHERE l.entry_id = $1 ORDER BY l.line_no",
    )
    .bind(
        first["entry_id"]
            .as_str()
            .expect("entry")
            .parse::<Uuid>()
            .expect("uuid"),
    )
    .fetch_all(&d.w.pool)
    .await
    .expect("lines");
    assert_eq!(
        lines,
        [
            ("1010-BR-A".into(), "30000.00".into(), "0".into()),
            ("1100".into(), "0".into(), "30000.00".into()),
        ]
    );
    assert_eq!(d.open(&coast).await["owed"], "19800.00");

    // The same M-Pesa code again is refused until confirmed as a different payment.
    let again = json!({"customer_id": coast, "method": "mpesa", "amount": "25000",
                       "reference": " ql3m8xyz1a "});
    let (s, body) = d.record(&d.finance, again.clone()).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "DUPLICATE_REFERENCE");
    assert!(
        body["message"]
            .as_str()
            .is_some_and(|m| m.contains(first["code"].as_str().expect("code"))),
        "{body}"
    );
    let mut confirmed = again;
    confirmed["confirm_duplicate"] = json!(true);
    let (s, second) = d.record(&d.finance, confirmed).await;
    assert_eq!(s, StatusCode::CREATED, "{second}");
    assert_eq!(second["status"], "part_allocated");
    assert_eq!(second["allocated"], "19800.00");
    assert_eq!(second["on_account"], "5200.00");
    let open = d.open(&coast).await;
    assert_eq!(open["invoices"], json!([]));
    assert_eq!(open["on_account"], "5200.00");
    let (s, found) = d
        .get(
            &d.auditor,
            &format!("{PAYMENTS}/by-reference?reference=QL3M8XYZ1A"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{found}");
    assert_eq!(found.as_array().map(Vec::len), Some(2));

    // A bounced payment is reversed with a reason: its invoices owe again.
    let (s, body) = d.step(&first, "reverse", json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["reason"]);
    let (s, reversed) = d
        .step(
            &first,
            "reverse",
            json!({"reason": "M-Pesa reversal by Safaricom"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{reversed}");
    assert_eq!(reversed["status"], "reversed");
    assert_eq!(reversed["allocated"], "0.00");
    assert!(reversed["reversal_entry_code"].is_string(), "{reversed}");
    let open = d.open(&coast).await;
    assert_eq!(open["owed"], "30000.00");
    assert_eq!(open["on_account"], "5200.00");
    let (s, body) = d
        .step(&reversed, "reverse", json!({"reason": "Again"}))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "INVALID_STATE");

    // Re-allocated oldest first: the second payment now settles the oldest invoices.
    let (s, moved) = d.step(&second, "reallocate", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{moved}");
    assert_eq!(moved["status"], "allocated");
    assert_eq!(
        amounts(&moved),
        [
            ("OLD-168".to_owned(), "12400.00".to_owned()),
            ("OLD-197".to_owned(), "11400.00".to_owned()),
            ("OLD-205".to_owned(), "1200.00".to_owned()),
        ]
    );
    // Re-allocated by hand to one invoice: the rest goes on account.
    let open = d.open(&coast).await;
    let newest = open["invoices"]
        .as_array()
        .expect("invoices")
        .iter()
        .find(|i| i["document"] == "OLD-205")
        .expect("OLD-205")
        .clone();
    assert_eq!(newest["balance_due"], "24800.00");
    let (s, body) = d
        .step(
            &moved,
            "reallocate",
            json!({"allocations": [{"line_id": newest["line_id"], "amount": "26000.01"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, by_hand) = d
        .step(
            &moved,
            "reallocate",
            json!({"allocations": [{"line_id": newest["line_id"], "amount": "20000"}],
                   "reason": "Customer asked to pay OLD-205"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{by_hand}");
    assert_eq!(by_hand["status"], "part_allocated");
    assert_eq!(by_hand["on_account"], "5000.00");
    assert_eq!(
        amounts(&by_hand),
        [("OLD-205".to_owned(), "20000.00".to_owned())]
    );
    let open = d.open(&coast).await;
    assert_eq!(
        open["owed"], "29800.00",
        "OLD-168, OLD-197 and 6,000 of OLD-205"
    );
    assert_eq!(open["on_account"], "5000.00");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_withholding_certificate_and_the_counter(pool: PgPool) {
    let d = Desk::new(pool).await;
    let uhuru = d
        .customer(
            "Synthetic Uhuru Clinic",
            d.w.br_b.id.as_uuid(),
            &[("OLD-236", "2025-12-01", "", "11600.00")],
        )
        .await;
    // Money and a certificate settle the invoice together.
    let (s, paid) = d
        .record(
            &d.finance,
            json!({"customer_id": uhuru, "method": "bank_transfer", "amount": "11400",
                   "reference": "FT26345SYN", "withholding_number": "WHT-0007",
                   "withholding_date": "2025-12-10", "withholding_amount": "200"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{paid}");
    assert_eq!(paid["status"], "allocated");
    assert_eq!(paid["allocated"], "11600.00");
    assert_eq!(paid["withholding"]["number"], "WHT-0007");
    assert_eq!(paid["journal_name"], "Gulf account: BR-B (test)");
    let lines: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT a.code, l.debit::text, l.credit::text FROM finance_lines l
         JOIN finance_accounts a ON a.id = l.account_id
         WHERE l.entry_id = $1 ORDER BY l.line_no",
    )
    .bind(
        paid["entry_id"]
            .as_str()
            .expect("entry")
            .parse::<Uuid>()
            .expect("uuid"),
    )
    .fetch_all(&d.w.pool)
    .await
    .expect("lines");
    assert_eq!(
        lines,
        [
            ("1020-BR-B".into(), "11400.00".into(), "0".into()),
            ("1150".into(), "200.00".into(), "0".into()),
            ("1100".into(), "0".into(), "11600.00".into()),
        ]
    );
    assert_eq!(d.open(&uhuru).await["owed"], "0.00");

    // The counter: today, cash into the branch's till, oldest first, at the clerk's branch.
    let coast = d
        .customer(
            "Synthetic Counter Chemist",
            d.w.br_a.id.as_uuid(),
            &[("OLD-300", "2025-11-01", "", "19800.00")],
        )
        .await;
    let counter = |extra: Value| {
        let mut body = json!({"customer_id": coast, "method": "cash", "amount": "5000",
                              "at_counter": true, "branch_id": d.w.br_a.id,
                              "paid_by": "Synthetic Payer"});
        for (k, v) in extra.as_object().expect("object") {
            body[k] = v.clone();
        }
        body
    };
    let (s, body) = d
        .record(
            &d.clerk,
            counter(json!({"date": "2025-12-01", "withholding_number": "W1",
                           "allocations": []})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["date", "withholding_number", "allocations"]);
    let (s, _) = d
        .record(&d.clerk, counter(json!({"branch_id": d.w.br_b.id})))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "not the clerk's branch");
    let (s, _) = d.record(&d.agent, counter(json!({}))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = d
        .record(&d.clerk, counter(json!({"at_counter": false})))
        .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "only finance records away from the counter"
    );
    let (s, cash) = d.record(&d.clerk, counter(json!({}))).await;
    assert_eq!(s, StatusCode::CREATED, "{cash}");
    assert_eq!(cash["at_counter"], true);
    assert_eq!(cash["journal_name"], "Cash: BR-A (test)");
    assert_eq!(cash["allocated"], "5000.00");
    assert_eq!(d.open(&coast).await["owed"], "14800.00");

    // Counter staff see their branch's payments only, and change none.
    let (s, mine) = d.get(&d.clerk, PAYMENTS).await;
    assert_eq!(s, StatusCode::OK, "{mine}");
    let codes: Vec<&Value> = mine["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|p| &p["code"])
        .collect();
    assert_eq!(codes, [&cash["code"]]);
    let (s, _) = d.get(&d.clerk, &format!("{PAYMENTS}/{}", id(&paid))).await;
    assert_eq!(s, StatusCode::NOT_FOUND, "another branch's payment");
    let (s, _) = Call::post(format!("{PAYMENTS}/{}/reverse", id(&cash)))
        .token(&d.clerk.token)
        .idempotency("clerk-reverse")
        .json(json!({"expected_version": cash["version"], "reason": "Mine"}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = d.get(&d.agent, PAYMENTS).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Finance and the auditor see both; filters narrow.
    let (s, all) = d.get(&d.auditor, PAYMENTS).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(all["items"].as_array().map(Vec::len), Some(2));
    let (_, cheques) = d
        .get(
            &d.auditor,
            &format!("{PAYMENTS}?method=cash&status=allocated"),
        )
        .await;
    assert_eq!(cheques["items"].as_array().map(Vec::len), Some(1));
    let (_, searched) = d
        .get(&d.auditor, &format!("{PAYMENTS}?search=ft26345"))
        .await;
    assert_eq!(searched["items"][0]["id"], paid["id"]);
}

/// Plan `finance-revision` F1: a branch's M-Pesa money goes only to its own till; a branch
/// without an approved till is refused, not redirected; the company-wide account takes no
/// customer payment; one person cannot change a till number alone.
#[sqlx::test(migrations = "../../migrations")]
async fn each_branch_is_paid_into_its_own_accounts_only(pool: PgPool) {
    let d = Desk::new(pool).await;
    let coast = d
        .customer(
            "Synthetic Coast Pharmacy",
            d.w.br_a.id.as_uuid(),
            &[("OLD-301", "2025-12-01", "", "9000.00")],
        )
        .await;
    // BR-B pays into BR-B's till, though the customer's home is BR-A.
    let (s, paid) = d
        .record(
            &d.finance,
            json!({"customer_id": coast, "branch_id": d.w.br_b.id, "method": "mpesa",
                   "amount": "1000", "reference": "QF1BRB0001"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{paid}");
    assert_eq!(paid["journal_name"], "M-Pesa till: BR-B (test)");
    assert_eq!(paid["branch_name"], "BR-B (test)");

    // Money arriving in BR-B's till is BR-B's, even with no branch given.
    let journals: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, code FROM finance_journals WHERE organization_id = $1")
            .bind(d.w.org.id.as_uuid())
            .fetch_all(&d.w.pool)
            .await
            .unwrap();
    let journal = |code: &str| {
        journals
            .iter()
            .find(|(_, c)| c == code)
            .map(|(id, _)| *id)
            .unwrap_or_else(|| panic!("journal {code}"))
    };
    let (s, arrived) = d
        .record(
            &d.finance,
            json!({"customer_id": coast, "journal_id": journal("TILL-BR-B"), "method": "mpesa",
                   "amount": "500", "reference": "QF1BRB0002"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{arrived}");
    assert_eq!(
        arrived["branch_name"], "BR-B (test)",
        "where the money arrived"
    );
    // Another branch's till with a branch given: refused.
    let (s, body) = d
        .record(
            &d.finance,
            json!({"customer_id": coast, "branch_id": d.w.br_a.id,
                   "journal_id": journal("TILL-BR-B"), "method": "mpesa", "amount": "500",
                   "reference": "QF1BRB0003"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["journal_id"]);
    // The company-wide M-Pesa journal is closed to customer payments.
    let (s, body) = d
        .record(
            &d.finance,
            json!({"customer_id": coast, "journal_id": journal("MPESA"), "method": "mpesa",
                   "amount": "500", "reference": "QF1OLD0001"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("company-wide"), "{body}");

    // BR-B's head closes BR-B's till: refused, never sent to another branch's.
    let (st, body) = set_payment_account(
        &d.w.app,
        &d.head.token,
        d.w.br_b.id,
        "mpesa_till",
        json!({"active": false}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (s, body) = d
        .record(
            &d.finance,
            json!({"customer_id": coast, "branch_id": d.w.br_b.id, "method": "mpesa",
                   "amount": "500", "reference": "QF1BRB0004"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "PAYMENT_ACCOUNTS", "{body}");

    // Earlier payments are untouched.
    let (s, again) = Call::get(format!("{PAYMENTS}/{}", id(&paid)))
        .token(&d.finance.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["amount"], paid["amount"]);
    assert_eq!(again["journal_name"], "M-Pesa till: BR-B (test)");

    // The counter sees only its own branch's accounts.
    let (s, own) = Call::get(format!(
        "/api/v1/finance/payment-accounts?branch_id={}",
        d.w.br_a.id
    ))
    .token(&d.clerk.token)
    .send(&d.w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{own}");
    assert_eq!(own.as_array().unwrap().len(), 2, "{own}");
    assert!(
        own.as_array().unwrap().iter().all(|a| a["demo"] == true),
        "{own}"
    );
    let (s, _) = Call::get(format!(
        "/api/v1/finance/payment-accounts?branch_id={}",
        d.w.br_b.id
    ))
    .token(&d.clerk.token)
    .send(&d.w.app)
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "not another branch's");

    // Only a branch's head or manager changes its accounts, and only their branches'.
    let (st, _) = set_payment_account(
        &d.w.app,
        &d.clerk.token,
        d.w.br_a.id,
        "mpesa_till",
        json!({"number": "5123456"}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "a clerk");
    let narrow =
        d.w.user("heada@example.test", &["branch_manager"], &[d.w.br_a.id])
            .await;
    let (st, _) = set_payment_account(
        &d.w.app,
        &narrow.token,
        d.w.br_b.id,
        "mpesa_till",
        json!({"number": "5123456"}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "not another branch's");
    // A real number, kept in the history; a bad one or another branch's is refused.
    let (st, body) = set_payment_account(
        &d.w.app,
        &narrow.token,
        d.w.br_a.id,
        "mpesa_till",
        json!({"number": "5123456"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["demo"], false);
    assert_eq!(body["instructions"], "Till 5123456");
    let (st, body) = set_payment_account(
        &d.w.app,
        &narrow.token,
        d.w.br_a.id,
        "mpesa_till",
        json!({"number": "12a4"}),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["number"]);
    let (st, body) = set_payment_account(
        &d.w.app,
        &d.head.token,
        d.w.br_b.id,
        "mpesa_till",
        json!({"number": "5123456", "active": true}),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "DUPLICATE_ACCOUNT_NUMBER");
    let (st, history) = Call::get(format!(
        "/api/v1/settings/branch-payment-accounts/history?branch_id={}",
        d.w.br_a.id
    ))
    .token(&d.finance.token)
    .send(&d.w.app)
    .await;
    assert_eq!(st, StatusCode::OK, "{history}");
    assert_eq!(history[0]["field"], "number");
    assert_eq!(history[0]["old_value"], "DEMO-TILL-BR-A");
    assert_eq!(history[0]["new_value"], "5123456");
    assert_eq!(history[0]["reason"], "Number from the provider");
}
