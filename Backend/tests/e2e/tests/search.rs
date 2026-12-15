//! Catalogue search over HTTP (increment 2c, reduced): approved products only, best match
//! first, each saying how it matched. Every name here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

struct As<'a> {
    w: &'a World,
    user: &'a TestUser,
}

impl As<'_> {
    async fn create(&self, collection: &str, body: Value) -> Value {
        let (status, record) = Call::post(format!("/api/v1/catalogue/{collection}"))
            .token(&self.user.token)
            .idempotency(&uuid::Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{record}");
        record
    }

    async fn step(&self, collection: &str, record: &Value, step: &str) {
        let (status, body) = Call::post(format!(
            "/api/v1/catalogue/{collection}/{}/{step}",
            record["id"].as_str().expect("id")
        ))
        .token(&self.user.token)
        .idempotency(&uuid::Uuid::new_v4().to_string())
        .json(json!({}))
        .send(&self.w.app)
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn search(&self, query: &str) -> (StatusCode, Value) {
        Call::get(format!("/api/v1/catalogue/search?{query}"))
            .token(&self.user.token)
            .send(&self.w.app)
            .await
    }
}

/// Drafted by `maker`, submitted, and approved by `checker`.
async fn approved(maker: &As<'_>, checker: &As<'_>, collection: &str, body: Value) -> Value {
    let record = maker.create(collection, body).await;
    maker.step(collection, &record, "submit").await;
    checker.step(collection, &record, "approve").await;
    record
}

/// `(display_label, tier, matched_on)` of each hit, in order.
fn hits(body: &Value) -> Vec<(String, String, String)> {
    body["items"]
        .as_array()
        .unwrap_or_else(|| panic!("{body}"))
        .iter()
        .map(|h| {
            let text = |k: &str| h[k].as_str().unwrap_or_default().to_owned();
            (text("display_label"), text("tier"), text("matched_on"))
        })
        .collect()
}

fn hit(label: &str, tier: &str, matched_on: &str) -> (String, String, String) {
    (label.into(), tier.into(), matched_on.into())
}

#[sqlx::test(migrations = "../../migrations")]
async fn search_finds_approved_products_best_match_first(pool: PgPool) {
    let w = World::new(pool).await;
    let main = [w.main.id];
    let maker_user = w.user("maker@example.test", CATALOGUE_EDITOR, &[]).await;
    let checker_user = w.user("checker@example.test", CATALOGUE_EDITOR, &[]).await;
    let agent_user = w
        .user("agent@example.test", &["telesales_agent"], &main)
        .await;
    // A system administrator manages users, not the catalogue.
    let nobody_user = w.admin("admin@example.test").await;
    let maker = As {
        w: &w,
        user: &maker_user,
    };
    let checker = As {
        w: &w,
        user: &checker_user,
    };
    let agent = As {
        w: &w,
        user: &agent_user,
    };
    let nobody = As {
        w: &w,
        user: &nobody_user,
    };

    let synthamox = approved(
        &maker,
        &checker,
        "ingredients",
        json!({"name": "Synthamox"}),
    )
    .await;
    let clavutest = approved(
        &maker,
        &checker,
        "ingredients",
        json!({"name": "Clavutest"}),
    )
    .await;
    let strength = |i: &Value, amount: &str| json!({"ingredient_id": i["id"], "strength": {"amount": amount, "unit": "mg"}});
    let formulation = |parts: Vec<Value>, form: &str| json!({"ingredients": parts, "dosage_form": form, "route": "oral", "release_type": "immediate"});
    let f500 = approved(
        &maker,
        &checker,
        "formulations",
        formulation(vec![strength(&synthamox, "500")], "capsule"),
    )
    .await;
    let f5000 = approved(
        &maker,
        &checker,
        "formulations",
        formulation(vec![strength(&synthamox, "5000")], "capsule"),
    )
    .await;
    let combo = approved(
        &maker,
        &checker,
        "formulations",
        formulation(
            vec![strength(&synthamox, "500"), strength(&clavutest, "125")],
            "tablet",
        ),
    )
    .await;
    let mf = approved(
        &maker,
        &checker,
        "manufacturers",
        json!({"name": "Synthetic Pharma Ltd"}),
    )
    .await;
    let brand = approved(
        &maker,
        &checker,
        "brands",
        json!({"name": "Moxitest", "manufacturer_id": mf["id"]}),
    )
    .await;

    let branded = approved(
        &maker,
        &checker,
        "products",
        json!({"kind": "medicine", "formulation_id": f500["id"], "manufacturer_id": mf["id"],
               "brand_id": brand["id"], "atc_code": "j01ca04"}),
    )
    .await;
    // Imported-style: no manufacturer yet, known by its source wording.
    let unverified = approved(
        &maker,
        &checker,
        "products",
        json!({"kind": "medicine", "formulation_id": f5000["id"],
               "original_label": "Synthamox Forte 5g Caps"}),
    )
    .await;
    let combined = approved(
        &maker,
        &checker,
        "products",
        json!({"kind": "medicine", "formulation_id": combo["id"], "manufacturer_id": mf["id"],
               "atc_code": "J01CR02"}),
    )
    .await;
    let syringe = approved(
        &maker,
        &checker,
        "products",
        json!({"kind": "device", "manufacturer_id": mf["id"], "name": "Synthetic Syringe 5 ml",
               "device_attributes": {"capacity": {"amount": "5", "unit": "ml"}, "sterile": true}}),
    )
    .await;
    let pad = approved(
        &maker,
        &checker,
        "products",
        json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Aardvark Moxitest Pad"}),
    )
    .await;
    // An ATC code is for medicines, and must be one code.
    for (body, field) in [
        (
            json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthetic Gauze",
                "atc_code": "J01"}),
            "atc_code",
        ),
        (
            json!({"kind": "medicine", "formulation_id": combo["id"], "original_label": "Combo",
                "atc_code": "J01CA04 / J01CR02"}),
            "atc_code",
        ),
    ] {
        let (status, refused) = Call::post("/api/v1/catalogue/products")
            .token(&maker_user.token)
            .idempotency(&uuid::Uuid::new_v4().to_string())
            .json(body)
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["details"]["fields"][0]["field"], field, "{refused}");
    }
    // Not approved: never found.
    maker
        .create(
            "products",
            json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthamox Draft Swab"}),
        )
        .await;
    // One approved SKU and one draft SKU on the branded product.
    let sku = approved(
        &maker,
        &checker,
        "skus",
        json!({"product_id": branded["id"], "base_unit": "capsule", "presentation": "box"}),
    )
    .await;
    maker
        .create(
            "skus",
            json!({"product_id": branded["id"], "base_unit": "capsule", "presentation": "blister"}),
        )
        .await;

    let label = |p: &Value| p["display_label"].as_str().expect("label").to_owned();
    let (branded_l, unverified_l, combined_l, syringe_l, pad_l) = (
        label(&branded),
        label(&unverified),
        label(&combined),
        label(&syringe),
        label(&pad),
    );

    // An ATC group finds every code in it; the full code only its own.
    let (status, body) = agent.search("q=J01").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let mut atc_group = vec![
        hit(&branded_l, "atc_code", "atc_code"),
        hit(&combined_l, "atc_code", "atc_code"),
    ];
    atc_group.sort();
    assert_eq!(hits(&body), atc_group);
    assert_eq!(body["truncated"], false);
    let (_, body) = agent.search("q=+j01ca04+").await;
    assert_eq!(hits(&body), [hit(&branded_l, "atc_code", "atc_code")]);
    // "J0" is not a code at any kept level, so it finds nothing by code.
    let (_, partial) = agent.search("q=J0").await;
    assert_eq!(hits(&partial), []);

    // The hit carries what a counter screen needs, and approved SKUs only.
    let first = &body["items"][0];
    assert_eq!(first["product_id"], branded["id"]);
    assert_eq!(first["kind"], "medicine");
    assert_eq!(first["atc_code"], "J01CA04");
    assert_eq!(first["brand_name"], "Moxitest");
    assert_eq!(first["manufacturer_name"], "Synthetic Pharma Ltd");
    assert_eq!(first["manufacturer_verified"], true);
    assert_eq!(first["generic_names"], json!(["Synthamox"]));
    assert_eq!(
        (
            &first["dosage_form"],
            &first["route"],
            &first["release_type"]
        ),
        (&json!("capsule"), &json!("oral"), &json!("immediate"))
    );
    assert_eq!(
        first["skus"],
        json!([{"id": sku["id"], "stock_code": sku["stock_code"],
                "display_label": sku["display_label"], "base_unit": "capsule",
                "stock": null}])
    );
    // No branch asked for: stock is not shown, never as zero.
    assert_eq!(
        (&first["available"], &body["branch_id"]),
        (&Value::Null, &Value::Null)
    );

    // A brand, exactly, in any case, before a product that only has the word (whose label
    // sorts first).
    let (_, body) = agent.search("q=MOXITEST").await;
    assert_eq!(
        hits(&body),
        [
            hit(&branded_l, "exact", "brand"),
            hit(&pad_l, "words", "words")
        ]
    );

    // A generic, exactly: every product with it, by label; the draft swab is not found.
    let (_, body) = agent.search("q=synthamox").await;
    let mut with_generic = vec![
        hit(&branded_l, "exact", "generic"),
        hit(&unverified_l, "exact", "generic"),
        hit(&combined_l, "exact", "generic"),
    ];
    with_generic.sort();
    assert_eq!(hits(&body), with_generic);
    let combo_hit = &body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|h| h["product_id"] == combined["id"])
        .expect("combination")
        .clone();
    assert_eq!(
        combo_hit["generic_names"],
        json!(["Clavutest", "Synthamox"])
    );
    assert_eq!(combo_hit["skus"], json!([]));
    let lone = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|h| h["product_id"] == unverified["id"])
        .expect("unverified")
        .clone();
    assert_eq!(lone["manufacturer_name"], Value::Null);
    assert_eq!(lone["manufacturer_verified"], false);
    assert_eq!(lone["original_label"], "Synthamox Forte 5g Caps");

    // The start of a generic, and of the source wording (punctuation aside).
    let (_, body) = agent.search("q=clav").await;
    assert_eq!(hits(&body), [hit(&combined_l, "prefix", "generic")]);
    let (_, body) = agent.search("q=synthamox-forte").await;
    assert_eq!(hits(&body), [hit(&unverified_l, "prefix", "source_label")]);

    // Words in any order; a number is never cut, so 500 does not find 5000.
    let (_, body) = agent.search("q=500+synthamox").await;
    let mut five_hundred = vec![
        hit(&branded_l, "words", "words"),
        hit(&combined_l, "words", "words"),
    ];
    five_hundred.sort();
    assert_eq!(hits(&body), five_hundred, "{body}");
    let (_, body) = agent.search("q=synthamox+500").await;
    let found: Vec<String> = hits(&body).into_iter().map(|h| h.0).collect();
    assert!(found.contains(&combined_l), "{body}");
    assert!(!found.contains(&unverified_l), "5000 mg is not 500: {body}");
    let (_, body) = agent.search("q=syringe").await;
    assert_eq!(hits(&body), [hit(&syringe_l, "words", "words")]);
    let (_, body) = agent.search("q=swab").await;
    assert_eq!(hits(&body), []);

    // Better tiers first: "synthetic" starts the syringe's name, and is a word of none else.
    let (_, body) = agent.search("q=synthetic+syringe+5").await;
    assert_eq!(hits(&body), [hit(&syringe_l, "prefix", "name")]);

    // A full page says more matched.
    let (_, body) = agent.search("q=synthamox&limit=2").await;
    assert_eq!(hits(&body), with_generic[..2]);
    assert_eq!(body["truncated"], true);
    let (_, body) = agent.search("q=synthamox&limit=3").await;
    assert_eq!(body["truncated"], false);

    // Refused: too little to search on, a limit out of range, no catalogue.read.
    for query in [
        "q=a",
        "q=+-+",
        "",
        "q=synthamox&limit=0",
        "q=synthamox&limit=51",
    ] {
        let (status, body) = agent.search(query).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{query}: {body}");
    }
    let (status, _) = nobody.search("q=synthamox").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn order_entry_narrows_by_form_and_strength_and_lists_alternatives(pool: PgPool) {
    let w = World::new(pool).await;
    let main = [w.main.id];
    let maker_user = w.user("maker@example.test", CATALOGUE_EDITOR, &[]).await;
    let checker_user = w.user("checker@example.test", CATALOGUE_EDITOR, &[]).await;
    let agent_user = w
        .user("agent@example.test", &["telesales_agent"], &main)
        .await;
    let maker = As {
        w: &w,
        user: &maker_user,
    };
    let checker = As {
        w: &w,
        user: &checker_user,
    };
    let agent = As {
        w: &w,
        user: &agent_user,
    };
    let para = approved(
        &maker,
        &checker,
        "ingredients",
        json!({"name": "Paratestamol"}),
    )
    .await;
    let formulation = |amount: &str, form: &str| {
        json!({"ingredients": [{"ingredient_id": para["id"],
                                "strength": {"amount": amount, "unit": "mg"}}],
               "dosage_form": form, "route": "oral", "release_type": "immediate"})
    };
    let tab500 = approved(
        &maker,
        &checker,
        "formulations",
        formulation("500", "tablet"),
    )
    .await;
    let tab250 = approved(
        &maker,
        &checker,
        "formulations",
        formulation("250", "tablet"),
    )
    .await;
    let mf = approved(
        &maker,
        &checker,
        "manufacturers",
        json!({"name": "Synthetic Pharma Ltd"}),
    )
    .await;
    let brand = approved(
        &maker,
        &checker,
        "brands",
        json!({"name": "Panatest", "manufacturer_id": mf["id"]}),
    )
    .await;
    let branded = approved(
        &maker,
        &checker,
        "products",
        json!({"kind": "medicine", "formulation_id": tab500["id"], "manufacturer_id": mf["id"],
               "brand_id": brand["id"]}),
    )
    .await;
    let generic = approved(
        &maker,
        &checker,
        "products",
        json!({"kind": "medicine", "formulation_id": tab500["id"],
               "original_label": "Generic Paratestamol 500 Tabs"}),
    )
    .await;
    let weaker = approved(
        &maker,
        &checker,
        "products",
        json!({"kind": "medicine", "formulation_id": tab250["id"],
               "original_label": "Paratestamol 250 Tabs"}),
    )
    .await;

    // The brand alone, then with its alternatives: same ingredient and strength, another
    // product, after the matches.
    let (s, body) = agent.search("q=panatest").await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["strength"], "500 mg");
    assert_eq!(items[0]["alternative_of"], Value::Null);
    let (_, body) = agent.search("q=panatest&alternatives=true").await;
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "{body}");
    assert_eq!(items[0]["product_id"], branded["id"]);
    assert_eq!(items[1]["product_id"], generic["id"]);
    assert_eq!(items[1]["alternative_of"], branded["id"]);
    assert_eq!(items[1]["strength"], "500 mg");

    // Strength and form narrow the matches.
    let (_, body) = agent.search("q=paratestamol").await;
    assert_eq!(body["items"].as_array().map(Vec::len), Some(3));
    let (_, body) = agent.search("q=paratestamol&strength=250MG").await;
    let items = body["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["product_id"], weaker["id"]);
    let (_, body) = agent
        .search("q=paratestamol&strength=500%20mg&dosage_form=tablet")
        .await;
    assert_eq!(body["items"].as_array().map(Vec::len), Some(2));
    let (_, body) = agent.search("q=paratestamol&dosage_form=syrup").await;
    assert_eq!(body["items"], json!([]));
    let (s, body) = agent.search("q=paratestamol&dosage_form=teapot").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // Available only needs a branch; with one, nothing here has stock.
    let (s, body) = agent.search("q=paratestamol&available_only=true").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = agent
        .search(&format!(
            "q=paratestamol&available_only=true&branch_id={}",
            w.main.id
        ))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["items"], json!([]));
}
