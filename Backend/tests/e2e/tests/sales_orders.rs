//! Sales orders over HTTP (plan `sales-orders`, phase 2): drafts with a live preview,
//! confirmation that freezes prices and reserves stock earliest expiry first, exceptions
//! decided by a second person (price, credit, licence), cancellation that releases exactly what
//! was held, backorders allocated by staff, a retried confirmation, two confirmations racing for
//! the last units, and the customer's open orders.
//!
//! Fixtures are synthetic ("Synthorder"); prices, costs and limits are test values.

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
const CHANGES: &str = "/api/v1/price-changes";
const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";

fn id(v: &Value) -> String {
    v["id"].as_str().expect("id").to_owned()
}

fn version(v: &Value) -> i64 {
    v["version"].as_i64().expect("version")
}

struct Counter {
    w: World,
    /// Counted in tablets, sold by the box of 100 and the strip of 10.
    sku: Uuid,
    store: LocationId,
    customer: String,
    /// sales_clerk at MAIN: writes and confirms orders.
    seller: TestUser,
    /// another sales_clerk at MAIN.
    seller2: TestUser,
    /// sales_supervisor at MAIN: price overrides only (BD-06).
    supervisor: TestUser,
    /// branch_manager at MAIN: credit and licence exceptions.
    head: TestUser,
    finance: TestUser,
    director: TestUser,
    /// warehouse_operator at MAIN: reads no sales order.
    outsider: TestUser,
    /// receiving_clerk at MAIN (posts receipts).
    clerk: Principal,
}

