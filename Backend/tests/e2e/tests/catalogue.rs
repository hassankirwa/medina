//! Catalogue over HTTP: drafts, maker-checker review and duplicate flags (increment 2a).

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

    async fn step(&self, collection: &str, id: &Value, step: &str) -> (StatusCode, Value) {
        Call::post(format!(
            "/api/v1/catalogue/{collection}/{}/{step}",
            id.as_str().expect("id")
        ))
        .token(&self.user.token)
        .idempotency(&uuid::Uuid::new_v4().to_string())
        .json(json!({}))
        .send(&self.w.app)
        .await
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        Call::get(format!("/api/v1/catalogue/{path}"))
            .token(&self.user.token)
            .send(&self.w.app)
            .await
    }
}

fn code(body: &Value) -> Option<&str> {
    body["code"].as_str()
}

/// Drafted by `maker`, submitted, and approved by `checker`.
async fn approved(maker: &As<'_>, checker: &As<'_>, collection: &str, body: Value) -> Value {
    let (status, record) = maker.create(collection, body).await;
    assert_eq!(status, StatusCode::CREATED, "{record}");
    assert_eq!(
        maker.step(collection, &record["id"], "submit").await.0,
        StatusCode::OK
    );
    let (status, record) = checker.step(collection, &record["id"], "approve").await;
    assert_eq!(status, StatusCode::OK, "{record}");
    record
}

