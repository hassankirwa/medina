//! Selling prices over HTTP (products module phase 2; BD-04, BD-42, BD-43): price change
//! requests approved by a second person, the minimum-markup override, rounding, effective
//! dates at each branch's local date, and who sees cost and margin.
//!
//! The product, prices and costs are made up.

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::authenticate;
use medina_application::inventory::post_stock;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{LocationId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const CHANGES: &str = "/api/v1/price-changes";
const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";
const LIST: &str = "/api/v1/products?q=synthprice";

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or_default()
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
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

struct Shop {
    w: World,
    /// Counted in tablets, sold by the box of 100 and the strip of 10.
    sku: Uuid,
    /// finance_officer: drafts and reads costs.
    finance: TestUser,
    /// A second finance_officer.
    finance2: TestUser,
    /// director: approves; reads stock and batches everywhere.
    director: TestUser,
    /// telesales_agent at BR-A: quotes prices, no cost.
    agent: TestUser,
    /// receiving_clerk at MAIN: no prices at all.
    clerk: TestUser,
    /// finance_officer of another organization.
    outsider: TestUser,
}

impl Shop {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let cat = Catalogue::new(&w).await;
        let mf = cat
            .approved("manufacturers", json!({"name": "Synthprice Maker Ltd"}))
            .await;
        let product = cat
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthprice"}),
            )
            .await;
        let sku = cat
            .approved(
                "skus",
                json!({"product_id": product["id"], "base_unit": "tablet", "presentation": "box"}),
            )
            .await;
        for (unit, n) in [("box", 100), ("strip", 10)] {
            cat.approved(
                "uoms",
                json!({"sku_id": sku["id"], "unit_code": unit, "numerator": n,
                       "can_sell": true, "can_purchase": unit == "box"}),
            )
            .await;
        }
        let a = [w.br_a.id];
        Self {
            sku: id(&sku).parse().expect("uuid"),
            finance: w
                .named_user_in(
                    &w.org,
                    "fin@example.test",
                    "Fiona Finance",
                    &["finance_officer"],
                    &[w.main.id],
                )
                .await,
            finance2: w.user("fin2@example.test", &["finance_officer"], &[]).await,
            director: w
                .user(
                    "dir@example.test",
                    &["director"],
                    &[w.main.id, w.br_a.id, w.br_b.id],
                )
                .await,
            agent: w.user("agent@example.test", &["telesales_agent"], &a).await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &[w.main.id])
                .await,
            outsider: w
                .user_in(&w.other_org, "fin@other.test", &["finance_officer"], &[])
                .await,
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

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn ok(&self, user: &TestUser, path: &str) -> Value {
        let (status, body) = self.get(user, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    /// The BD-04 values, proposed by finance and approved by the director.
    async fn approve_settings(&self) {
        let (status, p) = self
            .post(
                &self.finance,
                PROPOSALS,
                json!({"value": {"markup_basis": "markup", "min_markup_main_to_branch": "2",
                                 "min_markup_branch_selling": "10", "margin_flag_below": "15",
                                 "rounding": "half_up_whole_shilling"},
                       "comment": "BD-04"}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{p}");
        for (who, step) in [(&self.finance, "submit"), (&self.director, "approve")] {
            let (status, body) = self
                .post(who, &format!("{PROPOSALS}/{}/{step}", id(&p)), json!({}))
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
    }

    /// 2.48 per tablet, as if received (the receipt path is covered in `pricing.rs`).
    async fn set_cost(&self, average: &str) {
        sqlx::query(
            "INSERT INTO sku_costs (organization_id, sku_id, average_cost, version)
             VALUES ($1, $2, $3::numeric, 1)",
        )
        .bind(self.w.org.id.as_uuid())
        .bind(self.sku)
        .bind(average)
        .execute(&self.w.pool)
        .await
        .expect("cost");
    }

    async fn today(&self, zone: &str) -> String {
        sqlx::query_scalar("SELECT ((now() AT TIME ZONE $1)::date)::text")
            .bind(zone)
            .fetch_one(&self.w.pool)
            .await
            .expect("date")
    }

    /// The latest local date over the organization's branches.
    async fn latest_today(&self) -> String {
        sqlx::query_scalar(
            "SELECT max((now() AT TIME ZONE timezone)::date)::text FROM branches
             WHERE organization_id = $1 AND active",
        )
        .bind(self.w.org.id.as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("date")
    }

    async fn draft(&self, user: &TestUser, effective: &str, lines: Value) -> Value {
        let (status, change) = self
            .post(
                user,
                CHANGES,
                json!({"sku_id": self.sku, "effective_from": effective,
                       "reason": "Supplier cost increase", "lines": lines}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{change}");
        change
    }

    async fn step(
        &self,
        user: &TestUser,
        change: &Value,
        step: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        self.post(user, &format!("{CHANGES}/{}/{step}", id(change)), body)
            .await
    }

    /// Drafted by finance, submitted and approved by the director.
    async fn approved(&self, effective: &str, lines: Value) -> Value {
        let c = self.draft(&self.finance, effective, lines).await;
        let (status, c) = self
            .step(&self.finance, &c, "submit", json!({"expected_version": 1}))
            .await;
        assert_eq!(status, StatusCode::OK, "{c}");
        let (status, c) = self
            .step(
                &self.director,
                &c,
                "approve",
                json!({"expected_version": 2, "override_below_minimum": true,
                       "comment": "Agreed"}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{c}");
        c
    }

    fn prices(&self) -> String {
        format!("/api/v1/skus/{}/prices", self.sku)
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_price_change_needs_approved_settings_and_a_second_person(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    let today = s.latest_today().await;
    let lines = json!([{"level": "wholesale", "unit_code": "box", "price": "335.50"},
                       {"level": "retail", "unit_code": "strip", "price": "42"}]);

    // Nothing is priced until the pricing settings are approved.
    let (status, body) = s
        .post(
            &s.finance,
            CHANGES,
            json!({"sku_id": s.sku, "effective_from": today, "reason": "x", "lines": lines}),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "PRICING_SETTINGS_NOT_APPROVED"),
        "{body}"
    );
    s.approve_settings().await;
    s.set_cost("2.48").await;

    // Only finance drafts; every wrong field is named.
    let (status, _) = s
        .post(
            &s.director,
            CHANGES,
            json!({"sku_id": s.sku, "effective_from": today, "reason": "x", "lines": lines}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = s
        .post(
            &s.finance,
            CHANGES,
            json!({"sku_id": s.sku, "effective_from": "2020-01-01", "reason": " ",
                   "lines": [{"level": "wholesale", "unit_code": "tablet", "price": "1"},
                             {"level": "retail", "unit_code": "box", "price": "0.4"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        fields(&body),
        [
            "effective_from",
            "reason",
            "lines[0].unit_code",
            "lines[1].price"
        ]
    );

    // A draft: the price is rounded half up to whole shillings by the setting; the same key
    // and body replay it, another body is a conflict.
    let body = json!({"sku_id": s.sku, "effective_from": today,
                      "reason": "Supplier cost increase", "lines": lines});
    let (status, draft) = s.post_key(&s.finance, CHANGES, "pc-1", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{draft}");
    assert_eq!(
        (&draft["number"], &draft["status"]),
        (&json!(1), &json!("draft"))
    );
    let wholesale = &draft["lines"][0];
    assert_eq!(
        (
            &wholesale["requested_price"],
            &wholesale["price"],
            &wholesale["current_price"]
        ),
        (&json!("335.50"), &json!("336.00"), &Value::Null)
    );
    // Against the latest cost: a box costs 248.00, so 336.00 is a 26.19% margin. Branches
    // inherit organization prices, so the minimum is the branch's (BD-44): the transfer
    // price 252.96 (+2%) plus 10%, 278.256, up to 278.26.
    assert_eq!(wholesale["new"]["unit_cost"], "248.000000");
    assert_eq!(wholesale["new"]["branch_cost"], "252.960000");
    assert_eq!(wholesale["new"]["margin_percent"], "26.19");
    assert_eq!(wholesale["new"]["minimum_price"], "278.26");
    assert_eq!(draft["needs_override"], false);
    assert_eq!(draft["created_by_name"], "Fiona Finance");
    let (status, again) = s.post_key(&s.finance, CHANGES, "pc-1", body).await;
    assert_eq!((status, &again["id"]), (StatusCode::CREATED, &draft["id"]));
    let (status, clash) = s
        .post_key(
            &s.finance,
            CHANGES,
            "pc-1",
            json!({"sku_id": s.sku, "effective_from": today, "reason": "other",
                   "lines": lines}),
        )
        .await;
    assert_eq!(
        (status, code(&clash)),
        (StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT")
    );

    // The second finance officer edits it; a stale version is refused.
    let path = format!("{CHANGES}/{}", id(&draft));
    let (status, edited) = Call::patch(&path)
        .token(&s.finance2.token)
        .json(json!({"expected_version": 1, "reason": "Supplier cost increase on GRN"}))
        .send(&s.w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{edited}");
    let (status, stale) = Call::patch(&path)
        .token(&s.finance.token)
        .json(json!({"expected_version": 1, "reason": "late"}))
        .send(&s.w.app)
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );

    // A draft is not decided; the drafter submits; submitting again on a stale version fails.
    let (status, early) = s
        .step(
            &s.director,
            &draft,
            "approve",
            json!({"expected_version": 2}),
        )
        .await;
    assert_eq!(
        (status, code(&early)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );
    let (status, stale) = s
        .step(&s.finance, &draft, "submit", json!({"expected_version": 1}))
        .await;
    assert_eq!(
        (status, code(&stale)),
        (StatusCode::CONFLICT, "VERSION_CONFLICT")
    );
    let (status, submitted) = s
        .step(&s.finance, &draft, "submit", json!({"expected_version": 2}))
        .await;
    assert_eq!(status, StatusCode::OK, "{submitted}");
    let (status, frozen) = Call::patch(&path)
        .token(&s.finance.token)
        .json(json!({"expected_version": 3, "reason": "too late"}))
        .send(&s.w.app)
        .await;
    assert_eq!(
        (status, code(&frozen)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );

    // Four eyes: neither the drafter-submitter nor the editor decides it, even holding
    // pricing.approve; a rejection needs a comment.
    for maker in [&s.finance, &s.finance2] {
        let (status, body) = s
            .step(maker, &draft, "approve", json!({"expected_version": 3}))
            .await;
        assert_eq!(
            (status, code(&body)),
            (StatusCode::FORBIDDEN, "SELF_APPROVAL"),
            "{body}"
        );
    }
    let (status, _) = s
        .step(
            &s.director,
            &draft,
            "reject",
            json!({"expected_version": 3}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, approved) = s
        .step(
            &s.director,
            &draft,
            "approve",
            json!({"expected_version": 3}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    assert_eq!(approved["below_minimum_overridden"], false);
    assert_eq!(approved["average_cost_at_decision"], "2.480000");
    assert_eq!(approved["lines"][0]["approved_minimum_price"], "278.26");
    assert_eq!(approved["lines"][0]["approved_below_minimum"], false);
    // The prices are in force (effective today) and now "current".
    let prices = s.ok(&s.finance, &s.prices()).await;
    let in_force: Vec<_> = prices["in_force"]
        .as_array()
        .expect("prices")
        .iter()
        .map(|p| {
            (
                p["level"].clone(),
                p["unit_code"].clone(),
                p["price"].clone(),
            )
        })
        .collect();
    assert_eq!(
        in_force,
        [
            (json!("wholesale"), json!("box"), json!("336.00")),
            (json!("retail"), json!("strip"), json!("42.00"))
        ]
    );
    assert_eq!(prices["in_force"][0]["approved_by_name"], "Test User");

    // A second change compares with the price in force: +5.00%... and is rejected and a
    // third withdrawn; the list filters by status and SKU.
    let second = s
        .draft(
            &s.finance,
            &today,
            json!([{"level": "wholesale", "unit_code": "box", "price": "352.80"}]),
        )
        .await;
    assert_eq!(second["lines"][0]["current_price"], "336.00");
    assert_eq!(second["lines"][0]["price"], "353.00");
    assert_eq!(second["lines"][0]["change_percent"], "5.06");
    assert_eq!(second["lines"][0]["now"]["margin_percent"], "26.19");
    s.step(
        &s.finance,
        &second,
        "submit",
        json!({"expected_version": 1}),
    )
    .await;
    let (status, rejected) = s
        .step(
            &s.finance2,
            &second,
            "reject",
            json!({"expected_version": 2, "comment": "Wait for month end"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{rejected}");
    let third = s
        .draft(
            &s.finance2,
            &today,
            json!([{"level": "retail", "unit_code": "box", "price": "400"}]),
        )
        .await;
    let (status, withdrawn) = s
        .step(
            &s.finance2,
            &third,
            "withdraw",
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(
        (status, &withdrawn["status"]),
        (StatusCode::OK, &json!("withdrawn"))
    );
    let list = s.ok(&s.director, CHANGES).await;
    let statuses: Vec<_> = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|c| c["status"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(statuses, ["withdrawn", "rejected", "approved"]);
    let only = s
        .ok(
            &s.director,
            &format!("{CHANGES}?status=approved&sku_id={}", s.sku),
        )
        .await;
    assert_eq!(only["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(only["items"][0]["line_count"], 2);
    let page = s.ok(&s.director, &format!("{CHANGES}?limit=2")).await;
    let next = s
        .ok(
            &s.director,
            &format!(
                "{CHANGES}?limit=2&before={}",
                page["next_before"].as_str().expect("next")
            ),
        )
        .await;
    assert_eq!(next["items"][0]["id"], approved["id"]);

    // History lists each price with its change; nothing on the list ever changes.
    let history = s
        .ok(
            &s.agent,
            &format!("/api/v1/skus/{}/prices/history?level=wholesale", s.sku),
        )
        .await;
    assert_eq!(history["items"].as_array().map(Vec::len), Some(1));
    assert_eq!(history["items"][0]["price_change_number"], 1);
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_type = 'price_change' AND object_id = $1
          ORDER BY occurred_at, action",
    )
    .bind(Uuid::parse_str(id(&draft)).expect("uuid"))
    .fetch_all(&pool)
    .await
    .expect("audit");
    assert_eq!(
        actions,
        [
            "pricing.price_change.created",
            "pricing.price_change.updated",
            "pricing.price_change.submitted",
            "pricing.price_change.approved"
        ]
    );
    for sql in [
        "UPDATE sku_prices SET price = 1",
        "DELETE FROM sku_prices",
        "UPDATE price_changes SET reason = 'x' WHERE status = 'approved'",
        "UPDATE price_change_lines SET price = 1",
    ] {
        assert!(sqlx::query(sql).execute(&pool).await.is_err(), "{sql}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_sku_deactivated_after_drafting_takes_no_price(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    let today = s.latest_today().await;
    let change = s
        .draft(
            &s.finance,
            &today,
            json!([{"level": "wholesale", "unit_code": "box", "price": "320"}]),
        )
        .await;
    s.step(
        &s.finance,
        &change,
        "submit",
        json!({"expected_version": 1}),
    )
    .await;
    // A steward retires the SKU while the request waits for approval.
    sqlx::query("UPDATE skus SET status = 'inactive' WHERE id = $1")
        .bind(s.sku)
        .execute(&s.w.pool)
        .await
        .expect("deactivate");
    let (status, body) = s
        .step(
            &s.director,
            &change,
            "approve",
            json!({"expected_version": 2}),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "INVALID_STATE"),
        "{body}"
    );
    let prices: i64 = sqlx::query_scalar("SELECT count(*) FROM sku_prices WHERE sku_id = $1")
        .bind(s.sku)
        .fetch_one(&s.w.pool)
        .await
        .expect("count");
    assert_eq!(prices, 0, "nothing put on the price list");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_price_change_that_changes_nothing_is_refused(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    let today = s.latest_today().await;
    s.approved(
        &today,
        json!([{"level": "wholesale", "unit_code": "box", "price": "320"}]),
    )
    .await;

    // The same price again, alone or next to a real change: that line is refused.
    let (status, body) = s
        .post(
            &s.finance,
            CHANGES,
            json!({"sku_id": s.sku, "effective_from": today, "reason": "Again",
                   "lines": [{"level": "retail", "unit_code": "strip", "price": "40"},
                             {"level": "wholesale", "unit_code": "box", "price": "320"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), vec!["lines[1].price".to_owned()], "{body}");

    // Two requests for the same new price: once one is approved, the other changes nothing.
    let lines = json!([{"level": "wholesale", "unit_code": "box", "price": "330"}]);
    let first = s.draft(&s.finance, &today, lines.clone()).await;
    let second = s.draft(&s.finance, &today, lines).await;
    for c in [&first, &second] {
        let (status, body) = s
            .step(&s.finance, c, "submit", json!({"expected_version": 1}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let approve = json!({"expected_version": 2, "override_below_minimum": true,
                         "comment": "Agreed"});
    let (status, body) = s
        .step(&s.director, &first, "approve", approve.clone())
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = s.step(&s.director, &second, "approve", approve).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "INVALID_STATE"),
        "{body}"
    );
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM sku_prices WHERE sku_id = $1")
        .bind(s.sku)
        .fetch_one(&s.w.pool)
        .await
        .expect("count");
    assert_eq!(rows, 2, "320 then 330; the repeat added nothing");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_price_under_the_minimum_markup_needs_an_explained_override(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    let today = s.latest_today().await;

    // No cost yet: nothing to check against, so approving needs the override too.
    let blind = s
        .draft(
            &s.finance,
            &today,
            json!([{"level": "retail", "unit_code": "strip", "price": "40"}]),
        )
        .await;
    assert_eq!(blind["needs_override"], true);
    assert_eq!(blind["lines"][0]["new"]["below_minimum"], Value::Null);
    s.step(&s.finance, &blind, "submit", json!({"expected_version": 1}))
        .await;
    let (status, body) = s
        .step(
            &s.director,
            &blind,
            "approve",
            json!({"expected_version": 2}),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "BELOW_MINIMUM_MARKUP"),
        "{body}"
    );

    // With a cost of 248.00 a box, 260.00 is under 278.26 and its 4.62% margin is flagged.
    s.set_cost("2.48").await;
    let low = s
        .draft(
            &s.finance,
            &today,
            json!([{"level": "wholesale", "unit_code": "box", "price": "260"}]),
        )
        .await;
    let new = &low["lines"][0]["new"];
    assert_eq!(
        (
            &new["below_minimum"],
            &new["margin_flagged"],
            &new["margin_percent"]
        ),
        (&json!(true), &json!(true), &json!("4.62"))
    );
    s.step(&s.finance, &low, "submit", json!({"expected_version": 1}))
        .await;
    let (status, body) = s
        .step(&s.director, &low, "approve", json!({"expected_version": 2}))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "BELOW_MINIMUM_MARKUP"),
        "{body}"
    );
    let (status, body) = s
        .step(
            &s.director,
            &low,
            "approve",
            json!({"expected_version": 2, "override_below_minimum": true}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["comment"]);
    let (status, approved) = s
        .step(
            &s.director,
            &low,
            "approve",
            json!({"expected_version": 2, "override_below_minimum": true,
                   "comment": "Matching a competitor's tender price for one quarter"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["below_minimum_overridden"], true);
    assert_eq!(approved["lines"][0]["approved_below_minimum"], true);
    assert_eq!(
        approved["decision_comment"],
        "Matching a competitor's tender price for one quarter"
    );
    // The price in force carries its flags for those who read cost.
    let prices = s.ok(&s.finance, &s.prices()).await;
    assert_eq!(prices["in_force"][0]["figures"]["below_minimum"], true);
    assert_eq!(prices["in_force"][0]["figures"]["margin_flagged"], true);
    assert_eq!(prices["settings"]["min_markup_branch_selling"], "10");
}

#[sqlx::test(migrations = "../../migrations")]
async fn prices_take_effect_at_midnight_in_each_branch_timezone(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    // MAIN keeps the earliest clock on earth, BR-A the latest: their dates always differ.
    for (branch, zone) in [
        (s.w.main.id, "Pacific/Kiritimati"),
        (s.w.br_a.id, "Pacific/Pago_Pago"),
    ] {
        sqlx::query("UPDATE branches SET timezone = $2 WHERE id = $1")
            .bind(branch.as_uuid())
            .bind(zone)
            .execute(&pool)
            .await
            .expect("zone");
    }
    s.approve_settings().await;
    s.set_cost("2.48").await;
    let main_today = s.today("Pacific/Kiritimati").await;
    let br_a_today = s.today("Pacific/Pago_Pago").await;
    assert!(br_a_today < main_today);

    // "Today" for an effective date is the latest branch date: BR-A's today would already
    // be in the past at MAIN.
    let (status, body) = s
        .post(
            &s.finance,
            CHANGES,
            json!({"sku_id": s.sku, "effective_from": br_a_today, "reason": "x",
                   "lines": [{"level": "wholesale", "unit_code": "box", "price": "320"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["effective_from"]);
    s.approved(
        &main_today,
        json!([{"level": "wholesale", "unit_code": "box", "price": "320"}]),
    )
    .await;

    // Past midnight at MAIN it is in force there; BR-A has not reached that date yet, so it
    // is scheduled there. No job moves it: each read takes the branch's own date.
    let main = s
        .ok(
            &s.finance,
            &format!("{}?branch_id={}", s.prices(), s.w.main.id),
        )
        .await;
    assert_eq!(main["as_of"], json!(main_today));
    assert_eq!(main["in_force"][0]["price"], "320.00");
    assert_eq!(main["scheduled"], json!([]));
    let br_a = s
        .ok(
            &s.agent,
            &format!("{}?branch_id={}", s.prices(), s.w.br_a.id),
        )
        .await;
    assert_eq!(br_a["as_of"], json!(br_a_today));
    assert_eq!(br_a["in_force"], json!([]));
    assert_eq!(br_a["scheduled"][0]["price"], "320.00");
    assert_eq!(br_a["scheduled"][0]["effective_from"], json!(main_today));
    // The agent quotes at BR-A only: MAIN is outside their scope, so it is not found.
    let (status, _) = s
        .get(
            &s.agent,
            &format!("{}?branch_id={}", s.prices(), s.w.main.id),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    // A warehouse operator at MAIN sees the branch but holds no pricing permission.
    let operator =
        s.w.user("op@example.test", &["warehouse_operator"], &[s.w.main.id])
            .await;
    let (status, _) = s
        .get(
            &operator,
            &format!("{}?branch_id={}", s.prices(), s.w.main.id),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// Stock in MAIN.STORE, as a goods receipt posts it.
async fn stock(s: &Shop, lot: &str, expiry: &str, boxes: i64) {
    let store = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
         VALUES ($1, $2, $3, $4, $4, 'store')",
    )
    .bind(store)
    .bind(s.w.org.id.as_uuid())
    .bind(s.w.main.id.as_uuid())
    .bind(format!("MAIN.{lot}"))
    .execute(&s.w.pool)
    .await
    .expect("location");
    let clerk = authenticate(
        &verifier(),
        &s.w.directory,
        &s.clerk.token,
        Some(s.w.org.id),
    )
    .await
    .expect("clerk");
    let posting = NewPosting {
        site: s.w.main.id,
        kind: PostingKind::Receipt,
        source: PostingSource {
            kind: "goods_receipt".into(),
            id: Uuid::now_v7(),
        },
        reason: None,
        lines: vec![PostingLine {
            location_id: LocationId::from_uuid(store),
            sku_id: SkuId::from_uuid(s.sku),
            batch: BatchRef::Lot {
                lot_number: LotNumber::parse(lot).expect("lot"),
                expiry: Expiry::parse(expiry).expect("expiry"),
                manufactured_on: None,
            },
            bucket: StockBucket::Available,
            quantity: boxes,
            unit: UnitCode::parse("unit", "box").expect("unit"),
        }],
    };
    let meta = CommandMeta {
        organization_id: s.w.org.id,
        actor: Actor::User {
            user_id: clerk.user_id,
            session_id: None,
        },
        request_id: None,
        idempotency: None,
    };
    post_stock(&s.w.directory, &clerk, &meta, &posting)
        .await
        .expect("stock");
}

#[sqlx::test(migrations = "../../migrations")]
async fn cost_and_margin_are_shown_to_finance_and_approvers_only(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    stock(&s, "SYN-P-1", "2030-06", 3).await;
    let today = s.latest_today().await;
    s.approved(
        &today,
        json!([{"level": "wholesale", "unit_code": "box", "price": "320"},
               {"level": "retail", "unit_code": "strip", "price": "40"}]),
    )
    .await;

    // Prices: finance sees the figures, the telesales agent the prices only, the clerk
    // nothing.
    let finance = s.ok(&s.finance, &s.prices()).await;
    assert_eq!(finance["cost"]["average_cost"], "2.480000");
    assert_eq!(finance["in_force"][0]["figures"]["margin_percent"], "22.50");
    assert_eq!(finance["units"][0]["unit_cost"], "24.800000");
    let agent = s.ok(&s.agent, &s.prices()).await;
    assert_eq!(agent["in_force"][0]["price"], "320.00");
    assert_eq!(
        (
            &agent["cost"],
            &agent["settings"],
            &agent["in_force"][0]["figures"],
            &agent["units"][0]["unit_cost"]
        ),
        (&Value::Null, &Value::Null, &Value::Null, &Value::Null)
    );
    assert_eq!(s.get(&s.clerk, &s.prices()).await.0, StatusCode::FORBIDDEN);
    for path in [
        CHANGES.to_owned(),
        format!("/api/v1/skus/{}/prices/history", s.sku),
    ] {
        assert_eq!(
            s.get(&s.clerk, &path).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    assert_eq!(s.get(&s.agent, CHANGES).await.0, StatusCode::FORBIDDEN);

    // The products list: the wholesale price of the default unit (the box), and its margin
    // for cost readers only.
    let item = s.ok(&s.director, LIST).await["items"][0].clone();
    assert_eq!(
        (&item["wholesale"]["unit_code"], &item["wholesale"]["price"]),
        (&json!("box"), &json!("320.00"))
    );
    assert_eq!(
        (
            &item["wholesale"]["unit_cost"],
            &item["wholesale"]["margin_percent"]
        ),
        (&json!("248.00"), &json!("22.50"))
    );
    assert_eq!(item["skus"][0]["average_cost"], "2.480000");
    let item = s.ok(&s.agent, LIST).await["items"][0].clone();
    assert_eq!(item["wholesale"]["price"], "320.00");
    assert_eq!(
        (
            &item["wholesale"]["unit_cost"],
            &item["wholesale"]["margin_percent"],
            &item["skus"][0]["average_cost"]
        ),
        (&Value::Null, &Value::Null, &Value::Null)
    );
    let item = s.ok(&s.clerk, LIST).await["items"][0].clone();
    assert_eq!(item["wholesale"], Value::Null);

    // Stock value at cost: 300 tablets × 2.48 = 744.00, for cost readers only.
    let overview = s.ok(&s.director, "/api/v1/products/overview").await;
    assert_eq!(overview["stock"]["value"]["stock_value"], "744.00");
    assert_eq!(overview["stock"]["value"]["skus_without_cost"], 0);
    assert_eq!(overview["stock"]["value"]["expired_value"], "0.00");
    let clerk = s.ok(&s.clerk, "/api/v1/products/overview").await;
    assert_eq!(clerk["stock"]["value"], Value::Null);
    let batches = s.ok(&s.director, "/api/v1/stock/batches").await;
    assert_eq!(batches["items"][0]["value_at_cost"], "744.00");
    assert_eq!(batches["items"][0]["average_cost"], "2.480000");
    let head =
        s.w.user("head@example.test", &["branch_manager"], &[s.w.main.id])
            .await;
    let batches = s.ok(&head, "/api/v1/stock/batches").await;
    assert_eq!(batches["items"][0]["value_at_cost"], Value::Null);
}

#[sqlx::test(migrations = "../../migrations")]
async fn prices_stay_inside_the_organization(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.approve_settings().await;
    let today = s.latest_today().await;
    let change = s
        .draft(
            &s.finance,
            &today,
            json!([{"level": "wholesale", "unit_code": "box", "price": "320"}]),
        )
        .await;
    for path in [
        s.prices(),
        format!("/api/v1/skus/{}/prices/history", s.sku),
        format!("{CHANGES}/{}", id(&change)),
    ] {
        assert_eq!(
            s.get(&s.outsider, &path).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let (status, _) = s
        .step(
            &s.outsider,
            &change,
            "submit",
            json!({"expected_version": 1}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, body) = s
        .post(
            &s.outsider,
            CHANGES,
            json!({"sku_id": s.sku, "effective_from": today, "reason": "x",
                   "lines": [{"level": "wholesale", "unit_code": "box", "price": "1"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(s.ok(&s.outsider, CHANGES).await["items"], json!([]));
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_branch_has_its_own_price_and_the_main_warehouse_has_none(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    let today = s.latest_today().await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    s.approved(
        &today,
        json!([{"level": "wholesale", "unit_code": "box", "price": "320"}]),
    )
    .await;

    // The main warehouse sells from the organization list only.
    let (status, body) = s
        .post(
            &s.finance,
            CHANGES,
            json!({"sku_id": s.sku, "branch_id": s.w.main.id, "effective_from": today,
                   "reason": "x",
                   "lines": [{"level": "wholesale", "unit_code": "box", "price": "300"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["branch_id"]);

    // BR-A's own price: on the branch cost 252.96, 290.00 earns 12.77% (flagged) and meets
    // the 278.26 minimum. It still shows what BR-A sells at today: the organization's 320.
    let (status, draft) = s
        .post(
            &s.finance,
            CHANGES,
            json!({"sku_id": s.sku, "branch_id": s.w.br_a.id, "effective_from": today,
                   "reason": "Match Mombasa competitors",
                   "lines": [{"level": "wholesale", "unit_code": "box", "price": "290"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{draft}");
    assert_eq!(draft["branch"]["code"], "BR-A");
    assert_eq!(draft["seller"], "branch");
    let line = &draft["lines"][0];
    assert_eq!(
        (&line["current_price"], &line["current_source"]),
        (&json!("320.00"), &json!("organization"))
    );
    assert_eq!(line["new"]["unit_cost"], "252.960000");
    assert_eq!(line["new"]["minimum_price"], "278.26");
    assert_eq!(line["new"]["margin_percent"], "12.77");
    assert_eq!(line["new"]["margin_flagged"], true);
    assert_eq!(draft["needs_override"], false);
    let (status, c) = s
        .step(&s.finance, &draft, "submit", json!({"expected_version": 1}))
        .await;
    assert_eq!(status, StatusCode::OK, "{c}");
    let (status, c) = s
        .step(&s.director, &c, "approve", json!({"expected_version": 2}))
        .await;
    assert_eq!(status, StatusCode::OK, "{c}");

    // BR-A sells at its own price; the agent there sees it without cost.
    let (status, at_a) = s
        .get(
            &s.agent,
            &format!("{}?branch_id={}", s.prices(), s.w.br_a.id),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{at_a}");
    assert_eq!(
        (
            &at_a["in_force"][0]["price"],
            &at_a["in_force"][0]["source"]
        ),
        (&json!("290.00"), &json!("branch"))
    );
    assert_eq!(at_a["in_force"][0]["figures"], Value::Null);

    // Every site at once, main warehouse first.
    let (status, sites) = s
        .get(&s.finance, &format!("/api/v1/skus/{}/branch-prices", s.sku))
        .await;
    assert_eq!(status, StatusCode::OK, "{sites}");
    let shown: Vec<(String, String, String)> = sites["sites"]
        .as_array()
        .expect("sites")
        .iter()
        .map(|site| {
            (
                site["branch"]["code"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                site["prices"][0]["price"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                site["prices"][0]["source"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("MAIN", "320.00", "organization"),
            ("BR-A", "290.00", "branch"),
            ("BR-B", "320.00", "organization"),
        ]
        .map(|(a, b, c)| (a.to_owned(), b.to_owned(), c.to_owned()))
    );

    // The price lists screen: one branch price, flagged; the agent cannot filter by cost.
    let (status, list) = s
        .get(&s.finance, "/api/v1/price-lists?branch_only=true")
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["total"], 1);
    assert_eq!(list["items"][0]["organization_price"], "320.00");
    assert_eq!(list["counts"]["margin_flagged"], 1);
    let (status, _) = s
        .get(&s.agent, "/api/v1/price-lists?below_minimum=true")
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// A file download: status, the header value and the body as text (CSV) or bytes.
async fn download(s: &Shop, user: &TestUser, path: &str) -> (StatusCode, String, Vec<u8>) {
    let (status, headers, bytes) = Call::get(path).token(&user.token).send_raw(&s.w.app).await;
    let disposition = headers
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    (status, disposition, bytes)
}

fn csv_rows(bytes: &[u8]) -> Vec<Vec<String>> {
    String::from_utf8(bytes.to_vec())
        .expect("utf-8")
        .lines()
        .map(|l| l.split(',').map(String::from).collect())
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_price_list_exports_for_editing_with_cost_for_finance_only(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    let today = s.latest_today().await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    s.approved(
        &today,
        json!([{"level": "wholesale", "unit_code": "box", "price": "320"}]),
    )
    .await;

    // Finance: the organization list, as CSV, with the read-only cost columns.
    let (status, disposition, bytes) = download(
        &s,
        &s.finance,
        "/api/v1/price-lists/export?format=csv&level=wholesale",
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(disposition.contains("prices-org-"), "{disposition}");
    let rows = csv_rows(&bytes);
    assert_eq!(
        rows[0][..5],
        [
            "product_code",
            "branch_code",
            "price_level",
            "new_price",
            "effective_date"
        ]
    );
    assert!(rows[0].contains(&"minimum_price".to_string()));
    let box_row = &rows[1];
    assert_eq!(box_row[1..4], ["ORG", "WHOLESALE_BOX", ""]);
    let at = |name: &str| rows[0].iter().position(|c| c == name).expect(name);
    assert_eq!(box_row[at("current_price")], "320.00");
    // The organization list is checked against the branch minimum (BD-44).
    assert_eq!(box_row[at("cost")], "248.00");
    assert_eq!(box_row[at("minimum_price")], "278.26");

    // The agent quotes at BR-A: BR-A's prices (the organization's here), no cost.
    let path = format!(
        "/api/v1/price-lists/export?format=csv&branch_id={}",
        s.w.br_a.id
    );
    let (status, disposition, bytes) = download(&s, &s.agent, &path).await;
    assert_eq!(status, StatusCode::OK);
    assert!(disposition.contains("prices-br-a-"), "{disposition}");
    let rows = csv_rows(&bytes);
    assert!(!rows[0].contains(&"cost".to_string()));
    assert_eq!(rows[1][1], "BR-A");
    // Never the organization list for a quoter, nor a list for the main warehouse.
    let (status, ..) = download(&s, &s.agent, "/api/v1/price-lists/export").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let path = format!("/api/v1/price-lists/export?branch_id={}", s.w.main.id);
    let (status, ..) = download(&s, &s.finance, &path).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // The blank template, as Excel.
    let (status, disposition, bytes) = download(&s, &s.agent, "/api/v1/price-lists/template").await;
    assert_eq!(status, StatusCode::OK);
    assert!(disposition.contains("price-import-template.xlsx"));
    assert_eq!(&bytes[..2], b"PK", "an xlsx file is a zip");
}

async fn check_import(s: &Shop, user: &TestUser, file: &str, bytes: &[u8]) -> (StatusCode, Value) {
    Call::post(format!("/api/v1/price-lists/import/check?file_name={file}"))
        .token(&user.token)
        .csv(bytes)
        .send(&s.w.app)
        .await
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_edited_export_imports_back_as_one_draft_request(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    let today = s.latest_today().await;
    s.approve_settings().await;
    s.set_cost("2.48").await;
    s.approved(
        &today,
        json!([{"level": "wholesale", "unit_code": "box", "price": "320"},
               {"level": "retail", "unit_code": "strip", "price": "40"}]),
    )
    .await;

    // Export BR-A (it follows the organization list) as CSV, unchanged: every row no change.
    let path = format!(
        "/api/v1/price-lists/export?format=csv&branch_id={}",
        s.w.br_a.id
    );
    let (status, _, exported) = download(&s, &s.finance, &path).await;
    assert_eq!(status, StatusCode::OK);
    let (status, checked) = check_import(&s, &s.finance, "br-a.csv", &exported).await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert_eq!(checked["list"]["code"], "BR-A");
    assert_eq!(checked["counts"]["ok"], 0);
    assert!(checked["counts"]["no_change"].as_u64().unwrap() >= 2);
    let code = checked["rows"][0]["product_code"]
        .as_str()
        .unwrap()
        .to_string();

    // The same file as Excel reads too.
    let path = format!("/api/v1/price-lists/export?branch_id={}", s.w.br_a.id);
    let (_, _, xlsx) = download(&s, &s.finance, &path).await;
    let (status, checked) = check_import(&s, &s.finance, "br-a.xlsx", &xlsx).await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    assert_eq!(checked["sheet"], "Prices");
    assert_eq!(checked["counts"]["errors"], 0);

    // An edited file: one row per kind of result.
    let file = format!(
        "Code,branch_code,price_level,new_price,product_name\n\
         {code},BR-A,WHOLESALE_BOX,300,ok\n\
         {code},BR-A,RETAIL_STRIP,27,under the 27.83 minimum\n\
         {code},BR-A,WHOLESALE_STRIP,\"3,40\",decimal comma\n\
         SKU-999999,BR-A,WHOLESALE_BOX,100,unknown code\n\
         {code},ORG,RETAIL_BOX,500,another list\n\
         {code},BR-A,RETAIL_CARTON,10,not sold per carton\n\
         {code},BR-A,WHOLESALE_BOX,301,twice\n\
         {code},BR-A,RETAIL_BOX,,blank\n"
    );
    let (status, checked) = check_import(&s, &s.finance, "edited.csv", file.as_bytes()).await;
    assert_eq!(status, StatusCode::OK, "{checked}");
    let col = checked["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["file_column"] == "Code")
        .unwrap();
    assert_eq!(col["field"], "product_code", "matched by an alias");
    let results: Vec<&str> = checked["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["result"].as_str().unwrap())
        .collect();
    assert_eq!(
        results,
        [
            "ok",
            "ok",
            "error",
            "error",
            "error",
            "error",
            "error",
            "no_change"
        ]
    );
    let rows = &checked["rows"];
    assert_eq!(rows[0]["row"], 2);
    assert_eq!(rows[0]["current_price"], "320.00");
    assert_eq!(rows[0]["current_source"], "organization");
    assert_eq!(rows[1]["figures"]["minimum_price"], "27.83");
    assert!(rows[1]["notes"][0].as_str().unwrap().contains("override"));
    assert!(rows[2]["notes"][0].as_str().unwrap().contains("use a dot"));
    assert!(
        rows[3]["notes"][0]
            .as_str()
            .unwrap()
            .contains("unknown product code")
    );
    assert!(
        rows[4]["notes"][0]
            .as_str()
            .unwrap()
            .contains("another list")
    );
    assert!(
        rows[5]["notes"][0]
            .as_str()
            .unwrap()
            .contains("not sold per carton")
    );
    assert!(rows[6]["notes"][0].as_str().unwrap().contains("twice"));
    assert_eq!(checked["counts"]["below_minimum"], 1);

    // A quoter cannot import; a file without the columns names what is missing.
    let (status, _) = check_import(&s, &s.agent, "edited.csv", file.as_bytes()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = check_import(&s, &s.finance, "x.csv", b"a,b\n1,2\n").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(fields(&body).contains(&"columns.product_code".to_string()));

    // The Ok rows become one draft request on BR-A's list.
    let lines: Vec<Value> = rows
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["result"] == "ok")
        .map(|r| {
            json!({"sku_id": r["sku_id"], "level": r["level"], "unit_code": r["unit_code"],
                   "price": r["new_price"]})
        })
        .collect();
    let (status, draft) = s
        .post(
            &s.finance,
            "/api/v1/price-changes/import",
            json!({"branch_id": s.w.br_a.id, "effective_from": today,
                   "reason": "Imported from edited.csv", "lines": lines}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{draft}");
    assert_eq!(draft["status"], "draft");
    assert_eq!(draft["sku_id"], Value::Null);
    assert_eq!(draft["product_count"], 1);
    assert_eq!(draft["branch"]["code"], "BR-A");
    assert_eq!(draft["lines"].as_array().unwrap().len(), 2);
    assert_eq!(
        draft["lines"][0]["product_label"],
        draft["lines"][1]["product_label"]
    );
    assert_eq!(draft["needs_override"], true);

    // Nothing is live until it is approved; then BR-A sells at 300.
    let (status, c) = s
        .step(&s.finance, &draft, "submit", json!({"expected_version": 1}))
        .await;
    assert_eq!(status, StatusCode::OK, "{c}");
    let (status, c) = s
        .step(
            &s.director,
            &c,
            "approve",
            json!({"expected_version": 2, "override_below_minimum": true,
                   "comment": "Strip price matches walk-in trade"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{c}");
    assert_eq!(c["lines"][0]["approved_average_cost"], "2.480000");
    let at_a = s
        .ok(
            &s.finance,
            &format!("/api/v1/skus/{}/prices?branch_id={}", s.sku, s.w.br_a.id),
        )
        .await;
    let box_price = at_a["in_force"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["level"] == "wholesale" && p["unit_code"] == "box")
        .unwrap();
    assert_eq!(
        (&box_price["price"], &box_price["source"]),
        (&json!("300.00"), &json!("branch"))
    );
}
