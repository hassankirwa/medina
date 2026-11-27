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

    async fn step_with(
        &self,
        collection: &str,
        id: &Value,
        step: &str,
        key: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        Call::post(format!(
            "/api/v1/catalogue/{collection}/{}/{step}",
            id.as_str().expect("id")
        ))
        .token(&self.user.token)
        .idempotency(key)
        .json(body)
        .send(&self.w.app)
        .await
    }

    /// A review step with a comment and a fresh key.
    async fn step_saying(
        &self,
        collection: &str,
        id: &Value,
        step: &str,
        comment: &str,
    ) -> (StatusCode, Value) {
        let key = uuid::Uuid::new_v4().to_string();
        self.step_with(collection, id, step, &key, json!({"comment": comment}))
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
}

fn code(body: &Value) -> Option<&str> {
    body["code"].as_str()
}

fn act<'a>(w: &'a World, user: &'a TestUser) -> As<'a> {
    As { w, user }
}

fn id(record: &Value) -> &str {
    record["id"].as_str().expect("id")
}

/// Two catalogue stewards: one drafts, the other checks.
async fn stewards(w: &World) -> (TestUser, TestUser) {
    let main = [w.main.id];
    (
        w.user("maker@example.test", &["catalogue_steward"], &main)
            .await,
        w.user("checker@example.test", &["catalogue_steward"], &main)
            .await,
    )
}

fn formulation(ingredient: &Value, amount: &str, release_type: &str) -> Value {
    json!({
        "ingredients": [{"ingredient_id": ingredient["id"], "strength": {"amount": amount, "unit": "mg"}}],
        "dosage_form": "capsule", "route": "oral", "release_type": release_type,
    })
}

fn medicine(formulation: &Value, manufacturer: &Value) -> Value {
    json!({"kind": "medicine", "formulation_id": formulation["id"], "manufacturer_id": manufacturer["id"]})
}

/// Approved "Synthetic Amoxicillin 500 mg capsule" by a synthetic manufacturer (fixtures are
/// marked synthetic so they are never mistaken for verified products).
async fn approved_product(maker: &As<'_>, checker: &As<'_>) -> Value {
    let ingredient = approved(
        maker,
        checker,
        "ingredients",
        json!({"name": "Synthetic Amoxicillin"}),
    )
    .await;
    let f = approved(
        maker,
        checker,
        "formulations",
        formulation(&ingredient, "500", "immediate"),
    )
    .await;
    let m = approved(
        maker,
        checker,
        "manufacturers",
        json!({"name": "Synthetic Pharma Ltd"}),
    )
    .await;
    approved(maker, checker, "products", medicine(&f, &m)).await
}

async fn join_all<F: std::future::Future + Send + 'static>(
    futures: impl Iterator<Item = F>,
) -> Vec<F::Output>
where
    F::Output: Send + 'static,
{
    let handles: Vec<_> = futures.map(tokio::spawn).collect();
    let mut out = vec![];
    for h in handles {
        out.push(h.await.expect("task"));
    }
    out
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

    let auditor = w.admin("admin@example.test").await;
    let (_, events) = Call::get(format!(
        "/api/v1/audit-events?object_type=duplicate_flag&object_id={}",
        id(&flags[0])
    ))
    .token(&auditor.token)
    .send(&w.app)
    .await;
    let checker_id = checker_user.user_id(&w.app).await.to_string();
    assert_eq!(
        (
            &events["items"][0]["action"],
            &events["items"][0]["actor_user_id"]
        ),
        (
            &json!("catalogue.duplicate_flag.resolved"),
            &json!(checker_id)
        ),
        "{events}"
    );
    assert_eq!(
        events["items"].as_array().map(Vec::len),
        Some(1),
        "the refused attempt left no event"
    );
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

// ---------------------------------------------------------------------------
// Visibility and permissions (the 2a gate)
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "../../migrations")]
async fn telesales_sees_a_sku_only_once_approved_and_cannot_change_it(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let agent_user = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let agent = act(&w, &agent_user);

    let product = approved_product(&maker, &checker).await;
    let sku_body =
        json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"});
    let (_, sku) = maker.create("skus", sku_body.clone()).await;
    let path = format!("skus/{}", id(&sku));
    assert_eq!(agent.get(&path).await.0, StatusCode::NOT_FOUND, "draft");
    let (_, page) = agent.get("skus?status=draft").await;
    assert_eq!(
        page["items"],
        json!([]),
        "a reader asking for drafts gets none"
    );
    maker.step("skus", &sku["id"], "submit").await;
    assert_eq!(agent.get(&path).await.0, StatusCode::NOT_FOUND, "in review");

    checker.step("skus", &sku["id"], "approve").await;
    let (status, seen) = agent.get(&path).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert!(
        seen["display_label"]
            .as_str()
            .unwrap_or_default()
            .contains("Synthetic Amoxicillin 500 mg capsule"),
        "{seen}"
    );
    let (_, page) = agent.get("skus").await;
    assert_eq!(page["items"].as_array().map(Vec::len), Some(1));

    // Reading is all telesales may do.
    let forbidden = |(status, body): (StatusCode, Value)| {
        assert_eq!(
            (status, code(&body)),
            (StatusCode::FORBIDDEN, Some("FORBIDDEN")),
            "{body}"
        );
    };
    forbidden(agent.create("skus", sku_body.clone()).await);
    let mut replacement = sku_body;
    replacement["expected_version"] = seen["version"].clone();
    forbidden(agent.replace("skus", &sku["id"], replacement).await);
    forbidden(
        agent
            .step_saying("skus", &sku["id"], "deactivate", "no")
            .await,
    );
    forbidden(agent.get(&format!("{path}/duplicate-flags")).await);
}

