//! The prototype walkthrough over HTTP (increment 7.5, ADR 0013): from a new medicine and a
//! new supplier to stock a telesales agent can sell, each step taken by the person whose job
//! it is, and each check that stops one person doing it all.
//!
//! Medicines, suppliers, lots and documents here are made up ("Synthamox", "SYN-…").
//!
//! Each response also names who and what it points at (people, supplier, SKU, order,
//! location), so screens show names to people who may not read those records themselves.

use std::collections::BTreeSet;

use medina_application::ports::names::{NameRequest, NameStore};
use medina_domain::shared::ids::{LocationId, PurchaseOrderId, SkuId, SupplierId, UserId};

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

fn uuid_of(v: &Value) -> uuid::Uuid {
    id(v).parse().expect("uuid")
}

/// A line's (stock code, label).
fn sku_of(line: &Value) -> (Value, Value) {
    (line["stock_code"].clone(), line["sku_label"].clone())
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
    let named =
        async |email, name, role| w.named_user_in(&w.org, email, name, &[role], &main).await;
    let buyer = named("buyer@example.test", "Dee Buyer", "procurement_officer").await;
    let director = named("director@example.test", "Dana Director", "director").await;
    let clerk = named("clerk@example.test", "Cal Clerk", "receiving_clerk").await;
    let verifier = named(
        "verifier@example.test",
        "Vic Verifier",
        "receiving_verifier",
    )
    .await;
    let agent = w
        .user("agent@example.test", &["telesales_agent"], &main)
        .await;
    let auditor = w.user("auditor@example.test", &["auditor"], &main).await;

    // 1. Two catalogue editors add the medicine: one drafts, the other approves. It is bought by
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
    let item = ok(
        &w,
        &buyer,
        &format!("/api/v1/suppliers/{}/items", id(&supplier)),
        json!({"sku_id": sku["id"], "unit_code": "box", "preferred": true}),
    )
    .await;
    // Each SKU is shown by its stock code and label, as the catalogue shows it.
    let sku_name = (sku["stock_code"].clone(), sku["display_label"].clone());
    assert!(
        sku_name.0.as_str().is_some_and(|c| c.starts_with("SKU-")),
        "{sku}"
    );
    assert_eq!(sku_of(&item), sku_name);
    let (_, items) = get(
        &w,
        &buyer,
        &format!("/api/v1/suppliers/{}/items", id(&supplier)),
    )
    .await;
    assert_eq!(sku_of(&items["items"][0]), sku_name, "{items}");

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

    // The order names its supplier, its SKU and each person, also to the buyer, who may
    // not read other users.
    let named_order = |o: &Value| {
        assert_eq!(o["supplier_code"], "SYN-SUP-01", "{o}");
        assert_eq!(o["supplier_name"], "Synthetic Supplies", "{o}");
        assert_eq!(sku_of(&o["lines"][0]), sku_name, "{o}");
        assert_eq!(o["created_by_name"], "Dee Buyer", "{o}");
        assert_eq!(o["submitted_by_name"], "Dee Buyer", "{o}");
        assert_eq!(o["approved_by_name"], "Dana Director", "{o}");
        assert_eq!(o["issued_by_name"], "Dee Buyer", "{o}");
        assert_eq!(o["updated_by_name"], "Dee Buyer", "{o}");
        assert_eq!(o["ended_by_name"], Value::Null, "{o}");
    };
    named_order(&issued);
    let (_, listed) = get(&w, &buyer, "/api/v1/purchase-orders?status=issued").await;
    named_order(&listed["items"][0]);
    let approver = issued["approved_by"].as_str().expect("approver");
    let (status, _) = get(&w, &buyer, &format!("/api/v1/users/{approver}")).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "the buyer reads no users");

    // A second order, cancelled: it names who ended it.
    let spare = ok(
        &w,
        &buyer,
        "/api/v1/purchase-orders",
        json!({"supplier_id": id(&supplier), "branch_id": w.main.id.as_uuid(),
               "lines": [{"sku_id": sku["id"], "unit_code": "box", "quantity": 1}]}),
    )
    .await;
    assert_eq!(spare["approved_by_name"], Value::Null, "{spare}");
    let cancelled = ok(
        &w,
        &buyer,
        &format!("/api/v1/purchase-orders/{}/cancel", id(&spare)),
        json!({"reason": "Ordered twice"}),
    )
    .await;
    assert_eq!(cancelled["ended_by_name"], "Dee Buyer", "{cancelled}");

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
    assert_eq!(receipt["posted_by_name"], Value::Null, "{receipt}");
    let posted = ok(&w, &clerk, &format!("{receipt_path}/post"), json!({})).await;
    assert_eq!(posted["status"], "posted");

    // The receipt names its order, the order's supplier, where the goods went and who
    // received them.
    let named_receipt = |r: &Value| {
        assert_eq!(r["purchase_order_number"], order["number"], "{r}");
        assert_eq!(r["supplier_id"], supplier["id"], "{r}");
        assert_eq!(r["supplier_code"], "SYN-SUP-01", "{r}");
        assert_eq!(r["supplier_name"], "Synthetic Supplies", "{r}");
        assert_eq!(r["location_code"], "MAIN.STORE", "{r}");
        assert_eq!(r["location_name"], "Main store room", "{r}");
        assert_eq!(sku_of(&r["lines"][0]), sku_name, "{r}");
        assert_eq!(r["created_by_name"], "Cal Clerk", "{r}");
        assert_eq!(r["updated_by_name"], "Cal Clerk", "{r}");
        assert_eq!(r["posted_by_name"], "Cal Clerk", "{r}");
    };
    named_receipt(&posted);
    let (_, queue) = get(
        &w,
        &verifier,
        "/api/v1/goods-receipts?awaiting_release=true",
    )
    .await;
    named_receipt(&queue["items"][0]);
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
    let released = ok(
        &w,
        &verifier,
        &decide,
        json!({"outcome": "release", "quantity": 11}),
    )
    .await;
    assert_eq!(released["decided_by_name"], "Vic Verifier", "{released}");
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
    named_receipt(&line);
    let (_, decisions) = get(&w, &clerk, &format!("{receipt_path}/decisions")).await;
    let deciders: Vec<&Value> = decisions["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|d| &d["decided_by_name"])
        .collect();
    assert_eq!(deciders, [&json!("Vic Verifier"), &json!("Vic Verifier")]);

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

    // Names never cross organizations: another organization's store names none of these,
    // and someone who is only a member elsewhere is not named here.
    let outsider = w
        .named_user_in(
            &w.other_org,
            "outsider@example.test",
            "Otto Outsider",
            &["auditor"],
            &[],
        )
        .await;
    let request = NameRequest {
        users: [buyer.user_id(&w.app).await].into(),
        skus: [SkuId::from_uuid(uuid_of(&sku))].into(),
        suppliers: [SupplierId::from_uuid(uuid_of(&supplier))].into(),
        locations: [LocationId::from_uuid(uuid_of(&store))].into(),
        orders: [PurchaseOrderId::from_uuid(uuid_of(&order))].into(),
    };
    let here = w.directory.names(w.org.id, &request).await.expect("names");
    let counts = |n: &medina_application::ports::names::Names| {
        [
            n.users.len(),
            n.skus.len(),
            n.suppliers.len(),
            n.locations.len(),
            n.orders.len(),
        ]
    };
    assert_eq!(counts(&here), [1; 5]);
    let elsewhere = w
        .directory
        .names(w.other_org.id, &request)
        .await
        .expect("names");
    assert_eq!(counts(&elsewhere), [0; 5]);
    let stranger = NameRequest {
        users: [
            outsider.user_id(&w.app).await,
            UserId::from_uuid(uuid::Uuid::now_v7()),
        ]
        .into(),
        ..NameRequest::default()
    };
    let named = w.directory.names(w.org.id, &stranger).await.expect("names");
    assert!(named.users.is_empty(), "{named:?}");
}
