//! Suppliers over HTTP (increment 7.1, ADR 0013): suppliers with contacts, blocking with a
//! reason, retries, scope; supplier items in approved purchase units.
//!
//! Every supplier here is synthetic ("Synthetic Supplies"); codes and phone numbers are made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct Desk {
    w: World,
    /// procurement_officer: keeps suppliers.
    officer: TestUser,
    /// director: reads purchase orders (and so suppliers), keeps none.
    director: TestUser,
    /// sales_clerk: no procurement access.
    seller: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let main = [w.main.id];
        Self {
            officer: w
                .user("buyer@example.test", &["procurement_officer"], &main)
                .await,
            director: w.user("director@example.test", &["director"], &main).await,
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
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

    async fn patch(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        Call::patch(path)
            .token(&user.token)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn supplier(&self, code: &str) -> Value {
        let (status, body) = self
            .post(
                &self.officer,
                "/api/v1/suppliers",
                &Uuid::new_v4().to_string(),
                json!({"code": code, "name": format!("Synthetic Supplies {code}"),
                       "synthetic": true}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body
    }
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

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

#[sqlx::test(migrations = "../../migrations")]
async fn suppliers_are_kept_with_contacts_and_blocked_with_a_reason(pool: PgPool) {
    let d = Desk::new(pool.clone()).await;
    let body = json!({
        "code": " syn-sup-01 ", "name": "Synthetic Supplies Ltd", "payment_terms_days": 30,
        "synthetic": true,
        "contacts": [
            {"name": "Synthetic Sales Desk", "role": "orders", "phone": "+254 700 000 000",
             "email": "orders@example.test"},
            {"name": "Synthetic Accounts"},
        ],
    });
    let (status, supplier) = d
        .post(&d.officer, "/api/v1/suppliers", "sup-1", body.clone())
        .await;
    assert_eq!(status, StatusCode::CREATED, "{supplier}");
    assert_eq!(
        (
            &supplier["code"],
            &supplier["synthetic"],
            &supplier["can_order"],
            &supplier["version"]
        ),
        (&json!("SYN-SUP-01"), &json!(true), &json!(true), &json!(1))
    );
    assert_eq!(
        supplier["contacts"],
        json!([
            {"name": "Synthetic Sales Desk", "role": "orders", "phone": "+254 700 000 000",
             "email": "orders@example.test"},
            {"name": "Synthetic Accounts", "role": null, "phone": null, "email": null},
        ])
    );
    let path = format!("/api/v1/suppliers/{}", supplier["id"].as_str().expect("id"));

    // Retries: the same key and body is the same supplier; another body is refused.
    let (status, replay) = d
        .post(&d.officer, "/api/v1/suppliers", "sup-1", body.clone())
        .await;
    assert_eq!(
        (status, &replay["id"]),
        (StatusCode::CREATED, &supplier["id"])
    );
    let mut other = body.clone();
    other["name"] = json!("Another");
    let (status, conflict) = d
        .post(&d.officer, "/api/v1/suppliers", "sup-1", other)
        .await;
    assert_eq!(
        (status, code(&conflict)),
        (StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT")
    );
    let (status, duplicate) = d
        .post(&d.officer, "/api/v1/suppliers", "sup-dup", body.clone())
        .await;
    assert_eq!(
        (status, code(&duplicate)),
        (StatusCode::CONFLICT, "DUPLICATE_CODE")
    );

    // Every wrong field is named; `synthetic` must be said.
    let (status, bad) = d
        .post(
            &d.officer,
            "/api/v1/suppliers",
            "sup-bad",
            json!({"code": "-x", "name": " ", "payment_terms_days": 400, "synthetic": true,
                   "contacts": [{"name": "Desk", "email": "nope", "phone": "call me"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    assert_eq!(
        fields(&bad),
        ["code", "name", "payment_terms_days", "contacts[0].phone"]
    );
    let (status, _) = d
        .post(
            &d.officer,
            "/api/v1/suppliers",
            "sup-unsaid",
            json!({"code": "SYN-X", "name": "X"}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Who sees and who keeps: the director reads, a sales clerk does neither, another
    // organization finds nothing.
    let (status, _) = d
        .post(&d.director, "/api/v1/suppliers", "dir-1", body.clone())
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, read) = d.get(&d.director, &path).await;
    assert_eq!((status, &read["id"]), (StatusCode::OK, &supplier["id"]));
    let (status, _) = d.get(&d.seller, &path).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = d
        .patch(
            &d.director,
            &path,
            json!({"expected_version": 1, "name": "X"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let outsider =
        d.w.user_in(
            &d.w.other_org,
            "buyer@other.example.test",
            &["procurement_officer"],
            &[d.w.other_branch.id],
        )
        .await;
    let (status, _) = d.get(&outsider, &path).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = d
        .patch(
            &outsider,
            &path,
            json!({"expected_version": 1, "name": "X"}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Blocking needs a reason; a blocked supplier cannot be ordered from.
    let (status, refused) = d
        .patch(
            &d.officer,
            &path,
            json!({"expected_version": 1, "blocked": true}),
        )
        .await;
    assert_eq!(
        (status, fields(&refused)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["blocked_reason".to_owned()]
        )
    );
    let (status, blocked) = d
        .patch(
            &d.officer,
            &path,
            json!({"expected_version": 1, "blocked": true,
                   "blocked_reason": " Two late deliveries "}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{blocked}");
    assert_eq!(
        (
            &blocked["blocked"],
            &blocked["blocked_reason"],
            &blocked["can_order"],
            &blocked["version"]
        ),
        (
            &json!(true),
            &json!("Two late deliveries"),
            &json!(false),
            &json!(2)
        )
    );
    let (status, stale) = d
        .patch(
            &d.officer,
            &path,
            json!({"expected_version": 1, "name": "Late"}),
        )
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );
    let (status, edited) = d
        .patch(
            &d.officer,
            &path,
            json!({"expected_version": 2, "blocked": false, "contacts": [],
                   "payment_terms_days": 0}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(
        (
            &edited["blocked_reason"],
            &edited["contacts"],
            &edited["payment_terms_days"],
            &edited["name"],
            &edited["can_order"]
        ),
        (
            &Value::Null,
            &json!([]),
            &json!(0),
            &json!("Synthetic Supplies Ltd"),
            &json!(true)
        )
    );
    let (status, empty) = d
        .patch(&d.officer, &path, json!({"expected_version": 3}))
        .await;
    assert_eq!(
        (status, fields(&empty)),
        (StatusCode::UNPROCESSABLE_ENTITY, vec!["body".to_owned()])
    );

    // The list, by code, in pages and by filter.
    d.supplier("SYN-SUP-02").await;
    let (status, first) = d.get(&d.director, "/api/v1/suppliers?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["items"][0]["code"], "SYN-SUP-01");
    let after = first["next_cursor"].as_str().expect("cursor").to_owned();
    let (_, second) = d
        .get(
            &d.director,
            &format!("/api/v1/suppliers?limit=1&after={after}"),
        )
        .await;
    assert_eq!(second["items"][0]["code"], "SYN-SUP-02");
    assert_eq!(second["next_cursor"], Value::Null);
    let (_, blocked_only) = d.get(&d.director, "/api/v1/suppliers?blocked=true").await;
    assert_eq!(blocked_only["items"], json!([]));

    // Evidence, and a supplier's identity holds in the database too.
    let actions: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT action, reason FROM audit_events WHERE object_type = 'supplier'
         ORDER BY seq",
    )
    .fetch_all(&pool)
    .await
    .expect("audit");
    assert_eq!(
        actions,
        [
            ("procurement.supplier.created".to_owned(), None),
            (
                "procurement.supplier.blocked".to_owned(),
                Some("Two late deliveries".to_owned())
            ),
            ("procurement.supplier.updated".to_owned(), None),
            ("procurement.supplier.created".to_owned(), None),
        ]
    );
    for sql in [
        "UPDATE suppliers SET synthetic = false",
        "UPDATE suppliers SET code = 'REAL-1' WHERE code = 'SYN-SUP-01'",
        "DELETE FROM suppliers",
        "UPDATE suppliers SET blocked = true",
    ] {
        assert!(sqlx::query(sql).execute(&pool).await.is_err(), "{sql}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_supplier_sells_approved_skus_in_purchase_units(pool: PgPool) {
    let d = Desk::new(pool.clone()).await;
    let catalogue = Catalogue::new(&d.w).await;
    let (sku, draft_sku) = catalogue.boxed_sku("Synthetic Swab").await;
    let one = d.supplier("SYN-SUP-01").await;
    let two = d.supplier("SYN-SUP-02").await;
    let items = |s: &Value| format!("/api/v1/suppliers/{}/items", s["id"].as_str().expect("id"));
    let add = |s: &Value, body: Value| {
        let path = items(s);
        let d = &d;
        async move {
            d.post(&d.officer, &path, &Uuid::new_v4().to_string(), body)
                .await
        }
    };

    let (status, item) = add(
        &one,
        json!({"sku_id": sku, "unit_code": "box", "supplier_item_code": " SS-4410 ",
               "preferred": true}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{item}");
    assert_eq!(
        (
            &item["unit_code"],
            &item["supplier_item_code"],
            &item["preferred"]
        ),
        (&json!("box"), &json!("SS-4410"), &json!(true))
    );

    // Only an approved SKU, in one of its approved units that can be bought.
    for (body, status, expected) in [
        (
            json!({"sku_id": sku, "unit_code": "strip"}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_UOM",
        ),
        (
            json!({"sku_id": sku, "unit_code": "carton"}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_UOM",
        ),
        (
            json!({"sku_id": sku, "unit_code": "Box!"}),
            StatusCode::UNPROCESSABLE_ENTITY,
            "VALIDATION_FAILED",
        ),
        (
            json!({"sku_id": draft_sku, "unit_code": "box"}),
            StatusCode::CONFLICT,
            "UNVERIFIED_SKU",
        ),
        (
            json!({"sku_id": Uuid::now_v7(), "unit_code": "box"}),
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
        ),
        (
            json!({"sku_id": sku, "unit_code": "box"}),
            StatusCode::CONFLICT,
            "DUPLICATE_SUPPLIER_ITEM",
        ),
    ] {
        let (got, refused) = add(&one, body.clone()).await;
        assert_eq!(
            (got, code(&refused)),
            (status, expected),
            "{body}: {refused}"
        );
    }
    // One preferred supplier per SKU and unit.
    let (status, refused) = add(
        &two,
        json!({"sku_id": sku, "unit_code": "box", "preferred": true}),
    )
    .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "PREFERRED_SUPPLIER_EXISTS")
    );
    let (status, second) = add(
        &two,
        json!({"sku_id": sku, "unit_code": "box",
                                           "supplier_item_code": "ss-4410"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    let (status, _) = d
        .post(
            &d.officer,
            &format!("/api/v1/suppliers/{}/items", Uuid::now_v7()),
            "x",
            json!({"sku_id": sku, "unit_code": "box"}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Retiring an item frees its place; the retired one cannot come back beside the new one.
    let item_path = format!("{}/{}", items(&one), item["id"].as_str().expect("id"));
    let (status, retired) = d
        .patch(
            &d.officer,
            &item_path,
            json!({"expected_version": 1, "active": false}),
        )
        .await;
    assert_eq!(
        (status, &retired["active"]),
        (StatusCode::OK, &json!(false))
    );
    let (status, replacement) = add(
        &one,
        json!({"sku_id": sku, "unit_code": "box", "supplier_item_code": "ss-4410"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{replacement}");
    let (status, refused) = d
        .patch(
            &d.officer,
            &item_path,
            json!({"expected_version": 2, "active": true}),
        )
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "DUPLICATE_SUPPLIER_ITEM")
    );
    let replacement_path = format!(
        "{}/{}",
        items(&one),
        replacement["id"].as_str().expect("id")
    );
    let (status, preferred) = d
        .patch(
            &d.officer,
            &replacement_path,
            json!({"expected_version": 1, "preferred": true}),
        )
        .await;
    assert_eq!(
        (status, &preferred["preferred"]),
        (StatusCode::OK, &json!(true))
    );
    let (status, stale) = d
        .patch(
            &d.officer,
            &replacement_path,
            json!({"expected_version": 1, "preferred": false}),
        )
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );

    // Reading items.
    let (status, page) = d.get(&d.director, &items(&one)).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(page["items"].as_array().expect("items").len(), 2);
    let (_, page) = d
        .get(
            &d.director,
            &format!("{}?sku_id={}", items(&one), Uuid::now_v7()),
        )
        .await;
    assert_eq!(page["items"], json!([]));
    let (status, _) = d
        .post(
            &d.director,
            &items(&one),
            "dir-item",
            json!({"sku_id": sku, "unit_code": "box"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = d.get(&d.seller, &items(&one)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = d
        .get(
            &d.director,
            &format!("/api/v1/suppliers/{}/items", Uuid::now_v7()),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // An item cannot come back once its unit can no longer be bought.
    let second_path = format!("{}/{}", items(&two), second["id"].as_str().expect("id"));
    let (status, _) = d
        .patch(
            &d.officer,
            &second_path,
            json!({"expected_version": 1, "active": false}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let box_uom: Uuid = sqlx::query_scalar(
        "SELECT id FROM sku_uoms WHERE sku_id = $1 AND unit_code = 'box' AND status = 'approved'",
    )
    .bind(sku)
    .fetch_one(&pool)
    .await
    .expect("box unit");
    let (status, body) = Call::post(format!("/api/v1/catalogue/uoms/{box_uom}/deactivate"))
        .token(&catalogue.checker.token)
        .idempotency(&Uuid::new_v4().to_string())
        .json(json!({"comment": "Supplier stopped shipping boxes"}))
        .send(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, refused) = d
        .patch(
            &d.officer,
            &second_path,
            json!({"expected_version": 2, "active": true}),
        )
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::UNPROCESSABLE_ENTITY, "INVALID_UOM")
    );

    let audited: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE object_type = 'supplier_item'")
            .fetch_one(&pool)
            .await
            .expect("audit");
    assert_eq!(audited, 6, "3 created, 3 updated");
    for sql in [
        "DELETE FROM supplier_items",
        "UPDATE supplier_items SET unit_code = 'strip'",
    ] {
        assert!(sqlx::query(sql).execute(&pool).await.is_err(), "{sql}");
    }
}

/// Codes from a supplier search for `q` (already URL-encoded), and the page's cursor.
async fn search(d: &Desk, user: &TestUser, query: &str) -> (Vec<String>, Value) {
    let (status, body) = d.get(user, &format!("/api/v1/suppliers?{query}")).await;
    assert_eq!(status, StatusCode::OK, "{query}: {body}");
    let codes = body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|s| s["code"].as_str().expect("code").to_owned())
        .collect();
    (codes, body["next_cursor"].clone())
}

#[sqlx::test(migrations = "../../migrations")]
async fn typed_text_finds_suppliers_by_a_word_of_their_code_or_name(pool: PgPool) {
    let d = Desk::new(pool).await;
    for (code, name) in [
        ("SYN-ALPHA", "Alpha Pharma Ltd"),
        ("SYN-BETA", "Beta Medical Supplies"),
        ("SYN-GAMMA", "Gammalab"),
    ] {
        let (status, body) = d
            .post(
                &d.officer,
                "/api/v1/suppliers",
                &Uuid::new_v4().to_string(),
                json!({"code": code, "name": name, "synthetic": true}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }
    // Another organization's supplier is never found.
    let elsewhere =
        d.w.user_in(
            &d.w.other_org,
            "buyer@elsewhere.test",
            &["procurement_officer"],
            &[d.w.other_branch.id],
        )
        .await;
    let (status, body) = d
        .post(
            &elsewhere,
            "/api/v1/suppliers",
            &Uuid::new_v4().to_string(),
            json!({"code": "SYN-ALPHA-X", "name": "Alpha Elsewhere", "synthetic": true}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let all = ["SYN-ALPHA", "SYN-BETA", "SYN-GAMMA"];
    for (q, expected) in [
        ("q=alpha", &all[..1]),
        ("q=ALP", &all[..1]),
        ("q=%20%20pharma%20", &all[..1]),
        // A word of the name, not the start of the name.
        ("q=supplies", &all[1..2]),
        ("q=medical%20sup", &all[1..2]),
        // Punctuation is ignored: the code's words are found too.
        ("q=syn-gam", &all[2..]),
        ("q=syn", &all[..]),
        // Only the start of a word matches.
        ("q=lab", &[][..]),
        ("q=pharma%20alpha", &[][..]),
        // Blank is no filter.
        ("q=%20%20", &all[..]),
    ] {
        assert_eq!(search(&d, &d.officer, q).await.0, expected, "{q}");
    }
    // A reader of orders searches too, page by page.
    let (first, cursor) = search(&d, &d.director, "q=syn&limit=2").await;
    assert_eq!(first, &all[..2]);
    let cursor = cursor.as_str().expect("more");
    let (rest, end) = search(&d, &d.director, &format!("q=syn&limit=2&after={cursor}")).await;
    assert_eq!((rest, end), (vec![all[2].to_owned()], Value::Null));

    for q in ["q=--%20/", &format!("q={}", "a".repeat(101))] {
        let (status, body) = d.get(&d.officer, &format!("/api/v1/suppliers?{q}")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{q}: {body}");
        assert_eq!(fields(&body), ["q"], "{body}");
    }
    let (status, _) = d.get(&d.seller, "/api/v1/suppliers?q=alpha").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_search_says_which_suppliers_sell_an_item(pool: PgPool) {
    let d = Desk::new(pool).await;
    let catalogue = Catalogue::new(&d.w).await;
    let (sku, _) = catalogue.boxed_sku("Synthetic Swab").await;
    let mut suppliers = Vec::new();
    let mut stock_code = String::new();
    for code in ["SYN-A", "SYN-B", "SYN-C", "SYN-D"] {
        let s = d.supplier(code).await;
        let (status, item) = d
            .post(
                &d.officer,
                &format!("/api/v1/suppliers/{}/items", s["id"].as_str().expect("id")),
                &Uuid::new_v4().to_string(),
                json!({"sku_id": sku, "unit_code": "box",
                       "supplier_item_code": format!("{code}-100%")}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{item}");
        stock_code = item["stock_code"].as_str().expect("stock code").to_owned();
        suppliers.push((s, item));
    }
    // C is blocked and D no longer sells it: neither can be ordered from.
    let (status, body) = d
        .patch(
            &d.officer,
            &format!(
                "/api/v1/suppliers/{}",
                suppliers[2].0["id"].as_str().expect("id")
            ),
            json!({"expected_version": 1, "blocked": true, "blocked_reason": "Licence expired"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = d
        .patch(
            &d.officer,
            &format!(
                "/api/v1/suppliers/{}/items/{}",
                suppliers[3].0["id"].as_str().expect("id"),
                suppliers[3].1["id"].as_str().expect("id")
            ),
            json!({"expected_version": 1, "active": false}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let short = format!(
        "sku-{}",
        stock_code
            .trim_start_matches("SKU-")
            .trim_start_matches('0')
    );
    let both = ["SYN-A", "SYN-B"];
    for (q, expected) in [
        ("swab", &both[..]),
        ("BOX%20synthetic", &both[..]),
        (stock_code.as_str(), &both[..]),
        (short.as_str(), &both[..]),
        ("syn-b-100", &both[1..]),
        // Typed wildcards are only themselves.
        ("a-100%25", &both[..1]),
        ("sw_b", &[][..]),
        ("sku-999999", &[][..]),
        ("swab%20missing", &[][..]),
    ] {
        let (status, body) = d
            .get(&d.director, &format!("/api/v1/supplier-items?q={q}"))
            .await;
        assert_eq!(status, StatusCode::OK, "{q}: {body}");
        let found: Vec<&str> = body["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|o| o["supplier_code"].as_str().expect("code"))
            .collect();
        assert_eq!(found, expected, "{q}");
    }
    let (_, body) = d
        .get(&d.officer, "/api/v1/supplier-items?q=swab&limit=1")
        .await;
    assert_eq!(body["items"].as_array().expect("items").len(), 1);
    assert_eq!(body["items"][0]["item"]["id"], suppliers[0].1["id"]);

    for q in ["", "q=a", "q=swab&limit=0", "q=swab&limit=51"] {
        let (status, body) = d
            .get(&d.officer, &format!("/api/v1/supplier-items?{q}"))
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{q}: {body}");
    }
    let (status, _) = d.get(&d.seller, "/api/v1/supplier-items?q=swab").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Another organization finds nothing of ours.
    let elsewhere =
        d.w.user_in(
            &d.w.other_org,
            "buyer@elsewhere.test",
            &["procurement_officer"],
            &[d.w.other_branch.id],
        )
        .await;
    let (status, body) = d.get(&elsewhere, "/api/v1/supplier-items?q=swab").await;
    assert_eq!((status, &body["items"]), (StatusCode::OK, &json!([])));
}
