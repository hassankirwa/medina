//! The stock posting service against Postgres (increment 3.2, ADR 0012): receipts by pack,
//! issues by sale unit, lots, expiry, insufficient stock, document retries, idempotency,
//! reversals, site and organization scope, audit, and concurrent issues.
//!
//! Fixtures are synthetic ("Synthetic Swab"); pack sizes are test values.

use std::sync::Arc;

use axum::http::StatusCode;
use medina_application::AppError;
use medina_application::context::{Actor, CommandMeta, IdempotencyKey};
use medina_application::identity::{Principal, authenticate};
use medina_application::inventory::{get_posting, post_stock, reverse_posting};
use medina_application::ports::inventory::{
    BatchRef, NewPosting, Posting, PostingLine, PostingSource,
};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, PostingId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

struct As<'a> {
    w: &'a World,
    user: &'a TestUser,
}

impl As<'_> {
    async fn create(&self, collection: &str, body: Value) -> Value {
        let (status, record) = Call::post(format!("/api/v1/catalogue/{collection}"))
            .token(&self.user.token)
            .idempotency(&Uuid::new_v4().to_string())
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
        .idempotency(&Uuid::new_v4().to_string())
        .json(json!({}))
        .send(&self.w.app)
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn approved(&self, checker: &As<'_>, collection: &str, body: Value) -> Value {
        let record = self.create(collection, body).await;
        self.step(collection, &record, "submit").await;
        checker.step(collection, &record, "approve").await;
        record
    }
}

fn id(record: &Value) -> Uuid {
    record["id"].as_str().expect("id").parse().expect("uuid")
}

struct Stock {
    w: World,
    /// Approved, counted in capsules: bought by the box of 100, sold by the strip of 10.
    sku: SkuId,
    /// A draft SKU of the same product.
    draft_sku: SkuId,
    store: LocationId,
    bin: LocationId,
    transit: LocationId,
    br_a_store: LocationId,
    other_org_store: LocationId,
    /// receiving_clerk at MAIN.
    clerk: Principal,
    /// sales_clerk at MAIN.
    seller: Principal,
    /// receiving_verifier at MAIN (quality release).
    verifier: Principal,
    /// branch_manager at MAIN (adjustments and reversals).
    manager: Principal,
    /// receiving_clerk at BR-A only.
    br_a_clerk: Principal,
}

async fn location(pool: &PgPool, org: Uuid, branch: Uuid, code: &str, kind: &str) -> LocationId {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type)
         VALUES ($1, $2, $3, $4, $4, $5::location_type)",
    )
    .bind(id)
    .bind(org)
    .bind(branch)
    .bind(code)
    .bind(kind)
    .execute(pool)
    .await
    .expect("location");
    LocationId::from_uuid(id)
}

