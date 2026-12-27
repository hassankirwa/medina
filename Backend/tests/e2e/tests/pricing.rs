//! Pricing phase 2 over HTTP: landed cost of each goods receipt line and the moving
//! weighted-average cost per SKU (BD-07), and the governed pricing setting approved by a
//! second person (ADR 0007, BD-04, BD-42).
//!
//! Suppliers, lots, documents and prices here are made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const ORDERS: &str = "/api/v1/purchase-orders";
const RECEIPTS: &str = "/api/v1/goods-receipts";
const SETTINGS: &str = "/api/v1/settings/pricing";
const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";
const RECEIVED_ON: &str = "2026-11-20";

struct Desk {
    w: World,
    /// procurement_officer at MAIN and BR-A.
    buyer: TestUser,
    /// director: approves orders and prices.
    director: TestUser,
    /// receiving_clerk at MAIN and BR-A.
    clerk: TestUser,
    /// branch_manager at MAIN: reverses postings.
    head: TestUser,
    /// finance_officer: proposes and reads costs.
    finance: TestUser,
    /// A second finance_officer.
    finance2: TestUser,
    main_store: Uuid,
    /// Counted in capsules, bought by the box of 100 or the pack of 7.
    sku: Uuid,
    supplier: Value,
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or_default()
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

async fn location(w: &World, branch: Uuid, code: &str) -> Uuid {
    let location = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type, active)
         VALUES ($1, $2, $3, $4, $4, 'store', true)",
    )
    .bind(location)
    .bind(w.org.id.as_uuid())
    .bind(branch)
    .bind(code)
    .execute(&w.pool)
    .await
    .expect("location");
    location
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let sites = [w.main.id, w.br_a.id];
        let cat = Catalogue::new(&w).await;
        let (sku, _) = cat.boxed_sku("Synthacost").await;
        cat.approved(
            "uoms",
            json!({"sku_id": sku, "unit_code": "pack", "numerator": 7,
                   "can_sell": false, "can_purchase": true}),
        )
        .await;
        let mut d = Self {
            buyer: w
                .user("buyer@example.test", &["procurement_officer"], &sites)
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &sites)
                .await,
            head: w
                .user("head@example.test", &["branch_manager"], &[w.main.id])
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
            finance2: w
                .user("finance2@example.test", &["finance_officer"], &[])
                .await,
            main_store: location(&w, w.main.id.as_uuid(), "MAIN.STORE").await,
            sku,
            supplier: Value::Null,
            w,
        };
        let (status, supplier) = d
            .post(
                &d.buyer,
                "/api/v1/suppliers",
                json!({"code": "SYN-SUP-09", "name": "Synthetic Costs", "synthetic": true}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{supplier}");
        for unit in ["box", "pack"] {
            let (status, item) = d
                .post(
                    &d.buyer,
                    &format!("/api/v1/suppliers/{}/items", id(&supplier)),
                    json!({"sku_id": d.sku, "unit_code": unit}),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{item}");
        }
        d.supplier = supplier;
        d
    }

    async fn post(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        self.post_key(user, path, &Uuid::new_v4().to_string(), body)
            .await
    }

    async fn post_key(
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

    async fn patch(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        Call::patch(path)
            .token(&user.token)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn ok(&self, user: &TestUser, path: &str) -> Value {
        let (status, body) = self.get(user, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    /// An issued order to `site` with `(unit, quantity, price)` lines.
    async fn issued_order(&self, site: Uuid, lines: &[(&str, i64, Option<&str>)]) -> Value {
        let (status, order) = self
            .post(
                &self.buyer,
                ORDERS,
                json!({"supplier_id": id(&self.supplier), "branch_id": site,
                       "lines": lines.iter().map(|(unit, q, price)| json!({
                           "sku_id": self.sku, "unit_code": unit, "quantity": q,
                           "unit_price": price,
                       })).collect::<Vec<_>>()}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{order}");
        for (who, step, body) in [
            (&self.buyer, "submit", json!({})),
            (&self.director, "approve", json!({})),
            (&self.buyer, "issue", json!({"method": "phone"})),
        ] {
            let (status, after) = self
                .post(who, &format!("{ORDERS}/{}/{step}", id(&order)), body)
                .await;
            assert_eq!(status, StatusCode::OK, "{step}: {after}");
        }
        order
    }

    /// A draft receipt; `lines` are `(order_line_no, quantity, bonus, lot, unit_price)`.
    async fn draft(
        &self,
        order: &Value,
        store: Uuid,
        document: &str,
        lines: &[(i64, i64, i64, &str, Option<&str>)],
        landed_costs: Value,
    ) -> Value {
        let (status, receipt) = self
            .post(
                &self.clerk,
                RECEIPTS,
                json!({
                    "purchase_order_id": id(order), "location_id": store,
                    "supplier_document": document, "received_on": RECEIVED_ON,
                    "landed_costs": landed_costs,
                    "lines": lines.iter().map(|(n, q, b, lot, price)| json!({
                        "order_line_no": n, "quantity": q, "bonus_quantity": b,
                        "lot_number": lot, "expiry": "2028-06", "unit_price": price,
                    })).collect::<Vec<_>>(),
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{receipt}");
        receipt
    }

    async fn post_receipt(&self, receipt: &Value) -> (StatusCode, Value) {
        self.post(
            &self.clerk,
            &format!("{RECEIPTS}/{}/post", id(receipt)),
            json!({}),
        )
        .await
    }

    /// Posts as the clerk, who sees no landed cost (BD-43), and returns the receipt as
    /// finance reads it, with the cost of each line.
    async fn posted(&self, receipt: &Value) -> Value {
        let (status, body) = self.post_receipt(receipt).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        for line in body["lines"].as_array().expect("lines") {
            assert_eq!(
                line["cost"],
                Value::Null,
                "cost hidden from the clerk: {body}"
            );
        }
        let path = format!("{RECEIPTS}/{}", id(&body));
        let seen = self.ok(&self.clerk, &path).await;
        assert!(
            seen["lines"]
                .as_array()
                .expect("lines")
                .iter()
                .all(|l| l["cost"].is_null()),
            "and on reading it again: {seen}"
        );
        self.ok(&self.finance, &path).await
    }

    async fn reverse(&self, receipt: &Value) {
        let (status, body) = self
            .post(
                &self.head,
                &format!(
                    "/api/v1/stock/postings/{}/reverse",
                    receipt["posting_id"].as_str().expect("posting")
                ),
                json!({"reason": "Received against the wrong order"}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    async fn cost(&self) -> Value {
        self.ok(&self.finance, &format!("/api/v1/skus/{}/cost", self.sku))
            .await
    }

    async fn history(&self) -> Vec<Value> {
        self.ok(
            &self.finance,
            &format!("/api/v1/skus/{}/cost/history", self.sku),
        )
        .await["items"]
            .as_array()
            .expect("items")
            .clone()
    }
}

/// `(average_cost, last_receipt_cost, on_hand)` as the API shows them.
fn summary(cost: &Value) -> (Value, Value, Value) {
    (
        cost["average_cost"].clone(),
        cost["last_receipt_cost"].clone(),
        cost["on_hand"].clone(),
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn receipts_cost_their_lines_and_move_the_average(pool: PgPool) {
    let d = Desk::new(pool.clone()).await;
    let main = d.w.main.id.as_uuid();

    // Nothing received yet: no average.
    let cost = d.cost().await;
    assert_eq!(summary(&cost), (Value::Null, Value::Null, json!(0)));
    assert_eq!(cost["stock_value"], Value::Null);

    // 1. From zero stock: 4 boxes and 1 free at 1,250.00, with 300.00 of freight. 500
    //    capsules land at 5,300.00: 10.600000 each, the bonus lowering the unit cost.
    let order1 = d.issued_order(main, &[("box", 10, Some("1250.00"))]).await;
    let r1 = d
        .draft(
            &order1,
            d.main_store,
            "SYN-INV-1",
            &[(1, 4, 1, "SYN-C-1", None)],
            json!([{"kind": "freight", "amount": "300.00", "description": "Truck"}]),
        )
        .await;
    assert_eq!(r1["landed_costs"][0]["amount"], "300.00");
    assert_eq!(
        r1["lines"][0]["cost"],
        Value::Null,
        "costed only when posted"
    );
    let r1 = d.posted(&r1).await;
    let line = &r1["lines"][0]["cost"];
    assert_eq!(
        (
            &line["base_quantity"],
            &line["unit_price"],
            &line["price_source"],
            &line["goods_value"],
            &line["charges"],
            &line["landed_value"],
            &line["unit_cost"]
        ),
        (
            &json!(500),
            &json!("1250.00"),
            &json!("order"),
            &json!("5000.00"),
            &json!("300.00"),
            &json!("5300.00"),
            &json!("10.600000")
        )
    );
    let cost = d.cost().await;
    assert_eq!(
        summary(&cost),
        (json!("10.600000"), json!("10.600000"), json!(500))
    );
    assert_eq!(cost["stock_value"], "5300.00");
    assert_eq!(cost["last_goods_receipt_id"], r1["id"]);

    // 2. Two lines of the SKU on one receipt: 2 boxes at the invoice price 1,280.00 (the
    //    order said 1,300.00) and 3 packs of 7 at 99.99. 150.01 of clearing and duty is spread
    //    by value to the cent: 134.28 and 15.73.
    let order2 = d
        .issued_order(
            main,
            &[("box", 2, Some("1300.00")), ("pack", 3, Some("99.99"))],
        )
        .await;
    let r2 = d
        .draft(
            &order2,
            d.main_store,
            "SYN-INV-2",
            &[
                (1, 2, 0, "SYN-C-2", Some("1280.00")),
                (2, 3, 0, "SYN-C-3", None),
            ],
            json!([{"kind": "clearing", "amount": "100.00"},
                   {"kind": "duty", "amount": "50.01"}]),
        )
        .await;
    let r2 = d.posted(&r2).await;
    let costs: Vec<_> = r2["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| {
            (
                l["cost"]["price_source"].clone(),
                l["cost"]["charges"].clone(),
                l["cost"]["landed_value"].clone(),
                l["cost"]["unit_cost"].clone(),
            )
        })
        .collect();
    assert_eq!(
        costs,
        vec![
            (
                json!("receipt"),
                json!("134.28"),
                json!("2694.28"),
                json!("13.471400")
            ),
            (
                json!("order"),
                json!("15.73"),
                json!("315.70"),
                json!("15.033333")
            ),
        ]
    );
    // (500 × 10.6 + 3,009.98) / 721 = 11.5256310…; the receipt's own cost 3,009.98 / 221.
    assert_eq!(
        summary(&d.cost().await),
        (json!("11.525631"), json!("13.619819"), json!(721))
    );

    // The history shows each move, newest first, with the stock it averaged over.
    let history = d.history().await;
    let rows: Vec<_> = history
        .iter()
        .map(|h| {
            (
                h["kind"].clone(),
                h["on_hand_before"].clone(),
                h["quantity"].clone(),
                h["value"].clone(),
                h["average_after"].clone(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (
                json!("receipt"),
                json!(500),
                json!(221),
                json!("3009.980000"),
                json!("11.525631")
            ),
            (
                json!("receipt"),
                json!(0),
                json!(500),
                json!("5300.000000"),
                json!("10.600000")
            ),
        ]
    );
    assert_eq!(history[1]["average_before"], Value::Null);
    assert_eq!(history[0]["changed_by_name"], "Test User");
    let page = d
        .ok(
            &d.finance,
            &format!("/api/v1/skus/{}/cost/history?limit=1", d.sku),
        )
        .await;
    assert_eq!(page["items"][0]["id"], history[0]["id"]);
    let next = d
        .ok(
            &d.finance,
            &format!(
                "/api/v1/skus/{}/cost/history?limit=1&before={}",
                d.sku,
                page["next_before"].as_str().expect("next")
            ),
        )
        .await;
    assert_eq!(next["items"][0]["id"], history[1]["id"]);
    assert_eq!(next["next_before"], Value::Null);

    // 3. Reversing the second receipt takes its value back out at its own cost:
    //    (721 × 11.525631 − 3,009.98) / 500 = 10.5999999… → 10.600000. The last receipt
    //    cost falls back to the first receipt.
    d.reverse(&r2).await;
    let cost = d.cost().await;
    assert_eq!(
        summary(&cost),
        (json!("10.600000"), json!("10.600000"), json!(500))
    );
    assert_eq!(cost["last_goods_receipt_id"], r1["id"]);
    let undo = &d.history().await[0];
    assert_eq!(
        (&undo["kind"], &undo["quantity"], &undo["value"]),
        (
            &json!("receipt_reversal"),
            &json!(-221),
            &json!("-3009.980000")
        )
    );

    // 4. Reversing the first leaves nothing: the average stays, no receipt is standing.
    d.reverse(&r1).await;
    let cost = d.cost().await;
    assert_eq!(summary(&cost), (json!("10.600000"), Value::Null, json!(0)));
    assert_eq!(cost["last_goods_receipt_id"], Value::Null);

    // 5. Stock back at zero: the next receipt's cost is the average, whatever came before.
    let r3 = d
        .draft(
            &order1,
            d.main_store,
            "SYN-INV-3",
            &[(1, 2, 0, "SYN-C-4", None)],
            json!([]),
        )
        .await;
    d.posted(&r3).await;
    assert_eq!(
        summary(&d.cost().await),
        (json!("12.500000"), json!("12.500000"), json!(200))
    );
    assert_eq!(d.history().await.len(), 5);

    // Every move is audited in the posting's transaction; costs and history never change.
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'pricing.sku_cost.changed'
           AND object_id = $1",
    )
    .bind(d.sku)
    .fetch_one(&pool)
    .await
    .expect("audit");
    assert_eq!(audited, 5);
    for sql in [
        "UPDATE goods_receipt_line_costs SET unit_cost = 0",
        "DELETE FROM sku_cost_changes",
        "UPDATE sku_cost_changes SET average_after = 0",
    ] {
        assert!(sqlx::query(sql).execute(&pool).await.is_err(), "{sql}");
    }
    // Landed costs of a posted receipt never change.
    assert!(
        sqlx::query("DELETE FROM goods_receipt_charges WHERE goods_receipt_id = $1")
            .bind(Uuid::parse_str(id(&r1)).expect("uuid"))
            .execute(&pool)
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_receipt_without_a_price_waits_for_one(pool: PgPool) {
    let d = Desk::new(pool).await;
    let order = d
        .issued_order(d.w.main.id.as_uuid(), &[("pack", 5, None)])
        .await;
    let receipt = d
        .draft(
            &order,
            d.main_store,
            "SYN-INV-9",
            &[(1, 5, 0, "SYN-NP-1", None)],
            json!([]),
        )
        .await;
    let (status, body) = d.post_receipt(&receipt).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "COST_UNKNOWN"),
        "{body}"
    );
    assert_eq!(d.cost().await["on_hand"], 0, "nothing was posted");

    // Bad prices and landed costs are refused field by field.
    let (status, body) = d
        .patch(
            &d.clerk,
            &format!("{RECEIPTS}/{}", id(&receipt)),
            json!({"expected_version": 1,
                   "lines": [{"order_line_no": 1, "quantity": 5, "lot_number": "SYN-NP-1",
                              "expiry": "2028-06", "unit_price": "1.005"}],
                   "landed_costs": [{"kind": "freight", "amount": "-3"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        fields(&body),
        ["lines[0].unit_price", "landed_costs[0].amount"]
    );

    // The invoice price entered on the receipt: 5 packs of 7 at 33.33 = 166.65 / 35.
    let (status, edited) = d
        .patch(
            &d.clerk,
            &format!("{RECEIPTS}/{}", id(&receipt)),
            json!({"expected_version": 1,
                   "lines": [{"order_line_no": 1, "quantity": 5, "lot_number": "SYN-NP-1",
                              "expiry": "2028-06", "unit_price": "33.33"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(edited["lines"][0]["unit_price"], "33.33");
    let posted = d.posted(&edited).await;
    assert_eq!(posted["lines"][0]["cost"]["price_source"], "receipt");
    assert_eq!(posted["lines"][0]["cost"]["unit_cost"], "4.761429");
    let cost = d.cost().await;
    assert_eq!(
        summary(&cost),
        (json!("4.761429"), json!("4.761429"), json!(35))
    );
    // On hand × average, rounded to cents only for showing.
    assert_eq!(cost["average_cost_display"], "4.76");
    assert_eq!(cost["stock_value"], "166.65");

    // A posted receipt keeps its prices and landed costs.
    let (status, body) = d
        .patch(
            &d.clerk,
            &format!("{RECEIPTS}/{}", id(&receipt)),
            json!({"expected_version": posted["version"], "landed_costs": []}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_receipts_of_one_sku_take_turns(pool: PgPool) {
    let d = Desk::new(pool).await;
    // Only the main warehouse buys: 1 box at 1,000.00 and 3 boxes at 1,400.00, received at
    // the same time; in either order the average ends at (1,000 + 4,200) / 400 = 13.
    let main_order = d
        .issued_order(d.w.main.id.as_uuid(), &[("box", 1, Some("1000.00"))])
        .await;
    let second_order = d
        .issued_order(d.w.main.id.as_uuid(), &[("box", 3, Some("1400.00"))])
        .await;
    let a = d
        .draft(
            &main_order,
            d.main_store,
            "SYN-INV-A",
            &[(1, 1, 0, "SYN-T-1", None)],
            json!([]),
        )
        .await;
    let b = d
        .draft(
            &second_order,
            d.main_store,
            "SYN-INV-B",
            &[(1, 3, 0, "SYN-T-2", None)],
            json!([]),
        )
        .await;
    let (ra, rb) = tokio::join!(d.post_receipt(&a), d.post_receipt(&b));
    assert_eq!(
        (ra.0, rb.0),
        (StatusCode::OK, StatusCode::OK),
        "{ra:?} {rb:?}"
    );

    assert_eq!(d.cost().await["average_cost"], "13.000000");
    assert_eq!(d.cost().await["on_hand"], 400);
    // The later one averaged over the earlier one's stock: neither missed the other.
    let mut seen: Vec<(i64, i64)> = d
        .history()
        .await
        .iter()
        .map(|h| {
            (
                h["on_hand_before"].as_i64().expect("before"),
                h["quantity"].as_i64().expect("quantity"),
            )
        })
        .collect();
    seen.sort();
    assert!(
        seen == vec![(0, 100), (100, 300)] || seen == vec![(0, 300), (300, 100)],
        "{seen:?}"
    );
}

fn pricing(main: &str, branch: &str, flag: &str) -> Value {
    json!({"markup_basis": "markup", "min_markup_main_to_branch": main,
           "min_markup_branch_selling": branch, "margin_flag_below": flag,
           "rounding": "half_up_whole_shilling"})
}

async fn step(
    d: &Desk,
    who: &TestUser,
    proposal: &Value,
    step: &str,
    body: Value,
) -> (StatusCode, Value) {
    d.post(who, &format!("{PROPOSALS}/{}/{step}", id(proposal)), body)
        .await
}

#[sqlx::test(migrations = "../../migrations")]
async fn pricing_settings_need_a_second_person(pool: PgPool) {
    let d = Desk::new(pool.clone()).await;

    // Nothing is approved by a migration: there is no setting in force yet.
    let view = d.ok(&d.finance, SETTINGS).await;
    assert_eq!(view, json!({"effective": null, "pending": []}));
    assert_eq!(d.get(&d.clerk, SETTINGS).await.0, StatusCode::FORBIDDEN);
    assert_eq!(d.ok(&d.director, SETTINGS).await["effective"], Value::Null);
    let (status, _) = d
        .post(
            &d.buyer,
            PROPOSALS,
            json!({"value": pricing("2", "10", "15"), "comment": "x"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Every value field and the comment are checked.
    let (status, body) = d
        .post(
            &d.finance,
            PROPOSALS,
            json!({"value": pricing("-2", "10.001", "100"), "comment": " "}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        fields(&body),
        [
            "value.min_markup_main_to_branch",
            "value.min_markup_branch_selling",
            "value.margin_flag_below",
            "comment"
        ]
    );

    // A draft; the same key and body replays it, another body is a conflict.
    let body = json!({"value": pricing("2.00", "10", "15"), "comment": "BD-04 opening values"});
    let (status, draft) = d.post_key(&d.finance, PROPOSALS, "p-1", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{draft}");
    assert_eq!(
        (
            &draft["number"],
            &draft["status"],
            &draft["value"]["min_markup_main_to_branch"]
        ),
        (&json!(1), &json!("draft"), &json!("2"))
    );
    assert_eq!(draft["created_by_name"], "Fiona Finance");
    let (status, again) = d.post_key(&d.finance, PROPOSALS, "p-1", body).await;
    assert_eq!((status, &again["id"]), (StatusCode::CREATED, &draft["id"]));
    let (status, clash) = d
        .post_key(
            &d.finance,
            PROPOSALS,
            "p-1",
            json!({"value": pricing("3", "10", "15"), "comment": "other"}),
        )
        .await;
    assert_eq!(
        (status, code(&clash)),
        (StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT")
    );
    // One change under way at a time.
    let (status, busy) = d
        .post(
            &d.finance2,
            PROPOSALS,
            json!({"value": pricing("3", "10", "15"), "comment": "another"}),
        )
        .await;
    assert_eq!(
        (status, code(&busy)),
        (StatusCode::CONFLICT, "PROPOSAL_PENDING")
    );

    // The second finance officer edits the draft; an edit on a stale version is refused.
    let path = format!("{PROPOSALS}/{}", id(&draft));
    let (status, edited) = d
        .patch(
            &d.finance2,
            &path,
            json!({"expected_version": 1, "value": pricing("2", "12.5", "15")}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(edited["version"], 2);
    let (status, stale) = d
        .patch(
            &d.finance,
            &path,
            json!({"expected_version": 1, "comment": "late"}),
        )
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );

    // A draft is not decided; the drafter submits.
    let (status, early) = step(&d, &d.director, &draft, "approve", json!({})).await;
    assert_eq!(
        (status, code(&early)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    let (status, submitted) = step(&d, &d.finance, &draft, "submit", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{submitted}");
    let (status, frozen) = d
        .patch(
            &d.finance,
            &path,
            json!({"expected_version": 3, "comment": "too late"}),
        )
        .await;
    assert_eq!(
        (status, code(&frozen)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );

    // Four eyes: neither the drafter-submitter nor the editor decides it, even with
    // `pricing.approve`; a rejection needs a comment.
    for maker in [&d.finance, &d.finance2] {
        let (status, body) = step(&d, maker, &draft, "approve", json!({})).await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::FORBIDDEN, "SELF_APPROVAL"),
            "{body}"
        );
    }
    let (status, body) = step(&d, &d.director, &draft, "reject", json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, approved) = step(
        &d,
        &d.director,
        &draft,
        "approve",
        json!({"comment": "Agreed"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    assert!(approved["effective_from"].is_string());

    let view = d.ok(&d.finance, SETTINGS).await;
    assert_eq!(view["effective"]["id"], draft["id"]);
    assert_eq!(
        view["effective"]["value"]["min_markup_branch_selling"],
        "12.5"
    );
    assert_eq!(view["pending"], json!([]));

    // A second version, approved by the finance officer who did not make it, replaces the
    // first from its approval.
    let (status, second) = d
        .post(
            &d.finance2,
            PROPOSALS,
            json!({"value": pricing("2", "10", "15"), "comment": "Back to BD-04"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    assert_eq!(second["number"], 2);
    assert_eq!(
        step(&d, &d.finance2, &second, "submit", json!({})).await.0,
        StatusCode::OK
    );
    let (status, rejected) = step(
        &d,
        &d.finance,
        &second,
        "reject",
        json!({"comment": "Keep 12.5 until month end"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["decision_comment"], "Keep 12.5 until month end");
    let (status, third) = d
        .post(
            &d.finance2,
            PROPOSALS,
            json!({"value": pricing("2", "10", "15"), "comment": "Month end: back to BD-04"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{third}");
    step(&d, &d.finance2, &third, "submit", json!({})).await;
    let (status, approved3) = step(&d, &d.finance, &third, "approve", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{approved3}");
    assert_eq!(approved3["replaces_id"], draft["id"]);
    assert_eq!(
        d.ok(&d.director, SETTINGS).await["effective"]["id"],
        third["id"]
    );

    // A draft can be withdrawn; it is history, not pending.
    let (_, fourth) = d
        .post(
            &d.finance,
            PROPOSALS,
            json!({"value": pricing("5", "10", "15"), "comment": "Try 5"}),
        )
        .await;
    let (status, withdrawn) = step(&d, &d.finance, &fourth, "withdraw", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{withdrawn}");
    assert_eq!(withdrawn["status"], "withdrawn");
    let history = d.ok(&d.finance, &format!("{SETTINGS}/history")).await;
    let statuses: Vec<_> = history["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|p| p["status"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(statuses, ["withdrawn", "approved", "rejected", "approved"]);

    // Each step is audited with who and why.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_type = 'setting_proposal'
           AND object_id = $1 ORDER BY seq",
    )
    .bind(Uuid::parse_str(id(&draft)).expect("uuid"))
    .fetch_all(&pool)
    .await
    .expect("audit");
    assert_eq!(
        actions,
        [
            "settings.proposal.created",
            "settings.proposal.updated",
            "settings.proposal.submitted",
            "settings.proposal.approved"
        ]
    );
    // The database refuses a decided proposal changing, and a maker approving.
    assert!(
        sqlx::query("UPDATE setting_proposals SET comment = 'x' WHERE status = 'approved'")
            .execute(&pool)
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn costs_and_settings_stay_inside_the_organization(pool: PgPool) {
    let d = Desk::new(pool).await;
    let outsider =
        d.w.user_in(
            &d.w.other_org,
            "finance@other.test",
            &["finance_officer"],
            &[],
        )
        .await;
    // Cost is finance's: a receiving clerk cannot read it.
    assert_eq!(
        d.get(&d.clerk, &format!("/api/v1/skus/{}/cost", d.sku))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        d.get(&d.clerk, &format!("/api/v1/skus/{}/cost/history", d.sku))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    for path in [
        format!("/api/v1/skus/{}/cost", d.sku),
        format!("/api/v1/skus/{}/cost/history", d.sku),
    ] {
        assert_eq!(
            d.get(&outsider, &path).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let (status, draft) = d
        .post(
            &d.finance,
            PROPOSALS,
            json!({"value": pricing("2", "10", "15"), "comment": "BD-04"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{draft}");
    let path = format!("{PROPOSALS}/{}", id(&draft));
    assert_eq!(d.get(&outsider, &path).await.0, StatusCode::NOT_FOUND);
    let (status, _) = step(&d, &outsider, &draft, "submit", json!({})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // The other organization has its own, empty, settings.
    assert_eq!(
        d.ok(&outsider, SETTINGS).await,
        json!({"effective": null, "pending": []})
    );
}

/// Plan `finance-revision` 10B: VAT charged on the transport of exempt goods cannot be claimed
/// back, so it is part of their cost. 100,000 of goods + 5,000 transport + 800 VAT on the
/// transport lands at 105,800.
#[sqlx::test(migrations = "../../migrations")]
async fn vat_on_the_transport_of_exempt_goods_is_their_cost(pool: PgPool) {
    let d = Desk::new(pool.clone()).await;
    let main = d.w.main.id.as_uuid();
    let product: Uuid = sqlx::query_scalar("SELECT product_id FROM skus WHERE id = $1")
        .bind(d.sku)
        .fetch_one(&pool)
        .await
        .expect("product");
    // Finance proposes the class; a second person (the director) approves it.
    let (status, proposed) = d
        .post(
            &d.finance,
            "/api/v1/finance/vat-classes",
            json!({"proposals": [{"product_id": product, "vat_class": "exempt",
                   "hs_code": "3004.90", "reason": "HS 3004.90, VAT Act First Schedule",
                   "valid_from": "2026-01-01"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{proposed}");
    let class = &proposed[0];
    assert_eq!(class["hs_code"], "300490");
    let (status, approved) = d
        .post(
            &d.director,
            &format!("/api/v1/finance/vat-classes/{}/decision", id(class)),
            json!({"action": "approve", "expected_version": class["version"]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");

    let order = d.issued_order(main, &[("box", 100, Some("1000.00"))]).await;
    let receipt = d
        .draft(
            &order,
            d.main_store,
            "SYN-EX-1",
            &[(1, 100, 0, "SYN-EX-1", None)],
            json!([{"kind": "freight", "amount": "5000.00", "vat_amount": "800.00",
                    "description": "Transport"}]),
        )
        .await;
    assert_eq!(receipt["landed_costs"][0]["vat_amount"], "800.00");
    let posted = d.posted(&receipt).await;
    let line = &posted["lines"][0]["cost"];
    assert_eq!(
        (
            &line["goods_value"],
            &line["charges"],
            &line["unrecoverable_vat"],
            &line["landed_value"]
        ),
        (
            &json!("100000.00"),
            &json!("5000.00"),
            &json!("800.00"),
            &json!("105800.00")
        ),
        "{posted}"
    );
    assert_eq!(d.cost().await["stock_value"], "105800.00");
}
