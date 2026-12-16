//! Picking over HTTP (plan `sales-delivery`, phase 1; ADR 0015 and 0016): a pick list for
//! confirmed orders, a pick that consumes the order's reservation and moves the stock into the
//! site's DISPATCH staging, short picks that follow the line's "if short" and release exactly
//! what was held, swaps (another order's claim is protected; a later-expiring batch needs a
//! reason), an expired batch, and a pick racing a reservation.
//!
//! Fixtures are synthetic ("Synthpick"); prices and costs are test values.

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::{Principal, authenticate};
use medina_application::inventory::post_stock;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{LocationId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const ORDERS: &str = "/api/v1/sales-orders";
const LISTS: &str = "/api/v1/pick-lists";
const CHANGES: &str = "/api/v1/price-changes";
const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";

fn id(v: &Value) -> String {
    v["id"].as_str().expect("id").to_owned()
}

fn version(v: &Value) -> i64 {
    v["version"].as_i64().expect("version")
}

/// The pick list line for an order's line.
fn line<'a>(list: &'a Value, order: &Value, order_line_no: i64) -> &'a Value {
    list["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .find(|l| l["order_id"] == order["id"] && l["order_line_no"] == order_line_no)
        .expect("line")
}

struct Floor {
    w: World,
    /// Counted in tablets, sold by the box of 100 and the strip of 10.
    sku: Uuid,
    store: LocationId,
    customer: String,
    /// sales_clerk at MAIN: writes and confirms orders; does not pick.
    seller: TestUser,
    /// warehouse_operator at MAIN: picks (`inventory.pick`).
    picker: TestUser,
    finance: TestUser,
    director: TestUser,
    clerk: Principal,
}

