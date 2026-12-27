//! Put-away and refill (warehouse plan Phase 5, ADR 0022), "done when": a controlled product
//! cannot be put in `PICK`; look-alikes are not suggested next to each other; a low bin
//! creates one refill task, not several; a released pallet reaches a lane without a bulk bin.
//! Also cold-chain to the cold zone, the earliest lot first on a refill, and the goods lift.
//!
//! Codes are the plan's demo bin codes; SSCCs use the GS1 example prefix 952. Products, lots
//! and suppliers are made up.

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta};
use medina_application::error::AppError;
use medina_application::identity::{Principal, authenticate};
use medina_application::inventory::post_stock;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{LocationId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// A demo SSCC (prefix 952) with a good check digit.
const SSCC: &str = "095212340000000013";

struct Hall<'a> {
    w: &'a World,
    /// branch_manager at MAIN: sets pick bin minimums.
    head: TestUser,
    /// warehouse_operator at MAIN: puts away and refills.
    operator: TestUser,
    clerk: Principal,
    cat: Catalogue<'a>,
}

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or_default()
}

fn range(zone: &str, zone_type: &str, hall: u8, bays: (u8, u8), levels: u8, single: bool) -> Value {
    json!({"zone": zone, "zone_type": zone_type, "hall": hall, "aisles": "A",
           "bay_from": bays.0, "bay_to": bays.1, "level_from": 1, "level_to": levels,
           "positions": "A", "single_sku": single})
}

impl<'a> Hall<'a> {
    async fn new(w: &'a World) -> Self {
        let main = [w.main.id];
        let cat = Catalogue::new(w).await;
        let head = w
            .user("head@example.test", &["branch_manager"], &main)
            .await;
        let operator = w
            .user("operator@example.test", &["warehouse_operator"], &main)
            .await;
        let clerk_user = w
            .user("clerk@example.test", &["receiving_clerk"], &main)
            .await;
        let clerk = authenticate(&verifier(), &w.directory, &clerk_user.token, Some(w.org.id))
            .await
            .expect("clerk");
        let h = Self {
            w,
            head,
            operator,
            clerk,
            cat,
        };
        let (s, body) = Call::post(format!(
            "/api/v1/branches/{}/bins/generate",
            h.w.main.id.as_uuid()
        ))
        .token(&h.head.token)
        .idempotency("bins")
        .json(json!({"ranges": [
            range("RELS", "staging", 1, (1, 1), 1, false),
            range("COLD", "cold", 1, (1, 2), 1, false),
            range("DISP", "dispatch", 1, (1, 2), 1, false),
            range("BULK", "bulk", 2, (1, 4), 2, false),
            range("LIFT", "transfer", 2, (1, 1), 1, false),
            range("PICK", "pick", 3, (1, 6), 1, true),
            range("CTRL", "controlled", 3, (1, 2), 1, false),
        ]}))
        .send(&h.w.app)
        .await;
        assert_eq!(s, StatusCode::OK, "{body}");
        h
    }