impl Stock {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let main = [w.main.id];
        let maker_user = w
            .user("maker@example.test", &["catalogue_steward"], &main)
            .await;
        let checker_user = w
            .user("checker@example.test", &["catalogue_steward"], &main)
            .await;
        let (maker, checker) = (
            As {
                w: &w,
                user: &maker_user,
            },
            As {
                w: &w,
                user: &checker_user,
            },
        );
        let mf = maker
            .approved(
                &checker,
                "manufacturers",
                json!({"name": "Synthetic Supplies Ltd"}),
            )
            .await;
        let product = maker
            .approved(
                &checker,
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": "Synthetic Swab"}),
            )
            .await;
        let sku = maker
            .approved(
                &checker,
                "skus",
                json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"}),
            )
            .await;
        let draft_sku = maker
            .create(
                "skus",
                json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "tin"}),
            )
            .await;
        for (unit, numerator, sell, buy) in [("box", 100, false, true), ("strip", 10, true, false)]
        {
            maker
                .approved(
                    &checker,
                    "uoms",
                    json!({"sku_id": sku["id"], "unit_code": unit, "numerator": numerator,
                           "can_sell": sell, "can_purchase": buy}),
                )
                .await;
        }

        let org = w.org.id.as_uuid();
        let (main_id, br_a) = (w.main.id.as_uuid(), w.br_a.id.as_uuid());
        let store = location(&pool, org, main_id, "MAIN.STORE", "store").await;
        let bin = location(&pool, org, main_id, "MAIN.BIN1", "bin").await;
        let transit = location(&pool, org, main_id, "MAIN.TRANSIT", "transit").await;
        let br_a_store = location(&pool, org, br_a, "BR-A.STORE", "store").await;
        let other_org_store = location(
            &pool,
            w.other_org.id.as_uuid(),
            w.other_branch.id.as_uuid(),
            "O.STORE",
            "store",
        )
        .await;

        let clerk = w
            .user("clerk@example.test", &["receiving_clerk"], &main)
            .await;
        let seller = w.user("seller@example.test", &["sales_clerk"], &main).await;
        let verifier = w
            .user("verifier@example.test", &["receiving_verifier"], &main)
            .await;
        let manager = w
            .user("manager@example.test", &["branch_manager"], &main)
            .await;
        let br_a_clerk = w
            .user("bra.clerk@example.test", &["receiving_clerk"], &[w.br_a.id])
            .await;
        let principal = |user: TestUser| {
            let w = &w;
            async move {
                authenticate(
                    &medina_e2e::verifier(),
                    &w.directory,
                    &user.token,
                    Some(w.org.id),
                )
                .await
                .expect("principal")
            }
        };
        Self {
            sku: SkuId::from_uuid(id(&sku)),
            draft_sku: SkuId::from_uuid(id(&draft_sku)),
            store,
            bin,
            transit,
            br_a_store,
            other_org_store,
            clerk: principal(clerk).await,
            seller: principal(seller).await,
            verifier: principal(verifier).await,
            manager: principal(manager).await,
            br_a_clerk: principal(br_a_clerk).await,
            w,
        }
    }

    fn main(&self) -> BranchId {
        self.w.main.id
    }

    fn meta(&self, who: &Principal, key: Option<&str>) -> CommandMeta {
        CommandMeta {
            organization_id: self.w.org.id,
            actor: Actor::User {
                user_id: who.user_id,
                session_id: None,
            },
            request_id: Some("req-test".into()),
            idempotency: key.map(|k| IdempotencyKey {
                key: k.to_owned(),
                request_hash: "a".repeat(64),
            }),
        }
    }

    async fn post(&self, who: &Principal, posting: &NewPosting) -> Result<Posting, AppError> {
        post_stock(&self.w.directory, who, &self.meta(who, None), posting).await
    }

    async fn balance(&self, location: LocationId, batch: BatchId, bucket: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(quantity), 0)::bigint FROM stock_balances
             WHERE location_id = $1 AND batch_id = $2 AND bucket = $3::stock_bucket",
        )
        .bind(location.as_uuid())
        .bind(batch.as_uuid())
        .bind(bucket)
        .fetch_one(&self.w.pool)
        .await
        .expect("balance")
    }

    async fn postings(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM inventory_postings WHERE organization_id = $1")
            .bind(self.w.org.id.as_uuid())
            .fetch_one(&self.w.pool)
            .await
            .expect("count")
    }

    /// Balances that do not match the ledger: none, ever.
    async fn assert_reconciled(&self) {
        let differences: i64 =
            sqlx::query_scalar("SELECT count(*) FROM stock_ledger_differences($1)")
                .bind(self.w.org.id.as_uuid())
                .fetch_one(&self.w.pool)
                .await
                .expect("differences");
        assert_eq!(differences, 0);
    }

    /// Receives `boxes` boxes of `lot` (expiring `expiry`) into MAIN.STORE, available.
    async fn receive(&self, lot_number: &str, expiry: &str, boxes: i64) -> Posting {
        self.post(
            &self.clerk,
            &doc(
                self.main(),
                PostingKind::Receipt,
                vec![line(
                    self.store,
                    self.sku,
                    lot(lot_number, expiry),
                    StockBucket::Available,
                    boxes,
                    "box",
                )],
            ),
        )
        .await
        .expect("receipt")
    }

    fn issue(&self, batch: BatchId, strips: i64) -> NewPosting {
        doc(
            self.main(),
            PostingKind::Issue,
            vec![line(
                self.store,
                self.sku,
                BatchRef::Id(batch),
                StockBucket::Available,
                -strips,
                "strip",
            )],
        )
    }
}

fn lot(number: &str, expiry: &str) -> BatchRef {
    BatchRef::Lot {
        lot_number: LotNumber::parse(number).expect("lot"),
        expiry: Expiry::parse(expiry).expect("expiry"),
        manufactured_on: None,
    }
}

