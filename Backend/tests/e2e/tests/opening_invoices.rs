//! Opening invoices over HTTP (plan `finance` phase 5.1; BD-55): a file of invoices still open
//! in the old system checked by finance, approved by the director (never the checker), applied
//! by finance (never the approver), one entry per invoice; a file sent back; an old invoice
//! number brought in once; who may do what.
//!
//! Every customer, invoice number and amount here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const FILES: &str = "/api/v1/finance/opening-imports";

struct Desk {
    w: World,
    /// branch_manager at BR-A: keeps customers.
    head: TestUser,
    /// finance_officer: checks and applies (`finance.manage`).
    finance: TestUser,
    /// director: approves (`finance.approve`).
    director: TestUser,
    /// finance_officer and director: may check, approve and apply, never two steps of one file.
    boss: TestUser,
    /// auditor: reads.
    auditor: TestUser,
    /// telesales_agent: no finance.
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
                .user("head@example.test", &["branch_manager"], &[w.br_a.id])
                .await,
            finance: w
                .user("finance@example.test", &["finance_officer"], &[])
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            boss: w
                .user("boss@example.test", &["finance_officer", "director"], &[])
                .await,
            auditor: w.user("auditor@example.test", &["auditor"], &[]).await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            w,
        }
    }

    /// A new customer at BR-A on 30 days: (id, code).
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
        (id(&c).into(), c["code"].as_str().expect("code").into())
    }

    async fn check(&self, user: &TestUser, name: &str, file: &str) -> (StatusCode, Value) {
        Call::post(format!("{FILES}?file_name={name}"))
            .token(&user.token)
            .csv(file.as_bytes())
            .send(&self.w.app)
            .await
    }

    async fn step(
        &self,
        user: &TestUser,
        file: &Value,
        step: &str,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        self.step_keyed(user, file, step, comment, &Uuid::new_v4().to_string())
            .await
    }

    async fn step_keyed(
        &self,
        user: &TestUser,
        file: &Value,
        step: &str,
        comment: Option<&str>,
        key: &str,
    ) -> (StatusCode, Value) {
        Call::post(format!("{FILES}/{}/{step}", id(file)))
            .token(&user.token)
            .idempotency(key)
            .json(json!({"expected_version": file["version"], "comment": comment}))
            .send(&self.w.app)
            .await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_opening_file_is_checked_approved_by_another_and_applied_once(pool: PgPool) {
    let d = Desk::new(pool).await;
    let (a, a_code) = d.customer("Synthetic Opening Pharmacy").await;
    let (b, b_code) = d.customer("Synthetic Second Chemist").await;
    let file = format!(
        "customer_code,invoice_number,invoice_date,due_date,amount_owed,branch_code\n\
         {a_code},OLD-1001,2025-11-01,,\"12,500.00\",\n\
         {a_code},OLD-1002,2025-12-15,2026-01-31,800.50,BR-B\n\
         {b_code},old-1003,2026-02-01,,300,\n\
         CUS-99999,OLD-1004,2025-11-01,,5,\n\
         {a_code},OLD-1001,2025-11-02,,5,\n\
         {b_code},OLD-1005,2099-01-01,,5,\n\
         {b_code},OLD-1006,2026-02-01,2026-01-01,5,\n\
         {b_code},OLD-1007,2026-02-01,,0,\n\
         {b_code},OLD-1008,2026-02-01,,5,NOPE\n"
    );

    // Who may check: finance, not the auditor or an agent.
    for user in [&d.auditor, &d.agent, &d.director] {
        let (s, _) = d.check(user, "open.csv", &file).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{}", user.email);
    }
    let (s, checked) = d.check(&d.finance, "open.csv", &file).await;
    assert_eq!(s, StatusCode::CREATED, "{checked}");
    assert_eq!(checked["status"], "checked");
    assert_eq!(checked["total_rows"], 9);
    assert_eq!(checked["ok_rows"], 3);
    assert_eq!(checked["error_rows"], 6);
    assert_eq!(checked["total"], "13600.50");
    let rows = checked["rows"].as_array().expect("rows");
    let first = &rows[0]["checked"];
    assert_eq!(first["amount"], "12500.00");
    assert_eq!(first["due_date"], "2025-12-01", "blank: 30 days' terms");
    assert_eq!(
        first["branch_name"], "BR-A (test)",
        "blank: the home branch"
    );
    assert_eq!(rows[1]["checked"]["branch_name"], "BR-B (test)");
    let errors: Vec<(u64, String)> = rows
        .iter()
        .filter(|r| r["status"] == "error")
        .map(|r| {
            (
                r["row"].as_u64().expect("row"),
                r["errors"][0]["field"].as_str().expect("field").to_owned(),
            )
        })
        .collect();
    assert_eq!(
        errors,
        [
            (5, "customer_code".to_owned()),
            (6, "invoice_number".to_owned()),
            (7, "invoice_date".to_owned()),
            (8, "due_date".to_owned()),
            (9, "amount_owed".to_owned()),
            (10, "branch_code".to_owned()),
        ]
    );

    // Readers see it; nothing is posted yet.
    let (s, list) = Call::get(FILES)
        .token(&d.auditor.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["id"], checked["id"]);
    assert_eq!(list["items"][0]["rows"], json!([]));
    let (s, _) = Call::get(FILES).token(&d.agent.token).send(&d.w.app).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, got) = Call::get(format!("{FILES}/{}", id(&checked)))
        .token(&d.auditor.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(got["rows"].as_array().map(Vec::len), Some(9));

    // Applied only once approved; finance can't approve.
    let (s, body) = d.step(&d.finance, &checked, "apply", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "IMPORT_NEEDS_APPROVAL");
    let (s, _) = d.step(&d.finance, &checked, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // The boss approves it (not the checker), then may not apply it.
    let (s, approved) = d
        .step(&d.boss, &checked, "approve", Some("Matches the old ledger"))
        .await;
    assert_eq!(s, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    assert_eq!(approved["decision_comment"], "Matches the old ledger");
    let (s, body) = d.step(&d.boss, &approved, "apply", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "SELF_APPROVAL");
    let (s, body) = d.step(&d.director, &approved, "apply", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");

    let (s, applied) = d
        .step_keyed(&d.finance, &approved, "apply", None, "apply-open-1")
        .await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    assert_eq!(applied["status"], "applied");
    assert_eq!(applied["applied_rows"], 3);
    // A retry answers the same; another try is refused.
    let (s, again) = d
        .step_keyed(&d.finance, &approved, "apply", None, "apply-open-1")
        .await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["version"], applied["version"]);
    let (s, body) = d.step(&d.finance, &applied, "apply", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "INVALID_STATE");

    // One entry per invoice, dated the invoice's date, in the Adjustments journal, approved by
    // the boss, Receivables for the customer with the due date against Opening balances.
    let entries: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT e.entry_date::text, j.code, a.code, oi.balance_due::text
         FROM opening_invoices o
         JOIN finance_entries e ON e.id = o.entry_id
         JOIN finance_journals j ON j.id = e.journal_id
         JOIN finance_lines l ON l.entry_id = e.id AND l.customer_id IS NOT NULL
         JOIN finance_accounts a ON a.id = l.account_id
         JOIN finance_open_items oi ON oi.line_id = l.id
         WHERE e.source_type = 'opening_invoice' AND e.source_id = o.id
           AND e.approved_by IS NOT NULL AND e.approved_by <> e.posted_by
         ORDER BY o.row_no",
    )
    .fetch_all(&d.w.pool)
    .await
    .expect("entries");
    assert_eq!(
        entries,
        [
            (
                "2025-11-01".into(),
                "ADJ".into(),
                "1100".into(),
                "12500.00".into()
            ),
            (
                "2025-12-15".into(),
                "ADJ".into(),
                "1100".into(),
                "800.50".into()
            ),
            (
                "2026-02-01".into(),
                "ADJ".into(),
                "1100".into(),
                "300.00".into()
            ),
        ]
    );
    let owed: Vec<(Uuid, String, String)> = sqlx::query_as(
        "SELECT customer_id, sum(balance_due)::text, min(due_date)::text FROM finance_open_items
         WHERE customer_id IS NOT NULL GROUP BY customer_id ORDER BY sum(balance_due) DESC",
    )
    .fetch_all(&d.w.pool)
    .await
    .expect("open items");
    assert_eq!(
        owed,
        [
            (
                a.parse().expect("uuid"),
                "13300.50".into(),
                "2025-12-01".into()
            ),
            (
                b.parse().expect("uuid"),
                "300.00".into(),
                "2026-03-03".into()
            ),
        ]
    );
    let opening: String = sqlx::query_scalar(
        "SELECT sum(l.credit)::text FROM finance_lines l
         JOIN finance_accounts a ON a.id = l.account_id WHERE a.code = '3900'",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("opening");
    assert_eq!(opening, "13600.50");

    // The same invoices checked again are already brought in: nothing to approve.
    let (s, again) = d.check(&d.finance, "open-again.csv", &file).await;
    assert_eq!(s, StatusCode::CREATED, "{again}");
    assert_eq!(again["ok_rows"], 0);
    assert!(
        again["rows"][0]["errors"][0]["message"]
            .as_str()
            .is_some_and(|m| m.contains("brought in already")),
        "{again}"
    );
    let (s, body) = d.step(&d.director, &again, "approve", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "NOTHING_TO_APPLY");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_file_is_sent_back_with_a_reason_and_an_invoice_comes_in_once(pool: PgPool) {
    let d = Desk::new(pool).await;
    let (_, code) = d.customer("Synthetic Once Pharmacy").await;
    let file =
        format!("Customer,Invoice No,Invoice Date,Amount\n{code},OLD-2001,2026-03-01,1000.00\n");

    // The checker never approves or sends back their own file.
    let (s, mine) = d.check(&d.boss, "once.csv", &file).await;
    assert_eq!(s, StatusCode::CREATED, "{mine}");
    assert_eq!(mine["ok_rows"], 1, "{mine}");
    for step in ["approve", "reject"] {
        let (s, body) = d.step(&d.boss, &mine, step, Some("Mine")).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
        assert_eq!(body["code"], "SELF_APPROVAL");
    }

    // Sent back with a reason; then it can't be approved.
    let (s, body) = d.step(&d.director, &mine, "reject", Some("  ")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, rejected) = d
        .step(&d.director, &mine, "reject", Some("Wrong cut-off date"))
        .await;
    assert_eq!(s, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["status"], "rejected");
    assert_eq!(rejected["decision_comment"], "Wrong cut-off date");
    let (s, body) = d.step(&d.director, &rejected, "approve", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "INVALID_STATE");

    // Two files with the same invoice, both approved: the second is refused once the first is
    // applied.
    let mut approved = Vec::new();
    for name in ["first.csv", "second.csv"] {
        let (s, f) = d.check(&d.finance, name, &file).await;
        assert_eq!(s, StatusCode::CREATED, "{f}");
        let (s, f) = d.step(&d.director, &f, "approve", None).await;
        assert_eq!(s, StatusCode::OK, "{f}");
        approved.push(f);
    }
    let (s, applied) = d.step(&d.finance, &approved[0], "apply", None).await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    let (s, body) = d.step(&d.finance, &approved[1], "apply", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "INVOICE_ALREADY_IMPORTED");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM opening_invoices")
        .fetch_one(&d.w.pool)
        .await
        .expect("count");
    assert_eq!(count, 1);

    // The template is finance's.
    let (s, headers, bytes) = Call::get(format!("{FILES}/template"))
        .token(&d.finance.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        headers[axum::http::header::CONTENT_TYPE]
            .to_str()
            .is_ok_and(|t| t.starts_with("text/csv"))
    );
    assert!(String::from_utf8_lossy(&bytes).starts_with("customer_code,invoice_number"));
    let (s, _, _) = Call::get(format!("{FILES}/template"))
        .token(&d.auditor.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}