impl Floor {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let cat = Catalogue::new(&w).await;
        let mf = cat
            .approved("manufacturers", json!({"name": "Synthpick Maker Ltd"}))
            .await;
        let product = cat
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthpick"}),
            )
            .await;
        let sku = cat
            .approved(
                "skus",
                json!({"product_id": product["id"], "base_unit": "tablet", "presentation": "box"}),
            )
            .await;
        for (unit, n) in [("box", 100), ("strip", 10)] {
            cat.approved(
                "uoms",
                json!({"sku_id": sku["id"], "unit_code": unit, "numerator": n,
                       "can_sell": true, "can_purchase": unit == "box"}),
            )
            .await;
        }
        let main = [w.main.id];
        let head = w
            .user("head@example.test", &["branch_manager"], &main)
            .await;
        let (s, customer) = Call::post("/api/v1/customers")
            .token(&head.token)
            .idempotency("customer-example")
            .json(json!({
                "name": "Example Pharmacy", "customer_type": "pharmacy",
                "home_branch_id": w.main.id, "price_level": "wholesale",
                "payment_terms": "days30",
                "addresses": [{"label": "Shop", "address": "1 Example Road", "town": "Mombasa",
                               "is_default": true}],
            }))
            .send(&w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{customer}");
        let store_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
             VALUES ($1, $2, $3, 'MAIN.PL-STORE', 'MAIN.PL-STORE', 'store')",
        )
        .bind(store_id)
        .bind(w.org.id.as_uuid())
        .bind(w.main.id.as_uuid())
        .execute(&pool)
        .await
        .expect("location");
        let clerk_user = w
            .user("clerk@example.test", &["receiving_clerk"], &main)
            .await;
        let clerk = authenticate(&verifier(), &w.directory, &clerk_user.token, Some(w.org.id))
            .await
            .expect("principal");
        let floor = Self {
            sku: id(&sku).parse().expect("uuid"),
            store: LocationId::from_uuid(store_id),
            customer: id(&customer),
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
            picker: w
                .user("picker@example.test", &["warehouse_operator"], &main)
                .await,
            finance: w
                .user("fin@example.test", &["finance_officer"], &main)
                .await,
            director: w
                .user(
                    "dir@example.test",
                    &["director"],
                    &[w.main.id, w.br_a.id, w.br_b.id],
                )
                .await,
            clerk,
            w,
        };
        floor.prices().await;
        floor
    }

    async fn post(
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

    async fn get(&self, user: &TestUser, path: &str) -> Value {
        let (s, body) = Call::get(path).token(&user.token).send(&self.w.app).await;
        assert_eq!(s, StatusCode::OK, "{path}: {body}");
        body
    }

    /// Pricing settings, a cost, and the organization list at 320.00 a box, 34.00 a strip.
    async fn prices(&self) {
        let (s, p) = self
            .post(
                &self.finance,
                PROPOSALS,
                "settings",
                json!({"value": {"markup_basis": "markup", "min_markup_main_to_branch": "2",
                                 "min_markup_branch_selling": "10", "margin_flag_below": "15",
                                 "rounding": "half_up_whole_shilling"},
                       "comment": "BD-04"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        for (who, step) in [(&self.finance, "submit"), (&self.director, "approve")] {
            let (s, body) = self
                .post(
                    who,
                    &format!("{PROPOSALS}/{}/{step}", id(&p)),
                    &format!("settings-{step}"),
                    json!({}),
                )
                .await;
            assert_eq!(s, StatusCode::OK, "{body}");
        }
        sqlx::query(
            "INSERT INTO sku_costs (organization_id, sku_id, average_cost, version)
             VALUES ($1, $2, 2.48, 1)",
        )
        .bind(self.w.org.id.as_uuid())
        .bind(self.sku)
        .execute(&self.w.pool)
        .await
        .expect("cost");
        let today: String = sqlx::query_scalar(
            "SELECT max((now() AT TIME ZONE timezone)::date)::text FROM branches
             WHERE organization_id = $1 AND active",
        )
        .bind(self.w.org.id.as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("date");
        let (s, mut change) = self
            .post(
                &self.finance,
                CHANGES,
                "org-list",
                json!({"sku_id": self.sku, "effective_from": today, "reason": "List price",
                       "lines": [{"level": "wholesale", "unit_code": "box", "price": "320"},
                                 {"level": "wholesale", "unit_code": "strip", "price": "34"}]}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{change}");
        for (who, step) in [(&self.finance, "submit"), (&self.director, "approve")] {
            let (s, body) = self
                .post(
                    who,
                    &format!("{CHANGES}/{}/{step}", id(&change)),
                    &format!("org-{step}"),
                    json!({"expected_version": version(&change)}),
                )
                .await;
            assert_eq!(s, StatusCode::OK, "{body}");
            change = body;
        }
    }

    /// Receives `boxes` boxes of `lot` at the MAIN store, available.
    async fn receive(&self, lot: &str, expiry: &str, boxes: i64) {
        let posting = NewPosting {
            site: self.w.main.id,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            lines: vec![PostingLine {
                location_id: self.store,
                sku_id: SkuId::from_uuid(self.sku),
                batch: BatchRef::Lot {
                    lot_number: LotNumber::parse(lot).expect("lot"),
                    expiry: Expiry::parse(expiry).expect("expiry"),
                    manufactured_on: None,
                },
                bucket: StockBucket::Available,
                quantity: boxes,
                unit: UnitCode::parse("unit", "box").expect("unit"),
            }],
        };
        let meta = CommandMeta {
            organization_id: self.w.org.id,
            actor: Actor::User {
                user_id: self.clerk.user_id,
                session_id: None,
            },
            request_id: None,
            idempotency: None,
        };
        post_stock(&self.w.directory, &self.clerk, &meta, &posting)
            .await
            .expect("receipt");
    }

    /// A confirmed order (seller), all reserved or not as stock allows.
    async fn order(&self, key: &str, lines: Value) -> Value {
        let (s, o) = self
            .post(
                &self.seller,
                ORDERS,
                key,
                json!({"customer_id": self.customer, "site_id": self.w.main.id,
                       "channel": "phone", "source_reference": "0700 000 000",
                       "fulfilment": "delivery", "lines": lines}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{o}");
        let (s, confirmed) = self
            .post(
                &self.seller,
                &format!("{ORDERS}/{}/confirm", id(&o)),
                &format!("{key}-confirm"),
                json!({"expected_version": version(&o)}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{confirmed}");
        confirmed
    }

    async fn order_now(&self, order: &Value) -> Value {
        self.get(&self.seller, &format!("{ORDERS}/{}", id(order)))
            .await
    }

    async fn pick_list(&self, key: &str, orders: &[&Value]) -> (StatusCode, Value) {
        let ids: Vec<&Value> = orders.iter().map(|o| &o["id"]).collect();
        self.post(
            &self.picker,
            LISTS,
            key,
            json!({"site_id": self.w.main.id, "order_ids": ids}),
        )
        .await
    }

    async fn pick(
        &self,
        list: &Value,
        line_no: &Value,
        key: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        self.post(
            &self.picker,
            &format!("{LISTS}/{}/lines/{line_no}/pick", id(list)),
            key,
            body,
        )
        .await
    }

    /// Base units in claims of the SKU by status.
    async fn claims(&self, status: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(base_quantity - consumed_quantity), 0)::bigint
             FROM stock_reservations WHERE sku_id = $1 AND status::text = $2",
        )
        .bind(self.sku)
        .bind(status)
        .fetch_one(&self.w.pool)
        .await
        .expect("claims")
    }

    /// Base units of the SKU at locations of a type, by bucket.
    async fn at(&self, location_type: &str, bucket: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(s.quantity), 0)::bigint FROM stock_balances s
             JOIN locations l ON l.id = s.location_id
             WHERE s.sku_id = $1 AND l.location_type::text = $2 AND s.bucket::text = $3",
        )
        .bind(self.sku)
        .bind(location_type)
        .bind(bucket)
        .fetch_one(&self.w.pool)
        .await
        .expect("balance")
    }

    /// What a draft for `boxes` boxes would reserve now.
    async fn would_reserve(&self, key: &str, boxes: i64) -> i64 {
        let (s, o) = self
            .post(
                &self.seller,
                ORDERS,
                key,
                json!({"customer_id": self.customer, "site_id": self.w.main.id,
                       "channel": "phone", "source_reference": "0700 000 000",
                       "fulfilment": "delivery",
                       "lines": [{"sku_id": self.sku, "unit_code": "box", "quantity": boxes}]}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{o}");
        o["preview"]["lines"][0]["would_reserve"]
            .as_i64()
            .expect("would_reserve")
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_pick_moves_reserved_stock_into_staging_and_consumes_the_claim(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", "2031-06-30", 3).await;
    let o = f
        .order(
            "order-1",
            json!([{"sku_id": f.sku, "unit_code": "box", "quantity": 2}]),
        )
        .await;
    assert_eq!(f.claims("active").await, 200);

    // A clerk does not pick.
    let (s, body) = f
        .post(
            &f.seller,
            LISTS,
            "list-clerk",
            json!({"site_id": f.w.main.id, "order_ids": [o["id"]]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");

    let (s, list) = f.pick_list("list-1", &[&o]).await;
    assert_eq!(s, StatusCode::CREATED, "{list}");
    assert_eq!(list["reference"], "PL-00001");
    assert_eq!(list["status"], "open");
    let l = line(&list, &o, 1);
    assert_eq!(l["quantity"], 2);
    assert_eq!(l["status"], "pending");
    assert_eq!(l["order_reference"], o["reference"]);
    assert_eq!(l["suggested"][0]["lot_number"], "LOT-1");
    assert_eq!(l["suggested"][0]["base_quantity"], 200);
    // A retry with the same key gives the same list; the order is now being picked.
    let (s, again) = f.pick_list("list-1", &[&o]).await;
    assert_eq!(s, StatusCode::CREATED, "{again}");
    assert_eq!(again["id"], list["id"]);
    assert_eq!(f.order_now(&o).await["status"], "picking");
    // The line is on an open list: a second list does not take it.
    let (s, body) = f.pick_list("list-2", &[&o]).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    let take = json!([{"location_id": l["suggested"][0]["location_id"],
                       "batch_id": l["suggested"][0]["batch_id"], "quantity": 2}]);
    let (s, body) = f
        .pick(
            &list,
            &l["line_no"],
            "pick-stale",
            json!({"expected_version": version(&list) + 1, "picks": take}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "VERSION_CONFLICT");
    let (s, picked) = f
        .pick(
            &list,
            &l["line_no"],
            "pick-1",
            json!({"expected_version": version(&list), "picks": take}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{picked}");
    assert_eq!(picked["status"], "completed");
    let pl = line(&picked, &o, 1);
    assert_eq!(pl["status"], "picked");
    assert_eq!(pl["picked_quantity"], 2);
    assert_eq!(pl["picked"][0]["lot_number"], "LOT-1");
    assert_eq!(pl["picked"][0]["base_quantity"], 200);
    assert!(pl["picked_by_name"].is_string());

    // The claim is consumed; the stock sits in staging, not on the shelf.
    assert_eq!(f.claims("active").await, 0);
    assert_eq!(f.at("dispatch", "available").await, 200);
    assert_eq!(f.at("store", "available").await, 100);
    let now = f.order_now(&o).await;
    assert_eq!(now["status"], "picking");
    assert_eq!(now["lines"][0]["picked_quantity"], 2);
    assert_eq!(now["lines"][0]["reserved_quantity"], 0);
    let staging: String = sqlx::query_scalar(
        "SELECT code FROM locations WHERE branch_id = $1 AND location_type = 'dispatch'",
    )
    .bind(f.w.main.id.as_uuid())
    .fetch_one(&f.w.pool)
    .await
    .expect("staging");
    assert!(staging.ends_with(".DISPATCH"), "{staging}");

    // Staged stock is not available to sell or reserve.
    assert_eq!(f.would_reserve("draft-after", 3).await, 1);

    // A replay of the pick returns the same result and posts nothing new.
    let (s, replay) = f
        .pick(
            &list,
            &l["line_no"],
            "pick-1",
            json!({"expected_version": version(&list), "picks": take}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{replay}");
    let picks: i64 =
        sqlx::query_scalar("SELECT count(*) FROM inventory_postings WHERE kind = 'sales_pick'")
            .fetch_one(&f.w.pool)
            .await
            .expect("postings");
    assert_eq!(picks, 1);

    // Cancelling a picked order puts its staged stock back on the shelf it came from.
    let (s, body) = f
        .post(
            &f.seller,
            &format!("{ORDERS}/{}/cancel", id(&o)),
            "cancel",
            json!({"expected_version": version(&now), "reason": "Ordered elsewhere"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "cancelled");
    assert_eq!(body["lines"][0]["cancelled_quantity"], 2);
    assert_eq!(body["lines"][0]["picked_quantity"], 0);
    assert_eq!(f.at("dispatch", "available").await, 0);
    assert_eq!(f.at("store", "available").await, 300);

    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE object_id = $1 ORDER BY seq")
            .bind(Uuid::parse_str(&id(&list)).expect("uuid"))
            .fetch_all(&f.w.pool)
            .await
            .expect("audit");
    assert_eq!(
        actions,
        ["sales.pick_list.created", "sales.pick_list.line_picked"]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_short_pick_follows_the_line_and_releases_exactly(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", "2031-06-30", 5).await;
    let o = f
        .order(
            "order-1",
            json!([{"sku_id": f.sku, "unit_code": "box", "quantity": 3, "if_short": "backorder"},
                   {"sku_id": f.sku, "unit_code": "strip", "quantity": 4, "if_short": "cancel"}]),
        )
        .await;
    assert_eq!(f.claims("active").await, 340);
    let (s, list) = f.pick_list("list-1", &[&o]).await;
    assert_eq!(s, StatusCode::CREATED, "{list}");
    let boxes = line(&list, &o, 1);
    let take = json!([{"location_id": boxes["suggested"][0]["location_id"],
                       "batch_id": boxes["suggested"][0]["batch_id"], "quantity": 1}]);

    // Short without a reason is refused.
    let (s, body) = f
        .pick(
            &list,
            &boxes["line_no"],
            "short-no-reason",
            json!({"expected_version": version(&list), "picks": take}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (s, list) = f
        .pick(
            &list,
            &boxes["line_no"],
            "short-boxes",
            json!({"expected_version": version(&list), "picks": take,
                   "short_reason": "count_short", "short_note": "Two boxes missing"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let boxes = line(&list, &o, 1);
    assert_eq!(boxes["status"], "short");
    assert_eq!(
        (
            boxes["picked_quantity"].as_i64(),
            boxes["short_quantity"].as_i64()
        ),
        (Some(1), Some(2))
    );
    assert_eq!(boxes["short_reason"], "count_short");
    // The line's other 200 tablets went back; the strips are still held.
    assert_eq!(f.claims("active").await, 40);
    assert_eq!(f.at("store", "available").await, 400);

    // Nothing found for the strips: the line says cancel.
    let strips = line(&list, &o, 2);
    let (s, list) = f
        .post(
            &f.picker,
            &format!("{LISTS}/{}/lines/{}/short", id(&list), strips["line_no"]),
            "short-strips",
            json!({"expected_version": version(&list), "short_reason": "damaged"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list["status"], "completed");
    assert_eq!(f.claims("active").await, 0);
    assert_eq!(f.at("store", "available").await, 400);
    assert_eq!(f.at("dispatch", "available").await, 100);

    let now = f.order_now(&o).await;
    let (l1, l2) = (&now["lines"][0], &now["lines"][1]);
    assert_eq!(
        (
            l1["reserved_quantity"].as_i64(),
            l1["picked_quantity"].as_i64(),
            l1["backordered_quantity"].as_i64(),
            l1["cancelled_quantity"].as_i64()
        ),
        (Some(0), Some(1), Some(2), Some(0))
    );
    assert_eq!(
        (
            l2["reserved_quantity"].as_i64(),
            l2["picked_quantity"].as_i64(),
            l2["backordered_quantity"].as_i64(),
            l2["cancelled_quantity"].as_i64()
        ),
        (Some(0), Some(0), Some(0), Some(4))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_swap_never_takes_another_orders_claim_and_a_later_batch_needs_a_reason(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-A", "2031-01-31", 1).await;
    f.receive("LOT-B", "2032-01-31", 1).await;
    let a = f
        .order(
            "order-a",
            json!([{"sku_id": f.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let b = f
        .order(
            "order-b",
            json!([{"sku_id": f.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let (s, list) = f.pick_list("list-1", &[&a, &b]).await;
    assert_eq!(s, StatusCode::CREATED, "{list}");
    let la = line(&list, &a, 1);
    let lb = line(&list, &b, 1);
    assert_eq!(la["suggested"][0]["lot_number"], "LOT-A");
    assert_eq!(lb["suggested"][0]["lot_number"], "LOT-B");
    let b_batch = json!([{"location_id": lb["suggested"][0]["location_id"],
                          "batch_id": lb["suggested"][0]["batch_id"], "quantity": 1}]);

    // Order A picks order B's batch: a later batch needs a reason, and with one the ledger
    // still refuses to take B's claim.
    let (s, body) = f
        .pick(
            &list,
            &la["line_no"],
            "swap-no-reason",
            json!({"expected_version": version(&list), "picks": b_batch}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = f
        .pick(
            &list,
            &la["line_no"],
            "swap-claimed",
            json!({"expected_version": version(&list), "picks": b_batch,
                   "swap_reason": "Front box was dented"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "STOCK_RESERVED");
    assert_eq!(f.claims("active").await, 200, "nothing changed");

    // A free later batch may be swapped in, with a reason; A's own claim goes back.
    f.receive("LOT-C", "2033-01-31", 1).await;
    let lot_c: Uuid = sqlx::query_scalar("SELECT id FROM batches WHERE lot_number = 'LOT-C'")
        .fetch_one(&f.w.pool)
        .await
        .expect("batch");
    let c_batch = json!([{"location_id": f.store.as_uuid(), "batch_id": lot_c, "quantity": 1}]);
    let (s, list) = f
        .pick(
            &list,
            &la["line_no"],
            "swap-free",
            json!({"expected_version": version(&list), "picks": c_batch,
                   "swap_reason": "Front box was dented"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let la = line(&list, &a, 1);
    assert_eq!(la["swap_reason"], "Front box was dented");
    assert_eq!(la["picked"][0]["lot_number"], "LOT-C");
    assert_eq!(f.claims("active").await, 100, "B's claim only");
    assert_eq!(
        f.at("store", "available").await,
        200,
        "LOT-A and LOT-B on the shelf"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_expired_batch_is_not_picked(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-OLD", "2031-06-30", 1).await;
    let o = f
        .order(
            "order-1",
            json!([{"sku_id": f.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let (s, list) = f.pick_list("list-1", &[&o]).await;
    assert_eq!(s, StatusCode::CREATED, "{list}");
    // The batch expires while the order waits (batches are fixed: the test lifts the guard).
    let mut tx = f.w.pool.begin().await.expect("tx");
    for sql in [
        "ALTER TABLE batches DISABLE TRIGGER batches_fixed",
        "UPDATE batches SET expires_on = '2025-01-01' WHERE lot_number = 'LOT-OLD'",
        "ALTER TABLE batches ENABLE TRIGGER batches_fixed",
    ] {
        sqlx::query(sql).execute(&mut *tx).await.expect(sql);
    }
    tx.commit().await.expect("commit");
    let l = line(&list, &o, 1);
    let (s, body) = f
        .pick(
            &list,
            &l["line_no"],
            "pick-expired",
            json!({"expected_version": version(&list),
                   "picks": [{"location_id": l["suggested"][0]["location_id"],
                              "batch_id": l["suggested"][0]["batch_id"], "quantity": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "BATCH_EXPIRED");
    assert_eq!(f.claims("active").await, 100, "the claim is kept");
    assert_eq!(f.at("dispatch", "available").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_pick_racing_a_reservation_never_double_counts(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", "2031-06-30", 2).await;
    let a = f
        .order(
            "order-a",
            json!([{"sku_id": f.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let (s, list) = f.pick_list("list-1", &[&a]).await;
    assert_eq!(s, StatusCode::CREATED, "{list}");
    let l = line(&list, &a, 1);
    let (s, draft) = f
        .post(
            &f.seller,
            ORDERS,
            "draft-b",
            json!({"customer_id": f.customer, "site_id": f.w.main.id,
                   "channel": "phone", "source_reference": "0700 000 000",
                   "fulfilment": "delivery",
                   "lines": [{"sku_id": f.sku, "unit_code": "box", "quantity": 2,
                              "if_short": "backorder"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{draft}");
    let take = json!([{"location_id": l["suggested"][0]["location_id"],
                       "batch_id": l["suggested"][0]["batch_id"], "quantity": 1}]);
    let confirm = format!("{ORDERS}/{}/confirm", id(&draft));
    let (picked, confirmed) = tokio::join!(
        f.pick(
            &list,
            &l["line_no"],
            "pick-a",
            json!({"expected_version": version(&list), "picks": take}),
        ),
        f.post(
            &f.seller,
            &confirm,
            "confirm-b",
            json!({"expected_version": version(&draft)}),
        )
    );
    assert_eq!(picked.0, StatusCode::OK, "{}", picked.1);
    assert_eq!(confirmed.0, StatusCode::OK, "{}", confirmed.1);
    let b = &confirmed.1["lines"][0];
    assert_eq!(
        (
            b["reserved_quantity"].as_i64(),
            b["backordered_quantity"].as_i64()
        ),
        (Some(1), Some(1))
    );
    assert_eq!(f.at("dispatch", "available").await, 100);
    assert_eq!(f.at("store", "available").await, 100);
    assert_eq!(f.claims("active").await, 100);
    let differences: i64 = sqlx::query_scalar("SELECT count(*) FROM stock_ledger_differences($1)")
        .bind(f.w.org.id.as_uuid())
        .fetch_one(&f.w.pool)
        .await
        .expect("differences");
    assert_eq!(differences, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_frozen_stock_count_holds_the_pick_until_it_is_approved(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", "2031-06-30", 3).await;
    let o = f
        .order(
            "order-1",
            json!([{"sku_id": f.sku, "unit_code": "box", "quantity": 2}]),
        )
        .await;
    let (s, list) = f.pick_list("list-1", &[&o]).await;
    assert_eq!(s, StatusCode::CREATED, "{list}");
    let l = line(&list, &o, 1);
    let take = json!([{"location_id": l["suggested"][0]["location_id"],
                       "batch_id": l["suggested"][0]["batch_id"], "quantity": 2}]);

    // The picker starts a frozen count of the shelf (ADR 0018): the pick waits.
    let (s, count) = f
        .post(
            &f.picker,
            "/api/v1/stock-counts",
            "count-1",
            json!({"site_id": f.w.main.id, "location_ids": [f.store.as_uuid()]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{count}");
    assert_eq!(count["frozen"], true);
    let (s, body) = f
        .pick(
            &list,
            &l["line_no"],
            "pick-frozen",
            json!({"expected_version": version(&list), "picks": take}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "STOCK_FROZEN");
    assert_eq!(f.at("dispatch", "available").await, 0);
    assert_eq!(f.claims("active").await, 200, "the claim is untouched");

    // Counted (no difference), submitted, approved by the director: the freeze ends.
    let sheet = &count["lines"][0];
    let (s, saved) = Call::put(format!(
        "/api/v1/stock-counts/{}/lines/{}",
        id(&count),
        id(sheet)
    ))
    .token(&f.picker.token)
    .idempotency("count-save")
    .json(json!({"quantity": 3, "unit": "box", "expected_version": sheet["version"]}))
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{saved}");
    let (s, submitted) = f
        .post(
            &f.picker,
            &format!("/api/v1/stock-counts/{}/submit", id(&count)),
            "count-submit",
            json!({"expected_version": version(&count)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{submitted}");
    let (s, posted) = f
        .post(
            &f.director,
            &format!("/api/v1/stock-counts/{}/approve", id(&count)),
            "count-approve",
            json!({"expected_version": version(&submitted)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{posted}");
    assert_eq!(posted["status"], "posted");
    assert_eq!(posted["frozen"], false);

    let (s, picked) = f
        .pick(
            &list,
            &l["line_no"],
            "pick-1",
            json!({"expected_version": version(&list), "picks": take}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{picked}");
    assert_eq!(f.at("dispatch", "available").await, 200);
}
