//! Receiving, quarantine and QA (warehouse plan Phase 4, ADR 0020), "done when": quarantined
//! stock cannot be reserved, made available or moved into a pick face by any route; one person
//! cannot do both sign-offs; a mixed-lot pallet becomes separate lots; a cold delivery is not
//! released without a temperature result. Also the controlled-delivery count, short expiry and
//! the receiving exceptions of plan 11.6.
//!
//! GTINs and SSCCs use the GS1 example prefix 952 (demo). Suppliers, lots and products are
//! made up.

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta};
use medina_application::error::AppError;
use medina_application::identity::{Principal, authenticate};
use medina_application::inventory::post_stock;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_application::ports::reservations::{
    ReservationSource, ReserveLine, ReserveRequest, SALES_ORDER_SOURCE,
};
use medina_application::reservations::reserve_stock;
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::reservations::ReservationHold;
use medina_domain::inventory::{PostingKind, StockBucket};
use medina_domain::shared::ids::{BatchId, LocationId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

const ORDERS: &str = "/api/v1/purchase-orders";
const RECEIPTS: &str = "/api/v1/goods-receipts";
const RECEIVED_ON: &str = "2026-11-20";
/// Demo GTIN-14 (prefix 952) on the box of the ordinary product.
const BOX_GTIN: &str = "09521234001010";
/// Demo GTIN-14 on the box of the cold-chain product.
const COLD_GTIN: &str = "09521234002024";
/// A demo GTIN-14 no product carries.
const UNKNOWN_GTIN: &str = "09521234009993";
/// Demo SSCCs (prefix 952) with good check digits.
const SSCC_1: &str = "095212340000000013";
const SSCC_2: &str = "095212340000000020";

struct Dock {
    w: World,
    admin: TestUser,
    buyer: TestUser,
    director: TestUser,
    /// receiving_clerk at MAIN: drafts and posts receipts.
    clerk: TestUser,
    /// receiving_verifier at MAIN: signs and confirms QA.
    verifier: TestUser,
    /// quality_officer at MAIN: signs and confirms QA.
    quality: TestUser,
    /// sales_clerk at MAIN: reserves stock for orders.
    seller: TestUser,
    /// MAIN.RCV, a receiving-zone location.
    dock: Uuid,
    /// MAIN.PICK, a pick face.
    pick: Uuid,
    sku: Uuid,
    cold_sku: Uuid,
    supplier: Value,
}

fn id(v: &Value) -> &str {
    v["id"].as_str().expect("id")
}

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or_default()
}

async fn zone_location(w: &World, code: &str, zone: &str) -> Uuid {
    let location = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO locations (id, organization_id, branch_id, code, name, location_type,
             active, zone_type)
         VALUES ($1, $2, $3, $4, $4, 'store'::location_type, true, $5)",
    )
    .bind(location)
    .bind(w.org.id.as_uuid())
    .bind(w.main.id.as_uuid())
    .bind(code)
    .bind(zone)
    .execute(&w.pool)
    .await
    .expect("location");
    location
}

fn item(gtin: &str, expiry: &str, lot: &str) -> String {
    format!("]d201{gtin}17{expiry}10{lot}")
}