fn line(
    location: LocationId,
    sku: SkuId,
    batch: BatchRef,
    bucket: StockBucket,
    quantity: i64,
    unit: &str,
) -> PostingLine {
    PostingLine {
        location_id: location,
        sku_id: sku,
        batch,
        bucket,
        quantity,
        unit: UnitCode::parse("unit", unit).expect("unit"),
    }
}

fn doc(site: BranchId, kind: PostingKind, lines: Vec<PostingLine>) -> NewPosting {
    let source = match kind {
        PostingKind::Receipt => "goods_receipt",
        PostingKind::Issue => "customer_issue",
        PostingKind::BucketMove => "quality_release",
        _ => "stock_adjustment",
    };
    NewPosting {
        site,
        kind,
        source: PostingSource {
            kind: source.into(),
            id: Uuid::now_v7(),
        },
        reason: matches!(kind, PostingKind::Adjustment).then(|| " count correction ".into()),
        lines,
    }
}

#[track_caller]
fn assert_code<T: std::fmt::Debug>(result: Result<T, AppError>, code: &str, line_text: &str) {
    match result {
        Err(AppError::Precondition { code: got, message }) => {
            assert_eq!(got, code, "{message}");
            assert!(message.contains(line_text), "{message}");
        }
        other => panic!("expected {code}, got {other:?}"),
    }
}

