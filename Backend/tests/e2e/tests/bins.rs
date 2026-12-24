//! Sites, zones, bins and labels over HTTP (warehouse plan Phase 2, "done when"): the generator
//! makes exactly the plan's counts with no code twice; stock totals are unchanged; an old bin
//! label finds its new bin; labels print the codes and, in demo mode, the demo mark. Also who
//! may generate and print, retiring bins, and site codes at branches.
//!
//! Codes and GLNs are the plan's demo values (GS1 example prefix 952). Products are made up.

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

fn bins_path(branch: &medina_application::ports::store::Branch, tail: &str) -> String {
    format!("/api/v1/branches/{}/{tail}", branch.id.as_uuid())
}

async fn hq_layout(w: &World, token: &str) -> Value {
    let (s, layout) = Call::get("/api/v1/warehouse/bin-layouts/hq")
        .token(token)
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{layout}");
    layout
}

async fn generate(w: &World, token: &str, key: &str, ranges: Value) -> (StatusCode, Value) {
    Call::post(bins_path(&w.main, "bins/generate"))
        .token(token)
        .idempotency(key)
        .json(json!({"ranges": ranges}))
        .send(&w.app)
        .await
}

/// Only the layout's ranges for `zones`, to keep a test quick.
fn only(layout: &Value, zones: &[&str]) -> Value {
    Value::Array(
        layout
            .as_array()
            .expect("ranges")
            .iter()
            .filter(|r| zones.contains(&r["zone"].as_str().unwrap_or_default()))
            .cloned()
            .collect(),
    )
}

async fn save_site(w: &World, admin: &TestUser, branch_id: Uuid, changes: Value) {
    let (s, body) = Call::patch(format!("/api/v1/compliance/sites/{branch_id}"))
        .token(&admin.token)
        .json(json!({"expected_version": 0, "changes": changes, "reason": "demo seed"}))
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
}

async fn total_stock(w: &World) -> (i64, i64) {
    sqlx::query_as(
        "SELECT COALESCE(sum(quantity), 0)::bigint, count(*) FROM stock_balances
         WHERE organization_id = $1",
    )
    .bind(w.org.id.as_uuid())
    .fetch_one(&w.pool)
    .await
    .expect("stock")
}

async fn location_id(w: &World, code: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM locations WHERE organization_id = $1 AND code = $2")
        .bind(w.org.id.as_uuid())
        .bind(code)
        .fetch_one(&w.pool)
        .await
        .expect("location")
}

