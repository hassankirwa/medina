//! Products module, phase 1, over HTTP: categories and product profiles (no approval step,
//! BD-41), reorder rules per SKU and branch, the catalogue with stock and its overview,
//! batches with expiry and a SKU's movements. Scope, permissions, retries and versions.
//!
//! Fixtures are synthetic ("Synthetic Swab"); pack sizes, levels and dates are test values.
//! Stock arrives through the posting service, as goods receiving posts it.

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
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

fn key() -> String {
    Uuid::new_v4().to_string()
}

fn uuid(value: &Value) -> Uuid {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not a uuid: {value}"))
        .parse()
        .expect("uuid")
}

/// `days` from today (UTC; the test branches keep Nairobi time, so stay clear of 0 and 30).
fn in_days(days: i64) -> String {
    (OffsetDateTime::now_utc().date() + Duration::days(days)).to_string()
}

async fn get(w: &World, user: &TestUser, path: &str) -> (StatusCode, Value) {
    Call::get(path).token(&user.token).send(&w.app).await
}

async fn post_category(w: &World, user: &TestUser, k: &str, name: &str) -> (StatusCode, Value) {
    Call::post("/api/v1/product-categories")
        .token(&user.token)
        .idempotency(k)
        .json(json!({ "name": name }))
        .send(&w.app)
        .await
}

async fn put_json(
    w: &World,
    user: &TestUser,
    path: &str,
    k: &str,
    body: Value,
) -> (StatusCode, Value) {
    Call::put(path)
        .token(&user.token)
        .idempotency(k)
        .json(body)
        .send(&w.app)
        .await
}

async fn audit_count(w: &World, action: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action = $1")
        .bind(action)
        .fetch_one(&w.pool)
        .await
        .expect("audit")
}

