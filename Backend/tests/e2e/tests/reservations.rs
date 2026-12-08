//! Stock reservations against Postgres (slice 2 step 1, ADR 0015): FEFO allocation, partial
//! reservations, release and consumption, holds that expire (BD-08), postings refused when
//! they would take reserved stock, concurrency, a random sequence that never over-reserves,
//! and the availability every stock screen shows.
//!
//! Fixtures are synthetic ("Synthetic Reserve"); pack sizes are test values.

use std::sync::Arc;
use std::time::Duration;

use axum::http::StatusCode;
use medina_application::AppError;
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::{Principal, authenticate};
use medina_application::inventory::post_stock;
use medina_application::jobs::{JobRunner, RunnerConfig, TickOutcome};
use medina_application::ports::inventory::{
    BatchRef, NewPosting, Posting, PostingLine, PostingSource,
};
use medina_application::ports::reservations::{
    LineReservation, ReservationSource, ReservationStore, ReserveLine, ReserveRequest,
    SALES_ORDER_SOURCE,
};
use medina_application::reservations::{
    RESERVATION_EXPIRY_JOB, ReservationExpiryHandler, consume_reservation, extend_reservations,
    release_reservations, reserve_stock, site_availability,
};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::reservations::{
    AWAITING_APPROVAL_HOLD, ReservationHold, ReservationStatus,
};
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{BatchId, BranchId, LocationId, SkuId};
use medina_e2e::*;
use medina_infrastructure::postgres::jobs::PgJobQueue;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

struct Shop {
    w: World,
    /// Counted in capsules: bought by the box of 100, sold by the strip of 10.
    sku: SkuId,
    store: LocationId,
    bin: LocationId,
    /// receiving_clerk at MAIN.
    clerk: Principal,
    /// sales_clerk at MAIN: confirms orders (reserves) and issues.
    seller: Principal,
    /// branch_manager at MAIN: adjustments; reads every stock screen.
    manager: Principal,
    manager_user: TestUser,
    /// receiving_verifier at MAIN: quality release (bucket moves).
    verifier: Principal,
    /// sales_clerk at BR-A only.
    br_a_seller: Principal,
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

impl Shop {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let (sku, _) = Catalogue::new(&w)
            .await
            .boxed_sku("Synthetic Reserve")
            .await;
        let org = w.org.id.as_uuid();
        let main = w.main.id.as_uuid();
        let store = location(&pool, org, main, "MAIN.A-STORE", "store").await;
        let bin = location(&pool, org, main, "MAIN.B-BIN", "bin").await;
        let at_main = [w.main.id];
        let principal = |user: &TestUser| {
            let w = &w;
            let token = user.token.clone();
            async move {
                authenticate(&verifier(), &w.directory, &token, Some(w.org.id))
                    .await
                    .expect("principal")
            }
        };
        let clerk = w
            .user("clerk@example.test", &["receiving_clerk"], &at_main)
            .await;
        let seller = w
            .user("seller@example.test", &["sales_clerk"], &at_main)
            .await;
        let manager = w
            .user("manager@example.test", &["branch_manager"], &at_main)
            .await;
        let verifier_user = w
            .user("verifier@example.test", &["receiving_verifier"], &at_main)
            .await;
        let br_a_seller = w
            .user("bra.seller@example.test", &["sales_clerk"], &[w.br_a.id])
            .await;
        Self {
            sku: SkuId::from_uuid(sku),
            store,
            bin,
            clerk: principal(&clerk).await,
            seller: principal(&seller).await,
            manager: principal(&manager).await,
            manager_user: manager,
            verifier: principal(&verifier_user).await,
            br_a_seller: principal(&br_a_seller).await,
            w,
        }
    }

    fn main(&self) -> BranchId {
        self.w.main.id
    }

    fn meta(&self, who: &Principal) -> CommandMeta {
        CommandMeta {
            organization_id: self.w.org.id,
            actor: Actor::User {
                user_id: who.user_id,
                session_id: None,
            },
            request_id: Some("req-test".into()),
            idempotency: None,
        }
    }

    async fn post(&self, who: &Principal, posting: &NewPosting) -> Result<Posting, AppError> {
        post_stock(&self.w.directory, who, &self.meta(who), posting).await
    }

