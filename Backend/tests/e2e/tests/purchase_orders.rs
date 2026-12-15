//! Purchase orders over HTTP (increment 7.2, ADR 0013): drafted by procurement, approved by
//! a second person, issued by hand, cancelled or closed with a reason.
//!
//! Suppliers and prices here are made up ("Synthetic Supplies").

use std::sync::Arc;

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct Desk {
    w: World,
    /// procurement_officer: drafts, submits, issues, cancels.
    buyer: TestUser,
    /// procurement_officer and director: may draft and approve, but not their own orders.
    boss: TestUser,
    /// director: approves.
    director: TestUser,
    /// A second director, for the approval race.
    deputy: TestUser,
    /// receiving_clerk: reads orders only.
    clerk: TestUser,
    /// sales_clerk: no procurement access.
    seller: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let main = [w.main.id];
        Self {
            buyer: w
                .user("buyer@example.test", &["procurement_officer"], &main)
                .await,
            boss: w
                .user(
                    "boss@example.test",
                    &["procurement_officer", "director"],
                    &main,
                )
                .await,
            director: w.user("director@example.test", &["director"], &main).await,
            deputy: w.user("deputy@example.test", &["director"], &main).await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &main)
                .await,
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
            w,
        }
    }

    async fn post(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        self.post_key(user, path, &Uuid::new_v4().to_string(), body)
            .await
    }

    async fn post_key(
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

    /// A synthetic supplier, with an item for each `(sku, unit)`.
    async fn supplier(&self, code: &str, items: &[(Uuid, &str)]) -> Value {
        let (status, supplier) = self
            .post(
                &self.buyer,
                "/api/v1/suppliers",
                json!({"code": code, "name": format!("Synthetic Supplies {code}"),
                       "synthetic": true}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{supplier}");
        for (sku, unit) in items {
            let (status, item) = self
                .post(
                    &self.buyer,
                    &format!("/api/v1/suppliers/{}/items", id(&supplier)),
                    json!({"sku_id": sku, "unit_code": unit}),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{item}");
        }
        supplier
    }

    /// Takes `step`, expecting success.
    async fn step(&self, user: &TestUser, order: &Value, step: &str, body: Value) -> Value {
        let (status, after) = self.post(user, &step_path(order, step), body).await;
        assert_eq!(status, StatusCode::OK, "{step}: {after}");
        after
    }
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn path(order: &Value) -> String {
    format!("/api/v1/purchase-orders/{}", id(order))
}

fn step_path(order: &Value, step: &str) -> String {
    format!("{}/{step}", path(order))
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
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

const ORDERS: &str = "/api/v1/purchase-orders";

#[sqlx::test(migrations = "../../migrations")]
async fn an_order_is_approved_by_a_second_person_and_issued(pool: PgPool) {
    let d = Desk::new(pool.clone()).await;
    let cat = Catalogue::new(&d.w).await;
    let (sku, draft_sku) = cat.boxed_sku("Synthamox").await;
    let supplier = d.supplier("SYN-SUP-01", &[(sku, "box")]).await;
    let idle = d.supplier("SYN-SUP-02", &[]).await;
    let main = d.w.main.id.as_uuid();
    let body = json!({
        "supplier_id": id(&supplier), "branch_id": main, "expected_on": "2026-12-03",
        "notes": " Deliver to receiving bay ",
        "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 3, "unit_price": "1250.50"}],
    });

    let (status, order) = d.post_key(&d.buyer, ORDERS, "po-1", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{order}");
    assert_eq!(
        (
            &order["number"],
            &order["status"],
            &order["expected_on"],
            &order["notes"],
            &order["total"],
            &order["version"]
        ),
        (
            &json!(1),
            &json!("draft"),
            &json!("2026-12-03"),
            &json!("Deliver to receiving bay"),
            &json!("3751.50"),
            &json!(1)
        )
    );
    let line = &order["lines"][0];
    assert_eq!(
        (
            &line["line_no"],
            &line["quantity"],
            &line["base_quantity"],
            &line["numerator"],
            &line["unit_price"],
            &line["line_total"],
            &line["outstanding_quantity"],
            &line["received_quantity"],
            &line["bonus_quantity"]
        ),
        (
            &json!(1),
            &json!(3),
            &json!(300),
            &json!(100),
            &json!("1250.50"),
            &json!("3751.50"),
            &json!(3),
            &json!(0),
            &json!(0)
        )
    );

    // Retries: the same key and body is the same order; another body is refused.
    let (status, replay) = d.post_key(&d.buyer, ORDERS, "po-1", body.clone()).await;
    assert_eq!((status, &replay["id"]), (StatusCode::CREATED, &order["id"]));
    let mut other = body.clone();
    other["notes"] = json!("Another");
    let (status, conflict) = d.post_key(&d.buyer, ORDERS, "po-1", other).await;
    assert_eq!(
        (status, code(&conflict)),
        (StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT")
    );

    // What cannot be ordered: a sale-only unit, an unapproved SKU, something the supplier
    // does not sell, an unknown supplier, another organization's site, bad fields.
    let with_line = |supplier: &Value, line: Value| json!({"supplier_id": id(supplier), "branch_id": main, "lines": [line]});
    let cases = [
        (
            with_line(
                &supplier,
                json!({"sku_id": sku, "unit_code": "strip", "quantity": 1}),
            ),
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_UOM",
        ),
        (
            with_line(
                &supplier,
                json!({"sku_id": draft_sku, "unit_code": "box", "quantity": 1}),
            ),
            StatusCode::CONFLICT,
            "UNVERIFIED_SKU",
        ),
        (
            with_line(
                &idle,
                json!({"sku_id": sku, "unit_code": "box", "quantity": 1}),
            ),
            StatusCode::CONFLICT,
            "NOT_SUPPLIED",
        ),
        (
            json!({"supplier_id": Uuid::new_v4(), "branch_id": main,
                   "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 1}]}),
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
        ),
        (
            json!({"supplier_id": id(&supplier), "branch_id": d.w.other_branch.id.as_uuid(),
                   "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 1}]}),
            StatusCode::NOT_FOUND,
            "NOT_FOUND",
        ),
    ];
    // Only the main warehouse buys from suppliers; a branch is supplied by transfer.
    let (status, refused) = d
        .post(
            &d.buyer,
            ORDERS,
            json!({"supplier_id": id(&supplier), "branch_id": d.w.br_a.id.as_uuid(),
                   "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 1}]}),
        )
        .await;
    assert_eq!(
        (status, fields(&refused)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["branch_id".to_owned()]
        ),
        "{refused}"
    );
    assert_eq!(
        refused["details"]["fields"][0]["message"],
        "purchase orders are raised by the main warehouse; branches are supplied by transfer",
        "{refused}"
    );
    for (body, want, want_code) in cases {
        let (status, refused) = d.post(&d.buyer, ORDERS, body.clone()).await;
        assert_eq!(
            (status, code(&refused)),
            (want, want_code),
            "{body}: {refused}"
        );
    }
    let (status, refused) = d
        .post(
            &d.buyer,
            ORDERS,
            with_line(
                &supplier,
                json!({"sku_id": sku, "unit_code": "strip", "quantity": 1}),
            ),
        )
        .await;
    assert_eq!(
        (status, fields(&refused)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["lines[0].unit_code".to_owned()]
        )
    );
    let (status, refused) = d
        .post(
            &d.buyer,
            ORDERS,
            json!({"supplier_id": id(&supplier), "branch_id": main, "expected_on": "03/12/2026",
                   "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 0},
                             {"sku_id": sku, "unit_code": "box", "quantity": 1,
                              "unit_price": "0.001"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(
        fields(&refused),
        [
            "expected_on",
            "lines[0].quantity",
            "lines[1].unit_price",
            "lines[1].sku_id"
        ]
    );

    // Who may draft and edit: procurement only.
    for user in [&d.director, &d.clerk, &d.seller] {
        let (status, _) = d.post(user, ORDERS, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = d
            .patch(
                user,
                &path(&order),
                json!({"expected_version": 1, "notes": "x"}),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    // A draft is edited with the version last read; the boss's edit makes them a maker.
    let (status, edited) = d
        .patch(
            &d.boss,
            &path(&order),
            json!({"expected_version": 1, "notes": null,
                   "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 5}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    assert_eq!(
        (
            &edited["notes"],
            &edited["lines"][0]["quantity"],
            &edited["lines"][0]["unit_price"],
            &edited["total"],
            &edited["expected_on"],
            &edited["version"]
        ),
        (
            &json!(null),
            &json!(5),
            &json!(null),
            &json!(null),
            &json!("2026-12-03"),
            &json!(2)
        )
    );
    let (status, stale) = d
        .patch(
            &d.buyer,
            &path(&order),
            json!({"expected_version": 1, "notes": "x"}),
        )
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );

    // Nothing skips a step; the approver is never a maker.
    let (status, early) = d
        .post(&d.director, &step_path(&order, "approve"), json!({}))
        .await;
    assert_eq!(
        (status, code(&early)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    let submitted = d.step(&d.buyer, &order, "submit", json!({})).await;
    assert_eq!(
        (&submitted["status"], &submitted["submitted_by"].is_string()),
        (&json!("submitted"), &true)
    );
    let (status, frozen) = d
        .patch(
            &d.buyer,
            &path(&order),
            json!({"expected_version": 3, "notes": "x"}),
        )
        .await;
    assert_eq!(
        (status, code(&frozen)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    let (status, own) = d
        .post(&d.boss, &step_path(&order, "approve"), json!({}))
        .await;
    assert_eq!(
        (status, code(&own)),
        (StatusCode::FORBIDDEN, "SELF_APPROVAL")
    );
    let (status, _) = d
        .post(&d.buyer, &step_path(&order, "approve"), json!({}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, reasoned) = d
        .post(
            &d.director,
            &step_path(&order, "approve"),
            json!({"reason": "fine"}),
        )
        .await;
    assert_eq!(
        (status, fields(&reasoned)),
        (StatusCode::UNPROCESSABLE_ENTITY, vec!["reason".to_owned()])
    );
    let approve_key = "approve-1";
    let (status, approved) = d
        .post_key(
            &d.director,
            &step_path(&order, "approve"),
            approve_key,
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    let (status, again) = d
        .post_key(
            &d.director,
            &step_path(&order, "approve"),
            approve_key,
            json!({}),
        )
        .await;
    assert_eq!(
        (status, &again["version"]),
        (StatusCode::OK, &approved["version"])
    );

    // Issue: by procurement, saying how it was sent.
    let (status, _) = d
        .post(
            &d.director,
            &step_path(&order, "issue"),
            json!({"method": "email"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, unsaid) = d
        .post(&d.buyer, &step_path(&order, "issue"), json!({}))
        .await;
    assert_eq!(
        (status, fields(&unsaid)),
        (StatusCode::UNPROCESSABLE_ENTITY, vec!["method".to_owned()])
    );
    let issued = d
        .step(
            &d.buyer,
            &order,
            "issue",
            json!({"method": "email", "reference": " Sent to orders desk "}),
        )
        .await;
    assert_eq!(
        (
            &issued["status"],
            &issued["issue_method"],
            &issued["issue_reference"],
            &issued["issued_by"].is_string()
        ),
        (
            &json!("issued"),
            &json!("email"),
            &json!("Sent to orders desk"),
            &true
        )
    );
    // Close is for a partly received order; nothing was received yet.
    let (status, closing) = d
        .post(
            &d.buyer,
            &step_path(&order, "close"),
            json!({"reason": "Short"}),
        )
        .await;
    assert_eq!(
        (status, code(&closing)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );

    // A second order: returned with a comment, resubmitted, then cancelled with a reason.
    let (_, second) = d.post(&d.boss, ORDERS, body.clone()).await;
    assert_eq!(second["number"], 2);
    d.step(&d.boss, &second, "submit", json!({})).await;
    let (status, own) = d
        .post(&d.boss, &step_path(&second, "approve"), json!({}))
        .await;
    assert_eq!(
        (status, code(&own)),
        (StatusCode::FORBIDDEN, "SELF_APPROVAL")
    );
    let (status, bare) = d
        .post(&d.director, &step_path(&second, "return"), json!({}))
        .await;
    assert_eq!(
        (status, fields(&bare)),
        (StatusCode::UNPROCESSABLE_ENTITY, vec!["reason".to_owned()])
    );
    let returned = d
        .step(
            &d.director,
            &second,
            "return",
            json!({"reason": " Price too high "}),
        )
        .await;
    assert_eq!(
        (
            &returned["status"],
            &returned["return_comment"],
            &returned["submitted_by"]
        ),
        (&json!("draft"), &json!("Price too high"), &json!(null))
    );
    // The buyer resubmits; the boss drafted it, so still cannot approve it.
    d.step(&d.buyer, &second, "submit", json!({})).await;
    let (status, own) = d
        .post(&d.boss, &step_path(&second, "approve"), json!({}))
        .await;
    assert_eq!(
        (status, code(&own)),
        (StatusCode::FORBIDDEN, "SELF_APPROVAL")
    );
    let cancelled = d
        .step(
            &d.buyer,
            &second,
            "cancel",
            json!({"reason": " Not needed "}),
        )
        .await;
    assert_eq!(
        (&cancelled["status"], &cancelled["end_reason"]),
        (&json!("cancelled"), &json!("Not needed"))
    );
    let (status, gone) = d
        .post(&d.buyer, &step_path(&second, "submit"), json!({}))
        .await;
    assert_eq!(
        (status, code(&gone)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );

    // Reading: anyone with procurement.po.read; another organization finds nothing.
    let (status, read) = d.get(&d.clerk, &path(&order)).await;
    assert_eq!(
        (status, &read["status"]),
        (StatusCode::OK, &json!("issued"))
    );
    let (status, _) = d.get(&d.seller, &path(&order)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = d.get(&d.seller, ORDERS).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let outsider =
        d.w.user_in(
            &d.w.other_org,
            "buyer@other.example.test",
            &["procurement_officer", "director"],
            &[d.w.other_branch.id],
        )
        .await;
    let (status, _) = d.get(&outsider, &path(&order)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = d
        .post(
            &outsider,
            &step_path(&order, "cancel"),
            json!({"reason": "x"}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = d
        .patch(
            &outsider,
            &path(&second),
            json!({"expected_version": 1, "notes": "x"}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, page) = d.get(&outsider, ORDERS).await;
    assert_eq!(
        (status, page["items"].as_array().map(Vec::len)),
        (StatusCode::OK, Some(0))
    );

    // Lists: newest first, filtered, in pages.
    let (_, all) = d.get(&d.clerk, &format!("{ORDERS}?limit=1")).await;
    assert_eq!(all["items"][0]["number"], 2);
    let (_, next) = d
        .get(
            &d.clerk,
            &format!(
                "{ORDERS}?limit=1&after={}",
                all["next_cursor"].as_str().expect("cursor")
            ),
        )
        .await;
    assert_eq!(
        (&next["items"][0]["number"], &next["next_cursor"]),
        (&json!(1), &json!(null))
    );
    let (_, issued_only) = d.get(&d.clerk, &format!("{ORDERS}?status=issued")).await;
    assert_eq!(issued_only["items"].as_array().map(Vec::len), Some(1));
    let (_, by_idle) = d
        .get(&d.clerk, &format!("{ORDERS}?supplier_id={}", id(&idle)))
        .await;
    assert_eq!(by_idle["items"].as_array().map(Vec::len), Some(0));
    let (_, at_a) = d
        .get(
            &d.clerk,
            &format!("{ORDERS}?branch_id={}", d.w.br_a.id.as_uuid()),
        )
        .await;
    assert_eq!(at_a["items"].as_array().map(Vec::len), Some(0));

    // One audit event per change, with the reasons.
    let actions: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT action, reason FROM audit_events
         WHERE object_type = 'purchase_order' AND object_id = $1 ORDER BY seq",
    )
    .bind(Uuid::parse_str(id(&second)).expect("uuid"))
    .fetch_all(&pool)
    .await
    .expect("audit");
    let actions: Vec<(&str, Option<&str>)> = actions
        .iter()
        .map(|(a, r)| {
            (
                a.strip_prefix("procurement.purchase_order.").unwrap_or(a),
                r.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        actions,
        [
            ("created", None),
            ("submitted", None),
            ("returned", Some("Price too high")),
            ("submitted", None),
            ("cancelled", Some("Not needed")),
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn submission_rechecks_the_supplier_and_the_lines(pool: PgPool) {
    let d = Desk::new(pool.clone()).await;
    let cat = Catalogue::new(&d.w).await;
    let (sku, _) = cat.boxed_sku("Synthaprofen").await;
    let supplier = d.supplier("SYN-SUP-03", &[(sku, "box")]).await;
    let line = json!({"sku_id": sku, "unit_code": "box", "quantity": 2});
    let (status, order) = d
        .post(
            &d.buyer,
            ORDERS,
            json!({"supplier_id": id(&supplier), "branch_id": d.w.main.id.as_uuid(),
                   "lines": [line.clone()]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{order}");
    let supplier_path = format!("/api/v1/suppliers/{}", id(&supplier));

    // A supplier blocked after drafting gets neither a submission nor a new order.
    let (status, blocked) = d
        .patch(
            &d.buyer,
            &supplier_path,
            json!({"expected_version": 1, "blocked": true, "blocked_reason": "Recall"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{blocked}");
    let (status, refused) = d
        .post(&d.buyer, &step_path(&order, "submit"), json!({}))
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "SUPPLIER_BLOCKED")
    );
    let (status, refused) = d
        .post(
            &d.buyer,
            ORDERS,
            json!({"supplier_id": id(&supplier), "branch_id": d.w.main.id.as_uuid(),
                   "lines": [line.clone()]}),
        )
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "SUPPLIER_BLOCKED")
    );
    let (status, _) = d
        .patch(
            &d.buyer,
            &supplier_path,
            json!({"expected_version": 2, "blocked": false}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    // A new version of the box (50 capsules) replaces the one the line was written with.
    cat.approved(
        "uoms",
        json!({"sku_id": sku, "unit_code": "box", "numerator": 50, "can_sell": false,
               "can_purchase": true}),
    )
    .await;
    let (status, refused) = d
        .post(&d.buyer, &step_path(&order, "submit"), json!({}))
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "LINE_OUT_OF_DATE"),
        "{refused}"
    );
    let (status, saved) = d
        .patch(
            &d.buyer,
            &path(&order),
            json!({"expected_version": 1, "lines": [line.clone()]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        (
            &saved["lines"][0]["base_quantity"],
            &saved["lines"][0]["conversion_version"]
        ),
        (&json!(100), &json!(2))
    );

    // An item the supplier stopped selling cannot be submitted.
    let (_, items) = d.get(&d.buyer, &format!("{supplier_path}/items")).await;
    let item = &items["items"][0];
    let (status, _) = d
        .patch(
            &d.buyer,
            &format!("{supplier_path}/items/{}", id(item)),
            json!({"expected_version": item["version"], "active": false}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, refused) = d
        .post(&d.buyer, &step_path(&order, "submit"), json!({}))
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "NOT_SUPPLIED")
    );
    let (status, _) = d
        .patch(
            &d.buyer,
            &format!("{supplier_path}/items/{}", id(item)),
            json!({"expected_version": item["version"].as_i64().expect("v") + 1, "active": true}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    d.step(&d.buyer, &order, "submit", json!({})).await;

    // Eight approvals at once from two directors: exactly one approves.
    let approve = step_path(&order, "approve");
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let token = if i % 2 == 0 { &d.director } else { &d.deputy }
                .token
                .clone();
            let (app, approve) = (d.w.app.clone(), approve.clone());
            tokio::spawn(async move {
                Call::post(approve)
                    .token(&token)
                    .idempotency(&Uuid::new_v4().to_string())
                    .json(json!({}))
                    .send(&app)
                    .await
            })
        })
        .collect();
    let mut results = Vec::new();
    for h in handles {
        results.push(h.await.expect("task"));
    }
    let ok = results.iter().filter(|(s, _)| *s == StatusCode::OK).count();
    let lost = results
        .iter()
        .filter(|(s, b)| *s == StatusCode::CONFLICT && code(b) == "INVALID_STATE")
        .count();
    assert_eq!((ok, lost), (1, 7), "{results:?}");
    let (_, read) = d.get(&d.buyer, &path(&order)).await;
    assert_eq!(read["status"], "approved");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_database_keeps_the_order_lifecycle(pool: PgPool) {
    let d = Desk::new(pool.clone()).await;
    let cat = Catalogue::new(&d.w).await;
    let (sku, _) = cat.boxed_sku("Synthazole").await;
    let supplier = d.supplier("SYN-SUP-04", &[(sku, "box")]).await;
    let new_order = || {
        json!({"supplier_id": id(&supplier), "branch_id": d.w.main.id.as_uuid(),
               "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 4}]})
    };
    let (_, draft) = d.post(&d.buyer, ORDERS, new_order()).await;
    let (_, issued) = d.post(&d.buyer, ORDERS, new_order()).await;
    d.step(&d.buyer, &issued, "submit", json!({})).await;
    d.step(&d.director, &issued, "approve", json!({})).await;
    d.step(&d.buyer, &issued, "issue", json!({"method": "phone"}))
        .await;
    let draft_id = Uuid::parse_str(id(&draft)).expect("uuid");
    let issued_id = Uuid::parse_str(id(&issued)).expect("uuid");

    let refused = [
        // No skipping approval, no reopening, no changing who and where.
        "UPDATE purchase_orders SET status = 'issued' WHERE id = $1",
        "UPDATE purchase_orders SET number = 99 WHERE id = $1",
        "DELETE FROM purchase_orders WHERE id = $1",
        // Four eyes: neither the drafter nor the submitter approves.
        "UPDATE purchase_orders SET status = 'submitted', submitted_at = now(),
             submitted_by = (SELECT id FROM users WHERE id <> created_by LIMIT 1),
             approved_by = created_by, approved_at = now() WHERE id = $1",
        "UPDATE purchase_orders SET status = 'submitted', submitted_at = now(),
             submitted_by = (SELECT id FROM users WHERE id <> created_by LIMIT 1),
             approved_by = (SELECT id FROM users WHERE id <> created_by LIMIT 1),
             approved_at = now() WHERE id = $1",
        // A draft has received nothing.
        "UPDATE purchase_order_lines SET received_quantity = 1 WHERE purchase_order_id = $1",
    ];
    for sql in refused {
        let r = sqlx::query(sql).bind(draft_id).execute(&pool).await;
        assert!(r.is_err(), "{sql}");
    }
    let refused = [
        // The lines of an issued order are fixed.
        "UPDATE purchase_order_lines SET quantity = 8, base_quantity = 800 WHERE purchase_order_id = $1",
        "DELETE FROM purchase_order_lines WHERE purchase_order_id = $1",
        "INSERT INTO purchase_order_lines (purchase_order_id, line_no, organization_id, sku_id,
             supplier_item_id, sku_uom_id, unit_code, conversion_version, factor_numerator,
             factor_denominator, quantity, base_quantity)
         SELECT purchase_order_id, 2, organization_id, sku_id, supplier_item_id, sku_uom_id,
             'pack', conversion_version, 100, 1, 1, 100
         FROM purchase_order_lines WHERE purchase_order_id = $1",
        // Never more than ordered, never back down, and an issued order is not edited.
        "UPDATE purchase_order_lines SET received_quantity = 5 WHERE purchase_order_id = $1",
        "UPDATE purchase_orders SET notes = 'changed' WHERE id = $1",
        "UPDATE purchase_orders SET status = 'cancelled' WHERE id = $1",
        // No going back once issued.
        "UPDATE purchase_orders SET status = 'approved' WHERE id = $1",
    ];
    for sql in refused {
        let r = sqlx::query(sql).bind(issued_id).execute(&pool).await;
        assert!(r.is_err(), "{sql}");
    }
    // Receipts (step 7.3) add to an issued order's lines, and never take back.
    let received = "UPDATE purchase_order_lines SET received_quantity = 2, bonus_quantity = 1
                    WHERE purchase_order_id = $1";
    sqlx::query(received)
        .bind(issued_id)
        .execute(&pool)
        .await
        .expect("receipt adds");
    let r = sqlx::query(
        "UPDATE purchase_order_lines SET received_quantity = 1 WHERE purchase_order_id = $1",
    )
    .bind(issued_id)
    .execute(&pool)
    .await;
    assert!(r.is_err(), "received went down");
}

#[sqlx::test(migrations = "../../migrations")]
async fn typed_text_finds_orders_by_number_or_supplier(pool: PgPool) {
    let d = Desk::new(pool).await;
    let cat = Catalogue::new(&d.w).await;
    let (sku, _) = cat.boxed_sku("Synthamox").await;
    let first = d.supplier("SYN-SUP-01", &[(sku, "box")]).await;
    let second = d.supplier("SYN-SUP-02", &[(sku, "box")]).await;
    let main = d.w.main.id.as_uuid();
    let mut orders = Vec::new();
    for supplier in [&first, &second, &first] {
        let (status, order) = d
            .post(
                &d.buyer,
                ORDERS,
                json!({"supplier_id": id(supplier), "branch_id": main,
                       "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 1}]}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{order}");
        orders.push(order);
    }
    assert_eq!(
        orders
            .iter()
            .map(|o| o["number"].clone())
            .collect::<Vec<_>>(),
        [json!(1), json!(2), json!(3)]
    );
    d.step(&d.buyer, &orders[2], "submit", json!({})).await;

    let numbers = async |query: &str| -> Vec<i64> {
        let (status, body) = d.get(&d.clerk, &format!("{ORDERS}?{query}")).await;
        assert_eq!(status, StatusCode::OK, "{query}: {body}");
        body["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|o| o["number"].as_i64().expect("number"))
            .collect()
    };
    for (q, expected) in [
        // The order number, as typed.
        ("q=2", vec![2]),
        ("q=%201%20", vec![1]),
        ("q=9", vec![]),
        // A word of the supplier's code or name, newest first.
        ("q=sup%2001", vec![3, 1]),
        ("q=SYN-SUP-02", vec![2]),
        ("q=synthetic", vec![3, 2, 1]),
        ("q=thetic", vec![]),
        // With the other filters.
        ("q=sup%2001&status=draft", vec![1]),
        ("q=sup%2001&status=submitted", vec![3]),
        (&format!("q=synthetic&supplier_id={}", id(&second)), vec![2]),
    ] {
        assert_eq!(numbers(q).await, expected, "{q}");
    }
    let (status, body) = d.get(&d.clerk, &format!("{ORDERS}?q=--")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["q"], "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_approved_order_has_a_document_a_pdf_and_whatsapp_links(pool: PgPool) {
    let d = Desk::new(pool).await;
    let cat = Catalogue::new(&d.w).await;
    let (sku, _) = cat.boxed_sku("Synthamox").await;
    let (status, supplier) = d
        .post(
            &d.buyer,
            "/api/v1/suppliers",
            json!({"code": "SYN-SUP-09", "name": "Synthetic Supplies Nine", "synthetic": true,
            "contacts": [
                {"name": "Orders Desk", "role": "orders", "phone": "+254 700 000 001",
                 "email": "orders@synthetic.example"},
                {"name": "Nobody"},
                {"name": "Accounts", "email": "accounts@synthetic.example"},
            ]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{supplier}");
    let (status, item) = d
        .post(
            &d.buyer,
            &format!("/api/v1/suppliers/{}/items", id(&supplier)),
            json!({"sku_id": sku, "unit_code": "box", "supplier_item_code": "AMX-500"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{item}");
    let (status, order) = d
        .post(
            &d.buyer,
            ORDERS,
            json!({"supplier_id": id(&supplier), "branch_id": d.w.main.id.as_uuid(),
                   "expected_on": "2026-12-31", "notes": "Deliver to receiving bay",
                   "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 3,
                              "unit_price": "1250.50"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{order}");
    let document = format!("{}/document", path(&order));
    let pdf = format!("{}/pdf", path(&order));

    // A draft is not an order for the supplier yet.
    for p in [&document, &pdf] {
        let (status, refused) = d.get(&d.buyer, p).await;
        assert_eq!(
            (status, code(&refused)),
            (StatusCode::CONFLICT, "INVALID_STATE"),
            "{p}: {refused}"
        );
    }
    d.step(&d.buyer, &order, "submit", json!({})).await;
    d.step(&d.director, &order, "approve", json!({})).await;

    let (status, doc) = d.get(&d.clerk, &document).await;
    assert_eq!(status, StatusCode::OK, "{doc}");
    assert_eq!(
        (
            &doc["number_label"],
            &doc["pdf_filename"],
            &doc["status"],
            &doc["total"],
            &doc["unpriced_lines"],
            &doc["supplier"]["name"],
            &doc["supplier"]["phone"],
            &doc["deliver_to"]["site_name"],
            &doc["organization"]["has_logo"],
        ),
        (
            &json!("PO-00001"),
            &json!("PO-00001.pdf"),
            &json!("approved"),
            &json!("3751.50"),
            &json!(0),
            &json!("Synthetic Supplies Nine"),
            &json!("+254 700 000 001"),
            &json!(d.w.main.name),
            &json!(false),
        )
    );
    let line = &doc["lines"][0];
    assert_eq!(
        (
            &line["supplier_item_code"],
            &line["quantity"],
            &line["line_total"]
        ),
        (&json!("AMX-500"), &json!(3), &json!("3751.50"))
    );
    assert!(doc["approved_by_name"].is_string(), "{doc}");
    assert!(doc["approved_at"].is_string(), "{doc}");
    let recipients = doc["recipients"].as_array().expect("recipients");
    let names: Vec<&str> = recipients
        .iter()
        .map(|r| r["name"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(names, ["Orders Desk", "Accounts"], "only contacts to reach");
    let link = recipients[0]["whatsapp_link"].as_str().expect("link");
    assert!(
        link.starts_with("https://wa.me/254700000001?text=Dear%20Orders%20Desk%2C%20please%20find%20purchase%20order%20PO-00001%20from%20"),
        "{link}"
    );
    assert!(link.contains("Expected%20delivery%202026-12-31."), "{link}");
    assert!(recipients[1]["whatsapp_link"].is_null());

    // Reading the order is the permission.
    let (status, _) = d.get(&d.seller, &document).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = d
        .get(&d.buyer, &format!("{ORDERS}/{}/document", Uuid::new_v4()))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, headers, bytes) = Call::get(&pdf)
        .token(&d.buyer.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/pdf");
    assert_eq!(
        headers["content-disposition"],
        "attachment; filename=\"PO-00001.pdf\""
    );
    assert!(bytes.starts_with(b"%PDF"));
    let (status, _, _) = Call::get(&pdf)
        .token(&d.seller.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Sent over WhatsApp by hand, then recorded.
    let issued = d
        .step(
            &d.buyer,
            &order,
            "issue",
            json!({"method": "whatsapp", "reference": "Sent to Orders Desk"}),
        )
        .await;
    assert_eq!(
        (&issued["status"], &issued["issue_method"]),
        (&json!("issued"), &json!("whatsapp"))
    );
    let (status, doc) = d.get(&d.buyer, &document).await;
    assert_eq!(
        (status, &doc["issue_method"], &doc["status"]),
        (StatusCode::OK, &json!("whatsapp"), &json!("issued"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_approved_order_is_emailed_with_its_pdf_and_the_attempts_are_kept(pool: PgPool) {
    let mut d = Desk::new(pool).await;
    let mailer = Arc::new(CaptureMailer::default());
    d.w.app = app_with_mailer(d.w.pool.clone(), mailer.clone());
    let cat = Catalogue::new(&d.w).await;
    let (sku, _) = cat.boxed_sku("Synthamox").await;
    let (status, supplier) = d
        .post(
            &d.buyer,
            "/api/v1/suppliers",
            json!({"code": "SYN-SUP-08", "name": "Synthetic Supplies Eight", "synthetic": true,
            "contacts": [
                {"name": "Accounts", "role": "accounts", "email": "accounts@synthetic.example"},
                {"name": "Orders Desk", "role": "orders", "phone": "0711 222 333",
                 "email": "orders@synthetic.example"},
            ]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{supplier}");
    let (status, item) = d
        .post(
            &d.buyer,
            &format!("/api/v1/suppliers/{}/items", id(&supplier)),
            json!({"sku_id": sku, "unit_code": "box"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{item}");
    let (status, order) = d
        .post(
            &d.buyer,
            ORDERS,
            json!({"supplier_id": id(&supplier), "branch_id": d.w.main.id.as_uuid(),
                   "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 2,
                              "unit_price": "1000"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{order}");
    let draft_path = format!("{}/email-draft", path(&order));
    let emails = format!("{}/emails", path(&order));
    let send = json!({"to": ["orders@synthetic.example"], "cc": ["accounts@synthetic.example"],
                      "subject": "Purchase order PO-00001", "body": "Dear Orders Desk, attached."});

    // Only an approved order goes to a supplier.
    let (status, refused) = d.post(&d.buyer, &emails, send.clone()).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "INVALID_STATE"),
        "{refused}"
    );
    d.step(&d.buyer, &order, "submit", json!({})).await;
    d.step(&d.director, &order, "approve", json!({})).await;

    let (status, draft) = d.get(&d.buyer, &draft_path).await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    assert_eq!(draft["to"], json!(["orders@synthetic.example"]), "{draft}");
    assert_eq!(
        draft["subject"],
        json!(format!("Purchase order PO-00001 from {}", d.w.org.name))
    );
    let body = draft["body"].as_str().expect("body");
    assert!(body.starts_with("Dear Orders Desk,\n\nPlease find attached our purchase order PO-00001 (1 line, total KES 2,000.00 excl. VAT)."), "{body}");
    assert_eq!(
        (
            &draft["attachment"]["filename"],
            &draft["attachment"]["content_type"],
            &draft["enabled"]
        ),
        (
            &json!("PO-00001.pdf"),
            &json!("application/pdf"),
            &json!(true)
        )
    );
    assert!(
        draft["attachment"]["size_bytes"]
            .as_u64()
            .is_some_and(|n| n > 500),
        "{draft}"
    );
    assert_eq!(draft["suggestions"].as_array().map(Vec::len), Some(2));
    assert_eq!(draft["from"], json!("Medina Test <no-reply@medina.test>"));

    // Reading the order is not enough to send it.
    let (status, _) = d.get(&d.clerk, &draft_path).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = d.post(&d.clerk, &emails, send.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Every address is checked before anything is sent.
    let (status, refused) = d
        .post(&d.buyer, &emails, json!({"to": ["not-an-address"], "cc": ["orders@synthetic.example", "ORDERS@synthetic.example"], "subject": " ", "body": "x"}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(fields(&refused), ["to[0]", "cc[1]", "subject"]);
    assert!(mailer.sent().is_empty());

    // Sent with the PDF attached; a retry under the same key sends nothing more.
    let key = Uuid::new_v4().to_string();
    let (status, sent) = d.post_key(&d.buyer, &emails, &key, send.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    assert_eq!(
        (
            &sent["status"],
            &sent["error"],
            &sent["attachment_filename"],
            &sent["to"],
            &sent["cc"]
        ),
        (
            &json!("sent"),
            &Value::Null,
            &json!("PO-00001.pdf"),
            &json!(["orders@synthetic.example"]),
            &json!(["accounts@synthetic.example"])
        )
    );
    assert!(
        sent["message_id"].is_string() && sent["sent_by_name"].is_string(),
        "{sent}"
    );
    let (status, again) = d.post_key(&d.buyer, &emails, &key, send.clone()).await;
    assert_eq!((status, &again["id"]), (StatusCode::CREATED, &sent["id"]));
    let out = mailer.sent();
    let [one] = out.as_slice() else {
        panic!("one email sent, got {}", out.len())
    };
    assert_eq!(
        (one.subject.as_str(), one.from.as_str()),
        (
            "Purchase order PO-00001",
            "Medina Test <no-reply@medina.test>"
        )
    );
    let [pdf] = one.attachments.as_slice() else {
        panic!("one attachment")
    };
    assert_eq!(
        (pdf.filename.as_str(), pdf.content_type.as_str()),
        ("PO-00001.pdf", "application/pdf")
    );
    assert!(pdf.bytes.starts_with(b"%PDF"));
    assert_eq!(sent["attachment_bytes"], json!(pdf.bytes.len()));

    // Emailing does not mark the order sent.
    let (_, still) = d.get(&d.buyer, &path(&order)).await;
    assert_eq!(still["status"], json!("approved"));

    // A refusal by the mail server is kept with its reason and returned as 502.
    mailer.fail_with("550 5.1.1 mailbox unavailable");
    let (status, failed) = d.post(&d.buyer, &emails, send.clone()).await;
    assert_eq!(
        (status, code(&failed)),
        (StatusCode::BAD_GATEWAY, "EMAIL_FAILED"),
        "{failed}"
    );
    assert!(
        failed["message"]
            .as_str()
            .is_some_and(|m| m.contains("550 5.1.1 mailbox unavailable")),
        "{failed}"
    );

    // The log, newest first, readable by whoever reads the order.
    let (status, log) = d.get(&d.clerk, &emails).await;
    assert_eq!(status, StatusCode::OK, "{log}");
    let statuses: Vec<&Value> = log["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|e| &e["status"])
        .collect();
    assert_eq!(statuses, [&json!("failed"), &json!("sent")]);
    assert_eq!(
        log["items"][0]["error"],
        json!("550 5.1.1 mailbox unavailable")
    );
    assert_eq!(log["items"][0]["message_id"], Value::Null);
    let (status, _) = d.get(&d.seller, &emails).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let audited: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_id = $1 AND action LIKE '%email%' ORDER BY seq",
    )
    .bind(Uuid::parse_str(id(&order)).expect("uuid"))
    .fetch_all(&d.w.pool)
    .await
    .expect("audit");
    assert_eq!(
        audited,
        [
            "procurement.purchase_order.emailed",
            "procurement.purchase_order.email_failed"
        ]
    );

    // The log is never changed.
    let changed = sqlx::query("UPDATE purchase_order_emails SET subject = 'x'")
        .execute(&d.w.pool)
        .await;
    assert!(changed.is_err(), "append-only");

    // Without a mail server, the draft says so and nothing is sent.
    d.w.app = app(d.w.pool.clone());
    let (status, draft) = d.get(&d.buyer, &draft_path).await;
    assert_eq!(
        (status, &draft["enabled"], &draft["from"]),
        (StatusCode::OK, &json!(false), &Value::Null)
    );
    let (status, refused) = d.post(&d.buyer, &emails, send).await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "EMAIL_NOT_SET_UP"),
        "{refused}"
    );
}
