//! The prototype walkthrough over HTTP (increment 7.5, ADR 0013): from a new medicine and a
//! new supplier to stock a telesales agent can sell, each step taken by the person whose job
//! it is, and each check that stops one person doing it all.
//!
//! Medicines, suppliers, lots and documents here are made up ("Synthamox", "SYN-…").

use std::collections::BTreeSet;

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

const RECEIVED_ON: &str = "2026-11-20";

async fn post(w: &World, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
    Call::post(path)
        .token(&user.token)
        .idempotency(&uuid::Uuid::new_v4().to_string())
        .json(body)
        .send(&w.app)
        .await
}

async fn get(w: &World, user: &TestUser, path: &str) -> (StatusCode, Value) {
    Call::get(path).token(&user.token).send(&w.app).await
}

async fn ok(w: &World, user: &TestUser, path: &str, body: Value) -> Value {
    let (status, after) = post(w, user, path, body).await;
    assert!(status.is_success(), "{path}: {status} {after}");
    after
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

/// The one SKU's stock in a search for `q` at MAIN, as `(available, on_hand)`.
async fn found(w: &World, agent: &TestUser, q: &str) -> (Value, Value) {
    let (status, body) = get(
        w,
        agent,
        &format!(
            "/api/v1/catalogue/search?q={q}&branch_id={}",
            w.main.id.as_uuid()
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"].as_array().map(Vec::len), Some(1), "{body}");
    let hit = &body["items"][0];
    let stock = &hit["skus"][0]["stock"];
    // The product's figure is the sum of its SKUs', here the one.
    assert_eq!(hit["available"], stock["available"], "{hit}");
    (stock["available"].clone(), stock["on_hand"].clone())
}

#[sqlx::test(migrations = "../../migrations")]
async fn from_a_new_supplier_to_stock_in_search(pool: PgPool) {
    let w = World::new(pool).await;
    let main = [w.main.id];
    let admin = w.admin("admin@example.test").await;
    let buyer = w
        .user("buyer@example.test", &["procurement_officer"], &main)
        .await;
    let director = w.user("director@example.test", &["director"], &main).await;
    let clerk = w
        .user("clerk@example.test", &["receiving_clerk"], &main)
        .await;
    let verifier = w
        .user("verifier@example.test", &["receiving_verifier"], &main)
        .await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &main)
        .await;
    let auditor = w.user("auditor@example.test", &["auditor"], &main).await;

    // 1. Two stewards add the medicine: one drafts, the other approves. It is bought by
    //    the box of 100 capsules and sold by the strip of 10.
    let cat = Catalogue::new(&w).await;
    let ingredient = cat
        .approved("ingredients", json!({"name": "Synthamox"}))
        .await;
    let formulation = cat
        .approved(
            "formulations",
            json!({"ingredients": [{"ingredient_id": ingredient["id"],
                                    "strength": {"amount": "500", "unit": "mg"}}],
                   "dosage_form": "capsule", "route": "oral", "release_type": "immediate"}),
        )
        .await;
    let maker = cat
        .approved("manufacturers", json!({"name": "Synthetic Pharma Ltd"}))
        .await;
    let product = cat
        .approved(
            "products",
            json!({"kind": "medicine", "formulation_id": formulation["id"],
                   "manufacturer_id": maker["id"]}),
        )
        .await;
    let sku = cat
        .approved(
            "skus",
            json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"}),
        )
        .await;
    for (unit, numerator, sell, buy) in [("box", 100, false, true), ("strip", 10, true, false)] {
        cat.approved(
            "uoms",
            json!({"sku_id": sku["id"], "unit_code": unit, "numerator": numerator,
                   "can_sell": sell, "can_purchase": buy}),
        )
        .await;
    }

    // In the catalogue, with nothing in stock yet.
    assert_eq!(found(&w, &agent, "synthamox").await, (json!(0), json!(0)));

    // 2. An administrator sets up where goods are received.
    let store = ok(
        &w,
        &admin,
        &format!("/api/v1/branches/{}/locations", w.main.id.as_uuid()),
        json!({"code": "MAIN.STORE", "name": "Main store room", "location_type": "store"}),
    )
    .await;

    // 3. The buyer adds a synthetic supplier who supplies the SKU by the box.
    let supplier = ok(
        &w,
        &buyer,
        "/api/v1/suppliers",
        json!({"code": "SYN-SUP-01", "name": "Synthetic Supplies", "synthetic": true,
               "payment_terms_days": 30}),
    )
    .await;
    ok(
        &w,
        &buyer,
        &format!("/api/v1/suppliers/{}/items", id(&supplier)),
        json!({"sku_id": sku["id"], "unit_code": "box", "preferred": true}),
    )
    .await;

    // 4. The buyer orders 12 boxes and submits; only the director approves; the buyer
    //    issues it by phone.
    let order = ok(
        &w,
        &buyer,
        "/api/v1/purchase-orders",
        json!({"supplier_id": id(&supplier), "branch_id": w.main.id.as_uuid(),
               "lines": [{"sku_id": sku["id"], "unit_code": "box", "quantity": 12,
                          "unit_price": "1250.00"}]}),
    )
    .await;
    let order_path = format!("/api/v1/purchase-orders/{}", id(&order));
    ok(&w, &buyer, &format!("{order_path}/submit"), json!({})).await;
    let (status, refused) = post(&w, &buyer, &format!("{order_path}/approve"), json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    ok(&w, &director, &format!("{order_path}/approve"), json!({})).await;
    let issued = ok(
        &w,
        &buyer,
        &format!("{order_path}/issue"),
        json!({"method": "phone"}),
    )
    .await;
    assert_eq!(issued["status"], "issued");

    // 5. The clerk records the delivery and posts it: on hand, but in quarantine, so not
    //    yet sellable.
    let receipt = ok(
        &w,
        &clerk,
        "/api/v1/goods-receipts",
        json!({"purchase_order_id": id(&order), "location_id": id(&store),
               "supplier_document": "SYN-INV-0001", "received_on": RECEIVED_ON,
               "lines": [{"order_line_no": 1, "quantity": 12, "lot_number": "SYN-LOT-1",
                          "expiry": "2028-06"}]}),
    )
    .await;
    let receipt_path = format!("/api/v1/goods-receipts/{}", id(&receipt));
    let posted = ok(&w, &clerk, &format!("{receipt_path}/post"), json!({})).await;
    assert_eq!(posted["status"], "posted");
    assert_eq!(
        found(&w, &agent, "synthamox").await,
        (json!(0), json!(1200))
    );
    let (_, order_now) = get(&w, &buyer, &order_path).await;
    assert_eq!(order_now["status"], "received", "{order_now}");

    // 6. The clerk may not release what they received; the verifier releases 11 boxes and
    //    holds one as damaged.
    let decide = format!("{receipt_path}/lines/1/decisions");
    let (status, refused) = post(
        &w,
        &clerk,
        &decide,
        json!({"outcome": "release", "quantity": 12}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    ok(
        &w,
        &verifier,
        &decide,
        json!({"outcome": "release", "quantity": 11}),
    )
    .await;
    ok(
        &w,
        &verifier,
        &decide,
        json!({"outcome": "hold", "quantity": 1, "reason": "Carton crushed"}),
    )
    .await;

    // 7. The agent now finds 110 strips' worth of capsules to sell; the damaged box is on
    //    hand but not sellable.
    assert_eq!(
        found(&w, &agent, "synthamox").await,
        (json!(1100), json!(1200))
    );
    let (_, line) = get(&w, &clerk, &receipt_path).await;
    assert_eq!(line["lines"][0]["undecided_base_quantity"], 0, "{line}");

    // 8. The auditor sees who did what to the receipt: the clerk posted it and someone else
    //    released and held it.
    let (status, events) = get(
        &w,
        &auditor,
        &format!(
            "/api/v1/audit-events?object_type=goods_receipt&object_id={}",
            id(&receipt)
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{events}");
    let events = events["items"].as_array().expect("items");
    let by = |action: &str| -> BTreeSet<String> {
        events
            .iter()
            .filter(|e| e["action"] == action)
            .map(|e| e["actor_user_id"].as_str().expect("a user").to_owned())
            .collect()
    };
    let actions: BTreeSet<&str> = events
        .iter()
        .map(|e| e["action"].as_str().expect("action"))
        .collect();
    assert_eq!(
        actions,
        BTreeSet::from([
            "inventory.quality.held",
            "inventory.quality.released",
            "procurement.goods_receipt.created",
            "procurement.goods_receipt.posted",
        ])
    );
    let poster = by("procurement.goods_receipt.posted");
    assert_eq!(poster.len(), 1);
    assert_eq!(
        by("inventory.quality.released"),
        by("inventory.quality.held")
    );
    assert!(poster.is_disjoint(&by("inventory.quality.released")));
}
