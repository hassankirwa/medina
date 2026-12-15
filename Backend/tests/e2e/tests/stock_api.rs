//! The stock API over HTTP (increment 3.3, ADR 0012): a site's balances, postings and
//! reconciliation; adjustments and reversals; scope, permissions and retries.
//!
//! Fixtures are synthetic ("Synthetic Swab"); pack sizes are test values. Stock arrives through
//! the posting service, as goods receiving (increment 7) will post it.

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::{Principal, authenticate};
use medina_application::inventory::post_stock;
use medina_application::ports::inventory::{
    BatchRef, NewPosting, Posting, PostingLine, PostingSource,
};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{LocationId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

async fn create(w: &World, user: &TestUser, collection: &str, body: Value) -> Value {
    let (status, record) = Call::post(format!("/api/v1/catalogue/{collection}"))
        .token(&user.token)
        .idempotency(&Uuid::new_v4().to_string())
        .json(body)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{record}");
    record
}

async fn step(w: &World, user: &TestUser, collection: &str, record: &Value, step: &str) {
    let (status, body) = Call::post(format!(
        "/api/v1/catalogue/{collection}/{}/{step}",
        record["id"].as_str().expect("id")
    ))
    .token(&user.token)
    .idempotency(&Uuid::new_v4().to_string())
    .json(json!({}))
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn approved(
    w: &World,
    maker: &TestUser,
    checker: &TestUser,
    collection: &str,
    body: Value,
) -> Value {
    let record = create(w, maker, collection, body).await;
    step(w, maker, collection, &record, "submit").await;
    step(w, checker, collection, &record, "approve").await;
    record
}

fn uuid(value: &Value) -> Uuid {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not a uuid: {value}"))
        .parse()
        .expect("uuid")
}

struct Shop {
    w: World,
    /// Approved, counted in capsules: bought by the box of 100, sold by the strip of 10.
    sku: SkuId,
    store: LocationId,
    /// receiving_clerk at MAIN, for receipts through the posting service.
    clerk: Principal,
    /// branch_manager at MAIN: stock and batch read, adjustments and reversals.
    manager: TestUser,
    /// sales_clerk at MAIN: stock read without batch detail.
    seller: TestUser,
    /// receiving_clerk at BR-A only.
    br_a_clerk: TestUser,
    /// Head of branch with no branch granted: catalogue rights, no stock access.
    editor: TestUser,
    /// A second catalogue editor, to approve what `editor` drafts.
    checker: TestUser,
}

impl Shop {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let main = [w.main.id];
        let maker = w.user("maker@example.test", CATALOGUE_EDITOR, &[]).await;
        let checker = w.user("checker@example.test", CATALOGUE_EDITOR, &[]).await;
        let mf = approved(
            &w,
            &maker,
            &checker,
            "manufacturers",
            json!({"name": "Synthetic Supplies Ltd"}),
        )
        .await;
        let product = approved(
            &w,
            &maker,
            &checker,
            "products",
            json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthetic Swab"}),
        )
        .await;
        let sku = approved(
            &w,
            &maker,
            &checker,
            "skus",
            json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"}),
        )
        .await;
        for (unit, numerator, sell, buy) in [("box", 100, false, true), ("strip", 10, true, false)]
        {
            approved(
                &w,
                &maker,
                &checker,
                "uoms",
                json!({"sku_id": sku["id"], "unit_code": unit, "numerator": numerator,
                       "can_sell": sell, "can_purchase": buy}),
            )
            .await;
        }
        let store = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
             VALUES ($1, $2, $3, 'MAIN.STORE', 'Main store', 'store')",
        )
        .bind(store)
        .bind(w.org.id.as_uuid())
        .bind(w.main.id.as_uuid())
        .execute(&pool)
        .await
        .expect("location");

        let clerk = w
            .user("clerk@example.test", &["receiving_clerk"], &main)
            .await;
        let clerk = authenticate(&verifier(), &w.directory, &clerk.token, Some(w.org.id))
            .await
            .expect("clerk");
        Self {
            sku: SkuId::from_uuid(uuid(&sku["id"])),
            store: LocationId::from_uuid(store),
            clerk,
            manager: w
                .named_user_in(
                    &w.org,
                    "manager@example.test",
                    "Mary Manager",
                    &["branch_manager"],
                    &main,
                )
                .await,
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
            br_a_clerk: w
                .user("bra@example.test", &["receiving_clerk"], &[w.br_a.id])
                .await,
            editor: maker,
            checker,
            w,
        }
    }

    /// Receives `boxes` boxes of a lot into MAIN.STORE.
    async fn receive(&self, lot: &str, expiry: &str, bucket: StockBucket, boxes: i64) -> Posting {
        let posting = NewPosting {
            site: self.w.main.id,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            lines: vec![PostingLine {
                location_id: self.store,
                sku_id: self.sku,
                batch: BatchRef::Lot {
                    lot_number: LotNumber::parse(lot).expect("lot"),
                    expiry: Expiry::parse(expiry).expect("expiry"),
                    manufactured_on: None,
                },
                bucket,
                quantity: boxes,
                unit: UnitCode::parse("unit", "box").expect("unit"),
            }],
        };
        let meta = CommandMeta {
            organization_id: self.w.org.id,
            actor: Actor::User {
                user_id: self.clerk.user_id,
                session_id: None,
            },
            request_id: None,
            idempotency: None,
        };
        post_stock(&self.w.directory, &self.clerk, &meta, &posting)
            .await
            .expect("receipt")
    }

    /// Another approved SKU (of its own product), counted in capsules.
    async fn other_sku(&self, name: &str) -> Uuid {
        let (maker, checker) = (&self.editor, &self.checker);
        let mf = approved(
            &self.w,
            maker,
            checker,
            "manufacturers",
            json!({"name": format!("{name} Supplies Ltd")}),
        )
        .await;
        let product = approved(
            &self.w,
            maker,
            checker,
            "products",
            json!({"kind": "other", "manufacturer_id": mf["id"], "name": name}),
        )
        .await;
        let sku = approved(
            &self.w,
            maker,
            checker,
            "skus",
            json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"}),
        )
        .await;
        uuid(&sku["id"])
    }

    fn main_path(&self, rest: &str) -> String {
        format!("/api/v1/branches/{}/stock/{rest}", self.w.main.id.as_uuid())
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn adjust(&self, user: &TestUser, key: &str, body: Value) -> (StatusCode, Value) {
        Call::post(self.main_path("adjustments"))
            .token(&user.token)
            .idempotency(key)
            .json(body)
            .send(&self.w.app)
            .await
    }

    async fn reverse(&self, user: &TestUser, posting: &Value, reason: &str) -> (StatusCode, Value) {
        Call::post(format!(
            "/api/v1/stock/postings/{}/reverse",
            uuid(&posting["id"])
        ))
        .token(&user.token)
        .idempotency(&Uuid::new_v4().to_string())
        .json(json!({ "reason": reason }))
        .send(&self.w.app)
        .await
    }

    /// Available base units of a batch in MAIN.STORE, as the API reports them.
    async fn on_hand(&self, batch: Uuid, bucket: &str) -> i64 {
        let (status, page) = self
            .get(
                &self.manager,
                &self.main_path(&format!("balances?bucket={bucket}&limit=200")),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|b| uuid(&b["batch_id"]) == batch)
            .map(|b| b["quantity"].as_i64().expect("quantity"))
            .sum()
    }

    fn line(&self, batch: Uuid, bucket: &str, quantity: i64, unit: &str) -> Value {
        json!({"location_id": self.store.as_uuid(), "sku_id": self.sku.as_uuid(),
               "batch_id": batch, "bucket": bucket, "quantity": quantity, "unit": unit})
    }
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or_default()
}

fn field(body: &Value) -> &str {
    body["details"]["fields"][0]["field"]
        .as_str()
        .unwrap_or_default()
}

#[sqlx::test(migrations = "../../migrations")]
async fn balances_show_a_sites_stock_with_lot_detail_only_for_batch_readers(pool: PgPool) {
    let s = Shop::new(pool).await;
    let fresh = s
        .receive("SYN-A", "2099-12", StockBucket::Available, 3)
        .await;
    // An expired lot can still be received into quarantine; it is never usable.
    let old = s
        .receive("SYN-OLD", "2020-01-15", StockBucket::Quarantine, 1)
        .await;
    let (fresh_batch, old_batch) = (
        fresh.lines[0].batch.id.as_uuid(),
        old.lines[0].batch.id.as_uuid(),
    );

    let (status, page) = s.get(&s.manager, &s.main_path("balances")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "{page}");
    assert_eq!(page["next_cursor"], Value::Null);
    let row = |batch: Uuid| {
        items
            .iter()
            .find(|b| uuid(&b["batch_id"]) == batch)
            .expect("balance")
    };
    let a = row(fresh_batch);
    assert_eq!(
        (
            &a["quantity"],
            &a["bucket"],
            &a["usable"],
            &a["expired"],
            &a["location_code"]
        ),
        (
            &json!(300),
            &json!("available"),
            &json!(true),
            &json!(false),
            &json!("MAIN.STORE")
        )
    );
    assert_eq!(
        a["batch"],
        json!({"lot_number": "SYN-A", "expires_on": "2099-12-01", "expiry_precision": "month",
               "manufactured_on": null})
    );
    assert_eq!(uuid(&a["last_posting_id"]), fresh.id.as_uuid());
    let o = row(old_batch);
    assert_eq!(
        (&o["quantity"], &o["bucket"], &o["usable"], &o["expired"]),
        (
            &json!(100),
            &json!("quarantine"),
            &json!(false),
            &json!(true)
        )
    );

    // A sales clerk sees what can be sold, not lot numbers or expiry dates.
    let (status, page) = s.get(&s.seller, &s.main_path("balances")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert!(
        page["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|b| b["batch"].is_null() && b["usable"].is_boolean()),
        "{page}"
    );

    // Filters.
    let count = |page: &Value| page["items"].as_array().expect("items").len();
    let (_, page) = s
        .get(&s.manager, &s.main_path("balances?bucket=quarantine"))
        .await;
    assert_eq!(count(&page), 1);
    let (_, page) = s
        .get(
            &s.manager,
            &s.main_path(&format!("balances?sku_id={}", Uuid::now_v7())),
        )
        .await;
    assert_eq!(count(&page), 0);
    let (_, page) = s
        .get(
            &s.manager,
            &s.main_path(&format!("balances?location_id={}", s.store.as_uuid())),
        )
        .await;
    assert_eq!(count(&page), 2);

    // Pages: one row each, in a stable order, until the cursor runs out.
    let (_, first) = s.get(&s.manager, &s.main_path("balances?limit=1")).await;
    assert_eq!(count(&first), 1);
    let cursor = first["next_cursor"].as_str().expect("cursor").to_owned();
    let (_, second) = s
        .get(
            &s.manager,
            &s.main_path(&format!("balances?limit=1&after={cursor}")),
        )
        .await;
    assert_eq!(count(&second), 1, "{second}");
    assert_ne!(
        first["items"][0]["batch_id"],
        second["items"][0]["batch_id"]
    );
    assert_eq!(second["next_cursor"], Value::Null);
    for bad in [
        "balances?after=nonsense",
        "balances?limit=0",
        "balances?bucket=lost",
    ] {
        let (status, body) = s.get(&s.manager, &s.main_path(bad)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {body}");
    }

    // Scope: another branch, another organization, or none at all is not found; a member of
    // the branch without stock access is refused.
    for branch in [
        s.w.br_a.id.as_uuid(),
        s.w.other_branch.id.as_uuid(),
        Uuid::now_v7(),
    ] {
        let (status, body) = s
            .get(
                &s.manager,
                &format!("/api/v1/branches/{branch}/stock/balances"),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
    let (status, body) = s.get(&s.br_a_clerk, &s.main_path("balances")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    // Another site of the same organization shows only its own stock (none).
    let br_a_manager =
        s.w.user(
            "bra.manager@example.test",
            &["branch_manager"],
            &[s.w.br_a.id],
        )
        .await;
    let (status, body) = s
        .get(
            &br_a_manager,
            &format!("/api/v1/branches/{}/stock/balances", s.w.br_a.id.as_uuid()),
        )
        .await;
    assert_eq!((status, &body["items"]), (StatusCode::OK, &json!([])));
    // Granted MAIN without stock permissions: refused. Not granted MAIN: it is not found.
    let sysadmin =
        s.w.user("sysadmin@example.test", &["system_admin"], &[s.w.main.id])
            .await;
    for rest in ["balances", "postings", "reconciliation"] {
        let (status, body) = s.get(&sysadmin, &s.main_path(rest)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{rest}: {body}");
        let (status, body) = s.get(&s.editor, &s.main_path(rest)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{rest}: {body}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_manager_adjusts_and_reverses_with_reasons_and_safe_retries(pool: PgPool) {
    let s = Shop::new(pool).await;
    let receipt = s
        .receive("SYN-A", "2099-12", StockBucket::Available, 3)
        .await;
    let batch = receipt.lines[0].batch.id.as_uuid();

    // Two strips damaged: out of available, into damaged.
    let body = json!({
        "reason": "Two strips found damaged on the shelf",
        "lines": [s.line(batch, "available", -2, "strip"), s.line(batch, "damaged", 20, "capsule")],
    });
    let (status, adjustment) = s.adjust(&s.manager, "adj-1", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{adjustment}");
    assert_eq!(adjustment["kind"], "adjustment");
    assert_eq!(adjustment["source_type"], "stock_adjustment");
    assert_eq!(
        adjustment["reason"],
        "Two strips found damaged on the shelf"
    );
    assert_eq!(adjustment["site_seq"], 2);
    assert_eq!(adjustment["reversed_by_posting_id"], Value::Null);
    let lines = adjustment["lines"].as_array().expect("lines");
    assert_eq!(
        lines
            .iter()
            .map(|l| (
                l["quantity"].as_i64().expect("q"),
                l["entered_quantity"].as_i64().expect("e"),
                l["entered_unit"].as_str().expect("u").to_owned(),
            ))
            .collect::<Vec<_>>(),
        [(-20, 2, "strip".to_owned()), (20, 20, "capsule".to_owned())]
    );
    assert_eq!(lines[0]["batch"]["lot_number"], "SYN-A");
    assert_eq!(s.on_hand(batch, "available").await, 280);
    assert_eq!(s.on_hand(batch, "damaged").await, 20);

    // The same key and body is the same posting; the same key with another body is refused.
    let (status, replay) = s.adjust(&s.manager, "adj-1", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{replay}");
    assert_eq!(replay["id"], adjustment["id"]);
    let mut changed = body.clone();
    changed["reason"] = json!("Something else");
    let (status, conflict) = s.adjust(&s.manager, "adj-1", changed).await;
    assert_eq!(
        (status, code(&conflict)),
        (StatusCode::CONFLICT, "IDEMPOTENCY_CONFLICT")
    );
    assert_eq!(s.on_hand(batch, "available").await, 280);
    let (status, missing_key) = Call::post(s.main_path("adjustments"))
        .token(&s.manager.token)
        .json(body.clone())
        .send(&s.w.app)
        .await;
    assert_eq!(
        (status, field(&missing_key)),
        (StatusCode::UNPROCESSABLE_ENTITY, "Idempotency-Key")
    );

    // Refusals: no right, not enough stock, bad lines, no reason.
    let (status, refused) = s.adjust(&s.seller, "adj-seller", body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (status, refused) = s
        .adjust(
            &s.manager,
            "adj-too-much",
            json!({"reason": "Count", "lines": [s.line(batch, "available", -29, "strip")]}),
        )
        .await;
    assert_eq!(
        (status, code(&refused)),
        (StatusCode::CONFLICT, "INSUFFICIENT_STOCK")
    );
    assert!(
        refused["message"]
            .as_str()
            .expect("message")
            .starts_with("line 1:"),
        "{refused}"
    );
    let mut both = s.line(batch, "available", 1, "strip");
    both["lot_number"] = json!("SYN-B");
    both["expiry"] = json!("2099-01");
    for (bad, expected) in [
        (
            json!({"reason": "Count", "lines": [both]}),
            "lines[0].batch_id",
        ),
        (
            json!({"reason": "Count", "lines": [s.line(batch, "available", 1, "Strip")]}),
            "lines[0].unit",
        ),
        (
            json!({"reason": " ", "lines": [s.line(batch, "available", 1, "strip")]}),
            "reason",
        ),
        (json!({"reason": "Count", "lines": []}), "lines"),
        (
            json!({"reason": "Count", "lines": [s.line(batch, "available", 1, "strip")],
                   "kind": "receipt"}),
            "body",
        ),
    ] {
        let (status, refused) = s.adjust(&s.manager, &Uuid::new_v4().to_string(), bad).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert!(
            refused["details"]["fields"]
                .as_array()
                .expect("fields")
                .iter()
                .any(|f| f["field"].as_str().is_some_and(|f| f.contains(expected))),
            "{expected}: {refused}"
        );
    }

    // A found lot is added with its expiry, in the base unit.
    let (status, found) = s
        .adjust(
            &s.manager,
            "adj-found",
            json!({"reason": "Found in the back room", "lines": [{
                "location_id": s.store.as_uuid(), "sku_id": s.sku.as_uuid(),
                "lot_number": "SYN-FOUND", "expiry": "2099-06-30",
                "manufactured_on": "2025-06-30", "bucket": "quarantine",
                "quantity": 7, "unit": "capsule"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{found}");
    assert_eq!(
        found["lines"][0]["batch"],
        json!({"lot_number": "SYN-FOUND", "expires_on": "2099-06-30",
               "expiry_precision": "day", "manufactured_on": "2025-06-30"})
    );

    // Reading a posting: lines with lot detail for the manager, without for a sales clerk;
    // a branch the reader cannot see hides it.
    let path = format!("/api/v1/stock/postings/{}", uuid(&adjustment["id"]));
    let (status, read) = s.get(&s.manager, &path).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read, adjustment);
    let (status, read) = s.get(&s.seller, &path).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(read["lines"][0]["batch"], Value::Null);
    assert_eq!(read["lines"][0]["batch_id"], json!(batch));
    let (status, _) = s.get(&s.br_a_clerk, &path).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = s
        .get(
            &s.manager,
            &format!("/api/v1/stock/postings/{}", Uuid::now_v7()),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Reversing the adjustment puts the strips back, once.
    let (status, refused) = s.reverse(&s.manager, &adjustment, "  ").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    let (status, refused) = s.reverse(&s.seller, &adjustment, "Wrong").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let (status, reversal) = s
        .reverse(&s.manager, &adjustment, "Strips were fine after all")
        .await;
    assert_eq!(status, StatusCode::CREATED, "{reversal}");
    assert_eq!(reversal["kind"], "reversal");
    assert_eq!(reversal["reverses_posting_id"], adjustment["id"]);
    assert_eq!(reversal["lines"][0]["quantity"], 20);
    assert_eq!(s.on_hand(batch, "available").await, 300);
    assert_eq!(s.on_hand(batch, "damaged").await, 0);
    let (_, read) = s.get(&s.manager, &path).await;
    assert_eq!(read["reversed_by_posting_id"], reversal["id"]);
    let (status, again) = s.reverse(&s.manager, &adjustment, "Again").await;
    assert_eq!(
        (status, code(&again)),
        (StatusCode::CONFLICT, "ALREADY_REVERSED")
    );
    let (status, twice) = s.reverse(&s.manager, &reversal, "Undo the undo").await;
    assert_eq!(
        (status, code(&twice)),
        (StatusCode::CONFLICT, "INVALID_STATE")
    );

    // An empty balance is listed only when asked for.
    let (_, page) = s
        .get(&s.manager, &s.main_path("balances?bucket=damaged"))
        .await;
    assert_eq!(page["items"], json!([]));
    let (_, page) = s
        .get(
            &s.manager,
            &s.main_path("balances?bucket=damaged&include_empty=true"),
        )
        .await;
    assert_eq!(page["items"][0]["quantity"], 0, "{page}");

    // The ledger, newest first, by kind, in pages.
    let (status, page) = s.get(&s.seller, &s.main_path("postings")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let seqs: Vec<i64> = page["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|p| p["site_seq"].as_i64().expect("seq"))
        .collect();
    assert_eq!(seqs, [4, 3, 2, 1]);
    assert_eq!(page["items"][2]["line_count"], 2);
    assert_eq!(page["items"][2]["reversed_by_posting_id"], reversal["id"]);
    let (_, page) = s
        .get(&s.manager, &s.main_path("postings?kind=reversal"))
        .await;
    assert_eq!(page["items"].as_array().expect("items").len(), 1);
    let (_, first) = s.get(&s.manager, &s.main_path("postings?limit=3")).await;
    assert_eq!(first["next_before"], 2);
    let (_, rest) = s
        .get(&s.manager, &s.main_path("postings?limit=3&before=2"))
        .await;
    assert_eq!(rest["items"][0]["site_seq"], 1);
    assert_eq!(rest["next_before"], Value::Null);

    // Everything above leaves the balances equal to the ledger.
    let (status, check) = s.get(&s.seller, &s.main_path("reconciliation")).await;
    assert_eq!(status, StatusCode::OK, "{check}");
    assert_eq!(check["balanced"], true);
    assert_eq!(check["differences"], json!([]));

    // Each posting left one audit event.
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action LIKE 'inventory.posting.%'",
    )
    .fetch_one(&s.w.pool)
    .await
    .expect("audit");
    assert_eq!(audited, 4);
}

#[sqlx::test(migrations = "../../migrations")]
async fn reconciliation_reports_a_balance_changed_around_the_ledger(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    let receipt = s
        .receive("SYN-A", "2099-12", StockBucket::Available, 1)
        .await;
    // Simulate damage the database normally refuses: a balance written without an entry.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("SET session_replication_role = replica")
        .execute(&mut *conn)
        .await
        .expect("replica role");
    sqlx::query("UPDATE stock_balances SET quantity = quantity + 5")
        .execute(&mut *conn)
        .await
        .expect("drift");
    sqlx::query("SET session_replication_role = origin")
        .execute(&mut *conn)
        .await
        .expect("origin role");
    drop(conn);

    let (status, check) = s.get(&s.manager, &s.main_path("reconciliation")).await;
    assert_eq!(status, StatusCode::OK, "{check}");
    assert_eq!(check["balanced"], false);
    assert_eq!(
        check["differences"],
        json!([{"location_id": s.store.as_uuid(), "sku_id": s.sku.as_uuid(),
                "batch_id": receipt.lines[0].batch.id.as_uuid(), "bucket": "available",
                "ledger_quantity": "100", "balance_quantity": 105}])
    );
    // Another site's reconciliation does not include it.
    let br_a_manager =
        s.w.user(
            "bra.manager@example.test",
            &["branch_manager"],
            &[s.w.br_a.id],
        )
        .await;
    let (status, other) = s
        .get(
            &br_a_manager,
            &format!(
                "/api/v1/branches/{}/stock/reconciliation",
                s.w.br_a.id.as_uuid()
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{other}");
    assert_eq!(other["balanced"], true);
}

#[sqlx::test(migrations = "../../migrations")]
async fn search_shows_sellable_stock_at_the_branch_asked_for(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    // MAIN keeps the latest time zone on earth, so a batch expiring "tomorrow" there is usable.
    let set_zone = |zone: &'static str| {
        let pool = pool.clone();
        let main = s.w.main.id.as_uuid();
        async move {
            sqlx::query("UPDATE branches SET timezone = $1 WHERE id = $2")
                .bind(zone)
                .bind(main)
                .execute(&pool)
                .await
                .expect("time zone");
        }
    };
    set_zone("Pacific/Pago_Pago").await;
    let tomorrow: String =
        sqlx::query_scalar("SELECT ((now() AT TIME ZONE 'Pacific/Pago_Pago')::date + 1)::text")
            .fetch_one(&pool)
            .await
            .expect("date");
    s.receive("SYN-A", "2099-12", StockBucket::Available, 3)
        .await;
    s.receive("SYN-SOON", &tomorrow, StockBucket::Available, 1)
        .await;
    s.receive("SYN-Q", "2099-12", StockBucket::Quarantine, 1)
        .await;

    let search = |user: &TestUser, branch: Option<Uuid>| {
        let path = match branch {
            Some(b) => format!("/api/v1/catalogue/search?q=synthetic%20swab&branch_id={b}"),
            None => "/api/v1/catalogue/search?q=synthetic%20swab".to_owned(),
        };
        let token = user.token.clone();
        let app = s.w.app.clone();
        async move { Call::get(path).token(&token).send(&app).await }
    };
    let main = Some(s.w.main.id.as_uuid());
    let stock = |body: &Value| {
        (
            body["items"][0]["available"].clone(),
            body["items"][0]["skus"][0]["stock"].clone(),
        )
    };

    // Without a branch, stock is not shown at all (never as zero).
    let (status, body) = search(&s.seller, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["branch_id"], Value::Null);
    assert_eq!(stock(&body), (Value::Null, Value::Null));

    // At MAIN: 400 sellable (quarantine excluded), 500 on hand.
    let (status, body) = search(&s.seller, main).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["branch_id"], json!(main));
    assert_eq!(
        stock(&body),
        (
            json!(400),
            json!({"available": 400, "on_hand": 500, "reserved": 0, "available_to_promise": 400})
        )
    );

    // A day later at MAIN's clock, SYN-SOON has expired: still on hand, no longer sellable,
    // although nobody has moved it out of `available` yet.
    set_zone("Pacific/Kiritimati").await;
    let (_, body) = search(&s.manager, main).await;
    assert_eq!(
        stock(&body),
        (
            json!(300),
            json!({"available": 300, "on_hand": 500, "reserved": 0, "available_to_promise": 300})
        )
    );

    // Another branch with no stock shows zero; a branch the caller cannot see is not found;
    // a catalogue reader without stock access may search, but not ask for stock.
    let br_a_manager =
        s.w.user(
            "bra.manager@example.test",
            &["branch_manager"],
            &[s.w.br_a.id],
        )
        .await;
    let (status, body) = search(&br_a_manager, Some(s.w.br_a.id.as_uuid())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        stock(&body),
        (
            json!(0),
            json!({"available": 0, "on_hand": 0, "reserved": 0, "available_to_promise": 0})
        )
    );
    for branch in [s.w.br_a.id.as_uuid(), s.w.other_branch.id.as_uuid()] {
        let (status, body) = search(&s.manager, Some(branch)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    }
    // The catalogue editor is granted no branch, so MAIN is not found for them.
    let (status, body) = search(&s.editor, main).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    let (status, _) = search(&s.editor, None).await;
    assert_eq!(status, StatusCode::OK);
}

/// Site sequence numbers of a postings page, newest first.
fn seqs(page: &Value) -> Vec<i64> {
    page["items"]
        .as_array()
        .unwrap_or_else(|| panic!("no items: {page}"))
        .iter()
        .map(|p| p["site_seq"].as_i64().expect("seq"))
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn postings_filter_by_sku_site_dates_and_source_and_name_their_skus(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    // 1: a receipt of the first SKU, by the clerk.
    s.receive("SYN-A", "2099-12", StockBucket::Available, 1)
        .await;
    let others = [
        s.other_sku("Synthetic Gauze").await,
        s.other_sku("Synthetic Tape").await,
        s.other_sku("Synthetic Pad").await,
        s.other_sku("Synthetic Wrap").await,
    ];
    let found = |sku: Uuid, lot: &str| {
        json!({"location_id": s.store.as_uuid(), "sku_id": sku, "lot_number": lot,
               "expiry": "2099-06-30", "bucket": "available", "quantity": 5,
               "unit": "capsule"})
    };
    // 2: five SKUs found in one count, by the manager.
    let mut lines = vec![found(s.sku.as_uuid(), "SYN-F0")];
    for (i, sku) in others.iter().enumerate() {
        lines.push(found(*sku, &format!("SYN-F{}", i + 1)));
    }
    let (status, body) = s
        .adjust(
            &s.manager,
            "count-1",
            json!({"reason": "Found in the count", "lines": lines}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    // 3: one more of the last SKU.
    let (status, body) = s
        .adjust(
            &s.manager,
            "count-2",
            json!({"reason": "Found later", "lines": [found(others[3], "SYN-F9")]}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    // Either side of midnight in Nairobi (UTC+3): 1 on 1 March, 2 on 2 March local time.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("SET session_replication_role = replica")
        .execute(&mut *conn)
        .await
        .expect("replica role");
    for (seq, at) in [(1, "2026-03-01 20:59:59+00"), (2, "2026-03-01 21:00:00+00")] {
        sqlx::query(
            "UPDATE inventory_postings SET posted_at = $2::timestamptz
             WHERE branch_id = $1 AND site_seq = $3",
        )
        .bind(s.w.main.id.as_uuid())
        .bind(at)
        .bind(seq)
        .execute(&mut *conn)
        .await
        .expect("backdate");
    }
    sqlx::query("SET session_replication_role = origin")
        .execute(&mut *conn)
        .await
        .expect("origin role");
    drop(conn);

    // Every summary names who posted it and up to three of its SKUs, by stock code.
    let (status, page) = s.get(&s.seller, &s.main_path("postings")).await;
    assert_eq!(status, StatusCode::OK, "{page}");
    assert_eq!(seqs(&page), [3, 2, 1]);
    let count = &page["items"][1];
    assert_eq!(
        (&count["line_count"], &count["sku_count"]),
        (&json!(5), &json!(5))
    );
    assert_eq!(count["posted_by_name"], "Mary Manager");
    assert_eq!(page["items"][2]["posted_by_name"], "Test User");
    let named: Vec<Uuid> = count["skus"]
        .as_array()
        .expect("skus")
        .iter()
        .map(|k| uuid(&k["sku_id"]))
        .collect();
    assert_eq!(named, [s.sku.as_uuid(), others[0], others[1]], "{count}");
    for k in count["skus"].as_array().expect("skus") {
        assert!(
            k["stock_code"]
                .as_str()
                .is_some_and(|c| c.starts_with("SKU-")),
            "{k}"
        );
        assert!(k["label"].as_str().is_some_and(|l| !l.is_empty()), "{k}");
    }
    assert_eq!(page["items"][0]["sku_count"], 1);
    assert_eq!(page["items"][0]["skus"][0]["sku_id"], json!(others[3]));

    let path = |query: &str| s.main_path(&format!("postings?{query}"));
    for (query, expected) in [
        (format!("sku_id={}", s.sku.as_uuid()), vec![2, 1]),
        (format!("sku_id={}", others[3]), vec![3, 2]),
        (format!("sku_id={}&kind=receipt", others[3]), vec![]),
        (format!("sku_id={}", Uuid::now_v7()), vec![]),
        // Local dates, both ends inclusive.
        ("from=2026-03-02&to=2026-03-02".into(), vec![2]),
        ("to=2026-03-01".into(), vec![1]),
        ("from=2026-03-01&to=2026-03-01".into(), vec![1]),
        ("from=2026-03-02".into(), vec![3, 2]),
        ("source_type=stock_adjustment".into(), vec![3, 2]),
        ("source_type=goods_receipt".into(), vec![1]),
        ("source_type=stock".into(), vec![]),
    ] {
        let (status, page) = s.get(&s.seller, &path(&query)).await;
        assert_eq!(status, StatusCode::OK, "{query}: {page}");
        assert_eq!(seqs(&page), expected, "{query}");
    }

    // Pages continue within the filter.
    let (_, first) = s
        .get(&s.seller, &path("source_type=stock_adjustment&limit=1"))
        .await;
    assert_eq!((seqs(&first), &first["next_before"]), (vec![3], &json!(3)));
    let (_, rest) = s
        .get(
            &s.seller,
            &path("source_type=stock_adjustment&limit=1&before=3"),
        )
        .await;
    assert_eq!(seqs(&rest), [2]);
    let (_, last) = s
        .get(
            &s.seller,
            &path("source_type=stock_adjustment&limit=1&before=2"),
        )
        .await;
    assert_eq!((seqs(&last), &last["next_before"]), (vec![], &Value::Null));
    let (_, first) = s
        .get(
            &s.seller,
            &path(&format!("sku_id={}&limit=1", s.sku.as_uuid())),
        )
        .await;
    assert_eq!((seqs(&first), &first["next_before"]), (vec![2], &json!(2)));
    let (_, rest) = s
        .get(
            &s.seller,
            &path(&format!("sku_id={}&limit=1&before=2", s.sku.as_uuid())),
        )
        .await;
    assert_eq!((seqs(&rest), &rest["next_before"]), (vec![1], &Value::Null));

    // Dates must be dates, in order.
    for (query, bad) in [
        ("from=yesterday", "from"),
        ("from=2026-03-02&to=2026-03-01", "to"),
    ] {
        let (status, body) = s.get(&s.seller, &path(query)).await;
        assert_eq!(
            (status, field(&body)),
            (StatusCode::UNPROCESSABLE_ENTITY, bad),
            "{query}: {body}"
        );
    }
}
