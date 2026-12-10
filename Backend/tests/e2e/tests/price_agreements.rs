//! Customer price agreements over HTTP (plan `sales-customers` phase 3; BD-47, BD-52): an
//! agreement is drafted by finance, approved by a second person, and then is what the
//! customer pays at its site.
//!
//! The product, customer, prices and costs are made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const AGREEMENTS: &str = "/api/v1/price-agreements";
const CHANGES: &str = "/api/v1/price-changes";
const PROPOSALS: &str = "/api/v1/settings/pricing/proposals";

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

struct Desk {
    w: World,
    /// Counted in tablets, sold by the box of 100 and the strip of 10.
    sku: Uuid,
    customer: String,
    /// finance_officer: drafts prices and agreements, reads costs.
    finance: TestUser,
    /// director: approves.
    director: TestUser,
    /// telesales_agent at BR-A: quotes prices, reads customers, no cost.
    agent: TestUser,
    /// receiving_clerk at MAIN: no prices.
    clerk: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let cat = Catalogue::new(&w).await;
        let mf = cat
            .approved("manufacturers", json!({"name": "Synthagree Maker Ltd"}))
            .await;
        let product = cat
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthagree"}),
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
        let head = w
            .user("head@example.test", &["branch_manager"], &[w.br_a.id])
            .await;
        let (s, customer) = Call::post("/api/v1/customers")
            .token(&head.token)
            .idempotency("customer-example")
            .json(json!({
                "name": "Example Pharmacy", "customer_type": "pharmacy",
                "home_branch_id": w.br_a.id, "price_level": "wholesale",
                "payment_terms": "days30",
            }))
            .send(&w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{customer}");
        Self {
            sku: id(&sku).parse().expect("uuid"),
            customer: id(&customer).to_owned(),
            finance: w
                .user("fin@example.test", &["finance_officer"], &[w.main.id])
                .await,
            director: w
                .user(
                    "dir@example.test",
                    &["director"],
                    &[w.main.id, w.br_a.id, w.br_b.id],
                )
                .await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &[w.main.id])
                .await,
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

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn ok(&self, user: &TestUser, path: &str) -> Value {
        let (status, body) = self.get(user, path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body
    }

    /// The BD-04 values and a cost of 2.48 per tablet (248.00 a box): the branch minimum of a
    /// box is 248 × 1.02 × 1.10 = 278.26.
    async fn prepare(&self) {
        let (status, p) = self
            .post(
                &self.finance,
                PROPOSALS,
                "settings",
                json!({"value": {"markup_basis": "markup", "min_markup_main_to_branch": "2",
                                 "min_markup_branch_selling": "10", "margin_flag_below": "15",
                                 "rounding": "half_up_whole_shilling"},
                       "comment": "BD-04"}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{p}");
        for (who, step) in [(&self.finance, "submit"), (&self.director, "approve")] {
            let (status, body) = self
                .post(
                    who,
                    &format!("{PROPOSALS}/{}/{step}", id(&p)),
                    &format!("settings-{step}"),
                    json!({}),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{body}");
        }
        sqlx::query(
            "INSERT INTO sku_costs (organization_id, sku_id, average_cost, version)
             VALUES ($1, $2, 2.48, 1)",
        )
        .bind(self.w.org.id.as_uuid())
        .bind(self.sku)
        .execute(&self.w.pool)
        .await
        .expect("cost");
    }

    async fn today(&self) -> String {
        sqlx::query_scalar(
            "SELECT max((now() AT TIME ZONE timezone)::date)::text FROM branches
             WHERE organization_id = $1 AND active",
        )
        .bind(self.w.org.id.as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("date")
    }

    async fn day(&self, offset: i32) -> String {
        sqlx::query_scalar("SELECT ($1::date + $2)::text")
            .bind(self.today().await)
            .bind(offset)
            .fetch_one(&self.w.pool)
            .await
            .expect("date")
    }

    async fn step(&self, user: &TestUser, change: &Value, step: &str) -> (StatusCode, Value) {
        let version = change["version"].as_i64().expect("version");
        self.post(
            user,
            &format!("{CHANGES}/{}/{step}", id(change)),
            &format!("{}-{step}", id(change)),
            json!({"expected_version": version}),
        )
        .await
    }

    fn customer_prices(&self) -> String {
        format!(
            "/api/v1/customers/{}/prices?sku_id={}&branch_id={}",
            self.customer, self.sku, self.w.br_a.id
        )
    }

    async fn pays(&self, user: &TestUser, unit: &str) -> Value {
        let body = self.ok(user, &self.customer_prices()).await;
        body["units"]
            .as_array()
            .expect("units")
            .iter()
            .find(|u| u["unit_code"] == unit)
            .cloned()
            .expect("unit")
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_approved_agreement_is_what_the_customer_pays(pool: PgPool) {
    let d = Desk::new(pool).await;
    d.prepare().await;
    let today = d.today().await;

    // The organization list: 320.00 a box.
    let (s, org) = d
        .post(
            &d.finance,
            CHANGES,
            "org",
            json!({"sku_id": d.sku, "effective_from": today, "reason": "List price",
                   "lines": [{"level": "wholesale", "unit_code": "box", "price": "320"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{org}");
    let (s, org) = d.step(&d.finance, &org, "submit").await;
    assert_eq!(s, StatusCode::OK, "{org}");
    let (s, org) = d.step(&d.director, &org, "approve").await;
    assert_eq!(s, StatusCode::OK, "{org}");

    let box_price = d.pays(&d.agent, "box").await;
    assert_eq!(box_price["price"], "320.00");
    assert_eq!(box_price["source"], "organization");
    assert_eq!(box_price["source_label"], "Organization list");
    assert_eq!(d.pays(&d.agent, "strip").await["price"], Value::Null);

    // Finance drafts an agreement at Branch A: 300.00 a box for 90 days.
    let body = json!({"customer_id": d.customer, "branch_id": d.w.br_a.id,
                      "valid_from": today, "valid_to": d.day(90).await,
                      "reason": "Quarterly volume",
                      "lines": [{"sku_id": d.sku, "unit_code": "box", "price": "300"}]});
    let (s, _) = d.post(&d.agent, AGREEMENTS, "agent", body.clone()).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, change) = d.post(&d.finance, AGREEMENTS, "ag-1", body.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{change}");
    assert_eq!(change["agreement"]["number"], "AG-0001");
    assert_eq!(change["agreement"]["customer_name"], "Example Pharmacy");
    assert_eq!(change["branch"]["code"], "BR-A");
    assert_eq!(change["seller"], "branch");
    assert_eq!(change["status"], "draft");
    assert_eq!(change["lines"][0]["new"]["minimum_price"], "278.26");
    assert_eq!(change["lines"][0]["new"]["below_minimum"], false);
    // The same key replays it; a second agreement over the period is refused.
    let (s, again) = d.post(&d.finance, AGREEMENTS, "ag-1", body.clone()).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(again["id"], change["id"]);
    let (s, overlap) = d.post(&d.finance, AGREEMENTS, "ag-2", body).await;
    assert_eq!(s, StatusCode::CONFLICT, "{overlap}");
    assert_eq!(overlap["code"], "AGREEMENT_OVERLAPS");

    let agreement = change["agreement"]["id"].as_str().expect("id").to_owned();
    let list = d.ok(&d.finance, AGREEMENTS).await;
    assert_eq!(list["items"][0]["status"], "draft");
    assert_eq!(list["items"][0]["line_count"], 1);

    // Not in force until a second person approves it.
    assert_eq!(d.pays(&d.agent, "box").await["source"], "organization");
    let (s, change) = d.step(&d.finance, &change, "submit").await;
    assert_eq!(s, StatusCode::OK, "{change}");
    let (s, refused) = d.step(&d.finance, &change, "approve").await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{refused}");
    let (s, change) = d.step(&d.director, &change, "approve").await;
    assert_eq!(s, StatusCode::OK, "{change}");

    let box_price = d.pays(&d.agent, "box").await;
    assert_eq!(box_price["price"], "300.00");
    assert_eq!(box_price["source"], "agreement");
    assert_eq!(box_price["source_label"], "AG-0001");
    assert_eq!(box_price["agreement_id"], agreement.as_str());
    assert_eq!(box_price["price_change_number"], change["number"]);
    // After the period, the organization list again.
    let later = d
        .ok(
            &d.agent,
            &format!("{}&date={}", d.customer_prices(), d.day(91).await),
        )
        .await;
    let later_box = later["units"]
        .as_array()
        .expect("units")
        .iter()
        .find(|u| u["unit_code"] == "box")
        .expect("box");
    assert_eq!(later_box["source"], "organization");

    // The list and the detail: a quoter sees prices, never the minimum or margin.
    let list = d
        .ok(
            &d.agent,
            &format!("{AGREEMENTS}?status=active&customer_id={}", d.customer),
        )
        .await;
    assert_eq!(list["items"].as_array().expect("items").len(), 1);
    assert_eq!(list["items"][0]["number"], "AG-0001");
    assert_eq!(list["items"][0]["open_amendment"], false);
    let quoted = d.ok(&d.agent, &format!("{AGREEMENTS}/{agreement}")).await;
    assert_eq!(quoted["lines"][0]["agreed_price"], "300.00");
    assert_eq!(quoted["lines"][0]["list_price"], "320.00");
    assert_eq!(quoted["lines"][0]["figures"], Value::Null);
    let full = d.ok(&d.finance, &format!("{AGREEMENTS}/{agreement}")).await;
    assert_eq!(full["lines"][0]["figures"]["minimum_price"], "278.26");
    assert_eq!(full["changes"].as_array().expect("changes").len(), 1);
    let (s, _) = d.get(&d.clerk, AGREEMENTS).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // My Tasks: the request names its agreement and customer in the list too.
    let changes = d
        .ok(&d.finance, &format!("{CHANGES}?agreement_id={agreement}"))
        .await;
    assert_eq!(changes["items"].as_array().expect("items").len(), 1);
    assert_eq!(changes["items"][0]["agreement"]["number"], "AG-0001");
    assert_eq!(changes["items"][0]["branch"]["code"], "BR-A");

    // An amendment under the minimum needs the approver's override.
    let (s, amendment) = d
        .post(
            &d.finance,
            &format!("{AGREEMENTS}/{agreement}/changes"),
            "amend-1",
            json!({"effective_from": d.day(1).await, "reason": "Competitor price",
                   "lines": [{"sku_id": d.sku, "unit_code": "strip", "price": "25"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{amendment}");
    assert_eq!(amendment["needs_override"], true);
    let (s, amendment) = d.step(&d.finance, &amendment, "submit").await;
    assert_eq!(s, StatusCode::OK, "{amendment}");
    let (s, refused) = d.step(&d.director, &amendment, "approve").await;
    assert_eq!(s, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["code"], "BELOW_MINIMUM_MARKUP");
    let list = d.ok(&d.finance, AGREEMENTS).await;
    assert_eq!(list["items"][0]["open_amendment"], true);
}
