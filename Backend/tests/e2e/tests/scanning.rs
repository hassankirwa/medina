//! Products and scanning over HTTP (warehouse plan Phase 3, "done when"): scanning a pack fills
//! product, lot, expiry and serial; the same scan sent twice creates one movement; an expired
//! pack is refused everywhere. Also who may flag products and move stock, pack levels and the
//! gaps report.
//!
//! GTINs use the GS1 example prefix 952 (demo). Products are made up.

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::authenticate;
use medina_application::inventory::post_stock;
use medina_application::ports::inventory::{BatchRef, NewPosting, PostingLine, PostingSource};
use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::inventory::{Expiry, LotNumber, PostingKind, StockBucket};
use medina_domain::shared::ids::{BatchId, LocationId, SkuId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

/// A demo GTIN-14 (prefix 952) with a good check digit, printed on the box.
const BOX_GTIN: &str = "09521234001010";
const GS: char = '\u{1d}';

struct Site {
    sku: Uuid,
    shelf_a: Uuid,
    shelf_b: Uuid,
    admin: TestUser,
    picker: TestUser,
}

async fn location(w: &World, admin: &TestUser, code: &str) -> Uuid {
    let (s, body) = Call::post(format!(
        "/api/v1/branches/{}/locations",
        w.main.id.as_uuid()
    ))
    .token(&admin.token)
    .idempotency(code)
    .json(json!({"code": code, "name": code, "location_type": "warehouse"}))
    .send(&w.app)
    .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    body["id"].as_str().expect("id").parse().expect("uuid")
}

/// Receives `boxes` of `lot` into `location` at MAIN, as a goods receipt posts.
async fn receive(
    w: &World,
    sku: Uuid,
    location: Uuid,
    lot: &str,
    expiry: &str,
    bucket: StockBucket,
    boxes: i64,
) {
    let clerk_user = w
        .user(
            &format!("clerk-{lot}@medina.test"),
            &["receiving_clerk"],
            &[w.main.id],
        )
        .await;
    let clerk = authenticate(&verifier(), &w.directory, &clerk_user.token, Some(w.org.id))
        .await
        .expect("clerk");
    let posting = NewPosting {
        site: w.main.id,
        kind: PostingKind::Receipt,
        source: PostingSource {
            kind: "goods_receipt".into(),
            id: Uuid::now_v7(),
        },
        reason: None,
        lines: vec![PostingLine {
            location_id: LocationId::from_uuid(location),
            sku_id: SkuId::from_uuid(sku),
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
        organization_id: w.org.id,
        actor: Actor::User {
            user_id: clerk.user_id,
            session_id: None,
        },
        request_id: None,
        idempotency: None,
    };
    post_stock(&w.directory, &clerk, &meta, &posting)
        .await
        .expect("received");
}

/// An approved SKU (capsules, box of 100, strip of 10) whose box carries `BOX_GTIN`, two
/// shelves at MAIN and 5 boxes of lot SYNSCAN-1 (June 2030) on shelf A.
async fn site(w: &World) -> Site {
    let cat = Catalogue::new(w).await;
    let (sku, _) = cat.boxed_sku("Synscan").await;
    cat.approved(
        "barcodes",
        json!({"sku_id": sku, "unit_code": "box", "barcode": BOX_GTIN, "symbology": "gtin14"}),
    )
    .await;
    let admin = w.admin("admin@medina.test").await;
    let shelf_a = location(w, &admin, "MAIN.A").await;
    let shelf_b = location(w, &admin, "MAIN.B").await;
    receive(
        w,
        sku,
        shelf_a,
        "SYNSCAN-1",
        "2030-06",
        StockBucket::Available,
        5,
    )
    .await;
    let picker = w
        .user("picker@medina.test", &["warehouse_operator"], &[w.main.id])
        .await;
    Site {
        sku,
        shelf_a,
        shelf_b,
        admin,
        picker,
    }
}

async fn scan(w: &World, token: &str, key: &str, body: Value) -> (StatusCode, Value) {
    Call::post("/api/v1/scans")
        .token(token)
        .idempotency(key)
        .json(body)
        .send(&w.app)
        .await
}

async fn switch_scanning(w: &World, admin: &TestUser, on: bool) {
    let (s, body) = Call::put(format!(
        "/api/v1/compliance/sites/{}/features/scanning",
        w.main.id.as_uuid()
    ))
    .token(&admin.token)
    .json(json!({"enabled": on, "reason": "Phase 3 pilot"}))
    .send(&w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
}

async fn on_hand(w: &World, location: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(sum(quantity), 0)::bigint FROM stock_balances
         WHERE organization_id = $1 AND location_id = $2",
    )
    .bind(w.org.id.as_uuid())
    .bind(location)
    .fetch_one(&w.pool)
    .await
    .expect("on hand")
}

async fn bin_moves(w: &World) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM inventory_postings WHERE organization_id = $1 AND kind = 'bin_move'",
    )
    .bind(w.org.id.as_uuid())
    .fetch_one(&w.pool)
    .await
    .expect("postings")
}

fn datamatrix(lot: &str, expiry: &str, serial: &str) -> String {
    format!("]d201{BOX_GTIN}17{expiry}10{lot}{GS}21{serial}")
}

#[sqlx::test(migrations = "../../migrations")]
async fn scanning_a_pack_fills_product_lot_expiry_and_serial(pool: PgPool) {
    let w = World::new(pool).await;
    let s = site(&w).await;
    let branch = w.main.id.as_uuid();

    // As the scanner sends it: symbology identifier, group separator after the lot.
    let (status, r) = scan(
        &w,
        &s.picker.token,
        "dm-1",
        json!({"branch_id": branch, "action": "identify", "raw": datamatrix("SYNSCAN-1", "300600", "SN0001")}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{r}");
    assert_eq!(r["accepted"], true, "{r}");
    assert_eq!(r["code_kind"], "gs1");
    assert_eq!(r["sku"]["sku_id"], s.sku.to_string());
    assert_eq!(r["sku"]["unit_code"], "box");
    assert_eq!(r["gtin"], BOX_GTIN);
    assert_eq!(r["lot"], "SYNSCAN-1");
    assert_eq!(r["expiry_printed"], "300600");
    assert_eq!(r["expires_on"], "2030-06-30");
    assert_eq!(r["serial"], "SN0001");
    assert_eq!(r["batch"]["lot_number"], "SYNSCAN-1");
    assert_eq!(r["batch"]["expired"], false);
    assert_eq!(r["entry"], "scanned");

    // Typed in human-readable form when the code would not scan: marked typed.
    let (_, typed) = scan(
        &w,
        &s.picker.token,
        "typed-1",
        json!({"branch_id": branch, "action": "identify", "entry": "typed",
               "raw": format!("(01){BOX_GTIN}(17)300600(10)SYNSCAN-1(21)SN0002")}),
    )
    .await;
    assert_eq!(
        (typed["accepted"].clone(), typed["entry"].clone()),
        (json!(true), json!("typed")),
        "{typed}"
    );
    assert_eq!(typed["serial"], "SN0002");

    // A bare GTIN finds the product but has no lot.
    let (_, bare) = scan(
        &w,
        &s.picker.token,
        "bare-1",
        json!({"branch_id": branch, "action": "identify", "raw": BOX_GTIN}),
    )
    .await;
    assert_eq!(
        (bare["code_kind"].clone(), bare["accepted"].clone()),
        (json!("gtin"), json!(true)),
        "{bare}"
    );
    assert!(bare["lot"].is_null());

    // A location code (case ignored) is a location.
    let (_, loc) = scan(
        &w,
        &s.picker.token,
        "loc-1",
        json!({"branch_id": branch, "action": "identify", "raw": "main.a"}),
    )
    .await;
    assert_eq!(loc["code_kind"], "location", "{loc}");
    assert_eq!(loc["location"]["location_id"], s.shelf_a.to_string());

    // An unknown GTIN and junk are refused, and recorded.
    let (_, unknown) = scan(
        &w,
        &s.picker.token,
        "u-1",
        json!({"branch_id": branch, "action": "identify", "raw": "(01)09521234001027"}),
    )
    .await;
    assert_eq!(unknown["refusal"]["code"], "UNKNOWN_GTIN", "{unknown}");
    let (_, junk) = scan(
        &w,
        &s.picker.token,
        "u-2",
        json!({"branch_id": branch, "action": "identify", "raw": "NOT-A-CODE"}),
    )
    .await;
    assert_eq!(junk["refusal"]["code"], "UNKNOWN_CODE", "{junk}");

    let (status, log) = Call::get(format!("/api/v1/branches/{branch}/scans"))
        .token(&s.picker.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{log}");
    assert_eq!(log.as_array().map(Vec::len), Some(6));
    assert_eq!(log[0]["refusal"]["code"], "UNKNOWN_CODE", "newest first");

    // Someone with no access at MAIN cannot scan there.
    let outsider = w
        .user(
            "outsider@medina.test",
            &["warehouse_operator"],
            &[w.br_b.id],
        )
        .await;
    let (status, _) = scan(
        &w,
        &outsider.token,
        "x-1",
        json!({"branch_id": branch, "action": "identify", "raw": BOX_GTIN}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_same_scan_sent_twice_creates_one_movement(pool: PgPool) {
    let w = World::new(pool).await;
    let s = site(&w).await;
    let branch = w.main.id.as_uuid();
    let move_body = json!({
        "branch_id": branch, "action": "move", "device": "handheld-1",
        "raw": datamatrix("SYNSCAN-1", "300600", "SN0001"),
        "from_location_id": s.shelf_a, "to_location_id": s.shelf_b, "quantity": 2,
    });

    // Scanned moves wait for the site's flag (plan 15: each phase behind a flag per site).
    let (status, off) = scan(&w, &s.picker.token, "move-off", move_body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{off}");
    assert_eq!(off["refusal"]["code"], "SCANNING_OFF", "{off}");
    switch_scanning(&w, &s.admin, true).await;

    let (status, first) = scan(&w, &s.picker.token, "move-1", move_body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["accepted"], true, "{first}");
    assert!(first["posting_id"].is_string(), "{first}");
    // The network dropped the answer; the handheld sends the same scan again.
    let (status, again) = scan(&w, &s.picker.token, "move-1", move_body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(
        (again["id"].clone(), again["posting_id"].clone()),
        (first["id"].clone(), first["posting_id"].clone())
    );
    assert_eq!(bin_moves(&w).await, 1);
    assert_eq!(
        (on_hand(&w, s.shelf_a).await, on_hand(&w, s.shelf_b).await),
        (300, 200)
    );

    // The same key with a different scan is refused, not replayed.
    let other = json!({
        "branch_id": branch, "action": "move", "raw": datamatrix("SYNSCAN-1", "300600", "SN0001"),
        "from_location_id": s.shelf_a, "to_location_id": s.shelf_b, "quantity": 1,
    });
    let (status, _) = scan(&w, &s.picker.token, "move-1", other).await;
    assert_eq!(status, StatusCode::CONFLICT);

    // A new scan is a new movement; more than is there is refused and moves nothing.
    let (_, second) = scan(&w, &s.picker.token, "move-2", move_body.clone()).await;
    assert_eq!(second["accepted"], true, "{second}");
    assert_eq!(bin_moves(&w).await, 2);
    let too_many = json!({
        "branch_id": branch, "action": "move", "raw": datamatrix("SYNSCAN-1", "300600", "SN0001"),
        "from_location_id": s.shelf_a, "to_location_id": s.shelf_b, "quantity": 50,
    });
    let (status, body) = scan(&w, &s.picker.token, "move-3", too_many).await;
    assert!(status.is_client_error(), "{status} {body}");
    assert_eq!(bin_moves(&w).await, 2);
    assert_eq!(
        on_hand(&w, s.shelf_a).await + on_hand(&w, s.shelf_b).await,
        500,
        "stock is neither made nor lost"
    );

    // A lot Medina never received cannot be moved; a code with no lot cannot either.
    let (_, unknown_lot) = scan(
        &w,
        &s.picker.token,
        "move-4",
        json!({
            "branch_id": branch, "action": "move", "raw": datamatrix("NEVER-1", "300600", "SN9"),
            "from_location_id": s.shelf_a, "to_location_id": s.shelf_b, "quantity": 1,
        }),
    )
    .await;
    assert_eq!(
        unknown_lot["refusal"]["code"], "UNKNOWN_LOT",
        "{unknown_lot}"
    );
    let (_, no_lot) = scan(
        &w,
        &s.picker.token,
        "move-5",
        json!({
            "branch_id": branch, "action": "move", "raw": BOX_GTIN,
            "from_location_id": s.shelf_a, "to_location_id": s.shelf_b, "quantity": 1,
        }),
    )
    .await;
    assert_eq!(no_lot["refusal"]["code"], "LOT_NEEDED", "{no_lot}");

    // Moving needs `warehouse.stock.move`: a sales clerk at MAIN may identify but not move.
    let clerk = w
        .user("clerk@medina.test", &["sales_clerk"], &[w.main.id])
        .await;
    let (status, _) = scan(&w, &clerk.token, "clerk-move", move_body).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_expired_pack_is_refused_everywhere(pool: PgPool) {
    let w = World::new(pool).await;
    let s = site(&w).await;
    let branch = w.main.id.as_uuid();
    switch_scanning(&w, &s.admin, true).await;
    // An expired lot can only be held aside (quarantine), never as available stock.
    receive(
        &w,
        s.sku,
        s.shelf_a,
        "OLD-1",
        "2020-01",
        StockBucket::Quarantine,
        1,
    )
    .await;
    let old = datamatrix("OLD-1", "200100", "SN0100");

    for (key, action) in [("old-id", "identify"), ("old-move", "move")] {
        let (status, r) = scan(
            &w,
            &s.picker.token,
            key,
            json!({
                "branch_id": branch, "action": action, "raw": old, "bucket": "quarantine",
                "from_location_id": s.shelf_a, "to_location_id": s.shelf_b, "quantity": 1,
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{r}");
        assert_eq!(r["accepted"], false, "{action}: {r}");
        assert_eq!(r["refusal"]["code"], "PACK_EXPIRED", "{action}: {r}");
        // Still says what it is.
        assert_eq!(r["lot"], "OLD-1");
        assert_eq!(r["batch"]["expired"], true);
    }
    // A pack whose printed expiry has passed is refused even when its lot is unknown.
    let (_, printed) = scan(
        &w,
        &s.picker.token,
        "old-2",
        json!({
        "branch_id": branch, "action": "identify", "raw": datamatrix("GONE-9", "200100", "SN1")}),
    )
    .await;
    assert_eq!(printed["refusal"]["code"], "PACK_EXPIRED", "{printed}");
    // An expiry that differs from the lot's recorded expiry is refused too.
    let (_, wrong) = scan(&w, &s.picker.token, "wrong-exp", json!({
        "branch_id": branch, "action": "identify", "raw": datamatrix("SYNSCAN-1", "310600", "SN2")})).await;
    assert_eq!(wrong["refusal"]["code"], "EXPIRY_MISMATCH", "{wrong}");
    assert_eq!(bin_moves(&w).await, 0);

    // And by the ledger, whatever the route: a bin move may not make expired stock available.
    let batch: Uuid = sqlx::query_scalar("SELECT id FROM batches WHERE lot_number = 'OLD-1'")
        .fetch_one(&w.pool)
        .await
        .expect("batch");
    let picker = authenticate(&verifier(), &w.directory, &s.picker.token, Some(w.org.id))
        .await
        .expect("picker");
    let line = |location: Uuid, bucket: StockBucket, quantity: i64| PostingLine {
        location_id: LocationId::from_uuid(location),
        sku_id: SkuId::from_uuid(s.sku),
        batch: BatchRef::Id(BatchId::from_uuid(batch)),
        bucket,
        quantity,
        unit: UnitCode::parse("unit", "capsule").expect("unit"),
    };
    let posting = NewPosting {
        site: w.main.id,
        kind: PostingKind::BinMove,
        source: PostingSource {
            kind: "scan_event".into(),
            id: Uuid::now_v7(),
        },
        reason: None,
        lines: vec![
            line(s.shelf_a, StockBucket::Available, -100),
            line(s.shelf_b, StockBucket::Available, 100),
        ],
    };
    let meta = CommandMeta {
        organization_id: w.org.id,
        actor: Actor::User {
            user_id: picker.user_id,
            session_id: None,
        },
        request_id: None,
        idempotency: None,
    };
    assert!(
        post_stock(&w.directory, &picker, &meta, &posting)
            .await
            .is_err()
    );
    // Nor may a bin move change the stock's status on the way.
    let posting = NewPosting {
        lines: vec![
            line(s.shelf_a, StockBucket::Quarantine, -100),
            line(s.shelf_b, StockBucket::Available, 100),
        ],
        source: PostingSource {
            kind: "scan_event".into(),
            id: Uuid::now_v7(),
        },
        ..posting
    };
    assert!(
        post_stock(&w.directory, &picker, &meta, &posting)
            .await
            .is_err()
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn flags_pack_levels_and_the_gaps_report(pool: PgPool) {
    let w = World::new(pool).await;
    let s = site(&w).await;
    let product: Uuid = sqlx::query_scalar("SELECT product_id FROM skus WHERE id = $1")
        .bind(s.sku)
        .fetch_one(&w.pool)
        .await
        .expect("product");
    let editor = w.user("editor@medina.test", CATALOGUE_EDITOR, &[]).await;

    // Before anything is set: every gap but temperature (not a cold-chain product).
    let (status, report) = Call::get("/api/v1/warehouse/product-gaps")
        .token(&editor.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    let row = report["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["sku_id"] == s.sku.to_string())
        .expect("the SKU")
        .clone();
    assert_eq!(
        row["missing"],
        json!(["pack_level", "case_size", "controlled_flag"]),
        "{row}"
    );

    // Pack levels: the strip is the pack, the box the case (10 strips).
    let path = format!("/api/v1/skus/{}/pack-levels", s.sku);
    let (status, levels) = Call::put(&path)
        .token(&editor.token)
        .idempotency("levels-1")
        .json(json!({"expected_version": 0, "pack_unit": "strip", "case_unit": "box"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{levels}");
    assert_eq!(levels["case"]["packs"], 10, "{levels}");
    assert_eq!(levels["case"]["gtin"], BOX_GTIN);
    assert!(levels["pack"]["gtin"].is_null());
    let (status, _) = Call::put(&path)
        .token(&editor.token)
        .idempotency("levels-2")
        .json(json!({"expected_version": 0, "pack_unit": "tub"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "a stale version is refused");
    let (status, _) = Call::put(&path)
        .token(&editor.token)
        .idempotency("levels-3")
        .json(json!({"expected_version": 1, "pack_unit": "tub"}))
        .send(&w.app)
        .await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "not one of the SKU's units"
    );

    // The pharmacist's flags: not the warehouse, not the admin; the quality officer may.
    let handling = format!("/api/v1/products/{product}/handling");
    let body = json!({"expected_version": 0, "is_controlled": false, "lookalike_group": "Syn  caps",
                      "storage_min_tenths_c": 20, "storage_max_tenths_c": 80});
    for denied in [&s.picker, &s.admin] {
        let (status, _) = Call::put(&handling)
            .token(&denied.token)
            .idempotency("h-denied")
            .json(body.clone())
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    let qa = w
        .user("qa@medina.test", &["quality_officer"], &[w.main.id])
        .await;
    let (status, h) = Call::put(&handling).token(&qa.token).idempotency("h-1")
        .json(json!({"expected_version": 0, "is_controlled": false, "storage_min_tenths_c": 80, "storage_max_tenths_c": 20}))
        .send(&w.app).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{h}");
    let (status, h) = Call::put(&handling)
        .token(&qa.token)
        .idempotency("h-2")
        .json(body)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{h}");
    assert_eq!(
        (
            h["is_controlled"].clone(),
            h["lookalike_group"].clone(),
            h["version"].clone()
        ),
        (json!(false), json!("Syn caps"), json!(1))
    );

    // The pack now shows its flags on a scan.
    let (_, r) = scan(
        &w,
        &s.picker.token,
        "flags",
        json!({"branch_id": w.main.id.as_uuid(),
        "action": "identify", "raw": datamatrix("SYNSCAN-1", "300600", "SN7")}),
    )
    .await;
    assert_eq!(r["sku"]["is_controlled"], false, "{r}");
    assert_eq!(r["sku"]["lookalike_group"], "Syn caps");

    // Only the strip's own GTIN is missing now.
    let (_, report) = Call::get("/api/v1/warehouse/product-gaps?missing=pack_gtin")
        .token(&editor.token)
        .send(&w.app)
        .await;
    let row = report["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["sku_id"] == s.sku.to_string())
        .expect("the SKU")
        .clone();
    assert_eq!(row["missing"], json!(["pack_gtin"]), "{row}");
    let (status, _) = Call::get("/api/v1/warehouse/product-gaps?missing=colour")
        .token(&editor.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