impl Dock {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let main = [w.main.id];
        let cat = Catalogue::new(&w).await;
        let (sku, _) = cat.boxed_sku("Synqa").await;
        let (cold_sku, _) = cat.boxed_sku("Syncold").await;
        for (s, gtin) in [(sku, BOX_GTIN), (cold_sku, COLD_GTIN)] {
            cat.approved(
                "barcodes",
                json!({"sku_id": s, "unit_code": "box", "barcode": gtin, "symbology": "gtin14"}),
            )
            .await;
        }
        let admin = w.admin("admin@example.test").await;
        let d = Self {
            buyer: w
                .user("buyer@example.test", &["procurement_officer"], &main)
                .await,
            director: w.user("director@example.test", &["director"], &main).await,
            clerk: w
                .user("clerk@example.test", &["receiving_clerk"], &main)
                .await,
            verifier: w
                .user("verifier@example.test", &["receiving_verifier"], &main)
                .await,
            quality: w
                .user("quality@example.test", &["quality_officer"], &main)
                .await,
            seller: w.user("seller@example.test", &["sales_clerk"], &main).await,
            dock: zone_location(&w, "MAIN.RCV", "receiving").await,
            pick: zone_location(&w, "MAIN.PICK", "pick").await,
            admin,
            sku,
            cold_sku,
            supplier: Value::Null,
            w,
        };
        // Cold chain is the product profile's flag.
        let admin_id = d.admin.user_id(&d.w.app).await;
        sqlx::query(
            "INSERT INTO product_profiles (organization_id, product_id, cold_chain, version,
                 updated_by)
             SELECT organization_id, product_id, true, 1, $2 FROM skus WHERE id = $1
             ON CONFLICT (organization_id, product_id) DO UPDATE SET cold_chain = true",
        )
        .bind(cold_sku)
        .bind(admin_id.as_uuid())
        .execute(&d.w.pool)
        .await
        .expect("cold chain");
        let mut d = d;
        d.supplier = d.make_supplier().await;
        d.switch(true).await;
        d
    }

    async fn switch(&self, on: bool) {
        let (s, body) = Call::put(format!(
            "/api/v1/compliance/sites/{}/features/receiving_qa",
            self.w.main.id.as_uuid()
        ))
        .token(&self.admin.token)
        .json(json!({"enabled": on, "reason": "Phase 4 pilot"}))
        .send(&self.w.app)
        .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }

    async fn make_supplier(&self) -> Value {
        let (status, supplier) = self
            .post(
                &self.buyer,
                "/api/v1/suppliers",
                json!({"code": "SYN-SUP-01", "name": "Synthetic Supplies", "synthetic": true}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{supplier}");
        for sku in [self.sku, self.cold_sku] {
            let (status, item) = self
                .post(
                    &self.buyer,
                    &format!("/api/v1/suppliers/{}/items", id(&supplier)),
                    json!({"sku_id": sku, "unit_code": "box"}),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{item}");
        }
        supplier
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

    /// An order for `boxes` boxes of `sku`, approved and issued, to MAIN.
    async fn issued_order(&self, sku: Uuid, boxes: i64) -> Value {
        let (status, order) = self
            .post(
                &self.buyer,
                ORDERS,
                json!({"supplier_id": id(&self.supplier), "branch_id": self.w.main.id.as_uuid(),
                       "lines": [{"sku_id": sku, "unit_code": "box", "quantity": boxes,
                                  "unit_price": "1250.00"}]}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{order}");
        for (user, step, body) in [
            (&self.buyer, "submit", json!({})),
            (&self.director, "approve", json!({})),
            (&self.buyer, "issue", json!({"method": "phone"})),
        ] {
            let (status, after) = self
                .post(user, &format!("{ORDERS}/{}/{step}", id(&order)), body)
                .await;
            assert_eq!(status, StatusCode::OK, "{step}: {after}");
        }
        order
    }

    /// A draft by the clerk at the dock: one line of `boxes` of `lot`, expiring `expiry`.
    async fn draft(
        &self,
        order: &Value,
        document: &str,
        lot: &str,
        boxes: i64,
        expiry: &str,
    ) -> Value {
        let (status, receipt) = self
            .post(
                &self.clerk,
                RECEIPTS,
                json!({
                    "purchase_order_id": id(order), "location_id": self.dock,
                    "supplier_document": document, "received_on": RECEIVED_ON,
                    "lines": [{"order_line_no": 1, "quantity": boxes, "bonus_quantity": 0,
                               "lot_number": lot, "expiry": expiry}],
                }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{receipt}");
        receipt
    }

    async fn post_receipt(&self, user: &TestUser, receipt: &Value) -> (StatusCode, Value) {
        self.post(user, &format!("{RECEIPTS}/{}/post", id(receipt)), json!({}))
            .await
    }

    /// A posted receipt of `boxes` of `sku`, lot `lot`.
    async fn posted(
        &self,
        sku: Uuid,
        document: &str,
        lot: &str,
        boxes: i64,
        expiry: &str,
    ) -> Value {
        let order = self.issued_order(sku, boxes).await;
        let draft = self.draft(&order, document, lot, boxes, expiry).await;
        let (status, posted) = self.post_receipt(&self.clerk, &draft).await;
        assert_eq!(status, StatusCode::OK, "{posted}");
        posted
    }

    async fn scan(&self, receipt: &Value, body: Value) -> Value {
        let (status, r) = self
            .post(
                &self.clerk,
                &format!("{RECEIPTS}/{}/scans", id(receipt)),
                body,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{r}");
        r
    }

    async fn review(&self, user: &TestUser, receipt: &Value, body: Value) -> (StatusCode, Value) {
        self.post(
            user,
            &format!("{RECEIPTS}/{}/quality-reviews", id(receipt)),
            body,
        )
        .await
    }

    async fn close(
        &self,
        user: &TestUser,
        review: &Value,
        action: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        self.post(
            user,
            &format!("/api/v1/quality-reviews/{}/{action}", id(review)),
            body,
        )
        .await
    }

    /// MAIN's stock of `sku`, as `(bucket, lot, base quantity)`.
    async fn stock(&self, sku: Uuid) -> Vec<(String, String, i64)> {
        let (status, page) = self
            .get(
                &self.quality,
                &format!(
                    "/api/v1/branches/{}/stock/balances?sku_id={sku}",
                    self.w.main.id.as_uuid()
                ),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let mut rows: Vec<_> = page["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|b| {
                (
                    b["bucket"].as_str().unwrap_or_default().to_owned(),
                    b["batch"]["lot_number"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    b["quantity"].as_i64().unwrap_or_default(),
                )
            })
            .collect();
        rows.sort();
        rows
    }

    async fn principal(&self, user: &TestUser) -> Principal {
        authenticate(
            &verifier(),
            &self.w.directory,
            &user.token,
            Some(self.w.org.id),
        )
        .await
        .expect("principal")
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

    async fn batch(&self, lot: &str) -> BatchId {
        let id: Uuid = sqlx::query_scalar("SELECT id FROM batches WHERE lot_number = $1")
            .bind(lot)
            .fetch_one(&self.w.pool)
            .await
            .expect("batch");
        BatchId::from_uuid(id)
    }

    async fn tasks(&self, user: &TestUser) -> Vec<(String, bool)> {
        let (status, page) = self.get(user, "/api/v1/my-tasks").await;
        assert_eq!(status, StatusCode::OK, "{page}");
        page["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|t| t["type"] == "quality_review")
            .map(|t| {
                (
                    t["title"].as_str().unwrap_or_default().to_owned(),
                    t["self_created"].as_bool().unwrap_or_default(),
                )
            })
            .collect()
    }
}

fn line(
    location: Uuid,
    sku: Uuid,
    batch: BatchId,
    bucket: StockBucket,
    quantity: i64,
) -> PostingLine {
    PostingLine {
        location_id: LocationId::from_uuid(location),
        sku_id: SkuId::from_uuid(sku),
        batch: BatchRef::Id(batch),
        bucket,
        quantity,
        unit: UnitCode::parse("unit", "capsule").expect("unit"),
    }
}

fn posting(d: &Dock, kind: PostingKind, lines: Vec<PostingLine>) -> NewPosting {
    NewPosting {
        site: d.w.main.id,
        kind,
        source: PostingSource {
            kind: "manual".into(),
            id: Uuid::now_v7(),
        },
        reason: Some("test".into()),
        lines,
    }
}

fn precondition(r: Result<impl std::fmt::Debug, AppError>) -> &'static str {
    match r {
        Err(AppError::Precondition { code, .. }) => code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_mixed_lot_pallet_becomes_separate_lots(pool: PgPool) {
    let d = Dock::new(pool).await;
    let order = d.issued_order(d.sku, 10).await;
    let draft = d.draft(&order, "SYN-INV-1", "SYN-HAND", 1, "2028-06").await;

    // The pallet's SSCC opens it; scanning it again finds the same pallet.
    let pallet = d
        .scan(&draft, json!({"raw": format!("]C100{SSCC_1}")}))
        .await;
    assert_eq!(
        (&pallet["result"], &pallet["kind"], &pallet["sscc"]),
        (&json!("accepted"), &json!("pallet"), &json!(SSCC_1)),
        "{pallet}"
    );
    let unit = pallet["handling_unit_id"]
        .as_str()
        .expect("pallet")
        .to_owned();
    let again = d
        .scan(&draft, json!({"raw": format!("]C100{SSCC_1}")}))
        .await;
    assert_eq!(again["handling_unit_id"], json!(unit));

    // Cases of two lots onto the pallet: each lot its own receipt line.
    for (lot, count) in [("SYN-LOT-A", 3), ("SYN-LOT-B", 2), ("SYN-LOT-A", 1)] {
        let r = d
            .scan(
                &draft,
                json!({"raw": item(BOX_GTIN, "300630", lot), "handling_unit_id": unit,
                       "count": count}),
            )
            .await;
        assert_eq!(r["result"], "accepted", "{r}");
        assert_eq!(
            (r["quantity"].clone(), r["order_line_no"].clone()),
            (json!(count), json!(1))
        );
    }
    let (status, state) = d
        .get(&d.clerk, &format!("{RECEIPTS}/{}/receiving", id(&draft)))
        .await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["receiving_qa"], true);
    let contents: Vec<(String, i64)> = state["handling_units"][0]["contents"]
        .as_array()
        .expect("contents")
        .iter()
        .map(|c| {
            (
                c["lot_number"].as_str().unwrap_or_default().to_owned(),
                c["quantity"].as_i64().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        contents,
        [("SYN-LOT-A".to_owned(), 4), ("SYN-LOT-B".to_owned(), 2)]
    );

    // Too many, an unknown product, a lot with another expiry, an expired case: refused,
    // the first two reported for buying.
    let over = d
        .scan(
            &draft,
            json!({"raw": item(BOX_GTIN, "300630", "SYN-LOT-C"), "count": 4}),
        )
        .await;
    assert_eq!(
        (over["result"].clone(), over["refusal_code"].clone()),
        (json!("refused"), json!("OVER_DELIVERY"))
    );
    assert!(over["exception_id"].is_string(), "{over}");
    let unknown = d
        .scan(&draft, json!({"raw": item(UNKNOWN_GTIN, "300630", "X-1")}))
        .await;
    assert_eq!(unknown["refusal_code"], "UNKNOWN_PRODUCT", "{unknown}");
    assert!(unknown["exception_id"].is_string(), "{unknown}");
    let mismatch = d
        .scan(
            &draft,
            json!({"raw": item(BOX_GTIN, "310630", "SYN-LOT-A")}),
        )
        .await;
    assert_eq!(
        mismatch["refusal_code"], "LOT_EXPIRY_MISMATCH",
        "{mismatch}"
    );
    let expired = d
        .scan(&draft, json!({"raw": item(BOX_GTIN, "250630", "SYN-OLD")}))
        .await;
    assert_eq!(expired["refusal_code"], "EXPIRED", "{expired}");
    let not_on_order = d
        .scan(
            &draft,
            json!({"raw": item(COLD_GTIN, "300630", "SYN-COLD")}),
        )
        .await;
    assert_eq!(
        not_on_order["refusal_code"], "NOT_ON_ORDER",
        "{not_on_order}"
    );
    let (status, open) = d
        .get(
            &d.buyer,
            &format!(
                "/api/v1/receiving-exceptions?receipt_id={}&open=true",
                id(&draft)
            ),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{open}");
    let mut kinds: Vec<&str> = open["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|x| x["kind"].as_str().unwrap_or_default())
        .collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["not_on_order", "over_delivery", "unknown_item"]);

    // Posting puts each lot into quarantine on its own batch; the pallet is received.
    let receipt = d
        .get(&d.clerk, &format!("{RECEIPTS}/{}", id(&draft)))
        .await
        .1;
    let lots: Vec<(&str, i64)> = receipt["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| {
            (
                l["lot_number"].as_str().unwrap_or_default(),
                l["quantity"].as_i64().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(lots, [("SYN-HAND", 1), ("SYN-LOT-A", 4), ("SYN-LOT-B", 2)]);
    let (status, posted) = d.post_receipt(&d.clerk, &draft).await;
    assert_eq!(status, StatusCode::OK, "{posted}");
    assert_eq!(
        d.stock(d.sku).await,
        [
            ("quarantine".to_owned(), "SYN-HAND".to_owned(), 100),
            ("quarantine".to_owned(), "SYN-LOT-A".to_owned(), 400),
            ("quarantine".to_owned(), "SYN-LOT-B".to_owned(), 200),
        ]
    );
    let state = d
        .get(&d.clerk, &format!("{RECEIPTS}/{}/receiving", id(&draft)))
        .await
        .1;
    assert_eq!(
        (
            &state["handling_units"][0]["status"],
            &state["handling_units"][0]["location_code"]
        ),
        (&json!("received"), &json!("MAIN.RCV"))
    );

    // A pallet already on a receipt is not opened again on another.
    let other = d.issued_order(d.sku, 2).await;
    let other = d
        .draft(&other, "SYN-INV-2", "SYN-HAND-2", 1, "2028-06")
        .await;
    let known = d
        .scan(&other, json!({"raw": format!("]C100{SSCC_1}")}))
        .await;
    assert_eq!(known["refusal_code"], "SSCC_KNOWN", "{known}");
    let fresh = d
        .scan(&other, json!({"raw": format!("]C100{SSCC_2}")}))
        .await;
    assert_eq!(fresh["result"], "accepted", "{fresh}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn quarantine_is_released_by_two_people_and_by_no_other_route(pool: PgPool) {
    let d = Dock::new(pool.clone()).await;
    let posted = d
        .posted(d.sku, "SYN-INV-1", "SYN-LOT-A", 5, "2028-06")
        .await;
    let batch = d.batch("SYN-LOT-A").await;

    // Quarantined stock cannot be reserved for an order.
    let seller = d.principal(&d.seller).await;
    let got = reserve_stock(
        &d.w.directory,
        &seller,
        &d.meta(&seller),
        &ReserveRequest {
            site: d.w.main.id,
            source: ReservationSource {
                kind: SALES_ORDER_SOURCE.into(),
                id: Uuid::now_v7(),
            },
            lines: vec![ReserveLine {
                line: 1,
                sku: SkuId::from_uuid(d.sku),
                base_quantity: 10,
            }],
            hold: ReservationHold::UntilReleased,
        },
    )
    .await
    .expect("reserve");
    assert_eq!((got[0].reserved, got[0].short), (0, 10));

    // Nor made available, rejected, or moved into a pick face by a stock posting.
    let verifier = d.principal(&d.verifier).await;
    let release = posting(
        &d,
        PostingKind::BucketMove,
        vec![
            line(d.dock, d.sku, batch, StockBucket::Quarantine, -10),
            line(d.dock, d.sku, batch, StockBucket::Available, 10),
        ],
    );
    let r = post_stock(&d.w.directory, &verifier, &d.meta(&verifier), &release).await;
    assert_eq!(precondition(r), "QA_DECISION_REQUIRED");
    let to_pick = posting(
        &d,
        PostingKind::BinMove,
        vec![
            line(d.dock, d.sku, batch, StockBucket::Quarantine, -10),
            line(d.pick, d.sku, batch, StockBucket::Quarantine, 10),
        ],
    );
    let mover =
        d.w.user(
            "operator@example.test",
            &["branch_operator"],
            &[d.w.main.id],
        )
        .await;
    let mover = d.principal(&mover).await;
    let r = post_stock(&d.w.directory, &mover, &d.meta(&mover), &to_pick).await;
    assert_eq!(precondition(r), "ZONE_STATUS");

    // The database refuses it too, for a writer that skips the service.
    let mut tx = pool.begin().await.expect("tx");
    let raw = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO inventory_postings (id, organization_id, branch_id, kind, source_type,
             source_id, posted_by)
         VALUES ($1, $2, $3, 'bucket_move', 'manual', $4, $5)",
    )
    .bind(raw)
    .bind(d.w.org.id.as_uuid())
    .bind(d.w.main.id.as_uuid())
    .bind(Uuid::now_v7())
    .bind(verifier.user_id.as_uuid())
    .execute(&mut *tx)
    .await
    .expect("posting");
    for (n, bucket, quantity) in [(1, "quarantine", -1), (2, "available", 1)] {
        sqlx::query(
            "INSERT INTO inventory_entries (posting_id, line_no, organization_id, branch_id,
                 location_id, sku_id, batch_id, bucket, quantity, entered_quantity,
                 entered_unit, factor_numerator, factor_denominator)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8::stock_bucket, $9, abs($9), 'capsule', 1, 1)",
        )
        .bind(raw)
        .bind(n)
        .bind(d.w.org.id.as_uuid())
        .bind(d.w.main.id.as_uuid())
        .bind(d.dock)
        .bind(d.sku)
        .bind(batch.as_uuid())
        .bind(bucket)
        .bind(quantity)
        .execute(&mut *tx)
        .await
        .expect("entry");
    }
    let refused = tx.commit().await.expect_err("refused").to_string();
    assert!(refused.contains("only by a quality decision"), "{refused}");

    // At this site the one-step release is closed: a release is signed and then confirmed.
    let (status, body) = d
        .post(
            &d.verifier,
            &format!("{RECEIPTS}/{}/lines/1/decisions", id(&posted)),
            json!({"outcome": "release", "quantity": 1}),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "SECOND_PERSON_REQUIRED")
    );

    // The clerk who received it does not sign; a release passes every check.
    let full = json!({"line_no": 1, "outcome": "release", "quantity": 3,
                      "damage_ok": true, "paperwork_ok": true, "supplier_licence_ok": true,
                      "recall_checked": true});
    let (status, body) = d.review(&d.clerk, &posted, full.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    let mut partial = full.clone();
    partial["recall_checked"] = json!(false);
    let (status, body) = d.review(&d.verifier, &posted, partial).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "CHECKLIST_INCOMPLETE")
    );
    let (status, review) = d.review(&d.verifier, &posted, full.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    assert_eq!(
        (review["status"].clone(), review["base_quantity"].clone()),
        (json!("pending"), json!(300))
    );
    // One waiting review a line.
    let (status, body) = d.review(&d.quality, &posted, full.clone()).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "REVIEW_PENDING")
    );

    // My Tasks: the second person sees it; the signer sees it as their own.
    let waiting = d.tasks(&d.quality).await;
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(!waiting[0].1, "{waiting:?}");
    assert!(d.tasks(&d.verifier).await.iter().all(|(_, own)| *own));

    // One person cannot do both sign-offs, in the service or in the database.
    let (status, body) = d
        .close(&d.verifier, &review, "confirm", json!({"version": 1}))
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::FORBIDDEN, "SELF_APPROVAL")
    );
    let (status, body) = d
        .close(&d.clerk, &review, "confirm", json!({"version": 1}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(d.stock(d.sku).await[0].0, "quarantine");
    let r = sqlx::query("UPDATE quality_reviews SET status = 'confirmed', closed_by = reviewed_by, closed_at = now() WHERE id = $1")
        .bind(Uuid::parse_str(id(&review)).expect("uuid"))
        .execute(&pool)
        .await
        .expect_err("refused")
        .to_string();
    assert!(
        r.contains("quality_reviews") || r.contains("confirm"),
        "{r}"
    );

    // The second person confirms: the stock moves, the decision names the review.
    let (status, confirmed) = d
        .close(&d.quality, &review, "confirm", json!({"version": 1}))
        .await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["status"], "confirmed");
    assert!(confirmed["decision_id"].is_string(), "{confirmed}");
    assert_eq!(
        d.stock(d.sku).await,
        [
            ("available".to_owned(), "SYN-LOT-A".to_owned(), 300),
            ("quarantine".to_owned(), "SYN-LOT-A".to_owned(), 200),
        ]
    );
    // And now it can be reserved.
    let got = reserve_stock(
        &d.w.directory,
        &seller,
        &d.meta(&seller),
        &ReserveRequest {
            site: d.w.main.id,
            source: ReservationSource {
                kind: SALES_ORDER_SOURCE.into(),
                id: Uuid::now_v7(),
            },
            lines: vec![ReserveLine {
                line: 1,
                sku: SkuId::from_uuid(d.sku),
                base_quantity: 10,
            }],
            hold: ReservationHold::UntilReleased,
        },
    )
    .await
    .expect("reserve");
    assert_eq!(got[0].reserved, 10);

    // A refusal says why; a rejection is signed and confirmed the same way.
    let reject = json!({"line_no": 1, "outcome": "reject", "quantity": 1, "reason": "crushed",
                        "damage_ok": false, "paperwork_ok": true, "supplier_licence_ok": true,
                        "recall_checked": true});
    let (status, second) = d.review(&d.verifier, &posted, reject.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    let (status, body) = d
        .close(&d.quality, &second, "refuse", json!({"version": 1}))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (status, refused) = d
        .close(
            &d.quality,
            &second,
            "refuse",
            json!({"version": 1, "note": "boxes are fine"}),
        )
        .await;
    assert_eq!(
        (status, refused["status"].clone()),
        (StatusCode::OK, json!("refused"))
    );
    let (_, third) = d.review(&d.verifier, &posted, reject).await;
    let (status, done) = d
        .close(&d.quality, &third, "confirm", json!({"version": 1}))
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(
        d.stock(d.sku).await,
        [
            ("available".to_owned(), "SYN-LOT-A".to_owned(), 300),
            ("quarantine".to_owned(), "SYN-LOT-A".to_owned(), 100),
            ("rejected".to_owned(), "SYN-LOT-A".to_owned(), 100),
        ]
    );
    let (status, queue) = d.get(&d.quality, "/api/v1/quality-queue").await;
    assert_eq!(status, StatusCode::OK, "{queue}");
    assert_eq!(
        queue["items"][0]["in_quarantine_base_quantity"], 100,
        "{queue}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_cold_delivery_needs_a_passed_temperature_logger(pool: PgPool) {
    let d = Dock::new(pool).await;
    let posted = d
        .posted(d.cold_sku, "SYN-INV-C", "SYN-COLD-1", 2, "2028-06")
        .await;
    let (_, state) = d
        .get(&d.clerk, &format!("{RECEIPTS}/{}/receiving", id(&posted)))
        .await;
    assert_eq!(state["lines"][0]["cold_chain"], true, "{state}");
    let base = json!({"line_no": 1, "outcome": "release", "quantity": 2,
                      "damage_ok": true, "paperwork_ok": true, "supplier_licence_ok": true,
                      "recall_checked": true});
    let (status, body) = d.review(&d.verifier, &posted, base.clone()).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "COLD_LOGGER_REQUIRED")
    );
    let mut failed = base.clone();
    failed["cold_logger"] = json!("fail");
    let (status, body) = d.review(&d.verifier, &posted, failed).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "COLD_LOGGER_REQUIRED")
    );
    let mut passed = base;
    passed["cold_logger"] = json!("pass");
    passed["cold_reading"] = json!("2.4-6.8 °C");
    let (status, review) = d.review(&d.verifier, &posted, passed).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");
    let (status, done) = d
        .close(&d.quality, &review, "confirm", json!({"version": 1}))
        .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(d.stock(d.cold_sku).await[0].0, "available");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_controlled_delivery_is_counted_by_two_people(pool: PgPool) {
    let d = Dock::new(pool).await;
    let admin = d.admin.user_id(&d.w.app).await;
    sqlx::query(
        "INSERT INTO product_handling (organization_id, product_id, is_controlled, version,
             updated_by)
         SELECT organization_id, product_id, true, 1, $2 FROM skus WHERE id = $1",
    )
    .bind(d.sku)
    .bind(admin.as_uuid())
    .execute(&d.w.pool)
    .await
    .expect("controlled");
    let order = d.issued_order(d.sku, 3).await;
    let draft = d.draft(&order, "SYN-INV-K", "SYN-K-1", 3, "2028-06").await;
    let (status, body) = d.post_receipt(&d.clerk, &draft).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "CONTROLLED_COUNT_NEEDED")
    );
    let witness = format!("{RECEIPTS}/{}/witness", id(&draft));
    let (status, _) = d.post(&d.clerk, &witness, json!({"version": 1})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, counted) = d.post(&d.verifier, &witness, json!({"version": 1})).await;
    assert_eq!(status, StatusCode::CREATED, "{counted}");
    assert_eq!(counted["receipt_version"], 1);
    let (status, posted) = d.post_receipt(&d.clerk, &draft).await;
    assert_eq!(status, StatusCode::OK, "{posted}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn short_dated_lots_wait_for_buying_and_damage_is_reported(pool: PgPool) {
    let d = Dock::new(pool).await;
    // Received 2026-11-20, expiring in February: less than the 180 days accepted.
    let posted = d
        .posted(d.sku, "SYN-INV-S", "SYN-SHORT", 2, "2027-02")
        .await;
    let (status, list) = d
        .get(
            &d.buyer,
            &format!("/api/v1/receiving-exceptions?receipt_id={}", id(&posted)),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let short = list["items"][0].clone();
    assert_eq!(
        (short["kind"].clone(), short["status"].clone()),
        (json!("short_expiry"), json!("open"))
    );

    let release = json!({"line_no": 1, "outcome": "release", "quantity": 1,
                         "damage_ok": true, "paperwork_ok": true, "supplier_licence_ok": true,
                         "recall_checked": true});
    let (status, body) = d.review(&d.verifier, &posted, release.clone()).await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "SHORT_EXPIRY_OPEN")
    );
    // Buying accepts it; a short-dated lot is not "destroyed" from the exception.
    let resolve = format!("/api/v1/receiving-exceptions/{}/resolve", id(&short));
    let (status, _) = d
        .post(
            &d.buyer,
            &resolve,
            json!({"version": 1, "resolution": "destroy"}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, accepted) = d
        .post(
            &d.buyer,
            &resolve,
            json!({"version": 1, "resolution": "accept", "note": "agreed"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    assert_eq!(accepted["resolution"], "accept");
    let (status, review) = d.review(&d.verifier, &posted, release).await;
    assert_eq!(status, StatusCode::CREATED, "{review}");

    // Damage is reported with a note and a photo reference.
    let (status, damaged) = d
        .post(
            &d.clerk,
            &format!("{RECEIPTS}/{}/exceptions", id(&posted)),
            json!({"kind": "damaged", "line_no": 1, "quantity": 1, "note": "one box crushed",
                   "photo_ref": "photos/grn-1-crushed.jpg"}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{damaged}");
    assert_eq!(
        (damaged["kind"].clone(), damaged["photo_ref"].clone()),
        (json!("damaged"), json!("photos/grn-1-crushed.jpg"))
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn sites_without_the_flag_keep_the_one_step_release(pool: PgPool) {
    let d = Dock::new(pool).await;
    d.switch(false).await;
    let posted = d
        .posted(d.sku, "SYN-INV-L", "SYN-LEGACY", 2, "2028-06")
        .await;
    let (status, body) = d
        .post(
            &d.verifier,
            &format!("{RECEIPTS}/{}/lines/1/decisions", id(&posted)),
            json!({"outcome": "release", "quantity": 2}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        d.stock(d.sku).await[0],
        ("available".to_owned(), "SYN-LEGACY".to_owned(), 200)
    );
    // Scans are for sites running the flow.
    let order = d.issued_order(d.sku, 2).await;
    let draft = d.draft(&order, "SYN-INV-L2", "SYN-L2", 1, "2028-06").await;
    let (status, body) = d
        .post(
            &d.clerk,
            &format!("{RECEIPTS}/{}/scans", id(&draft)),
            json!({"raw": format!("]C100{SSCC_1}")}),
        )
        .await;
    assert_eq!(
        (status, code(&body)),
        (StatusCode::CONFLICT, "RECEIVING_QA_OFF")
    );
}
