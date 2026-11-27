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
    let (status, refused) = maker.get(&format!("formulations?parent_id={sku_id}")).await;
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

// ---------------------------------------------------------------------------
// 2b.4: permissions, isolation, idempotency, versions, audit, races and paging
// ---------------------------------------------------------------------------

async fn join_all<F: std::future::Future + Send + 'static>(
    futures: impl Iterator<Item = F>,
) -> Vec<F::Output>
where
    F::Output: Send + 'static,
{
    // Spawned, so the requests overlap.
    let handles: Vec<_> = futures.map(tokio::spawn).collect();
    let mut out = vec![];
    for h in handles {
        out.push(h.await.expect("task"));
    }
    out
}

/// A create with a chosen idempotency key.
fn create_with<'a>(user: &'a TestUser, collection: &str, key: &str, body: Value) -> Call<'a> {
    Call::post(format!("/api/v1/catalogue/{collection}"))
        .token(&user.token)
        .idempotency(key)
        .json(body)
}

fn barcode_body(sku: &Value, text: &str, symbology: &str) -> Value {
    json!({"sku_id": sku["id"], "unit_code": "pack", "barcode": text, "symbology": symbology})
}

fn alias_body(sku: &Value, alias: &str) -> Value {
    json!({"owner_type": "sku", "owner_id": sku["id"], "alias": alias, "source": "staff"})
}

/// `sql` counted for `record`'s ID.
async fn rows(pool: &PgPool, sql: &'static str, record: &Value) -> i64 {
    sqlx::query_scalar(sql)
        .bind(uuid_of(record))
        .fetch_one(pool)
        .await
        .expect("count")
}

