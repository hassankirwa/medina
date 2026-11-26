//! Goods receipts over HTTP (increment 7.3, ADR 0013): what arrived against an issued purchase
//! order, posted into quarantine through the stock ledger, moving the order's received
//! quantities and status in the same transaction.
//!
//! Suppliers, lots and documents here are made up ("Synthetic Supplies", "SYN-LOT-…").

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const ORDERS: &str = "/api/v1/purchase-orders";
const RECEIPTS: &str = "/api/v1/goods-receipts";
/// A past date, so never after today at the site.
const RECEIVED_ON: &str = "2026-11-20";

struct Dock {
    w: World,
    /// procurement_officer: drafts, submits and issues orders; reads receipts.
    buyer: TestUser,
    /// director: approves orders.
    director: TestUser,
    /// receiving_clerk at MAIN: records and posts receipts.
    clerk: TestUser,
    /// receiving_clerk at BR-A only.
    clerk_a: TestUser,
    /// quality_officer at MAIN: reads stock with batch detail.
    quality: TestUser,
    /// sales_clerk at MAIN: no procurement access.
    seller: TestUser,
    /// The two catalogue stewards, to change a unit.
    stewards: [TestUser; 2],
    /// MAIN.STORE, where goods are received.
    store: Uuid,
    sku: Uuid,
    supplier: Value,
}