#[sqlx::test(migrations = "../../migrations")]
async fn catalogue_editors_keep_categories_and_profiles_with_safe_retries(pool: PgPool) {
    let w = World::new(pool).await;
    let cat = Catalogue::new(&w).await;
    let main = [w.main.id];
    let seller = w.user("seller@example.test", &["sales_clerk"], &main).await;
    let outsider = w
        .user_in(
            &w.other_org,
            "other@example.test",
            CATALOGUE_EDITOR,
            &[w.other_branch.id],
        )
        .await;

    // Categories: drafters create, readers list; a name is unique ignoring case.
    let (status, body) = post_category(&w, &seller, &key(), "Analgesics").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let k = key();
    let (status, analgesics) = post_category(&w, &cat.maker, &k, "  Analgesics ").await;
    assert_eq!(status, StatusCode::CREATED, "{analgesics}");
    assert_eq!(analgesics["name"], "Analgesics");
    let (status, again) = post_category(&w, &cat.maker, &k, "  Analgesics ").await;
    assert_eq!(
        (status, &again["id"]),
        (StatusCode::CREATED, &analgesics["id"])
    );
    let (status, body) = post_category(&w, &cat.maker, &k, "Antibiotics").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT")
    );
    let (status, body) = post_category(&w, &cat.maker, &key(), "ANALGESICS").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "DUPLICATE_NAME")
    );
    let (status, body) = post_category(&w, &cat.maker, &key(), "   ").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, list) = get(&w, &seller, "/api/v1/product-categories").await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"].as_array().expect("items").len(), 1);
    let (_, list) = get(&w, &outsider, "/api/v1/product-categories").await;
    assert_eq!(
        list["items"],
        json!([]),
        "another organization's categories"
    );
    let (status, other_cat) = post_category(&w, &outsider, &key(), "Theirs").await;
    assert_eq!(status, StatusCode::CREATED, "{other_cat}");

    // A product's profile starts empty at version 0.
    let mf = cat
        .approved("manufacturers", json!({"name": "Synthetic Supplies Ltd"}))
        .await;
    let product = cat
        .approved(
            "products",
            json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthetic Swab"}),
        )
        .await;
    let path = format!("/api/v1/products/{}/profile", uuid(&product["id"]));
    let (status, empty) = get(&w, &seller, &path).await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    assert_eq!(
        (&empty["version"], &empty["category"], &empty["cold_chain"]),
        (&json!(0), &Value::Null, &json!(false))
    );

    let body = json!({"expected_version": 0, "category_id": analgesics["id"], "schedule": "rx",
                      "ppb_registration_number": " PPB/TEST/001 ",
                      "storage_instructions": "Store below 25°C", "cold_chain": true,
                      "general_sale": true});
    let (status, denied) = put_json(&w, &seller, &path, &key(), body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
    let k = key();
    let (status, written) = put_json(&w, &cat.maker, &path, &k, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{written}");
    assert_eq!(
        (
            &written["version"],
            &written["category"]["name"],
            &written["schedule"],
            &written["ppb_registration_number"],
            &written["updated_by_you"],
        ),
        (
            &json!(1),
            &json!("Analgesics"),
            &json!("rx"),
            &json!("PPB/TEST/001"),
            &json!(true)
        )
    );
    assert_eq!(written["general_sale"], json!(true));
    // The same request again is the same result, not a second change.
    let (status, replay) = put_json(&w, &cat.maker, &path, &k, body.clone()).await;
    assert_eq!((status, &replay["version"]), (StatusCode::OK, &json!(1)));
    assert_eq!(audit_count(&w, "products.profile.updated").await, 1);
    // A stale version is refused.
    let (status, stale) = put_json(&w, &cat.checker, &path, &key(), body.clone()).await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );
    // Another organization's category is not found; blank text clears a field.
    let (status, body) = put_json(
        &w,
        &cat.checker,
        &path,
        &key(),
        json!({"expected_version": 1, "category_id": other_cat["id"]}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, edited) = put_json(
        &w,
        &cat.checker,
        &path,
        &key(),
        json!({"expected_version": 1, "category_id": analgesics["id"], "schedule": "otc",
               "ppb_registration_number": "  "}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    // Left out, the flag is cleared like every other field.
    assert_eq!(edited["general_sale"], json!(false));
    assert_eq!(
        (
            &edited["version"],
            &edited["schedule"],
            &edited["ppb_registration_number"],
            &edited["cold_chain"],
            &edited["updated_by_you"],
        ),
        (
            &json!(2),
            &json!("otc"),
            &Value::Null,
            &json!(false),
            &json!(true)
        )
    );
    let (_, seen) = get(&w, &cat.maker, &path).await;
    assert_eq!(seen["updated_by_you"], json!(false));
    assert_eq!(audit_count(&w, "products.profile.updated").await, 2);

    // Another organization's product is not found.
    let (status, body) = get(&w, &outsider, &path).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) =
        put_json(&w, &outsider, &path, &key(), json!({"expected_version": 2})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // Drafts take a profile; a product in review does not; readers cannot see drafts.
    let draft = cat
        .draft(
            "products",
            json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthetic Gauze"}),
        )
        .await;
    let draft_path = format!("/api/v1/products/{}/profile", uuid(&draft["id"]));
    let (status, body) = Call::put(draft_path.clone())
        .token(&cat.maker.token)
        .idempotency(&key())
        .json(json!({"expected_version": 0, "schedule": "otc"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = get(&w, &seller, &draft_path).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, body) = Call::post(format!(
        "/api/v1/catalogue/products/{}/submit",
        uuid(&draft["id"])
    ))
    .token(&cat.maker.token)
    .idempotency(&key())
    .json(json!({}))
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = Call::put(draft_path.clone())
        .token(&cat.maker.token)
        .idempotency(&key())
        .json(json!({"expected_version": 1, "schedule": "rx"}))
        .send(&w.app)
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    // The profile edit does not make the editor a maker of the product: the drafter's
    // colleague still approves it.
    let (status, body) = Call::post(format!(
        "/api/v1/catalogue/products/{}/approve",
        uuid(&draft["id"])
    ))
    .token(&cat.checker.token)
    .idempotency(&key())
    .json(json!({}))
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The catalogue filters by category and schedule; the overview counts them.
    let (status, page) = get(
        &w,
        &seller,
        &format!("/api/v1/products?category_id={}", uuid(&analgesics["id"])),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["total"], json!(1), "{page}");
    assert_eq!(page["items"][0]["display_label"], product["display_label"]);
    assert_eq!(page["items"][0]["category"]["name"], "Analgesics");
    assert_eq!(page["items"][0]["schedule"], "otc");
    let (_, page) = get(&w, &seller, "/api/v1/products?schedule=otc").await;
    assert_eq!(page["total"], json!(2), "{page}");
    let (_, page) = get(&w, &seller, "/api/v1/products?schedule=rx").await;
    assert_eq!(page["total"], json!(0), "{page}");
    let (_, page) = get(&w, &seller, "/api/v1/products?q=gauze").await;
    assert_eq!(page["total"], json!(1), "{page}");
    let (_, page) = get(&w, &seller, "/api/v1/products?status=draft").await;
    assert_eq!(
        page["total"],
        json!(0),
        "readers see approved products only"
    );
    let (_, page) = get(&w, &outsider, "/api/v1/products").await;
    assert_eq!(page["total"], json!(0), "another organization's products");

    let (status, overview) = get(&w, &seller, "/api/v1/products/overview").await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    assert_eq!(
        (
            &overview["active_products"],
            &overview["prescription_products"],
            &overview["categories_in_use"],
            &overview["stock"]["without_sku"],
        ),
        (&json!(2), &json!(0), &json!(1), &json!(2))
    );
    // A editor reads no stock: stock figures are null, never zero.
    let (_, overview) = get(&w, &cat.maker, "/api/v1/products/overview").await;
    assert_eq!(overview["stock"], Value::Null, "{overview}");
    assert_eq!(overview["stock_branch_ids"], json!([]));
}

struct Stocked {
    w: World,
    sku: SkuId,
    product: Uuid,
    store: LocationId,
    clerk: Principal,
    /// branch_manager at MAIN: stock and batch read, reorder rules.
    manager: TestUser,
    /// sales_clerk at MAIN: stock read, no batch detail, no rules.
    seller: TestUser,
    /// branch_manager at BR-A only.
    br_a_manager: TestUser,
    outsider: TestUser,
}

impl Stocked {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let (sku, _draft) = Catalogue::new(&w).await.boxed_sku("Synthetic Swab").await;
        let product: Uuid = sqlx::query_scalar("SELECT product_id FROM skus WHERE id = $1")
            .bind(sku)
            .fetch_one(&pool)
            .await
            .expect("product");
        let store = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
             VALUES ($1, $2, $3, 'MAIN.STORE', 'Main store', 'store')",
        )
        .bind(store)
        .bind(w.org.id.as_uuid())
        .bind(w.main.id.as_uuid())
        .execute(&pool)
        .await
        .expect("location");
        let main = [w.main.id];
        let clerk = w
            .user("clerk@example.test", &["receiving_clerk"], &main)
            .await;
        let clerk = authenticate(&verifier(), &w.directory, &clerk.token, Some(w.org.id))
            .await
            .expect("clerk");
        Self {
            sku: SkuId::from_uuid(sku),
            product,
            store: LocationId::from_uuid(store),
            clerk,
            manager: w
                .user("manager@example.test", &["branch_manager"], &main)
                .await,
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
            br_a_manager: w
                .user("bra@example.test", &["branch_manager"], &[w.br_a.id])
                .await,
            outsider: w
                .user_in(
                    &w.other_org,
                    "other@example.test",
                    &["branch_manager"],
                    &[w.other_branch.id],
                )
                .await,
            w,
        }
    }

    /// Receives `boxes` boxes (100 capsules each) of a lot into MAIN.STORE.
    async fn receive(&self, lot: &str, expiry: &str, bucket: StockBucket, boxes: i64) {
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
                sku_id: self.sku,
                batch: BatchRef::Lot {
                    lot_number: LotNumber::parse(lot).expect("lot"),
                    expiry: Expiry::parse(expiry).expect("expiry"),
                    manufactured_on: None,
                },
                bucket,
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

    fn rule_path(&self) -> String {
        format!(
            "/api/v1/skus/{}/reorder-rules/{}",
            self.sku.as_uuid(),
            self.w.main.id.as_uuid()
        )
    }

    async fn set_rule(&self, user: &TestUser, k: &str, body: Value) -> (StatusCode, Value) {
        Call::put(self.rule_path())
            .token(&user.token)
            .idempotency(k)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        get(&self.w, user, path).await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn heads_of_branch_keep_reorder_rules_that_stock_is_judged_by(pool: PgPool) {
    let s = Stocked::new(pool).await;
    s.receive("SYN-SOON", &in_days(20), StockBucket::Available, 2)
        .await;
    s.receive("SYN-LATER", &in_days(700), StockBucket::Available, 5)
        .await;
    s.receive("SYN-HOLD", &in_days(60), StockBucket::Quarantine, 1)
        .await;
    s.receive("SYN-OLD", &in_days(-3), StockBucket::Quarantine, 1)
        .await;

    // Rules: the head of branch at the branch only; versions and keys guard every change.
    let body = json!({"expected_version": 0, "reorder_at": 300, "max": 1000});
    let (status, denied) = s.set_rule(&s.seller, &key(), body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{denied}");
    let (status, elsewhere) = s.set_rule(&s.br_a_manager, &key(), body.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{elsewhere}");
    let (status, theirs) = s.set_rule(&s.outsider, &key(), body.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{theirs}");
    let (status, invalid) = s
        .set_rule(
            &s.manager,
            &key(),
            json!({"expected_version": 0, "reorder_at": 300, "max": 300}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{invalid}");
    let k = key();
    let (status, rule) = s.set_rule(&s.manager, &k, body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{rule}");
    assert_eq!(
        (&rule["reorder_at"], &rule["max"], &rule["version"]),
        (&json!(300), &json!(1000), &json!(1))
    );
    let (status, replay) = s.set_rule(&s.manager, &k, body.clone()).await;
    assert_eq!((status, &replay["version"]), (StatusCode::OK, &json!(1)));
    let (status, conflict) = s
        .set_rule(
            &s.manager,
            &k,
            json!({"expected_version": 0,
        "reorder_at": 10, "max": 20}),
        )
        .await;
    assert_eq!(
        (status, code(&conflict)),
        (StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT")
    );
    let (status, stale) = s.set_rule(&s.manager, &key(), body.clone()).await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );
    assert_eq!(audit_count(&s.w, "inventory.reorder_rule.set").await, 1);

    // Stock by branch: 700 capsules sellable, 100 held, 100 expired and held.
    let stock_path = format!("/api/v1/skus/{}/stock", s.sku.as_uuid());
    let (status, stock) = s.get(&s.manager, &stock_path).await;
    assert_eq!(status, StatusCode::OK, "{stock}");
    let branches = stock["branches"].as_array().expect("branches");
    assert_eq!(branches.len(), 1, "the manager reads MAIN only: {stock}");
    let main = &branches[0];
    assert_eq!(
        (
            &main["branch_code"],
            &main["quantities"]["usable"],
            &main["quantities"]["quarantine"],
            &main["quantities"]["on_hand"],
            &main["reorder_rule"]["reorder_at"],
            &main["status"],
            &main["can_manage_rule"],
        ),
        (
            &json!("MAIN"),
            &json!(700),
            &json!(200),
            &json!(900),
            &json!(300),
            &json!("in_stock"),
            &json!(true)
        )
    );
    let (_, seen) = s.get(&s.seller, &stock_path).await;
    assert_eq!(seen["branches"][0]["can_manage_rule"], json!(false));
    let (status, body) = s.get(&s.outsider, &stock_path).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // At or below the level, the SKU and its product are below reorder.
    let (status, raised) = s
        .set_rule(
            &s.manager,
            &key(),
            json!({"expected_version": 1, "reorder_at": 700, "max": 1500}),
        )
        .await;
    assert_eq!((status, &raised["version"]), (StatusCode::OK, &json!(2)));
    let (_, stock) = s.get(&s.manager, &stock_path).await;
    assert_eq!(stock["branches"][0]["status"], "below_reorder");

    let (status, page) = s
        .get(&s.manager, "/api/v1/products?stock_status=below_reorder")
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["total"], json!(1), "{page}");
    let item = &page["items"][0];
    assert_eq!(uuid(&item["id"]), s.product);
    assert_eq!(
        (
            &item["usable"],
            &item["on_hand"],
            &item["skus"][0]["stock_status"],
            &item["nearest_expiry"],
        ),
        (
            &json!(700),
            &json!(900),
            &json!("below_reorder"),
            &json!(in_days(20))
        )
    );
    // A seller sees stock but no expiry; a editor sees no stock at all.
    let (_, page) = s.get(&s.seller, "/api/v1/products").await;
    assert_eq!(
        (
            &page["items"][0]["usable"],
            &page["items"][0]["nearest_expiry"]
        ),
        (&json!(700), &Value::Null)
    );
    let (status, body) = s.get(&s.seller, "/api/v1/products?expiring=true").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (_, page) = s.get(&s.manager, "/api/v1/products?expiring=true").await;
    assert_eq!(page["total"], json!(1), "{page}");
    let (_, page) = s
        .get(&s.manager, "/api/v1/products?stock_status=out_of_stock")
        .await;
    assert_eq!(page["total"], json!(0), "{page}");
    // At BR-A the head of branch has no stock of it.
    let (_, page) = s
        .get(
            &s.br_a_manager,
            "/api/v1/products?stock_status=out_of_stock",
        )
        .await;
    assert_eq!(page["total"], json!(1), "{page}");
    let (status, body) = s
        .get(
            &s.br_a_manager,
            &format!("/api/v1/products?branch_id={}", s.w.main.id.as_uuid()),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    let (status, overview) = s.get(&s.manager, "/api/v1/products/overview").await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    assert_eq!(
        overview["stock"],
        json!({"below_reorder": 1, "out_of_stock": 0, "without_sku": 0,
               "expired_batches": 1, "expiring_within_30_days": 1,
               "expiring_in_31_to_90_days": 1, "quarantine_batches": 2,
               // Value at cost is finance's (BD-43): null for a head of branch.
               "value": null}),
        "{overview}"
    );
    // Batch counts are expiry detail: null for a stock reader without batch read (ADR 0012).
    let (status, overview) = s.get(&s.seller, "/api/v1/products/overview").await;
    assert_eq!(status, StatusCode::OK, "{overview}");
    for k in [
        "expired_batches",
        "expiring_within_30_days",
        "expiring_in_31_to_90_days",
        "quarantine_batches",
    ] {
        assert_eq!(overview["stock"][k], Value::Null, "{k}: {overview}");
    }
    assert!(overview["stock"]["below_reorder"].is_i64(), "{overview}");

    // Batches with expiry: batch readers only, soonest first, with quantity per bucket.
    let (status, body) = s.get(&s.seller, "/api/v1/stock/batches").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let (status, batches) = s.get(&s.manager, "/api/v1/stock/batches").await;
    assert_eq!(status, StatusCode::OK, "{batches}");
    let lots: Vec<&str> = batches["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|b| b["lot_number"].as_str().expect("lot"))
        .collect();
    assert_eq!(lots, ["SYN-OLD", "SYN-SOON", "SYN-HOLD", "SYN-LATER"]);
    let old = &batches["items"][0];
    assert_eq!(
        (
            &old["expired"],
            &old["quantities"]["quarantine"],
            &old["location_code"]
        ),
        (&json!(true), &json!(100), &json!("MAIN.STORE"))
    );
    assert!(old["first_received_at"].is_string(), "{old}");
    for (filter, expected) in [
        ("expiry=expired", vec!["SYN-OLD"]),
        ("expiry=within_30_days", vec!["SYN-SOON"]),
        ("expiry=within31_to90_days", vec![]),
        (
            "expiry=short_dated",
            vec!["SYN-OLD", "SYN-SOON", "SYN-HOLD"],
        ),
        ("bucket=quarantine", vec!["SYN-OLD", "SYN-HOLD"]),
    ] {
        let (status, page) = s
            .get(&s.manager, &format!("/api/v1/stock/batches?{filter}"))
            .await;
        if expected.is_empty() {
            // Not a window name: refused, never read as "no filter".
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{filter}: {page}");
            continue;
        }
        assert_eq!(status, StatusCode::OK, "{filter}: {page}");
        let got: Vec<&str> = page["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|b| b["lot_number"].as_str().expect("lot"))
            .collect();
        assert_eq!(got, expected, "{filter}");
    }
    let (_, page) = s
        .get(
            &s.manager,
            "/api/v1/stock/batches?expiry=within_31_to_90_days",
        )
        .await;
    assert_eq!(page["items"][0]["lot_number"], "SYN-HOLD", "{page}");
    // Paging continues after the cursor.
    let (_, first) = s.get(&s.manager, "/api/v1/stock/batches?limit=3").await;
    let cursor = first["next_cursor"].as_str().expect("cursor").to_owned();
    let (_, rest) = s
        .get(
            &s.manager,
            &format!("/api/v1/stock/batches?limit=3&after={cursor}"),
        )
        .await;
    assert_eq!(rest["items"][0]["lot_number"], "SYN-LATER", "{rest}");
    assert_eq!(rest["next_cursor"], Value::Null);
    let (_, theirs) = s.get(&s.outsider, "/api/v1/stock/batches").await;
    assert_eq!(theirs["items"], json!([]), "another organization's batches");

    // Movements of the SKU, newest first, lots shown to batch readers only.
    let move_path = format!("/api/v1/skus/{}/movements", s.sku.as_uuid());
    let (status, moves) = s.get(&s.manager, &move_path).await;
    assert_eq!(status, StatusCode::OK, "{moves}");
    let items = moves["items"].as_array().expect("items");
    assert_eq!(items.len(), 4, "{moves}");
    assert_eq!(
        (
            &items[0]["kind"],
            &items[0]["net_quantity"],
            &items[0]["lines"][0]["lot_number"],
            &items[0]["posted_by_name"],
        ),
        (
            &json!("receipt"),
            &json!(100),
            &json!("SYN-OLD"),
            &json!("Test User")
        )
    );
    let (_, page) = s.get(&s.manager, &format!("{move_path}?limit=3")).await;
    let before = page["next_before"].as_str().expect("before").to_owned();
    let (_, older) = s
        .get(&s.manager, &format!("{move_path}?limit=3&before={before}"))
        .await;
    assert_eq!(older["items"][0]["lines"][0]["lot_number"], "SYN-SOON");
    let (_, seen) = s.get(&s.seller, &move_path).await;
    assert_eq!(seen["items"][0]["lines"][0]["lot_number"], Value::Null);
    let (status, body) = s.get(&s.outsider, &move_path).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // Removing a rule needs its version; a retry is the same removal.
    let remove = |version: i64, k: &str| {
        Call::new(
            axum::http::Method::DELETE,
            format!("{}?expected_version={version}", s.rule_path()),
        )
        .token(&s.manager.token)
        .idempotency(k)
    };
    let (status, body) = remove(1, &key()).send(&s.w.app).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );
    let k = key();
    let (status, _) = remove(2, &k).send(&s.w.app).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = remove(2, &k).send(&s.w.app).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = remove(2, &key()).send(&s.w.app).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(audit_count(&s.w, "inventory.reorder_rule.removed").await, 1);
    let (_, stock) = s.get(&s.manager, &stock_path).await;
    assert_eq!(
        (
            &stock["branches"][0]["reorder_rule"],
            &stock["branches"][0]["status"]
        ),
        (&Value::Null, &json!("in_stock"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn reorder_rules_are_held_by_heads_of_branch_directors_and_the_super_admin(pool: PgPool) {
    let holders: Vec<String> = sqlx::query_scalar(
        "SELECT role_code FROM role_permissions
         WHERE permission_code = 'inventory.rules.manage' ORDER BY role_code",
    )
    .fetch_all(&pool)
    .await
    .expect("holders");
    assert_eq!(holders, ["branch_manager", "director", "super_admin"]);
}