/// Audit actions and actors' emails for one record, in order.
async fn audit_trail(pool: &PgPool, record: &Value) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT a.action, u.email FROM audit_events a JOIN users u ON u.id = a.actor_user_id
         WHERE a.object_id = $1 ORDER BY a.occurred_at, a.id",
    )
    .bind(uuid_of(record))
    .fetch_all(pool)
    .await
    .expect("audit")
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_packaging_route_checks_its_permission(pool: PgPool) {
    let w = World::new(pool).await;
    let admin_user = w.admin("admin@example.test").await;
    let agent_user = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let (admin, agent) = (
        As {
            w: &w,
            user: &admin_user,
        },
        As {
            w: &w,
            user: &agent_user,
        },
    );
    // Permission is checked before any lookup, so made-up IDs are enough.
    let some = json!(uuid::Uuid::new_v4().to_string());
    let sku = json!({"id": some});
    let forbidden = |(status, body): (StatusCode, Value), what: &str| {
        assert_eq!(
            (status, code(&body)),
            (StatusCode::FORBIDDEN, Some("FORBIDDEN")),
            "{what}: {body}"
        );
    };
    let bodies = [
        ("uoms", unit(&sku, "pack", 100)),
        ("barcodes", barcode_body(&sku, "00123", "internal")),
        ("aliases", alias_body(&sku, "Amoxy caps")),
    ];

    // No catalogue permission at all: every route is closed.
    for (collection, body) in &bodies {
        let id = some.as_str().expect("id");
        forbidden(admin.get(collection).await, collection);
        forbidden(
            admin.get(&format!("{collection}?parent_id={id}")).await,
            collection,
        );
        forbidden(admin.get(&format!("{collection}/{id}")).await, collection);
        forbidden(
            admin
                .get(&format!("{collection}/{id}/duplicate-flags"))
                .await,
            collection,
        );
        forbidden(admin.create(collection, body.clone()).await, collection);
        let mut edit = body.clone();
        edit["expected_version"] = json!(1);
        forbidden(admin.replace(collection, &some, edit).await, collection);
        for step in ["submit", "approve", "reject", "deactivate"] {
            forbidden(
                admin
                    .step(collection, &some, step, json!({"comment": "no"}))
                    .await,
                step,
            );
        }

        // Read-only users may not draft, submit or decide.
        forbidden(agent.create(collection, body.clone()).await, collection);
        for step in ["submit", "approve"] {
            forbidden(agent.step(collection, &some, step, json!({})).await, step);
        }
    }
    forbidden(admin.convert(&sku, "pack", "1", "sale").await, "convert");

    // Converting is a read: the agent gets past the gate to an unknown SKU.
    let (status, body) = agent.convert(&sku, "pack", "1", "sale").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("INVALID_UOM")),
        "{body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_organization_finds_none_of_our_packaging(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let other = [w.other_branch.id];
    let (om, oc) = (
        w.user_in(
            &w.other_org,
            "outsider@example.test",
            &["catalogue_steward"],
            &other,
        )
        .await,
        w.user_in(
            &w.other_org,
            "outsider2@example.test",
            &["catalogue_steward"],
            &other,
        )
        .await,
    );
    let (outsider, outsider_checker) = (As { w: &w, user: &om }, As { w: &w, user: &oc });

    let sku = approved_sku(&maker, &checker).await;
    let pack = approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;
    let gtin = barcode_body(&sku, "4006381333931", "gtin13");
    let barcode = approved(&maker, &checker, "barcodes", gtin.clone()).await;
    let alias = approved(&maker, &checker, "aliases", alias_body(&sku, "Amoxy caps")).await;

    let not_found = |(status, body): (StatusCode, Value), what: &str| {
        assert_eq!(
            (status, code(&body)),
            (StatusCode::NOT_FOUND, Some("NOT_FOUND")),
            "{what}: {body}"
        );
    };
    let sku_id = sku["id"].as_str().expect("id");
    for (collection, record, body) in [
        ("uoms", &pack, unit(&sku, "pack", 100)),
        ("barcodes", &barcode, gtin.clone()),
        ("aliases", &alias, alias_body(&sku, "Amoxy caps")),
    ] {
        let path = format!("{collection}/{}", record["id"].as_str().expect("id"));
        not_found(outsider.get(&path).await, collection);
        not_found(
            outsider.get(&format!("{path}/duplicate-flags")).await,
            collection,
        );
        not_found(
            outsider
                .step(
                    collection,
                    &record["id"],
                    "deactivate",
                    json!({"comment": "mine now"}),
                )
                .await,
            collection,
        );
        let mut edit = body.clone();
        edit["expected_version"] = record["version"].clone();
        not_found(
            outsider.replace(collection, &record["id"], edit).await,
            collection,
        );
        // Our SKU is no SKU to them.
        not_found(outsider.create(collection, body).await, collection);
        let (_, page) = outsider.get(collection).await;
        assert_eq!(page["items"], json!([]), "{collection}");
        let (_, page) = outsider
            .get(&format!("{collection}?parent_id={sku_id}"))
            .await;
        assert_eq!(page["items"], json!([]), "{collection}");
    }
    let (status, body) = outsider.convert(&sku, "pack", "1", "sale").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("INVALID_UOM")),
        "{body}"
    );

    // Barcodes are unique per organization: theirs may carry the same code, approved too.
    let their_sku = approved_sku(&outsider, &outsider_checker).await;
    approved(
        &outsider,
        &outsider_checker,
        "uoms",
        unit(&their_sku, "pack", 100),
    )
    .await;
    let theirs = approved(
        &outsider,
        &outsider_checker,
        "barcodes",
        barcode_body(&their_sku, "4006381333931", "gtin13"),
    )
    .await;
    assert_eq!(
        (&theirs["status"], &theirs["lookup_key"]),
        (&json!("approved"), &barcode["lookup_key"]),
        "{theirs}"
    );
    let (status, _) = maker
        .get(&format!("barcodes/{}", barcode["id"].as_str().expect("id")))
        .await;
    assert_eq!(status, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn packaging_creates_and_steps_replay_by_key(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;
    approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;

    for (collection, body, changed, table) in [
        (
            "uoms",
            unit(&sku, "box", 1_000),
            unit(&sku, "box", 500),
            "SELECT count(*) FROM sku_uoms WHERE sku_id = $1",
        ),
        (
            "barcodes",
            barcode_body(&sku, "00123", "internal"),
            barcode_body(&sku, "00124", "internal"),
            "SELECT count(*) FROM barcodes WHERE sku_id = $1",
        ),
        (
            "aliases",
            alias_body(&sku, "Amoxy caps"),
            alias_body(&sku, "Amoxil caps"),
            "SELECT count(*) FROM aliases WHERE sku_id = $1",
        ),
    ] {
        let before = rows(&pool, table, &sku).await;
        let key = format!("create-{collection}");
        let (status, first) = create_with(&m, collection, &key, body.clone())
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{first}");
        let (status, again) = create_with(&m, collection, &key, body).send(&w.app).await;
        assert_eq!(
            (status, &again),
            (StatusCode::CREATED, &first),
            "a replay returns the stored record"
        );
        let (status, body) = create_with(&m, collection, &key, changed)
            .send(&w.app)
            .await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::CONFLICT, Some("IDEMPOTENCY_CONFLICT")),
            "{collection}: {body}"
        );
        assert_eq!(rows(&pool, table, &sku).await, before + 1, "{collection}");

        let submit = || {
            Call::post(format!(
                "/api/v1/catalogue/{collection}/{}/submit",
                first["id"].as_str().expect("id")
            ))
            .token(&m.token)
            .idempotency("submit-key")
            .json(json!({}))
            .send(&w.app)
        };
        let (status, submitted) = submit().await;
        assert_eq!(status, StatusCode::OK, "{submitted}");
        let (status, replayed) = submit().await;
        assert_eq!(
            (status, &replayed),
            (StatusCode::OK, &submitted),
            "{replayed}"
        );
        let reviews = "SELECT count(*) FROM catalogue_reviews WHERE entity_id = $1";
        assert_eq!(rows(&pool, reviews, &first).await, 1, "{collection}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_packaging_creates_with_one_key_make_one_record(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;
    approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;

    for (collection, body, table) in [
        (
            "uoms",
            unit(&sku, "carton", 2_000),
            "SELECT count(*) FROM sku_uoms WHERE sku_id = $1 AND unit_code = 'carton'",
        ),
        (
            "barcodes",
            barcode_body(&sku, "4006381333931", "gtin13"),
            "SELECT count(*) FROM barcodes WHERE sku_id = $1",
        ),
        (
            "aliases",
            alias_body(&sku, "Amoxy caps"),
            "SELECT count(*) FROM aliases WHERE sku_id = $1",
        ),
    ] {
        let calls = (0..8).map(|_| {
            let (app, token, body) = (w.app.clone(), m.token.clone(), body.clone());
            let path = format!("/api/v1/catalogue/{collection}");
            async move {
                Call::post(path)
                    .token(&token)
                    .idempotency("race-key")
                    .json(body)
                    .send(&app)
                    .await
            }
        });
        let ids: std::collections::HashSet<String> = join_all(calls)
            .await
            .into_iter()
            .map(|(status, body)| {
                assert_eq!(status, StatusCode::CREATED, "{collection}: {body}");
                body["id"].as_str().unwrap_or_default().to_owned()
            })
            .collect();
        assert_eq!(
            ids.len(),
            1,
            "every retry returns the same {collection} record"
        );
        assert_eq!(rows(&pool, table, &sku).await, 1, "{collection}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn stewards_racing_on_one_barcode_unit_or_alias_leave_one(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let mut tokens = vec![];
    for n in 0..4 {
        let user = w
            .user(
                &format!("steward{n}@example.test"),
                &["catalogue_steward"],
                &[w.main.id],
            )
            .await;
        user.user_id(&w.app).await;
        tokens.push(user.token);
    }
    let sku = approved_sku(&maker, &checker).await;
    approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;

    // The same GTIN typed as UPC-A by some and as EAN-13 by others is one code.
    let races = [
        (
            "barcodes",
            [
                barcode_body(&sku, "036000291452", "gtin12"),
                barcode_body(&sku, "0036000291452", "gtin13"),
            ],
            "DUPLICATE_BARCODE",
            "SELECT count(*) FROM barcodes WHERE sku_id = $1",
        ),
        (
            "uoms",
            [unit(&sku, "box", 1_000), unit(&sku, "box", 500)],
            "DUPLICATE_CODE",
            "SELECT count(*) FROM sku_uoms WHERE sku_id = $1 AND unit_code = 'box'",
        ),
        (
            "aliases",
            [
                alias_body(&sku, "Amoxy caps"),
                alias_body(&sku, "AMOXY-CAPS"),
            ],
            "DUPLICATE_CODE",
            "SELECT count(*) FROM aliases WHERE sku_id = $1",
        ),
    ];
    for (collection, bodies, loser, table) in races {
        let calls = (0..8).map(|n| {
            let (app, token) = (w.app.clone(), tokens[n % 4].clone());
            let body = bodies[n % 2].clone();
            let path = format!("/api/v1/catalogue/{collection}");
            async move {
                Call::post(path)
                    .token(&token)
                    .idempotency(&format!("race-{n}"))
                    .json(body)
                    .send(&app)
                    .await
            }
        });
        let results = join_all(calls).await;
        let wins = results
            .iter()
            .filter(|(s, _)| *s == StatusCode::CREATED)
            .count();
        assert_eq!(wins, 1, "{collection}: {results:?}");
        for (status, body) in results.iter().filter(|(s, _)| *s != StatusCode::CREATED) {
            assert_eq!(
                (*status, code(body)),
                (StatusCode::CONFLICT, Some(loser)),
                "{collection}: {body}"
            );
        }
        assert_eq!(rows(&pool, table, &sku).await, 1, "{collection}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_stale_version_is_refused_for_every_packaging_record(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;
    approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;

    let mut box_rules = unit(&sku, "box", 1_000);
    box_rules["can_sell"] = json!(false);
    for (collection, body, edited) in [
        ("uoms", unit(&sku, "box", 1_000), box_rules),
        (
            "barcodes",
            barcode_body(&sku, "00123", "internal"),
            barcode_body(&sku, "00124", "internal"),
        ),
        (
            "aliases",
            alias_body(&sku, "Amoxy caps"),
            alias_body(&sku, "Amoxil caps"),
        ),
    ] {
        let (_, draft) = maker.create(collection, body).await;
        let mut edit = edited.clone();
        edit["expected_version"] = draft["version"].clone();
        let (status, fixed) = maker.replace(collection, &draft["id"], edit.clone()).await;
        assert_eq!(status, StatusCode::OK, "{collection}: {fixed}");
        // A second editor working from the first copy.
        let (status, body) = checker.replace(collection, &draft["id"], edit).await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::CONFLICT, Some("VERSION_CONFLICT")),
            "{collection}: {body}"
        );
        let (_, now) = maker
            .get(&format!(
                "{collection}/{}",
                draft["id"].as_str().expect("id")
            ))
            .await;
        assert_eq!(now["version"], fixed["version"], "{collection}: {now}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_packaging_command_leaves_one_audit_event(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;
    let by = |action: &str, who: &str| (action.to_owned(), format!("{who}@example.test"));

    // A unit version, replaced by the next: the approval also writes the retirement.
    let v1 = approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;
    let (_, v2) = maker.create("uoms", unit(&sku, "pack", 50)).await;
    let mut edit = unit(&sku, "pack", 60);
    edit["expected_version"] = v2["version"].clone();
    maker.replace("uoms", &v2["id"], edit).await;
    maker.step("uoms", &v2["id"], "submit", json!({})).await;
    let (status, body) = maker.step("uoms", &v2["id"], "approve", json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    checker.step("uoms", &v2["id"], "approve", json!({})).await;
    assert_eq!(
        audit_trail(&pool, &v1).await,
        vec![
            by("catalogue.sku_uom.created", "maker"),
            by("catalogue.sku_uom.submitted", "maker"),
            by("catalogue.sku_uom.approved", "checker"),
            by("catalogue.sku_uom.deactivated", "checker"),
        ]
    );
    assert_eq!(
        audit_trail(&pool, &v2).await,
        vec![
            by("catalogue.sku_uom.created", "maker"),
            by("catalogue.sku_uom.updated", "maker"),
            by("catalogue.sku_uom.submitted", "maker"),
            by("catalogue.sku_uom.approved", "checker"),
        ]
    );

    // A barcode and an alias: a refused self-approval writes nothing.
    let (_, barcode) = maker
        .create("barcodes", barcode_body(&sku, "00123", "internal"))
        .await;
    maker
        .step("barcodes", &barcode["id"], "submit", json!({}))
        .await;
    let (status, body) = maker
        .step("barcodes", &barcode["id"], "approve", json!({}))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, Some("SELF_APPROVAL")),
        "{body}"
    );
    checker
        .step("barcodes", &barcode["id"], "approve", json!({}))
        .await;
    checker
        .step(
            "barcodes",
            &barcode["id"],
            "deactivate",
            json!({"comment": "relabelled"}),
        )
        .await;
    assert_eq!(
        audit_trail(&pool, &barcode).await,
        vec![
            by("catalogue.barcode.created", "maker"),
            by("catalogue.barcode.submitted", "maker"),
            by("catalogue.barcode.approved", "checker"),
            by("catalogue.barcode.deactivated", "checker"),
        ]
    );

    let (_, alias) = maker
        .create("aliases", alias_body(&sku, "Amoxy caps"))
        .await;
    maker
        .step("aliases", &alias["id"], "submit", json!({}))
        .await;
    let (status, body) = maker
        .step("aliases", &alias["id"], "approve", json!({}))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, Some("SELF_APPROVAL")),
        "{body}"
    );
    let (status, rejected) = checker
        .step(
            "aliases",
            &alias["id"],
            "reject",
            json!({"comment": "too vague"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    assert_eq!(
        audit_trail(&pool, &alias).await,
        vec![
            by("catalogue.alias.created", "maker"),
            by("catalogue.alias.submitted", "maker"),
            by("catalogue.alias.rejected", "checker"),
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn packaging_lists_page_within_one_parent(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;
    let other_sku = approved(
        &maker,
        &checker,
        "skus",
        json!({"product_id": sku["product_id"], "base_unit": "capsule", "presentation": "pack of 30"}),
    )
    .await;
    let codes = ["capsule", "strip", "pack", "box", "carton"];
    for (unit_code, numerator) in codes.into_iter().zip([1, 10, 100, 1_000, 2_000]) {
        let (status, body) = maker.create("uoms", unit(&sku, unit_code, numerator)).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    maker.create("uoms", unit(&other_sku, "pack", 30)).await;

    let parent = sku["id"].as_str().expect("id");
    let (mut seen, mut pages, mut after) = (vec![], 0, String::new());
    loop {
        let (status, page) = maker
            .get(&format!(
                "uoms?parent_id={parent}&status=draft&limit=2{after}"
            ))
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        pages += 1;
        for item in page["items"].as_array().expect("items") {
            assert_eq!(item["sku_id"], sku["id"], "{item}");
            seen.push(item["unit_code"].as_str().unwrap_or_default().to_owned());
        }
        match page["next_cursor"].as_str() {
            Some(cursor) => after = format!("&after={cursor}"),
            None => break,
        }
    }
    assert_eq!((seen, pages), (codes.map(String::from).to_vec(), 3));

    // Barcodes narrow to their SKU and aliases to their owner the same way.
    for (collection, body) in [
        ("barcodes", barcode_body(&sku, "00123", "internal")),
        ("aliases", alias_body(&sku, "Amoxy caps")),
    ] {
        maker.create(collection, body).await;
    }
    for collection in ["barcodes", "aliases"] {
        let (_, mine) = maker.get(&format!("{collection}?parent_id={parent}")).await;
        assert_eq!(mine["items"].as_array().map(Vec::len), Some(1), "{mine}");
        let (_, theirs) = maker
            .get(&format!(
                "{collection}?parent_id={}",
                other_sku["id"].as_str().expect("id")
            ))
            .await;
        assert_eq!(theirs["items"], json!([]), "{theirs}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_approvals_of_a_new_version_with_one_key_supersede_once(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (As { w: &w, user: &m }, As { w: &w, user: &c });
    let sku = approved_sku(&maker, &checker).await;
    let v1 = approved(&maker, &checker, "uoms", unit(&sku, "pack", 100)).await;
    let (_, v2) = maker.create("uoms", unit(&sku, "pack", 50)).await;
    maker.step("uoms", &v2["id"], "submit", json!({})).await;

    let path = format!(
        "/api/v1/catalogue/uoms/{}/approve",
        v2["id"].as_str().expect("id")
    );
    let calls = (0..8).map(|_| {
        let (app, token, path) = (w.app.clone(), c.token.clone(), path.clone());
        async move {
            Call::post(path)
                .token(&token)
                .idempotency("approve-key")
                .json(json!({}))
                .send(&app)
                .await
        }
    });
    let results = join_all(calls).await;
    let first = results[0].1.clone();
    for (status, body) in &results {
        assert_eq!((*status, body), (StatusCode::OK, &first), "{results:?}");
    }
    let approvals =
        "SELECT count(*) FROM catalogue_reviews WHERE entity_id = $1 AND action = 'approve'";
    assert_eq!(rows(&pool, approvals, &v2).await, 1);
    let retirements =
        "SELECT count(*) FROM catalogue_reviews WHERE entity_id = $1 AND action = 'deactivate'";
    assert_eq!(rows(&pool, retirements, &v1).await, 1);
    let events = "SELECT count(*) FROM audit_events WHERE object_id = $1";
    assert_eq!(
        rows(&pool, events, &v1).await,
        4,
        "created, submitted, approved, retired"
    );
    assert_eq!(
        rows(&pool, events, &v2).await,
        3,
        "created, submitted, approved"
    );
}