    /// Receives `boxes` boxes of `lot` (expiring `expiry`) at `location`, available.
    async fn receive(&self, location: LocationId, lot: &str, expiry: &str, boxes: i64) -> BatchId {
        self.receive_into(location, lot, expiry, StockBucket::Available, boxes)
            .await
    }

    async fn receive_into(
        &self,
        location: LocationId,
        lot: &str,
        expiry: &str,
        bucket: StockBucket,
        boxes: i64,
    ) -> BatchId {
        let posting = doc(
            self.main(),
            PostingKind::Receipt,
            vec![line(
                location,
                self.sku,
                BatchRef::Lot {
                    lot_number: LotNumber::parse(lot).expect("lot"),
                    expiry: Expiry::parse(expiry).expect("expiry"),
                    manufactured_on: None,
                },
                bucket,
                boxes,
                "box",
            )],
        );
        self.post(&self.clerk, &posting)
            .await
            .expect("receipt")
            .lines[0]
            .batch
            .id
    }

    fn issue(&self, location: LocationId, batch: BatchId, strips: i64) -> NewPosting {
        doc(
            self.main(),
            PostingKind::Issue,
            vec![line(
                location,
                self.sku,
                BatchRef::Id(batch),
                StockBucket::Available,
                -strips,
                "strip",
            )],
        )
    }

    fn order() -> ReservationSource {
        ReservationSource {
            kind: SALES_ORDER_SOURCE.into(),
            id: Uuid::now_v7(),
        }
    }

    async fn reserve(
        &self,
        source: &ReservationSource,
        capsules: i64,
        hold: ReservationHold,
    ) -> Result<LineReservation, AppError> {
        let request = ReserveRequest {
            site: self.main(),
            source: source.clone(),
            lines: vec![ReserveLine {
                line: 1,
                sku: self.sku,
                base_quantity: capsules,
            }],
            hold,
        };
        reserve_stock(
            &self.w.directory,
            &self.seller,
            &self.meta(&self.seller),
            &request,
        )
        .await
        .map(|mut lines| lines.remove(0))
    }

    /// (available, reserved, available to promise) of the SKU at MAIN.
    async fn atp(&self) -> (i64, i64, i64) {
        let found = site_availability(&self.w.directory, &self.seller, self.main(), &[self.sku])
            .await
            .expect("availability");
        let a = &found[&self.sku];
        (a.available, a.reserved, a.available_to_promise)
    }

    async fn balance(&self, location: LocationId, batch: BatchId) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(quantity), 0)::bigint FROM stock_balances
             WHERE location_id = $1 AND batch_id = $2 AND bucket = 'available'",
        )
        .bind(location.as_uuid())
        .bind(batch.as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("balance")
    }

    /// Balances whose active claims exceed what they hold: none, ever.
    async fn over_reserved(&self) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM stock_reserved r
             LEFT JOIN stock_balances b
                    ON b.organization_id = r.organization_id AND b.location_id = r.location_id
                   AND b.sku_id = r.sku_id AND b.batch_id = r.batch_id AND b.bucket = 'available'
             WHERE r.reserved > COALESCE(b.quantity, 0)",
        )
        .fetch_one(&self.w.pool)
        .await
        .expect("over reserved")
    }

    async fn set_zone(&self, zone: &str) {
        sqlx::query("UPDATE branches SET timezone = $1 WHERE id = $2")
            .bind(zone)
            .bind(self.main().as_uuid())
            .execute(&self.w.pool)
            .await
            .expect("time zone");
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
        reason: matches!(kind, PostingKind::Adjustment | PostingKind::BucketMove)
            .then(|| "count correction".into()),
        lines,
    }
}