impl Dock {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let main = [w.main.id];
        let buyer = w
            .user("buyer@example.test", &["procurement_officer"], &main)
            .await;
        let cat = Catalogue::new(&w).await;
        let (sku, _) = cat.boxed_sku("Synthamox").await;
        let stewards = [cat.maker, cat.checker];
        let store = location(&w, w.main.id.as_uuid(), "MAIN.STORE", "store", true).await;
        let mut d = Self {
            director: w.user("director@example.test", &["director"], &main).await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &main)
                .await,
            clerk_a: w
                .user("clerka@example.test", &["receiving_clerk"], &[w.br_a.id])
                .await,
            quality: w
                .user("quality@example.test", &["quality_officer"], &main)
                .await,
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
            buyer,
            stewards,
            store,
            sku,
            supplier: Value::Null,
            w,
        };
        d.supplier = d.make_supplier().await;
        d
    }

    async fn make_supplier(&self) -> Value {
        let (status, supplier) = self
            .post(
                &self.buyer,
                "/api/v1/suppliers",
                json!({"code": "SYN-SUP-01", "name": "Synthetic Supplies", "synthetic": true}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{supplier}");
        let (status, item) = self
            .post(
                &self.buyer,
                &format!("/api/v1/suppliers/{}/items", id(&supplier)),
                json!({"sku_id": self.sku, "unit_code": "box"}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{item}");
        supplier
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

    async fn order_step(&self, user: &TestUser, order: &Value, step: &str, body: Value) {
        let (status, after) = self
            .post(user, &format!("{ORDERS}/{}/{step}", id(order)), body)
            .await;
        assert_eq!(status, StatusCode::OK, "{step}: {after}");
    }

    /// An order for `boxes` boxes, approved and issued, to MAIN.
    async fn issued_order(&self, boxes: i64) -> Value {
        let (status, order) = self
            .post(
                &self.buyer,
                ORDERS,
                json!({"supplier_id": id(&self.supplier), "branch_id": self.w.main.id.as_uuid(),
                       "lines": [{"sku_id": self.sku, "unit_code": "box", "quantity": boxes,
                                  "unit_price": "1250.00"}]}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{order}");
        self.order_step(&self.buyer, &order, "submit", json!({}))
            .await;
        self.order_step(&self.director, &order, "approve", json!({}))
            .await;
        self.order_step(&self.buyer, &order, "issue", json!({"method": "phone"}))
            .await;
        order
    }

    async fn order(&self, order: &Value) -> Value {
        let (status, body) = self
            .get(&self.buyer, &format!("{ORDERS}/{}", id(order)))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    /// A draft receipt by the MAIN clerk, expecting success.
    async fn draft(&self, body: Value) -> Value {
        let (status, receipt) = self.post(&self.clerk, RECEIPTS, body).await;
        assert_eq!(status, StatusCode::CREATED, "{receipt}");
        receipt
    }

    async fn post_receipt(&self, user: &TestUser, receipt: &Value) -> (StatusCode, Value) {
        self.post(user, &post_path(receipt), json!({})).await
    }

    /// MAIN's stock of the SKU, as `(bucket, lot, base quantity, usable)`.
    async fn stock(&self) -> Vec<(String, String, i64, bool)> {
        let (status, page) = self
            .get(
                &self.quality,
                &format!(
                    "/api/v1/branches/{}/stock/balances?sku_id={}",
                    self.w.main.id.as_uuid(),
                    self.sku
                ),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let mut rows: Vec<_> = page["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|b| {
                (
                    b["bucket"].as_str().unwrap_or_default().to_owned(),
                    b["batch"]["lot_number"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    b["quantity"].as_i64().unwrap_or_default(),
                    b["usable"].as_bool().unwrap_or(true),
                )
            })
            .collect();
        rows.sort();
        rows
    }
}

/// A receipt body for `order`: one line per `(order_line_no, quantity, bonus, lot)`.
fn receipt(order: &Value, store: Uuid, document: &str, lines: &[(i64, i64, i64, &str)]) -> Value {
    json!({
        "purchase_order_id": id(order), "location_id": store,
        "supplier_document": document, "received_on": RECEIVED_ON,
        "lines": lines.iter().map(|(n, q, b, lot)| json!({
            "order_line_no": n, "quantity": q, "bonus_quantity": b,
            "lot_number": lot, "expiry": "2028-06",
        })).collect::<Vec<_>>(),
    })
}

async fn location(w: &World, branch: Uuid, code: &str, kind: &str, active: bool) -> Uuid {
    let location = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type, active)
         VALUES ($1, $2, $3, $4, $4, $5::location_type, $6)",
    )
    .bind(location)
    .bind(w.org.id.as_uuid())
    .bind(branch)
    .bind(code)
    .bind(kind)
    .bind(active)
    .execute(&w.pool)
    .await
    .expect("location");
    location
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn path(receipt: &Value) -> String {
    format!("{RECEIPTS}/{}", id(receipt))
}

fn post_path(receipt: &Value) -> String {
    format!("{}/post", path(receipt))
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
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

fn received(order: &Value) -> (&Value, &Value, &Value, &Value) {
    let line = &order["lines"][0];
    (
        &order["status"],
        &line["received_quantity"],
        &line["bonus_quantity"],
        &line["outstanding_quantity"],
    )
}

#[sqlx::test(migrations = "../../migrations")]
async fn receipts_post_into_quarantine_and_move_the_order(pool: PgPool) {
    let d = Dock::new(pool.clone()).await;
    let order = d.issued_order(10).await;

    // A first delivery: 4 boxes ordered and 1 free, from two lots.
    let body = receipt(
        &order,
        d.store,
        " syn-inv-0042 ",
        &[(1, 3, 1, "SYN-LOT-A"), (1, 1, 0, "SYN-LOT-B")],
    );
    let (status, first) = d.post_key(&d.clerk, RECEIPTS, "gr-1", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    assert_eq!(
        (
            &first["number"],
            &first["status"],
            &first["supplier_document"],
            &first["received_on"],
            &first["branch_id"],
            &first["posting_id"],
            &first["version"],
        ),
        (
            &json!(1),
            &json!("draft"),
            &json!("syn-inv-0042"),
            &json!(RECEIVED_ON),
            &json!(d.w.main.id.as_uuid()),
            &Value::Null,
            &json!(1),
        )
    );
    let line = &first["lines"][0];
    assert_eq!(
        (
            &line["line_no"],
            &line["order_line_no"],
            &line["sku_id"],
            &line["unit_code"],
            &line["quantity"],
            &line["bonus_quantity"],
            &line["lot_number"],
            &line["expires_on"],
            &line["expiry_precision"],
            &line["batch_id"],
        ),
        (
            &json!(1),
            &json!(1),
            &json!(d.sku),
            &json!("box"),
            &json!(3),
            &json!(1),
            &json!("SYN-LOT-A"),
            &json!("2028-06-01"),
            &json!("month"),
            &Value::Null,
        )
    );
    // Retrying the create returns the same draft.
    let (status, again) = d.post_key(&d.clerk, RECEIPTS, "gr-1", body).await;
    assert_eq!((status, id(&again)), (StatusCode::CREATED, id(&first)));
    // A draft moves nothing.
    assert_eq!(
        received(&d.order(&order).await),
        (&json!("issued"), &json!(0), &json!(0), &json!(10))
    );
    assert!(d.stock().await.is_empty());

    // The same document again against the order is refused, however it is typed.
    let (status, dup) = d
        .post(
            &d.clerk,
            RECEIPTS,
            receipt(&order, d.store, "SYN-INV-0042", &[(1, 1, 0, "SYN-LOT-C")]),
        )
        .await;
    assert_eq!(
        (status, code(&dup)),
        (StatusCode::CONFLICT, "DUPLICATE_DOCUMENT")
    );

    // Posting puts everything, bonus included, into quarantine.
    let (status, posted) = d
        .post_key(&d.clerk, &post_path(&first), "gr-1-post", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert_eq!(
        (
            &posted["status"],
            posted["posting_id"].is_string(),
            posted["posted_by"].is_string(),
            posted["posted_at"].is_string(),
            &posted["version"],
            posted["lines"][0]["batch_id"].is_string(),
            posted["lines"][1]["batch_id"].is_string(),
        ),
        (&json!("posted"), true, true, true, &json!(2), true, true)
    );
    assert_eq!(
        d.stock().await,
        [
            ("quarantine".to_owned(), "SYN-LOT-A".to_owned(), 400, false),
            ("quarantine".to_owned(), "SYN-LOT-B".to_owned(), 100, false),
        ]
    );
    assert_eq!(
        received(&d.order(&order).await),
        (
            &json!("partially_received"),
            &json!(4),
            &json!(1),
            &json!(6)
        )
    );
    // The ledger posting is a receipt from this goods receipt.
    let (source_kind, source_id, kind): (String, Uuid, String) = sqlx::query_as(
        "SELECT source_type, source_id, kind::text FROM inventory_postings WHERE id = $1",
    )
    .bind(Uuid::parse_str(posted["posting_id"].as_str().expect("posting")).expect("uuid"))
    .fetch_one(&pool)
    .await
    .expect("posting");
    assert_eq!(
        (source_kind.as_str(), source_id.to_string(), kind.as_str()),
        ("goods_receipt", id(&first).to_owned(), "receipt")
    );

    // A retry with the same key replays; a new key finds it posted.
    let (status, replay) = d
        .post_key(&d.clerk, &post_path(&first), "gr-1-post", json!({}))
        .await;
    assert_eq!(
        (status, &replay["posting_id"]),
        (StatusCode::OK, &posted["posting_id"])
    );
    let (status, twice) = d.post_receipt(&d.clerk, &first).await;
    assert_eq!(
        (status, code(&twice)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    // A posted receipt is not edited.
    let (status, edit) = d
        .patch(
            &d.clerk,
            &path(&first),
            json!({"expected_version": 2, "notes": "late"}),
        )
        .await;
    assert_eq!(
        (status, code(&edit)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    // Stock is the same after the retries.
    assert_eq!(d.stock().await.len(), 2);

    // The rest arrives: a draft is edited, then posted, and the order is received.
    let second = d
        .draft(receipt(
            &order,
            d.store,
            "SYN-INV-0043",
            &[(1, 2, 0, "SYN-LOT-A")],
        ))
        .await;
    let (status, stale) = d
        .patch(
            &d.clerk,
            &path(&second),
            json!({"expected_version": 9, "notes": "x"}),
        )
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );
    // Edits are checked as a new receipt is: 6 boxes are outstanding, not 7.
    let (status, over) = d
        .patch(
            &d.clerk,
            &path(&second),
            json!({"expected_version": 1,
                   "lines": [{"order_line_no": 1, "quantity": 7, "lot_number": "SYN-LOT-A",
                              "expiry": "2028-06"}]}),
        )
        .await;
    assert_eq!(
        (status, code(&over)),
        (StatusCode::CONFLICT, "OVER_RECEIPT")
    );
    let transit = location(&d.w, d.w.main.id.as_uuid(), "MAIN.TRANSIT", "transit", true).await;
    let (status, moved) = d
        .patch(
            &d.clerk,
            &path(&second),
            json!({"expected_version": 1, "location_id": transit}),
        )
        .await;
    assert_eq!(
        (status, fields(&moved)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["location_id".to_owned()]
        )
    );
    let (status, future) = d
        .patch(
            &d.clerk,
            &path(&second),
            json!({"expected_version": 1, "received_on": "2099-01-01"}),
        )
        .await;
    assert_eq!(
        (status, fields(&future)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["received_on".to_owned()]
        )
    );
    let (status, dup) = d
        .patch(
            &d.clerk,
            &path(&second),
            json!({"expected_version": 1, "supplier_document": "SYN-INV-0042"}),
        )
        .await;
    assert_eq!(
        (status, code(&dup)),
        (StatusCode::CONFLICT, "DUPLICATE_DOCUMENT")
    );
    let (status, edited) = d
        .patch(
            &d.clerk,
            &path(&second),
            json!({"expected_version": 1, "notes": " Two cartons dented ",
                   "lines": [{"order_line_no": 1, "quantity": 6, "lot_number": "SYN-LOT-A",
                              "expiry": "2028-06"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(
        (
            &edited["notes"],
            &edited["lines"][0]["quantity"],
            &edited["version"]
        ),
        (&json!("Two cartons dented"), &json!(6), &json!(2))
    );
    let (status, cleared) = d
        .patch(
            &d.clerk,
            &path(&second),
            json!({"expected_version": 2, "notes": null}),
        )
        .await;
    assert_eq!(
        (status, &cleared["notes"]),
        (StatusCode::OK, &Value::Null),
        "{cleared}"
    );
    let (status, _) = d.post_receipt(&d.clerk, &second).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        received(&d.order(&order).await),
        (&json!("received"), &json!(10), &json!(1), &json!(0))
    );
    assert_eq!(
        d.stock().await,
        [
            ("quarantine".to_owned(), "SYN-LOT-A".to_owned(), 1000, false),
            ("quarantine".to_owned(), "SYN-LOT-B".to_owned(), 100, false),
        ]
    );
    // A received order takes nothing more.
    let (status, more) = d
        .post(
            &d.clerk,
            RECEIPTS,
            receipt(&order, d.store, "SYN-INV-0044", &[(1, 0, 1, "SYN-LOT-A")]),
        )
        .await;
    assert_eq!(
        (status, code(&more)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );

    // Reads and filters.
    let (status, read) = d.get(&d.buyer, &path(&first)).await;
    assert_eq!(
        (status, &read["status"]),
        (StatusCode::OK, &json!("posted"))
    );
    let (_, all) = d.get(&d.clerk, RECEIPTS).await;
    let numbers: Vec<_> = all["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|r| r["number"].clone())
        .collect();
    assert_eq!(numbers, [json!(2), json!(1)]);
    let (_, page) = d.get(&d.clerk, &format!("{RECEIPTS}?limit=1")).await;
    let (_, rest) = d
        .get(
            &d.clerk,
            &format!(
                "{RECEIPTS}?limit=1&after={}",
                page["next_cursor"].as_str().expect("cursor")
            ),
        )
        .await;
    assert_eq!(
        (&page["items"][0]["number"], &rest["items"][0]["number"]),
        (&json!(2), &json!(1))
    );
    let (_, by_order) = d
        .get(
            &d.clerk,
            &format!("{RECEIPTS}?purchase_order_id={}", id(&order)),
        )
        .await;
    assert_eq!(by_order["items"].as_array().map(Vec::len), Some(2));
    let (_, drafts) = d.get(&d.clerk, &format!("{RECEIPTS}?status=draft")).await;
    assert_eq!(drafts["items"].as_array().map(Vec::len), Some(0));
    let (_, at_a) = d
        .get(
            &d.clerk,
            &format!("{RECEIPTS}?branch_id={}", d.w.br_a.id.as_uuid()),
        )
        .await;
    assert_eq!(at_a["items"].as_array().map(Vec::len), Some(0));

    // One audit event per change, in the same transactions.
    let actions: Vec<(String,)> = sqlx::query_as(
        "SELECT action FROM audit_events
         WHERE object_id IN ($1, $2, $3) ORDER BY occurred_at, id",
    )
    .bind(Uuid::parse_str(id(&first)).expect("uuid"))
    .bind(Uuid::parse_str(id(&second)).expect("uuid"))
    .bind(Uuid::parse_str(id(&order)).expect("uuid"))
    .fetch_all(&pool)
    .await
    .expect("audit");
    let actions: Vec<&str> = actions
        .iter()
        .map(|(a,)| a.strip_prefix("procurement.").unwrap_or(a))
        .filter(|a| !a.starts_with("purchase_order.") || a.ends_with("received"))
        .collect();
    assert_eq!(
        actions,
        [
            "goods_receipt.created",
            "goods_receipt.posted",
            "purchase_order.received",
            "goods_receipt.created",
            "goods_receipt.updated",
            "goods_receipt.updated",
            "goods_receipt.posted",
            "purchase_order.received",
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn receipts_are_checked_against_the_order(pool: PgPool) {
    let d = Dock::new(pool.clone()).await;
    let order = d.issued_order(5).await;
    let main = d.w.main.id.as_uuid();
    let transit = location(&d.w, main, "MAIN.TRANSIT", "transit", true).await;
    let old = location(&d.w, main, "MAIN.OLD", "store", false).await;
    let elsewhere = location(&d.w, d.w.br_a.id.as_uuid(), "BRA.STORE", "store", true).await;

    // Input is checked field by field before anything is looked up.
    let (status, bad) = d
        .post(
            &d.clerk,
            RECEIPTS,
            json!({"purchase_order_id": id(&order), "location_id": d.store,
                   "supplier_document": " ", "received_on": "20-11-2026",
                   "lines": [{"order_line_no": 1, "quantity": 0, "lot_number": "",
                              "expiry": "06/2028"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    assert_eq!(
        fields(&bad),
        [
            "supplier_document",
            "received_on",
            "lines[0].quantity",
            "lines[0].lot_number",
            "lines[0].expiry"
        ]
    );

    // Where the goods go: a live, non-transit location of the order's site.
    for (location, why) in [
        (transit, "transit"),
        (old, "inactive"),
        (elsewhere, "receiving site"),
        (Uuid::now_v7(), "no such location"),
    ] {
        let (status, body) = d
            .post(
                &d.clerk,
                RECEIPTS,
                receipt(&order, location, "SYN-INV-1", &[(1, 1, 0, "SYN-LOT-A")]),
            )
            .await;
        assert_eq!(
            (status, fields(&body)),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                vec!["location_id".to_owned()]
            ),
            "{why}: {body}"
        );
        assert!(body.to_string().contains(why), "{why}: {body}");
    }
    // Not after today at the site.
    let mut future = receipt(&order, d.store, "SYN-INV-1", &[(1, 1, 0, "SYN-LOT-A")]);
    future["received_on"] = json!("2099-01-01");
    let (status, body) = d.post(&d.clerk, RECEIPTS, future).await;
    assert_eq!(
        (status, fields(&body)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["received_on".to_owned()]
        )
    );
    // An order line that is not there.
    let (status, body) = d
        .post(
            &d.clerk,
            RECEIPTS,
            receipt(&order, d.store, "SYN-INV-1", &[(2, 1, 0, "SYN-LOT-A")]),
        )
        .await;
    assert_eq!(
        (status, fields(&body)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["lines[0].order_line_no".to_owned()]
        )
    );
    // Never more than ordered, counting every line of the receipt; bonus is apart.
    let (status, body) = d
        .post(
            &d.clerk,
            RECEIPTS,
            receipt(
                &order,
                d.store,
                "SYN-INV-1",
                &[(1, 3, 0, "SYN-LOT-A"), (1, 3, 0, "SYN-LOT-B")],
            ),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "OVER_RECEIPT")
    );
    let full = d
        .draft(receipt(
            &order,
            d.store,
            "SYN-INV-1",
            &[(1, 5, 2, "SYN-LOT-A")],
        ))
        .await;
    // One line per order line and lot.
    let (status, body) = d
        .post(
            &d.clerk,
            RECEIPTS,
            receipt(
                &order,
                d.store,
                "SYN-INV-2",
                &[(1, 1, 0, "SYN-LOT-A"), (1, 1, 0, "syn-lot-a")],
            ),
        )
        .await;
    assert_eq!(
        (status, fields(&body)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["lines[1].lot_number".to_owned()]
        )
    );

    // Only an issued order takes receipts; an unknown order is not found.
    let (status, draft_order) = d
        .post(
            &d.buyer,
            ORDERS,
            json!({"supplier_id": id(&d.supplier), "branch_id": main,
                   "lines": [{"sku_id": d.sku, "unit_code": "box", "quantity": 1}]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = d
        .post(
            &d.clerk,
            RECEIPTS,
            receipt(
                &draft_order,
                d.store,
                "SYN-INV-3",
                &[(1, 1, 0, "SYN-LOT-A")],
            ),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    let (status, _) = d
        .post(
            &d.clerk,
            RECEIPTS,
            receipt(
                &json!({"id": Uuid::now_v7()}),
                d.store,
                "SYN-INV-3",
                &[(1, 1, 0, "SYN-LOT-A")],
            ),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Posting re-checks everything: a partial receipt, a close, then the full draft fails.
    let part = d
        .draft(receipt(
            &order,
            d.store,
            "SYN-INV-4",
            &[(1, 2, 0, "SYN-LOT-B")],
        ))
        .await;
    let (status, _) = d.post_receipt(&d.clerk, &part).await;
    assert_eq!(status, StatusCode::OK);
    // The full draft is now too much.
    let (status, body) = d.post_receipt(&d.clerk, &full).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "OVER_RECEIPT")
    );
    // The location was retired after the draft was recorded.
    let three = d
        .draft(receipt(
            &order,
            d.store,
            "SYN-INV-5",
            &[(1, 3, 0, "SYN-LOT-C")],
        ))
        .await;
    sqlx::query("UPDATE locations SET active = false WHERE id = $1")
        .bind(d.store)
        .execute(&pool)
        .await
        .expect("retire");
    let (status, body) = d.post_receipt(&d.clerk, &three).await;
    assert_eq!(
        (status, fields(&body)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["location_id".to_owned()]
        )
    );
    sqlx::query("UPDATE locations SET active = true WHERE id = $1")
        .bind(d.store)
        .execute(&pool)
        .await
        .expect("reopen");
    // Closed short: nothing more is received.
    d.order_step(
        &d.buyer,
        &order,
        "close",
        json!({"reason": "Supplier out of stock"}),
    )
    .await;
    let (status, body) = d.post_receipt(&d.clerk, &three).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    assert_eq!(
        received(&d.order(&order).await),
        (&json!("closed"), &json!(2), &json!(0), &json!(3))
    );
    // Nothing failed left a trace in stock.
    assert_eq!(
        d.stock().await,
        [("quarantine".to_owned(), "SYN-LOT-B".to_owned(), 200, false)]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn receiving_is_for_the_sites_clerks(pool: PgPool) {
    let d = Dock::new(pool.clone()).await;
    let order = d.issued_order(5).await;
    let body = receipt(&order, d.store, "SYN-INV-1", &[(1, 1, 0, "SYN-LOT-A")]);

    // Reading orders is not enough to receive; nor is being a clerk at another site.
    for user in [&d.buyer, &d.clerk_a, &d.seller] {
        let (status, _) = d.post(user, RECEIPTS, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}", user.email);
    }
    let draft = d.draft(body).await;
    for user in [&d.buyer, &d.clerk_a] {
        let (status, _) = d.post_receipt(user, &draft).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}", user.email);
        let (status, _) = d
            .patch(
                user,
                &path(&draft),
                json!({"expected_version": 1, "notes": "x"}),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}", user.email);
    }
    // Reading needs procurement.po.read.
    let (status, _) = d.get(&d.seller, &path(&draft)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = d.get(&d.seller, RECEIPTS).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = d.get(&d.clerk_a, &path(&draft)).await;
    assert_eq!(status, StatusCode::OK);

    // Another organization sees nothing.
    let outsider =
        d.w.user_in(
            &d.w.other_org,
            "clerk@other.example.test",
            &["receiving_clerk"],
            &[d.w.other_branch.id],
        )
        .await;
    let (status, _) = d.get(&outsider, &path(&draft)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = d.post_receipt(&outsider, &draft).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = d
        .patch(
            &outsider,
            &path(&draft),
            json!({"expected_version": 1, "notes": "x"}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = d
        .post(
            &outsider,
            RECEIPTS,
            receipt(&order, d.store, "SYN-INV-2", &[(1, 1, 0, "SYN-LOT-A")]),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, list) = d.get(&outsider, RECEIPTS).await;
    assert_eq!(
        (status, list["items"].as_array().map(Vec::len)),
        (StatusCode::OK, Some(0))
    );

    // Still a draft, nothing in stock.
    let (_, read) = d.get(&d.clerk, &path(&draft)).await;
    assert_eq!(
        (&read["status"], &read["version"]),
        (&json!("draft"), &json!(1))
    );
    assert!(d.stock().await.is_empty());
}

/// Posts each receipt at once, each from its own task, with a fresh key.
async fn post_together(d: &Dock, receipts: &[&Value]) -> Vec<(StatusCode, Value)> {
    let handles: Vec<_> = receipts
        .iter()
        .map(|r| {
            let (app, token, path) = (d.w.app.clone(), d.clerk.token.clone(), post_path(r));
            tokio::spawn(async move {
                Call::post(path)
                    .token(&token)
                    .idempotency(&Uuid::new_v4().to_string())
                    .json(json!({}))
                    .send(&app)
                    .await
            })
        })
        .collect();
    let mut results = Vec::new();
    for h in handles {
        results.push(h.await.expect("task"));
    }
    results
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_one_receipt_takes_the_last_units(pool: PgPool) {
    let d = Dock::new(pool.clone()).await;
    let order = d.issued_order(4).await;
    let mut drafts = Vec::new();
    for n in 0..8 {
        drafts.push(
            d.draft(receipt(
                &order,
                d.store,
                &format!("SYN-INV-{n}"),
                &[(1, 4, 0, "SYN-LOT-A")],
            ))
            .await,
        );
    }
    let results = post_together(&d, &drafts.iter().collect::<Vec<_>>()).await;
    let ok = results.iter().filter(|(s, _)| *s == StatusCode::OK).count();
    let refused = results
        .iter()
        .filter(|(s, b)| {
            *s == StatusCode::CONFLICT && matches!(code(b), "OVER_RECEIPT" | "INVALID_STATE")
        })
        .count();
    assert_eq!((ok, refused), (1, 7), "{results:?}");
    assert_eq!(
        received(&d.order(&order).await),
        (&json!("received"), &json!(4), &json!(0), &json!(0))
    );
    assert_eq!(
        d.stock().await,
        [("quarantine".to_owned(), "SYN-LOT-A".to_owned(), 400, false)]
    );

    // One receipt posted eight times at once posts once.
    let order = d.issued_order(4).await;
    let once = d
        .draft(receipt(
            &order,
            d.store,
            "SYN-INV-ONCE",
            &[(1, 1, 0, "SYN-LOT-B")],
        ))
        .await;
    let results = post_together(&d, &[&once; 8]).await;
    let ok = results.iter().filter(|(s, _)| *s == StatusCode::OK).count();
    let refused = results
        .iter()
        .filter(|(s, b)| *s == StatusCode::CONFLICT && code(b) == "INVALID_STATE")
        .count();
    assert_eq!((ok, refused), (1, 7), "{results:?}");
    assert_eq!(
        received(&d.order(&order).await),
        (
            &json!("partially_received"),
            &json!(1),
            &json!(0),
            &json!(3)
        )
    );
    assert_eq!(
        d.stock().await,
        [
            ("quarantine".to_owned(), "SYN-LOT-A".to_owned(), 400, false),
            ("quarantine".to_owned(), "SYN-LOT-B".to_owned(), 100, false),
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_unit_changed_since_ordering_is_not_received(pool: PgPool) {
    let d = Dock::new(pool.clone()).await;
    let order = d.issued_order(2).await;
    let draft = d
        .draft(receipt(
            &order,
            d.store,
            "SYN-INV-1",
            &[(1, 1, 0, "SYN-LOT-A")],
        ))
        .await;
    // The box becomes 50 capsules: a new approved version of the unit.
    let same = |u: &TestUser| TestUser {
        email: u.email.clone(),
        subject: u.subject.clone(),
        token: u.token.clone(),
    };
    let cat = Catalogue {
        w: &d.w,
        maker: same(&d.stewards[0]),
        checker: same(&d.stewards[1]),
    };
    cat.approved(
        "uoms",
        json!({"sku_id": d.sku, "unit_code": "box", "numerator": 50,
               "can_sell": false, "can_purchase": true}),
    )
    .await;
    let (status, body) = d.post_receipt(&d.clerk, &draft).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "UNIT_CHANGED"),
        "{body}"
    );
    assert!(d.stock().await.is_empty());
    assert_eq!(d.order(&order).await["status"], "issued");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_database_keeps_receipts_fixed(pool: PgPool) {
    let d = Dock::new(pool.clone()).await;
    let order = d.issued_order(5).await;
    let draft = d
        .draft(receipt(
            &order,
            d.store,
            "SYN-INV-1",
            &[(1, 1, 0, "SYN-LOT-A")],
        ))
        .await;
    let posted = d
        .draft(receipt(
            &order,
            d.store,
            "SYN-INV-2",
            &[(1, 2, 1, "SYN-LOT-B")],
        ))
        .await;
    let (status, _) = d.post_receipt(&d.clerk, &posted).await;
    assert_eq!(status, StatusCode::OK);
    let draft_id = Uuid::parse_str(id(&draft)).expect("uuid");
    let posted_id = Uuid::parse_str(id(&posted)).expect("uuid");

    let refused = [
        // Posted only with a posting; never deleted; the order is fixed.
        "UPDATE goods_receipts SET status = 'posted' WHERE id = $1",
        "DELETE FROM goods_receipts WHERE id = $1",
        "UPDATE goods_receipts SET purchase_order_id = gen_random_uuid() WHERE id = $1",
        // Something on every line, never negative.
        "UPDATE goods_receipt_lines SET quantity = 0, bonus_quantity = 0 WHERE goods_receipt_id = $1",
        "UPDATE goods_receipt_lines SET quantity = -1 WHERE goods_receipt_id = $1",
        // A line belongs to the receipt's own order.
        "UPDATE goods_receipt_lines SET order_line_no = 9 WHERE goods_receipt_id = $1",
    ];
    for sql in refused {
        let r = sqlx::query(sql).bind(draft_id).execute(&pool).await;
        assert!(r.is_err(), "{sql}");
    }
    let refused = [
        // A posted receipt and its lines never change.
        "UPDATE goods_receipts SET notes = 'changed' WHERE id = $1",
        "UPDATE goods_receipts SET status = 'draft' WHERE id = $1",
        "UPDATE goods_receipt_lines SET quantity = 1 WHERE goods_receipt_id = $1",
        "DELETE FROM goods_receipt_lines WHERE goods_receipt_id = $1",
        "INSERT INTO goods_receipt_lines (goods_receipt_id, line_no, organization_id,
             purchase_order_id, order_line_no, quantity, bonus_quantity, lot_number,
             expires_on, expiry_precision)
         SELECT goods_receipt_id, 2, organization_id, purchase_order_id, order_line_no, 1, 0,
             'SYN-LOT-Z', expires_on, expiry_precision
         FROM goods_receipt_lines WHERE goods_receipt_id = $1",
    ];
    for sql in refused {
        let r = sqlx::query(sql).bind(posted_id).execute(&pool).await;
        assert!(r.is_err(), "{sql}");
    }
    // A draft's lines are still editable in place.
    sqlx::query("UPDATE goods_receipt_lines SET quantity = 2 WHERE goods_receipt_id = $1")
        .bind(draft_id)
        .execute(&pool)
        .await
        .expect("draft line edits");
}
