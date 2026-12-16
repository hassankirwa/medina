//! Stock counts over HTTP (plan `stock-take`, ADR 0018): blind counting with the balance
//! snapshotted on each save, found stock, submit, recount, four-eyes approval that posts the
//! variances (≤500-line `count` postings) and a Stock journal entry at average cost, the
//! freeze, one open count per location + SKU, reserved stock, My Tasks and month end.
//!
//! The product, stock and costs are made up.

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

const COUNTS: &str = "/api/v1/stock-counts";

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or_default()
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn version(v: &Value) -> i64 {
    v["version"].as_i64().expect("version")
}

struct Shop {
    w: World,
    /// Counted in tablets, moved by the box of 100.
    sku: Uuid,
    /// MAIN.SC-1 and MAIN.SC-2, store locations of MAIN.
    shelf: Uuid,
    shelf2: Uuid,
    /// warehouse_operator at MAIN: counts (inventory.count.post).
    counter: TestUser,
    /// warehouse_operator at MAIN: a second counter.
    counter2: TestUser,
    /// branch_manager at MAIN: counts and reviews, adjusts.
    manager: TestUser,
    /// director everywhere: reviews (inventory.count.approve), reads cost and finance.
    director: TestUser,
    /// branch_operator at BR-B: no access to MAIN's counts.
    outsider: TestUser,
    /// receiving_clerk at MAIN: posts receipts.
    clerk: TestUser,
}

