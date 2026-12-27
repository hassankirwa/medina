//! Daily closing and reconciliation over HTTP (plan `finance-revision` section 7, F5; ADR
//! 0023): a KES 500 shortage is found by a blind count, explained and approved by a second
//! person; till money moved to Gulf matches both statements and is never a sale; every branch
//! is on one page; month end asks for it all.
//!
//! Every name, amount and reference here is made up.

mod invoice_floor;
use invoice_floor::*;

const DAYS: &str = "/api/v1/finance/branch-days";
const TRANSFERS: &str = "/api/v1/finance/money-transfers";
const PAGE: &str = "/api/v1/finance/reconciliation";

struct Shop {
    f: Floor,
    /// Another sales clerk at MAIN.
    other: TestUser,
    customer: String,
    today: String,
}

impl Shop {
    async fn new(pool: PgPool) -> Self {
        let f = Floor::new(pool).await;
        // Closing started a while ago: the days before today are asked for too.
        sqlx::query(
            "INSERT INTO organization_compliance (organization_id, daily_close_from)
             VALUES ($1, current_date - 40)
             ON CONFLICT (organization_id) DO UPDATE SET daily_close_from = EXCLUDED.daily_close_from",
        )
        .bind(f.w.org.id.as_uuid())
        .execute(&f.w.pool)
        .await
        .expect("start");
        // The test world gives only its selling branches a till and a Gulf account.
        sqlx::query(
            "INSERT INTO branch_payment_accounts (organization_id, branch_id, kind, label, number,
                 paybill, start_date)
             VALUES ($1, $2, 'mpesa_till', 'MAIN till (test)', '5550001', NULL, '2026-01-01'),
                    ($1, $2, 'gulf_bank', 'MAIN Gulf (test)', '555000111', '555111', '2026-01-01')
             ON CONFLICT DO NOTHING",
        )
        .bind(f.w.org.id.as_uuid())
        .bind(f.w.main.id.as_uuid())
        .execute(&f.w.pool)
        .await
        .expect("accounts");
        Self {
            other: f
                .w
                .user("other@example.test", &["sales_clerk"], &[f.w.main.id])
                .await,
            customer: f.customer("Synthetic Counter Pharmacy").await,
            today: f.today().await,
            f,
        }
    }

    async fn go(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        self.f
            .post(user, path, &Uuid::new_v4().to_string(), body)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.f.w.app).await
    }

    async fn day_ago(&self, days: i32) -> String {
        sqlx::query_scalar("SELECT ($1::text::date - $2)::text")
            .bind(&self.today)
            .bind(days)
            .fetch_one(&self.f.w.pool)
            .await
            .expect("day")
    }

    /// Cash taken at the counter today.
    async fn cash(&self, amount: &str) -> Value {
        let (s, p) = self
            .go(
                &self.f.seller,
                "/api/v1/finance/payments",
                json!({"customer_id": self.customer, "method": "cash", "amount": amount,
                       "at_counter": true, "branch_id": self.f.w.main.id,
                       "paid_by": "Synthetic Payer"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        p
    }

    /// Recorded by finance on MAIN's till or Gulf account.
    async fn paid(&self, method: &str, amount: &str, date: &str, reference: &str) -> Value {
        let (s, p) = self
            .go(
                &self.f.finance,
                "/api/v1/finance/payments",
                json!({"customer_id": self.customer, "method": method, "amount": amount,
                       "date": date, "reference": reference}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        p
    }

    async fn view(&self, user: &TestUser, day: &str) -> Value {
        let (s, v) = self
            .get(
                user,
                &format!("{DAYS}/day?branch_id={}&day={day}", self.f.w.main.id),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        v
    }

    async fn count(
        &self,
        user: &TestUser,
        day: &str,
        counted: &str,
        reason: Option<&str>,
    ) -> (StatusCode, Value) {
        self.go(
            user,
            DAYS,
            json!({"branch_id": self.f.w.main.id, "day": day, "counted": counted, "reason": reason}),
        )
        .await
    }

    async fn step(
        &self,
        user: &TestUser,
        day: &Value,
        step: &str,
        mut body: Value,
    ) -> (StatusCode, Value) {
        body["expected_version"] = day["version"].clone();
        self.go(user, &format!("{DAYS}/{}/{step}", id(day)), body)
            .await
    }

    async fn page(&self, day: &str) -> Value {
        let (s, p) = self
            .get(&self.f.finance, &format!("{PAGE}?day={day}"))
            .await;
        assert_eq!(s, StatusCode::OK, "{p}");
        p
    }

    async fn journal(&self, kind: &str) -> Uuid {
        sqlx::query_scalar(
            "SELECT id FROM finance_journals WHERE branch_id = $1 AND kind::text = $2 AND active",
        )
        .bind(self.f.w.main.id.as_uuid())
        .bind(kind)
        .fetch_one(&self.f.w.pool)
        .await
        .expect("journal")
    }

    /// The balance of the account with a code, or of MAIN's account of a kind.
    async fn balance(&self, account: &str) -> String {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(l.debit - l.credit), 0)::numeric(14, 2)::text
             FROM finance_accounts a JOIN finance_lines l ON l.account_id = a.id
             WHERE a.organization_id = $1
               AND (a.code = $2 OR a.id IN (SELECT default_account_id FROM finance_journals
                                            WHERE branch_id = $3 AND kind::text = $2 AND active))",
        )
        .bind(self.f.w.org.id.as_uuid())
        .bind(account)
        .bind(self.f.w.main.id.as_uuid())
        .fetch_one(&self.f.w.pool)
        .await
        .expect("balance")
    }

    async fn payments(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM customer_payments")
            .fetch_one(&self.f.w.pool)
            .await
            .expect("payments")
    }

    async fn import(&self, kind: &str, file: String) -> Value {
        let (s, i) = Call::post(format!(
            "/api/v1/finance/statement-imports?journal_id={}&file_name={kind}.csv",
            self.journal(kind).await
        ))
        .token(&self.f.finance.token)
        .csv(file.as_bytes())
        .send(&self.f.w.app)
        .await;
        assert_eq!(s, StatusCode::CREATED, "{i}");
        i
    }

    /// An M-Pesa statement of `(reference, in, out)` lines on `day`.
    async fn till_statement(&self, day: &str, lines: &[(&str, &str, &str)]) -> Value {
        let mut file = String::from(
            "Receipt No.,Completion Time,Initiation Time,Details,Transaction Status,Paid In,\
             Withdrawn,Balance,Balance Confirmed,Reason Type,Other Party Info,\
             Linked Transaction ID,A/C No.\n",
        );
        for (r, paid, out) in lines {
            file.push_str(&format!(
                "{r},{day} 09:00:00,{day} 09:00:00,Synthetic line,Completed,{paid},{out},0.00,true,Pay,,,\n"
            ));
        }
        self.import("mpesa", file).await
    }

    /// A Gulf statement of `(details, reference, out, in)` lines on `day`.
    async fn gulf_statement(&self, day: &str, lines: &[(&str, &str, &str, &str)]) -> Value {
        let d: Vec<&str> = day.split('-').collect();
        let day = format!("{}/{}/{}", d[2], d[1], d[0]);
        let mut file = String::from(
            "Transaction Date,Value Date,Transaction Details,Reference,Money Out,Money In,Ledger Balance\n",
        );
        for (details, r, out, paid) in lines {
            file.push_str(&format!("{day},{day},{details},{r},{out},{paid},0.00\n"));
        }
        self.import("bank", file).await
    }
}

fn codes(view: &Value) -> Vec<&str> {
    view["blockers"]
        .as_array()
        .expect("blockers")
        .iter()
        .map(|b| b["code"].as_str().expect("code"))
        .collect()
}

fn item<'a>(page: &'a Value, kind: &str) -> Option<&'a Value> {
    page["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|i| i["kind"] == kind)
}

fn branch(page: &Value, id: impl std::fmt::Display) -> &Value {
    page["branches"]
        .as_array()
        .expect("branches")
        .iter()
        .find(|b| b["branch_id"] == id.to_string())
        .unwrap_or_else(|| panic!("no branch {id} in {page}"))
}

fn line_of<'a>(import: &'a Value, reference: &str) -> &'a Value {
    import["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .find(|l| l["reference"] == reference)
        .unwrap_or_else(|| panic!("no line {reference} in {import}"))
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_500_shortage_is_counted_blind_explained_and_approved_by_another(pool: PgPool) {
    let s = Shop::new(pool).await;
    let (f, today) = (&s.f, s.today.clone());
    s.cash("12000.00").await;

    // Blind: what Medina expects is not in the answer before the count.
    let v = s.view(&f.seller, &today).await;
    assert_eq!(
        (&v["cash"], &v["record"]),
        (&Value::Null, &Value::Null),
        "{v}"
    );
    assert_eq!(codes(&v), ["NOT_COUNTED"], "{v}");
    assert_eq!(
        (&v["can_count"], &v["can_close"]),
        (&json!(true), &json!(false))
    );
    assert!(!v.to_string().contains("12000"), "{v}");

    // Not another branch's staff, the auditor-like reader, or a day to come.
    let away =
        f.w.user("away@example.test", &["sales_clerk"], &[f.w.br_a.id])
            .await;
    for user in [&away, &f.finance] {
        let (st, _) = s.count(user, &today, "1", None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{}", user.email);
    }
    let ahead = s.day_ago(-1).await;
    let (st, b) = s.count(&f.seller, &ahead, "1", None).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{b}");

    let (st, day) = s.count(&f.seller, &today, "11500", None).await;
    assert_eq!(st, StatusCode::CREATED, "{day}");
    assert_eq!(
        (
            &day["cash"]["expected"],
            &day["counted"],
            &day["difference"]
        ),
        (&json!("12000.00"), &json!("11500.00"), &json!("-500.00")),
        "{day}"
    );

    // The head of branch may not close it unexplained; a clerk may not close at all.
    let (st, b) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("DIFFERENCE_REASON")),
        "{b}"
    );
    let (st, day) = s
        .step(
            &f.seller,
            &day,
            "notes",
            json!({"difference_reason": "Wrong change given to a customer"}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{day}");
    let (st, _) = s.step(&f.seller, &day, "close", json!({})).await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Counting again needs a reason, keeps both counts, and asks why again. The head counted
    // it now, so another person approves.
    let (st, b) = s.count(&f.head, &today, "11500", None).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (st, day) = s
        .count(&f.head, &today, "11500", Some("Counted with the clerk"))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{day}");
    assert_eq!(day["counts"].as_array().map(Vec::len), Some(2), "{day}");
    assert_eq!(day["difference_reason"], Value::Null);
    let (_, day) = s
        .step(
            &f.head,
            &day,
            "notes",
            json!({"difference_reason": "Wrong change"}),
        )
        .await;
    let (st, b) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("SAME_PERSON")),
        "{b}"
    );
    // A stale page closes nothing.
    let mut stale = day.clone();
    stale["version"] = json!(1);
    let (st, b) = s.step(&f.director, &stale, "close", json!({})).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("VERSION_CONFLICT")),
        "{b}"
    );
    let (st, closed) = s.step(&f.director, &day, "close", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{closed}");
    assert_eq!(closed["status"], "closed");
    assert!(closed["difference_entry_id"].is_string());
    assert_eq!(s.balance("6910").await, "500.00");
    assert_eq!(s.balance("cash").await, "11500.00");

    // Closed: no cash on the day by any route until it is reopened.
    let (st, b) = s
        .go(
            &f.seller,
            "/api/v1/finance/payments",
            json!({"customer_id": s.customer, "method": "cash", "amount": "10.00",
                   "at_counter": true, "branch_id": f.w.main.id, "paid_by": "Late Payer"}),
        )
        .await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("DAY_CLOSED")),
        "{b}"
    );
    let (st, b) = s.count(&f.seller, &today, "1", Some("Again")).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("DAY_CLOSED")),
        "{b}"
    );

    // Reopened with a reason: the difference is reversed, and the count is blind again.
    let (st, b) = s
        .step(&f.head, &closed, "reopen", json!({"reason": " "}))
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (st, open) = s
        .step(
            &f.head,
            &closed,
            "reopen",
            json!({"reason": "The note was found"}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{open}");
    assert_eq!(s.balance("6910").await, "0.00");
    assert_eq!(s.balance("cash").await, "12000.00");
    let v = s.view(&f.seller, &today).await;
    assert_eq!(
        (&v["cash"], &v["record"]),
        (&Value::Null, &Value::Null),
        "{v}"
    );
    let (st, day) = s.count(&s.other, &today, "12000", None).await;
    assert_eq!(st, StatusCode::CREATED, "{day}");
    assert_eq!(day["difference"], "0.00");

    // Cash taken after the count: it is counted again. Agreed, the head may close it.
    s.cash("100.00").await;
    let (st, b) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("CASH_MOVED")),
        "{b}"
    );
    let (_, day) = s
        .count(&f.seller, &today, "12100", Some("Sold after the count"))
        .await;
    let (st, closed) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{closed}");
    assert_eq!(closed["difference_entry_id"], Value::Null);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_day_with_till_money_closes_when_it_agrees_or_is_explained(pool: PgPool) {
    let s = Shop::new(pool).await;
    let (f, today) = (&s.f, s.today.clone());
    let before = s.day_ago(1).await;
    s.paid("mpesa", "3000.00", &today, "SYN0TILL01").await;
    let (_, day) = s.count(&s.other, &today, "0", None).await;

    // Nothing to compare the till with yet: say what its phone shows, or why not.
    let (st, b) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("TILL_NOT_COMPARED")),
        "{b}"
    );
    let (_, day) = s
        .step(&s.other, &day, "notes", json!({"till_stated": "2900"}))
        .await;
    let (st, b) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("TILL_DIFFERS")),
        "{b}"
    );
    let (_, day) = s
        .step(&s.other, &day, "notes", json!({"till_stated": "3000"}))
        .await;
    let v = s.view(&f.head, &today).await;
    assert_eq!(
        (v["till"]["state"].as_str(), codes(&v).len()),
        (Some("agrees"), 0),
        "{v}"
    );

    // The statement speaks before the phone.
    s.till_statement(
        &today,
        &[("SYN0TILL01", "3000.00", ""), ("SYN0TILL02", "50.00", "")],
    )
    .await;
    let v = s.view(&f.head, &today).await;
    assert_eq!(v["till"]["statement"], "3050.00", "{v}");
    assert_eq!(codes(&v), ["TILL_DIFFERS"], "{v}");
    let (_, day) = s
        .step(
            &s.other,
            &day,
            "notes",
            json!({"till_explanation": "KES 50 has no customer yet"}),
        )
        .await;

    // Days close in order: cash of yesterday, found late, is dealt with first.
    let cash = s
        .go(
            &f.finance,
            "/api/v1/finance/payments",
            json!({"customer_id": s.customer, "method": "cash", "amount": "700.00",
                   "date": before, "branch_id": f.w.main.id}),
        )
        .await;
    assert_eq!(cash.0, StatusCode::CREATED, "{}", cash.1);
    let (st, b) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("EARLIER_DAY_OPEN")),
        "{b}"
    );
    let (_, first) = s.count(&f.seller, &before, "700", None).await;
    let (st, first) = s.step(&f.head, &first, "close", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{first}");
    let (_, day) = s
        .count(&f.seller, &today, "700", Some("Yesterday's cash"))
        .await;
    assert_eq!(day["cash"]["opening"], "700.00", "{day}");
    let (st, day) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{day}");
    // Only the latest closed day reopens.
    let (st, b) = s
        .step(&f.head, &first, "reopen", json!({"reason": "Check"}))
        .await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("LATER_DAY_CLOSED")),
        "{b}"
    );

    // Lists: the branch its own, another branch's staff nothing, finance everything.
    let away =
        f.w.user("away@example.test", &["branch_manager"], &[f.w.br_a.id])
            .await;
    for (user, n) in [(&f.head, 2), (&away, 0), (&f.finance, 2)] {
        let (st, l) = s.get(user, DAYS).await;
        assert_eq!(
            (st, l.as_array().map(Vec::len)),
            (StatusCode::OK, Some(n)),
            "{l}"
        );
    }
    let (st, _) = s
        .step(&away, &day, "reopen", json!({"reason": "Not mine"}))
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn till_money_moved_to_gulf_matches_both_statements_and_is_not_a_sale(pool: PgPool) {
    let s = Shop::new(pool).await;
    let (f, today) = (&s.f, s.today.clone());
    s.paid("mpesa", "20000.00", &today, "SYN0PAID01").await;
    let (till, gulf) = (s.journal("mpesa").await, s.journal("bank").await);
    let payments = s.payments().await;
    let move_it = json!({"from_journal_id": till, "to_journal_id": gulf, "amount": "15000",
                         "charge": "35", "reference": "SYN0MOVE01"});
    for user in [&f.head, &f.seller, &f.director] {
        let (st, _) = s.go(user, TRANSFERS, move_it.clone()).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{}", user.email);
    }
    let (st, t) = s.go(&f.finance, TRANSFERS, move_it).await;
    assert_eq!(st, StatusCode::CREATED, "{t}");
    assert_eq!(
        (&t["status"], &t["kind"]),
        (&json!("in_transit"), &json!("transfer"))
    );
    assert!(
        t["code"].as_str().is_some_and(|c| c.starts_with("TRF-")),
        "{t}"
    );
    assert_eq!(s.balance("mpesa").await, "4965.00");
    assert_eq!(s.balance("1050").await, "15000.00");
    assert_eq!(s.balance("bank").await, "0.00");

    // The till's statement takes it out, the bank's shows it arrive: both by themselves.
    let till_lines = s
        .till_statement(
            &today,
            &[
                ("SYN0PAID01", "20000.00", ""),
                ("SYN0MOVE01", "", "15035.00"),
            ],
        )
        .await;
    assert_eq!(
        line_of(&till_lines, "SYN0MOVE01")["status"],
        "transfer",
        "{till_lines}"
    );
    let bank_lines = s
        .gulf_statement(
            &today,
            &[(
                "FROM MPESA TILL SYN0MOVE01",
                "SYNFT001",
                "",
                "\"15,000.00\"",
            )],
        )
        .await;
    assert_eq!(
        line_of(&bank_lines, "SYNFT001")["status"],
        "transfer",
        "{bank_lines}"
    );
    let (_, list) = s.get(&f.finance, TRANSFERS).await;
    let t = &list[0];
    assert_eq!(t["status"], "arrived", "{t}");
    assert_eq!(t["lines"].as_array().map(Vec::len), Some(2), "{t}");
    assert_eq!(s.balance("1050").await, "0.00");
    assert_eq!(s.balance("bank").await, "15000.00");
    // Never a payment or a sale, and neither account's day counts it as money in.
    assert_eq!(s.payments().await, payments);
    let v = s.view(&f.head, &today).await;
    assert_eq!(
        (&v["till"]["state"], &v["gulf"]["state"]),
        (&json!("agrees"), &json!("agrees")),
        "{v}"
    );
    assert_eq!(v["gulf"]["statement"], "0.00", "{v}");
    let page = s.page(&today).await;
    assert!(item(&page, "no_customer").is_none(), "{page}");
    let (_, open) = s.get(&f.finance, &format!("{TRANSFERS}?open=true")).await;
    assert_eq!(open, json!([]));

    // A wrong match is undone with a reason and confirmed again by hand.
    let arrival = t["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .find(|l| l["side"] == "in")
        .expect("in");
    let (st, undone) = s
        .go(&f.finance, &format!("{TRANSFERS}/{}/unmatch", id(t)),
            json!({"expected_version": t["version"], "line_id": arrival["line_id"], "reason": "Wrong line"}))
        .await;
    assert_eq!(st, StatusCode::OK, "{undone}");
    assert_eq!(undone["status"], "in_transit");
    assert_eq!(s.balance("1050").await, "15000.00");
    let hint = &undone["suggestions"][0];
    let (st, again) = s
        .go(
            &f.finance,
            &format!("{TRANSFERS}/{}/match", id(t)),
            json!({"expected_version": undone["version"], "line_id": hint["line_id"],
                   "line_version": hint["line_version"]}),
        )
        .await;
    assert_eq!(
        (st, &again["status"]),
        (StatusCode::OK, &json!("arrived")),
        "{again}"
    );
    // Shown on a statement: not cancelled any more.
    let (st, b) = s
        .go(
            &f.finance,
            &format!("{TRANSFERS}/{}/cancel", id(t)),
            json!({"expected_version": again["version"], "reason": "Mistake"}),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{b}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn banked_cash_is_in_transit_until_the_statement_and_late_after_two_days(pool: PgPool) {
    let s = Shop::new(pool).await;
    let (f, today) = (&s.f, s.today.clone());
    s.cash("9000.00").await;
    let bank = |amount: &str, slip: &str, day: &str| json!({"branch_id": f.w.main.id, "amount": amount, "reference": slip, "day": day});
    let (st, _) = s
        .go(
            &f.finance,
            "/api/v1/finance/bankings",
            bank("1", "X", &today),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "the branch banks its own cash");
    let (st, b) = s
        .go(
            &f.seller,
            "/api/v1/finance/bankings",
            bank("8000", " ", &today),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (st, t) = s
        .go(
            &f.seller,
            "/api/v1/finance/bankings",
            bank("8000", "4471", &today),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{t}");
    let (st, b) = s
        .go(
            &f.seller,
            "/api/v1/finance/bankings",
            bank("50", "4471", &today),
        )
        .await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("SLIP_USED")),
        "{b}"
    );
    let (_, day) = s.count(&f.seller, &today, "1000", None).await;
    assert_eq!(
        (&day["cash"]["banked"], &day["difference"]),
        (&json!("8000.00"), &json!("0.00")),
        "{day}"
    );

    // A line of the amount alone proves nothing: a customer may have paid the same. It is
    // suggested, and finance confirms.
    let i = s
        .gulf_statement(&today, &[("CASH DEPOSIT", "SYNFT002", "", "8000.00")])
        .await;
    assert_eq!(line_of(&i, "SYNFT002")["status"], "unmatched", "{i}");
    let (_, list) = s.get(&f.seller, &format!("{TRANSFERS}?open=true")).await;
    let hint = &list[0]["suggestions"][0];
    assert_eq!(hint["reference"], "SYNFT002", "{list}");
    let (st, t) = s
        .go(
            &f.finance,
            &format!("{TRANSFERS}/{}/match", id(&t)),
            json!({"expected_version": t["version"], "line_id": hint["line_id"],
                   "line_version": hint["line_version"]}),
        )
        .await;
    assert_eq!(
        (st, &t["status"]),
        (StatusCode::OK, &json!("arrived")),
        "{t}"
    );

    // Banked last week and never seen: late, until it is explained once.
    let old = s.day_ago(9).await;
    let cash = s
        .go(
            &f.finance,
            "/api/v1/finance/payments",
            json!({"customer_id": s.customer, "method": "cash", "amount": "400.00", "date": old,
                   "branch_id": f.w.main.id}),
        )
        .await;
    assert_eq!(cash.0, StatusCode::CREATED, "{}", cash.1);
    let (st, late) = s
        .go(
            &f.head,
            "/api/v1/finance/bankings",
            bank("400", "4472", &old),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{late}");
    let page = s.page(&today).await;
    let i = item(&page, "transfer_late").unwrap_or_else(|| panic!("late: {page}"));
    assert_eq!(
        (&i["object_id"], &i["amount"]),
        (&late["id"], &json!("400.00"))
    );
    // The head cancels their own banking before anything is matched: the cash is back.
    let (st, c) = s
        .go(
            &f.head,
            &format!("{TRANSFERS}/{}/cancel", id(&late)),
            json!({"expected_version": late["version"], "reason": "Never left the shop"}),
        )
        .await;
    assert_eq!(
        (st, &c["status"]),
        (StatusCode::OK, &json!("cancelled")),
        "{c}"
    );
    assert_eq!(s.balance("cash").await, "1400.00");
    assert!(item(&s.page(&today).await, "transfer_late").is_none());
}

#[sqlx::test(migrations = "../../migrations")]
async fn finance_sees_every_branch_on_one_page_and_month_end_asks_for_it(pool: PgPool) {
    let s = Shop::new(pool).await;
    let (f, today) = (&s.f, s.today.clone());
    let old = s.day_ago(9).await;
    s.cash("1000.00").await;
    let lost = s.paid("mpesa", "2500.00", &old, "SYN0LOST01").await;
    s.paid("mpesa", "600.00", &old, "SYN0DIFF01").await;
    s.till_statement(
        &old,
        &[("SYN0DIFF01", "650.00", ""), ("SYN0WHO001", "80.00", "")],
    )
    .await;

    for user in [&f.head, &f.seller] {
        let (st, _) = s.get(user, PAGE).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{}", user.email);
    }
    let page = s.page(&today).await;
    for b in [f.w.br_a.id, f.w.br_b.id] {
        assert_eq!(branch(&page, b)["day_status"], "no_trade", "{page}");
    }
    let main = branch(&page, f.w.main.id);
    assert_eq!(main["day_status"], "not_counted", "{main}");
    assert_eq!(
        (
            &main["unmatched_lines"],
            &main["unmatched_amount"],
            &main["not_on_statement"]
        ),
        (&json!(1), &json!("80.00"), &json!(1)),
        "{main}"
    );
    let missing = item(&page, "not_on_statement").expect("missing");
    assert_eq!(
        (&missing["object_id"], &missing["reference"]),
        (&lost["id"], &json!("SYN0LOST01"))
    );
    let differs = item(&page, "amount_differs").expect("differs");
    assert_eq!(
        (&differs["amount"], &differs["other_amount"]),
        (&json!("650.00"), &json!("600.00"))
    );

    // Explained once, by finance; money with no customer is matched instead.
    let explain = |kind: &str, object: &Value, reason: &str| json!({"kind": kind, "object_id": object, "reason": reason});
    let path = format!("{PAGE}/explanations");
    let (st, _) = s
        .go(
            &f.director,
            &path,
            explain("not_on_statement", &lost["id"], "x"),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let who = item(&page, "no_customer").expect("no customer");
    let (st, b) = s
        .go(
            &f.finance,
            &path,
            explain("no_customer", &who["object_id"], "x"),
        )
        .await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("MATCH_INSTEAD")),
        "{b}"
    );
    let (st, b) = s
        .go(
            &f.finance,
            &path,
            explain("transfer_late", &lost["id"], "x"),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{b}");
    let body = explain("not_on_statement", &lost["id"], "Paid to the old till");
    let (st, b) = s.go(&f.finance, &path, body.clone()).await;
    assert_eq!(st, StatusCode::NO_CONTENT, "{b}");
    let (st, b) = s.go(&f.finance, &path, body).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("ALREADY_EXPLAINED")),
        "{b}"
    );
    let page = s.page(&today).await;
    assert_eq!(branch(&page, f.w.main.id)["not_on_statement"], 0, "{page}");
    assert_eq!(
        item(&page, "not_on_statement").expect("kept")["explanation"],
        "Paid to the old till"
    );

    // Month end: the open day, what is not explained, and the statement's closing balance.
    let month = &old[..7];
    let checks = |v: &Value, key: &str| -> Value {
        v["checks"]
            .as_array()
            .expect("checks")
            .iter()
            .find(|c| c["key"] == key)
            .unwrap_or_else(|| panic!("no {key} in {v}"))["ok"]
            .clone()
    };
    let period = format!("/api/v1/finance/periods/{month}");
    let (st, v) = s.get(&f.finance, &period).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(checks(&v, "items_explained"), false, "{v}");
    assert_eq!(checks(&v, "statement_balances"), false, "{v}");
    let (st, b) = s
        .go(
            &f.finance,
            &path,
            explain("amount_differs", &differs["object_id"], "KES 50 tip"),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT, "{b}");
    let balances = "/api/v1/finance/statement-balances";
    let (_, list) = s
        .get(&f.finance, &format!("{balances}?month={month}"))
        .await;
    assert_eq!(
        (&list[0]["ledger_balance"], &list[0]["state"]),
        (&json!("3100.00"), &json!("missing")),
        "{list}"
    );
    let closing = |amount: &str, why: Option<&str>| json!({"journal_id": list[0]["journal_id"], "month": month, "closing_balance": amount, "explanation": why});
    let (st, _) = s.go(&f.head, balances, closing("3100", None)).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, b) = s.go(&f.finance, balances, closing("3150", None)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{b}");
    let (st, b) = s
        .go(
            &f.finance,
            balances,
            closing("3150", Some("The KES 50 tip")),
        )
        .await;
    assert_eq!(
        (st, &b["state"], &b["difference"]),
        (StatusCode::OK, &json!("explained"), &json!("50.00")),
        "{b}"
    );
    let (_, v) = s.get(&f.finance, &period).await;
    assert_eq!(checks(&v, "items_explained"), true, "{v}");
    assert_eq!(checks(&v, "statement_balances"), true, "{v}");
    if today.starts_with(month) {
        assert_eq!(checks(&v, "branch_days_closed"), false, "{v}");
    }
    let (_, day) = s.count(&f.seller, &today, "1000", None).await;
    let (st, day) = s.step(&f.head, &day, "close", json!({})).await;
    assert_eq!(st, StatusCode::OK, "{day}");
    let (_, v) = s.get(&f.finance, &period).await;
    assert_eq!(checks(&v, "branch_days_closed"), true, "{v}");
    assert_eq!(
        branch(&s.page(&today).await, f.w.main.id)["day_status"],
        "closed"
    );
}
