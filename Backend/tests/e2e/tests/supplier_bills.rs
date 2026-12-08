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
