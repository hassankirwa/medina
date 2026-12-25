//! The payment checker and confirmed money over HTTP (plan `finance-revision` F2). Done when:
//! a till payment shows in Medina at once; the seller's correct code confirms it and a second
//! use is refused; a pasted customer message with no matching receipt never confirms; an
//! uncleared cheque is not available; a silent phone raises a warning; messages from other
//! senders are never kept.
//!
//! Every code, name and message here is made up. The receiving pattern is a test fixture:
//! real patterns wait for the owner's real messages (plan 5A.5).

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const DEVICES: &str = "/api/v1/payment-checker/devices";
const CHECK: &str = "/api/v1/payment-receipts/check-code";

/// A made-up "received" message in the shape the fixture pattern reads.
fn received(code: &str, amount: &str) -> String {
    format!(
        "{code} Confirmed. Ksh{amount} received from TEST PAYER 0700000000 on 24/12/26 at 9:15 AM. \
         New Account balance is Ksh99,999.00."
    )
}

const PATTERN: &str = r"^(?P<code>[A-Z0-9]{10}) Confirmed\.\s*Ksh(?P<amount>[\d,]+\.\d{2}) received from (?P<payer>.+?) \d+ on (?P<date>\d{1,2}/\d{1,2}/\d{2}) at (?P<time>\d{1,2}:\d{2} [AP]M)";

/// The customer's own message (plan 5A.5's fixture): it proves nothing.
const CUSTOMER_MESSAGE: &str = "QA00TEST01 Confirmed. Ksh2,040.00 sent to Gulf African Bank-Paybill for account 0900364801 on 6/10/26 at 10:29 AM New M-PESA balance is Ksh1,234.56.";