#[sqlx::test(migrations = "../../migrations")]
async fn medicine_from_ingredient_to_sku(pool: PgPool) {
    let w = World::new(pool).await;
    let main = [w.main.id];
    let maker_user = w
        .user("maker@example.test", &["catalogue_steward"], &main)
        .await;
    let checker_user = w
        .user("checker@example.test", &["catalogue_steward"], &main)
        .await;
    let clerk_user = w.user("clerk@example.test", &["sales_clerk"], &main).await;
    let maker = As {
        w: &w,
        user: &maker_user,
    };
    let checker = As {
        w: &w,
        user: &checker_user,
    };
    let clerk = As {
        w: &w,
        user: &clerk_user,
    };

    // Draft, submit, and approve by someone else.
    let (status, ingredient) = maker
        .create("ingredients", json!({"name": " Amoxicillin "}))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{ingredient}");
    assert_eq!(
        (
            &ingredient["entity"],
            &ingredient["name"],
            &ingredient["status"]
        ),
        (&json!("ingredient"), &json!("Amoxicillin"), &json!("draft"))
    );
    let id = &ingredient["id"];
    let (status, body) = clerk.get("ingredients").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["items"],
        json!([]),
        "readers see approved records only"
    );
    assert_eq!(
        maker.step("ingredients", id, "submit").await.0,
        StatusCode::OK
    );
    let (status, body) = maker.step("ingredients", id, "approve").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, Some("SELF_APPROVAL"))
    );
    let (status, body) = checker.step("ingredients", id, "approve").await;
    assert_eq!(
        (status, &body["status"]),
        (StatusCode::OK, &json!("approved")),
        "{body}"
    );
    let (_, body) = clerk.get("ingredients").await;
    assert_eq!(body["items"][0]["id"], *id);

    // The body takes the collection's shape; unknown fields name themselves.
    let (status, body) = maker
        .create("manufacturers", json!({"name": "Cosmos", "colour": "red"}))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("VALIDATION_FAILED"))
    );
    assert!(body.to_string().contains("colour"), "{body}");
    assert_eq!(maker.get("widgets").await.0, StatusCode::NOT_FOUND);

    // A draft is replaced whole against its version.
    let (_, manufacturer) = maker
        .create("manufacturers", json!({"name": "Cosmo"}))
        .await;
    let m = manufacturer["id"].as_str().expect("id");
    let replace = |version: i64| {
        Call::put(format!("/api/v1/catalogue/manufacturers/{m}"))
            .token(&maker_user.token)
            .json(json!({"expected_version": version, "name": "Cosmos", "country_code": "KE"}))
    };
    let (status, body) = replace(9).send(&w.app).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("VERSION_CONFLICT"))
    );
    let (status, body) = replace(1).send(&w.app).await;
    assert_eq!(
        (status, &body["name"], &body["version"]),
        (StatusCode::OK, &json!("Cosmos"), &json!(2)),
        "{body}"
    );
    maker
        .step("manufacturers", &manufacturer["id"], "submit")
        .await;
    checker
        .step("manufacturers", &manufacturer["id"], "approve")
        .await;

    let (status, formulation) = maker
        .create(
            "formulations",
            json!({
                "ingredients": [{"ingredient_id": id, "strength": {"amount": "500", "unit": "mg"}}],
                "dosage_form": "capsule", "route": "oral", "release_type": "immediate",
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{formulation}");
    assert_eq!(formulation["display_label"], "Amoxicillin 500 mg capsule");
    maker
        .step("formulations", &formulation["id"], "submit")
        .await;
    checker
        .step("formulations", &formulation["id"], "approve")
        .await;

    let (status, product) = maker
        .create(
            "products",
            json!({"kind": "medicine", "formulation_id": formulation["id"], "manufacturer_id": manufacturer["id"]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{product}");
    maker.step("products", &product["id"], "submit").await;
    checker.step("products", &product["id"], "approve").await;

    let (status, sku) = maker
        .create(
            "skus",
            json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{sku}");
    assert!(
        sku["stock_code"]
            .as_str()
            .unwrap_or_default()
            .starts_with("SKU-"),
        "{sku}"
    );
    maker.step("skus", &sku["id"], "submit").await;
    let (status, body) = checker.step("skus", &sku["id"], "approve").await;
    assert_eq!(
        (status, &body["status"]),
        (StatusCode::OK, &json!("approved")),
        "{body}"
    );
    let (status, body) = clerk
        .get(&format!("skus/{}", sku["id"].as_str().expect("id")))
        .await;
    assert_eq!(
        (status, &body["entity"]),
        (StatusCode::OK, &json!("sku")),
        "{body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn duplicate_flag_blocks_approval_until_answered(pool: PgPool) {
    let w = World::new(pool).await;
    let main = [w.main.id];
    let maker_user = w
        .user("maker@example.test", &["catalogue_steward"], &main)
        .await;
    let checker_user = w
        .user("checker@example.test", &["catalogue_steward"], &main)
        .await;
    let maker = As {
        w: &w,
        user: &maker_user,
    };
    let checker = As {
        w: &w,
        user: &checker_user,
    };

    let ingredient = approved(
        &maker,
        &checker,
        "ingredients",
        json!({"name": "Paracetamol"}),
    )
    .await;
    let formulation = approved(
        &maker,
        &checker,
        "formulations",
        json!({
            "ingredients": [{"ingredient_id": ingredient["id"], "strength": {"amount": "500", "unit": "mg"}}],
            "dosage_form": "tablet", "route": "oral", "release_type": "immediate",
        }),
    )
    .await;
    let manufacturer = approved(&maker, &checker, "manufacturers", json!({"name": "Cosmos"})).await;
    let product = json!({"kind": "medicine", "formulation_id": formulation["id"], "manufacturer_id": manufacturer["id"]});
    let first = approved(&maker, &checker, "products", product.clone()).await;
    let (status, twin) = maker.create("products", product).await;
    assert_eq!(status, StatusCode::CREATED, "{twin}");
    let twin_id = twin["id"].as_str().expect("id");
    let (status, flags) = maker
        .get(&format!("products/{twin_id}/duplicate-flags"))
        .await;
    assert_eq!(status, StatusCode::OK, "{flags}");
    assert_eq!(flags.as_array().map(Vec::len), Some(1), "{flags}");
    assert_eq!(flags[0]["candidate_id"], first["id"], "{flags}");

    maker.step("products", &twin["id"], "submit").await;
    let (status, body) = checker.step("products", &twin["id"], "approve").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("DUPLICATE_UNRESOLVED"))
    );

    fn resolve<'a>(who: &'a TestUser, flag: &Value) -> Call<'a> {
        Call::post(format!(
            "/api/v1/catalogue/duplicate-flags/{}/resolve",
            flag["id"].as_str().expect("flag id")
        ))
        .token(&who.token)
        .json(json!({"expected_version": flag["version"], "resolution": "not_duplicate", "note": "checked"}))
    }
    let (status, body) = resolve(&maker_user, &flags[0]).send(&w.app).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, Some("SELF_APPROVAL"))
    );
    let (status, body) = resolve(&checker_user, &flags[0]).send(&w.app).await;
    assert_eq!(
        (status, &body["resolution"]),
        (StatusCode::OK, &json!("not_duplicate")),
        "{body}"
    );
    let (status, body) = checker.step("products", &twin["id"], "approve").await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn malformed_bodies_name_the_field(pool: PgPool) {
    let w = World::new(pool).await;
    let maker_user = w
        .user("maker@example.test", &["catalogue_steward"], &[w.main.id])
        .await;
    let maker = As {
        w: &w,
        user: &maker_user,
    };
    let product = json!({
        "kind": "device", "manufacturer_id": uuid::Uuid::new_v4(), "name": "Syringe",
        "device_attributes": {"gauge": "wide"},
    });
    let (status, body) = maker.create("products", product).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["details"]["fields"][0]["field"], "device_attributes.gauge",
        "{body}"
    );

    let formulation = json!({
        "ingredients": [{"ingredient_id": uuid::Uuid::new_v4(), "strength": {"amount": "5"}}],
        "dosage_form": "tablet", "route": "oral", "release_type": "immediate",
    });
    let (status, body) = maker.create("formulations", formulation).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["details"]["fields"][0]["field"], "ingredients[0].strength",
        "{body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_retry_with_an_explicit_null_replays(pool: PgPool) {
    let w = World::new(pool).await;
    let maker_user = w
        .user("maker@example.test", &["catalogue_steward"], &[w.main.id])
        .await;
    let create = |body: Value| {
        Call::post("/api/v1/catalogue/manufacturers")
            .token(&maker_user.token)
            .idempotency("same-key")
            .json(body)
    };
    let (status, first) = create(json!({"name": "Cosmos"})).send(&w.app).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let (status, again) = create(json!({"country_code": null, "name": "Cosmos"}))
        .send(&w.app)
        .await;
    assert_eq!(
        (status, &again["id"]),
        (StatusCode::CREATED, &first["id"]),
        "{again}"
    );
}
