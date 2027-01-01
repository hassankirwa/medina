//! Month-end over HTTP (plan `finance` phase 9; designs A1, A2, J3, X1f): a manual adjustment
//! is trial-posted when sent, approved by the director (never its maker) and posted by
//! finance (never the approver); a month closes only when its checks pass, finance asks and
//! the director closes; a closed month refuses postings until re-opened; the summary journals
//! export as CSV or Excel and the history keeps each file.
//!
//! Today is after November 2026 in these tests. Every customer and amount is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const PERIODS: &str = "/api/v1/finance/periods";
const ADJUSTMENTS: &str = "/api/v1/finance/adjustments";

struct Desk {
    w: World,
    head: TestUser,
    finance: TestUser,
    director: TestUser,
    auditor: TestUser,
    /// Both finance and director: may make and approve, never the same document.
    boss: TestUser,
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
            auditor: w.user("auditor@example.test", &["auditor"], &[]).await,
            boss: w
                .user("boss@example.test", &["finance_officer", "director"], &[])
                .await,
            w,
        }
    }

    /// A customer with one opening invoice dated 1 November 2026.
    async fn customer(&self, name: &str, legacy: &str, owed: &str) -> String {
        let (s, c) = Call::post("/api/v1/customers")
            .token(&self.head.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(json!({
                "name": name, "customer_type": "pharmacy", "home_branch_id": self.w.br_a.id.as_uuid(),
                "price_level": "wholesale", "payment_terms": "days30", "legacy_code": legacy,
            }))
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{c}");
        let code = c["code"].as_str().expect("code");
        let file = format!(
            "customer_code,invoice_number,invoice_date,due_date,amount_owed\n\
             {code},OLD-{legacy},2026-11-01,,{owed}\n"
        );
        let (s, mut file) = Call::post(format!(
            "/api/v1/finance/opening-imports?file_name={code}.csv"
        ))
        .token(&self.finance.token)
        .csv(file.as_bytes())
        .send(&self.w.app)
        .await;
        assert_eq!(s, StatusCode::CREATED, "{file}");
        for (user, step) in [(&self.director, "approve"), (&self.finance, "apply")] {
            let (s, next) = self
                .post(
                    user,
                    &format!("/api/v1/finance/opening-imports/{}/{step}", id(&file)),
                    json!({"expected_version": file["version"]}),
                )
                .await;
            assert_eq!(s, StatusCode::OK, "{next}");
            file = next;
        }
        id(&c).to_owned()
    }

    async fn account(&self, code: &str) -> Uuid {
        sqlx::query_scalar(
            "SELECT id FROM finance_accounts WHERE organization_id = $1 AND code = $2",
        )
        .bind(self.w.org.id.as_uuid())
        .bind(code)
        .fetch_one(&self.w.pool)
        .await
        .expect("account")
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    /// A fresh `Idempotency-Key` each time.
    async fn post(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        self.post_keyed(user, path, &Uuid::new_v4().to_string(), body)
            .await
    }

    async fn post_keyed(
        &self,
        user: &TestUser,
        path: &str,
        key: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        Call::post(path)
            .token(&user.token)
            .idempotency(key)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn step(
        &self,
        user: &TestUser,
        month: &str,
        step: &str,
        version: &Value,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        self.post(
            user,
            &format!("{PERIODS}/{month}/{step}"),
            json!({"expected_version": version, "comment": comment}),
        )
        .await
    }

    async fn adjust(
        &self,
        user: &TestUser,
        adjustment: &Value,
        step: &str,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        self.post(
            user,
            &format!("{ADJUSTMENTS}/{}/{step}", id(adjustment)),
            json!({"expected_version": adjustment["version"], "comment": comment}),
        )
        .await
    }

    async fn version(&self, month: &str) -> Value {
        let (s, v) = self.get(&self.finance, &format!("{PERIODS}/{month}")).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v["period"]["version"].clone()
    }
}

fn check<'a>(view: &'a Value, key: &str) -> &'a Value {
    view["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["key"] == key)
        .unwrap_or_else(|| panic!("no check {key} in {view}"))
}

#[sqlx::test(migrations = "../../migrations")]
async fn adjustments_are_approved_then_posted_and_months_close_in_order(pool: PgPool) {
    let d = Desk::new(pool).await;
    let coast = d
        .customer("Synthetic Coast Pharmacy", "CUS-00118", "40000.00")
        .await;
    let receivables = d.account("1100").await;
    let bad_debts = d.account("6100").await;
    let branch = d.w.br_a.id.as_uuid();
    let write_off = |date: &str, amount: &str, customer: Option<&str>| {
        json!({
            "branch_id": branch, "date": date, "description": "Write off a disputed balance",
            "lines": [
                {"account_id": bad_debts, "debit": amount},
                {"account_id": receivables, "customer_id": customer, "credit": amount},
            ],
        })
    };

    // The months: this one first, back to November, the first with an entry.
    let (s, list) = d.get(&d.auditor, PERIODS).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let months: Vec<&str> = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|p| p["month"].as_str().expect("month"))
        .collect();
    assert_eq!(months.last(), Some(&"2026-11"), "{list}");
    assert!(
        list["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|p| p["status"] == "open" && p["version"] == 0)
    );
    let (s, _) = d.get(&d.head, PERIODS).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // ---- J3: manual adjustments ----

    // Not balanced: refused before anything is kept.
    let mut unbalanced = write_off("2026-11-25", "500.00", Some(&coast));
    unbalanced["lines"][1]["credit"] = json!("400.00");
    let (s, body) = d.post(&d.finance, ADJUSTMENTS, unbalanced).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert!(body.to_string().contains("not balanced"), "{body}");
    // The ledger's own rules run when sent: a receivable line needs its customer.
    let (s, body) = d
        .post(
            &d.finance,
            ADJUSTMENTS,
            write_off("2026-11-25", "500.00", None),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "ENTRY_RULES", "{body}");
    // Only finance makes adjustments.
    for user in [&d.director, &d.auditor] {
        let (s, _) = d
            .post(
                user,
                ADJUSTMENTS,
                write_off("2026-11-25", "500.00", Some(&coast)),
            )
            .await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{}", user.email);
    }

    // Sent: a retry with the same key is the same adjustment.
    let body = write_off("2026-11-25", "500.00", Some(&coast));
    let (s, a) = d
        .post_keyed(&d.finance, ADJUSTMENTS, "ma-1", body.clone())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{a}");
    assert_eq!(a["status"], "awaiting_approval");
    assert_eq!(a["total"], "500.00");
    assert!(
        a["code"].as_str().expect("code").starts_with("MA-2026-"),
        "{a}"
    );
    assert_eq!(a["lines"][1]["credit"], "500.00");
    assert_eq!(a["lines"][1]["customer_name"], "Synthetic Coast Pharmacy");
    let (s, again) = d.post_keyed(&d.finance, ADJUSTMENTS, "ma-1", body).await;
    assert_eq!(s, StatusCode::CREATED, "{again}");
    assert_eq!(again["id"], a["id"]);
    // Nothing reached the ledger.
    let entries: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM finance_entries WHERE source_type = 'manual_adjustment'",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("count");
    assert_eq!(entries, 0);

    // X1f: it waits in the director's My Tasks.
    let (s, tasks) = d
        .get(&d.director, "/api/v1/my-tasks?type=manual_adjustment")
        .await;
    assert_eq!(s, StatusCode::OK, "{tasks}");
    assert_eq!(tasks["items"][0]["document_id"], a["id"], "{tasks}");
    assert_eq!(tasks["items"][0]["title"], a["code"]);

    // November can't close while it waits.
    let (s, nov) = d.get(&d.finance, &format!("{PERIODS}/2026-11")).await;
    assert_eq!(s, StatusCode::OK, "{nov}");
    assert_eq!(check(&nov, "no_drafts")["ok"], false, "{nov}");
    let (s, body) = d
        .step(&d.finance, "2026-11", "request-close", &json!(0), None)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "CLOSE_CHECKS", "{body}");

    // Finance can't approve; the director can't post; a stale version is refused.
    let (s, _) = d.adjust(&d.finance, &a, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let mut stale = a.clone();
    stale["version"] = json!(7);
    let (s, body) = d.adjust(&d.director, &stale, "approve", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, a) = d.adjust(&d.director, &a, "approve", Some("Agreed")).await;
    assert_eq!(s, StatusCode::OK, "{a}");
    assert_eq!(a["status"], "approved");
    assert!(a["decided_by_name"].is_string());
    let (s, _) = d.adjust(&d.director, &a, "post", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, a) = d.adjust(&d.finance, &a, "post", None).await;
    assert_eq!(s, StatusCode::OK, "{a}");
    assert_eq!(a["status"], "posted");
    assert!(
        a["entry_code"]
            .as_str()
            .expect("entry")
            .starts_with("JE-2026-"),
        "{a}"
    );
    let journal: String = sqlx::query_scalar(
        "SELECT j.code FROM finance_entries e JOIN finance_journals j ON j.id = e.journal_id
         WHERE e.id = $1",
    )
    .bind(Uuid::parse_str(a["entry_id"].as_str().expect("entry")).expect("uuid"))
    .fetch_one(&d.w.pool)
    .await
    .expect("journal");
    assert_eq!(journal, "ADJ");
    // Posted is final.
    let (s, body) = d.adjust(&d.finance, &a, "cancel", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // The director's Done list holds it.
    let (s, done) = d
        .get(
            &d.director,
            "/api/v1/my-tasks?type=manual_adjustment&view=done",
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{done}");

    // Sent back needs a comment; the maker who is also a director can't approve their own.
    let (s, b) = d
        .post(
            &d.boss,
            ADJUSTMENTS,
            write_off("2026-11-26", "250.00", Some(&coast)),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let (s, body) = d.adjust(&d.boss, &b, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "SELF_APPROVAL", "{body}");
    let (s, body) = d.adjust(&d.director, &b, "reject", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, b) = d
        .adjust(
            &d.director,
            &b,
            "reject",
            Some("Attach the customer's letter"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["status"], "rejected");
    // Finance withdraws a third before it is decided.
    let (s, c) = d
        .post(
            &d.finance,
            ADJUSTMENTS,
            write_off("2026-11-27", "100.00", Some(&coast)),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{c}");
    let (s, c) = d.adjust(&d.finance, &c, "cancel", None).await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["status"], "cancelled");

    let (s, page) = d
        .get(&d.auditor, &format!("{ADJUSTMENTS}?status=posted"))
        .await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(page["items"].as_array().expect("items").len(), 1);

    // ---- A1: closing November ----

    // This month (in Nairobi) has not ended: it can't close.
    let today = time::OffsetDateTime::now_utc() + time::Duration::hours(3);
    let current = format!("{}-{:02}", today.year(), u8::from(today.month()));
    let (s, now) = d.get(&d.finance, &format!("{PERIODS}/{current}")).await;
    assert_eq!(s, StatusCode::OK, "{now}");
    assert_eq!(check(&now, "month_ended")["ok"], false, "{now}");
    let (s, body) = d
        .step(&d.finance, &current, "request-close", &json!(0), None)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "CLOSE_CHECKS", "{body}");

    let (s, nov) = d.get(&d.finance, &format!("{PERIODS}/2026-11")).await;
    assert_eq!(s, StatusCode::OK, "{nov}");
    let blocking_ok = nov["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .filter(|c| c["blocking"] == true)
        .all(|c| c["ok"] == true);
    assert!(blocking_ok, "{nov}");
    assert_eq!(nov["figures"]["debits"], nov["figures"]["credits"]);

    // Only finance asks; a retry is the same request.
    let (s, _) = d
        .step(&d.director, "2026-11", "request-close", &json!(0), None)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let ask = json!({"expected_version": 0});
    let (s, nov) = d
        .post_keyed(
            &d.finance,
            &format!("{PERIODS}/2026-11/request-close"),
            "close-nov",
            ask.clone(),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{nov}");
    assert_eq!(nov["period"]["status"], "closing");
    assert_eq!(nov["period"]["version"], 1);
    let (s, again) = d
        .post_keyed(
            &d.finance,
            &format!("{PERIODS}/2026-11/request-close"),
            "close-nov",
            ask,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["period"]["version"], 1);

    // Finance can't close; the director sends it back with a comment, then closes.
    let (s, _) = d
        .step(&d.finance, "2026-11", "close", &json!(1), None)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = d
        .step(&d.director, "2026-11", "send-back", &json!(1), None)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, nov) = d
        .step(
            &d.director,
            "2026-11",
            "send-back",
            &json!(1),
            Some("Check the M-Pesa float"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{nov}");
    assert_eq!(nov["period"]["status"], "open");
    let (s, nov) = d
        .step(&d.finance, "2026-11", "request-close", &json!(2), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{nov}");
    let (s, nov) = d
        .step(&d.director, "2026-11", "close", &json!(3), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{nov}");
    assert_eq!(nov["period"]["status"], "closed");
    assert_eq!(nov["period"]["version"], 4);
    let actions: Vec<&str> = nov["period"]["events"]
        .as_array()
        .expect("events")
        .iter()
        .map(|e| e["action"].as_str().expect("action"))
        .collect();
    assert_eq!(
        actions,
        ["close_requested", "sent_back", "close_requested", "closed"]
    );

    // Nothing posts into a closed month: an adjustment is refused when sent.
    let (s, body) = d
        .post(
            &d.finance,
            ADJUSTMENTS,
            write_off("2026-11-28", "50.00", Some(&coast)),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "PERIOD_CLOSED", "{body}");

    // ---- A2: the summary journals and their export ----

    let (s, summary) = d
        .get(&d.auditor, &format!("{PERIODS}/2026-11/summary"))
        .await;
    assert_eq!(s, StatusCode::OK, "{summary}");
    assert_eq!(summary["period_status"], "closed");
    assert_eq!(summary["debits"], summary["credits"]);
    let codes: Vec<(&str, &str)> = summary["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| {
            (
                l["journal_code"].as_str().expect("journal"),
                l["account_code"].as_str().expect("account"),
            )
        })
        .collect();
    assert!(codes.contains(&("ADJ", "6100")), "{summary}");
    assert!(codes.contains(&("ADJ", "1100")), "{summary}");
    let bad = summary["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .find(|l| l["account_code"] == "6100")
        .expect("6100");
    assert_eq!(bad["debit"], "500.00");

    let (s, headers, csv) = Call::post(format!("{PERIODS}/2026-11/exports?format=csv"))
        .token(&d.auditor.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        headers["content-disposition"]
            .to_str()
            .expect("header")
            .contains("journals-2026-11.csv")
    );
    let csv = String::from_utf8(csv).expect("utf-8");
    assert!(
        csv.starts_with(
            "month,journal_code,journal_name,account_code,account_name,package_code,debit,credit,entries"
        ),
        "{csv}"
    );
    assert!(
        csv.contains("2026-11,ADJ,Adjustments,6100,Bad debts,,500.00,0.00,1"),
        "{csv}"
    );
    let (s, _, xlsx) = Call::post(format!("{PERIODS}/2026-11/exports?format=xlsx"))
        .token(&d.finance.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(xlsx.starts_with(b"PK"), "an xlsx is a zip");
    let (s, history) = d
        .get(&d.director, &format!("{PERIODS}/2026-11/exports"))
        .await;
    assert_eq!(s, StatusCode::OK, "{history}");
    let history = history["items"].as_array().expect("items");
    assert_eq!(history.len(), 2);
    assert_eq!(history[0]["format"], "xlsx");
    assert_eq!(history[1]["format"], "csv");
    assert_eq!(history[1]["period_status"], "closed");

    // ---- re-opening ----

    // October (no entries) closes too; it can't re-open while November is closed.
    let (s, oct) = d
        .step(&d.boss, "2026-10", "request-close", &json!(0), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{oct}");
    let (s, body) = d.step(&d.boss, "2026-10", "close", &json!(1), None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "SELF_APPROVAL", "{body}");
    let (s, oct) = d
        .step(&d.director, "2026-10", "close", &json!(1), None)
        .await;
    assert_eq!(s, StatusCode::OK, "{oct}");
    let (s, body) = d
        .step(
            &d.director,
            "2026-10",
            "reopen",
            &json!(2),
            Some("Late supplier bill"),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "LATER_MONTH_CLOSED", "{body}");

    // November re-opens with a reason, and postings are accepted again.
    let (s, body) = d
        .step(&d.director, "2026-11", "reopen", &json!(4), None)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let version = d.version("2026-11").await;
    let (s, nov) = d
        .step(
            &d.director,
            "2026-11",
            "reopen",
            &version,
            Some("Late credit note"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{nov}");
    assert_eq!(nov["period"]["status"], "open");
    let (s, body) = d
        .post(
            &d.finance,
            ADJUSTMENTS,
            write_off("2026-11-28", "50.00", Some(&coast)),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");

    // Each step is in the audit log.
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events
         WHERE action IN ('finance.period_closed', 'finance.period_reopened')",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("audit");
    assert_eq!(audited, 3);
}