    /// A made-up product with its handling: controlled or not, a look-alike group, cold chain.
    async fn product(
        &self,
        name: &str,
        controlled: Option<bool>,
        lookalike: Option<&str>,
        cold: bool,
    ) -> Uuid {
        let (sku, _) = self.cat.boxed_sku(name).await;
        let by = self.head.user_id(&self.w.app).await;
        if controlled.is_some() || lookalike.is_some() {
            sqlx::query(
                "INSERT INTO product_handling (organization_id, product_id, is_controlled,
                     lookalike_group, version, updated_by)
                 SELECT organization_id, product_id, $2, $3, 1, $4 FROM skus WHERE id = $1",
            )
            .bind(sku)
            .bind(controlled)
            .bind(lookalike)
            .bind(by.as_uuid())
            .execute(&self.w.pool)
            .await
            .expect("handling");
        }
        if cold {
            sqlx::query(
                "INSERT INTO product_profiles (organization_id, product_id, cold_chain, version,
                     updated_by)
                 SELECT organization_id, product_id, true, 1, $2 FROM skus WHERE id = $1",
            )
            .bind(sku)
            .bind(by.as_uuid())
            .execute(&self.w.pool)
            .await
            .expect("cold chain");
        }
        // A strip is the pack and a box of 100 capsules the case.
        sqlx::query(
            "INSERT INTO sku_pack_levels (organization_id, sku_id, pack_unit_code, case_unit_code,
                 version, updated_by)
             SELECT organization_id, id, 'strip', 'box', 1, $2 FROM skus WHERE id = $1",
        )
        .bind(sku)
        .bind(by.as_uuid())
        .execute(&self.w.pool)
        .await
        .expect("pack levels");
        sku
    }

    async fn bin(&self, code: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM locations WHERE organization_id = $1 AND code = $2")
            .bind(self.w.org.id.as_uuid())
            .bind(code)
            .fetch_one(&self.w.pool)
            .await
            .expect("bin")
    }

    async fn batch(&self, sku: Uuid, lot: &str) -> Uuid {
        sqlx::query_scalar("SELECT id FROM batches WHERE sku_id = $1 AND lot_number = $2")
            .bind(sku)
            .bind(lot)
            .fetch_one(&self.w.pool)
            .await
            .expect("batch")
    }

    fn meta(&self, p: &Principal) -> CommandMeta {
        CommandMeta {
            organization_id: self.w.org.id,
            actor: Actor::User {
                user_id: p.user_id,
                session_id: None,
            },
            request_id: None,
            idempotency: None,
        }
    }

    /// Released stock received into `location`, as a posted receipt leaves it.
    async fn stock_in(&self, sku: Uuid, location: &str, lot: &str, expiry: &str, boxes: i64) {
        let posting = NewPosting {
            site: self.w.main.id,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            lines: vec![PostingLine {
                location_id: LocationId::from_uuid(self.bin(location).await),
                sku_id: SkuId::from_uuid(sku),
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
        post_stock(
            &self.w.directory,
            &self.clerk,
            &self.meta(&self.clerk),
            &posting,
        )
        .await
        .expect("stock in");
    }

    /// A bin move by the operator, through the ledger service (any route other than put-away).
    async fn move_stock(
        &self,
        sku: Uuid,
        batch: Uuid,
        from: &str,
        to: &str,
        capsules: i64,
    ) -> Result<(), AppError> {
        let p = authenticate(
            &verifier(),
            &self.w.directory,
            &self.operator.token,
            Some(self.w.org.id),
        )
        .await
        .expect("operator");
        let line = |location: Uuid, quantity| PostingLine {
            location_id: LocationId::from_uuid(location),
            sku_id: SkuId::from_uuid(sku),
            batch: BatchRef::Id(medina_domain::shared::ids::BatchId::from_uuid(batch)),
            bucket: StockBucket::Available,
            quantity,
            unit: UnitCode::parse("unit", "capsule").expect("unit"),
        };
        let posting = NewPosting {
            site: self.w.main.id,
            kind: PostingKind::BinMove,
            source: PostingSource {
                kind: "manual".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            lines: vec![
                line(self.bin(from).await, -capsules),
                line(self.bin(to).await, capsules),
            ],
        };
        post_stock(&self.w.directory, &p, &self.meta(&p), &posting)
            .await
            .map(|_| ())
    }

    fn path(&self, tail: &str) -> String {
        format!("/api/v1/branches/{}/{tail}", self.w.main.id.as_uuid())
    }

    async fn send(
        &self,
        user: &TestUser,
        method: &str,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let call = match method {
            "PUT" => Call::put(path),
            _ => Call::post(path),
        };
        call.token(&user.token)
            .idempotency(&Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn suggest(&self, body: Value) -> (StatusCode, Value) {
        self.send(
            &self.operator,
            "POST",
            &self.path("put-away/suggestions"),
            body,
        )
        .await
    }

    async fn put(&self, body: Value) -> (StatusCode, Value) {
        self.send(&self.operator, "POST", &self.path("put-away"), body)
            .await
    }

    /// Loose put-away body.
    async fn loose(&self, sku: Uuid, lot: &str, from: &str, capsules: i64) -> Value {
        json!({"from_location_id": self.bin(from).await, "sku_id": sku,
               "batch_id": self.batch(sku, lot).await, "quantity": capsules})
    }

    async fn open_tasks(&self) -> Vec<Value> {
        let (s, tasks) = self
            .get(&self.operator, &self.path("warehouse-tasks"))
            .await;
        assert_eq!(s, StatusCode::OK, "{tasks}");
        tasks.as_array().expect("tasks").clone()
    }
}

fn codes(suggestion: &Value) -> Vec<&str> {
    suggestion["bins"]
        .as_array()
        .expect("bins")
        .iter()
        .map(|b| b["code"].as_str().unwrap_or_default())
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_controlled_product_never_goes_in_a_pick_bin(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let h = Hall::new(&w).await;
    let controlled = h.product("Syncontrol", Some(true), None, false).await;
    let cold = h.product("Syncoolant", Some(false), None, true).await;
    let undecided = h.product("Synunsure", None, None, false).await;
    h.stock_in(controlled, "H1-RELS-A01-1A", "SYNCTRL-1", "2030-06", 2)
        .await;
    h.stock_in(cold, "H1-RELS-A01-1A", "SYNCOLD-1", "2030-06", 1)
        .await;
    h.stock_in(undecided, "H1-RELS-A01-1A", "SYNUNS-1", "2030-06", 1)
        .await;

    // Released stock waiting in the staging zone is listed.
    let (s, waiting) = h.get(&h.operator, &h.path("put-away")).await;
    assert_eq!(s, StatusCode::OK, "{waiting}");
    assert_eq!(waiting.as_array().expect("rows").len(), 3, "{waiting}");

    // Controlled goes to CTRL, cold to COLD, and an undecided product waits for the pharmacist.
    let (s, sug) = h
        .suggest(h.loose(controlled, "SYNCTRL-1", "H1-RELS-A01-1A", 50).await)
        .await;
    assert_eq!(s, StatusCode::OK, "{sug}");
    assert_eq!(sug["zone_type"], "controlled");
    assert_eq!(codes(&sug)[0], "H3-CTRL-A01-1A");
    let (s, sug) = h
        .suggest(h.loose(cold, "SYNCOLD-1", "H1-RELS-A01-1A", 100).await)
        .await;
    assert_eq!(
        (s, sug["zone_type"].as_str()),
        (StatusCode::OK, Some("cold")),
        "{sug}"
    );
    let (s, sug) = h
        .suggest(h.loose(undecided, "SYNUNS-1", "H1-RELS-A01-1A", 100).await)
        .await;
    assert_eq!(
        (s, code(&sug)),
        (StatusCode::CONFLICT, "CONTROLLED_UNKNOWN"),
        "{sug}"
    );

    // The operator scans a pick bin instead: refused, by the put-away and by any bin move.
    let mut body = h.loose(controlled, "SYNCTRL-1", "H1-RELS-A01-1A", 50).await;
    body["to_location_id"] = json!(h.bin("H3-PICK-A01-1A").await);
    let (s, r) = h.put(body.clone()).await;
    assert_eq!((s, code(&r)), (StatusCode::CONFLICT, "STORAGE_RULE"), "{r}");
    assert!(
        r["message"]
            .as_str()
            .unwrap_or_default()
            .contains("controlled"),
        "{r}"
    );
    let batch = h.batch(controlled, "SYNCTRL-1").await;
    let moved = h
        .move_stock(controlled, batch, "H1-RELS-A01-1A", "H3-PICK-A01-1A", 10)
        .await;
    assert!(
        matches!(
            &moved,
            Err(AppError::Precondition {
                code: "STORAGE_RULE",
                ..
            })
        ),
        "{moved:?}"
    );
    // A bulk bin is refused too; and a cold room takes no ordinary goods.
    let moved = h
        .move_stock(controlled, batch, "H1-RELS-A01-1A", "H2-BULK-A01-1A", 10)
        .await;
    assert!(
        matches!(
            &moved,
            Err(AppError::Precondition {
                code: "STORAGE_RULE",
                ..
            })
        ),
        "{moved:?}"
    );

    // The database refuses it for a writer that skips the service.
    let mut tx = pool.begin().await.expect("tx");
    let raw = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO inventory_postings (id, organization_id, branch_id, kind, source_type,
             source_id, posted_by)
         VALUES ($1, $2, $3, 'bin_move', 'manual', $4, $5)",
    )
    .bind(raw)
    .bind(h.w.org.id.as_uuid())
    .bind(h.w.main.id.as_uuid())
    .bind(Uuid::now_v7())
    .bind(h.clerk.user_id.as_uuid())
    .execute(&mut *tx)
    .await
    .expect("posting");
    for (n, location, quantity) in [(1, "H1-RELS-A01-1A", -1), (2, "H3-PICK-A01-1A", 1)] {
        sqlx::query(
            "INSERT INTO inventory_entries (posting_id, line_no, organization_id, branch_id,
                 location_id, sku_id, batch_id, bucket, quantity, entered_quantity,
                 entered_unit, factor_numerator, factor_denominator)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'available', $8, abs($8), 'capsule', 1, 1)",
        )
        .bind(raw)
        .bind(n)
        .bind(h.w.org.id.as_uuid())
        .bind(h.w.main.id.as_uuid())
        .bind(h.bin(location).await)
        .bind(controlled)
        .bind(batch)
        .bind(quantity)
        .execute(&mut *tx)
        .await
        .expect("entry");
    }
    let refused = tx.commit().await.expect_err("refused").to_string();
    assert!(
        refused.contains("controlled product is stored only"),
        "{refused}"
    );

    // Into the controlled zone it goes; the list no longer shows it.
    body["to_location_id"] = json!(h.bin("H3-CTRL-A01-1A").await);
    let (s, done) = h.put(body).await;
    assert_eq!(s, StatusCode::CREATED, "{done}");
    assert_eq!(done["to_code"], "H3-CTRL-A01-1A");
    let (_, waiting) = h.get(&h.operator, &h.path("put-away")).await;
    let left: i64 = waiting
        .as_array()
        .expect("rows")
        .iter()
        .filter(|r| r["sku_id"] == json!(controlled))
        .map(|r| r["quantity"].as_i64().unwrap_or_default())
        .sum();
    assert_eq!(left, 150, "200 capsules in, 50 put away");

    // A seller cannot put stock away.
    let seller =
        h.w.user("seller@example.test", &["sales_clerk"], &[h.w.main.id])
            .await;
    let (s, _) = h
        .send(
            &seller,
            "POST",
            &h.path("put-away/suggestions"),
            json!({"from_location_id": Uuid::nil(), "handling_unit_id": Uuid::nil()}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn look_alikes_are_not_suggested_side_by_side(pool: PgPool) {
    let w = World::new(pool).await;
    let h = Hall::new(&w).await;
    let a = h
        .product("Synlook Forte", Some(false), Some("Synlook"), false)
        .await;
    let b = h
        .product("Synlook Mite", Some(false), Some("synlook"), false)
        .await;
    let plain = h.product("Synplain", Some(false), None, false).await;
    for (sku, lot) in [(a, "SYNLA-1"), (b, "SYNLB-1"), (plain, "SYNPL-1")] {
        h.stock_in(sku, "H1-RELS-A01-1A", lot, "2030-06", 1).await;
    }
    // Part cases go to pick bins; A is put in the first one.
    let mut body = h.loose(a, "SYNLA-1", "H1-RELS-A01-1A", 40).await;
    let (s, sug) = h.suggest(body.clone()).await;
    assert_eq!(s, StatusCode::OK, "{sug}");
    assert_eq!(
        (sug["zone_type"].as_str(), codes(&sug)[0]),
        (Some("pick"), "H3-PICK-A01-1A")
    );
    body["to_location_id"] = json!(h.bin("H3-PICK-A01-1A").await);
    let (s, done) = h.put(body).await;
    assert_eq!(s, StatusCode::CREATED, "{done}");

    // Its look-alike is not suggested in the next two bays (A02, A03): A04 comes first.
    let (s, sug) = h
        .suggest(h.loose(b, "SYNLB-1", "H1-RELS-A01-1A", 40).await)
        .await;
    assert_eq!(s, StatusCode::OK, "{sug}");
    let got = codes(&sug);
    assert_eq!(got[0], "H3-PICK-A04-1A", "{sug}");
    for near in ["H3-PICK-A01-1A", "H3-PICK-A02-1A", "H3-PICK-A03-1A"] {
        assert!(!got.contains(&near), "{near} suggested: {sug}");
    }
    // Another product may sit next door; a bin already holding A comes first for A.
    let (_, sug) = h
        .suggest(h.loose(plain, "SYNPL-1", "H1-RELS-A01-1A", 40).await)
        .await;
    assert_eq!(codes(&sug)[0], "H3-PICK-A02-1A", "{sug}");
    let (_, sug) = h
        .suggest(h.loose(a, "SYNLA-1", "H1-RELS-A01-1A", 40).await)
        .await;
    assert_eq!(codes(&sug)[0], "H3-PICK-A01-1A", "{sug}");

    // Staff may still choose a neighbouring bin (rule 6), but never a one-product bin that
    // holds another product.
    let mut body = h.loose(b, "SYNLB-1", "H1-RELS-A01-1A", 40).await;
    body["to_location_id"] = json!(h.bin("H3-PICK-A01-1A").await);
    let (s, r) = h.put(body.clone()).await;
    assert_eq!((s, code(&r)), (StatusCode::CONFLICT, "STORAGE_RULE"), "{r}");
    body["to_location_id"] = json!(h.bin("H3-PICK-A02-1A").await);
    let (s, r) = h.put(body).await;
    assert_eq!(s, StatusCode::CREATED, "{r}");

    // Whole cases go to bulk.
    let (_, sug) = h
        .suggest(h.loose(plain, "SYNPL-1", "H1-RELS-A01-1A", 100).await)
        .await;
    assert_eq!(sug["zone_type"], "bulk", "{sug}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_low_pick_bin_raises_one_refill_task(pool: PgPool) {
    let w = World::new(pool).await;
    let h = Hall::new(&w).await;
    let sku = h.product("Synrefill", Some(false), None, false).await;
    h.stock_in(sku, "H2-BULK-A01-1A", "SYNRF-LATE", "2030-06", 1)
        .await;
    h.stock_in(sku, "H2-BULK-A02-1A", "SYNRF-EARLY", "2028-01", 1)
        .await;
    let pick = h.bin("H3-PICK-A05-1A").await;

    // Only a head of branch sets a bin's minimum and maximum.
    let setting = json!({"sku_id": sku, "min_units": 20, "max_units": 60});
    let at = h.path(&format!("pick-bin-settings/{pick}"));
    let (s, _) = h.send(&h.operator, "PUT", &at, setting.clone()).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, set) = h.send(&h.head, "PUT", &at, setting).await;
    assert_eq!(s, StatusCode::OK, "{set}");
    // The bin is empty: below its minimum at once, one task.
    assert!(set["open_task_id"].is_string(), "{set}");
    let (s, again) = h
        .send(
            &h.head,
            "PUT",
            &at,
            json!({"sku_id": sku, "min_units": 30, "max_units": 60, "expected_version": 1}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{again}");
    assert_eq!(again["open_task_id"], set["open_task_id"]);
    let tasks = h.open_tasks().await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    let task_id = tasks[0]["id"].as_str().expect("id").to_owned();
    assert_eq!(
        (tasks[0]["kind"].as_str(), tasks[0]["quantity"].as_i64()),
        (Some("refill"), Some(60))
    );

    // The task lists the earliest lot first; a later one needs a reason.
    let (s, task) = h
        .get(&h.operator, &format!("/api/v1/warehouse-tasks/{task_id}"))
        .await;
    assert_eq!(s, StatusCode::OK, "{task}");
    assert_eq!(task["sources"][0]["lot_number"], "SYNRF-EARLY", "{task}");
    let late = h.batch(sku, "SYNRF-LATE").await;
    let take = |batch: Uuid, from: Uuid, reason: Option<&str>| {
        json!({"expected_version": 1, "from_location_id": from, "batch_id": batch,
               "quantity": 60, "lot_reason": reason})
    };
    let task_path = |step: &str| format!("/api/v1/warehouse-tasks/{task_id}/{step}");
    let late_from = h.bin("H2-BULK-A01-1A").await;
    let (s, r) = h
        .send(
            &h.operator,
            "POST",
            &task_path("take"),
            take(late, late_from, None),
        )
        .await;
    assert_eq!((s, code(&r)), (StatusCode::CONFLICT, "LOT_ORDER"), "{r}");

    // From Hall 2 to Hall 3 the refill goes through the goods lift.
    let (s, r) = h
        .send(
            &h.operator,
            "POST",
            &task_path("take"),
            take(late, late_from, Some("The early lot is behind a pallet")),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(
        (r["status"].as_str(), r["lift_code"].as_str()),
        (Some("in_lift"), Some("H2-LIFT-A01-1A"))
    );
    let (s, r) = h
        .send(
            &h.operator,
            "POST",
            &task_path("place"),
            json!({"expected_version": 2}),
        )
        .await;
    assert_eq!(
        (s, r["status"].as_str()),
        (StatusCode::OK, Some("done")),
        "{r}"
    );
    assert!(h.open_tasks().await.is_empty(), "60 in the bin: no task");

    // Sales take from the bin by any route (60, 35, 25, 20): one task once it is below its
    // minimum of 30, not one per pick.
    for capsules in [25, 10, 5] {
        h.move_stock(sku, late, "H3-PICK-A05-1A", "H1-RELS-A01-1A", capsules)
            .await
            .expect("pick");
    }
    let tasks = h.open_tasks().await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(
        tasks[0]["quantity"].as_i64(),
        Some(35),
        "raised below 30, at 25: 60 - 25"
    );

    // Cancelling needs a reason.
    let id = tasks[0]["id"].as_str().expect("id");
    let cancel = format!("/api/v1/warehouse-tasks/{id}/cancel");
    let (s, _) = h
        .send(
            &h.operator,
            "POST",
            &cancel,
            json!({"expected_version": 1, "reason": " "}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, r) = h
        .send(
            &h.operator,
            "POST",
            &cancel,
            json!({"expected_version": 1, "reason": "Counted instead"}),
        )
        .await;
    assert_eq!(
        (s, r["status"].as_str()),
        (StatusCode::OK, Some("cancelled")),
        "{r}"
    );

    // A controlled product cannot get a pick-bin minimum on an ordinary pick bin.
    let controlled = h.product("Synrefcon", Some(true), None, false).await;
    let other = h.bin("H3-PICK-A06-1A").await;
    let (s, r) = h
        .send(
            &h.head,
            "PUT",
            &h.path(&format!("pick-bin-settings/{other}")),
            json!({"sku_id": controlled, "min_units": 1, "max_units": 5}),
        )
        .await;
    assert_eq!(
        (s, code(&r)),
        (StatusCode::CONFLICT, "PICK_BIN_SETTING"),
        "{r}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_released_pallet_reaches_a_lane_without_a_bulk_bin(pool: PgPool) {
    let w = World::new(pool).await;
    let h = Hall::new(&w).await;
    let sku = h.product("Synpallet", Some(false), None, false).await;
    let main = [h.w.main.id];
    let buyer =
        h.w.user("buyer@example.test", &["procurement_officer"], &main)
            .await;
    let (s, supplier) = h
        .send(
            &buyer,
            "POST",
            "/api/v1/suppliers",
            json!({"code": "SYN-PAL-01", "name": "Synthetic Pallets", "synthetic": true}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{supplier}");
    let (s, order) = h
        .send(&buyer, "POST", "/api/v1/purchase-orders", json!({
            "supplier_id": supplier["id"], "branch_id": h.w.main.id.as_uuid(),
            "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 4, "unit_price": "1250.00"}]}))
        .await;
    // A supplier item is needed only to order; the test records the pallet as received.
    let order_id: Uuid = if s == StatusCode::CREATED {
        serde_json::from_value(order["id"].clone()).expect("id")
    } else {
        let (s, item) = h
            .send(
                &buyer,
                "POST",
                &format!(
                    "/api/v1/suppliers/{}/items",
                    supplier["id"].as_str().expect("id")
                ),
                json!({"sku_id": sku, "unit_code": "box"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{item}");
        let (s, order) = h
            .send(&buyer, "POST", "/api/v1/purchase-orders", json!({
                "supplier_id": supplier["id"], "branch_id": h.w.main.id.as_uuid(),
                "lines": [{"sku_id": sku, "unit_code": "box", "quantity": 4, "unit_price": "1250.00"}]}))
            .await;
        assert_eq!(s, StatusCode::CREATED, "{order}");
        serde_json::from_value(order["id"].clone()).expect("id")
    };
    // Released, on a received pallet at the staging bin (as Phase 4 leaves it).
    h.stock_in(sku, "H1-RELS-A01-1A", "SYNPAL-1", "2030-06", 4)
        .await;
    let unit = Uuid::now_v7();
    let rels = h.bin("H1-RELS-A01-1A").await;
    let by = h.head.user_id(&h.w.app).await;
    sqlx::query(
        "INSERT INTO handling_units (id, organization_id, branch_id, sscc, kind, issuer,
             created_by)
         VALUES ($1, $2, $3, $4, 'pallet', 'supplier', $5)",
    )
    .bind(unit)
    .bind(h.w.org.id.as_uuid())
    .bind(h.w.main.id.as_uuid())
    .bind(SSCC)
    .bind(by.as_uuid())
    .execute(&h.w.pool)
    .await
    .expect("pallet");
    sqlx::query(
        "INSERT INTO handling_unit_contents (handling_unit_id, line_no, organization_id,
             purchase_order_id, order_line_no, lot_number, expires_on, quantity)
         VALUES ($1, 1, $2, $3, 1, 'SYNPAL-1', '2030-06-30', 4)",
    )
    .bind(unit)
    .bind(h.w.org.id.as_uuid())
    .bind(order_id)
    .execute(&h.w.pool)
    .await
    .expect("contents");
    sqlx::query("UPDATE handling_units SET status = 'received', location_id = $2 WHERE id = $1")
        .bind(unit)
        .bind(rels)
        .execute(&h.w.pool)
        .await
        .expect("received");

    // The pallet is listed with its lot; loose stock never goes straight to a lane.
    let (_, waiting) = h.get(&h.operator, &h.path("put-away")).await;
    assert_eq!(waiting[0]["units"][0]["sscc"], SSCC, "{waiting}");
    let lane = h.bin("H1-DISP-A01-1A").await;
    let mut loose = h.loose(sku, "SYNPAL-1", "H1-RELS-A01-1A", 400).await;
    loose["to_location_id"] = json!(lane);
    let (s, r) = h.put(loose).await;
    assert_eq!(
        (s, code(&r)),
        (StatusCode::CONFLICT, "WHOLE_UNIT_ONLY"),
        "{r}"
    );

    let pallet = json!({"from_location_id": rels, "handling_unit_id": unit, "to_dispatch": true});
    let (s, sug) = h.suggest(pallet).await;
    assert_eq!(s, StatusCode::OK, "{sug}");
    assert_eq!(
        (sug["zone_type"].as_str(), codes(&sug)[0]),
        (Some("dispatch"), "H1-DISP-A01-1A")
    );
    let key = Uuid::new_v4().to_string();
    let body = json!({"from_location_id": rels, "handling_unit_id": unit, "to_location_id": lane});
    let mut results = Vec::new();
    for _ in 0..2 {
        results.push(
            Call::post(h.path("put-away"))
                .token(&h.operator.token)
                .idempotency(&key)
                .json(body.clone())
                .send(&h.w.app)
                .await,
        );
    }
    assert_eq!(results[0].0, StatusCode::CREATED, "{}", results[0].1);
    assert_eq!(
        results[0].1, results[1].1,
        "a retry returns the same put-away"
    );
    assert_eq!(results[0].1["handling_unit"]["sscc"], SSCC);

    // The pallet and its 400 capsules are in the lane; no bulk bin was used.
    let at: Uuid = sqlx::query_scalar("SELECT location_id FROM handling_units WHERE id = $1")
        .bind(unit)
        .fetch_one(&h.w.pool)
        .await
        .expect("pallet");
    assert_eq!(at, lane);
    let (lane_qty, bulk_qty): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(sum(quantity) FILTER (WHERE l.zone_type = 'dispatch'), 0)::bigint,
                COALESCE(sum(quantity) FILTER (WHERE l.zone_type = 'bulk'), 0)::bigint
         FROM stock_balances b JOIN locations l ON l.id = b.location_id WHERE b.sku_id = $1",
    )
    .bind(sku)
    .fetch_one(&h.w.pool)
    .await
    .expect("stock");
    assert_eq!((lane_qty, bulk_qty), (400, 0));
    // It cannot move twice from where it was.
    let (s, r) = h
        .put(json!({"from_location_id": rels, "handling_unit_id": unit, "to_location_id": h.bin("H1-DISP-A02-1A").await}))
        .await;
    assert_eq!(
        (s, code(&r)),
        (StatusCode::CONFLICT, "UNIT_NOT_HERE"),
        "{r}"
    );
}