impl Counter {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let cat = Catalogue::new(&w).await;
        let mf = cat
            .approved("manufacturers", json!({"name": "Synthorder Maker Ltd"}))
            .await;
        let product = cat
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthorder"}),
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
        let org = w.org.id.as_uuid();
        let store_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
             VALUES ($1, $2, $3, 'MAIN.SO-STORE', 'MAIN.SO-STORE', 'store')",
        )
        .bind(store_id)
        .bind(org)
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
        Self {
            sku: id(&sku).parse().expect("uuid"),
            store: LocationId::from_uuid(store_id),
            customer: id(&customer),
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
            seller2: w
                .user("seller2@example.test", &["sales_clerk"], &main)
                .await,
            supervisor: w
                .user("sup@example.test", &["sales_supervisor"], &main)
                .await,
            finance: w
                .user("fin@example.test", &["finance_officer"], &main)
                .await,
            outsider: w
                .user("wh@example.test", &["warehouse_operator"], &main)
                .await,
            director: w
                .user(
                    "dir@example.test",
                    &["director"],
                    &[w.main.id, w.br_a.id, w.br_b.id],
                )
                .await,
            head,
            clerk,
            w,
        }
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

    /// Pricing settings (BD-04), a cost of 2.48 a tablet, and the organization list at
    /// 320.00 a box and 34.00 a strip.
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
        let (s, change) = self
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
        let mut change = change;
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

    /// Base units reserved for orders (active claims) of the SKU.
    async fn reserved(&self) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(base_quantity - consumed_quantity), 0)::bigint
             FROM stock_reservations WHERE sku_id = $1 AND status = 'active'",
        )
        .bind(self.sku)
        .fetch_one(&self.w.pool)
        .await
        .expect("reserved")
    }

    fn draft(&self, lines: Value) -> Value {
        json!({"customer_id": self.customer, "site_id": self.w.main.id, "channel": "phone",
               "source_reference": "0700 000 000", "fulfilment": "delivery", "lines": lines})
    }

    async fn create(&self, user: &TestUser, key: &str, lines: Value) -> Value {
        let (s, o) = self.post(user, ORDERS, key, self.draft(lines)).await;
        assert_eq!(s, StatusCode::CREATED, "{o}");
        o
    }

    async fn confirm(
        &self,
        user: &TestUser,
        order: &Value,
        key: &str,
        extra: Value,
    ) -> (StatusCode, Value) {
        let mut body = json!({"expected_version": version(order)});
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
            b.extend(e.clone());
        }
        self.post(user, &format!("{ORDERS}/{}/confirm", id(order)), key, body)
            .await
    }

    async fn decide(
        &self,
        user: &TestUser,
        order: &Value,
        n: usize,
        decision: &str,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        let exception = order["exceptions"][n]["id"].as_str().expect("exception");
        self.post(
            user,
            &format!("{ORDERS}/{}/exceptions/{exception}/decision", id(order)),
            &format!("decide-{exception}-{}", user.email),
            json!({"expected_version": version(order), "decision": decision, "comment": comment}),
        )
        .await
    }

    /// Sets the credit limit through an approved request (finance asks, the director approves).
    async fn limit(&self, amount: &str) {
        let (s, request) = self
            .post(
                &self.finance,
                &format!("/api/v1/customers/{}/credit-limit-requests", self.customer),
                &format!("limit-{amount}"),
                json!({"requested_limit": amount, "reason": "Pays within terms"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{request}");
        let (s, body) = Call::post(format!(
            "/api/v1/credit-limit-requests/{}/approve",
            id(&request)
        ))
        .token(&self.director.token)
        .json(json!({"expected_version": version(&request)}))
        .send(&self.w.app)
        .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }

    async fn customer_version(&self) -> i64 {
        self.get(&self.head, &format!("/api/v1/customers/{}", self.customer))
            .await["version"]
            .as_i64()
            .expect("version")
    }

    async fn set_status(&self, user: &TestUser, status: &str) {
        let v = self.customer_version().await;
        let (s, body) = self
            .post(
                user,
                &format!("/api/v1/customers/{}/status", self.customer),
                &format!("status-{status}-{v}"),
                json!({"expected_version": v, "status": status, "reason": "Overdue 41 days"}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_draft_confirms_at_frozen_prices_and_reserves_earliest_expiry_first(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LATE-1", "2031-06-30", 3).await;
    c.receive("SOON-1", "2030-01-31", 2).await;

    let o = c
        .create(
            &c.seller,
            "draft-1",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 3}]),
        )
        .await;
    assert_eq!(o["reference"], "SO-00001");
    assert_eq!(o["status"], "draft");
    assert_eq!(o["delivery"]["label"], "Shop");
    // The quotation view: today's price, what would be reserved, no exception.
    let preview = &o["preview"];
    assert_eq!(preview["lines"][0]["unit_price"], "320.00");
    assert_eq!(preview["lines"][0]["source"], "organization");
    assert_eq!(preview["lines"][0]["would_reserve"], 3);
    assert_eq!(
        preview["lines"][0]["minimum_price"],
        Value::Null,
        "no cost for a clerk"
    );
    assert_eq!(preview["total"], "960.00");
    assert_eq!(preview["credit"], Value::Null, "no limit: cash");
    assert_eq!(preview["exceptions"], json!([]));

    // A unit with no price at the customer's level is not refused in a draft, but the
    // preview says so.
    let (s, edited) = Call::put(format!("{ORDERS}/{}", id(&o)))
        .token(&c.seller.token)
        .idempotency("edit-1")
        .json({
            let mut d = c.draft(json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 3},
                                       {"sku_id": c.sku, "unit_code": "strip", "quantity": 2}]));
            d["expected_version"] = json!(version(&o));
            d
        })
        .send(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{edited}");
    assert_eq!(edited["preview"]["lines"][1]["unit_price"], "34.00");

    // A stale edit is refused.
    let (s, body) = Call::put(format!("{ORDERS}/{}", id(&o)))
        .token(&c.seller.token)
        .idempotency("edit-stale")
        .json({
            let mut d = c.draft(json!([]));
            d["expected_version"] = json!(version(&o));
            d
        })
        .send(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    let (s, confirmed) = c.confirm(&c.seller, &edited, "confirm-1", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["status"], "confirmed");
    assert_eq!(confirmed["lines"][0]["unit_price"], "320.00");
    assert_eq!(confirmed["lines"][0]["reserved_quantity"], 3);
    assert_eq!(confirmed["lines"][1]["reserved_quantity"], 2);
    assert_eq!(confirmed["total"], "1028.00");
    assert_eq!(c.reserved().await, 320);
    // Earliest expiry first: both SOON boxes are held before the LATE stock.
    let soon: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(r.base_quantity), 0)::bigint FROM stock_reservations r
         JOIN batches b ON b.id = r.batch_id WHERE b.lot_number = 'SOON-1' AND r.status = 'active'",
    )
    .fetch_one(&c.w.pool)
    .await
    .expect("soon");
    assert_eq!(soon, 200);
    // The order shows the batches each line holds, earliest expiry first.
    let batches = &confirmed["lines"][0]["batches"];
    assert_eq!(batches[0]["lot_number"], "SOON-1", "{batches}");
    assert_eq!(batches[0]["base_quantity"], 200);
    let held: i64 = confirmed["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .flat_map(|l| l["batches"].as_array().cloned().unwrap_or_default())
        .map(|b| b["base_quantity"].as_i64().expect("quantity"))
        .sum();
    assert_eq!(held, 320);

    // A retry with the same key returns the same order; it reserves nothing more.
    let (s, again) = c.confirm(&c.seller, &edited, "confirm-1", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["version"], confirmed["version"]);
    assert_eq!(c.reserved().await, 320);

    // Rule 8: a confirmed order is never edited.
    let (s, _) = Call::put(format!("{ORDERS}/{}", id(&o)))
        .token(&c.seller.token)
        .idempotency("edit-confirmed")
        .json({
            let mut d = c.draft(json!([]));
            d["expected_version"] = confirmed["version"].clone();
            d
        })
        .send(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT);

    // Rule 9: the open order counts on the customer's credit.
    let summary = c
        .get(
            &c.seller,
            &format!("/api/v1/customers/{}/summary", c.customer),
        )
        .await;
    assert_eq!(summary["credit"]["open_orders"], "1028.00", "{summary}");

    // Cancelling what is left of line 2 releases exactly its 20 tablets.
    let (s, cancelled) = c
        .post(
            &c.seller,
            &format!("{ORDERS}/{}/cancel", id(&o)),
            "cancel-line-2",
            json!({"expected_version": version(&confirmed), "line_no": 2,
                   "reason": "Customer no longer needs strips"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "confirmed");
    assert_eq!(cancelled["lines"][1]["cancelled_quantity"], 2);
    assert_eq!(cancelled["total"], "960.00");
    assert_eq!(c.reserved().await, 300);

    // The list shows it, with filters.
    let list = c
        .get(
            &c.seller,
            &format!("{ORDERS}?status=confirmed&mine=true&channel=phone"),
        )
        .await;
    assert_eq!(list["items"].as_array().expect("items").len(), 1);
    assert_eq!(list["items"][0]["total"], "960.00");
    let none = c.get(&c.seller2, &format!("{ORDERS}?mine=true")).await;
    assert_eq!(none["items"], json!([]));

    // Cancelling the order releases the rest.
    let (s, gone) = c
        .post(
            &c.seller,
            &format!("{ORDERS}/{}/cancel", id(&o)),
            "cancel-all",
            json!({"expected_version": version(&cancelled), "reason": "Ordered elsewhere"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{gone}");
    assert_eq!(gone["status"], "cancelled");
    assert_eq!(c.reserved().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_unit_without_a_price_cannot_be_confirmed(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.receive("LOT-1", "2031-06-30", 1).await;
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    assert_eq!(o["preview"]["blockers"], json!(["NO_PRICE"]));
    let (s, body) = c.confirm(&c.seller, &o, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "NO_PRICE");
    assert_eq!(c.reserved().await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn short_lines_backorder_and_staff_allocate_when_stock_arrives(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LOT-1", "2031-06-30", 1).await;
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 3, "if_short": "backorder"},
                   {"sku_id": c.sku, "unit_code": "strip", "quantity": 4, "if_short": "cancel"}]),
        )
        .await;
    let (s, confirmed) = c.confirm(&c.seller, &o, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["status"], "confirmed");
    assert_eq!(confirmed["lines"][0]["reserved_quantity"], 1);
    assert_eq!(confirmed["lines"][0]["backordered_quantity"], 2);
    // The box took the only 100 tablets: the strips were cancelled as the line said.
    assert_eq!(confirmed["lines"][1]["cancelled_quantity"], 4);
    assert_eq!(c.reserved().await, 100);

    let list = c.get(&c.seller, &format!("{ORDERS}/backorders")).await;
    assert_eq!(list.as_array().expect("rows").len(), 1);
    assert_eq!(list[0]["backordered_quantity"], 2);
    assert_eq!(list[0]["available_units"], 0);

    // Nothing reserves on its own; allocating with no free stock is refused.
    let path = format!("{ORDERS}/{}/lines/1/allocate", id(&o));
    let (s, body) = c
        .post(
            &c.seller,
            &path,
            "allocate-0",
            json!({"expected_version": version(&confirmed)}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "INSUFFICIENT_STOCK");

    c.receive("LOT-2", "2031-09-30", 1).await;
    assert_eq!(
        c.reserved().await,
        100,
        "a receipt reserves nothing by itself"
    );
    let list = c.get(&c.seller, &format!("{ORDERS}/backorders")).await;
    assert_eq!(list[0]["available_units"], 1);
    let (s, allocated) = c
        .post(
            &c.seller,
            &path,
            "allocate-1",
            json!({"expected_version": version(&confirmed)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{allocated}");
    assert_eq!(allocated["lines"][0]["reserved_quantity"], 2);
    assert_eq!(allocated["lines"][0]["backordered_quantity"], 1);
    assert_eq!(c.reserved().await, 200);
}

#[sqlx::test(migrations = "../../migrations")]
async fn over_the_limit_waits_for_the_head_of_branch_never_the_maker(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.limit("500").await;
    c.receive("LOT-1", "2031-06-30", 5).await;
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 2}]),
        )
        .await;
    assert_eq!(o["preview"]["credit"]["over_limit"], true);
    assert_eq!(o["preview"]["credit"]["used_after"], "640.00");
    assert_eq!(o["preview"]["exceptions"], json!(["credit"]));

    // Without a reason it is refused, and nothing stays reserved.
    let (s, body) = c
        .confirm(&c.seller, &o, "confirm-no-reason", json!({}))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["details"]["fields"][0]["field"], "credit_reason",
        "{body}"
    );
    assert_eq!(c.reserved().await, 0);

    let (s, waiting) = c
        .confirm(
            &c.seller,
            &o,
            "confirm",
            json!({"credit_reason": "Pays on Friday"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    assert_eq!(waiting["status"], "awaiting_approval");
    assert!(waiting["hold_expires_at"].is_string());
    assert_eq!(waiting["exceptions"][0]["kind"], "credit");
    assert_eq!(waiting["exceptions"][0]["detail"]["over_by"], "140.00");
    assert_eq!(c.reserved().await, 200, "held for 4 hours while it waits");
    let expires: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM stock_reservations WHERE status = 'active' AND expires_at IS NOT NULL",
    )
    .fetch_one(&c.w.pool)
    .await
    .expect("held");
    assert!(expires > 0);

    // A sales supervisor approves prices only (BD-06); the maker never approves.
    let (s, _) = c
        .decide(&c.supervisor, &waiting, 0, "approve", Some("ok"))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = c
        .decide(&c.seller, &waiting, 0, "approve", Some("mine"))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // The head of branch's queue lists it.
    let tasks = c.get(&c.head, "/api/v1/my-tasks").await;
    let task = tasks["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|t| t["type"] == "sales_order")
        .cloned()
        .expect("sales order task");
    assert_eq!(task["collection"], "credit");
    // A credit approval needs a comment.
    let (s, _) = c.decide(&c.head, &waiting, 0, "approve", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, approved) = c
        .decide(
            &c.head,
            &waiting,
            0,
            "approve",
            Some("Known customer, pays Fridays"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "confirmed");
    let timed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM stock_reservations WHERE status = 'active' AND expires_at IS NOT NULL",
    )
    .fetch_one(&c.w.pool)
    .await
    .expect("held");
    assert_eq!(
        timed, 0,
        "a confirmed order holds until picked or cancelled"
    );
    assert_eq!(c.reserved().await, 200);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_maker_cannot_approve_and_the_director_may_decide_credit(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.limit("100").await;
    c.receive("LOT-1", "2031-06-30", 1).await;
    // The head writes and confirms the order: someone else decides it.
    let o = c
        .create(
            &c.head,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let (s, waiting) = c
        .confirm(
            &c.head,
            &o,
            "confirm",
            json!({"credit_reason": "Large first order"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    let (s, body) = c
        .decide(&c.head, &waiting, 0, "approve", Some("mine"))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "SELF_APPROVAL");
    let (s, approved) = c
        .decide(
            &c.director,
            &waiting,
            0,
            "approve",
            Some("Approved by the director"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "confirmed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_price_set_by_hand_needs_approval_and_a_rejection_returns_the_draft(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LOT-1", "2031-06-30", 2).await;
    // An override needs a reason.
    let (s, body) = c
        .post(
            &c.seller,
            ORDERS,
            "draft-no-reason",
            c.draft(json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 2,
                            "override_price": "250"}])),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 2,
                    "override_price": "250", "override_reason": "Matching a competitor"}]),
        )
        .await;
    assert_eq!(o["preview"]["lines"][0]["below_minimum"], true);
    let (s, waiting) = c.confirm(&c.seller, &o, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    assert_eq!(waiting["status"], "awaiting_approval");
    assert_eq!(waiting["exceptions"][0]["kind"], "price");
    assert_eq!(waiting["exceptions"][0]["reason"], "Matching a competitor");
    assert_eq!(waiting["lines"][0]["unit_price"], "250.00");
    assert_eq!(c.reserved().await, 200);

    // Another clerk may not decide it; a rejection needs a comment.
    let (s, _) = c.decide(&c.seller2, &waiting, 0, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = c.decide(&c.supervisor, &waiting, 0, "reject", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, draft) = c
        .decide(
            &c.supervisor,
            &waiting,
            0,
            "reject",
            Some("Below our minimum"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{draft}");
    assert_eq!(draft["status"], "draft");
    assert_eq!(draft["lines"][0]["unit_price"], Value::Null);
    assert_eq!(draft["exceptions"][0]["status"], "rejected");
    assert_eq!(c.reserved().await, 0, "the rejection released the stock");
}

#[sqlx::test(migrations = "../../migrations")]
async fn held_blocked_and_licence_expired_customers_are_refused_as_rule_5_says(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LOT-1", "2031-06-30", 2).await;
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;

    // On hold: drafts allowed, confirmation refused.
    c.set_status(&c.finance, "on_hold").await;
    let held = c.create(&c.seller, "draft-held", json!([])).await;
    assert_eq!(held["status"], "draft");
    let (s, body) = c.confirm(&c.seller, &o, "confirm-held", json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "CUSTOMER_ON_HOLD");

    // Blocked: no new orders.
    c.set_status(&c.director, "blocked").await;
    let (s, body) = c
        .post(&c.seller, ORDERS, "draft-blocked", c.draft(json!([])))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "CUSTOMER_BLOCKED");
    c.set_status(&c.director, "active").await;

    // Licence expired: a head of branch must let it go ahead, with a reason.
    sqlx::query("UPDATE customers SET ppb_licence_expires_on = current_date - 3 WHERE id = $1")
        .bind(c.customer.parse::<Uuid>().expect("uuid"))
        .execute(&c.w.pool)
        .await
        .expect("licence");
    let (s, body) = c.confirm(&c.seller, &o, "confirm-licence", json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "licence_reason");
    let (s, waiting) = c
        .confirm(
            &c.seller,
            &o,
            "confirm-licence-2",
            json!({"licence_reason": "Renewal receipt seen"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    assert_eq!(waiting["exceptions"][0]["kind"], "licence");
    // A supervisor does not override a licence; the head does.
    let (s, _) = c
        .decide(&c.supervisor, &waiting, 0, "approve", Some("ok"))
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, ok) = c
        .decide(
            &c.head,
            &waiting,
            0,
            "approve",
            Some("Renewal receipt on file"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{ok}");
    assert_eq!(ok["status"], "confirmed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_awaiting_hold_extends_and_once_run_out_the_order_is_confirmed_again(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.limit("100").await;
    c.receive("LOT-1", "2031-06-30", 1).await;
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let (_, waiting) = c
        .confirm(
            &c.seller,
            &o,
            "confirm",
            json!({"credit_reason": "First order"}),
        )
        .await;
    let (s, extended) = c
        .post(
            &c.seller,
            &format!("{ORDERS}/{}/extend-hold", id(&o)),
            "extend",
            json!({"expected_version": version(&waiting)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{extended}");
    assert!(extended["hold_expires_at"].as_str() >= waiting["hold_expires_at"].as_str());

    // The hold runs out (the job lets the stock go).
    sqlx::query(
        "UPDATE sales_orders SET hold_expires_at = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(id(&o).parse::<Uuid>().expect("uuid"))
    .execute(&c.w.pool)
    .await
    .expect("expire order");
    sqlx::query(
        "UPDATE stock_reservations SET status = 'expired', released_at = now(),
             release_reason = 'the hold ran out' WHERE status = 'active'",
    )
    .execute(&c.w.pool)
    .await
    .expect("expire stock");
    let expired = c.get(&c.seller, &format!("{ORDERS}/{}", id(&o))).await;
    assert_eq!(expired["hold_expired"], true);
    let (s, body) = c.decide(&c.head, &expired, 0, "approve", Some("ok")).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "HOLD_EXPIRED");

    // Confirmed again: the old exception is set aside and a new one asked for.
    let (s, again) = c
        .confirm(
            &c.seller,
            &expired,
            "confirm-again",
            json!({"credit_reason": "First order"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["status"], "awaiting_approval");
    assert_eq!(again["exceptions"][0]["status"], "void");
    assert_eq!(again["exceptions"][1]["status"], "pending");
    assert_eq!(c.reserved().await, 100);
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_confirmations_never_reserve_more_than_there_is(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LOT-1", "2031-06-30", 1).await;
    let a = c
        .create(
            &c.seller,
            "draft-a",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let b = c
        .create(
            &c.seller2,
            "draft-b",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let (ra, rb) = tokio::join!(
        c.confirm(&c.seller, &a, "confirm-a", json!({})),
        c.confirm(&c.seller2, &b, "confirm-b", json!({}))
    );
    assert_eq!(ra.0, StatusCode::OK, "{}", ra.1);
    assert_eq!(rb.0, StatusCode::OK, "{}", rb.1);
    let reserved: i64 = [&ra.1, &rb.1]
        .iter()
        .map(|o| {
            o["lines"][0]["reserved_quantity"]
                .as_i64()
                .expect("reserved")
        })
        .sum();
    let backordered: i64 = [&ra.1, &rb.1]
        .iter()
        .map(|o| {
            o["lines"][0]["backordered_quantity"]
                .as_i64()
                .expect("backordered")
        })
        .sum();
    assert_eq!((reserved, backordered), (1, 1));
    assert_eq!(c.reserved().await, 100);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_approval_or_extension_after_the_stock_was_let_go_is_refused(pool: PgPool) {
    // The expiry job let the stock go between the approver's start and their update (review
    // 2026-12-09): the order's own hold time has not passed, but nothing is held any more.
    let c = Counter::new(pool).await;
    c.prices().await;
    c.limit("100").await;
    c.receive("LOT-1", "2031-06-30", 1).await;
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let (_, waiting) = c
        .confirm(
            &c.seller,
            &o,
            "confirm",
            json!({"credit_reason": "First order"}),
        )
        .await;
    assert_eq!(waiting["status"], "awaiting_approval");
    sqlx::query(
        "UPDATE stock_reservations SET status = 'expired', released_at = now(),
             release_reason = 'the hold ran out' WHERE status = 'active'",
    )
    .execute(&c.w.pool)
    .await
    .expect("expire stock");

    let (s, body) = c.decide(&c.head, &waiting, 0, "approve", Some("ok")).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "HOLD_EXPIRED");
    let (s, body) = c
        .post(
            &c.seller,
            &format!("{ORDERS}/{}/extend-hold", id(&o)),
            "extend",
            json!({"expected_version": version(&waiting)}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "HOLD_EXPIRED");
    let after = c.get(&c.seller, &format!("{ORDERS}/{}", id(&o))).await;
    assert_eq!(after["status"], "awaiting_approval");
    assert_eq!(after["version"], waiting["version"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn retries_replay_even_after_the_order_or_customer_moved_on(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;

    // A confirmation that cancelled the order (nothing in stock, short lines cancelled).
    let o = c
        .create(
            &c.seller,
            "draft-empty",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1, "if_short": "cancel"}]),
        )
        .await;
    let (s, first) = c.confirm(&c.seller, &o, "confirm-empty", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{first}");
    assert_eq!(first["status"], "cancelled");
    let (s, again) = c.confirm(&c.seller, &o, "confirm-empty", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["version"], first["version"]);

    // An approval retried after the customer was put on hold.
    c.limit("100").await;
    c.receive("LOT-1", "2031-06-30", 1).await;
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    let (_, waiting) = c
        .confirm(
            &c.seller,
            &o,
            "confirm",
            json!({"credit_reason": "First order"}),
        )
        .await;
    let (s, confirmed) = c
        .decide(&c.head, &waiting, 0, "approve", Some("Pays well"))
        .await;
    assert_eq!(s, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["status"], "confirmed");
    c.set_status(&c.head, "on_hold").await;
    let (s, replayed) = c
        .decide(&c.head, &waiting, 0, "approve", Some("Pays well"))
        .await;
    assert_eq!(s, StatusCode::OK, "{replayed}");
    assert_eq!(replayed["version"], confirmed["version"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn cancelling_the_line_that_waits_for_a_price_confirms_the_rest(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LOT-1", "2031-06-30", 2).await;
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1},
                   {"sku_id": c.sku, "unit_code": "strip", "quantity": 1,
                    "override_price": "1", "override_reason": "Sample"}]),
        )
        .await;
    let (s, waiting) = c.confirm(&c.seller, &o, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    assert_eq!(waiting["status"], "awaiting_approval");
    assert_eq!(waiting["exceptions"][0]["kind"], "price");
    assert_eq!(c.reserved().await, 110);
    let (s, after) = c
        .post(
            &c.seller,
            &format!("{ORDERS}/{}/cancel", id(&o)),
            "cancel-line",
            json!({"expected_version": version(&waiting), "line_no": 2,
                   "reason": "Customer dropped the sample"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{after}");
    assert_eq!(after["status"], "confirmed");
    assert_eq!(after["exceptions"][0]["status"], "void");
    assert_eq!(after["hold_expires_at"], Value::Null);
    assert_eq!(c.reserved().await, 100);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_retail_outlet_buys_general_sale_products_only_and_has_no_licence_block(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LOT-1", "2031-06-30", 2).await;
    let customer = c.customer.parse::<Uuid>().expect("uuid");
    // A retail outlet with an old licence date on file: no licence block applies to it.
    sqlx::query(
        "UPDATE customers SET customer_type = 'retail_outlet',
             ppb_licence_expires_on = current_date - 3 WHERE id = $1",
    )
    .bind(customer)
    .execute(&c.w.pool)
    .await
    .expect("retail outlet");
    let o = c
        .create(
            &c.seller,
            "draft",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    assert_eq!(o["preview"]["blockers"], json!(["NOT_GENERAL_SALE"]));
    assert_eq!(o["preview"]["lines"][0]["not_general_sale"], json!(true));
    assert_eq!(o["preview"]["exceptions"], json!([]));
    let (s, body) = c.confirm(&c.seller, &o, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "NOT_GENERAL_SALE");
    assert_eq!(c.reserved().await, 0);

    // Flagged general sale, the same order confirms without a licence exception.
    sqlx::query(
        "INSERT INTO product_profiles
             (organization_id, product_id, general_sale, version, updated_by)
         SELECT s.organization_id, s.product_id, true, 1, cu.created_by
         FROM skus s, customers cu WHERE s.id = $1 AND cu.id = $2
         ON CONFLICT (organization_id, product_id) DO UPDATE SET general_sale = true",
    )
    .bind(c.sku)
    .bind(customer)
    .execute(&c.w.pool)
    .await
    .expect("general sale");
    let (s, ok) = c.confirm(&c.seller, &o, "confirm-2", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{ok}");
    assert_eq!(ok["status"], "confirmed");
    assert_eq!(ok["exceptions"], json!([]));
}

/// A PNG's first bytes and `n`, so each file is its own.
fn png(n: u8) -> Vec<u8> {
    let mut b = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    b.extend_from_slice(&[n; 16]);
    b
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_email_order_keeps_its_provenance_files_and_history(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LOT-P", "2031-06-30", 5).await;
    let head = c.head.user_id(&c.w.app).await;
    let seller = c.seller.user_id(&c.w.app).await;
    let seller2 = c.seller2.user_id(&c.w.app).await;
    let finance = c.finance.user_id(&c.w.app).await;
    let mut body = c.draft(json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]));
    body["channel"] = json!("email");
    body["source_reference"] = json!("EMAIL-01862");
    body["source_subject"] = json!("Stock order request");
    body["customer_po"] = json!("PO-2026-084");
    body["received_by"] = json!(head);

    // The salesperson takes orders at the site; finance does not.
    body["salesperson_id"] = json!(finance);
    let (s, refused) = c.post(&c.seller, ORDERS, "email-bad", body.clone()).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["details"]["fields"][0]["field"], "salesperson_id");
    let mut long = body.clone();
    long["salesperson_id"] = json!(seller2);
    long["customer_po"] = json!("P".repeat(101));
    let (s, refused) = c.post(&c.seller, ORDERS, "email-long", long).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(refused["details"]["fields"][0]["field"], "customer_po");

    body["salesperson_id"] = json!(seller2);
    let (s, o) = c.post(&c.seller, ORDERS, "email-1", body).await;
    assert_eq!(s, StatusCode::CREATED, "{o}");
    assert_eq!(o["source_subject"], "Stock order request");
    assert_eq!(o["customer_po"], "PO-2026-084");
    assert_eq!(o["received_by"], json!(head));
    assert_eq!(o["received_by_name"], "Test User");
    assert_eq!(o["salesperson_id"], json!(seller2));
    assert_eq!(o["created_by"], json!(seller));
    assert_eq!(o["attachments"], json!([]));
    assert_eq!(o["calls"], json!([]));
    assert_eq!(o["can_attach"], true);
    assert_eq!(o["can_change_delivery"], false, "a draft is edited instead");

    // Without a salesperson the maker is credited.
    let plain = c
        .create(
            &c.seller,
            "phone-1",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    assert_eq!(plain["salesperson_id"], json!(seller));

    // The list filters by salesperson and by text (code, customer PO).
    let page = c
        .get(&c.head, &format!("{ORDERS}?salesperson_id={seller2}"))
        .await;
    let refs: Vec<&str> = page["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|o| o["reference"].as_str().expect("ref"))
        .collect();
    assert_eq!(refs, ["SO-00001"]);
    assert_eq!(page["items"][0]["customer_po"], "PO-2026-084");
    assert_eq!(page["items"][0]["salesperson_id"], json!(seller2));
    let page = c.get(&c.head, &format!("{ORDERS}?q=po-2026")).await;
    assert_eq!(page["items"].as_array().map(Vec::len), Some(1));
    let page = c.get(&c.head, &format!("{ORDERS}?q=SO-00002")).await;
    assert_eq!(page["items"][0]["reference"], "SO-00002");
    let page = c.get(&c.head, &format!("{ORDERS}?q=example%20pharm")).await;
    assert_eq!(page["items"].as_array().map(Vec::len), Some(2));

    // Files: PDF, PNG, JPEG or WebP read from the bytes, up to 10 MiB, ten per order.
    let files = format!("{ORDERS}/{}/attachments", id(&o));
    fn upload_to<'a>(files: &str, who: &'a TestUser, name: &str, bytes: Vec<u8>) -> Call<'a> {
        Call::post(format!("{files}?file_name={name}"))
            .token(&who.token)
            .bytes("application/octet-stream", &bytes)
    }
    let pdf = b"%PDF-1.7\n% customer PO\n".to_vec();
    let (s, a) = upload_to(&files, &c.seller, "customer-po.pdf", pdf.clone())
        .send(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{a}");
    assert_eq!(a["content_type"], "application/pdf");
    assert_eq!(a["file_name"], "customer-po.pdf");
    assert_eq!(a["uploaded_by_name"], "Test User");
    let (s, dup) = upload_to(&files, &c.seller2, "again.pdf", pdf.clone())
        .send(&c.w.app)
        .await;
    assert_eq!(
        (s, dup["code"].as_str()),
        (StatusCode::CONFLICT, Some("DUPLICATE_ATTACHMENT"))
    );
    let (s, bad) = upload_to(&files, &c.seller, "note.txt", b"hello".to_vec())
        .send(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    let (s, _) = upload_to(
        &files,
        &c.seller,
        "big.pdf",
        vec![b'%'; 10 * 1024 * 1024 + 1],
    )
    .send(&c.w.app)
    .await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
    // The director reads every order but writes none; so does finance, which reads them
    // to confirm pay-first orders are paid.
    let (s, _) = upload_to(&files, &c.director, "x.png", png(200))
        .send(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = upload_to(&files, &c.finance, "x.png", png(201))
        .send(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let mut webp = b"RIFF\x10\x00\x00\x00WEBPVP8 ".to_vec();
    webp.extend_from_slice(&[7; 8]);
    let (s, w) = upload_to(&files, &c.seller, "request.webp", webp)
        .send(&c.w.app)
        .await;
    assert_eq!(
        (s, w["content_type"].as_str()),
        (StatusCode::CREATED, Some("image/webp"))
    );
    for n in 0..8 {
        let (s, body) = upload_to(&files, &c.seller, &format!("page-{n}.png"), png(n))
            .send(&c.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
    }
    let (s, full) = upload_to(&files, &c.seller, "one-more.png", png(99))
        .send(&c.w.app)
        .await;
    assert_eq!(
        (s, full["code"].as_str()),
        (StatusCode::CONFLICT, Some("ATTACHMENT_LIMIT"))
    );
    let now = c.get(&c.director, &format!("{ORDERS}/{}", id(&o))).await;
    assert_eq!(now["attachments"].as_array().map(Vec::len), Some(10));
    assert_eq!(now["attachments"][0]["file_name"], "customer-po.pdf");
    assert_eq!(now["can_attach"], false);

    // Any reader downloads; others are not told it exists.
    let content = format!("{files}/{}/content", id(&a));
    let (s, headers, bytes) = Call::get(&content)
        .token(&c.director.token)
        .send_raw(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/pdf");
    assert_eq!(bytes, pdf);
    let (s, _, _) = Call::get(&content)
        .token(&c.outsider.token)
        .send_raw(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _, _) = Call::get(format!(
        "{ORDERS}/{}/attachments/{}/content",
        id(&plain),
        id(&a)
    ))
    .token(&c.director.token)
    .send_raw(&c.w.app)
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "another order's file");

    // Confirmed: provenance stays as written; the history lists every step in order.
    let (s, confirmed) = c.confirm(&c.seller, &now, "confirm-email", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["customer_po"], "PO-2026-084");
    let events = c.get(&c.head, &format!("{ORDERS}/{}/events", id(&o))).await;
    let items = events["items"].as_array().expect("items");
    let actions: Vec<&str> = items
        .iter()
        .map(|e| e["action"].as_str().expect("action"))
        .collect();
    assert_eq!(actions.first(), Some(&"sales.order.created"));
    assert_eq!(
        actions.last(),
        Some(&"sales.order.confirmed"),
        "{actions:?}"
    );
    assert_eq!(
        actions
            .iter()
            .filter(|a| **a == "sales.order.attachment_added")
            .count(),
        10
    );
    assert_eq!(items[0]["actor_name"], "Test User");
    assert_eq!(items[0]["actor_user_id"], json!(seller));
    let seqs: Vec<i64> = items
        .iter()
        .map(|e| e["seq"].as_i64().expect("seq"))
        .collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{seqs:?}");
    let (s, _) = Call::get(format!("{ORDERS}/{}/events", id(&o)))
        .token(&c.outsider.token)
        .send(&c.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

/// Walkthrough 2026-12-19: a customer on cash terms pays first. Its order holds stock and
/// waits until finance confirms it is paid in full, giving the payment reference; nobody else
/// may. A place typed on the order that the customer did not have is saved to the customer.
#[sqlx::test(migrations = "../../migrations")]
async fn a_pay_first_order_waits_for_finance_and_a_new_place_is_saved(pool: PgPool) {
    let c = Counter::new(pool).await;
    c.prices().await;
    c.receive("LOT-1", "2031-06-30", 5).await;
    // Added the way the order form does: four things, cash terms, no licence.
    let (s, customer) = c
        .post(
            &c.seller,
            "/api/v1/customers",
            "customer-cash",
            json!({
                "name": "Example Cash Chemist", "customer_type": "pharmacy",
                "home_branch_id": c.w.main.id, "price_level": "wholesale",
                "payment_terms": "cash",
                "contacts": [{"name": "Example Cash Chemist", "purpose": "orders",
                              "phone": "0711000222", "is_primary": true}],
                "addresses": [{"label": "Main", "address": "4 Example Lane",
                               "is_default": true}],
            }),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{customer}");
    let draft = |place: &str| {
        json!({"customer_id": id(&customer), "site_id": c.w.main.id, "channel": "phone",
               "fulfilment": "delivery", "delivery_address": place,
               "lines": [{"sku_id": c.sku, "unit_code": "box", "quantity": 2}]})
    };

    // The saved address typed again is that address, not a new one.
    let (s, same) = c
        .post(&c.seller, ORDERS, "draft-same", draft("4 example  LANE"))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{same}");
    assert_eq!(same["delivery"]["label"], "Main");

    let (s, o) = c
        .post(
            &c.seller,
            ORDERS,
            "draft-new",
            draft("Gate 4, Example Market"),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{o}");
    assert_eq!(o["delivery"]["address"], "Gate 4, Example Market");
    assert_eq!(o["delivery"]["label"], "Address 2");
    assert_eq!(o["preview"]["credit"], Value::Null, "no credit test");
    assert_eq!(o["preview"]["exceptions"], json!(["payment"]));

    let (s, waiting) = c.confirm(&c.seller, &o, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    assert_eq!(waiting["status"], "awaiting_approval");
    assert_eq!(waiting["exceptions"][0]["kind"], "payment");
    // 2 boxes at 320.00; the amount due carries the VAT of the day.
    assert_eq!(waiting["exceptions"][0]["detail"]["total"], "640.00");
    assert!(waiting["exceptions"][0]["detail"]["amount_due"].is_string());
    assert_eq!(c.reserved().await, 200, "stock is held while it waits");

    // The new place is the customer's now, beside the first; the default stays.
    let saved = c
        .get(&c.head, &format!("/api/v1/customers/{}", id(&customer)))
        .await;
    let places: Vec<(&str, bool)> = saved["addresses"]
        .as_array()
        .expect("addresses")
        .iter()
        .map(|a| {
            (
                a["address"].as_str().expect("address"),
                a["is_default"].as_bool().expect("default"),
            )
        })
        .collect();
    assert_eq!(
        places,
        [("4 Example Lane", true), ("Gate 4, Example Market", false)]
    );

    // Only finance confirms the payment: not the head of branch, not the director.
    for who in [&c.head, &c.director, &c.supervisor] {
        let (s, body) = c.decide(who, &waiting, 0, "approve", Some("paid")).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{}: {body}", who.email);
    }
    // Finance sees it in My Tasks, and must give the payment reference.
    let tasks = c.get(&c.finance, "/api/v1/my-tasks?type=sales_order").await;
    assert_eq!(tasks["items"].as_array().map(Vec::len), Some(1), "{tasks}");
    assert_eq!(tasks["items"][0]["document_id"], waiting["id"]);
    let waiting = c
        .get(&c.finance, &format!("{ORDERS}/{}", id(&waiting)))
        .await;
    let (s, body) = c.decide(&c.finance, &waiting, 0, "approve", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "comment", "{body}");
    let (s, paid) = c
        .decide(
            &c.finance,
            &waiting,
            0,
            "approve",
            Some("M-Pesa SYN-PAY-0001"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{paid}");
    assert_eq!(paid["status"], "confirmed");
    assert_eq!(paid["exceptions"][0]["status"], "approved");
    assert_eq!(paid["exceptions"][0]["comment"], "M-Pesa SYN-PAY-0001");
    assert_eq!(c.reserved().await, 200, "kept for the warehouse");
    let tasks = c.get(&c.finance, "/api/v1/my-tasks?type=sales_order").await;
    assert_eq!(tasks["items"].as_array().map(Vec::len), Some(0), "{tasks}");

    // A customer on credit terms is not held for payment.
    let credit = c
        .create(
            &c.seller,
            "draft-credit",
            json!([{"sku_id": c.sku, "unit_code": "box", "quantity": 1}]),
        )
        .await;
    assert_eq!(credit["preview"]["exceptions"], json!([]));
}