/// Receives `boxes` of a made-up product into `location` at MAIN, as a goods receipt posts.
async fn stock_in(
    w: &World,
    sku: Uuid,
    location: Uuid,
    boxes: i64,
) -> Result<(), medina_application::AppError> {
    let clerk_user = w
        .user(
            &format!("clerk-{location}@medina.test"),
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
                lot_number: LotNumber::parse("SYNBIN-1").expect("lot"),
                expiry: Expiry::parse("2030-06").expect("expiry"),
                manufactured_on: None,
            },
            bucket: StockBucket::Available,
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
        .map(|_| ())
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_hq_layout_makes_the_plans_bins_once_and_moves_no_stock(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    // Stock that was there before bins: it must not move.
    let (s, store) = Call::post(bins_path(&w.main, "locations"))
        .token(&admin.token)
        .idempotency("store")
        .json(json!({"code": "MAIN.WH", "name": "Main warehouse", "location_type": "warehouse"}))
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{store}");
    let (sku, _) = Catalogue::new(&w).await.boxed_sku("Synbin").await;
    stock_in(
        &w,
        sku,
        store["id"].as_str().expect("id").parse().expect("uuid"),
        40,
    )
    .await
    .expect("stock in");
    let before = total_stock(&w).await;

    let layout = hq_layout(&w, &admin.token).await;
    let (s, dry) = Call::post(bins_path(&w.main, "bins/generate"))
        .token(&admin.token)
        .json(json!({"ranges": layout, "dry_run": true}))
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{dry}");
    assert_eq!(
        (dry["total"].as_i64(), dry["created"].as_i64()),
        (Some(2101), Some(0))
    );

    let (s, first) = generate(&w, &admin.token, "hq-1", layout.clone()).await;
    assert_eq!(s, StatusCode::OK, "{first}");
    assert_eq!(
        (first["total"].as_i64(), first["created"].as_i64()),
        (Some(2101), Some(2101))
    );
    // The same key replays; a new run makes nothing new.
    let (_, replay) = generate(&w, &admin.token, "hq-1", layout.clone()).await;
    assert_eq!(replay["created"], 2101);
    let (_, again) = generate(&w, &admin.token, "hq-2", layout).await;
    assert_eq!(
        (again["created"].as_i64(), again["already_there"].as_i64()),
        (Some(0), Some(2101))
    );

    let (s, zones) = Call::get(bins_path(&w.main, "zones"))
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{zones}");
    let count = |zone: &str| {
        zones["zones"]
            .as_array()
            .expect("zones")
            .iter()
            .find(|z| z["zone"] == zone)
            .map(|z| {
                (
                    z["bins"].as_i64().unwrap_or(0),
                    z["active"].as_i64().unwrap_or(0),
                )
            })
    };
    for (zone, n) in [
        ("H2-BULK", 252),
        ("H3-PICK", 1620),
        ("H3-CTRL", 60),
        ("H3-SLOW", 120),
        ("H1-RECV", 6),
        ("H1-COLD", 4),
        ("H1-RELS", 2),
        ("H1-UNEX", 2),
        ("H1-RETN", 2),
        ("H1-REJT", 4),
        ("H1-DISP", 11),
        ("H3-REFL", 3),
        ("H3-PACK", 3),
        ("H2-LIFT", 1),
    ] {
        assert_eq!(count(zone), Some((n, n)), "{zone}");
    }
    // Quarantine: 11 bins, the QA desk (A05) inactive.
    assert_eq!(count("H1-QUAR"), Some((11, 10)));
    // The old location stays, as its own unsorted zone, still holding its stock.
    let old = zones["zones"]
        .as_array()
        .expect("zones")
        .iter()
        .find(|z| z["zone"] == "MAIN.WH")
        .expect("MAIN.WH");
    assert_eq!(
        (old["zone_type"].as_str(), old["with_stock"].as_i64()),
        (Some("unsorted"), Some(1))
    );
    let codes: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT code) FROM locations WHERE organization_id = $1 AND zone_code IS NOT NULL",
    )
    .bind(w.org.id.as_uuid())
    .fetch_one(&w.pool)
    .await
    .expect("codes");
    assert_eq!(codes, 2101);
    assert_eq!(total_stock(&w).await, before, "stock totals are unchanged");

    // Pages of a zone come in walking order.
    let (s, page) = Call::get(format!(
        "{}?zone=H1-DISP&limit=5",
        bins_path(&w.main, "bins")
    ))
    .token(&admin.token)
    .send(&w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{page}");
    let first_codes: Vec<&str> = page["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|b| b["code"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        first_codes,
        [
            "H1-DISP-A01-1A",
            "H1-DISP-A02-1A",
            "H1-DISP-A03-1A",
            "H1-DISP-A04-1A",
            "H1-DISP-B01-1A"
        ]
    );
    assert!(page["next_cursor"].is_string());
}

#[sqlx::test(migrations = "../../migrations")]
async fn bins_need_the_right_people_and_a_site_code_at_a_branch(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    let layout = hq_layout(&w, &admin.token).await;
    let lift = only(&layout, &["LIFT"]);
    let operator = w
        .user("ops@medina.test", &["warehouse_operator"], &[w.main.id])
        .await;
    let head_a = w
        .user("head.a@medina.test", &["branch_manager"], &[w.br_a.id])
        .await;
    let head_main = w
        .user("head.main@medina.test", &["branch_manager"], &[w.main.id])
        .await;
    // Telesales staff read stock at their own branch only.
    let agent = w
        .user("agent@medina.test", &["telesales_agent"], &[w.br_b.id])
        .await;

    let (s, body) = generate(&w, &operator.token, "ops", lift.clone()).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, _) = generate(&w, &head_a.token, "head-a", lift.clone()).await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "a head of one branch is refused at another"
    );
    let (s, body) = generate(&w, &head_main.token, "head-main", lift).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, _) = Call::get(bins_path(&w.main, "zones"))
        .token(&agent.token)
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // The warehouse operator reads and prints, but does not generate.
    let (s, _) = Call::get(bins_path(&w.main, "zones"))
        .token(&operator.token)
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _, _) = Call::get(format!(
        "{}?zone=H2-LIFT",
        bins_path(&w.main, "bins/labels")
    ))
    .token(&operator.token)
    .send_raw(&w.app)
    .await;
    assert_eq!(s, StatusCode::OK);

    // A branch: its bins start with its three-letter site code, and it has no halls.
    let pick = json!([{"zone": "PICK", "zone_type": "pick", "aisles": "A", "bay_from": 1,
                       "bay_to": 3, "positions": "A-B", "single_sku": true}]);

    let (s, body) = branch_gen(&w, &head_a.token, "a-1", &pick).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "branch_id");
    save_site(
        &w,
        &admin,
        w.br_a.id.as_uuid(),
        json!({"site.site_code": "NKU", "site.town": "Nakuru", "site.etims_branch_id": "01"}),
    )
    .await;
    let (s, body) = branch_gen(
        &w,
        &head_a.token,
        "a-2",
        &json!([{"zone": "PICK", "zone_type": "pick",
        "hall": 1, "aisles": "A", "bay_from": 1, "bay_to": 3}]),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "ranges[0].hall");
    let (s, body) = branch_gen(&w, &head_a.token, "a-3", &pick).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["created"], 6);
    let (_, zones) = Call::get(bins_path(&w.br_a, "zones"))
        .token(&head_a.token)
        .send(&w.app)
        .await;
    assert_eq!(zones["site"]["code_prefix"], "NKU");
    assert_eq!(zones["zones"][0]["zone"], "NKU-PICK");

    // Another organization cannot reach these bins.
    let other = w
        .user_in(
            &w.other_org,
            "other@other.test",
            &["system_admin"],
            &[w.other_branch.id],
        )
        .await;
    let (s, _) = Call::get(bins_path(&w.main, "zones"))
        .token(&other.token)
        .send(&w.app)
        .await;
    assert!(
        matches!(s, StatusCode::FORBIDDEN | StatusCode::NOT_FOUND),
        "{s}"
    );
    let (s, _) = Call::get("/api/v1/locations/lookup?code=NKU-PICK-A01-1A")
        .token(&other.token)
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

