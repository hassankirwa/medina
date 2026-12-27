//! Packing, delivery runs and proof of delivery over HTTP (plan `sales-delivery`, phase 2;
//! ADR 0016): the packing check by a second person (G4) with the head-of-branch override,
//! sending a pick back, a run dispatched all or nothing, delivered / partly delivered / failed
//! stops and their ledger effects (G7, G8), delivered value counted against credit until a
//! balance dated on or after the delivery (G11), the plain delivery note (G9), counter
//! hand-over (G10), cancelling picked stock back to the shelf, and the short-pick and
//! open-run notices in My Tasks (G2, G13).
//!
//! Fixtures are synthetic ("Synthdel"); prices and costs are test values.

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
const WH: &str = "/api/v1/warehouse";
const RUNS: &str = "/api/v1/delivery-runs";
const CHANGES: &str = "/api/v1/price-changes";
const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";

fn id(v: &Value) -> String {
    v["id"].as_str().expect("id").to_owned()
}

fn version(v: &Value) -> i64 {
    v["version"].as_i64().expect("version")
}

struct Floor {
    w: World,
    /// Counted in tablets, sold by the box of 100.
    sku: Uuid,
    store: LocationId,
    customer: String,
    /// sales_clerk at MAIN: writes and confirms orders, hands over at the counter.
    seller: TestUser,
    /// warehouse_operator at MAIN: picks.
    picker: TestUser,
    /// A second warehouse_operator: packs and runs the deliveries.
    packer: TestUser,
    /// branch_manager at MAIN (head of branch).
    head: TestUser,
    supervisor: TestUser,
    finance: TestUser,
    director: TestUser,
    clerk: Principal,
}