#[track_caller]
fn assert_field<T: std::fmt::Debug>(result: Result<T, AppError>, field: &str) {
    match result {
        Err(AppError::Validation(fields)) => {
            assert!(fields.iter().any(|f| f.field == field), "{fields:?}");
        }
        other => panic!("expected a field error on {field}, got {other:?}"),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn receipts_by_pack_record_the_lot_and_issues_need_a_sale_unit(pool: PgPool) {
    let s = Stock::new(pool).await;
    let first = s.receive("ab-123", "2099-12", 2).await;
    assert_eq!(first.kind, PostingKind::Receipt);
    assert_eq!(first.site_seq, 1);
    let posted = &first.lines[0];
    assert_eq!(
        (
            posted.quantity,
            posted.entered_quantity,
            posted.entered_unit.as_str()
        ),
        (200, 2, "box")
    );
    assert_eq!(
        (posted.factor_numerator, posted.factor_denominator),
        (100, 1)
    );
    assert!(posted.sku_uom_id.is_some());
    // A month-only expiry is the first day of the month.
    assert_eq!(posted.batch.expires_on.to_string(), "2099-12-01");
    assert_eq!(posted.batch.lot_number, "ab-123");
    let batch = posted.batch.id;

    // The same lot, printed differently, is the same batch.
    let second = s.receive("AB-123", "2099-12", 1).await;
    assert_eq!(second.lines[0].batch.id, batch);
    assert_eq!(second.site_seq, 2);
    assert_eq!(s.balance(s.store, batch, "available").await, 300);
    // The same lot with another expiry is refused.
    assert_code(
        s.post(
            &s.clerk,
            &doc(
                s.main(),
                PostingKind::Receipt,
                vec![line(
                    s.store,
                    s.sku,
                    lot("AB-123", "2099-11"),
                    StockBucket::Available,
                    1,
                    "box",
                )],
            ),
        )
        .await,
        "BATCH_MISMATCH",
        "line 1",
    );

    // Boxes are bought, not sold (break-pack off): an issue counts strips.
    let by_box = doc(
        s.main(),
        PostingKind::Issue,
        vec![line(
            s.store,
            s.sku,
            BatchRef::Id(batch),
            StockBucket::Available,
            -1,
            "box",
        )],
    );
    assert!(matches!(
        s.post(&s.seller, &by_box).await,
        Err(AppError::InvalidValue { .. })
    ));
    let sold = s.post(&s.seller, &s.issue(batch, 3)).await.expect("issue");
    assert_eq!(sold.lines[0].quantity, -30);
    assert_eq!(s.balance(s.store, batch, "available").await, 270);
    // A strip is not bought.
    assert!(matches!(
        s.post(
            &s.clerk,
            &doc(
                s.main(),
                PostingKind::Receipt,
                vec![line(
                    s.store,
                    s.sku,
                    BatchRef::Id(batch),
                    StockBucket::Available,
                    1,
                    "strip"
                )]
            ),
        )
        .await,
        Err(AppError::InvalidValue { .. })
    ));

    // An adjustment may count base units; a bucket move keeps the total.
    let counted = s
        .post(
            &s.manager,
            &doc(
                s.main(),
                PostingKind::Adjustment,
                vec![line(
                    s.store,
                    s.sku,
                    BatchRef::Id(batch),
                    StockBucket::Available,
                    -5,
                    "capsule",
                )],
            ),
        )
        .await
        .expect("adjustment");
    assert_eq!(counted.lines[0].sku_uom_id, None);
    assert_eq!(counted.reason.as_deref(), Some("count correction"));
    s.post(
        &s.verifier,
        &doc(
            s.main(),
            PostingKind::BucketMove,
            vec![
                line(
                    s.store,
                    s.sku,
                    BatchRef::Id(batch),
                    StockBucket::Available,
                    -2,
                    "strip",
                ),
                line(
                    s.store,
                    s.sku,
                    BatchRef::Id(batch),
                    StockBucket::Quarantine,
                    20,
                    "capsule",
                ),
            ],
        ),
    )
    .await
    .expect("bucket move");
    assert_eq!(s.balance(s.store, batch, "available").await, 245);
    assert_eq!(s.balance(s.store, batch, "quarantine").await, 20);
    let unbalanced = doc(
        s.main(),
        PostingKind::BucketMove,
        vec![
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Quarantine,
                -2,
                "strip",
            ),
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Available,
                19,
                "capsule",
            ),
        ],
    );
    assert_field(s.post(&s.verifier, &unbalanced).await, "lines");

    // Every posting is audited, and the balances match the ledger.
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE organization_id = $1
           AND action = 'inventory.posting.posted' AND object_type = 'inventory_posting'",
    )
    .bind(s.w.org.id.as_uuid())
    .fetch_one(&s.w.pool)
    .await
    .expect("audit");
    assert_eq!(audited, s.postings().await);
    assert_eq!(audited, 5);
    s.assert_reconciled().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_approved_unexpired_stock_is_received_or_issued(pool: PgPool) {
    let s = Stock::new(pool).await;
    // A draft SKU receives nothing.
    assert_code(
        s.post(
            &s.clerk,
            &doc(
                s.main(),
                PostingKind::Receipt,
                vec![line(
                    s.store,
                    s.draft_sku,
                    lot("D1", "2099-01"),
                    StockBucket::Available,
                    1,
                    "capsule",
                )],
            ),
        )
        .await,
        "UNVERIFIED_SKU",
        "line 1",
    );
    // Expired stock is never made available, even on receipt…
    let expired_lot = || lot("OLD-1", "2020-01-31");
    assert_code(
        s.post(
            &s.clerk,
            &doc(
                s.main(),
                PostingKind::Receipt,
                vec![line(
                    s.store,
                    s.sku,
                    expired_lot(),
                    StockBucket::Available,
                    1,
                    "box",
                )],
            ),
        )
        .await,
        "BATCH_EXPIRED",
        "line 1",
    );
    // …and the refused receipt recorded no batch.
    let batches: i64 =
        sqlx::query_scalar("SELECT count(*) FROM batches WHERE lot_number = 'OLD-1'")
            .fetch_one(&s.w.pool)
            .await
            .expect("batches");
    assert_eq!(batches, 0);
    // It may be received into quarantine, but not released or sold.
    let held = s
        .post(
            &s.clerk,
            &doc(
                s.main(),
                PostingKind::Receipt,
                vec![line(
                    s.store,
                    s.sku,
                    expired_lot(),
                    StockBucket::Quarantine,
                    1,
                    "box",
                )],
            ),
        )
        .await
        .expect("quarantined receipt");
    let batch = held.lines[0].batch.id;
    let release = doc(
        s.main(),
        PostingKind::BucketMove,
        vec![
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Quarantine,
                -10,
                "capsule",
            ),
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Available,
                10,
                "capsule",
            ),
        ],
    );
    assert_code(
        s.post(&s.verifier, &release).await,
        "BATCH_EXPIRED",
        "line 2",
    );
    let to_expired = doc(
        s.main(),
        PostingKind::BucketMove,
        vec![
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Quarantine,
                -10,
                "capsule",
            ),
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Expired,
                10,
                "capsule",
            ),
        ],
    );
    s.post(&s.verifier, &to_expired)
        .await
        .expect("moved to expired");
    // Taking stock that is not there names the line, and posts nothing.
    let fresh = s.receive("NEW-1", "2099-06", 1).await.lines[0].batch.id;
    let before = s.postings().await;
    let too_much = doc(
        s.main(),
        PostingKind::Issue,
        vec![
            line(
                s.store,
                s.sku,
                BatchRef::Id(fresh),
                StockBucket::Available,
                -2,
                "strip",
            ),
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Available,
                -1,
                "strip",
            ),
        ],
    );
    assert_code(
        s.post(&s.seller, &too_much).await,
        "BATCH_EXPIRED",
        "line 2",
    );
    let too_much = doc(
        s.main(),
        PostingKind::Issue,
        vec![
            line(
                s.store,
                s.sku,
                BatchRef::Id(fresh),
                StockBucket::Available,
                -2,
                "strip",
            ),
            line(
                s.bin,
                s.sku,
                BatchRef::Id(fresh),
                StockBucket::Available,
                -1,
                "strip",
            ),
        ],
    );
    assert_code(
        s.post(&s.seller, &too_much).await,
        "INSUFFICIENT_STOCK",
        "line 2: 0 base units",
    );
    assert_code(
        s.post(&s.seller, &s.issue(fresh, 11)).await,
        "INSUFFICIENT_STOCK",
        "line 1: 100",
    );
    assert_eq!(s.postings().await, before);
    assert_eq!(s.balance(s.store, fresh, "available").await, 100);
    // An issue can only name a recorded batch.
    let unknown = doc(
        s.main(),
        PostingKind::Issue,
        vec![line(
            s.store,
            s.sku,
            lot("NEW-1", "2099-06"),
            StockBucket::Available,
            -1,
            "strip",
        )],
    );
    assert_field(s.post(&s.seller, &unknown).await, "lines[0].batch");
    s.assert_reconciled().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn postings_stay_within_the_site_and_organization(pool: PgPool) {
    let s = Stock::new(pool).await;
    let receipt = |location| {
        doc(
            s.main(),
            PostingKind::Receipt,
            vec![line(
                location,
                s.sku,
                lot("S1", "2099-01"),
                StockBucket::Available,
                1,
                "box",
            )],
        )
    };
    // Permission is per kind and per site.
    assert!(matches!(
        s.post(&s.seller, &receipt(s.store)).await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        s.post(&s.br_a_clerk, &receipt(s.store)).await,
        Err(AppError::Forbidden(_))
    ));
    // Every line is in an active, non-transit location of the posting's site.
    assert_field(
        s.post(&s.clerk, &receipt(s.br_a_store)).await,
        "lines[0].location_id",
    );
    assert_field(
        s.post(&s.clerk, &receipt(s.other_org_store)).await,
        "lines[0].location_id",
    );
    assert_field(
        s.post(&s.clerk, &receipt(s.transit)).await,
        "lines[0].location_id",
    );
    sqlx::query("UPDATE locations SET active = false WHERE id = $1")
        .bind(s.bin.as_uuid())
        .execute(&s.w.pool)
        .await
        .expect("deactivate");
    assert_field(
        s.post(&s.clerk, &receipt(s.bin)).await,
        "lines[0].location_id",
    );
    // A batch belongs to its SKU.
    let s1 = s.receive("S0", "2099-01", 1).await.lines[0].batch.id;
    let mut wrong_sku = receipt(s.store);
    wrong_sku.lines[0].sku_id = s.draft_sku;
    wrong_sku.lines[0].batch = BatchRef::Id(s1);
    wrong_sku.lines[0].quantity = -1;
    wrong_sku.lines[0].unit = UnitCode::parse("unit", "capsule").expect("unit");
    wrong_sku.kind = PostingKind::Adjustment;
    wrong_sku.reason = Some("count".into());
    assert_field(s.post(&s.manager, &wrong_sku).await, "lines[0].batch_id");
    // Another organization's site is refused.
    let mut foreign = receipt(s.store);
    foreign.site = s.w.other_branch.id;
    assert!(s.post(&s.clerk, &foreign).await.is_err());
    assert_eq!(s.postings().await, 1);

    // Each site numbers its own postings.
    let main_posting = s.post(&s.clerk, &receipt(s.store)).await.expect("main");
    let br_a = doc(
        s.w.br_a.id,
        PostingKind::Receipt,
        vec![line(
            s.br_a_store,
            s.sku,
            BatchRef::Id(main_posting.lines[0].batch.id),
            StockBucket::Available,
            1,
            "box",
        )],
    );
    let br_a_posting = s.post(&s.br_a_clerk, &br_a).await.expect("br-a");
    assert_eq!((main_posting.site_seq, br_a_posting.site_seq), (2, 1));
    // A posting is read at its site only.
    assert!(
        get_posting(&s.w.directory, &s.clerk, main_posting.id)
            .await
            .is_ok()
    );
    assert!(matches!(
        get_posting(&s.w.directory, &s.br_a_clerk, main_posting.id).await,
        Err(AppError::NotFound(_))
    ));
    s.assert_reconciled().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_document_posts_once_whatever_the_retries(pool: PgPool) {
    let s = Stock::new(pool).await;
    let receipt = doc(
        s.main(),
        PostingKind::Receipt,
        vec![line(
            s.store,
            s.sku,
            lot("R1", "2099-01"),
            StockBucket::Available,
            2,
            "box",
        )],
    );
    let first = s.post(&s.clerk, &receipt).await.expect("first");
    // The same document again (a retry without the key): the same posting.
    let again = s.post(&s.clerk, &receipt).await.expect("again");
    assert_eq!(again, first);
    // The same document with other lines is refused.
    let mut changed = receipt.clone();
    changed.lines[0].quantity = 3;
    assert_code(
        s.post(&s.clerk, &changed).await,
        "SOURCE_ALREADY_POSTED",
        "other lines",
    );
    let mut as_adjustment = receipt.clone();
    as_adjustment.kind = PostingKind::Adjustment;
    as_adjustment.reason = Some("count correction".into());
    assert_code(
        s.post(&s.manager, &as_adjustment).await,
        "SOURCE_ALREADY_POSTED",
        "other lines",
    );
    let mut new_lot = receipt.clone();
    new_lot.lines[0].batch = lot("R2", "2099-01");
    assert_code(
        s.post(&s.clerk, &new_lot).await,
        "SOURCE_ALREADY_POSTED",
        "other lines",
    );
    let r2: i64 = sqlx::query_scalar("SELECT count(*) FROM batches WHERE lot_number = 'R2'")
        .fetch_one(&s.w.pool)
        .await
        .expect("batches");
    assert_eq!(r2, 0, "a refused retry records no lot");

    // An idempotency key replays its result.
    let other = doc(
        s.main(),
        PostingKind::Receipt,
        vec![line(
            s.store,
            s.sku,
            lot("R1", "2099-01"),
            StockBucket::Available,
            1,
            "box",
        )],
    );
    let meta = s.meta(&s.clerk, Some("key-1"));
    let keyed = post_stock(&s.w.directory, &s.clerk, &meta, &other)
        .await
        .expect("keyed");
    // (The stored result is replayed without posting, whatever the request: the API checks
    // the body against the key's hash before this.)
    let mut next = other.clone();
    next.source.id = Uuid::now_v7();
    let replayed = post_stock(&s.w.directory, &s.clerk, &meta, &next)
        .await
        .expect("replayed");
    assert_eq!(replayed, keyed);
    assert_eq!(s.postings().await, 2);
    assert_eq!(
        s.balance(s.store, first.lines[0].batch.id, "available")
            .await,
        300
    );
    s.assert_reconciled().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_posting_is_reversed_once_with_a_reason(pool: PgPool) {
    let s = Stock::new(pool).await;
    let receipt = s.receive("V1", "2099-01", 1).await;
    let batch = receipt.lines[0].batch.id;
    let sale = s.post(&s.seller, &s.issue(batch, 4)).await.expect("sale");

    // Only an adjuster at the site reverses, with a reason.
    let reverse = |who: &Principal, posting, reason: &str| {
        let meta = s.meta(who, None);
        let store = &s.w.directory;
        let who = who.clone();
        let reason = reason.to_owned();
        async move { reverse_posting(store, &who, &meta, posting, &reason).await }
    };
    assert!(matches!(
        reverse(&s.seller, sale.id, "wrong item").await,
        Err(AppError::Forbidden(_))
    ));
    assert!(matches!(
        reverse(&s.br_a_clerk, sale.id, "wrong item").await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        reverse(&s.manager, sale.id, "  ").await,
        Err(AppError::Validation(_))
    ));

    // Reversing the receipt would take back stock already sold.
    assert_code(
        reverse(&s.manager, receipt.id, "keyed twice").await,
        "INSUFFICIENT_STOCK",
        "line 1: 60",
    );
    let undone = reverse(&s.manager, sale.id, " wrong item ")
        .await
        .expect("reversal");
    assert_eq!(undone.kind, PostingKind::Reversal);
    assert_eq!(undone.reverses, Some(sale.id));
    assert_eq!(undone.reason.as_deref(), Some("wrong item"));
    let (from, to) = (&sale.lines[0], &undone.lines[0]);
    assert_eq!(to.quantity, -from.quantity);
    assert_eq!(
        (
            to.entered_quantity,
            to.entered_unit.as_str(),
            to.sku_uom_id,
            to.factor_numerator
        ),
        (
            from.entered_quantity,
            from.entered_unit.as_str(),
            from.sku_uom_id,
            from.factor_numerator
        )
    );
    assert_eq!(s.balance(s.store, batch, "available").await, 100);

    assert_code(
        reverse(&s.manager, sale.id, "again").await,
        "ALREADY_REVERSED",
        "already reversed",
    );
    assert!(matches!(
        reverse(&s.manager, undone.id, "undo").await,
        Err(AppError::InvalidState(_))
    ));
    assert!(matches!(
        reverse(&s.manager, PostingId::new(), "none").await,
        Err(AppError::NotFound(_))
    ));
    // Two reversals of one posting at once: one is made, the other is told it is done.
    let second_sale = s.post(&s.seller, &s.issue(batch, 1)).await.expect("sale");
    let (one, two) = tokio::join!(
        reverse(&s.manager, second_sale.id, "first"),
        reverse(&s.manager, second_sale.id, "second")
    );
    let (done, refused) = if one.is_ok() { (one, two) } else { (two, one) };
    done.expect("one reversal");
    assert_code(refused, "ALREADY_REVERSED", "already reversed");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'inventory.posting.reversed' AND object_id = $1",
    )
    .bind(undone.id.as_uuid())
    .fetch_one(&s.w.pool)
    .await
    .expect("audit");
    assert_eq!(audited, 1);
    s.assert_reconciled().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_sales_never_take_more_than_there_is(pool: PgPool) {
    let s = Arc::new(Stock::new(pool).await);
    let batch = s.receive("C1", "2099-01", 5).await.lines[0].batch.id;
    // 500 capsules; twelve sales of 5 strips (50) at once: ten succeed.
    let mut tasks = Vec::new();
    for _ in 0..12 {
        let s = Arc::clone(&s);
        tasks.push(tokio::spawn(async move {
            s.post(&s.seller, &s.issue(batch, 5)).await
        }));
    }
    let mut sold = 0;
    for task in tasks {
        match task.await.expect("task") {
            Ok(_) => sold += 1,
            Err(e) => assert_code::<()>(Err(e), "INSUFFICIENT_STOCK", "line 1"),
        }
    }
    assert_eq!(sold, 10);
    assert_eq!(s.balance(s.store, batch, "available").await, 0);
    // Numbered without gaps.
    let seqs: Vec<i64> = sqlx::query_scalar(
        "SELECT site_seq FROM inventory_postings WHERE branch_id = $1 ORDER BY site_seq",
    )
    .bind(s.main().as_uuid())
    .fetch_all(&s.w.pool)
    .await
    .expect("seqs");
    assert_eq!(seqs, (1..=11).collect::<Vec<_>>());

    // Two first receipts of the same new lot at once record one batch.
    let receipts: Vec<_> = (0..2)
        .map(|_| {
            let s = Arc::clone(&s);
            tokio::spawn(async move { s.receive("C2", "2099-02", 1).await })
        })
        .collect();
    let mut ids = Vec::new();
    for task in receipts {
        ids.push(task.await.expect("task").lines[0].batch.id);
    }
    assert_eq!(ids[0], ids[1]);
    s.assert_reconciled().await;
}
