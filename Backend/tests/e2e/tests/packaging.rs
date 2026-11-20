//! Packaging over HTTP: SKU units and exact conversions, barcodes and aliases (increment 2b).
//!
//! Fixtures are synthetic ("Synthetic Amoxicillin"); factors are test values, not verified
//! pack sizes.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

/// Calls made by one signed-in user, with fresh idempotency keys.
struct As<'a> {
    w: &'a World,
    user: &'a TestUser,
}

impl As<'_> {
    async fn create(&self, collection: &str, body: Value) -> (StatusCode, Value) {
        Call::post(format!("/api/v1/catalogue/{collection}"))
            .token(&self.user.token)
            .idempotency(&uuid::Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn step(
        &self,
        collection: &str,
        id: &Value,
        step: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        Call::post(format!(
            "/api/v1/catalogue/{collection}/{}/{step}",
            id.as_str().expect("id")
        ))
        .token(&self.user.token)
        .idempotency(&uuid::Uuid::new_v4().to_string())
        .json(body)
        .send(&self.w.app)
        .await
    }

    async fn replace(&self, collection: &str, id: &Value, body: Value) -> (StatusCode, Value) {
        Call::put(format!(
            "/api/v1/catalogue/{collection}/{}",
            id.as_str().expect("id")
        ))
        .token(&self.user.token)
        .json(body)
        .send(&self.w.app)
        .await
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        Call::get(format!("/api/v1/catalogue/{path}"))
            .token(&self.user.token)
            .send(&self.w.app)
            .await
    }

    /// `quantity` of `unit` converted with the unit's approved version.
    async fn convert(
        &self,
        sku: &Value,
        unit: &str,
        quantity: &str,
        unit_use: &str,
    ) -> (StatusCode, Value) {
        self.get(&format!(
            "conversions?sku_id={}&unit={unit}&quantity={quantity}&unit_use={unit_use}",
            sku["id"].as_str().expect("id")
        ))
        .await
    }
}

fn code(body: &Value) -> Option<&str> {
    body["code"].as_str()
}

fn field(body: &Value) -> Option<&str> {
    body["details"]["fields"][0]["field"].as_str()
}

async fn stewards(w: &World) -> (TestUser, TestUser) {
    let main = [w.main.id];
    (
        w.user("maker@example.test", &["catalogue_steward"], &main)
            .await,
        w.user("checker@example.test", &["catalogue_steward"], &main)
            .await,
    )
}

/// Drafted by `maker`, submitted, and approved by `checker`.
async fn approved(maker: &As<'_>, checker: &As<'_>, collection: &str, body: Value) -> Value {
    let (status, record) = maker.create(collection, body).await;
    assert_eq!(status, StatusCode::CREATED, "{record}");
    let (status, submitted) = maker
        .step(collection, &record["id"], "submit", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{submitted}");
    let (status, record) = checker
        .step(collection, &record["id"], "approve", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{record}");
    record
}

/// An approved SKU of "Synthetic Amoxicillin 500 mg capsule", counted in capsules.
async fn approved_sku(maker: &As<'_>, checker: &As<'_>) -> Value {
    let ingredient = approved(
        maker,
        checker,
        "ingredients",
        json!({"name": "Synthetic Amoxicillin"}),
    )
    .await;
    let formulation = approved(
        maker,
        checker,
        "formulations",
        json!({
            "ingredients": [{"ingredient_id": ingredient["id"], "strength": {"amount": "500", "unit": "mg"}}],
            "dosage_form": "capsule", "route": "oral", "release_type": "immediate",
        }),
    )
    .await;
    let manufacturer = approved(
        maker,
        checker,
        "manufacturers",
        json!({"name": "Synthetic Pharma Ltd"}),
    )
    .await;
    let product = approved(
        maker,
        checker,
        "products",
        json!({"kind": "medicine", "formulation_id": formulation["id"], "manufacturer_id": manufacturer["id"]}),
    )
    .await;
    approved(
        maker,
        checker,
        "skus",
        json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "pack of 100"}),
    )
    .await
}

fn unit(sku: &Value, unit_code: &str, numerator: u64) -> Value {
    json!({
        "sku_id": sku["id"], "unit_code": unit_code, "numerator": numerator,
        "can_sell": true, "can_purchase": true,
    })
}

#[sqlx::test(migrations = "../../migrations")]
async fn amoxicillin_is_counted_in_capsules_packs_and_cartons(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;

    // The base unit's own row, then a pack of 100 and a carton of 20 packs (2,000 capsules).
    approved(&maker, &checker, "uoms", unit(&sku, "capsule", 1)).await;
    let pack = approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;
    let mut carton_body = unit(&sku, "carton", 2_000);
    carton_body["can_sell"] = json!(false);
    carton_body["description"] = json!("carton of 20 packs");
    let carton = approved(&maker, &checker, "uoms", carton_body).await;
    assert_eq!(
        (
            &pack["entity"],
            &pack["conversion_version"],
            &pack["numerator"],
            &pack["denominator"]
        ),
        (&json!("sku_uom"), &json!(1), &json!(100), &json!(1)),
        "{pack}"
    );
    assert_eq!(carton["status"], "approved");

    // Exact conversions, never rounded.
    let (status, ten_packs) = maker.convert(&sku, "pack", "10", "sale").await;
    assert_eq!(status, StatusCode::OK, "{ten_packs}");
    assert_eq!(
        (
            &ten_packs["base_quantity"],
            &ten_packs["base_unit"],
            &ten_packs["conversion_version"]
        ),
        (&json!(1_000), &json!("capsule"), &json!(1))
    );
    let (_, cartons) = maker.convert(&sku, "carton", "12", "purchase").await;
    assert_eq!(cartons["base_quantity"], 24_000, "{cartons}");
    let (status, half) = maker.convert(&sku, "pack", "2.5", "sale").await;
    assert_eq!(
        (status, code(&half), field(&half)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("QUANTITY_PRECISION"),
            Some("quantity")
        ),
        "{half}"
    );
    // Break-pack stays disabled: cartons are bought, not sold.
    let (status, sold) = maker.convert(&sku, "carton", "1", "sale").await;
    assert_eq!(
        (status, code(&sold)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("INVALID_UOM")),
        "{sold}"
    );
    let (status, unknown) = maker.convert(&sku, "box", "1", "sale").await;
    assert_eq!(
        (status, code(&unknown)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("INVALID_UOM")),
        "{unknown}"
    );

    // A barcode on the pack, kept as printed, and an alias, each approved by the checker.
    let barcode = approved(
        &maker,
        &checker,
        "barcodes",
        json!({"sku_id": sku["id"], "unit_code": "pack", "barcode": "4006381333931", "symbology": "gtin13"}),
    )
    .await;
    assert_eq!(barcode["lookup_key"], "04006381333931", "{barcode}");
    assert_eq!(barcode["barcode"], "4006381333931");
    let alias = approved(
        &maker,
        &checker,
        "aliases",
        json!({"owner_type": "sku", "owner_id": sku["id"], "alias": "Amoxy caps", "source": "staff"}),
    )
    .await;
    assert_eq!(alias["status"], "approved", "{alias}");
    assert_ne!(alias["approved_by"], alias["created_by"], "{alias}");

    // Lists narrow to one SKU or owner.
    let sku_id = sku["id"].as_str().expect("id");
    let (_, units) = maker.get(&format!("uoms?parent_id={sku_id}")).await;
    assert_eq!(units["items"].as_array().map(Vec::len), Some(3), "{units}");
    let (_, none) = maker
        .get(&format!("uoms?parent_id={}", uuid::Uuid::now_v7()))
        .await;
    assert_eq!(none["items"], json!([]));
    let (status, refused) = maker.get(&format!("skus?parent_id={sku_id}")).await;
    assert_eq!(
        (status, field(&refused)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("parent_id"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_new_factor_is_a_new_version_and_the_old_one_stays_readable(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;
    let v1 = approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;

    // Approved units are frozen; a different factor is drafted as the next version.
    let mut edit = unit(&sku, "pack", 50);
    edit["expected_version"] = v1["version"].clone();
    let (status, body) = maker.replace("uoms", &v1["id"], edit).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("INVALID_STATE")),
        "{body}"
    );

    let (status, v2) = maker.create("uoms", unit(&sku, "pack", 50)).await;
    assert_eq!(status, StatusCode::CREATED, "{v2}");
    assert_eq!(v2["conversion_version"], 2);
    // One version waits for review at a time.
    let (status, body) = maker.create("uoms", unit(&sku, "pack", 25)).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("DUPLICATE_CODE")),
        "{body}"
    );
    // A draft version keeps its SKU and unit.
    let mut moved = unit(&sku, "box", 50);
    moved["expected_version"] = v2["version"].clone();
    let (status, body) = maker.replace("uoms", &v2["id"], moved).await;
    assert_eq!(
        (status, field(&body)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("unit_code")),
        "{body}"
    );

    maker.step("uoms", &v2["id"], "submit", json!({})).await;
    let (status, v2) = checker.step("uoms", &v2["id"], "approve", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{v2}");

    // Version 1 is retired, unchanged and readable; conversions now use version 2.
    let (_, old) = maker
        .get(&format!("uoms/{}", v1["id"].as_str().expect("id")))
        .await;
    assert_eq!(
        (
            &old["status"],
            &old["numerator"],
            &old["conversion_version"]
        ),
        (&json!("inactive"), &json!(100), &json!(1)),
        "{old}"
    );
    let (_, converted) = maker.convert(&sku, "pack", "2", "sale").await;
    assert_eq!(
        (
            &converted["base_quantity"],
            &converted["conversion_version"]
        ),
        (&json!(100), &json!(2)),
        "{converted}"
    );
    let reason: String = sqlx::query_scalar(
        "SELECT comment FROM catalogue_reviews
         WHERE entity = 'sku_uom' AND entity_id = $1 AND action = 'deactivate'",
    )
    .bind(uuid::Uuid::parse_str(v1["id"].as_str().expect("id")).expect("uuid"))
    .fetch_one(&pool)
    .await
    .expect("retirement is in the review history");
    assert!(reason.starts_with("superseded by version 2"), "{reason}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_base_unit_locks_when_the_sku_leaves_draft(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;

    let mut body = json!({
        "product_id": sku["product_id"], "base_unit": "tablet", "presentation": "pack of 100",
        "expected_version": sku["version"],
    });
    let (status, locked) = maker.replace("skus", &sku["id"], body.clone()).await;
    assert_eq!(
        (status, code(&locked)),
        (StatusCode::CONFLICT, Some("BASE_UNIT_LOCKED")),
        "{locked}"
    );
    // Any other edit of an approved SKU is the general draft-only rule.
    body["base_unit"] = json!("capsule");
    let (status, frozen) = maker.replace("skus", &sku["id"], body).await;
    assert_eq!(
        (status, code(&frozen)),
        (StatusCode::CONFLICT, Some("INVALID_STATE")),
        "{frozen}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn units_need_an_approved_sku_a_listed_code_and_a_base_of_one(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;

    let (status, body) = maker.create("uoms", unit(&sku, "capsule", 10)).await;
    assert_eq!(
        (status, code(&body), field(&body)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("INVALID_UOM"),
            Some("numerator")
        ),
        "{body}"
    );
    let (status, body) = maker.create("uoms", unit(&sku, "spoonful", 10)).await;
    assert_eq!(
        (status, code(&body), field(&body)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("INVALID_UOM"),
            Some("unit_code")
        ),
        "{body}"
    );
    let mut half = unit(&sku, "pack", 3);
    half["denominator"] = json!(2);
    let (status, body) = maker.create("uoms", half).await;
    assert_eq!(
        (status, field(&body)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("denominator")),
        "{body}"
    );
    let (status, body) = maker
        .create(
            "uoms",
            unit(&json!({"id": uuid::Uuid::now_v7()}), "pack", 10),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // A SKU still in draft could change its base unit, so it takes no units yet.
    let (_, draft_sku) = maker
        .create("skus", json!({"product_id": sku["product_id"], "base_unit": "capsule", "presentation": "pack of 30"}))
        .await;
    let (status, body) = maker.create("uoms", unit(&draft_sku, "pack", 30)).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("INCOMPLETE_RECORD")),
        "{body}"
    );

    // Four-eyes applies to units as to every catalogue record.
    let (_, pack) = maker.create("uoms", unit(&sku, "pack", 100)).await;
    maker.step("uoms", &pack["id"], "submit", json!({})).await;
    let (status, body) = maker.step("uoms", &pack["id"], "approve", json!({})).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, Some("SELF_APPROVAL")),
        "{body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_barcode_belongs_to_one_active_unit_in_the_organization(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;
    let barcode = |unit_code: &str, text: &str, symbology: &str| json!({"sku_id": sku["id"], "unit_code": unit_code, "barcode": text, "symbology": symbology});

    // The SKU must have the unit before a code goes on it.
    let (status, body) = maker
        .create("barcodes", barcode("pack", "00123", "internal"))
        .await;
    assert_eq!(
        (status, code(&body), field(&body)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("INVALID_UOM"),
            Some("unit_code")
        ),
        "{body}"
    );
    let pack = approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;

    let (status, first) = maker
        .create("barcodes", barcode("pack", "036000291452", "gtin12"))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    // A pending code is taken, including the same GTIN read as EAN-13.
    let (status, body) = maker
        .create("barcodes", barcode("pack", "036000291452", "gtin12"))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("DUPLICATE_BARCODE")),
        "{body}"
    );
    let (status, body) = maker
        .create("barcodes", barcode("pack", "0036000291452", "gtin13"))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("DUPLICATE_BARCODE")),
        "{body}"
    );

    // Kept as printed.
    let (status, internal) = maker
        .create("barcodes", barcode("pack", "00123", "internal"))
        .await;
    assert_eq!(
        (status, &internal["barcode"]),
        (StatusCode::CREATED, &json!("00123")),
        "{internal}"
    );

    maker
        .step("barcodes", &first["id"], "submit", json!({}))
        .await;
    let (status, first) = checker
        .step("barcodes", &first["id"], "approve", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{first}");

    // The unit cannot be retired under an approved barcode.
    let (status, body) = checker
        .step(
            "uoms",
            &pack["id"],
            "deactivate",
            json!({"comment": "pack discontinued"}),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("UNIT_IN_USE")),
        "{body}"
    );

    // A retired code may be reused (suppliers recycle GTINs).
    let (status, _) = checker
        .step(
            "barcodes",
            &first["id"],
            "deactivate",
            json!({"comment": "relabelled by supplier"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, reused) = maker
        .create("barcodes", barcode("pack", "0036000291452", "gtin13"))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{reused}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_alias_is_searchable_by_operational_users_only_once_approved(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let agent_user = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let agent = As {
        w: &w,
        user: &agent_user,
    };
    let sku = approved_sku(&maker, &checker).await;
    let body = json!({"owner_type": "sku", "owner_id": sku["id"], "alias": "Amoxy caps", "source": "staff"});

    let (status, alias) = maker.create("aliases", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{alias}");
    let path = format!("aliases/{}", alias["id"].as_str().expect("id"));
    assert_eq!(agent.get(&path).await.0, StatusCode::NOT_FOUND);
    let (_, page) = agent.get("aliases").await;
    assert_eq!(page["items"], json!([]));
    // Once per owner, ignoring case and punctuation.
    let mut same = body.clone();
    same["alias"] = json!("AMOXY-CAPS");
    let (status, dup) = maker.create("aliases", same).await;
    assert_eq!(
        (status, code(&dup)),
        (StatusCode::CONFLICT, Some("DUPLICATE_CODE")),
        "{dup}"
    );

    maker
        .step("aliases", &alias["id"], "submit", json!({}))
        .await;
    checker
        .step("aliases", &alias["id"], "approve", json!({}))
        .await;
    let (status, seen) = agent.get(&path).await;
    assert_eq!(
        (status, &seen["alias"]),
        (StatusCode::OK, &json!("Amoxy caps")),
        "{seen}"
    );
    // Reading is all telesales may do.
    let (status, body) = agent.create("aliases", body).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, Some("FORBIDDEN")),
        "{body}"
    );
}

fn uuid_of(record: &Value) -> uuid::Uuid {
    uuid::Uuid::parse_str(record["id"].as_str().expect("id")).expect("uuid")
}

/// An approved pack unit (version 1) and a barcode on it submitted for review.
async fn barcode_in_review(maker: &As<'_>, checker: &As<'_>) -> (Value, Value, Value) {
    let sku = approved_sku(maker, checker).await;
    let pack = approved(maker, checker, "uoms", unit(&sku, "pack", 100)).await;
    let (status, barcode) = maker
        .create(
            "barcodes",
            json!({"sku_id": sku["id"], "unit_code": "pack", "barcode": "00123", "symbology": "internal"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{barcode}");
    maker
        .step("barcodes", &barcode["id"], "submit", json!({}))
        .await;
    (sku, pack, barcode)
}

/// Approves `barcode` while `tx` (which changed its unit) is still open, then commits `tx`.
async fn approve_while_open(
    w: &World,
    checker: &TestUser,
    barcode: &Value,
    tx: sqlx::Transaction<'static, sqlx::Postgres>,
) -> (StatusCode, Value) {
    let app = w.app.clone();
    let token = checker.token.clone();
    let path = format!(
        "/api/v1/catalogue/barcodes/{}/approve",
        barcode["id"].as_str().expect("id")
    );
    let approve = tokio::spawn(async move {
        Call::post(path)
            .token(&token)
            .idempotency(&uuid::Uuid::new_v4().to_string())
            .json(json!({}))
            .send(&app)
            .await
    });
    // Long enough for the approval to reach the unit row the open transaction holds.
    tokio::time::sleep(std::time::Duration::from_millis(1_000)).await;
    tx.commit().await.expect("commit");
    approve.await.expect("task")
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_barcode_needs_an_approved_sku_as_well_as_its_unit(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let (sku, _, barcode) = barcode_in_review(&maker, &checker).await;

    // A retired SKU keeps its units approved; its barcodes must not become active.
    let (status, _) = checker
        .step(
            "skus",
            &sku["id"],
            "deactivate",
            json!({"comment": "discontinued"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = checker
        .step("barcodes", &barcode["id"], "approve", json!({}))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("INCOMPLETE_RECORD")),
        "{body}"
    );
    // Named by the store's check, before the database guard would answer.
    assert_eq!(body["message"], "the sku must be approved first", "{body}");

    // The database refuses it for any writer.
    let error = sqlx::query(
        "UPDATE barcodes SET status = 'approved', approved_by = u.id, approved_at = now()
         FROM users u WHERE u.email = 'checker@example.test' AND barcodes.id = $1",
    )
    .bind(uuid_of(&barcode))
    .execute(&pool)
    .await
    .expect_err("an inactive SKU's barcode cannot be approved");
    let db = error.as_database_error().expect("database error");
    assert_eq!(db.constraint(), Some("catalogue_parent_approved"), "{db}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_barcode_approval_waiting_on_a_superseded_unit_uses_the_new_version(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let (sku, v1, barcode) = barcode_in_review(&maker, &checker).await;
    let (_, v2) = maker.create("uoms", unit(&sku, "pack", 50)).await;
    maker.step("uoms", &v2["id"], "submit", json!({})).await;

    // Another writer replaces version 1 with version 2 and has not committed yet.
    let mut tx = pool.begin().await.expect("begin");
    sqlx::query("UPDATE sku_uoms SET status = 'inactive', version = version + 1 WHERE id = $1")
        .bind(uuid_of(&v1))
        .execute(&mut *tx)
        .await
        .expect("retire version 1");
    sqlx::query(
        "UPDATE sku_uoms SET status = 'approved', approved_at = now(), version = version + 1,
                approved_by = (SELECT id FROM users WHERE email = 'checker@example.test')
         WHERE id = $1",
    )
    .bind(uuid_of(&v2))
    .execute(&mut *tx)
    .await
    .expect("approve version 2");

    let (status, body) = approve_while_open(&w, &c, &barcode, tx).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "approved");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_approval_whose_unit_is_retired_meanwhile_is_a_conflict(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let (_, pack, barcode) = barcode_in_review(&maker, &checker).await;

    // The unit is retired with no replacement while the approval waits for it.
    let mut tx = pool.begin().await.expect("begin");
    sqlx::query("UPDATE sku_uoms SET status = 'inactive', version = version + 1 WHERE id = $1")
        .bind(uuid_of(&pack))
        .execute(&mut *tx)
        .await
        .expect("retire the unit");

    let (status, body) = approve_while_open(&w, &c, &barcode, tx).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("INCOMPLETE_RECORD")),
        "{body}"
    );
    let (_, after) = maker
        .get(&format!("barcodes/{}", barcode["id"].as_str().expect("id")))
        .await;
    assert_eq!(after["status"], "in_review", "{after}");
}