impl Floor {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let cat = Catalogue::new(&w).await;
        let mf = cat
            .approved("manufacturers", json!({"name": "Synthdel Maker Ltd"}))
            .await;
        let product = cat
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthdel"}),
            )
            .await;
        let sku = cat
            .approved(
                "skus",
                json!({"product_id": product["id"], "base_unit": "tablet", "presentation": "box"}),
            )
            .await;
        cat.approved(
            "uoms",
            json!({"sku_id": sku["id"], "unit_code": "box", "numerator": 100,
                   "can_sell": true, "can_purchase": true}),
        )
        .await;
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
             VALUES ($1, $2, $3, 'MAIN.DL-STORE', 'MAIN.DL-STORE', 'store')",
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
            packer: w
                .user("packer@example.test", &["warehouse_operator"], &main)
                .await,
            head,
            supervisor: w
                .user("sup@example.test", &["sales_supervisor"], &main)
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

    /// Pricing settings, a cost, and the organization list at 320.00 a box.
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
        let today = self.today().await;
        let (s, mut change) = self
            .post(
                &self.finance,
                CHANGES,
                "org-list",
                json!({"sku_id": self.sku, "effective_from": today, "reason": "List price",
                       "lines": [{"level": "wholesale", "unit_code": "box", "price": "320"}]}),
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

    async fn today(&self) -> String {
        sqlx::query_scalar(
            "SELECT ((now() AT TIME ZONE timezone)::date)::text FROM branches WHERE id = $1",
        )
        .bind(self.w.main.id.as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("date")
    }

    /// Receives `boxes` boxes of `lot` at the MAIN store, available.
    async fn receive(&self, lot: &str, boxes: i64) {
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
                    expiry: Expiry::parse("2031-06-30").expect("expiry"),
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

    /// A confirmed order for `boxes` boxes.
    async fn order(&self, key: &str, boxes: i64, fulfilment: &str) -> Value {
        let (s, o) = self
            .post(
                &self.seller,
                ORDERS,
                key,
                json!({"customer_id": self.customer, "site_id": self.w.main.id,
                       "channel": "phone", "source_reference": "0700 000 000",
                       "fulfilment": fulfilment,
                       "lines": [{"sku_id": self.sku, "unit_code": "box", "quantity": boxes}]}),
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

    /// Picks every line of the orders in full, by `picker`.
    async fn pick(&self, picker: &TestUser, key: &str, orders: &[&Value]) {
        let ids: Vec<&Value> = orders.iter().map(|o| &o["id"]).collect();
        let (s, mut list) = self
            .post(
                picker,
                LISTS,
                key,
                json!({"site_id": self.w.main.id, "order_ids": ids}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{list}");
        let lines = list["lines"].as_array().expect("lines").clone();
        for l in lines {
            let take = json!([{"location_id": l["suggested"][0]["location_id"],
                               "batch_id": l["suggested"][0]["batch_id"],
                               "quantity": l["quantity"]}]);
            let (s, body) = self
                .post(
                    picker,
                    &format!("{LISTS}/{}/lines/{}/pick", id(&list), l["line_no"]),
                    &format!("{key}-{}", l["line_no"]),
                    json!({"expected_version": version(&list), "picks": take}),
                )
                .await;
            assert_eq!(s, StatusCode::OK, "{body}");
            list = body;
        }
    }

    async fn wh(&self, user: &TestUser, order: &Value) -> Value {
        self.get(user, &format!("{WH}/orders/{}", id(order))).await
    }

    /// The packing check by `who`, counting every staged line as picked.
    async fn pack(
        &self,
        who: &TestUser,
        key: &str,
        order: &Value,
        override_reason: Option<&str>,
    ) -> (StatusCode, Value) {
        let o = self.wh(who, order).await;
        let lines: Vec<Value> = o["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .filter(|l| l["staged"].as_i64() > Some(0))
            .map(|l| json!({"line_no": l["line_no"], "quantity": l["staged"]}))
            .collect();
        self.post(
            who,
            &format!("{WH}/orders/{}/pack", id(order)),
            key,
            json!({"expected_version": version(&o), "lines": lines, "cartons": 1,
                   "override_reason": override_reason}),
        )
        .await
    }

    async fn order_now(&self, order: &Value) -> Value {
        self.get(&self.seller, &format!("{ORDERS}/{}", id(order)))
            .await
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

    async fn postings(&self, kind: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM inventory_postings WHERE kind::text = $1")
            .bind(kind)
            .fetch_one(&self.w.pool)
            .await
            .expect("postings")
    }

    async fn run(&self, key: &str, orders: &[&Value]) -> (StatusCode, Value) {
        let stops: Vec<Value> = orders
            .iter()
            .map(|o| json!({"order_id": o["id"]}))
            .collect();
        let today = self.today().await;
        self.post(
            &self.packer,
            RUNS,
            key,
            json!({"site_id": self.w.main.id, "run_date": today, "vehicle": "KAA 001A",
                   "driver": "Example Driver", "stops": stops}),
        )
        .await
    }

    async fn dispatch(&self, key: &str, run: &Value) -> (StatusCode, Value) {
        self.post(
            &self.packer,
            &format!("{RUNS}/{}/dispatch", id(run)),
            key,
            json!({"expected_version": version(run)}),
        )
        .await
    }

    async fn outcome(&self, key: &str, run: &Value, stop: i64, body: Value) -> (StatusCode, Value) {
        let mut body = body;
        body["expected_version"] = json!(version(run));
        self.post(
            &self.packer,
            &format!("{RUNS}/{}/stops/{stop}/outcome", id(run)),
            key,
            body,
        )
        .await
    }

    async fn open_orders(&self) -> String {
        sqlx::query_scalar("SELECT customer_open_orders($1, $2)::numeric(16,2)::text")
            .bind(self.w.org.id.as_uuid())
            .bind(Uuid::parse_str(&self.customer).expect("uuid"))
            .fetch_one(&self.w.pool)
            .await
            .expect("open orders")
    }

    async fn tasks(&self, user: &TestUser, task_type: &str) -> Vec<Value> {
        let page = self
            .get(user, &format!("/api/v1/my-tasks?type={task_type}"))
            .await;
        page["items"].as_array().expect("items").clone()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn packing_is_checked_by_a_second_person_unless_the_head_overrides(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 5).await;
    let o = f.order("order-1", 2, "delivery").await;
    f.pick(&f.picker, "list-1", &[&o]).await;

    // The board: one order waiting for the check.
    let board = f
        .get(&f.packer, &format!("{WH}/board?site_id={}", f.w.main.id))
        .await;
    assert_eq!(board["counts"]["to_pack"], 1, "{board}");
    assert_eq!(board["counts"]["ready"], 0);

    // The picker does not check their own pick (G4), nor override it.
    let (s, body) = f.pack(&f.picker, "pack-self", &o, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = f
        .pack(&f.picker, "pack-self-override", &o, Some("Alone"))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");

    // A count that does not match is refused; the packer sends it back.
    let now = f.wh(&f.packer, &o).await;
    let (s, body) = f
        .post(
            &f.packer,
            &format!("{WH}/orders/{}/pack", id(&o)),
            "pack-wrong",
            json!({"expected_version": version(&now),
                   "lines": [{"line_no": 1, "quantity": 1}], "cartons": 1}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, sent) = f
        .post(
            &f.packer,
            &format!("{WH}/orders/{}/send-back", id(&o)),
            "send-back",
            json!({"expected_version": version(&now), "reason": "One box short on the bench"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{sent}");
    assert_eq!(sent["packs"][0]["outcome"], "sent_back");
    let board = f
        .get(&f.packer, &format!("{WH}/board?site_id={}", f.w.main.id))
        .await;
    assert_eq!(board["counts"]["sent_back"], 1, "{board}");

    // Recounted: packed by the second person, ready to send.
    let (s, packed) = f.pack(&f.packer, "pack-1", &o, None).await;
    assert_eq!(s, StatusCode::OK, "{packed}");
    assert_eq!(packed["status"], "packed");
    assert_eq!(packed["lines"][0]["packed"], 2);
    assert_eq!(packed["lines"][0]["staged"], 0);
    assert!(packed["packs"][1]["packed_by_name"].as_str().is_some());
    let ready = f
        .get(&f.packer, &format!("{WH}/ready?site_id={}", f.w.main.id))
        .await;
    assert_eq!(ready["items"][0]["order_id"], o["id"], "{ready}");
    assert_eq!(f.order_now(&o).await["status"], "packed");

    // A one-person branch: the head of branch picks and checks it, with a reason.
    let solo =
        f.w.user(
            "solo@example.test",
            &["branch_manager", "warehouse_operator"],
            &[f.w.main.id],
        )
        .await;
    let o2 = f.order("order-2", 1, "delivery").await;
    f.pick(&solo, "list-2", &[&o2]).await;
    let (s, body) = f.pack(&solo, "pack-solo-no-reason", &o2, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = f
        .pack(&solo, "pack-solo", &o2, Some("Only one person on shift"))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(
        body["packs"][0]["override_reason"],
        "Only one person on shift"
    );

    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE object_id = $1 ORDER BY seq")
            .bind(Uuid::parse_str(&id(&o)).expect("uuid"))
            .fetch_all(&f.w.pool)
            .await
            .expect("audit");
    let tail: Vec<&str> = actions
        .iter()
        .rev()
        .take(2)
        .rev()
        .map(String::as_str)
        .collect();
    assert_eq!(tail, ["sales.order.pack_sent_back", "sales.order.packed"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_run_is_dispatched_all_or_nothing_and_each_stop_settles_the_ledger(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 10).await;
    let a = f.order("order-a", 2, "delivery").await;
    let b = f.order("order-b", 1, "delivery").await;
    let c = f.order("order-c", 1, "delivery").await;
    f.pick(&f.picker, "list-1", &[&a, &b, &c]).await;
    for (o, key) in [(&a, "pack-a"), (&b, "pack-b"), (&c, "pack-c")] {
        let (s, body) = f.pack(&f.packer, key, o, None).await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
    assert_eq!(f.at("dispatch", "available").await, 400);
    assert_eq!(f.at("store", "available").await, 600);

    // A sales clerk does not plan runs.
    let (s, body) = f
        .post(
            &f.seller,
            RUNS,
            "run-clerk",
            json!({"site_id": f.w.main.id, "run_date": f.today().await,
                   "stops": [{"order_id": a["id"]}]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, run) = f.run("run-1", &[&a, &b, &c]).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    assert_eq!(run["number"], 1);
    assert_eq!(run["status"], "planned");
    assert_eq!(run["stops"].as_array().map(Vec::len), Some(3));
    // An order waits on one run at a time.
    let (s, body) = f.run("run-dup", &[&a]).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // C is cancelled after planning: its packed stock goes back to the shelf it came from.
    let now_c = f.order_now(&c).await;
    let (s, cancelled) = f
        .post(
            &f.seller,
            &format!("{ORDERS}/{}/cancel", id(&c)),
            "cancel-c",
            json!({"expected_version": version(&now_c), "reason": "Ordered elsewhere"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["lines"][0]["cancelled_quantity"], 1);
    assert_eq!(f.at("dispatch", "available").await, 300);
    assert_eq!(f.at("store", "available").await, 700);
    assert_eq!(f.postings("pick_return").await, 1);

    // Cancelling C took its stop off the planned run, so the run still goes.
    let planned = f.get(&f.packer, &format!("{RUNS}/{}", id(&run))).await;
    assert_eq!(planned["stops"].as_array().map(Vec::len), Some(2));
    assert!(
        planned["stops"]
            .as_array()
            .expect("stops")
            .iter()
            .all(|s| s["order_id"] != c["id"])
    );
    let (s, run) = f.dispatch("dispatch-2", &run).await;
    assert_eq!(s, StatusCode::OK, "{run}");
    assert_eq!(run["status"], "dispatched");
    assert_eq!(f.postings("sales_dispatch").await, 2);
    assert_eq!(f.at("dispatch", "available").await, 0);
    assert_eq!(f.at("transit", "available").await, 300);
    assert_eq!(f.order_now(&a).await["status"], "dispatched");
    // A dispatched run does not change.
    let (s, body) = f.dispatch("dispatch-3", &run).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // Before any delivery, open orders count A and B in full: 3 boxes at 320.
    assert_eq!(f.open_orders().await, "960.00");

    // Stop 1 delivered: issued from transit.
    let (s, body) = f
        .outcome("stop-1-no-name", &run, 1, json!({"status": "delivered"}))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, run) = f
        .outcome(
            "stop-1",
            &run,
            1,
            json!({"status": "delivered", "received_by": "Example Receiver"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{run}");
    assert_eq!(run["stops"][0]["status"], "delivered");
    assert_eq!(run["stops"][0]["lines"][0]["delivered"], 2);
    assert_eq!(run["status"], "dispatched");
    assert_eq!(f.postings("sales_delivery").await, 1);
    assert_eq!(f.at("transit", "available").await, 100);
    let a_now = f.order_now(&a).await;
    assert_eq!(a_now["status"], "delivered");
    assert_eq!(a_now["lines"][0]["delivered_quantity"], 2);
    // Recording it again is refused.
    let (s, body) = f
        .outcome(
            "stop-1-again",
            &run,
            1,
            json!({"status": "delivered", "received_by": "Example Receiver"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // Delivered value still counts against credit until a balance dated on or after the
    // delivery (G11).
    assert_eq!(f.open_orders().await, "960.00");

    // Stop 2 failed, shop closed: back to staging, B is Ready again; the run completes.
    let (s, run) = f
        .outcome(
            "stop-2",
            &run,
            2,
            json!({"status": "failed", "failure_reason": "closed"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{run}");
    assert_eq!(run["stops"][1]["status"], "failed");
    assert_eq!(run["status"], "completed");
    assert_eq!(f.at("transit", "available").await, 0);
    assert_eq!(f.at("dispatch", "available").await, 100);
    assert_eq!(f.postings("delivery_return").await, 1);
    let b_now = f.order_now(&b).await;
    assert_eq!(b_now["status"], "packed");
    assert_eq!(b_now["lines"][0]["packed_quantity"], 1);

    let staff: Uuid = sqlx::query_scalar("SELECT id FROM users LIMIT 1")
        .fetch_one(&f.w.pool)
        .await
        .expect("user");
    sqlx::query(
        "INSERT INTO customer_balances
             (id, organization_id, customer_id, as_of, balance, not_due, days_1_30, days_31_60,
              days_61_90, days_90_plus, source, recorded_by)
         VALUES ($1, $2, $3, $4::date - 1, 0, 0, 0, 0, 0, 0, 'manual', $5)",
    )
    .bind(Uuid::now_v7())
    .bind(f.w.org.id.as_uuid())
    .bind(Uuid::parse_str(&f.customer).expect("uuid"))
    .bind(f.today().await)
    .bind(staff)
    .execute(&f.w.pool)
    .await
    .expect("balance");
    // A balance dated before the delivery does not cover it.
    assert_eq!(f.open_orders().await, "960.00");
    sqlx::query(
        "INSERT INTO customer_balances
             (id, organization_id, customer_id, as_of, balance, not_due, days_1_30, days_31_60,
              days_61_90, days_90_plus, source, recorded_by)
         VALUES ($1, $2, $3, $4::date, 640, 640, 0, 0, 0, 0, 'manual', $5)",
    )
    .bind(Uuid::now_v7())
    .bind(f.w.org.id.as_uuid())
    .bind(Uuid::parse_str(&f.customer).expect("uuid"))
    .bind(f.today().await)
    .bind(staff)
    .execute(&f.w.pool)
    .await
    .expect("balance");
    assert_eq!(f.open_orders().await, "320.00");

    // The delivery note: branded shows the organization; plain leaves it out (G9).
    let note = f
        .get(&f.packer, &format!("{WH}/orders/{}/delivery-note", id(&b)))
        .await;
    assert!(
        !note["organization_name"].as_str().unwrap_or("").is_empty(),
        "{note}"
    );
    sqlx::query("UPDATE customers SET document_style = 'plain' WHERE id = $1")
        .bind(Uuid::parse_str(&f.customer).expect("uuid"))
        .execute(&f.w.pool)
        .await
        .expect("plain");
    let note = f
        .get(&f.packer, &format!("{WH}/orders/{}/delivery-note", id(&b)))
        .await;
    assert_eq!(note["document_style"], "plain");
    assert_eq!(note["organization_name"], "");
    assert_eq!(note["site_name"], "");

    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_events WHERE object_id = $1 ORDER BY seq")
            .bind(Uuid::parse_str(&id(&run)).expect("uuid"))
            .fetch_all(&f.w.pool)
            .await
            .expect("audit");
    assert_eq!(
        actions,
        [
            "delivery.run.created",
            "delivery.run.stop_removed",
            "delivery.run.dispatched",
            "delivery.run.stop_recorded",
            "delivery.run.stop_recorded"
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_partial_delivery_returns_the_rest_and_refused_goods_go_to_quarantine(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 10).await;
    let a = f.order("order-a", 4, "delivery").await;
    let b = f.order("order-b", 1, "delivery").await;
    f.pick(&f.picker, "list-1", &[&a, &b]).await;
    for (o, key) in [(&a, "pack-a"), (&b, "pack-b")] {
        let (s, body) = f.pack(&f.packer, key, o, None).await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
    let (s, run) = f.run("run-1", &[&a, &b]).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    let (s, run) = f.dispatch("dispatch-1", &run).await;
    assert_eq!(s, StatusCode::OK, "{run}");

    // More reported than was on the road is refused; a reason is needed.
    let (s, body) = f
        .outcome(
            "stop-1-over",
            &run,
            1,
            json!({"status": "partly_delivered", "received_by": "Example Receiver",
                   "reason": "Short shelf space", "lines": [{"line_no": 1, "delivered": 5}]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, run) = f
        .outcome(
            "stop-1",
            &run,
            1,
            json!({"status": "partly_delivered", "received_by": "Example Receiver",
                   "reason": "One box refused, one damaged",
                   "lines": [{"line_no": 1, "delivered": 1, "refused": 1, "damaged": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{run}");
    let l = &run["stops"][0]["lines"][0];
    assert_eq!(
        (
            l["delivered"].as_i64(),
            l["refused"].as_i64(),
            l["damaged"].as_i64(),
            l["returned"].as_i64()
        ),
        (Some(1), Some(1), Some(1), Some(1))
    );
    // Refused and damaged to quarantine where they were picked (G8); the rest staged.
    assert_eq!(f.at("store", "quarantine").await, 200);
    assert_eq!(f.at("store", "damaged").await, 0);
    assert_eq!(f.at("dispatch", "available").await, 100);
    assert_eq!(f.at("transit", "available").await, 100);
    let a_now = f.order_now(&a).await;
    assert_eq!(a_now["status"], "packed");
    let line = &a_now["lines"][0];
    assert_eq!(line["delivered_quantity"], 1);
    assert_eq!(line["cancelled_quantity"], 2);
    assert_eq!(line["packed_quantity"], 1);
    assert_eq!(line["picked_quantity"], 2);

    // Refused outright: all of it to quarantine, the order has nothing left.
    let (s, run) = f
        .outcome(
            "stop-2",
            &run,
            2,
            json!({"status": "failed", "failure_reason": "refused", "reason": "Not ordered"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{run}");
    assert_eq!(run["status"], "completed");
    assert_eq!(f.at("store", "quarantine").await, 300);
    assert_eq!(f.at("transit", "available").await, 0);
    assert_eq!(f.order_now(&b).await["status"], "cancelled");

    // A cancels its remaining packed box: back to the shelf; A is then delivered.
    let now = f.order_now(&a).await;
    let (s, done) = f
        .post(
            &f.seller,
            &format!("{ORDERS}/{}/cancel", id(&a)),
            "cancel-a",
            json!({"expected_version": version(&now), "reason": "Customer took one"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "delivered");
    assert_eq!(f.at("dispatch", "available").await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_collect_order_is_handed_over_at_the_counter(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 3).await;
    let o = f.order("order-1", 2, "collect").await;
    let d = f.order("order-2", 1, "delivery").await;

    // A delivery order goes on a run instead.
    let now = f.wh(&f.seller, &d).await;
    let (s, body) = f
        .post(
            &f.seller,
            &format!("{WH}/orders/{}/hand-over", id(&d)),
            "hand-delivery",
            json!({"expected_version": version(&now)}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    let now = f.wh(&f.seller, &o).await;
    let (s, handed) = f
        .post(
            &f.seller,
            &format!("{WH}/orders/{}/hand-over", id(&o)),
            "hand-1",
            json!({"expected_version": version(&now)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{handed}");
    assert_eq!(handed["status"], "delivered");
    assert_eq!(handed["lines"][0]["delivered"], 2);
    assert_eq!(handed["lines"][0]["reserved"], 0);
    assert_eq!(f.at("store", "available").await, 100);
    assert_eq!(f.at("dispatch", "available").await, 0);
    assert_eq!(f.postings("sales_delivery").await, 1);
    let held: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(base_quantity - consumed_quantity), 0)::bigint
         FROM stock_reservations WHERE source_id = $1 AND status = 'active'",
    )
    .bind(Uuid::parse_str(&id(&o)).expect("uuid"))
    .fetch_one(&f.w.pool)
    .await
    .expect("claims");
    assert_eq!(held, 0);
    // A replay gives the same result and issues nothing more.
    let (s, again) = f
        .post(
            &f.seller,
            &format!("{WH}/orders/{}/hand-over", id(&o)),
            "hand-1",
            json!({"expected_version": version(&now)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(f.postings("sales_delivery").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn short_picks_and_runs_left_open_reach_my_tasks(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 3).await;
    let o = f.order("order-1", 2, "delivery").await;
    let (s, list) = f
        .post(
            &f.picker,
            LISTS,
            "list-1",
            json!({"site_id": f.w.main.id, "order_ids": [o["id"]]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{list}");
    let l = &list["lines"][0];
    let (s, body) = f
        .post(
            &f.picker,
            &format!("{LISTS}/{}/lines/{}/pick", id(&list), l["line_no"]),
            "pick-short",
            json!({"expected_version": version(&list),
                   "picks": [{"location_id": l["suggested"][0]["location_id"],
                              "batch_id": l["suggested"][0]["batch_id"], "quantity": 1}],
                   "short_reason": "count_short"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    // The supervisor and the head of branch see the short pick (G2); the picker does not.
    for who in [&f.supervisor, &f.head] {
        let tasks = f.tasks(who, "short_pick").await;
        assert_eq!(tasks.len(), 1, "{tasks:?}");
        assert_eq!(tasks[0]["document_id"], o["id"]);
        assert_eq!(tasks[0]["collection"], "count_short");
    }
    let (s, _) = Call::get("/api/v1/my-tasks?type=short_pick")
        .token(&f.picker.token)
        .send(&f.w.app)
        .await;
    assert!(s == StatusCode::OK || s == StatusCode::FORBIDDEN);

    let (s, body) = f.pack(&f.packer, "pack-1", &o, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, run) = f.run("run-1", &[&o]).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    let (s, run) = f.dispatch("dispatch-1", &run).await;
    assert_eq!(s, StatusCode::OK, "{run}");
    assert!(f.tasks(&f.head, "delivery_run").await.is_empty());

    // A day later with no outcome, the head of branch is told (G13).
    sqlx::query(
        "UPDATE delivery_runs SET dispatched_at = now() - interval '25 hours' WHERE id = $1",
    )
    .bind(Uuid::parse_str(&id(&run)).expect("uuid"))
    .execute(&f.w.pool)
    .await
    .expect("age");
    let tasks = f.tasks(&f.head, "delivery_run").await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(tasks[0]["document_id"], run["id"]);
    assert_eq!(tasks[0]["number"], 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_stop_keeps_one_jpeg_or_pdf_scan_of_up_to_5_mib(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 5).await;
    let o = f.order("order-1", 1, "delivery").await;
    f.pick(&f.picker, "list-1", &[&o]).await;
    let (s, body) = f.pack(&f.packer, "pack-1", &o, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, run) = f.run("run-1", &[&o]).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    let (s, run) = f.dispatch("dispatch-1", &run).await;
    assert_eq!(s, StatusCode::OK, "{run}");
    assert_eq!(run["stops"][0]["has_scan"], false);
    let path = format!("{RUNS}/{}/stops/1/scan", id(&run));

    let mut pdf = b"%PDF-1.7\n".to_vec();
    pdf.resize(4 * 1024 * 1024, b' ');
    // Not a JPEG or PDF, empty, too large, the wrong person, a stop that does not exist.
    let (s, body) = Call::put(&path)
        .token(&f.packer.token)
        .bytes("application/octet-stream", b"\x89PNG\r\n\x1a\n rest")
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = Call::put(&path)
        .token(&f.packer.token)
        .bytes("application/octet-stream", b"")
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let mut big = b"%PDF-1.7\n".to_vec();
    big.resize(5 * 1024 * 1024 + 1, b' ');
    let (s, body) = Call::put(&path)
        .token(&f.packer.token)
        .bytes("application/octet-stream", &big)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE, "{body}");
    let (s, body) = Call::put(&path)
        .token(&f.seller.token)
        .bytes("application/octet-stream", &pdf)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = Call::put(format!("{RUNS}/{}/stops/9/scan", id(&run)))
        .token(&f.packer.token)
        .bytes("application/octet-stream", &pdf)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{body}");
    let (s, _, _) = Call::get(&path)
        .token(&f.packer.token)
        .send_raw(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // A 4 MiB PDF is kept and read back as it was sent.
    let (s, kept) = Call::put(&path)
        .token(&f.packer.token)
        .bytes("application/octet-stream", &pdf)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{kept}");
    assert_eq!(kept["stops"][0]["has_scan"], true);
    let (s, headers, bytes) = Call::get(&path)
        .token(&f.packer.token)
        .send_raw(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/pdf");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(bytes, pdf);

    // A photo replaces it.
    let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
    let (s, body) = Call::put(&path)
        .token(&f.packer.token)
        .bytes("application/octet-stream", &jpeg)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, headers, bytes) = Call::get(&path)
        .token(&f.packer.token)
        .send_raw(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(headers["content-type"], "image/jpeg");
    assert_eq!(bytes, jpeg);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_board_counts_orders_by_stage_route_and_requested_date(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 10).await;
    // A and B are on route R1 for tomorrow; C has no route and no date.
    let route = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO delivery_routes (id, organization_id, branch_id, code, name)
         VALUES ($1, $2, $3, 'R1', 'Example route')",
    )
    .bind(route)
    .bind(f.w.org.id.as_uuid())
    .bind(f.w.main.id.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("route");
    let tomorrow: String = sqlx::query_scalar(
        "SELECT ((now() AT TIME ZONE timezone)::date + 1)::text FROM branches WHERE id = $1",
    )
    .bind(f.w.main.id.as_uuid())
    .fetch_one(&f.w.pool)
    .await
    .expect("tomorrow");
    let set_route = |r: Option<Uuid>| {
        sqlx::query("UPDATE customer_addresses SET route_id = $2 WHERE customer_id = $1")
            .bind(Uuid::parse_str(&f.customer).expect("uuid"))
            .bind(r)
            .execute(&f.w.pool)
    };
    set_route(Some(route)).await.expect("address on the route");
    let mut routed = Vec::new();
    for key in ["order-a", "order-b"] {
        let (s, o) = f
            .post(
                &f.seller,
                ORDERS,
                key,
                json!({"customer_id": f.customer, "site_id": f.w.main.id,
                       "channel": "phone", "fulfilment": "delivery",
                       "requested_delivery_on": tomorrow,
                       "lines": [{"sku_id": f.sku, "unit_code": "box", "quantity": 1}]}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{o}");
        let (s, o) = f
            .post(
                &f.seller,
                &format!("{ORDERS}/{}/confirm", id(&o)),
                &format!("{key}-confirm"),
                json!({"expected_version": version(&o)}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{o}");
        routed.push(o);
    }
    set_route(None).await.expect("address off the route");
    let (a, b) = (&routed[0], &routed[1]);
    let c = f.order("order-c", 1, "delivery").await;
    // A is picked (waiting for the check); B and C wait to be picked.
    f.pick(&f.picker, "list-a", &[a]).await;
    assert_eq!(b["status"], "confirmed");

    let board = f
        .get(&f.packer, &format!("{WH}/board?site_id={}", f.w.main.id))
        .await;
    assert_eq!(board["counts"]["to_pick"], 2, "{board}");
    assert_eq!(board["counts"]["to_pack"], 1);
    let routes = board["routes"].as_array().expect("routes");
    assert_eq!(routes.len(), 2, "{board}");
    assert_eq!(routes[0]["route_name"], "Example route");
    assert_eq!(routes[0]["counts"]["to_pick"], 1);
    assert_eq!(routes[0]["counts"]["to_pack"], 1);
    assert_eq!(routes[1]["route_id"], Value::Null);
    assert_eq!(routes[1]["counts"]["to_pick"], 1);
    assert_eq!(routes[1]["counts"]["to_pack"], 0);

    // What to pick next: B (tomorrow) before C (no date); A is on a pick list. No prices.
    let to_pick = f
        .get(&f.picker, &format!("{WH}/to-pick?site_id={}", f.w.main.id))
        .await;
    let numbers: Vec<i64> = to_pick["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|o| o["number"].as_i64().expect("number"))
        .collect();
    assert_eq!(
        numbers,
        [b["number"].as_i64().unwrap(), c["number"].as_i64().unwrap()]
    );
    assert_eq!(to_pick["items"][0]["route_name"], "Example route");
    assert_eq!(to_pick["items"][0]["line_count"], 1);
    assert!(to_pick["items"][0].get("total").is_none());
    // A seller reads it too (orders at the site); another site's is not found.
    let (s, _) = Call::get(format!("{WH}/to-pick?site_id={}", Uuid::now_v7()))
        .token(&f.picker.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // By requested date: tomorrow holds A and B only.
    let board = f
        .get(
            &f.packer,
            &format!("{WH}/board?site_id={}&date={tomorrow}", f.w.main.id),
        )
        .await;
    assert_eq!(board["counts"]["to_pick"], 1, "{board}");
    assert_eq!(board["counts"]["to_pack"], 1);
    assert_eq!(board["routes"].as_array().map(Vec::len), Some(1));
    assert_eq!(c["status"], "confirmed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_collect_order_packed_in_the_warehouse_is_handed_over_from_staging(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 3).await;
    let o = f.order("order-1", 2, "collect").await;
    f.pick(&f.picker, "list-1", &[&o]).await;

    // Picked but not yet checked: pack it first.
    let now = f.wh(&f.seller, &o).await;
    let (s, body) = f
        .post(
            &f.seller,
            &format!("{WH}/orders/{}/hand-over", id(&o)),
            "hand-staged",
            json!({"expected_version": version(&now)}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    let (s, body) = f.pack(&f.packer, "pack-1", &o, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(f.at("dispatch", "available").await, 200);
    let now = f.wh(&f.seller, &o).await;
    let (s, handed) = f
        .post(
            &f.seller,
            &format!("{WH}/orders/{}/hand-over", id(&o)),
            "hand-1",
            json!({"expected_version": version(&now)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{handed}");
    assert_eq!(handed["status"], "delivered");
    assert_eq!(handed["lines"][0]["delivered"], 2);
    assert_eq!(handed["lines"][0]["packed"], 0);
    assert_eq!(f.at("dispatch", "available").await, 0);
    assert_eq!(f.at("transit", "available").await, 0);
    assert_eq!(f.at("store", "available").await, 100);
    assert_eq!(f.postings("sales_delivery").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_planned_run_is_cancelled_and_an_emptied_run_does_not_go(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 5).await;
    let a = f.order("order-a", 1, "delivery").await;
    let b = f.order("order-b", 1, "delivery").await;
    f.pick(&f.picker, "list-1", &[&a, &b]).await;
    for (o, key) in [(&a, "pack-a"), (&b, "pack-b")] {
        let (s, body) = f.pack(&f.packer, key, o, None).await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
    let (s, run) = f.run("run-1", &[&a]).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");

    // Cancelling needs a reason; then its stops are free for another run.
    let (s, body) = f
        .post(
            &f.packer,
            &format!("{RUNS}/{}/cancel", id(&run)),
            "cancel-no-reason",
            json!({"expected_version": version(&run), "reason": " "}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, cancelled) = f
        .post(
            &f.packer,
            &format!("{RUNS}/{}/cancel", id(&run)),
            "cancel-1",
            json!({"expected_version": version(&run), "reason": "Vehicle broke down"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["stops"].as_array().map(Vec::len), Some(0));
    let (s, body) = f.dispatch("dispatch-cancelled", &cancelled).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, run2) = f.run("run-2", &[&b]).await;
    assert_eq!(s, StatusCode::CREATED, "{run2}");
    let (s, run3) = f.run("run-3", &[&a]).await;
    assert_eq!(s, StatusCode::CREATED, "{run3}");

    // B is cancelled: run 2 has no stops left and does not go.
    let now_b = f.order_now(&b).await;
    let (s, body) = f
        .post(
            &f.seller,
            &format!("{ORDERS}/{}/cancel", id(&b)),
            "cancel-b",
            json!({"expected_version": version(&now_b), "reason": "Ordered elsewhere"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, body) = f.dispatch("dispatch-empty", &run2).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert!(body.to_string().contains("no stops"), "{body}");
    assert_eq!(f.postings("sales_dispatch").await, 0);
    let (s, body) = f.dispatch("dispatch-3", &run3).await;
    assert_eq!(s, StatusCode::OK, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_delivery_is_not_dated_before_the_run_left_and_the_last_outcome_replays(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 2).await;
    let a = f.order("order-a", 1, "delivery").await;
    f.pick(&f.picker, "list-1", &[&a]).await;
    let (s, body) = f.pack(&f.packer, "pack-a", &a, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, run) = f.run("run-1", &[&a]).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    let (s, run) = f.dispatch("dispatch-1", &run).await;
    assert_eq!(s, StatusCode::OK, "{run}");

    let (s, body) = f
        .outcome(
            "backdated",
            &run,
            1,
            json!({"status": "delivered", "received_by": "Example Receiver",
                   "delivered_on": "2020-01-01"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(f.postings("sales_delivery").await, 0);

    let body = json!({"status": "delivered", "received_by": "Example Receiver"});
    let (s, done) = f.outcome("last", &run, 1, body.clone()).await;
    assert_eq!(s, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "completed");
    // The response was lost: the same key gives the same result, not a conflict.
    let (s, again) = f.outcome("last", &run, 1, body).await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["status"], "completed");
    assert_eq!(f.postings("sales_delivery").await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_a_head_of_branch_overrides_the_packing_check_even_in_the_database(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 1).await;
    let a = f.order("order-a", 1, "delivery").await;
    f.pick(&f.picker, "list-1", &[&a]).await;
    let picker: Uuid = sqlx::query_scalar("SELECT id FROM users WHERE lower(email) = lower($1)")
        .bind(&f.picker.email)
        .fetch_one(&f.w.pool)
        .await
        .expect("picker");
    let refused = sqlx::query(
        "INSERT INTO sales_order_packs
             (id, organization_id, order_id, outcome, cartons, override_reason, packed_by)
         VALUES ($1, $2, $3, 'packed', 1, 'No one else here', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(f.w.org.id.as_uuid())
    .bind(Uuid::parse_str(&id(&a)).expect("uuid"))
    .bind(picker)
    .execute(&f.w.pool)
    .await;
    let err = refused.expect_err("a warehouse operator cannot override");
    assert!(err.to_string().contains("head of branch"), "{err}");
    // The head of branch may, with a reason.
    let (s, body) = f
        .pack(&f.head, "pack-head", &a, Some("No one else on shift"))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_confirmed_orders_delivery_changes_until_it_is_on_a_run(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 10).await;
    let o = f.order("order-a", 2, "delivery").await;
    assert_eq!(o["can_change_delivery"], true, "{o}");
    let path = format!("{ORDERS}/{}/delivery", id(&o));
    fn change_at<'a>(path: &str, who: &'a TestUser, key: &str, body: Value) -> Call<'a> {
        Call::post(path)
            .token(&who.token)
            .idempotency(key)
            .json(body)
    }

    // The director reads every order but changes none; the warehouse does not read orders
    // through the sales screens.
    let (s, body) = change_at(
        &path,
        &f.director,
        "dir",
        json!({"expected_version": version(&o), "fulfilment": "collect"}),
    )
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    // An address the customer does not have, and a stale version.
    let (s, body) = change_at(
        &path,
        &f.seller,
        "bad-label",
        json!({"expected_version": version(&o), "fulfilment": "delivery",
               "delivery_label": "Clinic"}),
    )
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = change_at(
        &path,
        &f.seller,
        "stale",
        json!({"expected_version": version(&o) + 5, "fulfilment": "collect"}),
    )
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // Confirmed: collect, then back to the shop with a date.
    let (s, collect) = change_at(
        &path,
        &f.seller,
        "collect",
        json!({"expected_version": version(&o), "fulfilment": "collect"}),
    )
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{collect}");
    assert_eq!(collect["fulfilment"], "collect");
    assert_eq!(collect["delivery"], Value::Null);
    assert_eq!(collect["version"], version(&o) + 1);
    let today = f.today().await;
    let (s, back) = change_at(
        &path,
        &f.seller,
        "deliver",
        json!({"expected_version": version(&collect), "fulfilment": "delivery",
               "delivery_label": "shop", "requested_delivery_on": today}),
    )
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{back}");
    assert_eq!(back["delivery"]["label"], "Shop");
    assert_eq!(back["requested_delivery_on"], json!(today));
    // A retry with the same key returns the same order.
    let (s, again) = change_at(
        &path,
        &f.seller,
        "deliver",
        json!({"expected_version": version(&collect), "fulfilment": "delivery",
               "delivery_label": "shop", "requested_delivery_on": today}),
    )
    .send(&f.w.app)
    .await;
    assert_eq!((s, &again["version"]), (StatusCode::OK, &back["version"]));

    // Picked and packed: still changes until a run takes it.
    f.pick(&f.picker, "list-1", &[&o]).await;
    let (s, body) = f.pack(&f.packer, "pack-1", &o, None).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let packed = f.order_now(&o).await;
    assert_eq!(packed["status"], "packed");
    assert_eq!(packed["can_change_delivery"], true);
    let (s, body) = change_at(
        &path,
        &f.seller,
        "packed",
        json!({"expected_version": version(&packed), "fulfilment": "delivery",
               "delivery_label": "Shop"}),
    )
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["requested_delivery_on"], Value::Null);

    // On a planned run it no longer changes, in the use case and in the database.
    let (s, run) = f.run("run-1", &[&o]).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");
    let planned = f.order_now(&o).await;
    assert_eq!(planned["can_change_delivery"], false);
    let (s, body) = change_at(
        &path,
        &f.seller,
        "on-run",
        json!({"expected_version": version(&planned), "fulfilment": "collect"}),
    )
    .send(&f.w.app)
    .await;
    assert_eq!(
        (s, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("INVALID_STATE")),
        "{body}"
    );
    let refused = sqlx::query("UPDATE sales_orders SET requested_delivery_on = NULL, delivery_town = 'Elsewhere' WHERE id = $1")
        .bind(Uuid::parse_str(&id(&o)).expect("uuid"))
        .execute(&f.w.pool)
        .await;
    assert!(refused.is_err(), "the database guards it too");

    // A draft is edited, not changed here.
    let (s, draft) = f
        .post(
            &f.seller,
            ORDERS,
            "draft-1",
            json!({"customer_id": f.customer, "site_id": f.w.main.id, "channel": "phone",
                   "fulfilment": "delivery",
                   "lines": [{"sku_id": f.sku, "unit_code": "box", "quantity": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{draft}");
    let (s, body) = Call::post(format!("{ORDERS}/{}/delivery", id(&draft)))
        .token(&f.seller.token)
        .idempotency("draft-change")
        .json(json!({"expected_version": version(&draft), "fulfilment": "collect"}))
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // The history shows each change.
    let events = f
        .get(&f.seller, &format!("{ORDERS}/{}/events", id(&o)))
        .await;
    let changed = events["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|e| e["action"] == "sales.order.delivery_changed")
        .count();
    assert_eq!(changed, 3);
}

/// Plan `finance-revision` F4: goods may travel unpaid but are not handed over unpaid. Done
/// when: an unpaid delivery can be loaded but not marked delivered without a payment or an
/// approved exception; one click on an exact match turns the driver's page PAID; two payments
/// of the same amount need the customer's code; an old or cancelled driver link shows nothing;
/// a driver's cash shortage shows the same day.
#[sqlx::test(migrations = "../../migrations")]
async fn a_cash_customers_delivery_is_paid_before_it_is_marked_delivered(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 10).await;
    sqlx::query("UPDATE customers SET payment_terms = 'cash' WHERE id = $1::uuid")
        .bind(&f.customer)
        .execute(&f.w.pool)
        .await
        .expect("cash terms");
    let a = f.order("order-a", 2, "delivery").await;
    let b = f.order("order-b", 1, "delivery").await;
    let d = f.order("order-d", 1, "delivery").await;
    f.pick(&f.picker, "list-1", &[&a, &b, &d]).await;
    for (o, key) in [(&a, "pack-a"), (&b, "pack-b"), (&d, "pack-d")] {
        let (s, body) = f.pack(&f.packer, key, o, None).await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
    // Unpaid goods are loaded.
    let (s, run) = f.run("run-1", &[&a, &b, &d]).await;
    assert_eq!(s, StatusCode::CREATED, "{run}");

    // The driver's page: a private link, no sign-in; a new link retires the old one.
    let link = |key: &'static str| {
        let path = format!("{RUNS}/{}/driver-link", id(&run));
        let token = f.packer.token.clone();
        let app = f.w.app.clone();
        async move {
            let (s, body) = Call::post(path)
                .token(&token)
                .idempotency(key)
                .json(json!({}))
                .send(&app)
                .await;
            assert_eq!(s, StatusCode::CREATED, "{body}");
            body["token"].as_str().expect("token").to_owned()
        }
    };
    let page = |token: String| {
        let app = f.w.app.clone();
        async move {
            Call::get(format!("/api/v1/driver-runs/{token}"))
                .send(&app)
                .await
        }
    };
    let old = link("link-1").await;
    let (s, shown) = page(old.clone()).await;
    assert_eq!(s, StatusCode::OK, "{shown}");
    let cancelled = link("link-2").await;
    assert_eq!(
        page(old).await.0,
        StatusCode::NOT_FOUND,
        "an old link shows nothing"
    );
    let (s, body) = Call::post(format!("{RUNS}/{}/driver-link/cancel", id(&run)))
        .token(&f.packer.token)
        .json(json!({}))
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        page(cancelled).await.0,
        StatusCode::NOT_FOUND,
        "a cancelled link shows nothing"
    );
    let token = link("link-3").await;
    let (s, shown) = page(token.clone()).await;
    assert_eq!(s, StatusCode::OK, "{shown}");
    let pay = |v: &Value| -> Vec<(String, String)> {
        v["stops"]
            .as_array()
            .expect("stops")
            .iter()
            .map(|s| {
                (
                    s["payment"].as_str().unwrap_or_default().to_owned(),
                    s["to_collect"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    };
    let collect = |amount: &str| ("collect".to_owned(), amount.to_owned());
    assert_eq!(
        pay(&shown),
        [collect("640.00"), collect("320.00"), collect("320.00")]
    );
    let text = shown.to_string();
    assert!(
        !text.contains("phone") && !text.contains("cost") && !text.contains("balance"),
        "{text}"
    );

    // The head of branch allows B on credit before the driver leaves; a seller cannot.
    let release = |who: &TestUser, order: &Value| {
        let path = format!("{ORDERS}/{}/payment-releases", id(order));
        let token = who.token.clone();
        let app = f.w.app.clone();
        async move {
            Call::post(path)
                .token(&token)
                .json(json!({"kind": "deliver_on_credit", "reason": "Known customer, pays Friday"}))
                .send(&app)
                .await
        }
    };
    assert_eq!(release(&f.seller, &b).await.0, StatusCode::FORBIDDEN);
    let (s, body) = release(&f.head, &b).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    let (s, run) = f.dispatch("dispatch-1", &run).await;
    assert_eq!(s, StatusCode::OK, "{run}");
    let (_, late) = release(&f.head, &d).await;
    assert_eq!(late["code"], "DRIVER_LEFT", "{late}");

    // A's customer pays 640 by M-Pesa: one exact match, one click, the driver sees PAID.
    sqlx::query(
        "INSERT INTO branch_payment_accounts (organization_id, branch_id, kind, label, number,
             start_date)
         VALUES ($1, $2, 'mpesa_till', 'MAIN till (test)', '5550002', '2026-01-01')",
    )
    .bind(f.w.org.id.as_uuid())
    .bind(f.w.main.id.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("till");
    let arrive = |code: &'static str, amount: &'static str| {
        let pool = f.w.pool.clone();
        let (org, main) = (f.w.org.id.as_uuid(), f.w.main.id.as_uuid());
        async move {
            sqlx::query(
                "INSERT INTO payment_receipts (id, organization_id, branch_id, account_kind,
                     source, code, amount, received_at, payer_name)
                 VALUES ($1, $2, $3, 'mpesa_till', 'daraja', $4, $5::numeric, now(), 'TEST')",
            )
            .bind(Uuid::now_v7())
            .bind(org)
            .bind(main)
            .bind(code)
            .bind(amount)
            .execute(&pool)
            .await
            .expect("receipt");
        }
    };
    arrive("QADELV0001", "640.00").await;
    let waiting = f.get(&f.seller, "/api/v1/payments/waiting").await;
    let first = &waiting[0];
    assert_eq!(first["one_click"], a["id"], "{waiting}");
    let confirm = |k: &'static str, receipt: Value, order: &Value, end: Option<&str>| {
        let path = format!(
            "/api/v1/payments/waiting/{}/confirm",
            receipt.as_str().unwrap()
        );
        let body = json!({"order_id": order["id"], "customer_code_end": end});
        let token = f.seller.token.clone();
        let app = f.w.app.clone();
        async move {
            Call::post(path)
                .token(&token)
                .idempotency(k)
                .json(body)
                .send(&app)
                .await
        }
    };
    let (s, paid) = confirm("confirm-a", first["receipt_id"].clone(), &a, None).await;
    assert_eq!(s, StatusCode::OK, "{paid}");
    assert_eq!(paid["result"], "paid");
    let (_, shown) = page(token.clone()).await;
    assert_eq!(pay(&shown)[0], ("paid".to_owned(), String::new()));
    assert_eq!(pay(&shown)[1], ("on_credit".to_owned(), String::new()));

    // 320 arrives: B and D both wait for 320, so the customer's code decides.
    arrive("QADELV0002", "320.00").await;
    let waiting = f.get(&f.seller, "/api/v1/payments/waiting").await;
    let second = &waiting[0];
    assert_eq!(
        (&second["needs_customer_code"], &second["one_click"]),
        (&json!(true), &Value::Null),
        "{waiting}"
    );
    let (_, needs) = confirm("confirm-b0", second["receipt_id"].clone(), &b, None).await;
    assert_eq!(needs["code"], "CUSTOMER_CODE_NEEDED", "{needs}");
    let (s, _) = confirm("confirm-b1", second["receipt_id"].clone(), &b, Some("9999")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let end: String =
        sqlx::query_scalar("SELECT right(code, 4) FROM customers WHERE id = $1::uuid")
            .bind(&f.customer)
            .fetch_one(&f.w.pool)
            .await
            .expect("code");
    let (s, paid) = confirm("confirm-b", second["receipt_id"].clone(), &b, Some(&end)).await;
    assert_eq!(s, StatusCode::OK, "{paid}");

    // A is paid: delivered. D is not: refused until the driver's collection is recorded.
    let (s, run) = f
        .outcome(
            "stop-1",
            &run,
            1,
            json!({"status": "delivered", "received_by": "Example Receiver"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{run}");
    let (s, refused) = f
        .outcome(
            "stop-3-unpaid",
            &run,
            3,
            json!({"status": "delivered", "received_by": "Example Receiver"}),
        )
        .await;
    assert_eq!(
        (s, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("NOT_PAID")),
        "{refused}"
    );
    let (s, run) = f
        .outcome(
            "stop-3",
            &run,
            3,
            json!({"status": "delivered", "received_by": "Example Receiver",
                   "collected": {"method": "cash", "amount": "300.00"}}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{run}");
    let (s, run) = f
        .outcome(
            "stop-2",
            &run,
            2,
            json!({"status": "delivered", "received_by": "Example Receiver"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{run}");

    // The driver handed in 20 short, shown the same day.
    let cash = f.get(&f.packer, &format!("{RUNS}/{}/cash", id(&run))).await;
    assert_eq!(
        (
            &cash["expected"],
            &cash["collected_cash"],
            &cash["difference"],
            &cash["short"]
        ),
        (
            &json!("320.00"),
            &json!("300.00"),
            &json!("-20.00"),
            &json!(true)
        ),
        "{cash}"
    );
    let day = f.get(&f.finance, "/api/v1/finance/day").await;
    assert_eq!(day["runs"][0]["short"], true, "{day}");
    assert_eq!(day["releases"][0]["kind"], "deliver_on_credit", "{day}");
    let to_invoice: Vec<&Value> = day["to_invoice"]
        .as_array()
        .expect("to invoice")
        .iter()
        .map(|o| &o["order_id"])
        .collect();
    assert_eq!(
        to_invoice,
        [&a["id"], &b["id"]],
        "paid and delivered, not D"
    );
    // The run is finished: the link shows nothing.
    assert_eq!(page(token).await.0, StatusCode::NOT_FOUND);
}