#[track_caller]
fn assert_code<T: std::fmt::Debug>(result: Result<T, AppError>, code: &str) {
    match result {
        Err(AppError::Precondition { code: got, message }) => assert_eq!(got, code, "{message}"),
        other => panic!("expected {code}, got {other:?}"),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn earliest_expiry_first_partial_lines_and_exact_release(pool: PgPool) {
    let s = Shop::new(pool).await;
    let june = s.receive(s.store, "SYN-JUN", "2099-06", 2).await;
    let march = s.receive(s.bin, "SYN-MAR", "2099-03", 1).await;
    assert_eq!(s.atp().await, (300, 0, 300));

    // 250 capsules: the March lot first (100), then 150 of the June lot.
    let first = Shop::order();
    let got = s
        .reserve(&first, 250, ReservationHold::UntilReleased)
        .await
        .expect("reserve");
    assert_eq!((got.requested, got.reserved, got.short), (250, 250, 0));
    let slices: Vec<(BatchId, LocationId, i64)> = got
        .reservations
        .iter()
        .map(|r| (r.batch_id, r.location_id, r.base_quantity))
        .collect();
    assert_eq!(slices, vec![(march, s.bin, 100), (june, s.store, 150)]);
    assert!(got.reservations.iter().all(|r| r.expires_at.is_none()));
    assert_eq!(s.atp().await, (300, 250, 50));

    // A second order wants 80: 50 are reserved, 30 short. Partial is allowed.
    let second = Shop::order();
    let got = s
        .reserve(&second, 80, ReservationHold::UntilReleased)
        .await
        .expect("partial");
    assert_eq!((got.reserved, got.short), (50, 30));
    assert_eq!(s.atp().await, (300, 300, 0));
    // A third gets nothing, and nothing is written for it.
    let third = Shop::order();
    let got = s
        .reserve(&third, 10, ReservationHold::UntilReleased)
        .await
        .expect("nothing");
    assert_eq!((got.reserved, got.short), (0, 10));
    assert!(got.reservations.is_empty());

    // Releasing the first order gives back exactly its 250.
    let released = release_reservations(
        &s.w.directory,
        &s.seller,
        &s.meta(&s.seller),
        &first,
        None,
        "customer cancelled",
    )
    .await
    .expect("release");
    assert_eq!(released.iter().map(|r| r.open_before()).sum::<i64>(), 250);
    assert!(
        released
            .iter()
            .all(|r| r.status == ReservationStatus::Released
                && r.release_reason.as_deref() == Some("customer cancelled"))
    );
    assert_eq!(s.atp().await, (300, 50, 250));
    // Releasing again changes nothing.
    let again = release_reservations(
        &s.w.directory,
        &s.seller,
        &s.meta(&s.seller),
        &first,
        None,
        "customer cancelled",
    )
    .await
    .expect("release again");
    assert!(again.is_empty());
    assert_eq!(s.atp().await, (300, 50, 250));

    // A reason is required; a seller at another branch cannot touch MAIN's reservations.
    assert!(matches!(
        release_reservations(
            &s.w.directory,
            &s.seller,
            &s.meta(&s.seller),
            &second,
            None,
            " "
        )
        .await,
        Err(AppError::Validation(_))
    ));
    assert!(matches!(
        release_reservations(
            &s.w.directory,
            &s.br_a_seller,
            &s.meta(&s.br_a_seller),
            &second,
            None,
            "not mine"
        )
        .await,
        Err(AppError::Forbidden(_))
    ));
    let elsewhere = ReserveRequest {
        site: s.main(),
        source: Shop::order(),
        lines: vec![ReserveLine {
            line: 1,
            sku: s.sku,
            base_quantity: 10,
        }],
        hold: ReservationHold::UntilReleased,
    };
    assert!(matches!(
        reserve_stock(
            &s.w.directory,
            &s.br_a_seller,
            &s.meta(&s.br_a_seller),
            &elsewhere
        )
        .await,
        Err(AppError::NotFound(_))
    ));

    // Audited: reserved three times (the empty one too), released once.
    let audited: Vec<(String, i64)> = sqlx::query_as(
        "SELECT action, count(*) FROM audit_events
         WHERE action LIKE 'inventory.reservation.%' GROUP BY action ORDER BY action",
    )
    .fetch_all(&s.w.pool)
    .await
    .expect("audit");
    assert_eq!(
        audited,
        vec![
            ("inventory.reservation.released".into(), 1),
            ("inventory.reservation.reserved".into(), 3),
        ]
    );
}

trait OpenBefore {
    fn open_before(&self) -> i64;
}

impl OpenBefore for medina_application::ports::reservations::Reservation {
    /// What a just-closed reservation held.
    fn open_before(&self) -> i64 {
        self.base_quantity - self.consumed_quantity
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_available_stock_of_usable_batches_is_reserved(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    // MAIN keeps the latest time zone on earth, so a lot expiring "tomorrow" there is usable.
    s.set_zone("Pacific/Pago_Pago").await;
    let tomorrow: String =
        sqlx::query_scalar("SELECT ((now() AT TIME ZONE 'Pacific/Pago_Pago')::date + 1)::text")
            .fetch_one(&pool)
            .await
            .expect("date");
    let soon = s.receive(s.store, "SYN-SOON", &tomorrow, 1).await;
    let good = s.receive(s.store, "SYN-GOOD", "2099-12", 1).await;
    s.receive_into(s.store, "SYN-Q", "2099-01", StockBucket::Quarantine, 5)
        .await;

    // The soon-to-expire lot goes first; quarantine is never reserved.
    let order = Shop::order();
    let got = s
        .reserve(&order, 150, ReservationHold::UntilReleased)
        .await
        .expect("reserve");
    let slices: Vec<(BatchId, i64)> = got
        .reservations
        .iter()
        .map(|r| (r.batch_id, r.base_quantity))
        .collect();
    assert_eq!(slices, vec![(soon, 100), (good, 50)]);

    // A day later at MAIN's clock the soon lot has expired: it is not sellable, its claim
    // holds nothing, and it is never reserved again.
    s.set_zone("Pacific/Kiritimati").await;
    assert_eq!(s.atp().await, (100, 50, 50));
    let more = s
        .reserve(&Shop::order(), 100, ReservationHold::UntilReleased)
        .await
        .expect("reserve");
    assert_eq!((more.reserved, more.short), (50, 50));
    assert!(more.reservations.iter().all(|r| r.batch_id == good));
    // The expired lot can be moved out of `available` although it was claimed.
    let to_expired = doc(
        s.main(),
        PostingKind::BucketMove,
        vec![
            line(
                s.store,
                s.sku,
                BatchRef::Id(soon),
                StockBucket::Available,
                -1,
                "box",
            ),
            line(
                s.store,
                s.sku,
                BatchRef::Id(soon),
                StockBucket::Expired,
                1,
                "box",
            ),
        ],
    );
    s.post(&s.verifier, &to_expired).await.expect("moved");

    // The database refuses a claim on an expired batch or a transit location, whoever writes it.
    let transit = location(
        &pool,
        s.w.org.id.as_uuid(),
        s.main().as_uuid(),
        "MAIN.TRANSIT",
        "transit",
    )
    .await;
    for (loc, batch) in [(s.store, soon), (transit, good)] {
        let refused = sqlx::query(
            "INSERT INTO stock_reservations (id, organization_id, branch_id, location_id, sku_id,
                 batch_id, base_quantity, source_kind, source_id, source_line, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, 1, 'sales_order', $7, 1, $8)",
        )
        .bind(Uuid::now_v7())
        .bind(s.w.org.id.as_uuid())
        .bind(s.main().as_uuid())
        .bind(loc.as_uuid())
        .bind(s.sku.as_uuid())
        .bind(batch.as_uuid())
        .bind(Uuid::now_v7())
        .bind(s.seller.user_id.as_uuid())
        .execute(&pool)
        .await
        .expect_err("refused");
        let constraint = refused
            .as_database_error()
            .and_then(|e| e.constraint())
            .map(str::to_owned);
        assert_eq!(constraint.as_deref(), Some("stock_reservations_rules"));
    }
    // Nor more than the balance holds.
    let over = sqlx::query(
        "INSERT INTO stock_reservations (id, organization_id, branch_id, location_id, sku_id,
             batch_id, base_quantity, source_kind, source_id, source_line, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, 1, 'sales_order', $7, 1, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(s.w.org.id.as_uuid())
    .bind(s.main().as_uuid())
    .bind(s.store.as_uuid())
    .bind(s.sku.as_uuid())
    .bind(good.as_uuid())
    .bind(Uuid::now_v7())
    .bind(s.seller.user_id.as_uuid())
    .execute(&pool)
    .await
    .expect_err("over");
    assert_eq!(
        over.as_database_error().and_then(|e| e.constraint()),
        Some("stock_reservations_within_available")
    );
    // A closed reservation is history.
    let closed = sqlx::query(
        "UPDATE stock_reservations SET status = 'released', released_at = now(),
             release_reason = 'x'
         WHERE source_id = $1",
    )
    .bind(order.id)
    .execute(&pool)
    .await
    .expect("release by hand");
    assert_eq!(closed.rows_affected(), 2);
    let changed =
        sqlx::query("UPDATE stock_reservations SET status = 'active', released_at = NULL")
            .execute(&pool)
            .await
            .expect_err("fixed");
    assert_eq!(
        changed.as_database_error().and_then(|e| e.constraint()),
        Some("stock_reservations_fixed")
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn postings_never_take_reserved_stock(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    let batch = s.receive(s.store, "SYN-R", "2099-12", 5).await;
    let order = Shop::order();
    s.reserve(&order, 450, ReservationHold::UntilReleased)
        .await
        .expect("reserve");

    // An issue of 10 strips (100) would leave 400 for 450 reserved.
    assert_code(
        s.post(&s.seller, &s.issue(s.store, batch, 10)).await,
        "STOCK_RESERVED",
    );
    // 5 strips leave exactly what is reserved.
    s.post(&s.seller, &s.issue(s.store, batch, 5))
        .await
        .expect("free stock");
    // An adjustment down, and a move to quarantine, are refused the same way.
    let down = doc(
        s.main(),
        PostingKind::Adjustment,
        vec![line(
            s.store,
            s.sku,
            BatchRef::Id(batch),
            StockBucket::Available,
            -1,
            "strip",
        )],
    );
    assert_code(s.post(&s.manager, &down).await, "STOCK_RESERVED");
    let hold = doc(
        s.main(),
        PostingKind::BucketMove,
        vec![
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Available,
                -1,
                "strip",
            ),
            line(
                s.store,
                s.sku,
                BatchRef::Id(batch),
                StockBucket::Quarantine,
                1,
                "strip",
            ),
        ],
    );
    assert_code(s.post(&s.verifier, &hold).await, "STOCK_RESERVED");
    // The database refuses it as well, for a writer that skips the service.
    let mut tx = pool.begin().await.expect("tx");
    let posting = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO inventory_postings (id, organization_id, branch_id, kind, source_type,
             source_id, posted_by)
         VALUES ($1, $2, $3, 'issue', 'customer_issue', $4, $5)",
    )
    .bind(posting)
    .bind(s.w.org.id.as_uuid())
    .bind(s.main().as_uuid())
    .bind(Uuid::now_v7())
    .bind(s.seller.user_id.as_uuid())
    .execute(&mut *tx)
    .await
    .expect("posting");
    let refused = sqlx::query(
        "INSERT INTO inventory_entries (posting_id, line_no, organization_id, branch_id,
             location_id, sku_id, batch_id, bucket, quantity, entered_quantity, entered_unit,
             factor_numerator, factor_denominator)
         VALUES ($1, 1, $2, $3, $4, $5, $6, 'available', -1, 1, 'capsule', 1, 1)",
    )
    .bind(posting)
    .bind(s.w.org.id.as_uuid())
    .bind(s.main().as_uuid())
    .bind(s.store.as_uuid())
    .bind(s.sku.as_uuid())
    .bind(batch.as_uuid())
    .execute(&mut *tx)
    .await
    .expect_err("refused");
    assert_eq!(
        refused.as_database_error().and_then(|e| e.constraint()),
        Some("stock_reserved")
    );
    drop(tx);

    // Once released, the stock moves again.
    release_reservations(
        &s.w.directory,
        &s.seller,
        &s.meta(&s.seller),
        &order,
        Some(1),
        "order cancelled",
    )
    .await
    .expect("release");
    s.post(&s.manager, &down).await.expect("adjusted");
    assert_eq!(s.balance(s.store, batch).await, 440);
}

#[sqlx::test(migrations = "../../migrations")]
async fn picking_consumes_the_claim_before_the_issue(pool: PgPool) {
    let s = Shop::new(pool).await;
    let batch = s.receive(s.store, "SYN-P", "2099-12", 5).await;
    let order = Shop::order();
    s.reserve(&order, 500, ReservationHold::UntilReleased)
        .await
        .expect("reserve");
    // Without consuming, the issue is refused.
    assert_code(
        s.post(&s.seller, &s.issue(s.store, batch, 15)).await,
        "STOCK_RESERVED",
    );
    // Consume 150 of the line's claim, then issue them.
    let consumed = consume_reservation(
        &s.w.directory,
        &s.seller,
        &s.meta(&s.seller),
        &order,
        1,
        s.store,
        batch,
        150,
    )
    .await
    .expect("consume");
    assert_eq!(consumed[0].consumed_quantity, 150);
    assert_eq!(consumed[0].status, ReservationStatus::Active);
    s.post(&s.seller, &s.issue(s.store, batch, 15))
        .await
        .expect("issue");
    assert_eq!(s.atp().await, (350, 350, 0));
    // More than the line holds is refused; all of it closes the claim.
    assert_code(
        consume_reservation(
            &s.w.directory,
            &s.seller,
            &s.meta(&s.seller),
            &order,
            1,
            s.store,
            batch,
            351,
        )
        .await,
        "RESERVATION_SHORT",
    );
    let all = consume_reservation(
        &s.w.directory,
        &s.seller,
        &s.meta(&s.seller),
        &order,
        1,
        s.store,
        batch,
        350,
    )
    .await
    .expect("consume all");
    assert_eq!(all[0].status, ReservationStatus::Consumed);
    assert!(all[0].released_at.is_some());
    assert_eq!(s.atp().await, (350, 0, 350));
}

#[sqlx::test(migrations = "../../migrations")]
async fn holds_awaiting_approval_expire_through_the_job(pool: PgPool) {
    let s = Shop::new(pool.clone()).await;
    s.receive(s.store, "SYN-E", "2099-12", 2).await;
    let waiting = Shop::order();
    let until = OffsetDateTime::now_utc() + AWAITING_APPROVAL_HOLD;
    let got = s
        .reserve(&waiting, 120, ReservationHold::Until(until))
        .await
        .expect("reserve");
    assert!(got.reservations.iter().all(|r| r.expires_at.is_some()));
    let confirmed = Shop::order();
    s.reserve(&confirmed, 30, ReservationHold::UntilReleased)
        .await
        .expect("reserve");
    assert_eq!(s.atp().await, (200, 150, 50));

    // The job is queued for the end of the hold.
    let (kind, run_after): (String, OffsetDateTime) =
        sqlx::query_as("SELECT kind, run_after FROM jobs WHERE payload->>'source_id' = $1")
            .bind(waiting.id.to_string())
            .fetch_one(&pool)
            .await
            .expect("job");
    assert_eq!(kind, RESERVATION_EXPIRY_JOB);
    assert!((run_after - until).abs() < time::Duration::milliseconds(1));

    // Extending moves the hold and queues another run; the first run finds nothing due.
    let later = until + time::Duration::hours(2);
    let extended = extend_reservations(
        &s.w.directory,
        &s.seller,
        &s.meta(&s.seller),
        &waiting,
        ReservationHold::Until(later),
    )
    .await
    .expect("extend");
    assert_eq!(extended.len(), got.reservations.len());
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE kind = $1")
        .bind(RESERVATION_EXPIRY_JOB)
        .fetch_one(&pool)
        .await
        .expect("jobs");
    assert_eq!(jobs, 2);

    let runner = JobRunner::new(
        PgJobQueue::new(pool.clone()),
        RunnerConfig {
            worker_id: "test-worker".into(),
            lease: Duration::from_secs(30),
            heartbeat: Duration::from_secs(10),
            retry: Default::default(),
        },
    )
    .register(ReservationExpiryHandler::new(s.w.directory.clone()));
    // Not due yet: nothing to claim.
    assert_eq!(runner.tick().await.expect("tick"), TickOutcome::Idle);
    // The clock passes the first run time: it runs and expires nothing (the hold moved on).
    sqlx::query("UPDATE jobs SET run_after = now() - interval '1 second' WHERE run_after < $1")
        .bind(later)
        .execute(&pool)
        .await
        .expect("first due");
    assert!(matches!(
        runner.tick().await.expect("tick"),
        TickOutcome::Succeeded(_)
    ));
    assert_eq!(s.atp().await, (200, 150, 50));

    // The hold runs out: the second run expires the waiting order's claims, not the confirmed.
    sqlx::query("UPDATE stock_reservations SET expires_at = now() WHERE source_id = $1")
        .bind(waiting.id)
        .execute(&pool)
        .await
        .expect("hold ends");
    sqlx::query("UPDATE jobs SET run_after = now() WHERE status = 'queued'")
        .execute(&pool)
        .await
        .expect("second due");
    assert!(matches!(
        runner.tick().await.expect("tick"),
        TickOutcome::Succeeded(_)
    ));
    assert_eq!(s.atp().await, (200, 30, 170));
    let held =
        s.w.directory
            .source_reservations(s.w.org.id, &waiting)
            .await
            .expect("read");
    assert!(held.iter().all(|r| r.status == ReservationStatus::Expired
        && r.released_by.is_none()
        && r.release_reason.as_deref() == Some("the hold ran out")));
    let audit: (String, Option<String>) = sqlx::query_as(
        "SELECT actor_type::text, actor_label FROM audit_events
         WHERE action = 'inventory.reservation.expired' AND object_id = $1",
    )
    .bind(waiting.id)
    .fetch_one(&pool)
    .await
    .expect("audited once");
    assert_eq!(audit.0, "service");
    // Running again is safe: nothing left to expire.
    assert!(s.w.directory.expire_due().await.expect("again").is_empty());
    // An expired claim cannot be extended back to life.
    let none = extend_reservations(
        &s.w.directory,
        &s.seller,
        &s.meta(&s.seller),
        &waiting,
        ReservationHold::UntilReleased,
    )
    .await
    .expect("extend nothing");
    assert!(none.is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_reservations_never_promise_more_than_there_is(pool: PgPool) {
    let s = Arc::new(Shop::new(pool).await);
    let batch = s.receive(s.store, "SYN-C", "2099-12", 5).await;
    // Two agents want the last 300 of 500 each at the same moment: one gets 300, the other 200.
    let mut tasks = Vec::new();
    for _ in 0..2 {
        let s = Arc::clone(&s);
        tasks.push(tokio::spawn(async move {
            s.reserve(&Shop::order(), 300, ReservationHold::UntilReleased)
                .await
        }));
    }
    let mut got: Vec<(i64, i64)> = Vec::new();
    for t in tasks {
        let line = t.await.expect("task").expect("reserve");
        got.push((line.reserved, line.short));
    }
    got.sort_unstable();
    assert_eq!(got, vec![(200, 100), (300, 0)]);
    assert_eq!(s.atp().await, (500, 500, 0));

    // Reservations and issues racing for the same stock: never more than there is.
    sqlx::query(
        "UPDATE stock_reservations SET status = 'released', released_at = now(),
             release_reason = 'reset'",
    )
    .execute(&s.w.pool)
    .await
    .expect("reset");
    let mut tasks = Vec::new();
    for i in 0..12 {
        let s = Arc::clone(&s);
        tasks.push(tokio::spawn(async move {
            if i % 2 == 0 {
                s.reserve(&Shop::order(), 100, ReservationHold::UntilReleased)
                    .await
                    .map(|l| (0, l.reserved))
            } else {
                s.post(&s.seller, &s.issue(s.store, batch, 10))
                    .await
                    .map(|_| (100, 0))
            }
        }));
    }
    let (mut issued, mut reserved) = (0, 0);
    for t in tasks {
        match t.await.expect("task") {
            Ok((i, r)) => {
                issued += i;
                reserved += r;
            }
            Err(AppError::Precondition { code, .. }) => {
                assert!(
                    matches!(code, "STOCK_RESERVED" | "INSUFFICIENT_STOCK"),
                    "{code}"
                );
            }
            Err(e) => panic!("{e:?}"),
        }
    }
    assert_eq!(issued + reserved, 500);
    assert_eq!(s.over_reserved().await, 0);
    assert_eq!(s.atp().await, (500 - issued, reserved, 0));
}

#[sqlx::test(migrations = "../../migrations")]
async fn random_reserves_releases_and_issues_keep_claims_within_stock(pool: PgPool) {
    let s = Shop::new(pool).await;
    let lots = [
        (s.store, s.receive(s.store, "SYN-X1", "2099-03", 3).await),
        (s.bin, s.receive(s.bin, "SYN-X2", "2099-06", 2).await),
        (s.store, s.receive(s.store, "SYN-X3", "2099-09", 1).await),
    ];
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let mut open: Vec<ReservationSource> = Vec::new();
    for _ in 0..60 {
        match next(3) {
            0 => {
                let order = Shop::order();
                let want = 1 + i64::try_from(next(150)).unwrap_or(0);
                let got = s
                    .reserve(&order, want, ReservationHold::UntilReleased)
                    .await
                    .expect("reserve");
                assert_eq!(got.reserved + got.short, want);
                open.push(order);
            }
            1 if !open.is_empty() => {
                let i = usize::try_from(next(open.len() as u64)).unwrap_or(0);
                let order = open.swap_remove(i);
                release_reservations(
                    &s.w.directory,
                    &s.seller,
                    &s.meta(&s.seller),
                    &order,
                    None,
                    "random release",
                )
                .await
                .expect("release");
            }
            _ => {
                let (loc, batch) = lots[usize::try_from(next(3)).unwrap_or(0)];
                let strips = 1 + i64::try_from(next(5)).unwrap_or(0);
                match s.post(&s.seller, &s.issue(loc, batch, strips)).await {
                    Ok(_) => {}
                    Err(AppError::Precondition { code, .. }) => {
                        assert!(matches!(code, "STOCK_RESERVED" | "INSUFFICIENT_STOCK"));
                    }
                    Err(e) => panic!("{e:?}"),
                }
            }
        }
        assert_eq!(s.over_reserved().await, 0);
        let (available, reserved, promise) = s.atp().await;
        assert!(reserved <= available);
        assert_eq!(promise, available - reserved);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn every_stock_read_shows_reserved_and_available_to_sell(pool: PgPool) {
    let s = Shop::new(pool).await;
    let batch = s.receive(s.store, "SYN-V", "2099-12", 3).await;
    s.receive_into(s.store, "SYN-VQ", "2099-12", StockBucket::Quarantine, 1)
        .await;
    s.reserve(&Shop::order(), 120, ReservationHold::UntilReleased)
        .await
        .expect("reserve");
    let get = |path: String| {
        let app = s.w.app.clone();
        let token = s.manager_user.token.clone();
        async move {
            let (status, body) = Call::get(path).token(&token).send(&app).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body
        }
    };
    let main = s.main().as_uuid();
    let sku = s.sku.as_uuid();

    let search = get(format!(
        "/api/v1/catalogue/search?q=synthetic%20reserve&branch_id={main}"
    ))
    .await;
    assert_eq!(
        search["items"][0]["skus"][0]["stock"],
        json!({"available": 300, "on_hand": 400, "reserved": 120, "available_to_promise": 180})
    );
    assert_eq!(search["items"][0]["available_to_promise"], 180);

    let by_branch = get(format!("/api/v1/skus/{sku}/stock?branch_id={main}")).await;
    let q = &by_branch["branches"][0]["quantities"];
    assert_eq!(
        (&q["usable"], &q["reserved"], &q["available_to_promise"]),
        (&json!(300), &json!(120), &json!(180))
    );
    assert_eq!(by_branch["total"]["reserved"], 120);

    let balances = get(format!(
        "/api/v1/branches/{main}/stock/balances?sku_id={sku}"
    ))
    .await;
    let rows: Vec<(Value, Value, Value)> = balances["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|b| {
            (
                b["bucket"].clone(),
                b["reserved"].clone(),
                b["available_to_promise"].clone(),
            )
        })
        .collect();
    assert!(rows.contains(&(json!("available"), json!(120), json!(180))));
    assert!(rows.contains(&(json!("quarantine"), json!(0), json!(0))));

    let batches = get(format!(
        "/api/v1/stock/batches?sku_id={sku}&branch_id={main}"
    ))
    .await;
    let row = batches["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|b| b["batch_id"] == json!(batch.as_uuid()))
        .expect("batch row")
        .clone();
    assert_eq!(
        (
            &row["quantities"]["reserved"],
            &row["quantities"]["available_to_promise"]
        ),
        (&json!(120), &json!(180))
    );

    let products = get(format!("/api/v1/products?branch_id={main}&q=synthetic")).await;
    let product = &products["items"][0];
    assert_eq!(
        (&product["reserved"], &product["available_to_promise"]),
        (&json!(120), &json!(180))
    );
    assert_eq!(product["skus"][0]["available_to_promise"], 180);
}
