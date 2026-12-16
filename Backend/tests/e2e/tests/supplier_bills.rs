//! Supplier bills over HTTP (plan `finance` phase 4.1; design P2): a bill entered from a
//! posted receipt, matched three ways, an exception decided and approved by a second person,
//! posted to the Purchases journal; held and cancelled bills; who may do what. Every tax rate
//! here is a sample (BD-05).

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const ORDERS: &str = "/api/v1/purchase-orders";
const RECEIPTS: &str = "/api/v1/goods-receipts";
const BILLS: &str = "/api/v1/finance/bills";

struct Desk {
    w: World,
    buyer: TestUser,
    director: TestUser,
    clerk: TestUser,
    finance: TestUser,
    /// finance_officer and director: may make and approve, never the same bill.
    boss: TestUser,
    auditor: TestUser,
    agent: TestUser,
    store: Uuid,
    sku: Uuid,
    supplier: String,
}

/// Times reach the screens as RFC 3339 text: a browser cannot read `time`'s own form.
fn assert_time(v: &Value) {
    let text = v.as_str().unwrap_or_else(|| panic!("a time as text: {v}"));
    time::OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|e| panic!("{text}: {e}"));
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

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let sites = [w.main.id];
        let cat = Catalogue::new(&w).await;
        let (sku, _) = cat.boxed_sku("Synthabill").await;
        cat.approved(
            "uoms",
            json!({"sku_id": sku, "unit_code": "pack", "numerator": 7,
                   "can_sell": false, "can_purchase": true}),
        )
        .await;
        let store = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type, active)
             VALUES ($1, $2, $3, 'MAIN.STORE', 'Main store', 'store', true)",
        )
        .bind(store)
        .bind(w.org.id.as_uuid())
        .bind(w.main.id.as_uuid())
        .execute(&w.pool)
        .await
        .expect("location");
        let mut d = Self {
            buyer: w
                .user("buyer@example.test", &["procurement_officer"], &sites)
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &sites)
                .await,
            finance: w
                .named_user_in(
                    &w.org,
                    "finance@example.test",
                    "Fiona Finance",
                    &["finance_officer"],
                    &[],
                )
                .await,
            boss: w
                .user("boss@example.test", &["finance_officer", "director"], &[])
                .await,
            auditor: w.user("auditor@example.test", &["auditor"], &[]).await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &sites)
                .await,
            store,
            sku,
            supplier: String::new(),
            w,
        };
        let (s, supplier) = d
            .post(
                &d.buyer,
                "/api/v1/suppliers",
                json!({"code": "SYN-BILL", "name": "Synthetic Bills", "synthetic": true,
                       "payment_terms_days": 30}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{supplier}");
        d.supplier = id(&supplier).to_owned();
        for unit in ["box", "pack"] {
            let (s, item) = d
                .post(
                    &d.buyer,
                    &format!("/api/v1/suppliers/{}/items", d.supplier),
                    json!({"sku_id": sku, "unit_code": unit}),
                )
                .await;
            assert_eq!(s, StatusCode::CREATED, "{item}");
        }
        d
    }

    async fn post(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        Call::post(path)
            .token(&user.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn patch(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        Call::patch(path)
            .token(&user.token)
            .json(body)
            .send(&self.w.app)
            .await
    }

    /// An issued order, then a posted receipt of `received` per line (`(unit, ordered, price,
    /// received, bonus)`).
    async fn received(&self, document: &str, lines: &[(&str, i64, &str, i64, i64)]) -> Value {
        let (s, order) = self
            .post(
                &self.buyer,
                ORDERS,
                json!({"supplier_id": self.supplier, "branch_id": self.w.main.id.as_uuid(),
                       "lines": lines.iter().map(|(unit, q, price, _, _)| json!({
                           "sku_id": self.sku, "unit_code": unit, "quantity": q,
                           "unit_price": price,
                       })).collect::<Vec<_>>()}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{order}");
        for (who, step, body) in [
            (&self.buyer, "submit", json!({})),
            (&self.director, "approve", json!({})),
            (&self.buyer, "issue", json!({"method": "phone"})),
        ] {
            let (s, after) = self
                .post(who, &format!("{ORDERS}/{}/{step}", id(&order)), body)
                .await;
            assert_eq!(s, StatusCode::OK, "{step}: {after}");
        }
        let (s, receipt) = self
            .post(
                &self.clerk,
                RECEIPTS,
                json!({
                    "purchase_order_id": id(&order), "location_id": self.store,
                    "supplier_document": document, "received_on": "2026-12-05",
                    "lines": lines.iter().enumerate().map(|(i, (_, _, _, got, bonus))| json!({
                        "order_line_no": i + 1, "quantity": got, "bonus_quantity": bonus,
                        "lot_number": format!("LOT-{document}-{i}"), "expiry": "2028-06",
                    })).collect::<Vec<_>>(),
                }),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{receipt}");
        let (s, posted) = self
            .post(
                &self.clerk,
                &format!("{RECEIPTS}/{}/post", id(&receipt)),
                json!({}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{posted}");
        posted
    }

    async fn approve_tax(&self) {
        let base = "/api/v1/settings/finance-tax";
        let (s, draft) = self
            .post(
                &self.finance,
                &format!("{base}/proposals"),
                json!({"comment": "Sample rates", "value": {"codes": [
                    {"code": "S16", "name": "VAT standard", "kind": "vat_standard",
                     "rates": [{"rate": "16", "valid_from": "2021-01-01"}],
                     "account_code": "2200", "input_account_code": "1300"},
                    {"code": "WHV2", "name": "Withholding VAT", "kind": "withholding_vat",
                     "rates": [{"rate": "2", "valid_from": "2021-01-01"}], "account_code": "1150"}
                ]}}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{draft}");
        let step = |who, step: &'static str| {
            let path = format!("{base}/proposals/{}/{step}", id(&draft));
            async move { self.post(who, &path, json!({})).await }
        };
        assert_eq!(step(&self.finance, "submit").await.0, StatusCode::OK);
        assert_eq!(step(&self.director, "approve").await.0, StatusCode::OK);
    }

    async fn step(
        &self,
        who: &TestUser,
        bill: &Value,
        step: &str,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        self.post(
            who,
            &format!("{BILLS}/{}/{step}", id(bill)),
            json!({"expected_version": bill["version"], "comment": comment}),
        )
        .await
    }
}

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or_default()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_dearer_bill_is_accepted_by_a_second_person_and_posts_to_purchases(pool: PgPool) {
    let d = Desk::new(pool).await;
    let receipt = d
        .received(
            "DN-1",
            &[("box", 10, "250.00", 10, 1), ("pack", 5, "20.00", 5, 0)],
        )
        .await;
    let rid = id(&receipt).to_owned();

    // The receipt waits to be billed; the free box is shown, never billed.
    let (s, open) = d
        .get(
            &d.finance,
            &format!("{BILLS}/unbilled-receipts?supplier_id={}", d.supplier),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{open}");
    assert_eq!(open.as_array().expect("receipts").len(), 1, "{open}");
    assert_eq!(open[0]["lines"][0]["bonus_quantity"], 1);
    assert_eq!(open[0]["lines"][0]["receipt_price"], "250.00");

    let new_bill = json!({"supplier_id": d.supplier, "receipt_ids": [rid], "tax_code": "S16",
                          "supplier_invoice": "SYN-INV-1", "bill_date": "2026-12-08"});
    let (s, e) = d.post(&d.finance, BILLS, new_bill.clone()).await;
    assert_eq!(
        (s, code(&e)),
        (StatusCode::CONFLICT, "TAX_SETTINGS_NOT_APPROVED"),
        "{e}"
    );
    d.approve_tax().await;
    let (s, e) = d
        .post(
            &d.finance,
            BILLS,
            json!({"supplier_id": d.supplier, "receipt_ids": [rid], "tax_code": "WHV2",
                   "supplier_invoice": "SYN-INV-1", "bill_date": "2026-12-08"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert_eq!(fields(&e), ["tax_code"]);

    let (s, bill) = d.post(&d.finance, BILLS, new_bill.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{bill}");
    assert_eq!(bill["status"], "draft");
    assert_eq!(bill["code"], Value::Null, "numbered on posting");
    assert_eq!(bill["due_date"], "2027-01-07", "the supplier's 30 days");
    assert_eq!(bill["match_status"], "matched");
    assert_eq!(
        (&bill["goods_total"], &bill["tax_total"], &bill["total"]),
        (&json!("2600.00"), &json!("416.00"), &json!("3016.00"))
    );
    let preview: Vec<(String, String, String)> = bill["preview"]
        .as_array()
        .expect("preview")
        .iter()
        .map(|l| {
            (
                l["account_code"].as_str().unwrap_or_default().to_owned(),
                l["side"].as_str().unwrap_or_default().to_owned(),
                l["amount"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        preview,
        [
            ("5000".into(), "debit".into(), "2600.00".into()),
            ("1300".into(), "debit".into(), "416.00".into()),
            ("2100".into(), "credit".into(), "3016.00".into()),
        ]
    );
    let (s, e) = d.post(&d.finance, BILLS, new_bill).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "billed once: {e}");
    assert_eq!(fields(&e), ["receipt_ids[0]"]);

    // The supplier bills 262.50 a box: an exception to decide.
    let path = format!("{BILLS}/{}", id(&bill));
    let line = |price: &str, decision: Value| {
        json!({"line_no": 1, "quantity": 10, "unit_price": price, "tax_code": "S16",
               "decision": decision})
    };
    let (s, bill) = d
        .patch(
            &d.finance,
            &path,
            json!({"expected_version": bill["version"], "lines": [line("262.5", Value::Null)]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{bill}");
    assert_eq!(bill["match_status"], "undecided");
    assert_eq!(bill["lines"][0]["price_differs"], true);
    assert_eq!(bill["lines"][0]["unit_price"], "262.50");
    let (s, e) = d.step(&d.finance, &bill, "post", None).await;
    assert_eq!((s, code(&e)), (StatusCode::CONFLICT, "BILL_EXCEPTIONS"));
    let (s, bill) = d
        .patch(
            &d.finance,
            &path,
            json!({"expected_version": bill["version"], "lines": [line("262.50", json!("accept"))]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{bill}");
    assert_eq!(bill["match_status"], "resolved");
    assert_eq!(bill["needs_approval"], true);
    assert_eq!(bill["total"], "3161.00", "2725 + 16% VAT");
    let (s, e) = d.step(&d.finance, &bill, "post", None).await;
    assert_eq!((s, code(&e)), (StatusCode::CONFLICT, "BILL_NEEDS_APPROVAL"));
    let (s, bill) = d.step(&d.finance, &bill, "submit", None).await;
    assert_eq!(s, StatusCode::OK, "{bill}");
    assert_eq!(bill["status"], "awaiting_approval");
    // It waits in the director's My Tasks, not in finance's who made it.
    let (s, waiting) = d
        .get(&d.director, "/api/v1/my-tasks?type=supplier_bill")
        .await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    assert_eq!(waiting["total"], 1, "{waiting}");
    let task = &waiting["items"][0];
    assert_eq!(task["document_id"], bill["id"]);
    assert_eq!(task["self_created"], false);
    assert!(
        task["title"].as_str().expect("title").contains("invoice"),
        "{task}"
    );
    assert_eq!(task["stake"][0]["amount"], "3161.00", "{task}");
    let (_, none) = d
        .get(&d.finance, "/api/v1/my-tasks?type=supplier_bill")
        .await;
    assert_eq!(none["total"], 0, "finance does not approve bills");
    let (s, _) = d.step(&d.finance, &bill, "approve", None).await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "finance makes, the director decides"
    );
    let (s, stale) = d
        .post(
            &d.director,
            &format!("{path}/approve"),
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(
        (s, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );
    let (s, bill) = d
        .step(
            &d.director,
            &bill,
            "approve",
            Some("Price rise agreed by phone"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{bill}");
    assert_eq!(bill["status"], "approved");

    let key = Uuid::new_v4().to_string();
    let post = |version: Value| {
        Call::post(format!("{path}/post"))
            .token(&d.finance.token)
            .idempotency(&key)
            .json(json!({"expected_version": version}))
            .send(&d.w.app)
    };
    let (s, posted) = post(bill["version"].clone()).await;
    assert_eq!(s, StatusCode::OK, "{posted}");
    assert_eq!(posted["status"], "posted");
    assert_eq!(posted["code"], "BILL-2026-00001");
    assert_eq!(posted["balance_due"], "3161.00");
    assert_eq!(posted["preview"], Value::Null);
    let (s, again) = post(bill["version"].clone()).await;
    assert_eq!(
        (s, &again["code"]),
        (StatusCode::OK, &posted["code"]),
        "a retried post answers the same"
    );

    let (s, entry) = d
        .get(
            &d.auditor,
            &format!(
                "/api/v1/finance/entries/{}",
                posted["entry_id"].as_str().expect("entry")
            ),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{entry}");
    assert_eq!(entry["journal_code"], "PUR");
    assert_eq!(entry["entry_date"], "2026-12-08");
    assert_eq!(entry["approved_by_name"], posted["approved_by_name"]);
    let lines: Vec<(String, String, String)> = entry["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| {
            (
                l["account_code"].as_str().unwrap_or_default().to_owned(),
                l["side"].as_str().unwrap_or_default().to_owned(),
                l["amount"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            ("5000".into(), "debit".into(), "2600.00".into()),
            ("5100".into(), "debit".into(), "125.00".into()),
            ("1300".into(), "debit".into(), "436.00".into()),
            ("2100".into(), "credit".into(), "3161.00".into()),
        ],
        "goods at the received price, the rise to variance, VAT, owed to the supplier"
    );
    assert_eq!(entry["lines"][3]["due_date"], "2027-01-07");
    assert_eq!(entry["lines"][3]["partner_name"], "Synthetic Bills");

    let (s, e) = d
        .patch(
            &d.finance,
            &path,
            json!({"expected_version": posted["version"], "notes": "x"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "a posted bill never changes: {e}");

    // The list: posted, due by the due date, found by invoice number; readers only.
    let (s, list) = d
        .get(
            &d.auditor,
            &format!("{BILLS}?status=posted&due_by=2027-01-31&q=inv-1"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["code"], "BILL-2026-00001", "{list}");
    assert_eq!(
        list["items"][0]["receipt_numbers"],
        json!([receipt["number"]])
    );
    let (s, _) = d.get(&d.agent, BILLS).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = d
        .get(
            &d.auditor,
            &format!("{BILLS}/unbilled-receipts?supplier_id={}", d.supplier),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "the auditor only reads bills");
}

#[sqlx::test(migrations = "../../migrations")]
async fn held_bills_wait_makers_never_approve_and_cancelling_frees_the_receipt(pool: PgPool) {
    let d = Desk::new(pool).await;
    d.approve_tax().await;
    let receipt = d.received("DN-2", &[("box", 4, "250.00", 4, 0)]).await;
    let (s, bill) = d
        .post(
            &d.boss,
            BILLS,
            json!({"supplier_id": d.supplier, "receipt_ids": [id(&receipt)], "tax_code": "S16",
                   "supplier_invoice": "SYN-INV-2", "bill_date": "2026-12-08",
                   "due_date": "2026-12-20"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{bill}");
    let path = format!("{BILLS}/{}", id(&bill));
    let billed = |decision: &str, note: Value| {
        json!({"expected_version": bill["version"], "lines": [{"line_no": 1, "quantity": 5,
               "unit_price": "250", "tax_code": "S16", "decision": decision,
               "decision_note": note}]})
    };
    let (s, e) = d.patch(&d.boss, &path, billed("hold", Value::Null)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert_eq!(fields(&e), ["lines[0].decision_note"]);
    let (s, held) = d
        .patch(&d.boss, &path, billed("hold", json!("Billed 5, we got 4")))
        .await;
    assert_eq!(s, StatusCode::OK, "{held}");
    assert_eq!(held["match_status"], "held");
    assert_eq!(held["lines"][0]["quantity_differs"], true);
    let (s, e) = d.step(&d.boss, &held, "post", None).await;
    assert_eq!((s, code(&e)), (StatusCode::CONFLICT, "BILL_ON_HOLD"));
    let (s, list) = d.get(&d.finance, &format!("{BILLS}?exceptions=true")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list["items"].as_array().expect("items").len(), 1, "{list}");

    // Accepting the supplier's quantity: the maker cannot approve it, whatever their roles.
    let (s, accepted) = d
        .patch(
            &d.boss,
            &path,
            json!({"expected_version": held["version"], "lines": [{
            "line_no": 1, "quantity": 5, "unit_price": "250", "tax_code": "S16",
            "decision": "accept"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{accepted}");
    let (s, sent) = d.step(&d.boss, &accepted, "submit", None).await;
    assert_eq!(s, StatusCode::OK, "{sent}");
    let (s, e) = d.step(&d.boss, &sent, "approve", None).await;
    assert_eq!((s, code(&e)), (StatusCode::FORBIDDEN, "SELF_APPROVAL"));
    let (s, e) = d.step(&d.director, &sent, "reject", None).await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a reason to send back: {e}"
    );
    let (s, back) = d
        .step(&d.director, &sent, "reject", Some("We only received 4"))
        .await;
    assert_eq!(s, StatusCode::OK, "{back}");
    assert_eq!(back["status"], "draft");
    assert_eq!(back["decision_comment"], "We only received 4");

    let (s, e) = d.step(&d.finance, &back, "cancel", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    let (s, cancelled) = d
        .step(
            &d.finance,
            &back,
            "cancel",
            Some("Supplier sends a corrected invoice"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    let (s, open) = d
        .get(
            &d.finance,
            &format!("{BILLS}/unbilled-receipts?supplier_id={}", d.supplier),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        open[0]["goods_receipt_id"], receipt["id"],
        "billable again: {open}"
    );

    // The corrected invoice, same number: the cancelled bill frees it too; paying for what
    // was received only needs no approval.
    let (s, again) = d
        .post(
            &d.finance,
            BILLS,
            json!({"supplier_id": d.supplier, "receipt_ids": [id(&receipt)], "tax_code": "S16",
                   "supplier_invoice": "syn-inv-2", "bill_date": "2026-12-09"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{again}");
    let (s, paid_received) = d
        .patch(
            &d.finance,
            &format!("{BILLS}/{}", id(&again)),
            json!({
            "expected_version": again["version"], "lines": [{"line_no": 1, "quantity": 5,
            "unit_price": "260", "tax_code": "S16", "decision": "pay_received"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{paid_received}");
    assert_eq!(paid_received["needs_approval"], false);
    assert_eq!(paid_received["lines"][0]["amount"], "1000.00", "4 at 250");
    let (s, posted) = d.step(&d.finance, &paid_received, "post", None).await;
    assert_eq!(s, StatusCode::OK, "{posted}");
    assert_eq!(posted["total"], "1160.00");
    assert_eq!(posted["approved_by"], Value::Null);
    let (s, e) = d
        .post(
            &d.finance,
            BILLS,
            json!({"supplier_id": d.supplier, "receipt_ids": [id(&receipt)], "tax_code": "S16",
                   "supplier_invoice": "SYN-INV-2", "bill_date": "2026-12-09"}),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::UNPROCESSABLE_ENTITY,
        "nothing left to bill: {e}"
    );
}

const RUNS: &str = "/api/v1/finance/payment-runs";

impl Desk {
    /// A bill entered from a fresh receipt and posted straight away (nothing differs).
    async fn posted_bill(&self, document: &str, price: &str, quantity: i64, due: &str) -> Value {
        let receipt = self
            .received(document, &[("box", quantity, price, quantity, 0)])
            .await;
        let (s, bill) = self
            .post(
                &self.finance,
                BILLS,
                json!({"supplier_id": self.supplier, "receipt_ids": [id(&receipt)],
                       "tax_code": "S16", "supplier_invoice": format!("INV-{document}"),
                       "bill_date": "2026-12-08", "due_date": due}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{bill}");
        let (s, posted) = self.step(&self.finance, &bill, "post", None).await;
        assert_eq!(s, StatusCode::OK, "{posted}");
        posted
    }

    async fn run_step(
        &self,
        who: &TestUser,
        run: &Value,
        step: &str,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        self.post(
            who,
            &format!("{RUNS}/{}/{step}", id(run)),
            json!({"expected_version": run["version"], "comment": comment}),
        )
        .await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_payment_run_is_approved_by_a_second_person_and_pays_each_supplier_once(pool: PgPool) {
    let d = Desk::new(pool).await;
    d.approve_tax().await;
    // 4 boxes at 250 + 16% = 1,160.00 due this month; 2 at 100 + 16% = 232.00 due next month.
    let soon = d.posted_bill("PAY-1", "250.00", 4, "2026-12-20").await;
    let later = d.posted_bill("PAY-2", "100.00", 2, "2027-01-31").await;
    assert_eq!(soon["balance_due"], "1160.00", "{soon}");
    let (s, journals) = d.get(&d.finance, "/api/v1/finance/journals").await;
    assert_eq!(s, StatusCode::OK);
    let bank = journals
        .as_array()
        .expect("journals")
        .iter()
        .find(|j| j["code"] == "BANK")
        .expect("BANK journal")["id"]
        .clone();
    let sales = journals
        .as_array()
        .expect("journals")
        .iter()
        .find(|j| j["code"] == "SAL")
        .expect("SAL journal")["id"]
        .clone();

    // What is due by the end of the month: the first bill only.
    let (s, due) = d
        .get(
            &d.finance,
            &format!("{RUNS}/payable-bills?due_by=2026-12-31"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{due}");
    let due = due.as_array().expect("bills");
    assert_eq!(due.len(), 1);
    assert_eq!(due[0]["balance_due"], "1160.00");
    assert_eq!(
        d.get(&d.auditor, &format!("{RUNS}/payable-bills")).await.0,
        StatusCode::FORBIDDEN
    );

    // Proposing: a bank journal only; finance only.
    let proposal = |journal: &Value| {
        json!({"journal_id": journal, "pay_date": "2026-12-10", "due_by": "2026-12-31",
               "note": "Weekly run"})
    };
    let (s, e) = d.post(&d.finance, RUNS, proposal(&sales)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert_eq!(fields(&e), ["journal_id"]);
    assert_eq!(
        d.post(&d.director, RUNS, proposal(&bank)).await.0,
        StatusCode::FORBIDDEN
    );
    let (s, run) = d.post(&d.finance, RUNS, proposal(&bank)).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    assert_eq!(code(&run), "PR-2026-00001");
    assert_time(&run["proposed_at"]);
    let (_, runs) = d.get(&d.finance, RUNS).await;
    assert_time(&runs["items"][0]["proposed_at"]);
    let (_, bill) = d.get(&d.finance, &format!("{BILLS}/{}", id(&soon))).await;
    for at in ["created_at", "updated_at", "posted_at"] {
        assert_time(&bill[at]);
    }
    let entry = bill["entry_id"].as_str().expect("posted entry");
    let (_, entry) = d
        .get(&d.finance, &format!("/api/v1/finance/entries/{entry}"))
        .await;
    assert_time(&entry["posted_at"]);
    assert_eq!(run["status"], "awaiting_approval");
    assert_eq!(run["total"], "1160.00");
    assert_eq!(run["suppliers"].as_array().expect("suppliers").len(), 1);
    assert_eq!(run["suppliers"][0]["bills"][0]["bill_code"], soon["code"]);
    // The bill is held by the run: nothing else is due.
    let (s, e) = d.post(&d.finance, RUNS, proposal(&bank)).await;
    assert_eq!((s, code(&e)), (StatusCode::CONFLICT, "NOTHING_DUE"), "{e}");
    let (s, e) = d.run_step(&d.finance, &run, "pay", None).await;
    assert_eq!((s, code(&e)), (StatusCode::CONFLICT, "RUN_NEEDS_APPROVAL"));
    let (s, e) = d.run_step(&d.finance, &run, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{e}");

    // A second run, proposed by someone who may also approve: never their own; sent back.
    let (s, other) = d
        .post(
            &d.boss,
            RUNS,
            json!({"journal_id": bank, "pay_date": "2026-12-10", "due_by": "2027-01-31",
                   "bill_ids": [id(&later)]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{other}");
    assert_eq!(code(&other), "PR-2026-00002");
    let (s, e) = d.run_step(&d.boss, &other, "approve", None).await;
    assert_eq!((s, code(&e)), (StatusCode::FORBIDDEN, "SELF_APPROVAL"));
    // Both wait in the director's My Tasks; the boss sees their own run as theirs.
    let (s, waiting) = d
        .get(&d.director, "/api/v1/my-tasks?type=payment_run")
        .await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    let titles: Vec<&str> = waiting["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|t| t["title"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(titles, ["PR-2026-00001", "PR-2026-00002"]);
    assert_eq!(waiting["items"][0]["stake"][0]["amount"], "1160.00");
    let (_, theirs) = d.get(&d.boss, "/api/v1/my-tasks?type=payment_run").await;
    let own = theirs["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|t| t["title"] == "PR-2026-00002")
        .expect("listed");
    assert_eq!(own["self_created"], true);
    let (s, _) = d.run_step(&d.director, &other, "reject", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "a reason to send back");
    let (s, back) = d
        .run_step(&d.director, &other, "reject", Some("Pay in January"))
        .await;
    assert_eq!(s, StatusCode::OK, "{back}");
    assert_eq!(back["status"], "rejected");
    let (s, again) = d.get(&d.finance, &format!("{RUNS}/payable-bills")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        again.as_array().expect("bills").len(),
        1,
        "the later bill is free"
    );
    let (s, e) = d.run_step(&d.director, &back, "approve", None).await;
    assert_eq!((s, code(&e)), (StatusCode::CONFLICT, "INVALID_STATE"));

    // The director approves the first; whoever approved does not pay it; finance pays.
    let (s, approved) = d.run_step(&d.director, &run, "approve", Some("Fine")).await;
    assert_eq!(s, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    let (s, e) = d.run_step(&d.director, &approved, "pay", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{e}");
    let (s, e) = d
        .get(
            &d.finance,
            &format!("{RUNS}/{}/suppliers/{}/remittance", id(&run), d.supplier),
        )
        .await;
    assert_eq!((s, code(&e)), (StatusCode::CONFLICT, "RUN_NOT_PAID"));
    let (s, e) = d
        .post(
            &d.finance,
            &format!("{RUNS}/{}/pay", id(&run)),
            json!({"expected_version": approved["version"], "references": [
                {"supplier_id": Uuid::now_v7(), "reference": "FT-1"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert_eq!(fields(&e), ["references[0].supplier_id"]);
    let key = Uuid::new_v4().to_string();
    let pay = || {
        Call::post(format!("{RUNS}/{}/pay", id(&run)))
            .token(&d.finance.token)
            .idempotency(&key)
            .json(
                json!({"expected_version": approved["version"], "references": [
                {"supplier_id": d.supplier, "reference": " FT2634412XYZ "}]}),
            )
            .send(&d.w.app)
    };
    let (s, paid) = pay().await;
    assert_eq!(s, StatusCode::OK, "{paid}");
    assert_eq!(paid["status"], "paid");
    assert_eq!(paid["paid_by_name"], "Fiona Finance");
    assert_eq!(paid["suppliers"][0]["reference"], "FT2634412XYZ");
    let (s, replay) = pay().await;
    assert_eq!(s, StatusCode::OK, "a replay answers the same: {replay}");
    assert_eq!(replay["version"], paid["version"]);

    // One payment entry: Payables debited for the supplier, the bank credited, matched to
    // the bill, which owes nothing now.
    let entry = paid["suppliers"][0]["entry_id"].as_str().expect("entry");
    let (s, e) = d
        .get(&d.auditor, &format!("/api/v1/finance/entries/{entry}"))
        .await;
    assert_eq!(s, StatusCode::OK, "{e}");
    let lines: Vec<(String, String, String)> = e["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| {
            (
                l["account_code"].as_str().unwrap_or_default().to_owned(),
                l["side"].as_str().unwrap_or_default().to_owned(),
                l["amount"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            ("2100".into(), "debit".into(), "1160.00".into()),
            ("1020".into(), "credit".into(), "1160.00".into()),
        ]
    );
    assert_eq!(e["entry_date"], "2026-12-10");
    let (_, bill) = d.get(&d.finance, &format!("{BILLS}/{}", id(&soon))).await;
    assert_eq!(bill["balance_due"], "0.00", "{bill}");
    let (_, after) = d.run_step(&d.finance, &paid, "cancel", Some("late")).await;
    assert_eq!(code(&after), "INVALID_STATE");

    // The remittance advice, for anyone who reads finance.
    let (s, headers, pdf) = Call::get(format!(
        "{RUNS}/{}/suppliers/{}/remittance",
        id(&run),
        d.supplier
    ))
    .token(&d.auditor.token)
    .send_raw(&d.w.app)
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/pdf");
    assert!(pdf.starts_with(b"%PDF-"), "a PDF");
    assert!(
        headers["content-disposition"]
            .to_str()
            .expect("ascii")
            .contains("remittance-PR-2026-00001-SYN-BILL.pdf")
    );
    let (s, list) = d.get(&d.auditor, &format!("{RUNS}?status=paid")).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list["items"].as_array().expect("items").len(), 1);
    assert_eq!(list["items"][0]["bill_count"], 1);
    assert_eq!(
        d.get(&d.agent, RUNS).await.0,
        StatusCode::FORBIDDEN,
        "telesales reads no runs"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn supplier_ageing_and_the_statement_check_show_what_is_owed(pool: PgPool) {
    let d = Desk::new(pool).await;
    d.approve_tax().await;
    // 1,160.00 due 20 Dec; 232.00 due 31 Jan.
    let soon = d.posted_bill("AGE-1", "250.00", 4, "2026-12-20").await;
    d.posted_bill("AGE-2", "100.00", 2, "2027-01-31").await;
    const AGEING: &str = "/api/v1/finance/payables/ageing";

    // On 25 Jan the first is 36 days late, the second not yet due.
    let (s, a) = d
        .get(&d.auditor, &format!("{AGEING}?as_of=2027-01-25"))
        .await;
    assert_eq!(s, StatusCode::OK, "{a}");
    assert_eq!(a["as_of"], "2027-01-25");
    let rows = a["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 1, "{a}");
    let r = &rows[0];
    assert_eq!(r["supplier_id"], d.supplier.as_str());
    assert_eq!(
        [
            &r["not_due"],
            &r["days_1_30"],
            &r["days_31_60"],
            &r["days_61_90"],
            &r["over_90"]
        ],
        ["232.00", "0.00", "1160.00", "0.00", "0.00"]
    );
    assert_eq!(r["balance"], "1392.00");
    let (_, early) = d
        .get(&d.finance, &format!("{AGEING}?as_of=2026-12-10"))
        .await;
    assert_eq!(early["rows"][0]["not_due"], "1392.00", "{early}");
    let (s, e) = d.get(&d.finance, &format!("{AGEING}?as_of=soon")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert_eq!(
        d.get(&d.agent, AGEING).await.0,
        StatusCode::FORBIDDEN,
        "telesales reads no payables"
    );

    // The supplier's statement says 1,500.00: 108.00 more than Medina has.
    let check = format!(
        "/api/v1/finance/payables/suppliers/{}/statement-check",
        d.supplier
    );
    let (s, c) = d
        .get(&d.finance, &format!("{check}?statement_balance=1500.00"))
        .await;
    assert_eq!(s, StatusCode::OK, "{c}");
    assert_eq!(c["our_balance"], "1392.00");
    assert_eq!(c["statement_balance"], "1500.00");
    assert_eq!(c["difference"], "108.00");
    let items = c["items"].as_array().expect("items");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["kind"], "bill");
    assert_eq!(items[0]["reference"], soon["code"]);
    assert_eq!(items[0]["supplier_invoice"], "INV-AGE-1");
    let (_, plain) = d.get(&d.finance, &check).await;
    assert_eq!(plain["difference"], Value::Null, "{plain}");
    let (s, e) = d
        .get(&d.finance, &format!("{check}?statement_balance=12.345"))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert_eq!(fields(&e), ["statement_balance"]);
    let (s, _) = d
        .get(
            &d.finance,
            &format!(
                "/api/v1/finance/payables/suppliers/{}/statement-check",
                Uuid::now_v7()
            ),
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}