#[sqlx::test(migrations = "../../migrations")]
async fn lists_find_records_by_typed_text(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let agent_user = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let agent = act(&w, &agent_user);
    let labels = |page: &Value| -> Vec<String> {
        page["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|r| r["display_label"].as_str().unwrap_or_default().to_owned())
            .collect()
    };

    let product = approved_product(&maker, &checker).await;
    let sku = approved(
        &maker,
        &checker,
        "skus",
        json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"}),
    )
    .await;
    let (_, draft) = maker
        .create(
            "skus",
            json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "bottle"}),
        )
        .await;

    // By a word of the label, ignoring case and punctuation; a stewards sees drafts too.
    let (status, page) = maker.get("skus?q=AMOXICILLIN%20500").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(labels(&page).len(), 2, "{page}");
    let (_, page) = maker.get("products?q=synthetic-amox").await;
    assert_eq!(page["items"][0]["id"], product["id"], "{page}");
    // By stock code, and only from the start of a word.
    let stock_code = sku["stock_code"].as_str().expect("stock code");
    let (_, page) = maker.get(&format!("skus?q={stock_code}")).await;
    assert_eq!(page["items"].as_array().map(Vec::len), Some(1), "{page}");
    let (_, page) = maker.get("skus?q=moxicillin").await;
    assert_eq!(page["items"], json!([]), "not from the middle of a word");

    // The filter never widens what a reader may see.
    let (_, page) = agent.get("skus?q=amoxicillin").await;
    assert_eq!(page["items"].as_array().map(Vec::len), Some(1), "{page}");
    assert_eq!(page["items"][0]["id"], sku["id"]);
    assert_ne!(page["items"][0]["id"], draft["id"]);
    // Blank means no filter; punctuation alone is refused, naming the field.
    let (_, page) = maker.get("skus?q=%20%20").await;
    assert_eq!(page["items"].as_array().map(Vec::len), Some(2), "{page}");
    let (status, body) = maker.get("skus?q=--").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "q", "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn skus_list_by_product(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let agent_user = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let agent = act(&w, &agent_user);
    let ids = |page: &Value| -> Vec<Value> {
        page["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|r| r["id"].clone())
            .collect()
    };

    let medicine = approved_product(&maker, &checker).await;
    let device = approved(
        &maker,
        &checker,
        "products",
        json!({
            "kind": "device",
            "name": "Synthetic Syringe 5 ml",
            "manufacturer_id": medicine["manufacturer_id"],
            "device_attributes": {"capacity": {"amount": "5", "unit": "ml"}},
        }),
    )
    .await;
    let sku = |product: &Value, presentation: &str| json!({"product_id": product["id"], "base_unit": "piece", "presentation": presentation});
    let boxed = approved(&maker, &checker, "skus", sku(&medicine, "box")).await;
    let (_, bottle) = maker.create("skus", sku(&medicine, "bottle")).await;
    let syringe = approved(&maker, &checker, "skus", sku(&device, "box")).await;

    let (status, page) = maker
        .get(&format!("skus?parent_id={}", id(&medicine)))
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(ids(&page), [boxed["id"].clone(), bottle["id"].clone()]);
    let (_, page) = maker.get(&format!("skus?parent_id={}", id(&device))).await;
    assert_eq!(ids(&page), [syringe["id"].clone()]);
    // A reader still sees approved SKUs only.
    let (_, page) = agent
        .get(&format!("skus?parent_id={}", id(&medicine)))
        .await;
    assert_eq!(ids(&page), [boxed["id"].clone()]);
    let (_, page) = maker
        .get(&format!("skus?parent_id={}", uuid::Uuid::now_v7()))
        .await;
    assert_eq!(page["items"], json!([]));
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_route_checks_its_permission(pool: PgPool) {
    let w = World::new(pool).await;
    let admin_user = w.admin("admin@example.test").await;
    let agent_user = w
        .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
        .await;
    let (admin, agent) = (act(&w, &admin_user), act(&w, &agent_user));
    // Permission is checked before any lookup, so made-up IDs are enough.
    let some = json!(uuid::Uuid::new_v4().to_string());
    fn resolve<'a>(user: &'a TestUser, flag: &str) -> Call<'a> {
        Call::post(format!("/api/v1/catalogue/duplicate-flags/{flag}/resolve"))
            .token(&user.token)
            .json(json!({"expected_version": 1, "resolution": "duplicate"}))
    }
    let flag = some.as_str().expect("id");
    let forbidden = |(status, body): (StatusCode, Value), what: &str| {
        assert_eq!(
            (status, code(&body)),
            (StatusCode::FORBIDDEN, Some("FORBIDDEN")),
            "{what}: {body}"
        );
    };

    // No catalogue permission at all: every route is closed.
    forbidden(admin.get("ingredients").await, "list");
    forbidden(
        admin
            .get(&format!("ingredients/{}", some.as_str().expect("id")))
            .await,
        "get",
    );
    forbidden(
        admin
            .get(&format!(
                "ingredients/{}/duplicate-flags",
                some.as_str().expect("id")
            ))
            .await,
        "flags",
    );
    forbidden(
        admin
            .create("ingredients", json!({"name": "Aspirin"}))
            .await,
        "create",
    );
    forbidden(
        admin
            .replace(
                "ingredients",
                &some,
                json!({"expected_version": 1, "name": "Aspirin"}),
            )
            .await,
        "replace",
    );
    for step in ["submit", "approve"] {
        forbidden(admin.step("ingredients", &some, step).await, step);
    }
    forbidden(resolve(&admin_user, flag).send(&w.app).await, "resolve");

    // Read-only: submitting needs `catalogue.draft`, answering a flag `catalogue.approve`.
    forbidden(
        agent.step("ingredients", &some, "submit").await,
        "agent submit",
    );
    forbidden(
        resolve(&agent_user, flag).send(&w.app).await,
        "agent resolve",
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_organization_finds_nothing(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let outsider_user = w
        .user_in(
            &w.other_org,
            "outsider@example.test",
            &["catalogue_steward"],
            &[w.other_branch.id],
        )
        .await;
    let outsider = act(&w, &outsider_user);

    let product = approved_product(&maker, &checker).await;
    let path = format!("products/{}", id(&product));
    let not_found = |(status, body): (StatusCode, Value)| {
        assert_eq!(
            (status, code(&body)),
            (StatusCode::NOT_FOUND, Some("NOT_FOUND")),
            "{body}"
        );
    };
    not_found(outsider.get(&path).await);
    not_found(outsider.get(&format!("{path}/duplicate-flags")).await);
    not_found(
        outsider
            .step_saying("products", &product["id"], "deactivate", "mine now")
            .await,
    );
    let mut body =
        json!({"kind": "other", "manufacturer_id": product["manufacturer_id"], "name": "Gauze"});
    // Referencing another organization's manufacturer is the same as referencing nothing.
    not_found(outsider.create("products", body.clone()).await);
    body["expected_version"] = product["version"].clone();
    not_found(outsider.replace("products", &product["id"], body).await);
    let (_, page) = outsider.get("products").await;
    assert_eq!(page["items"], json!([]));

    // Nor answer one of our duplicate flags.
    let twin_body = json!({"kind": "medicine", "formulation_id": product["formulation_id"], "manufacturer_id": product["manufacturer_id"]});
    let (_, twin) = maker.create("products", twin_body).await;
    let (_, flags) = maker
        .get(&format!("products/{}/duplicate-flags", id(&twin)))
        .await;
    let answer = Call::post(format!(
        "/api/v1/catalogue/duplicate-flags/{}/resolve",
        id(&flags[0])
    ))
    .token(&outsider_user.token)
    .json(json!({"expected_version": flags[0]["version"], "resolution": "not_duplicate"}))
    .send(&w.app)
    .await;
    not_found(answer);
}

// ---------------------------------------------------------------------------
// Review rules
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "../../migrations")]
async fn reject_and_deactivate_need_a_reason_and_history_is_kept(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let clerk_user = w
        .user("clerk@example.test", &["sales_clerk"], &[w.main.id])
        .await;
    let clerk = act(&w, &clerk_user);

    let (_, record) = maker
        .create("ingredients", json!({"name": "Ibuprofn"}))
        .await;
    let rid = &record["id"];
    maker.step("ingredients", rid, "submit").await;
    let (status, body) = checker.step("ingredients", rid, "reject").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, rejected) = checker
        .step_saying("ingredients", rid, "reject", "Spelling: Ibuprofen")
        .await;
    assert_eq!(
        (status, &rejected["status"]),
        (StatusCode::OK, &json!("draft")),
        "{rejected}"
    );

    // Back with the maker, who fixes it and tries again.
    let (status, fixed) = maker
        .replace(
            "ingredients",
            rid,
            json!({"expected_version": rejected["version"], "name": "Ibuprofen"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{fixed}");
    maker.step("ingredients", rid, "submit").await;
    let (status, _) = checker.step("ingredients", rid, "approve").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        clerk.get("ingredients").await.1["items"][0]["name"],
        "Ibuprofen"
    );

    let (status, _) = checker.step("ingredients", rid, "deactivate").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, retired) = checker
        .step_saying(
            "ingredients",
            rid,
            "deactivate",
            "Withdrawn by the supplier",
        )
        .await;
    assert_eq!(
        (status, &retired["status"]),
        (StatusCode::OK, &json!("inactive")),
        "{retired}"
    );
    assert_eq!(
        clerk.get("ingredients").await.1["items"],
        json!([]),
        "inactive is not operational"
    );

    let history: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT action::text, comment FROM catalogue_reviews WHERE entity_id = $1 ORDER BY occurred_at, id",
    )
    .bind(id(&record).parse::<uuid::Uuid>().expect("uuid"))
    .fetch_all(&pool)
    .await
    .expect("history");
    let some = |s: &str| Some(s.to_owned());
    assert_eq!(
        history,
        vec![
            ("submit".into(), None),
            ("reject".into(), some("Spelling: Ibuprofen")),
            ("submit".into(), None),
            ("approve".into(), None),
            ("deactivate".into(), some("Withdrawn by the supplier")),
        ]
    );
    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_id = $1 ORDER BY occurred_at, id",
    )
    .bind(id(&record).parse::<uuid::Uuid>().expect("uuid"))
    .fetch_all(&pool)
    .await
    .expect("audit");
    let expected: Vec<String> = [
        "created",
        "submitted",
        "rejected",
        "updated",
        "submitted",
        "approved",
        "deactivated",
    ]
    .iter()
    .map(|a| format!("catalogue.ingredient.{a}"))
    .collect();
    assert_eq!(audited, expected);
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_drafts_can_be_edited(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));

    let (_, record) = maker
        .create("ingredients", json!({"name": "Cetirizine"}))
        .await;
    let rid = &record["id"];
    let rename = |version: &Value| json!({"expected_version": version, "name": "Levocetirizine"});
    let (_, submitted) = maker.step("ingredients", rid, "submit").await;
    let (status, body) = maker
        .replace("ingredients", rid, rename(&submitted["version"]))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("INVALID_STATE")),
        "in review"
    );

    let (_, approved) = checker.step("ingredients", rid, "approve").await;
    let (status, body) = maker
        .replace("ingredients", rid, rename(&approved["version"]))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("INVALID_STATE")),
        "approved"
    );
    let (_, now) = maker.get(&format!("ingredients/{}", id(&record))).await;
    assert_eq!(
        (&now["name"], &now["version"]),
        (&json!("Cetirizine"), &approved["version"])
    );

    let (_, draft) = maker
        .create("ingredients", json!({"name": "Loratadin"}))
        .await;
    let fix = |version: i64| json!({"expected_version": version, "name": "Loratadine"});
    let (status, _) = maker.replace("ingredients", &draft["id"], fix(1)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = maker.replace("ingredients", &draft["id"], fix(1)).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("VERSION_CONFLICT")),
        "stale"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn approval_waits_for_approved_parents(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));

    let ingredient = approved(
        &maker,
        &checker,
        "ingredients",
        json!({"name": "Metformin"}),
    )
    .await;
    let f = approved(
        &maker,
        &checker,
        "formulations",
        formulation(&ingredient, "500", "extended"),
    )
    .await;
    let (_, manufacturer) = maker.create("manufacturers", json!({"name": "Dawa"})).await;
    let (status, product) = maker.create("products", medicine(&f, &manufacturer)).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "drafts may point at drafts: {product}"
    );
    let (_, sku) = maker
        .create(
            "skus",
            json!({"product_id": product["id"], "base_unit": "tablet", "presentation": "box"}),
        )
        .await;

    let blocked = |(status, body): (StatusCode, Value)| {
        assert_eq!(
            (status, code(&body)),
            (StatusCode::CONFLICT, Some("INCOMPLETE_RECORD")),
            "{body}"
        );
    };
    maker.step("products", &product["id"], "submit").await;
    blocked(checker.step("products", &product["id"], "approve").await);
    maker.step("skus", &sku["id"], "submit").await;
    blocked(checker.step("skus", &sku["id"], "approve").await);

    maker
        .step("manufacturers", &manufacturer["id"], "submit")
        .await;
    checker
        .step("manufacturers", &manufacturer["id"], "approve")
        .await;
    blocked(checker.step("skus", &sku["id"], "approve").await);
    assert_eq!(
        checker.step("products", &product["id"], "approve").await.0,
        StatusCode::OK
    );
    assert_eq!(
        checker.step("skus", &sku["id"], "approve").await.0,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_kind_decides_its_fields(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let ingredient = approved(
        &maker,
        &checker,
        "ingredients",
        json!({"name": "Amoxicillin"}),
    )
    .await;
    let f = approved(
        &maker,
        &checker,
        "formulations",
        formulation(&ingredient, "500", "immediate"),
    )
    .await;
    let mf = approved(&maker, &checker, "manufacturers", json!({"name": "Cosmos"})).await;
    let refused = |(status, body): (StatusCode, Value), field: &str| {
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body["details"]["fields"][0]["field"], field, "{body}");
    };

    let medicine_without_formulation = json!({"kind": "medicine", "manufacturer_id": mf["id"]});
    refused(
        maker.create("products", medicine_without_formulation).await,
        "formulation_id",
    );
    let device_with_ingredients = json!({
        "kind": "device", "manufacturer_id": mf["id"], "formulation_id": f["id"], "name": "Syringe",
        "device_attributes": {"sterile": true},
    });
    refused(
        maker.create("products", device_with_ingredients).await,
        "formulation_id",
    );
    let device_without_attributes =
        json!({"kind": "device", "manufacturer_id": mf["id"], "name": "Syringe"});
    refused(
        maker.create("products", device_without_attributes).await,
        "device_attributes",
    );

    let device = json!({
        "kind": "device", "manufacturer_id": mf["id"], "name": "Syringe 5 ml",
        "device_attributes": {"capacity": {"amount": "5", "unit": "ml"}, "sterile": true},
    });
    let (status, body) = maker.create("products", device).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = maker.create("products", medicine(&f, &mf)).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn same_name_with_a_different_identity_stays_separate(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let ingredient = approved(
        &maker,
        &checker,
        "ingredients",
        json!({"name": "Amoxicillin"}),
    )
    .await;
    let mf = approved(&maker, &checker, "manufacturers", json!({"name": "Cosmos"})).await;
    async fn no_flags(maker: &As<'_>, collection: &str, record: &Value) {
        let (status, flags) = maker
            .get(&format!("{collection}/{}/duplicate-flags", id(record)))
            .await;
        assert_eq!(
            (status, &flags),
            (StatusCode::OK, &json!([])),
            "{collection} {record}"
        );
    }

    // Strength and release type are identity: three formulations, none a duplicate.
    let mut formulations = vec![];
    for (amount, release) in [
        ("500", "immediate"),
        ("250", "immediate"),
        ("500", "extended"),
    ] {
        let f = approved(
            &maker,
            &checker,
            "formulations",
            formulation(&ingredient, amount, release),
        )
        .await;
        no_flags(&maker, "formulations", &f).await;
        formulations.push(f);
    }
    let labels: std::collections::HashSet<String> = formulations
        .iter()
        .map(|f| f["display_label"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(labels.len(), 3, "{labels:?}");

    // One product per formulation, and two packs of one product.
    let product = approved(
        &maker,
        &checker,
        "products",
        medicine(&formulations[0], &mf),
    )
    .await;
    no_flags(&maker, "products", &product).await;
    let (_, p250) = maker
        .create("products", medicine(&formulations[1], &mf))
        .await;
    no_flags(&maker, "products", &p250).await;
    let (_, box_of) = maker
        .create(
            "skus",
            json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"}),
        )
        .await;
    let (_, bottle) = maker
        .create(
            "skus",
            json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "bottle"}),
        )
        .await;
    assert_ne!(box_of["stock_code"], bottle["stock_code"]);
    no_flags(&maker, "skus", &box_of).await;
    no_flags(&maker, "skus", &bottle).await;

    // Control: the same identity again is flagged, so the empty lists above mean something.
    let (_, twin) = maker
        .create("formulations", formulation(&ingredient, "500", "immediate"))
        .await;
    let (_, flags) = maker
        .get(&format!("formulations/{}/duplicate-flags", id(&twin)))
        .await;
    assert_eq!(flags[0]["candidate_id"], formulations[0]["id"], "{flags}");
}

// ---------------------------------------------------------------------------
// Idempotency, races, audit and paging
// ---------------------------------------------------------------------------

async fn count(pool: &PgPool, sql: &'static str, id: &Value) -> i64 {
    sqlx::query_scalar(sql)
        .bind(
            id.as_str()
                .expect("id")
                .parse::<uuid::Uuid>()
                .expect("uuid"),
        )
        .fetch_one(pool)
        .await
        .expect("count")
}

#[sqlx::test(migrations = "../../migrations")]
async fn creates_and_review_steps_replay_by_key(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, _) = stewards(&w).await;
    let maker = act(&w, &m);
    let create = |key: &str, name: &str| {
        Call::post("/api/v1/catalogue/ingredients")
            .token(&m.token)
            .idempotency(key)
            .json(json!({"name": name}))
    };

    let (status, first) = create("c1", "Omeprazole").send(&w.app).await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let (status, again) = create("c1", "Omeprazole").send(&w.app).await;
    assert_eq!(
        (status, &again),
        (StatusCode::CREATED, &first),
        "a replay returns the stored record"
    );
    let (status, body) = create("c1", "Esomeprazole").send(&w.app).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("IDEMPOTENCY_CONFLICT"))
    );
    // The key is per operation: the same key on another collection is a new command.
    let (status, _) = Call::post("/api/v1/catalogue/manufacturers")
        .token(&m.token)
        .idempotency("c1")
        .json(json!({"name": "Omeprazole"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::CREATED);

    let (status, submitted) = maker
        .step_with("ingredients", &first["id"], "submit", "s1", json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{submitted}");
    let (status, replayed) = maker
        .step_with("ingredients", &first["id"], "submit", "s1", json!({}))
        .await;
    assert_eq!(
        (status, &replayed["version"]),
        (StatusCode::OK, &submitted["version"]),
        "{replayed}"
    );
    let reviews = "SELECT count(*) FROM catalogue_reviews WHERE entity_id = $1";
    assert_eq!(
        count(&pool, reviews, &first["id"]).await,
        1,
        "one submit recorded"
    );
    let (_, other) = maker
        .create("ingredients", json!({"name": "Pantoprazole"}))
        .await;
    let (status, body) = maker
        .step_with("ingredients", &other["id"], "submit", "s1", json!({}))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("IDEMPOTENCY_CONFLICT")),
        "{body}"
    );
    assert_eq!(count(&pool, reviews, &other["id"]).await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_creates_with_one_key_make_one_record(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, _) = stewards(&w).await;
    m.user_id(&w.app).await;
    let calls = (0..8).map(|_| {
        let (app, token) = (w.app.clone(), m.token.clone());
        async move {
            Call::post("/api/v1/catalogue/ingredients")
                .token(&token)
                .idempotency("race-key")
                .json(json!({"name": "Salbutamol"}))
                .send(&app)
                .await
        }
    });
    let ids: std::collections::HashSet<String> = join_all(calls)
        .await
        .into_iter()
        .map(|(status, body)| {
            assert_eq!(status, StatusCode::CREATED, "{body}");
            id(&body).to_owned()
        })
        .collect();
    assert_eq!(ids.len(), 1, "every retry returns the same record");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM ingredients")
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(rows, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn checkers_approving_and_rejecting_at_once_decide_once(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, _) = stewards(&w).await;
    let maker = act(&w, &m);
    let mut checkers = vec![];
    for n in 0..4 {
        let user = w
            .user(
                &format!("checker{n}@example.test"),
                &["catalogue_steward"],
                &[w.main.id],
            )
            .await;
        user.user_id(&w.app).await;
        checkers.push(user.token);
    }
    let (_, record) = maker
        .create("ingredients", json!({"name": "Furosemide"}))
        .await;
    maker.step("ingredients", &record["id"], "submit").await;

    // Spawned, so the eight requests overlap; joined in one task they ran one after another
    // and passed even with the row lock removed.
    // Half approve, half reject: exactly one decision may land.
    let calls = (0..8).map(|n| {
        let (step, body) = if n % 2 == 0 {
            ("approve", json!({}))
        } else {
            ("reject", json!({"comment": "Racing reject"}))
        };
        let path = format!("/api/v1/catalogue/ingredients/{}/{step}", id(&record));
        let (app, token) = (w.app.clone(), checkers[n % 4].clone());
        async move {
            Call::post(path)
                .token(&token)
                .idempotency(&format!("decide-{n}"))
                .json(body)
                .send(&app)
                .await
        }
    });
    let results = join_all(calls).await;
    let wins = results.iter().filter(|(s, _)| *s == StatusCode::OK).count();
    assert_eq!(wins, 1, "{results:?}");
    for (status, body) in results.iter().filter(|(s, _)| *s != StatusCode::OK) {
        assert_eq!(
            (*status, code(body)),
            (StatusCode::CONFLICT, Some("INVALID_STATE")),
            "{body}"
        );
    }
    let decisions = "SELECT count(*) FROM catalogue_reviews WHERE entity_id = $1 AND action IN ('approve', 'reject')";
    assert_eq!(count(&pool, decisions, &record["id"]).await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_command_leaves_audit_evidence(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let auditor = w.admin("admin@example.test").await;
    let (maker_id, checker_id) = (m.user_id(&w.app).await, c.user_id(&w.app).await);

    let (_, record) = maker
        .create("ingredients", json!({"name": "Atenolo"}))
        .await;
    let (_, fixed) = maker
        .replace(
            "ingredients",
            &record["id"],
            json!({"expected_version": record["version"], "name": "Atenolol"}),
        )
        .await;
    assert_eq!(fixed["name"], "Atenolol", "{fixed}");
    maker.step("ingredients", &record["id"], "submit").await;
    checker.step("ingredients", &record["id"], "approve").await;

    let (status, events) = Call::get(format!(
        "/api/v1/audit-events?object_type=ingredient&object_id={}",
        id(&record)
    ))
    .token(&auditor.token)
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::OK, "{events}");
    let mut seen: Vec<(String, String)> = events["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|e| {
            (
                e["action"].as_str().unwrap_or_default().to_owned(),
                e["actor_user_id"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    seen.sort();
    let by = |action: &str, who: &medina_domain::shared::ids::UserId| {
        (format!("catalogue.ingredient.{action}"), who.to_string())
    };
    assert_eq!(
        seen,
        vec![
            by("approved", &checker_id),
            by("created", &maker_id),
            by("submitted", &maker_id),
            by("updated", &maker_id),
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn lists_page_oldest_first(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, _) = stewards(&w).await;
    let maker = act(&w, &m);
    let names = ["Drug A", "Drug B", "Drug C", "Drug D", "Drug E"];
    for name in names {
        let (status, body) = maker.create("ingredients", json!({"name": name})).await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    let (mut seen, mut pages, mut after) = (vec![], 0, String::new());
    loop {
        let (status, page) = maker
            .get(&format!("ingredients?status=draft&limit=2{after}"))
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        pages += 1;
        for item in page["items"].as_array().expect("items") {
            seen.push(item["name"].as_str().unwrap_or_default().to_owned());
        }
        match page["next_cursor"].as_str() {
            Some(cursor) => after = format!("&after={cursor}"),
            None => break,
        }
    }
    assert_eq!((seen, pages), (names.map(String::from).to_vec(), 3));
    assert_eq!(
        maker.get("ingredients?status=approved").await.1["items"],
        json!([])
    );

    for bad in [
        "ingredients?limit=0",
        "ingredients?limit=201",
        "ingredients?status=pending",
    ] {
        let (status, body) = maker.get(bad).await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::UNPROCESSABLE_ENTITY, Some("VALIDATION_FAILED")),
            "{bad}: {body}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_late_replay_returns_the_stored_result_not_a_new_check(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let (_, record) = maker
        .create("ingredients", json!({"name": "Digoxin"}))
        .await;
    let submit = || maker.step_with("ingredients", &record["id"], "submit", "late", json!({}));
    let (status, submitted) = submit().await;
    assert_eq!(status, StatusCode::OK, "{submitted}");
    checker.step("ingredients", &record["id"], "approve").await;

    // The record is approved now; a retried submit must not be re-judged against that.
    let (status, replayed) = submit().await;
    assert_eq!(
        (status, &replayed),
        (StatusCode::OK, &submitted),
        "{replayed}"
    );
    let submits =
        "SELECT count(*) FROM catalogue_reviews WHERE entity_id = $1 AND action = 'submit'";
    assert_eq!(count(&pool, submits, &record["id"]).await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_users_key_conflicts_instead_of_replaying(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    fn create(user: &TestUser) -> Call<'_> {
        Call::post("/api/v1/catalogue/ingredients")
            .token(&user.token)
            .idempotency("shared-key")
            .json(json!({"name": "Warfarin"}))
    }
    let (status, mine) = create(&m).send(&w.app).await;
    assert_eq!(status, StatusCode::CREATED, "{mine}");
    // Same key and body from someone else: never hand them the first user's result.
    let (status, body) = create(&c).send(&w.app).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("IDEMPOTENCY_CONFLICT")),
        "{body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_confirmed_duplicate_stays_blocked_and_flags_are_versioned(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let product = approved_product(&maker, &checker).await;
    let body = json!({"kind": "medicine", "formulation_id": product["formulation_id"], "manufacturer_id": product["manufacturer_id"]});
    let (_, twin) = maker.create("products", body).await;
    let (_, flags) = maker
        .get(&format!("products/{}/duplicate-flags", id(&twin)))
        .await;
    let flag = &flags[0];
    let resolve = |version: &Value, resolution: &str| {
        Call::post(format!(
            "/api/v1/catalogue/duplicate-flags/{}/resolve",
            id(flag)
        ))
        .token(&c.token)
        .json(json!({"expected_version": version, "resolution": resolution}))
    };

    let stale = json!(flag["version"].as_i64().expect("version") + 1);
    let (status, body) = resolve(&stale, "duplicate").send(&w.app).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("VERSION_CONFLICT")),
        "{body}"
    );
    let (status, answered) = resolve(&flag["version"], "duplicate").send(&w.app).await;
    assert_eq!(
        (status, &answered["resolution"]),
        (StatusCode::OK, &json!("duplicate")),
        "{answered}"
    );
    // Answered once: flipping it would unblock a confirmed copy on one person's say.
    let (status, body) = resolve(&answered["version"], "not_duplicate")
        .send(&w.app)
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("INVALID_STATE")),
        "{body}"
    );
    let (_, flags) = maker
        .get(&format!("products/{}/duplicate-flags", id(&twin)))
        .await;
    assert_eq!(
        (&flags[0]["resolution"], &flags[0]["version"]),
        (&json!("duplicate"), &answered["version"])
    );
    // The database refuses it too, for writers that bypass the application.
    let flipped = sqlx::query(
        "UPDATE catalogue_duplicate_flags SET resolution = 'not_duplicate' WHERE id = $1",
    )
    .bind(id(flag).parse::<uuid::Uuid>().expect("uuid"))
    .execute(&pool)
    .await;
    assert!(flipped.is_err(), "answered flags are fixed in the database");

    maker.step("products", &twin["id"], "submit").await;
    let (status, body) = checker.step("products", &twin["id"], "approve").await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, Some("DUPLICATE_UNRESOLVED")),
        "{body}"
    );
    let (status, body) = checker
        .step_saying(
            "products",
            &twin["id"],
            "reject",
            "Copy of the approved product",
        )
        .await;
    assert_eq!(
        (status, &body["status"]),
        (StatusCode::OK, &json!("draft")),
        "{body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_review_steps_with_one_key_run_once(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, _) = stewards(&w).await;
    let maker = act(&w, &m);
    let (_, record) = maker
        .create("ingredients", json!({"name": "Synthetic Prednisolone"}))
        .await;
    let path = format!("/api/v1/catalogue/ingredients/{}/submit", id(&record));
    let calls = (0..8).map(|_| {
        let (app, token, path) = (w.app.clone(), m.token.clone(), path.clone());
        async move {
            Call::post(path)
                .token(&token)
                .idempotency("submit-once")
                .json(json!({}))
                .send(&app)
                .await
        }
    });
    let versions: std::collections::HashSet<i64> = join_all(calls)
        .await
        .into_iter()
        .map(|(status, body)| {
            assert_eq!(status, StatusCode::OK, "{body}");
            body["version"].as_i64().expect("version")
        })
        .collect();
    assert_eq!(versions.len(), 1, "every retry returns the same result");
    let reviews = "SELECT count(*) FROM catalogue_reviews WHERE entity_id = $1";
    assert_eq!(count(&pool, reviews, &record["id"]).await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn racing_creates_of_one_name_make_one_record(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, _) = stewards(&w).await;
    m.user_id(&w.app).await;
    let calls = (0..8).map(|n| {
        let (app, token) = (w.app.clone(), m.token.clone());
        async move {
            Call::post("/api/v1/catalogue/ingredients")
                .token(&token)
                .idempotency(&format!("name-race-{n}"))
                .json(json!({"name": "Synthetic Salbutamol"}))
                .send(&app)
                .await
        }
    });
    let results = join_all(calls).await;
    let created = results
        .iter()
        .filter(|(s, _)| *s == StatusCode::CREATED)
        .count();
    assert_eq!(created, 1, "{results:?}");
    for (status, body) in results.iter().filter(|(s, _)| *s != StatusCode::CREATED) {
        assert_eq!(
            (*status, code(body)),
            (StatusCode::CONFLICT, Some("DUPLICATE_CODE")),
            "{body}"
        );
    }
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM ingredients")
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(rows, 1);
}

// 2b.2: base units come from the organization's unit list (ADR 0010 §2).
#[sqlx::test(migrations = "../../migrations")]
async fn a_base_unit_must_be_a_listed_discrete_unit(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let product = approved_product(&maker, &checker).await;
    let sku = |unit: &str| json!({"product_id": product["id"], "base_unit": unit, "presentation": format!("box of {unit}")});

    let (status, body) = maker.create("skus", sku("spoonful")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "base_unit", "{body}");

    // A steward-added measured unit exists but cannot be a base unit yet.
    sqlx::query(
        "INSERT INTO inventory_units (organization_id, code, name, discrete)
         VALUES ($1, 'millilitre', 'Millilitre', false)",
    )
    .bind(w.org.id.as_uuid())
    .execute(&pool)
    .await
    .expect("test setup query");
    let (status, body) = maker.create("skus", sku("millilitre")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "base_unit", "{body}");

    // Another organization's list does not count: units are per organization.
    sqlx::query(
        "INSERT INTO inventory_units (organization_id, code, name, discrete)
         VALUES ($1, 'blister', 'Blister', true)",
    )
    .bind(w.other_org.id.as_uuid())
    .execute(&pool)
    .await
    .expect("test setup query");
    let (status, body) = maker.create("skus", sku("blister")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (status, body) = maker.create("skus", sku("capsule")).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
}

// ---------------------------------------------------------------------------
// Unverified manufacturers (2d.R1, ADR 0011)
// ---------------------------------------------------------------------------

#[sqlx::test(migrations = "../../migrations")]
async fn an_unverified_product_is_known_by_its_source_wording(pool: PgPool) {
    let w = World::new(pool).await;
    let (m, c) = stewards(&w).await;
    let (maker, checker) = (act(&w, &m), act(&w, &c));
    let verified = approved_product(&maker, &checker).await;
    let unverified = |label: &str| json!({"kind": "medicine", "formulation_id": verified["formulation_id"], "original_label": label});
    let flags = |record: &Value| format!("products/{}/duplicate-flags", id(record));

    // Without a manufacturer, the source wording is required: it is what identifies it.
    let mut bare = unverified("x");
    bare.as_object_mut()
        .expect("object")
        .remove("original_label");
    let (status, body) = maker.create("products", bare).await;
    assert_eq!(
        (status, body["details"]["fields"][0]["field"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("original_label")),
        "{body}"
    );

    let (status, first) = maker
        .create("products", unverified("SYNTH AMOXY 500MG CAPS 100S"))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    assert_eq!(
        (&first["manufacturer_id"], &first["manufacturer_verified"]),
        (&Value::Null, &json!(false)),
        "{first}"
    );
    assert_eq!(verified["manufacturer_verified"], true, "{verified}");
    // Not a duplicate of the verified product of the same formulation.
    assert_eq!(maker.get(&flags(&first)).await.1, json!([]));

    // The same wording, typed differently, is a possible duplicate; other wording is not.
    let (_, again) = maker
        .create("products", unverified("Synth Amoxy 500mg caps, 100s"))
        .await;
    let (_, found) = maker.get(&flags(&again)).await;
    assert_eq!(found[0]["candidate_id"], first["id"], "{found}");
    let (_, other) = maker
        .create("products", unverified("SYNTH AMOXICILLIN 500MG CAPSULES"))
        .await;
    assert_eq!(maker.get(&flags(&other)).await.1, json!([]));

    // A brand with a known owner settles the manufacturer; an ownerless brand is fine.
    let owned = approved(
        &maker,
        &checker,
        "brands",
        json!({"name": "Synthetic Amoxil", "manufacturer_id": verified["manufacturer_id"]}),
    )
    .await;
    let mut branded = unverified("SYNTH AMOXIL 500MG CAPS");
    branded["brand_id"] = owned["id"].clone();
    let (status, body) = maker.create("products", branded.clone()).await;
    assert_eq!(
        (status, body["details"]["fields"][0]["field"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("brand_id")),
        "{body}"
    );
    let free = approved(
        &maker,
        &checker,
        "brands",
        json!({"name": "Synthetic Moxy"}),
    )
    .await;
    branded["brand_id"] = free["id"].clone();
    let (status, body) = maker.create("products", branded).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // Approved by a second steward like any product, still marked unverified, and it can
    // carry SKUs.
    maker.step("products", &other["id"], "submit").await;
    let (status, approved_other) = checker.step("products", &other["id"], "approve").await;
    assert_eq!(status, StatusCode::OK, "{approved_other}");
    assert_eq!(
        (
            &approved_other["status"],
            &approved_other["manufacturer_verified"]
        ),
        (&json!("approved"), &json!(false))
    );
    let (status, sku) = maker
        .create(
            "skus",
            json!({"product_id": other["id"], "base_unit": "capsule", "presentation": "pack of 100"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{sku}");
}