async fn branch_gen(w: &World, token: &str, key: &str, ranges: &Value) -> (StatusCode, Value) {
    Call::post(bins_path(&w.br_a, "bins/generate"))
        .token(token)
        .idempotency(key)
        .json(json!({"ranges": ranges}))
        .send(&w.app)
        .await
}

/// Win-ANSI hex of the demo mark, as the PDF writes a string with an en dash.
fn demo_mark_hex() -> String {
    "DEMO \u{2013} NOT FOR REAL STOCK"
        .chars()
        .map(|c| {
            if c == '\u{2013}' {
                "96".to_owned()
            } else {
                format!("{:02X}", c as u32)
            }
        })
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn labels_and_signs_print_their_codes_and_the_demo_mark(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    let layout = hq_layout(&w, &admin.token).await;
    let (s, _) = generate(&w, &admin.token, "quar", only(&layout, &["QUAR"])).await;
    assert_eq!(s, StatusCode::OK);
    let operator = w
        .user("ops@medina.test", &["warehouse_operator"], &[w.main.id])
        .await;

    let (s, headers, pdf) = Call::get(format!(
        "{}?zone=H1-QUAR",
        bins_path(&w.main, "bins/labels")
    ))
    .token(&operator.token)
    .send_raw(&w.app)
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/pdf");
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("(H1-QUAR-A01-1A)") && text.contains("(H1-QUAR-C01-1A)"));
    // The QA desk is inactive: no label for it.
    assert!(!text.contains("(H1-QUAR-A05-1A)"));
    let hex = demo_mark_hex();
    assert!(text.to_uppercase().contains(&hex), "the demo mark");

    let (s, _, signs) = Call::get(format!(
        "{}?zone=H1-QUAR",
        bins_path(&w.main, "bins/aisle-signs")
    ))
    .token(&operator.token)
    .send_raw(&w.app)
    .await;
    assert_eq!(s, StatusCode::OK);
    let signs = String::from_utf8_lossy(&signs);
    assert!(
        signs.contains("(H1-QUAR-A)")
            && signs.contains("(H1-QUAR-B)")
            && signs.contains("(H1-QUAR-C)")
    );

    let (s, body) = Call::get(format!(
        "{}?zone=H9-NONE",
        bins_path(&w.main, "bins/labels")
    ))
    .token(&operator.token)
    .send(&w.app)
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // A zone sign: issued by the head of the main warehouse, printed by the operator.
    save_site(
        &w,
        &admin,
        w.main.id.as_uuid(),
        json!({"site.site_code": "HQ", "site.town": "Nairobi", "site.gln": "9521234000013"}),
    )
    .await;
    let head_main = w
        .user("head.main@medina.test", &["branch_manager"], &[w.main.id])
        .await;
    let (s, label) = Call::post("/api/v1/compliance/labels")
        .token(&head_main.token)
        .idempotency("zone-sign")
        .json(json!({"branch_id": w.main.id.as_uuid(), "kind": "zone", "zone": "H1-QUAR"}))
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{label}");
    let (s, _) = Call::post("/api/v1/compliance/labels")
        .token(&head_main.token)
        .idempotency("ship-to")
        .json(json!({"branch_id": w.main.id.as_uuid(), "kind": "ship_to"}))
        .send(&w.app)
        .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "ship-to labels stay with compliance"
    );
    let path = format!(
        "/api/v1/compliance/labels/{}/pdf",
        label["id"].as_str().expect("id")
    );
    let (s, headers, sign) = Call::get(&path)
        .token(&operator.token)
        .send_raw(&w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(headers["content-type"], "application/pdf");
    let sign = String::from_utf8_lossy(&sign);
    assert!(sign.contains("(414)9521234000013(254)H1-QUAR"));
    assert!(sign.contains("(QUARANTINE)"));
    assert!(sign.to_uppercase().contains(&hex));
    let agent = w
        .user("agent@medina.test", &["telesales_agent"], &[w.main.id])
        .await;
    let (s, _) = Call::get(&path).token(&agent.token).send(&w.app).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_old_label_finds_its_new_bin_and_a_bin_with_stock_stays_open(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    let layout = hq_layout(&w, &admin.token).await;
    let (s, old) = Call::post(bins_path(&w.main, "locations"))
        .token(&admin.token)
        .idempotency("old")
        .json(json!({"code": "MAIN-BULK-A03-2B", "name": "Old rack", "location_type": "store"}))
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{old}");
    let (s, _) = generate(&w, &admin.token, "bulk", only(&layout, &["BULK"])).await;
    assert_eq!(s, StatusCode::OK);
    let new_bin = location_id(&w, "H2-BULK-A03-2B").await;
    let alias = |reason: &'static str| {
        Call::post(format!("/api/v1/locations/{new_bin}/aliases"))
            .token(&admin.token)
            .json(json!({"alias": "main-bulk-a03-2b", "reason": reason}))
    };

    // While the old location is open, its code is its own.
    let (s, body) = alias("racks renumbered").send(&w.app).await;
    assert_eq!(
        (s, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("ALIAS_IS_LIVE"))
    );
    let old_id = old["id"].as_str().expect("id");
    let retire = |id: String, version: i64| {
        Call::patch(format!("/api/v1/locations/{id}/active"))
            .token(&admin.token)
            .json(
                json!({"active": false, "expected_version": version, "reason": "replaced by bins"}),
            )
    };
    let (s, body) = retire(old_id.to_owned(), 7).send(&w.app).await;
    assert_eq!(s, StatusCode::CONFLICT, "stale version: {body}");
    let (s, body) = retire(old_id.to_owned(), 1).send(&w.app).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["active"], false);
    let (s, body) = alias("racks renumbered").send(&w.app).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    assert_eq!(body["aliases"], json!(["MAIN-BULK-A03-2B"]));
    let (s, body) = alias("again").send(&w.app).await;
    assert_eq!(
        (s, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("DUPLICATE_ALIAS"))
    );

    // Scanning the old label finds the new bin.
    let operator = w
        .user("ops@medina.test", &["warehouse_operator"], &[w.main.id])
        .await;
    let (s, found) = Call::get("/api/v1/locations/lookup?code=MAIN-BULK-A03-2B")
        .token(&operator.token)
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{found}");
    assert_eq!(found["location"]["code"], "H2-BULK-A03-2B");
    assert_eq!(found["via_alias"], "MAIN-BULK-A03-2B");
    let (_, direct) = Call::get("/api/v1/locations/lookup?code=h2-bulk-a03-2b")
        .token(&operator.token)
        .send(&w.app)
        .await;
    assert_eq!(
        (
            direct["location"]["code"].as_str(),
            direct["via_alias"].is_null()
        ),
        (Some("H2-BULK-A03-2B"), true)
    );
    let (s, _) = Call::get("/api/v1/locations/lookup?code=H2-BULK-Z99-9Z")
        .token(&operator.token)
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = Call::post(format!("/api/v1/locations/{new_bin}/aliases"))
        .token(&operator.token)
        .json(json!({"alias": "OLD-9", "reason": "x"}))
        .send(&w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "the operator does not map codes");

    // A bin holding stock cannot be retired; a retired bin takes no stock.
    let (sku, _) = Catalogue::new(&w).await.boxed_sku("Synbin").await;
    let full = location_id(&w, "H2-BULK-A01-1A").await;
    stock_in(&w, sku, full, 5).await.expect("stock in");
    let (s, body) = retire(full.to_string(), 1).send(&w.app).await;
    assert_eq!(
        (s, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("BIN_HAS_STOCK"))
    );
    let empty = location_id(&w, "H2-BULK-A02-1A").await;
    let (s, _) = retire(empty.to_string(), 1).send(&w.app).await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        stock_in(&w, sku, empty, 5).await.is_err(),
        "a retired bin takes no stock"
    );
}
