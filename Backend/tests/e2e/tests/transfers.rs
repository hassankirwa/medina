//! Stock transfers over HTTP (ADR 0014; plan `branch-pricing` phase 3): a branch requests,
//! the main warehouse approves (a second person) and dispatches from picked batches into
//! transit at a transfer price, the branch receives with short and damaged quantities, the
//! short is settled as found or lost, and the branch's own average cost moves. Also the
//! inventory overview, whose transfer figures need transfers in every state.
//!
//! The product, stock and costs are made up.

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::authenticate;
use medina_application::inventory::post_stock;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{BranchId, LocationId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const TRANSFERS: &str = "/api/v1/transfers";
const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or_default()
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

struct Shop {
    w: World,
    /// Counted in tablets, moved by the box of 100.
    sku: Uuid,
    /// MAIN.SYN-T-1, holding lot SYN-T-1.
    main_store: Uuid,
    /// BR-A.STORE.
    branch_store: Uuid,
    /// finance_officer: proposes the pricing setting.
    finance: TestUser,
    /// director at every site: approves settings and transfers, reads costs.
    director: TestUser,
    /// branch_operator at BR-A: requests and receives.
    operator: TestUser,
    /// warehouse_operator at MAIN: dispatches; no prices.
    dispatcher: TestUser,
    /// branch_manager at MAIN and BR-A: requests and approves, but not their own.
    manager: TestUser,
    /// branch_operator at BR-B only.
    other_branch: TestUser,
    /// receiving_clerk at MAIN: posts the opening stock.
    clerk: TestUser,
}

impl Shop {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let cat = Catalogue::new(&w).await;
        let mf = cat
            .approved("manufacturers", json!({"name": "Synthtransfer Maker Ltd"}))
            .await;
        let product = cat
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthtransfer"}),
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
        let main_store = location(&w, w.main.id, "MAIN.SYN-T-1").await;
        let branch_store = location(&w, w.br_a.id, "BR-A.STORE").await;
        let all = [w.main.id, w.br_a.id, w.br_b.id];
        Self {
            sku: id(&sku).parse().expect("uuid"),
            main_store,
            branch_store,
            finance: w
                .user("fin@example.test", &["finance_officer"], &[w.main.id])
                .await,
            director: w.user("dir@example.test", &["director"], &all).await,
            operator: w
                .user("op@example.test", &["branch_operator"], &[w.br_a.id])
                .await,
            dispatcher: w
                .user("wh@example.test", &["warehouse_operator"], &[w.main.id])
                .await,
            manager: w
                .user(
                    "mgr@example.test",
                    &["branch_manager"],
                    &[w.main.id, w.br_a.id],
                )
                .await,
            other_branch: w
                .user("opb@example.test", &["branch_operator"], &[w.br_b.id])
                .await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &[w.main.id])
                .await,
            w,
        }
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

    async fn ok(&self, user: &TestUser, path: &str) -> Value {
        let (status, body) = self.get(user, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    /// The BD-04 values: 2% transfer markup.
    async fn approve_settings(&self) {
        let (status, p) = self
            .post(
                &self.finance,
                PROPOSALS,
                json!({"value": {"markup_basis": "markup", "min_markup_main_to_branch": "2",
                                 "min_markup_branch_selling": "10", "margin_flag_below": "15",
                                 "rounding": "half_up_whole_shilling"},
                       "comment": "BD-04"}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{p}");
        for (who, step) in [(&self.finance, "submit"), (&self.director, "approve")] {
            let (status, body) = self
                .post(who, &format!("{PROPOSALS}/{}/{step}", id(&p)), json!({}))
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    }

    /// 2.48 a tablet (248 a box), as if received.
    async fn set_cost(&self, average: &str) {
        sqlx::query(
            "INSERT INTO sku_costs (organization_id, sku_id, average_cost, version)
             VALUES ($1, $2, $3::numeric, 1)",
        )
        .bind(self.w.org.id.as_uuid())
        .bind(self.sku)
        .bind(average)
        .execute(&self.w.pool)
        .await
        .expect("cost");
    }

    /// Boxes of lot SYN-T-1 into MAIN.SYN-T-1, as a goods receipt posts them.
    async fn stock(&self, boxes: i64) {
        let clerk = authenticate(
            &verifier(),
            &self.w.directory,
            &self.clerk.token,
            Some(self.w.org.id),
        )
        .await
        .expect("clerk");
        let posting = NewPosting {
            site: self.w.main.id,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            lines: vec![PostingLine {
                location_id: LocationId::from_uuid(self.main_store),
                sku_id: SkuId::from_uuid(self.sku),
                batch: BatchRef::Lot {
                    lot_number: LotNumber::parse("SYN-T-1").expect("lot"),
                    expiry: Expiry::parse("2030-06").expect("expiry"),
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
                user_id: clerk.user_id,
                session_id: None,
            },
            request_id: None,
            idempotency: None,
        };
        post_stock(&self.w.directory, &clerk, &meta, &posting)
            .await
            .expect("stock");
    }

    /// Tablets of the SKU at a site by location kind (`transit` or not) and bucket.
    async fn tablets(&self, site: BranchId, transit: bool, bucket: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(b.quantity), 0)::bigint FROM stock_balances b
             JOIN locations l ON l.id = b.location_id
             WHERE l.branch_id = $1 AND b.sku_id = $2 AND b.bucket = $3::stock_bucket
               AND (l.location_type = 'transit') = $4",
        )
        .bind(site.as_uuid())
        .bind(self.sku)
        .bind(bucket)
        .bind(transit)
        .fetch_one(&self.w.pool)
        .await
        .expect("balance")
    }

    async fn branch_cost(&self) -> Option<String> {
        sqlx::query_scalar(
            "SELECT average_cost::text FROM branch_sku_costs
             WHERE branch_id = $1 AND sku_id = $2",
        )
        .bind(self.w.br_a.id.as_uuid())
        .bind(self.sku)
        .fetch_optional(&self.w.pool)
        .await
        .expect("branch cost")
    }

    /// A draft for `boxes` boxes from MAIN to BR-A, by `who`.
    async fn draft(&self, who: &TestUser, boxes: i64) -> Value {
        let (status, t) = self
            .post(
                who,
                TRANSFERS,
                json!({"from_branch_id": self.w.main.id, "to_branch_id": self.w.br_a.id,
                       "note": "weekly top-up",
                       "lines": [{"sku_id": self.sku, "unit_code": "box", "quantity": boxes}]}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{t}");
        t
    }

    async fn step(
        &self,
        who: &TestUser,
        t: &Value,
        step: &str,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        self.post(
            who,
            &format!("{TRANSFERS}/{}/steps", id(t)),
            json!({"step": step, "expected_version": t["version"], "comment": comment}),
        )
        .await
    }

    /// Drafted and submitted by the branch, approved by the director.
    async fn approved(&self, boxes: i64) -> Value {
        let t = self.draft(&self.operator, boxes).await;
        let (status, t) = self.step(&self.operator, &t, "submit", None).await;
        assert_eq!(status, StatusCode::OK, "{t}");
        let (status, t) = self.step(&self.director, &t, "approve", None).await;
        assert_eq!(status, StatusCode::OK, "{t}");
        t
    }

    async fn dispatch(&self, t: &Value, boxes: i64) -> (StatusCode, Value) {
        // Once nothing is left to pick (a second dispatch), any batch will do.
        let seen = self
            .ok(&self.dispatcher, &format!("{TRANSFERS}/{}", id(t)))
            .await;
        let batch = match &seen["available_stock"][0]["batch_id"] {
            Value::Null => json!(Uuid::nil()),
            b => b.clone(),
        };
        self.post(
            &self.dispatcher,
            &format!("{TRANSFERS}/{}/dispatch", id(t)),
            json!({"expected_version": t["version"], "picks": [
                {"line_no": 1, "batch_id": batch, "location_id": self.main_store,
                 "quantity": boxes}]}),
        )
        .await
    }
}

async fn location(w: &World, site: BranchId, code: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
         VALUES ($1, $2, $3, $4, $4, 'store')",
    )
    .bind(id)
    .bind(w.org.id.as_uuid())
    .bind(site.as_uuid())
    .bind(code)
    .execute(&w.pool)
    .await
    .expect("location");
    id
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_transfer_is_dispatched_received_short_and_damaged_then_found(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    s.stock(3).await;

    // The branch asks for 4 boxes; the warehouse holds 3.
    let t = s.draft(&s.operator, 4).await;
    assert_eq!(t["status"], "draft");
    assert_eq!(t["from_branch"]["code"], "MAIN");
    assert_eq!(t["to_branch"]["code"], "BR-A");
    assert_eq!(t["lines"][0]["base_quantity"], 400);
    assert!(
        t["reference"]
            .as_str()
            .expect("reference")
            .starts_with("TR-")
    );
    let (status, t) = s.step(&s.operator, &t, "submit", None).await;
    assert_eq!(status, StatusCode::OK, "{t}");

    // The branch cannot approve at the main warehouse.
    let (status, body) = s.step(&s.operator, &t, "approve", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, t) = s.step(&s.director, &t, "approve", None).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(t["status"], "approved");

    // Before dispatch finance sees today's prices for the 4 boxes asked for, not yet fixed.
    let quoted = s.ok(&s.director, &format!("{TRANSFERS}/{}", id(&t))).await;
    assert_eq!(quoted["prices_fixed"], false);
    assert_eq!(quoted["transfer_markup"], "2");
    assert_eq!(quoted["lines"][0]["cost_missing"], false);
    assert_eq!(quoted["lines"][0]["transfer_price"], "252.96");
    assert_eq!(quoted["lines"][0]["value"], "1011.84");
    assert_eq!(quoted["lines"][0]["cost_value"], "992.00");
    assert_eq!(
        (&quoted["total_value"], &quoted["total_cost_value"]),
        (&json!("1011.84"), &json!("992.00"))
    );

    // The dispatcher sees the batch to pick from, and no prices.
    let seen = s
        .ok(&s.dispatcher, &format!("{TRANSFERS}/{}", id(&t)))
        .await;
    assert_eq!(seen["costs_visible"], false);
    assert!(seen["lines"][0]["transfer_price"].is_null() && seen["total_value"].is_null());
    assert_eq!(seen["available_stock"][0]["lot_number"], "SYN-T-1");
    assert_eq!(seen["available_stock"][0]["base_quantity"], 300);

    // More than the line, more than is held: both refused.
    let (status, body) = s.dispatch(&t, 5).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["picks"]);
    let (status, body) = s.dispatch(&t, 4).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "INSUFFICIENT_STOCK");
    assert_eq!(s.tablets(s.w.main.id, false, "available").await, 300);

    let (status, t) = s.dispatch(&t, 3).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(t["status"], "dispatched");
    assert_eq!(t["lines"][0]["dispatched"], 3);
    assert!(t["lines"][0]["transfer_price"].is_null());
    assert_eq!(s.tablets(s.w.main.id, false, "available").await, 0);
    assert_eq!(s.tablets(s.w.main.id, true, "available").await, 300);

    // Finance-side readers see the price: 248 a box plus 2%.
    let priced = s.ok(&s.director, &format!("{TRANSFERS}/{}", id(&t))).await;
    assert_eq!(priced["costs_visible"], true);
    assert_eq!(priced["lines"][0]["average_cost"], "2.480000");
    assert_eq!(priced["lines"][0]["transfer_unit_cost"], "2.529600");
    assert_eq!(priced["lines"][0]["transfer_price"], "252.96");
    assert_eq!(priced["lines"][0]["value"], "758.88");
    assert_eq!(priced["total_value"], "758.88");
    assert_eq!(priced["total_cost_value"], "744.00");
    assert_eq!(priced["prices_fixed"], true);
    assert!(priced["transfer_markup"].is_null());

    // A second dispatch of the same transfer is refused.
    let (status, body) = s.dispatch(&t, 1).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "INVALID_STATE");

    // One box arrives good, one damaged, one is short.
    let seen = s.ok(&s.operator, &format!("{TRANSFERS}/{}", id(&t))).await;
    assert_eq!(seen["receiving_locations"][0]["code"], "BR-A.STORE");
    let (status, body) = s
        .post(
            &s.operator,
            &format!("{TRANSFERS}/{}/receive", id(&t)),
            json!({"expected_version": t["version"], "picks": [
                {"line_no": 1, "pick_no": 1, "received": 3, "damaged": 1}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, t) = s
        .post(
            &s.operator,
            &format!("{TRANSFERS}/{}/receive", id(&t)),
            json!({"expected_version": t["version"], "location_id": s.branch_store, "picks": [
                {"line_no": 1, "pick_no": 1, "received": 1, "damaged": 1}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(t["status"], "received");
    assert_eq!(t["open_short"], 1);
    assert_eq!(t["lines"][0]["picks"][0]["open_short"], 1);
    assert_eq!(s.tablets(s.w.br_a.id, false, "available").await, 100);
    assert_eq!(s.tablets(s.w.br_a.id, false, "damaged").await, 100);
    assert_eq!(s.tablets(s.w.main.id, true, "available").await, 100);
    // The branch's first stock: its own average is the transfer cost.
    assert_eq!(s.branch_cost().await.as_deref(), Some("2.529600"));

    let (status, list) = s
        .get(&s.director, &format!("{TRANSFERS}?open_short=true"))
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"].as_array().expect("items").len(), 1);

    // The missing box turns up.
    let (status, t) = s
        .post(
            &s.director,
            &format!("{TRANSFERS}/{}/resolutions", id(&t)),
            json!({"expected_version": t["version"], "line_no": 1, "pick_no": 1,
                   "kind": "found", "quantity": 1, "reason": "left on the van"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(t["open_short"], 0);
    assert_eq!(t["resolutions"][0]["kind"], "found");
    assert_eq!(s.tablets(s.w.br_a.id, false, "available").await, 200);
    assert_eq!(s.tablets(s.w.main.id, true, "available").await, 0);
    assert_eq!(s.branch_cost().await.as_deref(), Some("2.529600"));

    let (status, list) = s
        .get(&s.director, &format!("{TRANSFERS}?open_short=true"))
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list["items"].as_array().expect("items").is_empty());
}

/// The company's view of the SKU: its organization average and every tablet it holds, at
/// every site and in every bucket, transit included.
async fn company_position(s: &Shop) -> (String, i64) {
    let average: String =
        sqlx::query_scalar("SELECT average_cost::text FROM sku_costs WHERE sku_id = $1")
            .bind(s.sku)
            .fetch_one(&s.w.pool)
            .await
            .expect("company average");
    let tablets: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(quantity), 0)::bigint FROM stock_balances
          WHERE organization_id = $1 AND sku_id = $2",
    )
    .bind(s.w.org.id.as_uuid())
    .bind(s.sku)
    .fetch_one(&s.w.pool)
    .await
    .expect("company tablets");
    (average, tablets)
}

// Locks in BD-07/BD-20 before the GS1 restructure (plan.md D5, section 10): a transfer at
// cost plus markup moves only the receiving branch's cost; the company's stock value
// (quantity times one organization average) is the same before, in transit and after.
#[sqlx::test(migrations = "../../migrations")]
async fn a_transfer_never_changes_the_company_stock_value(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    s.stock(3).await;
    let before = company_position(&s).await;
    assert_eq!(before, ("2.480000".to_owned(), 300));

    let t = s.approved(3).await;
    let (status, t) = s.dispatch(&t, 3).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(s.tablets(s.w.main.id, true, "available").await, 300);
    assert_eq!(company_position(&s).await, before, "in transit");

    let (status, t) = s
        .post(
            &s.operator,
            &format!("{TRANSFERS}/{}/receive", id(&t)),
            json!({"expected_version": t["version"], "location_id": s.branch_store, "picks": [
                {"line_no": 1, "pick_no": 1, "received": 3, "damaged": 0}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(s.tablets(s.w.br_a.id, false, "available").await, 300);
    assert_eq!(company_position(&s).await, before, "after receipt");
    // Only the branch's own average carries the 2% markup.
    assert_eq!(s.branch_cost().await.as_deref(), Some("2.529600"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_second_person_decides_and_other_branches_never_see_it(pool: PgPool) {
    let s = Shop::new(pool).await;

    // A branch requester need not name the main warehouse: it is the only sender.
    let (status, own) = s
        .post(
            &s.operator,
            TRANSFERS,
            json!({"to_branch_id": s.w.br_a.id,
                   "lines": [{"sku_id": s.sku, "unit_code": "box", "quantity": 1}]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{own}");
    assert_eq!(own["from_branch"]["code"], "MAIN");

    // The manager may approve transfers, but not one they drafted.
    let t = s.draft(&s.manager, 2).await;
    let (status, t) = s.step(&s.manager, &t, "submit", None).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    let (status, body) = s.step(&s.manager, &t, "approve", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("SELF_APPROVAL"),
        "{body}"
    );

    // Rejecting needs a reason.
    let (status, body) = s.step(&s.director, &t, "reject", None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["comment"]);
    let (status, t) = s
        .step(&s.director, &t, "reject", Some("stock is needed at MAIN"))
        .await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(t["status"], "rejected");
    let (status, body) = s.step(&s.director, &t, "approve", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // Another branch neither reads nor lists it.
    let (status, _) = s
        .get(&s.other_branch, &format!("{TRANSFERS}/{}", id(&t)))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let list = s.ok(&s.other_branch, TRANSFERS).await;
    assert!(list["items"].as_array().expect("items").is_empty());
    let list = s.ok(&s.operator, TRANSFERS).await;
    assert_eq!(list["items"][0]["status"], "rejected");

    // Transfers run from the main warehouse to a branch, never between branches.
    let (status, body) = s
        .post(
            &s.operator,
            TRANSFERS,
            json!({"from_branch_id": s.w.br_b.id, "to_branch_id": s.w.br_a.id,
                   "lines": [{"sku_id": s.sku, "unit_code": "box", "quantity": 1}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["from_branch_id"]);

    // A unit the SKU does not have.
    let (status, body) = s
        .post(
            &s.operator,
            TRANSFERS,
            json!({"from_branch_id": s.w.main.id, "to_branch_id": s.w.br_a.id,
                   "lines": [{"sku_id": s.sku, "unit_code": "crate", "quantity": 1}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["lines[0].unit_code"]);

    // A draft is edited, then frozen once submitted.
    let t = s.draft(&s.operator, 1).await;
    let (status, t) = Call::patch(format!("{TRANSFERS}/{}", id(&t)))
        .token(&s.operator.token)
        .idempotency(&Uuid::new_v4().to_string())
        .json(json!({"expected_version": t["version"], "note": null,
                     "lines": [{"sku_id": s.sku, "unit_code": "box", "quantity": 2}]}))
        .send(&s.w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert!(t["note"].is_null());
    assert_eq!(t["lines"][0]["quantity"], 2);
    let (status, t) = s.step(&s.operator, &t, "submit", None).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    let (status, body) = Call::patch(format!("{TRANSFERS}/{}", id(&t)))
        .token(&s.operator.token)
        .idempotency(&Uuid::new_v4().to_string())
        .json(json!({"expected_version": t["version"], "note": "more"}))
        .send(&s.w.app)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "INVALID_STATE");
}

#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_needs_a_cost_and_a_lost_box_leaves_transit(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.stock(2).await;
    let t = s.approved(2).await;

    // No pricing setting yet, then no cost yet: nothing moves.
    let (status, body) = s.dispatch(&t, 2).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "PRICING_SETTINGS_NOT_APPROVED");
    s.approve_settings().await;
    let (status, body) = s.dispatch(&t, 2).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "NO_COST");
    assert_eq!(s.tablets(s.w.main.id, false, "available").await, 200);
    // Everyone sees the line has no cost before trying; nobody sees a price for it.
    let seen = s
        .ok(&s.dispatcher, &format!("{TRANSFERS}/{}", id(&t)))
        .await;
    assert_eq!(seen["lines"][0]["cost_missing"], true);
    let seen = s.ok(&s.director, &format!("{TRANSFERS}/{}", id(&t))).await;
    assert_eq!(seen["lines"][0]["cost_missing"], true);
    assert!(seen["lines"][0]["transfer_price"].is_null());
    assert!(seen["total_value"].is_null());

    s.set_cost("2.48").await;
    let (status, t) = s.dispatch(&t, 2).await;
    assert_eq!(status, StatusCode::OK, "{t}");

    // The dispatcher may not receive at the branch.
    let (status, body) = s
        .post(
            &s.dispatcher,
            &format!("{TRANSFERS}/{}/receive", id(&t)),
            json!({"expected_version": t["version"], "picks": [
                {"line_no": 1, "pick_no": 1, "received": 1, "damaged": 0}]}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, t) = s
        .post(
            &s.operator,
            &format!("{TRANSFERS}/{}/receive", id(&t)),
            json!({"expected_version": t["version"], "picks": [
                {"line_no": 1, "pick_no": 1, "received": 1, "damaged": 0}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(t["receiving_location_code"], "BR-A.STORE");
    assert_eq!(t["open_short"], 1);

    // Writing off more than is short is refused; the branch cannot write off.
    let resolve = |qty: i64, version: &Value| {
        json!({"expected_version": version, "line_no": 1, "pick_no": 1, "kind": "lost",
               "quantity": qty, "reason": "broken seal, discarded in transit"})
    };
    let path = format!("{TRANSFERS}/{}/resolutions", id(&t));
    let (status, body) = s.post(&s.director, &path, resolve(2, &t["version"])).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, body) = s.post(&s.operator, &path, resolve(1, &t["version"])).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, t) = s.post(&s.director, &path, resolve(1, &t["version"])).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(t["open_short"], 0);
    assert_eq!(t["lines"][0]["picks"][0]["lost_quantity"], 1);
    assert_eq!(s.tablets(s.w.main.id, true, "available").await, 0);
    assert_eq!(s.tablets(s.w.br_a.id, false, "available").await, 100);

    // Transfer postings are never reversed: the transfer is settled by resolutions.
    let posting = t["dispatch_posting_id"].as_str().expect("posting");
    let (status, body) = s
        .post(
            &s.director,
            &format!("/api/v1/stock/postings/{posting}/reverse"),
            json!({"reason": "trying to undo a dispatch"}),
        )
        .await;
    assert!(
        status == StatusCode::CONFLICT || status == StatusCode::FORBIDDEN,
        "{status}: {body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_branch_price_is_checked_on_what_the_branch_paid(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    s.stock(3).await;
    let t = s.approved(3).await;
    let (status, t) = s.dispatch(&t, 3).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    let (status, t) = s
        .post(
            &s.operator,
            &format!("{TRANSFERS}/{}/receive", id(&t)),
            json!({"expected_version": t["version"], "location_id": s.branch_store, "picks": [
                {"line_no": 1, "pick_no": 1, "received": 3, "damaged": 0}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(s.branch_cost().await.as_deref(), Some("2.529600"));

    // The company's average then rises to 3.00 a tablet: the organization list is checked
    // on it (300 a box, minimum 336.60), but BR-A on the 252.96 it paid (minimum 278.26).
    sqlx::query("UPDATE sku_costs SET average_cost = 3.00 WHERE sku_id = $1")
        .bind(s.sku)
        .execute(&s.w.pool)
        .await
        .expect("cost");
    let today: String = sqlx::query_scalar(
        "SELECT max((now() AT TIME ZONE timezone)::date)::text FROM branches
         WHERE organization_id = $1 AND active",
    )
    .bind(s.w.org.id.as_uuid())
    .fetch_one(&s.w.pool)
    .await
    .expect("date");
    let draft = |branch: Option<BranchId>| {
        json!({"sku_id": s.sku, "branch_id": branch, "effective_from": today,
               "reason": "Weekly review",
               "lines": [{"level": "wholesale", "unit_code": "box", "price": "290"}]})
    };
    let (status, org) = s
        .post(&s.finance, "/api/v1/price-changes", draft(None))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{org}");
    assert_eq!(org["lines"][0]["new"]["minimum_price"], "336.60");
    assert_eq!(org["needs_override"], true);
    let (status, own) = s
        .post(
            &s.finance,
            "/api/v1/price-changes",
            draft(Some(s.w.br_a.id)),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{own}");
    assert_eq!(own["lines"][0]["new"]["unit_cost"], "252.960000");
    assert_eq!(own["lines"][0]["new"]["minimum_price"], "278.26");
    assert_eq!(own["needs_override"], false);

    // Approval checks it the same way: no override needed.
    let change = format!("/api/v1/price-changes/{}", id(&own));
    let (status, c) = s
        .post(
            &s.finance,
            &format!("{change}/submit"),
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{c}");
    let (status, c) = s
        .post(
            &s.director,
            &format!("{change}/approve"),
            json!({"expected_version": 2}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{c}");
    assert_eq!(c["lines"][0]["approved_minimum_price"], "278.26");
    assert_eq!(c["below_minimum_overridden"], false);

    // The branch's prices read the same: its own 290 against its own cost.
    let at_a = s
        .ok(
            &s.director,
            &format!("/api/v1/skus/{}/prices?branch_id={}", s.sku, s.w.br_a.id),
        )
        .await;
    let box_price = at_a["in_force"]
        .as_array()
        .expect("prices")
        .iter()
        .find(|p| p["unit_code"] == "box")
        .expect("box price");
    assert_eq!(box_price["figures"]["minimum_price"], "278.26");
}

#[sqlx::test(migrations = "../../migrations")]
async fn stock_reserved_for_orders_is_not_dispatched(pool: PgPool) {
    use medina_application::ports::reservations::{
        ReservationSource, ReserveLine, ReserveRequest, SALES_ORDER_SOURCE,
    };
    use medina_application::reservations::{release_reservations, reserve_stock};
    use medina_domain::inventory::reservations::ReservationHold;

    let s = Shop::new(pool).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    s.stock(3).await;
    let t = s.approved(3).await;

    // An order at MAIN holds half the stock (ADR 0015).
    let manager = authenticate(
        &verifier(),
        &s.w.directory,
        &s.manager.token,
        Some(s.w.org.id),
    )
    .await
    .expect("manager");
    let meta = CommandMeta {
        organization_id: s.w.org.id,
        actor: Actor::User {
            user_id: manager.user_id,
            session_id: None,
        },
        request_id: None,
        idempotency: None,
    };
    let order = ReservationSource {
        kind: SALES_ORDER_SOURCE.into(),
        id: Uuid::now_v7(),
    };
    let reserved = reserve_stock(
        &s.w.directory,
        &manager,
        &meta,
        &ReserveRequest {
            site: s.w.main.id,
            source: order.clone(),
            lines: vec![ReserveLine {
                line: 1,
                sku: SkuId::from_uuid(s.sku),
                base_quantity: 150,
            }],
            hold: ReservationHold::UntilReleased,
        },
    )
    .await
    .expect("reserve");
    assert_eq!(reserved[0].reserved, 150);
    // The inventory overview counts the SKU as reserved at MAIN, not at BR-A.
    let held = s.ok(&s.manager, "/api/v1/inventory/overview").await;
    assert_eq!(held["skus_reserved"], 1, "{held}");
    let held = s
        .ok(
            &s.manager,
            &format!(
                "/api/v1/inventory/overview?branch_id={}",
                s.w.br_a.id.as_uuid()
            ),
        )
        .await;
    assert_eq!(held["skus_reserved"], 0, "{held}");

    // The dispatcher sees only what is free to pick, and the three boxes are refused.
    let seen = s
        .ok(&s.dispatcher, &format!("{TRANSFERS}/{}", id(&t)))
        .await;
    assert_eq!(
        (
            &seen["available_stock"][0]["base_quantity"],
            &seen["available_stock"][0]["reserved"]
        ),
        (&json!(150), &json!(150))
    );
    let (status, body) = s.dispatch(&t, 3).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "STOCK_RESERVED");
    assert_eq!(s.tablets(s.w.main.id, false, "available").await, 300);

    // Once the order lets go, the transfer goes.
    release_reservations(
        &s.w.directory,
        &manager,
        &meta,
        &order,
        None,
        "order cancelled",
    )
    .await
    .expect("release");
    let (status, t) = s.dispatch(&t, 3).await;
    assert_eq!(status, StatusCode::OK, "{t}");
    assert_eq!(s.tablets(s.w.main.id, true, "available").await, 300);
}

const OVERVIEW: &str = "/api/v1/inventory/overview";

/// Stock at MAIN (5 boxes, one moved to damaged), and one transfer to BR-A in each open state:
/// dispatched, approved, submitted; plus a draft, which counts nowhere.
async fn overview_shop(pool: PgPool) -> Shop {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    s.stock(5).await;
    let t = s.approved(1).await;
    let (status, body) = s.dispatch(&t, 1).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    s.approved(1).await;
    let t = s.draft(&s.operator, 1).await;
    let (status, body) = s.step(&s.operator, &t, "submit", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    s.draft(&s.operator, 1).await;

    let balances = s
        .ok(
            &s.manager,
            &format!("/api/v1/branches/{}/stock/balances", s.w.main.id.as_uuid()),
        )
        .await;
    let batch = balances["items"][0]["batch_id"].clone();
    let (status, body) = s
        .post(
            &s.manager,
            &format!(
                "/api/v1/branches/{}/stock/adjustments",
                s.w.main.id.as_uuid()
            ),
            json!({"reason": "Crushed box", "lines": [
                {"location_id": s.main_store, "sku_id": s.sku, "batch_id": batch,
                 "bucket": "available", "quantity": -1, "unit": "box"},
                {"location_id": s.main_store, "sku_id": s.sku, "batch_id": batch,
                 "bucket": "damaged", "quantity": 100, "unit": "tablet"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    s
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_inventory_overview_counts_stock_transfers_and_activity_per_branch(pool: PgPool) {
    let s = overview_shop(pool).await;

    // The director reads every site, batches and cost.
    let all = s.ok(&s.director, OVERVIEW).await;
    assert_eq!(
        all["stock"],
        json!({"below_reorder": 0, "out_of_stock": 0, "without_sku": 0,
               "expired_batches": 0, "expiring_within_30_days": 0,
               "expiring_in_31_to_90_days": 0, "quarantine_batches": 0,
               // Every bucket and transit at the organization average: 500 × 2.48.
               "value": {"stock_value": "1240.00", "skus_without_cost": 0,
                         "expired_value": "0.00", "expiring_within_30_days_value": "0.00",
                         "expiring_in_31_to_90_days_value": "0.00"}}),
        "{all}"
    );
    assert_eq!(
        (
            &all["skus_in_stock"],
            &all["skus_reserved"],
            &all["damaged_batches"]
        ),
        (&json!(1), &json!(0), &json!(1)),
        "{all}"
    );
    assert_eq!(
        all["transfers"],
        json!({"awaiting_approval": 1, "awaiting_dispatch": 1,
               "in_transit_in": 1, "in_transit_out": 1})
    );
    // Receipt, dispatch and the adjustment, all at MAIN.
    assert_eq!(
        (
            &all["adjustments_last_30_days"],
            &all["postings_last_7_days"]
        ),
        (&json!(1), &json!(3)),
        "{all}"
    );
    assert_eq!(all["stock_branch_ids"].as_array().expect("ids").len(), 3);

    // One branch: the same reader, BR-A only. Nothing usable there; transfers come in.
    let br_a = s
        .ok(
            &s.director,
            &format!("{OVERVIEW}?branch_id={}", s.w.br_a.id.as_uuid()),
        )
        .await;
    assert_eq!(br_a["stock_branch_ids"], json!([s.w.br_a.id.as_uuid()]));
    assert_eq!(
        (
            &br_a["stock"]["out_of_stock"],
            &br_a["skus_in_stock"],
            &br_a["damaged_batches"],
            &br_a["stock"]["value"]["stock_value"],
        ),
        (&json!(1), &json!(0), &json!(0), &json!("0.00")),
        "{br_a}"
    );
    assert_eq!(
        br_a["transfers"],
        json!({"awaiting_approval": 1, "awaiting_dispatch": 1,
               "in_transit_in": 1, "in_transit_out": 0})
    );
    assert_eq!(
        (
            &br_a["adjustments_last_30_days"],
            &br_a["postings_last_7_days"]
        ),
        (&json!(0), &json!(0))
    );
    // BR-B has no part in any of it.
    let br_b = s
        .ok(
            &s.director,
            &format!("{OVERVIEW}?branch_id={}", s.w.br_b.id.as_uuid()),
        )
        .await;
    assert_eq!(
        br_b["transfers"],
        json!({"awaiting_approval": 0, "awaiting_dispatch": 0,
               "in_transit_in": 0, "in_transit_out": 0})
    );

    // Without a branch, a branch operator's overview covers only their own branch.
    let own = s.ok(&s.operator, OVERVIEW).await;
    assert_eq!(own["stock_branch_ids"], json!([s.w.br_a.id.as_uuid()]));
    assert_eq!(own["transfers"], br_a["transfers"]);
    assert_eq!(own["stock"]["value"], Value::Null, "{own}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_inventory_overview_needs_stock_read_and_hides_batches_and_cost(pool: PgPool) {
    let s = overview_shop(pool).await;

    // Finance reads stock and cost at MAIN but not batches: batch figures are null.
    let fin = s.ok(&s.finance, OVERVIEW).await;
    for k in [
        "expired_batches",
        "expiring_within_30_days",
        "expiring_in_31_to_90_days",
        "quarantine_batches",
    ] {
        assert_eq!(fin["stock"][k], Value::Null, "{k}: {fin}");
    }
    assert_eq!(fin["damaged_batches"], Value::Null, "{fin}");
    assert_eq!(fin["stock"]["value"]["stock_value"], "1240.00", "{fin}");
    assert_eq!(fin["stock"]["value"]["expired_value"], Value::Null, "{fin}");
    assert_eq!(fin["skus_in_stock"], 1);

    // The warehouse reads batches but no cost: value is null (BD-43).
    let wh = s.ok(&s.dispatcher, OVERVIEW).await;
    assert_eq!(wh["stock"]["value"], Value::Null, "{wh}");
    assert_eq!(wh["damaged_batches"], 1, "{wh}");

    // Catalogue rights alone (a head of branch with no branch) and user administration read
    // no stock: forbidden.
    let editor = s.w.user("editor@example.test", CATALOGUE_EDITOR, &[]).await;
    let admin = s.w.admin("admin@example.test").await;
    for who in [&editor, &admin] {
        let (status, body) = s.get(who, OVERVIEW).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    }
    // A branch the admin may see but not read stock at: forbidden; outside the operator's
    // branches, or unknown: not found.
    let main = format!("{OVERVIEW}?branch_id={}", s.w.main.id.as_uuid());
    let (status, body) = s.get(&admin, &main).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, body) = s.get(&s.operator, &main).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = s
        .get(
            &s.director,
            &format!("{OVERVIEW}?branch_id={}", Uuid::now_v7()),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_frozen_stock_count_holds_the_dispatch_until_lifted(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.stock(2).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    let t = s.approved(2).await;

    // A frozen count of the shelf (ADR 0018) refuses the dispatch.
    let (status, count) = s
        .post(
            &s.manager,
            "/api/v1/stock-counts",
            json!({"site_id": s.w.main.id, "location_ids": [s.main_store]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{count}");
    assert_eq!(count["frozen"], true);
    let (status, body) = s.dispatch(&t, 2).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "STOCK_FROZEN");
    assert!(body["message"].as_str().unwrap().contains("SC-"), "{body}");
    assert_eq!(s.tablets(s.w.main.id, false, "available").await, 200);

    // Lifted with a reason: the same dispatch goes through.
    let (status, lifted) = s
        .post(
            &s.manager,
            &format!("/api/v1/stock-counts/{}/lift-freeze", id(&count)),
            json!({"expected_version": count["version"], "reason": "Truck waiting"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{lifted}");
    let (status, body) = s.dispatch(&t, 2).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(s.tablets(s.w.main.id, true, "available").await, 200);
}