impl Shop {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let cat = Catalogue::new(&w).await;
        let mf = cat
            .approved("manufacturers", json!({"name": "Syncount Maker Ltd"}))
            .await;
        let product = cat
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Syncount"}),
            )
            .await;
        let sku = cat
            .approved(
                "skus",
                json!({"product_id": product["id"], "base_unit": "tablet", "presentation": "box"}),
            )
            .await;
        cat.approved(
            "uoms",
            json!({"sku_id": sku["id"], "unit_code": "box", "numerator": 100,
                   "can_sell": true, "can_purchase": true}),
        )
        .await;
        let shelf = location(&w, w.main.id, "MAIN.SC-1").await;
        let shelf2 = location(&w, w.main.id, "MAIN.SC-2").await;
        let all = [w.main.id, w.br_a.id, w.br_b.id];
        Self {
            sku: id(&sku).parse().expect("uuid"),
            shelf,
            shelf2,
            counter: w
                .user("wh@example.test", &["warehouse_operator"], &[w.main.id])
                .await,
            counter2: w
                .user("wh2@example.test", &["warehouse_operator"], &[w.main.id])
                .await,
            manager: w
                .user("mgr@example.test", &["branch_manager"], &[w.main.id])
                .await,
            director: w.user("dir@example.test", &["director"], &all).await,
            outsider: w
                .user("opb@example.test", &["branch_operator"], &[w.br_b.id])
                .await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &[w.main.id])
                .await,
            w,
        }
    }

    async fn send(&self, call: Call<'_>, user: &TestUser, body: Value) -> (StatusCode, Value) {
        call.token(&user.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn post(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(Call::post(path), user, body).await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn count(&self, user: &TestUser, count: &str) -> Value {
        let (status, body) = self.get(user, &format!("{COUNTS}/{count}")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn start(&self, user: &TestUser, body: Value) -> Value {
        let (status, c) = self.post(user, COUNTS, body).await;
        assert_eq!(status, StatusCode::CREATED, "{c}");
        c
    }

    /// Saves `quantity` of `unit` on a line, at the line's version.
    async fn save(
        &self,
        user: &TestUser,
        count: &str,
        line: &Value,
        quantity: i64,
        unit: &str,
    ) -> (StatusCode, Value) {
        self.send(
            Call::put(format!("{COUNTS}/{count}/lines/{}", id(line))),
            user,
            json!({"quantity": quantity, "unit": unit, "expected_version": version(line)}),
        )
        .await
    }

    async fn step(
        &self,
        user: &TestUser,
        count: &Value,
        step: &str,
        extra: Value,
    ) -> (StatusCode, Value) {
        let mut body = json!({"expected_version": version(count)});
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
            b.extend(e.clone());
        }
        self.post(user, &format!("{COUNTS}/{}/{step}", id(count)), body)
            .await
    }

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

    /// Receives `lines` of (location, lot, boxes) at MAIN, as a goods receipt posts them.
    async fn receive(
        &self,
        lines: &[(Uuid, String, i64)],
    ) -> Result<(), medina_application::AppError> {
        let clerk = authenticate(
            &verifier(),
            &self.w.directory,
            &self.clerk.token,
            Some(self.w.org.id),
        )
        .await
        .expect("clerk");
        let posting = NewPosting {
            site: self.w.main.id,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            lines: lines
                .iter()
                .map(|(location, lot, boxes)| PostingLine {
                    location_id: LocationId::from_uuid(*location),
                    sku_id: SkuId::from_uuid(self.sku),
                    batch: BatchRef::Lot {
                        lot_number: LotNumber::parse(lot).expect("lot"),
                        expiry: Expiry::parse("2030-06").expect("expiry"),
                        manufactured_on: None,
                    },
                    bucket: StockBucket::Available,
                    quantity: *boxes,
                    unit: UnitCode::parse("unit", "box").expect("unit"),
                })
                .collect(),
        };
        let meta = CommandMeta {
            organization_id: self.w.org.id,
            actor: Actor::User {
                user_id: clerk.user_id,
                session_id: None,
            },
            request_id: None,
            idempotency: None,
        };
        post_stock(&self.w.directory, &clerk, &meta, &posting)
            .await
            .map(|_| ())
    }

    async fn tablets(&self, location: Uuid, lot: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(b.quantity), 0)::bigint FROM stock_balances b
             JOIN batches t ON t.id = b.batch_id
             WHERE b.location_id = $1 AND b.sku_id = $2 AND t.lot_number = $3",
        )
        .bind(location)
        .bind(self.sku)
        .bind(lot)
        .fetch_one(&self.w.pool)
        .await
        .expect("balance")
    }

    /// An adjustment of `tablets` on lot `lot` at `location`, by the manager.
    async fn adjust(&self, location: Uuid, lot: &str, tablets: i64) -> (StatusCode, Value) {
        let batch: Uuid =
            sqlx::query_scalar("SELECT id FROM batches WHERE sku_id = $1 AND lot_number = $2")
                .bind(self.sku)
                .bind(lot)
                .fetch_one(&self.w.pool)
                .await
                .expect("batch");
        self.post(
            &self.manager,
            &format!("/api/v1/branches/{}/stock/adjustments", self.w.main.id),
            json!({"reason": "Shelf check", "lines": [{
                "location_id": location, "sku_id": self.sku, "batch_id": batch,
                "bucket": "available", "quantity": tablets, "unit": "tablet"}]}),
        )
        .await
    }
}

async fn location(w: &World, site: medina_domain::shared::ids::BranchId, code: &str) -> Uuid {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
         VALUES ($1, $2, $3, $4, $4, 'store')",
    )
    .bind(id)
    .bind(w.org.id.as_uuid())
    .bind(site.as_uuid())
    .bind(code)
    .execute(&w.pool)
    .await
    .expect("location");
    id
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_count_is_counted_blind_recounted_approved_and_posted(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.set_cost("2.48").await;
    s.receive(&[(s.shelf, "SYN-C-1".into(), 3)])
        .await
        .expect("stock");

    // The counter starts a count of one shelf: one sheet line, frozen by default.
    let c = s
        .start(
            &s.counter,
            json!({"site_id": s.w.main.id, "location_ids": [s.shelf]}),
        )
        .await;
    assert_eq!(c["status"], "counting");
    assert!(c["reference"].as_str().unwrap().starts_with("SC-"), "{c}");
    assert!(c["reference"].as_str().unwrap().ends_with("-000001"), "{c}");
    assert_eq!(c["frozen"], true);
    assert_eq!(c["blind"], true);
    assert_eq!(c["line_count"], 1);
    let count_id = id(&c).to_owned();
    let line = c["lines"][0].clone();
    assert!(line["expected_base"].is_null(), "blind: {line}");
    assert!(line["current_base"].is_null(), "blind: {line}");

    // Outsiders do not see it at all.
    let (status, _) = s.get(&s.outsider, &format!("{COUNTS}/{count_id}")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Submitting with a line uncounted is refused.
    let (status, body) = s.step(&s.counter, &c, "submit", json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "COUNT_INCOMPLETE");

    // 290 tablets on the shelf; and a box of a lot nobody recorded.
    let (status, saved) = s.save(&s.counter, &count_id, &line, 290, "tablet").await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["counted_base"], 290);
    assert!(saved["expected_base"].is_null(), "blind: {saved}");
    let (status, found) = s
        .post(
            &s.counter2,
            &format!("{COUNTS}/{count_id}/lines"),
            json!({"location_id": s.shelf, "sku_id": s.sku, "lot_number": "NEW-1",
                   "expiry": "2031-01", "quantity": 1, "unit": "box"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{found}");
    assert_eq!(found["counted_base"], 100);
    assert_eq!(found["on_sheet"], false);
    assert!(found["batch_id"].is_null());
    // The same found stock again: count it on its line.
    let (status, again) = s
        .post(
            &s.counter,
            &format!("{COUNTS}/{count_id}/lines"),
            json!({"location_id": s.shelf, "sku_id": s.sku, "lot_number": "new-1",
                   "expiry": "2031-01", "quantity": 1, "unit": "box"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");
    assert_eq!(code(&again), "COUNT_LINE_EXISTS");

    let c = s.count(&s.counter, &count_id).await;
    let (status, c) = s.step(&s.counter, &c, "submit", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{c}");
    assert_eq!(c["status"], "submitted");

    // The reviewer sees expected quantities, variances and value at cost.
    let review = s.count(&s.director, &count_id).await;
    assert_eq!(review["blind"], false);
    let lines = review["lines"].as_array().unwrap();
    assert_eq!(lines[0]["expected_base"], 300);
    assert_eq!(lines[0]["variance"], -10);
    assert_eq!(lines[0]["value"], "-24.80");
    assert_eq!(lines[0]["moved_since_counted"], false);
    assert_eq!(lines[0]["reserved_shortfall"], 0);
    assert_eq!(lines[1]["variance"], 100);

    // A counter never reviews: the manager counted nothing yet, but a counter cannot.
    let (status, body) = s
        .step(&s.counter, &review, "approve", json!({"reason": "x"}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // Recount the first line: blind again, its first count kept as history.
    let (status, c) = s
        .step(
            &s.director,
            &review,
            "recount",
            json!({"line_ids": [lines[0]["id"]]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{c}");
    assert_eq!(c["status"], "counting");
    let line = c["lines"][0].clone();
    assert!(line["counted_base"].is_null());
    assert_eq!(line["round"], 2);
    assert_eq!(line["history"].as_array().unwrap().len(), 1);
    // The manager recounts it (and so may not approve).
    let (status, saved) = s.save(&s.manager, &count_id, &line, 295, "tablet").await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert!(saved["previous_counter_id"].is_string());
    let c = s.count(&s.manager, &count_id).await;
    let (status, c) = s.step(&s.manager, &c, "submit", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{c}");
    let (status, body) = s
        .step(&s.manager, &c, "approve", json!({"reason": "Breakage"}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(code(&body), "SELF_APPROVAL");

    // Every variance needs a reason.
    let (status, body) = s.step(&s.director, &c, "approve", json!({})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // My Tasks: the director has it waiting; the manager sees it as their own.
    let (status, tasks) = s.get(&s.director, "/api/v1/my-tasks").await;
    assert_eq!(status, StatusCode::OK, "{tasks}");
    let task = tasks["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["type"] == "stock_count")
        .expect("stock count task")
        .clone();
    assert_eq!(task["document_id"], count_id.as_str());
    assert_eq!(task["self_created"], false);
    let (_, tasks) = s.get(&s.manager, "/api/v1/my-tasks").await;
    let mine = tasks["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["type"] == "stock_count")
        .expect("listed");
    assert_eq!(mine["self_created"], true);

    let lines = c["lines"].as_array().unwrap();
    let (status, posted) = s
        .step(
            &s.director,
            &c,
            "approve",
            json!({"reason": "Breakage",
                   "lines": [{"line_id": lines[1]["id"], "reason": "Box behind the shelf"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert_eq!(posted["status"], "posted");
    assert_eq!(posted["frozen"], false);
    assert_eq!(posted["posting_ids"].as_array().unwrap().len(), 1);
    assert_eq!(posted["lines"][0]["reason"], "Breakage");
    assert_eq!(posted["lines"][1]["reason"], "Box behind the shelf");
    assert!(
        posted["lines"][1]["batch_id"].is_string(),
        "the lot is recorded"
    );
    assert_eq!(s.tablets(s.shelf, "SYN-C-1").await, 295);
    assert_eq!(s.tablets(s.shelf, "NEW-1").await, 100);

    // The posting is a `count`, linked to the count, and is never reversed.
    let posting = posted["posting_ids"][0].as_str().unwrap().to_owned();
    let (status, p) = s
        .get(&s.director, &format!("/api/v1/stock/postings/{posting}"))
        .await;
    assert_eq!(status, StatusCode::OK, "{p}");
    assert_eq!(p["kind"], "count");
    assert_eq!(p["document"]["reference"], posted["reference"]);
    let (status, feed) = s
        .get(
            &s.director,
            &format!("/api/v1/branches/{}/stock/postings?kind=count", s.w.main.id),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    assert_eq!(feed["items"][0]["document"]["id"], count_id.as_str());
    let (status, body) = s
        .post(
            &s.manager,
            &format!("/api/v1/stock/postings/{posting}/reverse"),
            json!({"reason": "Wrong count"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");

    // The Stock journal entry: losses 5 × 2.48, gains 100 × 2.48, balanced.
    let entry: Uuid = posted["finance_entry_id"]
        .as_str()
        .expect("entry")
        .parse()
        .unwrap();
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT a.code, l.debit::text, l.credit::text FROM finance_lines l
         JOIN finance_accounts a ON a.id = l.account_id
         WHERE l.entry_id = $1 ORDER BY l.line_no",
    )
    .bind(entry)
    .fetch_all(&s.w.pool)
    .await
    .expect("lines");
    let as_numbers: Vec<(String, f64, f64)> = rows
        .iter()
        .map(|(a, d, c)| (a.clone(), d.parse().unwrap(), c.parse().unwrap()))
        .collect();
    assert_eq!(
        as_numbers,
        vec![
            ("5150".into(), 12.40, 0.0),
            ("1200".into(), 0.0, 12.40),
            ("1200".into(), 248.0, 0.0),
            ("5150".into(), 0.0, 248.0),
        ]
    );

    // Month end lists it, and the A2 summary carries the Stock journal.
    let month = time::OffsetDateTime::now_utc()
        .to_offset(time::macros::offset!(+3))
        .date();
    let month = format!("{}-{:02}", month.year(), u8::from(month.month()));
    let (status, period) = s
        .get(&s.director, &format!("/api/v1/finance/periods/{month}"))
        .await;
    assert_eq!(status, StatusCode::OK, "{period}");
    let item = period["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["key"] == "stock_counts")
        .expect("stock counts item")
        .clone();
    assert!(
        item["detail"]
            .as_str()
            .unwrap()
            .contains("1 count approved"),
        "{item}"
    );
    let (status, summary) = s
        .get(
            &s.director,
            &format!("/api/v1/finance/periods/{month}/summary"),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{summary}");
    assert!(
        summary["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["journal_code"] == "STK" && l["account_code"] == "5150"),
        "{summary}"
    );

    // The director's decision is in their Done view.
    let (_, done) = s.get(&s.director, "/api/v1/my-tasks?view=done").await;
    assert!(
        done["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["type"] == "stock_count" && t["decision"] == "approved"),
        "{done}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn one_open_count_per_location_and_sku(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.receive(&[(s.shelf, "SYN-C-1".into(), 1)])
        .await
        .expect("stock");
    let first = s
        .start(
            &s.counter,
            json!({"site_id": s.w.main.id, "location_ids": [s.shelf], "sku_ids": [s.sku]}),
        )
        .await;
    assert_eq!(first["all_skus"], false);
    // The same shelf for every SKU overlaps; the other shelf does not.
    let (status, body) = s
        .post(
            &s.counter,
            COUNTS,
            json!({"site_id": s.w.main.id, "location_ids": [s.shelf]}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "COUNT_SCOPE_OPEN");
    let second = s
        .start(
            &s.counter,
            json!({"site_id": s.w.main.id, "location_ids": [s.shelf2]}),
        )
        .await;
    assert!(second["reference"].as_str().unwrap().ends_with("-000002"));
    assert_eq!(second["line_count"], 0);

    // The whole site overlaps both; once both are cancelled it starts.
    let (status, _) = s
        .post(&s.counter, COUNTS, json!({"site_id": s.w.main.id}))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    // Cancelling needs the reviewer's permission and a reason.
    let (status, _) = s
        .step(
            &s.counter,
            &first,
            "cancel",
            json!({"reason": "Wrong shelf"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = s
        .step(&s.manager, &first, "cancel", json!({"reason": " "}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    for c in [&first, &second] {
        let (status, body) = s
            .step(&s.manager, c, "cancel", json!({"reason": "Start over"}))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "cancelled");
    }
    let whole = s.start(&s.manager, json!({"site_id": s.w.main.id})).await;
    assert_eq!(whole["all_locations"], true);
    // Transit and dispatch staging are never in scope.
    let kinds: Vec<String> = sqlx::query_scalar(
        "SELECT l.location_type::text FROM stock_count_locations s
         JOIN locations l ON l.id = s.location_id WHERE s.count_id = $1",
    )
    .bind(id(&whole).parse::<Uuid>().unwrap())
    .fetch_all(&s.w.pool)
    .await
    .expect("scope");
    assert!(
        kinds.iter().all(|k| k != "transit" && k != "dispatch"),
        "{kinds:?}"
    );
    let transit = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
         VALUES ($1, $2, $3, 'MAIN.TRANSIT-SC', 'In transit', 'transit')",
    )
    .bind(transit)
    .bind(s.w.org.id.as_uuid())
    .bind(s.w.main.id.as_uuid())
    .execute(&s.w.pool)
    .await
    .expect("transit");
    let (status, body) = s
        .post(
            &s.counter,
            COUNTS,
            json!({"site_id": s.w.br_a.id, "location_ids": [transit]}),
        )
        .await;
    assert!(
        status == StatusCode::FORBIDDEN || status == StatusCode::UNPROCESSABLE_ENTITY,
        "{status} {body}"
    );
    let (status, body) = s
        .post(
            &s.manager,
            COUNTS,
            json!({"site_id": s.w.main.id, "location_ids": [transit]}),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "transit is never counted: {body}"
    );
    assert_eq!(body["details"]["fields"][0]["field"], "location_ids[0]");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_frozen_scope_refuses_other_postings_until_lifted(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.receive(&[
        (s.shelf, "SYN-C-1".into(), 2),
        (s.shelf2, "SYN-C-1".into(), 1),
    ])
    .await
    .expect("stock");
    let c = s
        .start(
            &s.counter,
            json!({"site_id": s.w.main.id, "location_ids": [s.shelf]}),
        )
        .await;
    // An adjustment, and a receipt, on the frozen shelf are refused; the other shelf is free.
    let (status, body) = s.adjust(s.shelf, "SYN-C-1", -1).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "STOCK_FROZEN");
    assert!(body["message"].as_str().unwrap().contains("SC-"), "{body}");
    let refused = s.receive(&[(s.shelf, "SYN-C-1".into(), 1)]).await;
    assert!(
        matches!(&refused, Err(medina_application::AppError::Precondition { code, .. }) if *code == "STOCK_FROZEN"),
        "{refused:?}"
    );
    let (status, body) = s.adjust(s.shelf2, "SYN-C-1", -1).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // The database holds the rule too.
    let raw = sqlx::query("SELECT stock_count_frozen($1, $2, $3)")
        .bind(s.w.org.id.as_uuid())
        .bind(s.shelf)
        .bind(s.sku)
        .fetch_one(&s.w.pool)
        .await
        .expect("frozen");
    let held: Option<String> = sqlx::Row::try_get(&raw, 0).unwrap();
    assert_eq!(held.as_deref(), c["reference"].as_str());

    // Lifting needs a reviewer and a reason; then postings go through.
    let (status, _) = s
        .step(
            &s.counter,
            &c,
            "lift-freeze",
            json!({"reason": "Urgent order"}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, lifted) = s
        .step(
            &s.manager,
            &c,
            "lift-freeze",
            json!({"reason": "Urgent order"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{lifted}");
    assert_eq!(lifted["frozen"], false);
    assert_eq!(lifted["freeze_lift_reason"], "Urgent order");
    let (status, body) = s.adjust(s.shelf, "SYN-C-1", -1).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, _) = s
        .step(
            &s.manager,
            &lifted,
            "lift-freeze",
            json!({"reason": "Again"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // A count without a freeze never blocks.
    let (status, body) = s
        .step(&s.manager, &lifted, "cancel", json!({"reason": "Redo"}))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let open = s
        .start(
            &s.counter,
            json!({"site_id": s.w.main.id, "location_ids": [s.shelf], "freeze": false}),
        )
        .await;
    assert_eq!(open["frozen"], false);
    let (status, body) = s.adjust(s.shelf, "SYN-C-1", -1).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // A stock moved after the count was saved shows as moved.
    let line = open["lines"][0].clone();
    let (status, _) = s.save(&s.counter, id(&open), &line, 1, "box").await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = s.adjust(s.shelf, "SYN-C-1", -1).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let review = s.count(&s.director, id(&open)).await;
    assert_eq!(review["lines"][0]["moved_since_counted"], true, "{review}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn approval_is_refused_when_a_loss_cuts_into_reserved_stock(pool: PgPool) {
    let s = Shop::new(pool).await;
    s.receive(&[(s.shelf, "SYN-C-1".into(), 1)])
        .await
        .expect("stock");
    // 80 of the 100 tablets are reserved for an order.
    let batch: Uuid = sqlx::query_scalar("SELECT id FROM batches WHERE lot_number = 'SYN-C-1'")
        .fetch_one(&s.w.pool)
        .await
        .expect("batch");
    let clerk = s.clerk.user_id(&s.w.app).await;
    sqlx::query(
        "INSERT INTO stock_reservations (id, organization_id, branch_id, location_id, sku_id,
             batch_id, base_quantity, source_kind, source_id, source_line, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, 80, 'sales_order', $7, 1, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(s.w.org.id.as_uuid())
    .bind(s.w.main.id.as_uuid())
    .bind(s.shelf)
    .bind(s.sku)
    .bind(batch)
    .bind(Uuid::now_v7())
    .bind(clerk.as_uuid())
    .execute(&s.w.pool)
    .await
    .expect("reservation");

    let c = s
        .start(
            &s.counter,
            json!({"site_id": s.w.main.id, "location_ids": [s.shelf]}),
        )
        .await;
    let (status, _) = s
        .save(&s.counter, id(&c), &c["lines"][0], 50, "tablet")
        .await;
    assert_eq!(status, StatusCode::OK);
    let c = s.count(&s.counter, id(&c)).await;
    let (status, c) = s.step(&s.counter, &c, "submit", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{c}");
    let review = s.count(&s.director, id(&c)).await;
    assert_eq!(review["lines"][0]["reserved"], 80);
    assert_eq!(review["lines"][0]["reserved_shortfall"], 30);
    let (status, body) = s
        .step(
            &s.director,
            &review,
            "approve",
            json!({"reason": "Missing"}),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "RESERVED_SHORTFALL");
    assert_eq!(s.tablets(s.shelf, "SYN-C-1").await, 100, "nothing posted");
}

#[sqlx::test(migrations = "../../migrations")]
async fn more_than_500_variances_post_in_two_postings(pool: PgPool) {
    let s = Shop::new(pool).await;
    let lots: Vec<(Uuid, String, i64)> = (1..=501)
        .map(|n| (s.shelf, format!("LOT-{n:04}"), 1))
        .collect();
    s.receive(&lots[..250]).await.expect("stock");
    s.receive(&lots[250..]).await.expect("stock");
    let c = s
        .start(
            &s.counter,
            json!({"site_id": s.w.main.id, "location_ids": [s.shelf], "freeze": false}),
        )
        .await;
    assert_eq!(c["line_count"], 501);
    for line in c["lines"].as_array().unwrap() {
        let (status, body) = s.save(&s.counter, id(&c), line, 0, "tablet").await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let c = s.count(&s.counter, id(&c)).await;
    assert_eq!(c["counted_count"], 501);
    let (status, c) = s.step(&s.counter, &c, "submit", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{c}");
    let (status, posted) = s
        .step(
            &s.director,
            &c,
            "approve",
            json!({"reason": "Expired stock destroyed"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert_eq!(posted["posting_ids"].as_array().unwrap().len(), 2);
    assert!(
        posted["finance_entry_id"].is_null(),
        "no cost known: no entry"
    );
    let left: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(quantity), 0)::bigint FROM stock_balances WHERE sku_id = $1",
    )
    .bind(s.sku)
    .fetch_one(&s.w.pool)
    .await
    .expect("left");
    assert_eq!(left, 0);
}
