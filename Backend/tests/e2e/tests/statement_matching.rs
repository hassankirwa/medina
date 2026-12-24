//! M-Pesa and bank statement matching over HTTP (plan `finance` phase 6; designs F7, F8),
//! with the sample statements in `tests/fixtures/statements`: a customer code on the line
//! posts the payment at once, a contact phone or a name is suggested, an overlapping file
//! skips what is in, finance matches by hand or sets aside, a returned cheque reverses its
//! payment, and the cheque register moves banked → cleared.
//!
//! Every customer, phone, reference and amount here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const MPESA_FILE: &[u8] =
    include_bytes!("../../fixtures/statements/mpesa-statement-07-dec-2026.csv");
const BANK_FILE: &[u8] = include_bytes!("../../fixtures/statements/kcb-4417-05-07-dec-2026.csv");
const LINES: &str = "/api/v1/finance/statement-lines";

struct Desk {
    w: World,
    head: TestUser,
    finance: TestUser,
    director: TestUser,
    auditor: TestUser,
    clerk: TestUser,
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn line<'a>(import: &'a Value, reference: &str) -> &'a Value {
    import["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .find(|l| l["reference"] == reference)
        .unwrap_or_else(|| panic!("no line {reference} in {import}"))
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let desk = Self {
            head: w
                .user("head@example.test", &["branch_manager"], &[w.br_a.id])
                .await,
            finance: w
                .user("finance@example.test", &["finance_officer"], &[])
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            auditor: w.user("auditor@example.test", &["auditor"], &[]).await,
            clerk: w
                .user("clerk@example.test", &["sales_clerk"], &[w.br_a.id])
                .await,
            w,
        };
        approve_payment_accounts(&desk.w.app, &desk.finance.token, &desk.director.token).await;
        desk
    }

    /// A customer with an old-system code, a contact phone and one opening invoice.
    async fn customer(&self, name: &str, legacy: &str, phone: &str, owed: &str) -> String {
        let (s, c) = Call::post("/api/v1/customers")
            .token(&self.head.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(json!({
                "name": name, "customer_type": "pharmacy", "home_branch_id": self.w.br_a.id.as_uuid(),
                "price_level": "wholesale", "payment_terms": "days30", "legacy_code": legacy,
                "contacts": [{"name": "Accounts", "purpose": "accounts", "phone": phone, "is_primary": true}],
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

    async fn journal(&self, kind: &str) -> Uuid {
        sqlx::query_scalar(
            "SELECT id FROM finance_journals WHERE organization_id = $1 AND kind::text = $2
             AND branch_id = $3 AND active",
        )
        .bind(self.w.org.id.as_uuid())
        .bind(kind)
        .bind(self.w.br_a.id.as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("journal")
    }

    async fn import(
        &self,
        user: &TestUser,
        journal: Uuid,
        name: &str,
        file: &[u8],
    ) -> (StatusCode, Value) {
        Call::post(format!(
            "/api/v1/finance/statement-imports?journal_id={journal}&file_name={name}"
        ))
        .token(&user.token)
        .csv(file)
        .send(&self.w.app)
        .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn post(
        &self,
        user: &TestUser,
        path: &str,
        key: Option<&str>,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut call = Call::post(path).token(&user.token);
        if let Some(key) = key {
            call = call.idempotency(key);
        }
        call.json(body).send(&self.w.app).await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn statements_are_imported_matched_and_cheques_followed(pool: PgPool) {
    let d = Desk::new(pool).await;
    let coast = d
        .customer(
            "Synthetic Coast Pharmacy",
            "CUS-00118",
            "0712 000 230",
            "40000.00",
        )
        .await;
    let uhuru = d
        .customer(
            "Synthetic Uhuru Clinic",
            "CUS-00087",
            "0711 000 087",
            "20000.00",
        )
        .await;
    let afya = d
        .customer("Afya Med Stores Ltd", "AFYA-9", "0722 000 009", "30000.00")
        .await;
    let mpesa = d.journal("mpesa").await;
    let bank = d.journal("bank").await;

    // A cheque Afya paid with, recorded before the bank statement returns it.
    let (s, cheque) = d
        .post(
            &d.finance,
            "/api/v1/finance/payments",
            Some(&Uuid::new_v4().to_string()),
            json!({"customer_id": afya, "method": "cheque", "amount": "9500.00",
                   "date": "2026-12-01", "reference": "004512",
                   "cheque_bank": "Synthetic Bank", "cheque_date": "2026-12-01"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cheque}");

    // Who may import: finance; not the auditor, not a clerk.
    for user in [&d.auditor, &d.clerk] {
        let (s, _) = d.import(user, mpesa, "m.csv", MPESA_FILE).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{}", user.email);
    }
    let (s, body) = d
        .import(&d.finance, Uuid::new_v4(), "m.csv", MPESA_FILE)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // The M-Pesa statement: five lines kept, the failed one left out.
    let (s, m) = d
        .import(
            &d.finance,
            mpesa,
            "mpesa-statement-07-dec-2026.csv",
            MPESA_FILE,
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{m}");
    assert_eq!(
        (m["lines_read"].clone(), m["lines_new"].clone()),
        (json!(5), json!(5)),
        "{m}"
    );
    assert_eq!(m["unreadable"].as_array().map(Vec::len), Some(1), "{m}");
    assert_eq!(m["source"], "mpesa");

    // The account number is Coast's old code: the payment is posted at once.
    let paid = line(&m, "QL3M8XYZ1A");
    assert_eq!(paid["status"], "matched", "{paid}");
    assert_eq!(paid["reason"], "account_ref");
    assert_eq!(paid["customer_id"], coast.as_str());
    assert_eq!(paid["confidence"], 100);
    assert!(
        paid["payment_code"]
            .as_str()
            .is_some_and(|c| c.starts_with("RCP-"))
    );
    let (_, payment) = d
        .get(
            &d.finance,
            &format!(
                "/api/v1/finance/payments/{}",
                paid["payment_id"].as_str().unwrap()
            ),
        )
        .await;
    assert_eq!(payment["amount"], "30000.00");
    assert_eq!(payment["reference"], "QL3M8XYZ1A");
    assert_eq!(payment["journal_name"], "M-Pesa till: BR-A (test)");
    assert_eq!(payment["date"], "2026-12-07");
    assert_eq!(payment["method"], "mpesa");
    // `cus 00087` is Uhuru's, typed loosely.
    let loose = line(&m, "QL3Q1DEF5D");
    assert_eq!(
        (&loose["status"], &loose["customer_id"]),
        (&json!("matched"), &json!(uhuru))
    );
    // The payer's phone is Coast's contact: suggested.
    let phone = line(&m, "QL3N2PQR7B");
    assert_eq!(phone["status"], "suggested", "{phone}");
    assert_eq!(
        (&phone["reason"], &phone["confidence"]),
        (&json!("phone"), &json!(80))
    );
    assert_eq!(phone["customer_id"], coast.as_str());
    assert_eq!(phone["payer_phone"], "+254712000230");
    assert_eq!(line(&m, "QL3P9ABC4C")["status"], "unmatched");
    let charge = line(&m, "QL3P9ABC4D");
    assert_eq!(
        (&charge["status"], &charge["amount"]),
        (&json!("unmatched"), &json!("-33.00"))
    );

    // The same statement again: nothing new.
    let (s, again) = d.import(&d.finance, mpesa, "again.csv", MPESA_FILE).await;
    assert_eq!(s, StatusCode::CREATED, "{again}");
    assert_eq!(
        (again["lines_new"].clone(), again["lines_skipped"].clone()),
        (json!(0), json!(5))
    );

    // Confirming the suggestion records Coast's payment; a retry returns the same line.
    let key = Uuid::new_v4().to_string();
    let path = format!("{LINES}/{}/match", id(phone));
    let body = json!({"expected_version": phone["version"]});
    let (s, confirmed) = d.post(&d.finance, &path, Some(&key), body.clone()).await;
    assert_eq!(s, StatusCode::OK, "{confirmed}");
    assert_eq!(
        (&confirmed["status"], &confirmed["reason"]),
        (&json!("matched"), &json!("phone"))
    );
    let (s, retried) = d.post(&d.finance, &path, Some(&key), body.clone()).await;
    assert_eq!(s, StatusCode::OK, "{retried}");
    assert_eq!(retried["payment_id"], confirmed["payment_id"]);
    // Already decided: refused at its current version, a stale one is a conflict.
    let (s, body) = d
        .post(
            &d.finance,
            &path,
            Some(&Uuid::new_v4().to_string()),
            json!({"expected_version": confirmed["version"]}),
        )
        .await;
    assert_eq!(
        (s, &body["code"]),
        (StatusCode::CONFLICT, &json!("INVALID_STATE")),
        "{body}"
    );
    let (s, body) = d
        .post(
            &d.finance,
            &path,
            Some(&Uuid::new_v4().to_string()),
            json!({"expected_version": 7}),
        )
        .await;
    assert_eq!(
        (s, &body["code"]),
        (StatusCode::CONFLICT, &json!("VERSION_CONFLICT")),
        "{body}"
    );
    // Without a key: refused.
    let (s, _) = d
        .post(&d.finance, &path, None, json!({"expected_version": 1}))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // By hand: the unknown payer is Afya's; the auditor may not.
    let unknown = line(&m, "QL3P9ABC4C");
    let path = format!("{LINES}/{}/match", id(unknown));
    let by_hand = json!({"expected_version": unknown["version"], "customer_id": afya});
    let (s, _) = d
        .post(
            &d.auditor,
            &path,
            Some(&Uuid::new_v4().to_string()),
            by_hand.clone(),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, matched) = d
        .post(
            &d.finance,
            &path,
            Some(&Uuid::new_v4().to_string()),
            by_hand,
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{matched}");
    assert_eq!(
        (&matched["reason"], &matched["customer_id"]),
        (&json!("by_hand"), &json!(afya))
    );

    // The charge is no customer's money: money out is never matched; set aside with a reason.
    let path = format!("{LINES}/{}/match", id(charge));
    let (s, body) = d
        .post(
            &d.finance,
            &path,
            Some(&Uuid::new_v4().to_string()),
            json!({"expected_version": charge["version"], "customer_id": afya}),
        )
        .await;
    assert_eq!(
        (s, &body["code"]),
        (StatusCode::CONFLICT, &json!("NOT_MONEY_IN")),
        "{body}"
    );
    let path = format!("{LINES}/{}/set-aside", id(charge));
    let (s, body) = d
        .post(
            &d.finance,
            &path,
            None,
            json!({"expected_version": charge["version"]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, aside) = d
        .post(
            &d.finance,
            &path,
            None,
            json!({"expected_version": charge["version"], "reason": "M-Pesa paybill charge"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{aside}");
    assert_eq!(
        (&aside["status"], &aside["set_aside_reason"]),
        (&json!("set_aside"), &json!("M-Pesa paybill charge"))
    );

    // The bank statement.
    let (s, b) = d
        .import(&d.finance, bank, "kcb-4417-05-07-dec-2026.csv", BANK_FILE)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    assert_eq!(b["lines_new"], 4, "{b}");
    let code = line(&b, "FT26344ABCDE");
    assert_eq!(
        (&code["status"], &code["reason"]),
        (&json!("matched"), &json!("code_in_details")),
        "{code}"
    );
    assert_eq!(code["customer_id"], uhuru.as_str());
    let named = line(&b, "FT26340FGHIJ");
    assert_eq!(
        (&named["status"], &named["reason"], &named["confidence"]),
        (&json!("suggested"), &json!("name"), &json!(60)),
        "{named}"
    );
    assert_eq!(named["customer_id"], afya.as_str());
    let returned = line(&b, "CHQ004512");
    assert_eq!(
        (&returned["status"], &returned["reason"]),
        (&json!("suggested"), &json!("bounce")),
        "{returned}"
    );
    assert_eq!(returned["payment_id"], cheque["id"]);
    assert_eq!(line(&b, "CHG120811")["status"], "unmatched");

    // The bounce: the cheque payment is reversed, the line bounced.
    let path = format!("{LINES}/{}/bounce", id(returned));
    let (s, bounced) = d
        .post(
            &d.finance,
            &path,
            None,
            json!({"expected_version": returned["version"]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{bounced}");
    assert_eq!(bounced["status"], "bounced");
    let (_, reversed) = d
        .get(
            &d.finance,
            &format!("/api/v1/finance/payments/{}", id(&cheque)),
        )
        .await;
    assert_eq!(reversed["status"], "reversed", "{reversed}");
    let (s, again) = d
        .post(
            &d.finance,
            &path,
            None,
            json!({"expected_version": returned["version"]}),
        )
        .await;
    assert_eq!((s, &again["status"]), (StatusCode::OK, &json!("bounced")));

    // The queue: by journal and status; the auditor reads, a clerk does not.
    let (s, queue) = d
        .get(
            &d.auditor,
            &format!("{LINES}?journal_id={bank}&status=suggested"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{queue}");
    assert_eq!(queue["items"].as_array().map(Vec::len), Some(1));
    let (s, _) = d.get(&d.clerk, LINES).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, imports) = d
        .get(
            &d.auditor,
            &format!("/api/v1/finance/statement-imports?journal_id={mpesa}"),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(imports["items"].as_array().map(Vec::len), Some(2));
    let (_, one) = d
        .get(
            &d.auditor,
            &format!("/api/v1/finance/statement-imports/{}", id(&m)),
        )
        .await;
    assert_eq!(one["lines"].as_array().map(Vec::len), Some(5));

    // The cheque register: a new cheque is banked, then cleared.
    let (s, second) = d
        .post(
            &d.finance,
            "/api/v1/finance/payments",
            Some(&Uuid::new_v4().to_string()),
            json!({"customer_id": afya, "method": "cheque", "amount": "5000.00",
                   "date": "2026-12-02", "reference": "004600",
                   "cheque_bank": "Synthetic Bank", "cheque_date": "2026-12-02"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{second}");
    let (_, open) = d.get(&d.auditor, "/api/v1/finance/cheques?open=true").await;
    assert_eq!(open["items"].as_array().map(Vec::len), Some(1), "{open}");
    let (_, all) = d.get(&d.auditor, "/api/v1/finance/cheques").await;
    let bounced_cheque = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["number"] == "004512")
        .unwrap();
    assert!(bounced_cheque["bounced_at"].is_string());
    assert_eq!(bounced_cheque["reversal_kind"], "bounced");
    let step = |s: &str| format!("/api/v1/finance/cheques/{}/{s}", id(&second));
    let (s, body) = d
        .post(
            &d.finance,
            &step("cleared"),
            None,
            json!({"expected_version": second["version"]}),
        )
        .await;
    assert_eq!(
        (s, &body["code"]),
        (StatusCode::CONFLICT, &json!("NOT_BANKED")),
        "{body}"
    );
    let (s, body) = d
        .post(
            &d.finance,
            &step("banked"),
            None,
            json!({"expected_version": second["version"], "date": "2999-01-01"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, banked) = d
        .post(
            &d.finance,
            &step("banked"),
            None,
            json!({"expected_version": second["version"], "date": "2026-12-03"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{banked}");
    assert_eq!(banked["banked_on"], "2026-12-03");
    let (s, cleared) = d
        .post(
            &d.finance,
            &step("cleared"),
            None,
            json!({"expected_version": banked["version"], "date": "2026-12-05"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["cleared_on"], "2026-12-05");
    let (_, open) = d.get(&d.auditor, "/api/v1/finance/cheques?open=true").await;
    assert_eq!(open["items"].as_array().map(Vec::len), Some(0));
    let (s, _) = d
        .post(
            &d.auditor,
            &step("banked"),
            None,
            json!({"expected_version": cleared["version"]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // G6: a cheque reversed as entered in error is not a bounced cheque in the register.
    let (s, keyed) = d
        .post(
            &d.finance,
            "/api/v1/finance/payments",
            Some(&Uuid::new_v4().to_string()),
            json!({"customer_id": afya, "method": "cheque", "amount": "700.00",
                   "date": "2026-12-04", "reference": "004700",
                   "cheque_bank": "Synthetic Bank", "cheque_date": "2026-12-04"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{keyed}");
    let (s, body) = d
        .post(
            &d.finance,
            &format!("/api/v1/finance/payments/{}/reverse", id(&keyed)),
            Some(&Uuid::new_v4().to_string()),
            json!({"expected_version": keyed["version"], "reason": "Wrong customer",
                   "kind": "entered_in_error"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (_, all) = d.get(&d.auditor, "/api/v1/finance/cheques").await;
    let keyed_cheque = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["number"] == "004700")
        .unwrap();
    assert!(keyed_cheque["bounced_at"].is_null(), "{keyed_cheque}");
    assert!(keyed_cheque["reversed_at"].is_string());
    assert_eq!(keyed_cheque["reversal_kind"], "entered_in_error");
}

/// Finance gaps G3: one bank line paying for two customers is split, one payment each, in one
/// go; a retry returns it; the parts must add up; reversing one part as entered in error
/// reopens the line for what is open, and the rest is matched again; a bounced cheque's
/// reversal would leave a line alone.
#[sqlx::test(migrations = "../../migrations")]
async fn a_line_is_split_across_customers_and_reopened_by_a_mistaken_part(pool: PgPool) {
    let d = Desk::new(pool).await;
    let afya = d
        .customer("Afya Split Chemists", "S1", "+254711000001", "9000.00")
        .await;
    let baraka = d
        .customer("Baraka Split Pharmacy", "S2", "+254711000002", "9000.00")
        .await;
    let chama = d
        .customer("Chama Split Clinic", "S3", "+254711000003", "9000.00")
        .await;
    let bank = d.journal("bank").await;
    let file = "Transaction Date,Value Date,Transaction Details,Reference,Money Out,Money In,Ledger Balance\n\
                08/12/2026,08/12/2026,GROUP PAYMENT TWO SHOPS,FT26350SPLIT,,\"15,000.00\",\"15,000.00\"\n";
    let (s, import) = d
        .import(&d.finance, bank, "split.csv", file.as_bytes())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{import}");
    let l = line(&import, "FT26350SPLIT").clone();
    assert_eq!(l["open_amount"], "15000.00");
    let split = format!("{LINES}/{}/split", id(&l));

    // The parts must add up, each customer once, at least two.
    let (s, body) = d
        .post(
            &d.finance,
            &split,
            Some("split-short"),
            json!({"expected_version": l["version"], "parts": [
                {"customer_id": afya, "amount": "9000.00"},
                {"customer_id": baraka, "amount": "5000.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = d
        .post(
            &d.finance,
            &split,
            Some("split-one"),
            json!({"expected_version": l["version"], "parts": [
                {"customer_id": afya, "amount": "15000.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, _) = d
        .post(
            &d.auditor,
            &split,
            Some("split-auditor"),
            json!({"expected_version": l["version"], "parts": [
                {"customer_id": afya, "amount": "9000.00"},
                {"customer_id": baraka, "amount": "6000.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    let body = json!({"expected_version": l["version"], "parts": [
        {"customer_id": afya, "amount": "9000.00"},
        {"customer_id": baraka, "amount": "6000.00"}]});
    let (s, matched) = d
        .post(&d.finance, &split, Some("split-ok"), body.clone())
        .await;
    assert_eq!(s, StatusCode::OK, "{matched}");
    assert_eq!(matched["status"], "matched");
    assert_eq!(matched["open_amount"], "0.00");
    let parts = matched["parts"].as_array().expect("parts");
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0]["amount"], "9000.00");
    assert_eq!(parts[1]["customer_name"], "Baraka Split Pharmacy");
    // A retry returns the same line; nothing is recorded twice.
    let (s, again) = d.post(&d.finance, &split, Some("split-ok"), body).await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["version"], matched["version"]);
    let (_, payments) = d
        .get(&d.auditor, "/api/v1/finance/payments?search=FT26350SPLIT")
        .await;
    assert_eq!(
        payments["items"].as_array().map(Vec::len),
        Some(2),
        "{payments}"
    );
    // Each paid its own invoice, oldest first: Afya's is settled, Baraka's part paid.
    let afya_payment = parts[0]["payment_id"].as_str().expect("payment");
    let (_, p) = d
        .get(
            &d.auditor,
            &format!("/api/v1/finance/payments/{afya_payment}"),
        )
        .await;
    assert_eq!(p["matches"][0]["amount"], "9000.00", "{p}");

    // Baraka's part was keyed to the wrong shop: reversed as entered in error, the line
    // reopens with 6,000.00 open and Afya's part standing.
    let baraka_payment = parts[1]["payment_id"].as_str().expect("payment");
    let (_, bp) = d
        .get(
            &d.auditor,
            &format!("/api/v1/finance/payments/{baraka_payment}"),
        )
        .await;
    let (s, rev) = d
        .post(
            &d.finance,
            &format!("/api/v1/finance/payments/{baraka_payment}/reverse"),
            Some("rev-baraka"),
            json!({"expected_version": bp["version"], "reason": "Was Chama's money",
                   "kind": "entered_in_error"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{rev}");
    let (_, reopened) = d.get(&d.auditor, &format!("{LINES}/{}", id(&l))).await;
    assert_eq!(reopened["status"], "unmatched", "{reopened}");
    assert_eq!(reopened["open_amount"], "6000.00");
    assert!(reopened["parts"][1]["undone_at"].is_string());
    assert!(reopened["parts"][0]["undone_at"].is_null());
    // A plain match would record the whole line again: refused.
    let (s, body) = d
        .post(
            &d.finance,
            &format!("{LINES}/{}/match", id(&l)),
            Some("match-whole"),
            json!({"expected_version": reopened["version"], "customer_id": chama}),
        )
        .await;
    assert_eq!(
        (s, &body["code"]),
        (StatusCode::CONFLICT, &json!("LINE_PARTLY_MATCHED")),
        "{body}"
    );
    // What is open goes to Chama: one part is enough now.
    let (s, rematched) = d
        .post(
            &d.finance,
            &split,
            Some("split-rest"),
            json!({"expected_version": reopened["version"], "parts": [
                {"customer_id": chama, "amount": "6000.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{rematched}");
    assert_eq!(rematched["status"], "matched");
    assert_eq!(rematched["parts"].as_array().map(Vec::len), Some(3));
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'finance.statement_line_reopened'",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("audit");
    assert_eq!(audit, 1);
}

/// Review fix: a split's later part is a payment no other line may stand for. A second line
/// with the same reference and the part's amount, matched to the part's customer, records a
/// payment of its own instead of taking the part's; the database refuses the link outright.
#[sqlx::test(migrations = "../../migrations")]
async fn a_split_part_is_never_taken_by_another_line(pool: PgPool) {
    let d = Desk::new(pool).await;
    let afya = d
        .customer("Afya Reuse Chemists", "R1", "+254711000011", "9000.00")
        .await;
    let baraka = d
        .customer("Baraka Reuse Pharmacy", "R2", "+254711000012", "9000.00")
        .await;
    let bank = d.journal("bank").await;
    let first = "Transaction Date,Value Date,Transaction Details,Reference,Money Out,Money In,Ledger Balance\n\
                 08/12/2026,08/12/2026,GROUP PAYMENT,FT26350REUSE,,\"5,000.00\",\"5,000.00\"\n";
    let (s, import) = d
        .import(&d.finance, bank, "reuse-1.csv", first.as_bytes())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{import}");
    let l = line(&import, "FT26350REUSE").clone();
    let (s, matched) = d
        .post(
            &d.finance,
            &format!("{LINES}/{}/split", id(&l)),
            Some("reuse-split"),
            json!({"expected_version": l["version"], "parts": [
                {"customer_id": afya, "amount": "3000.00"},
                {"customer_id": baraka, "amount": "2000.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{matched}");
    let baraka_part = matched["parts"][1]["payment_id"]
        .as_str()
        .expect("part")
        .to_owned();

    // The bank reuses the reference a day later for 2,000.00.
    let second = "Transaction Date,Value Date,Transaction Details,Reference,Money Out,Money In,Ledger Balance\n\
                  09/12/2026,09/12/2026,BARAKA REUSE PHARMACY,FT26350REUSE,,\"2,000.00\",\"7,000.00\"\n";
    let (s, import2) = d
        .import(&d.finance, bank, "reuse-2.csv", second.as_bytes())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{import2}");
    let l2 = line(&import2, "FT26350REUSE").clone();
    assert_ne!(
        l2["payment_id"].as_str(),
        Some(baraka_part.as_str()),
        "the part is never suggested again: {l2}"
    );
    if l2["status"] != "matched" {
        let (s, m2) = d
            .post(
                &d.finance,
                &format!("{LINES}/{}/match", id(&l2)),
                Some("reuse-match"),
                json!({"expected_version": l2["version"], "customer_id": baraka}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{m2}");
        assert_eq!(m2["status"], "matched");
        assert_ne!(
            m2["payment_id"].as_str(),
            Some(baraka_part.as_str()),
            "{m2}"
        );
    }
    let (_, payments) = d
        .get(&d.auditor, "/api/v1/finance/payments?search=FT26350REUSE")
        .await;
    assert_eq!(
        payments["items"].as_array().map(Vec::len),
        Some(3),
        "the second line's money is a payment of its own: {payments}"
    );

    // The database refuses a line standing for a payment that is a live part elsewhere.
    let refused = sqlx::query(
        "UPDATE statement_lines SET status = 'matched', payment_id = $1, customer_id = $2,
             decided_at = now(), decided_by = (SELECT id FROM users LIMIT 1)
         WHERE id = $3",
    )
    .bind(Uuid::parse_str(&baraka_part).expect("uuid"))
    .bind(Uuid::parse_str(&baraka).expect("uuid"))
    .bind(Uuid::parse_str(id(&l2)).expect("uuid"))
    .execute(&d.w.pool)
    .await;
    assert!(refused.is_err(), "a part linked to a second line");
}