struct Desk {
    w: World,
    head: TestUser,
    finance: TestUser,
    director: TestUser,
    clerk: TestUser,
    agent: TestUser,
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn key() -> String {
    Uuid::new_v4().to_string()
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
                .user(
                    "finance@example.test",
                    &["finance_officer"],
                    &[w.br_a.id, w.br_b.id],
                )
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            clerk: w
                .named_user_in(
                    &w.org,
                    "clerk@example.test",
                    "Test Clerk",
                    &["sales_clerk"],
                    &[w.br_a.id],
                )
                .await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            w,
        }
    }

    async fn post(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        Call::post(path)
            .token(&user.token)
            .idempotency(&key())
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn pay(&self, user: &TestUser, body: Value) -> (StatusCode, Value) {
        self.post(user, "/api/v1/finance/payments", body).await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    /// A phone for `branch`, open all day, proposed by finance and approved by the director.
    async fn phone(&self, branch: Uuid, label: &str) -> (Value, String) {
        let (s, device) = self
            .post(
                &self.finance,
                DEVICES,
                json!({"branch_id": branch, "label": label, "opens_at": "00:00", "closes_at": "23:59"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{device}");
        let (s, approval) = self
            .post(
                &self.director,
                &format!("{DEVICES}/{}/approve", id(&device)),
                json!({"expected_version": device["version"]}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{approval}");
        let (s, paired) = Call::post("/api/v1/payment-checker/phone/pair")
            .json(json!({"pairing_code": approval["pairing_code"], "app_version": "0.1-test"}))
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{paired}");
        (
            approval["device"].clone(),
            paired["token"].as_str().expect("token").to_owned(),
        )
    }

    async fn pattern(&self) {
        let (s, p) = self
            .post(
                &self.finance,
                "/api/v1/payment-checker/patterns",
                json!({"name": "Test till receipt", "sender": "MPESA", "account_kind": "mpesa_till",
                       "pattern": PATTERN, "active": true, "sample": received("QA00SAMPLE", "1.00")}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
    }

    async fn send(&self, token: &str, messages: Value) -> (StatusCode, Value) {
        Call::post("/api/v1/payment-checker/phone/messages")
            .header("Authorization", &format!("Device {token}"))
            .json(json!({"messages": messages}))
            .send(&self.w.app)
            .await
    }

    async fn customer(&self, name: &str, branch: Uuid) -> String {
        let (s, c) = self
            .post(
                &self.head,
                "/api/v1/customers",
                json!({"name": name, "customer_type": "pharmacy", "home_branch_id": branch,
                       "price_level": "wholesale", "payment_terms": "days30"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{c}");
        id(&c).to_owned()
    }

    async fn check(
        &self,
        user: &TestUser,
        branch: Uuid,
        customer: &str,
        code: &str,
    ) -> (StatusCode, Value) {
        self.post(
            user,
            CHECK,
            json!({"branch_id": branch, "customer_id": customer, "code": code}),
        )
        .await
    }

    async fn money(&self, customer: &str) -> Value {
        let (s, m) = self
            .get(&self.clerk, &format!("/api/v1/customers/{customer}/money"))
            .await;
        assert_eq!(s, StatusCode::OK, "{m}");
        m
    }
}

fn message(id: &str, sender: &str, text: &str) -> Value {
    json!({"client_message_id": id, "sender": sender, "text": text,
           "received_at": "2026-12-24T06:15:00Z"})
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_phone_pairs_and_sends_till_payments_but_never_other_senders(pool: PgPool) {
    let d = Desk::new(pool).await;
    let br_a = d.w.br_a.id.as_uuid();

    // Finance proposes; finance cannot approve; the director approves and sees the code once.
    let (s, device) = d
        .post(&d.finance, DEVICES, json!({"branch_id": br_a, "label": "Till phone, test", "opens_at": "00:00", "closes_at": "23:59"}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{device}");
    assert_eq!(device["status"], "proposed");
    let (s, tasks) = d.get(&d.director, "/api/v1/my-tasks?view=waiting").await;
    assert_eq!(s, StatusCode::OK, "{tasks}");
    assert_eq!(tasks["items"][0]["type"], "payment_phone", "{tasks}");
    assert_eq!(tasks["items"][0]["document_id"], id(&device));
    let approve = format!("{DEVICES}/{}/approve", id(&device));
    let (s, body) = d
        .post(
            &d.finance,
            &approve,
            json!({"expected_version": device["version"]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, approval) = d
        .post(
            &d.director,
            &approve,
            json!({"expected_version": device["version"]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{approval}");
    let code = approval["pairing_code"].as_str().expect("code").to_owned();
    assert_eq!(code.len(), 8);
    let stored: Option<String> = sqlx::query_scalar(
        "SELECT pairing_code_hash FROM payment_checker_devices WHERE id = $1::uuid",
    )
    .bind(id(&device))
    .fetch_one(&d.w.pool)
    .await
    .expect("hash");
    assert_ne!(
        stored.as_deref(),
        Some(code.as_str()),
        "only the hash is kept"
    );

    // A wrong code does nothing; the right one pairs once.
    let pair = |c: String| {
        Call::post("/api/v1/payment-checker/phone/pair").json(json!({"pairing_code": c}))
    };
    let wrong = if code == "00000000" {
        "11111111"
    } else {
        "00000000"
    };
    let (s, _) = pair(wrong.into()).send(&d.w.app).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, paired) = pair(code.clone()).send(&d.w.app).await;
    assert_eq!(s, StatusCode::OK, "{paired}");
    assert_eq!(paired["config"]["senders"], json!(["MPESA"]));
    let token = paired["token"].as_str().expect("token").to_owned();
    let (s, _) = pair(code).send(&d.w.app).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "a pairing code works once");

    // Patterns are never saved without a real sample they read.
    let (s, body) = d
        .post(&d.finance, "/api/v1/payment-checker/patterns",
              json!({"name": "Guess", "sender": "MPESA", "account_kind": "mpesa_till", "pattern": PATTERN, "active": true}))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    d.pattern().await;

    let batch = json!([
        message("m-1", "MPESA", &received("QA00TEST02", "1,500.00")),
        message(
            "m-2",
            "PROMO",
            "Win a prize! Secret promo text QA00TEST03 Ksh9.00"
        ),
        message(
            "m-3",
            "MPESA",
            "Your M-PESA PIN was changed. New M-PESA balance is Ksh5,000.00."
        ),
    ]);
    let (s, results) = d.send(&token, batch.clone()).await;
    assert_eq!(s, StatusCode::OK, "{results}");
    let outcomes: Vec<&str> = results
        .as_array()
        .expect("results")
        .iter()
        .map(|r| r["outcome"].as_str().expect("outcome"))
        .collect();
    assert_eq!(outcomes, ["recorded", "refused", "not_understood"]);
    // Sent again (no signal earlier): one record each, the other sender still refused.
    let (s, again) = d.send(&token, batch).await;
    assert_eq!(s, StatusCode::OK, "{again}");
    let outcomes: Vec<&str> = again
        .as_array()
        .expect("results")
        .iter()
        .map(|r| r["outcome"].as_str().expect("outcome"))
        .collect();
    assert_eq!(outcomes, ["already_had", "refused", "already_had"]);
    let kept: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM payment_unread_messages WHERE text LIKE '%prize%' OR sender = 'PROMO')
              + (SELECT count(*) FROM payment_receipts WHERE code = 'QA00TEST03')
              + (SELECT count(*) FROM audit_events WHERE changes::text LIKE '%prize%')",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("count");
    assert_eq!(kept, 0, "another sender's message is never kept");

    // The seller sees the payment waiting at once, without its code; finance sees the code.
    let (s, waiting) = d
        .get(
            &d.clerk,
            &format!("/api/v1/payment-receipts?branch_id={br_a}&status=waiting"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    assert_eq!(waiting.as_array().expect("list").len(), 1, "{waiting}");
    assert_eq!(waiting[0]["amount"], "1500.00");
    assert_eq!(waiting[0]["payer_name"], "TEST PAYER");
    assert!(waiting[0]["code"].is_null(), "{waiting}");
    let (s, all) = d.get(&d.finance, "/api/v1/payment-receipts").await;
    assert_eq!(s, StatusCode::OK, "{all}");
    assert_eq!(all[0]["code"], "QA00TEST02");
    // 9:15 AM in Nairobi.
    assert_eq!(all[0]["received_at"], "2026-12-24T06:15:00Z");

    // Not understood goes to finance, balance removed.
    let (s, unread) = d.get(&d.finance, "/api/v1/payment-checker/unread").await;
    assert_eq!(s, StatusCode::OK, "{unread}");
    let text = unread[0]["text"].as_str().expect("text");
    assert!(
        text.contains("[balance removed]") && !text.contains("5,000"),
        "{text}"
    );
    let (s, done) = d
        .post(
            &d.finance,
            &format!("/api/v1/payment-checker/unread/{}/resolve", id(&unread[0])),
            json!({"note": "PIN notice, not a payment"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{done}");

    // Silent for over ten minutes in opening hours: flagged. Checking in clears it.
    sqlx::query("UPDATE payment_checker_devices SET last_seen_at = now() - interval '11 minutes' WHERE id = $1::uuid")
        .bind(id(&device))
        .execute(&d.w.pool)
        .await
        .expect("age");
    let (s, list) = d.get(&d.head, &format!("{DEVICES}?branch_id={br_a}")).await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list[0]["silent"], true, "{list}");
    let (s, _) = Call::post("/api/v1/payment-checker/phone/heartbeat")
        .header("Authorization", &format!("Device {token}"))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    let (_, list) = d.get(&d.head, &format!("{DEVICES}?branch_id={br_a}")).await;
    assert_eq!(list[0]["silent"], false, "{list}");
    // A seller does not see the phones.
    let (s, _) = d.get(&d.clerk, DEVICES).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Cancelled: the token stops at once.
    let (s, cancelled) = d
        .post(
            &d.finance,
            &format!("{DEVICES}/{}/cancel", id(&device)),
            json!({"expected_version": list[0]["version"], "reason": "Phone lost"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{cancelled}");
    let (s, _) = d
        .send(
            &token,
            json!([message("m-9", "MPESA", &received("QA00TEST09", "5.00"))]),
        )
        .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_sellers_code_confirms_once_and_a_customer_message_never_does(pool: PgPool) {
    let d = Desk::new(pool).await;
    let br_a = d.w.br_a.id.as_uuid();
    let br_b = d.w.br_b.id.as_uuid();
    let (_, token_a) = d.phone(br_a, "Till phone A").await;
    let (_, token_b) = d.phone(br_b, "Till phone B").await;
    d.pattern().await;
    let (s, _) = d
        .send(
            &token_a,
            json!([message("a-1", "MPESA", &received("QA00TEST02", "1,500.00"))]),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = d
        .send(
            &token_b,
            json!([message("b-1", "MPESA", &received("QA00TEST04", "700.00"))]),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let customer = d.customer("Synthetic Lake Chemist", br_a).await;

    // The right code, with a different amount said: confirmed for what really arrived.
    let (s, ok) = d
        .post(&d.clerk, CHECK, json!({"branch_id": br_a, "customer_id": customer, "code": "qa00test02", "expected_amount": "1400"}))
        .await;
    assert_eq!(s, StatusCode::OK, "{ok}");
    assert_eq!(ok["result"], "confirmed", "{ok}");
    assert_eq!(ok["amount"], "1500.00");
    assert_eq!(ok["expected"], "1400.00");
    assert!(
        ok["payment_code"]
            .as_str()
            .expect("code")
            .starts_with("RCP-"),
        "{ok}"
    );
    let (s, payment) = d
        .get(
            &d.finance,
            &format!(
                "/api/v1/finance/payments/{}",
                ok["payment_id"].as_str().expect("payment")
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{payment}");
    assert_eq!(payment["method"], "mpesa");
    assert_eq!(payment["reference"], "QA00TEST02");
    assert_eq!(payment["amount"], "1500.00");
    assert_eq!(payment["on_account"], "1500.00");
    let money = d.money(&customer).await;
    assert_eq!(money["available"], "1500.00", "{money}");
    assert_eq!(money["waiting"], "0.00");
    assert_eq!(money["credits"][0]["confirmation"], "receipt");

    // A second use is refused, saying who used it.
    let (s, used) = d.check(&d.agent, br_a, &customer, "QA00TEST02").await;
    assert_eq!(s, StatusCode::OK, "{used}");
    assert_eq!(used["result"], "code_used", "{used}");
    assert_eq!(used["used_by"], "Test Clerk");

    // Pasting the customer's own message, with nothing received: never confirmed.
    let (s, seen) = d.check(&d.agent, br_a, &customer, CUSTOMER_MESSAGE).await;
    assert_eq!(s, StatusCode::OK, "{seen}");
    assert_eq!(seen["result"], "not_seen", "{seen}");
    assert!(
        seen["message"]
            .as_str()
            .expect("message")
            .contains("not proof"),
        "{seen}"
    );
    let payments: i64 =
        sqlx::query_scalar("SELECT count(*) FROM customer_payments WHERE reference = 'QA00TEST01'")
            .fetch_one(&d.w.pool)
            .await
            .expect("count");
    assert_eq!(payments, 0);

    // Paid to another branch's till: still counts, and is that branch's money.
    let (s, other) = d.check(&d.clerk, br_a, &customer, "QA00TEST04").await;
    assert_eq!(s, StatusCode::OK, "{other}");
    assert_eq!(other["result"], "confirmed", "{other}");
    assert_eq!(other["received_at_branch"], d.w.br_b.name.as_str());
    let (_, payment) = d
        .get(
            &d.finance,
            &format!(
                "/api/v1/finance/payments/{}",
                other["payment_id"].as_str().expect("payment")
            ),
        )
        .await;
    assert_eq!(payment["branch_id"], br_b.to_string());
    assert_eq!(d.money(&customer).await["available"], "2200.00");

    // A seller elsewhere cannot check codes at this branch.
    let outsider =
        d.w.user("outsider@example.test", &["sales_clerk"], &[d.w.br_b.id])
            .await;
    let (s, _) = d.check(&outsider, br_a, &customer, "QA00TEST05").await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Five wrong codes stop the seller until the head of branch clears them.
    let (s, bad) = d.check(&d.agent, br_a, &customer, "hello").await;
    assert_eq!(s, StatusCode::OK, "{bad}");
    assert_eq!(bad["result"], "unreadable");
    // Two wrong already (used, not seen) + unreadable = 3.
    assert_eq!(bad["tries_left"], 2, "{bad}");
    for code in ["QA00WRONG1", "QA00WRONG2"] {
        let (s, r) = d.check(&d.agent, br_a, &customer, code).await;
        assert_eq!(s, StatusCode::OK, "{r}");
        assert_eq!(r["result"], "not_seen");
    }
    let (s, stopped) = d.check(&d.agent, br_a, &customer, "QA00WRONG3").await;
    assert_eq!(s, StatusCode::CONFLICT, "{stopped}");
    assert_eq!(stopped["code"], "CODES_STOPPED", "{stopped}");
    let (s, tasks) = d.get(&d.head, "/api/v1/my-tasks?view=waiting").await;
    assert_eq!(s, StatusCode::OK, "{tasks}");
    assert!(
        tasks["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|t| t["type"] == "stopped_seller"),
        "{tasks}"
    );
    let (s, list) = d
        .get(&d.head, "/api/v1/payment-checker/stopped-sellers")
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().expect("list").len(), 1, "{list}");
    let (s, body) = d
        .post(
            &d.clerk,
            "/api/v1/payment-checker/stopped-sellers/clear",
            json!({"branch_id": br_a, "user_id": list[0]["user_id"]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = d
        .post(
            &d.head,
            "/api/v1/payment-checker/stopped-sellers/clear",
            json!({"branch_id": br_a, "user_id": list[0]["user_id"]}),
        )
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let (s, again) = d.check(&d.agent, br_a, &customer, "QA00WRONG3").await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["tries_left"], 4);
}

#[sqlx::test(migrations = "../../migrations")]
async fn money_counts_only_once_confirmed(pool: PgPool) {
    let d = Desk::new(pool).await;
    let br_a = d.w.br_a.id.as_uuid();
    let customer = d.customer("Synthetic Hill Clinic", br_a).await;

    // An uncleared cheque is waiting, not available.
    let (s, cheque) = d.pay(&d.finance, json!({"customer_id": customer, "branch_id": br_a, "method": "cheque", "amount": "3000", "reference": "CHQ-000101", "cheque_bank": "Test Bank"})).await;
    assert_eq!(s, StatusCode::CREATED, "{cheque}");
    let money = d.money(&customer).await;
    assert_eq!(money["available"], "0.00", "{money}");
    assert_eq!(money["waiting"], "3000.00");
    let (s, body) = d
        .post(
            &d.clerk,
            &format!("/api/v1/customer-payments/{}/hand-check", id(&cheque)),
            json!({"note": "Saw it"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "CHEQUE_CLEARS");
    // Cleared (as statement matching marks it): available.
    sqlx::query("UPDATE customer_payments SET banked_on = payment_date, cleared_on = payment_date WHERE id = $1::uuid")
        .bind(id(&cheque))
        .execute(&d.w.pool)
        .await
        .expect("clear");
    assert_eq!(d.money(&customer).await["available"], "3000.00");

    // Cash at the counter counts at once.
    let (s, cash) = d.pay(&d.clerk, json!({"customer_id": customer, "branch_id": br_a, "method": "cash", "amount": "200", "at_counter": true})).await;
    assert_eq!(s, StatusCode::CREATED, "{cash}");
    assert_eq!(d.money(&customer).await["available"], "3200.00");

    // M-Pesa typed in by finance with no receipt waits; the hand check (never by who recorded
    // it) confirms it.
    let (s, mpesa) = d.pay(&d.finance, json!({"customer_id": customer, "branch_id": br_a, "method": "mpesa", "amount": "500", "reference": "QA00TEST07"})).await;
    assert_eq!(s, StatusCode::CREATED, "{mpesa}");
    let money = d.money(&customer).await;
    assert_eq!(money["waiting"], "500.00", "{money}");
    let check = format!("/api/v1/customer-payments/{}/hand-check", id(&mpesa));
    let (s, body) = d
        .post(&d.finance, &check, json!({"note": "Saw it in the till"}))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "SELF_CHECK");
    let (s, body) = d.post(&d.clerk, &check, json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, money) = d
        .post(
            &d.clerk,
            &check,
            json!({"note": "Saw KES 500 in the BR-A till messages"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{money}");
    assert_eq!(money["available"], "3700.00", "{money}");
    assert_eq!(money["waiting"], "0.00");
    let (s, body) = d.post(&d.agent, &check, json!({"note": "Again"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "ALREADY_CHECKED");
    let (s, body) = d
        .post(
            &d.agent,
            &format!("/api/v1/customer-payments/{}/hand-check", id(&cash)),
            json!({"note": "x"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "NOT_NEEDED");
}
