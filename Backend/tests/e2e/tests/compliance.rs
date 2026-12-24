//! Compliance and codes over HTTP (warehouse plan section 9, Phase 1 "done when"): an admin
//! changes a GLN and sees history; a wrong check digit is refused; a non-admin is refused by
//! the API; go-live is refused while any 952 or DEMO value remains; a label issued earlier
//! keeps its original code. Also the demo blocks, duplicates, flags and the two-person go-live.
//!
//! GLNs and codes are the plan's demo values (GS1 example prefix 952).

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

const SETTINGS: &str = "/api/v1/compliance/settings";
const LABELS: &str = "/api/v1/compliance/labels";
const GO_LIVE: &str = "/api/v1/compliance/go-live";

fn site(_w: &World, branch: &medina_application::ports::store::Branch) -> String {
    format!("/api/v1/compliance/sites/{}", branch.id.as_uuid())
}

fn error_fields(body: &Value) -> Vec<String> {
    body["details"]["fields"]
        .as_array()
        .map(|f| {
            f.iter()
                .map(|f| f["field"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

async fn save_site(w: &World, admin: &TestUser, path: &str, version: i64, changes: Value) -> Value {
    let (status, body) = Call::patch(path)
        .token(&admin.token)
        .json(json!({"expected_version": version, "changes": changes, "reason": "demo seed"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// HQ, Nakuru and Kericho with the plan's demo values.
async fn demo_sites(w: &World, admin: &TestUser) {
    save_site(
        w,
        admin,
        &site(w, &w.main),
        0,
        json!({"site.site_code": "HQ", "site.town": "Nairobi", "site.gln": "9521234000013",
               "site.ppb_licence_no": "DEMO-PPB-PREM-0001", "site.ppb_licence_expires_on": "2027-12-31"}),
    )
    .await;
    save_site(
        w,
        admin,
        &site(w, &w.br_a),
        0,
        json!({"site.site_code": "NKU", "site.town": "Nakuru", "site.gln": "9521234000112",
               "site.etims_branch_id": "01", "site.route_code": "A", "site.route_stop": "1",
               "site.ppb_licence_no": "DEMO-PPB-PREM-0002", "site.ppb_licence_expires_on": "2027-12-31"}),
    )
    .await;
    save_site(
        w,
        admin,
        &site(w, &w.br_b),
        0,
        json!({"site.site_code": "KCO", "site.town": "Kericho", "site.gln": "9521234000129",
               "site.etims_branch_id": "02", "site.ppb_licence_no": "DEMO-PPB-PREM-0003",
               "site.ppb_licence_expires_on": "2027-12-31"}),
    )
    .await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_admin_changes_a_gln_and_sees_history(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    demo_sites(&w, &admin).await;
    let path = site(&w, &w.br_a);
    let (_, before) = Call::get(&path).token(&admin.token).send(&w.app).await;
    assert_eq!(before["values"]["site.gln"], "9521234000112");
    assert_eq!(before["version"], 1);

    let after = save_site(&w, &admin, &path, 1, json!({"site.gln": "9521234000143"})).await;
    assert_eq!(after["values"]["site.gln"], "9521234000143");
    assert_eq!(after["version"], 2);

    let (status, page) = Call::get(format!(
        "/api/v1/compliance/history?branch_id={}&setting=site.gln",
        w.br_a.id.as_uuid()
    ))
    .token(&admin.token)
    .send(&w.app)
    .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let items = page["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "first save and the change: {page}");
    assert_eq!(items[0]["old_value"], "9521234000112");
    assert_eq!(items[0]["new_value"], "9521234000143");
    assert_eq!(items[0]["branch_code"], "BR-A");
    assert_eq!(items[0]["reason"], "demo seed");
    assert_eq!(items[0]["changed_by_name"], "Admin");
    assert_eq!(items[1]["old_value"], Value::Null);

    // Nothing in the history is ever rewritten.
    let rewrite = sqlx::query("UPDATE compliance_settings_history SET new_value = 'x'")
        .execute(&w.pool)
        .await;
    assert!(rewrite.is_err(), "history is append-only");

    // A stale version is refused.
    let (status, body) = Call::patch(&path)
        .token(&admin.token)
        .json(
            json!({"expected_version": 1, "changes": {"site.town": "Nakuru town"}, "reason": "x"}),
        )
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn wrong_check_digits_and_shared_codes_are_refused(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    demo_sites(&w, &admin).await;
    let path = site(&w, &w.br_a);

    let (status, body) = Call::patch(&path)
        .token(&admin.token)
        .json(json!({"expected_version": 1, "changes": {"site.gln": "9521234000113"}, "reason": "typo"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_fields(&body), ["changes.site.gln"]);
    assert!(body.to_string().contains("should be 2"), "{body}");

    for (changes, code) in [
        (json!({"site.gln": "9521234000129"}), "DUPLICATE_GLN"),
        (json!({"site.etims_branch_id": "02"}), "DUPLICATE_ETIMS_ID"),
        (json!({"site.site_code": "KCO"}), "DUPLICATE_SITE_CODE"),
    ] {
        let (status, body) = Call::patch(&path)
            .token(&admin.token)
            .json(json!({"expected_version": 1, "changes": changes, "reason": "clash"}))
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["code"], code);
    }

    // A branch needs three letters and, because it sells, an eTIMS ID.
    let (status, body) = Call::patch(&path)
        .token(&admin.token)
        .json(
            json!({"expected_version": 1, "changes": {"site.etims_branch_id": ""}, "reason": "x"}),
        )
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_fields(&body), ["changes.site.etims_branch_id"]);

    // The organization's prefix is checked as well.
    let (_, s) = Call::get(SETTINGS).token(&admin.token).send(&w.app).await;
    let (status, body) = Call::patch(SETTINGS)
        .token(&admin.token)
        .json(json!({"expected_version": s["version"], "changes": {"gs1.company_prefix": "95A1234"}, "reason": "x"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_fields(&body), ["changes.gs1.company_prefix"]);

    // The parser gives the digit that was expected.
    let (status, body) = Call::post("/api/v1/gs1/parse")
        .token(&admin.token)
        .json(json!({"text": "(01)09521234001011"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["code"], "GS1_INVALID");
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_an_admin_changes_settings(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    demo_sites(&w, &admin).await;
    let warehouse = w
        .user("wh@medina.test", &["warehouse_operator"], &[w.main.id])
        .await;
    let quality = w
        .user("qa@medina.test", &["quality_officer"], &[w.main.id])
        .await;
    let finance = w.user("fin@medina.test", &["finance_officer"], &[]).await;

    for user in [&warehouse, &quality, &finance] {
        let (status, body) = Call::patch(SETTINGS)
            .token(&user.token)
            .json(json!({"expected_version": 1, "changes": {"storage.readings_per_day": "3"}, "reason": "x"}))
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{} {body}", user.email);
        let (status, _) = Call::patch(site(&w, &w.br_a))
            .token(&user.token)
            .json(json!({"expected_version": 1, "changes": {"site.town": "x"}, "reason": "x"}))
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}", user.email);
        let (status, _) = Call::post(LABELS)
            .token(&user.token)
            .idempotency("k1")
            .json(json!({"branch_id": w.br_a.id.as_uuid(), "kind": "ship_to"}))
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{}", user.email);
    }
    // Quality and finance view (plan 9.1); the warehouse does not.
    for user in [&quality, &finance] {
        let (status, _) = Call::get(SETTINGS).token(&user.token).send(&w.app).await;
        assert_eq!(status, StatusCode::OK, "{}", user.email);
    }
    let (status, _) = Call::get(SETTINGS)
        .token(&warehouse.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Everyone sees the demo banner.
    let (status, body) = Call::get("/api/v1/compliance/status")
        .token(&warehouse.token)
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mode"], "demo");
    assert_eq!(body["watermark"], "DEMO – NOT FOR REAL STOCK");
}

#[sqlx::test(migrations = "../../migrations")]
async fn demo_mode_blocks_ppb_reporting_and_production_etims(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    let (_, s) = Call::get(SETTINGS).token(&admin.token).send(&w.app).await;
    assert_eq!(s["values"]["gs1.mode"], "demo");
    assert_eq!(s["values"]["gs1.company_prefix"], "9521234");
    assert_eq!(s["values"]["licence.warn_days"], "90, 60, 30, 7");
    for (key, value) in [
        ("ppb.reporting_mode", "api"),
        ("etims.environment", "production"),
    ] {
        let (status, body) = Call::patch(SETTINGS)
            .token(&admin.token)
            .json(
                json!({"expected_version": s["version"], "changes": {key: value}, "reason": "try"}),
            )
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(error_fields(&body), [format!("changes.{key}")]);
    }
    // Read-only keys never change through settings.
    for key in ["gs1.mode", "gs1.sscc_next_serial"] {
        let (status, _) = Call::patch(SETTINGS)
            .token(&admin.token)
            .json(json!({"expected_version": s["version"], "changes": {key: "live"}, "reason": "try"}))
            .send(&w.app)
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{key}");
    }
    // The database holds the same line.
    let direct = sqlx::query(
        "UPDATE organization_compliance SET etims_environment = 'production' WHERE organization_id = $1",
    )
    .bind(w.org.id.as_uuid())
    .execute(&w.pool)
    .await;
    assert!(direct.is_err(), "demo blocks hold in the database");

    let (status, body) = Call::patch(SETTINGS)
        .token(&admin.token)
        .json(json!({"expected_version": s["version"], "changes": {"storage.readings_per_day": "3", "expiry.warn_days": "30,180, 90"}, "reason": "owner"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["values"]["expiry.warn_days"], "180, 90, 30");
    let (_, page) = Call::get("/api/v1/compliance/history")
        .token(&admin.token)
        .send(&w.app)
        .await;
    let settings: Vec<&str> = page["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|i| i["setting"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(settings, ["storage.readings_per_day"], "only what changed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_label_keeps_the_code_it_was_issued_with(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    demo_sites(&w, &admin).await;

    let issue = |key: &'static str, body: Value| {
        let app = w.app.clone();
        let token = admin.token.clone();
        async move {
            Call::post(LABELS)
                .token(&token)
                .idempotency(key)
                .json(body)
                .send(&app)
                .await
        }
    };
    let (status, ship) = issue(
        "ship-1",
        json!({"branch_id": w.br_a.id.as_uuid(), "kind": "ship_to"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{ship}");
    assert_eq!(ship["element_string"], "(410)9521234000112");
    assert_eq!(ship["town"], "Nakuru");
    assert_eq!(ship["demo"], true);
    let (_, zone) = issue(
        "zone-1",
        json!({"branch_id": w.main.id.as_uuid(), "kind": "zone", "zone": "H1-QUAR"}),
    )
    .await;
    assert_eq!(zone["element_string"], "(414)9521234000013(254)H1-QUAR");
    let (_, box1) = issue(
        "box-1",
        json!({"branch_id": w.main.id.as_uuid(), "kind": "sscc"}),
    )
    .await;
    assert_eq!(
        box1["sscc"], "395212340000010013",
        "plan section 16 test pallet: {box1}"
    );
    // A replay returns the same label and takes no serial.
    let (_, again) = issue(
        "box-1",
        json!({"branch_id": w.main.id.as_uuid(), "kind": "sscc"}),
    )
    .await;
    assert_eq!(again["id"], box1["id"]);
    let (_, box2) = issue(
        "box-2",
        json!({"branch_id": w.main.id.as_uuid(), "kind": "sscc"}),
    )
    .await;
    assert_ne!(box2["sscc"], box1["sscc"]);
    let (_, s) = Call::get(SETTINGS).token(&admin.token).send(&w.app).await;
    assert_eq!(s["values"]["gs1.sscc_next_serial"], "1003");

    // New GLN and prefix: old labels do not move.
    save_site(
        &w,
        &admin,
        &site(&w, &w.br_a),
        1,
        json!({"site.gln": "9521234000143"}),
    )
    .await;
    let (status, body) = Call::patch(SETTINGS)
        .token(&admin.token)
        .json(json!({"expected_version": s["version"], "changes": {"gs1.company_prefix": "9529999"}, "reason": "new prefix"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, kept) = Call::get(format!("{LABELS}/{}", ship["id"].as_str().unwrap()))
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(kept["element_string"], "(410)9521234000112");
    let (_, kept_box) = Call::get(format!("{LABELS}/{}", box1["id"].as_str().unwrap()))
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(kept_box["sscc"], "395212340000010013");
    let (_, fresh) = issue(
        "ship-2",
        json!({"branch_id": w.br_a.id.as_uuid(), "kind": "ship_to"}),
    )
    .await;
    assert_eq!(fresh["element_string"], "(410)9521234000143");
    let (_, list) = Call::get(format!("{LABELS}?demo_only=true"))
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(list["items"].as_array().map(Vec::len), Some(5));
    let edit = sqlx::query("UPDATE issued_labels SET element_string = '(410)0'")
        .execute(&w.pool)
        .await;
    assert!(edit.is_err(), "labels never change");
}

#[sqlx::test(migrations = "../../migrations")]
async fn feature_flags_switch_per_site_with_history(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    let path = format!("{}/features/bins", site(&w, &w.br_a));
    let (status, body) = Call::put(&path)
        .token(&admin.token)
        .json(json!({"enabled": true, "reason": "pilot at Nakuru"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["features"], json!(["bins"]));
    let (_, other) = Call::get(site(&w, &w.br_b))
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(other["features"], json!([]));
    let (status, _) = Call::put(format!("{}/features/teleport", site(&w, &w.br_a)))
        .token(&admin.token)
        .json(json!({"enabled": true, "reason": "x"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, page) = Call::get("/api/v1/compliance/history?setting=feature.bins")
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(page["items"][0]["new_value"], "true");
    assert_eq!(page["items"][0]["reason"], "pilot at Nakuru");
}

async fn go_live_step(w: &World, user: &TestUser, path: &str, key: &str) -> (StatusCode, Value) {
    Call::post(path)
        .token(&user.token)
        .idempotency(key)
        .json(json!({"expected_version": 1}))
        .send(&w.app)
        .await
}

#[sqlx::test(migrations = "../../migrations")]
async fn go_live_is_refused_while_demo_values_remain(pool: PgPool) {
    let w = World::new(pool).await;
    let admin = w.admin("admin@medina.test").await;
    let second = w.admin("admin2@medina.test").await;
    demo_sites(&w, &admin).await;

    let (_, checklist) = Call::get(GO_LIVE).token(&admin.token).send(&w.app).await;
    let codes: Vec<&str> = checklist["blockers"]
        .as_array()
        .expect("blockers")
        .iter()
        .map(|b| b["code"].as_str().unwrap_or_default())
        .collect();
    for expected in [
        "DEMO_PREFIX",
        "LAYOUT_NOT_CONFIRMED",
        "DEMO_GLN",
        "DEMO_VALUE",
    ] {
        assert!(codes.contains(&expected), "{expected} in {codes:?}");
    }
    let (status, body) = Call::post(GO_LIVE)
        .token(&admin.token)
        .idempotency("live-1")
        .json(json!({"reason": "ready"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "GO_LIVE_BLOCKED");

    // Real values everywhere (a made-up 616 prefix and licence numbers, test only).
    let (_, s) = Call::get(SETTINGS).token(&admin.token).send(&w.app).await;
    let (status, body) = Call::patch(SETTINGS)
        .token(&admin.token)
        .json(json!({"expected_version": s["version"],
                     "changes": {"gs1.company_prefix": "6161234", "layout.confirmed": "true"},
                     "reason": "real prefix"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (branch, gln, licence) in [
        (&w.main, "6161234000014", "PPB/WH/0001"),
        (&w.br_a, "6161234000021", "PPB/RP/0002"),
        (&w.br_b, "6161234000038", "PPB/RP/0003"),
    ] {
        save_site(
            &w,
            &admin,
            &site(&w, branch),
            1,
            json!({"site.gln": gln, "site.ppb_licence_no": licence}),
        )
        .await;
    }
    // Selling branches still need their own till and Gulf account (plan `finance-revision`
    // F1); the main warehouse sells nothing.
    let blockers = |c: &serde_json::Value| -> Vec<(String, String)> {
        c["blockers"]
            .as_array()
            .expect("blockers")
            .iter()
            .map(|b| {
                (
                    b["code"].as_str().unwrap_or_default().to_owned(),
                    b["site"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    };
    let (_, checklist) = Call::get(GO_LIVE).token(&admin.token).send(&w.app).await;
    let missing = |code: &str| {
        ["BR-A", "BR-A", "BR-B", "BR-B"]
            .map(|b| (code.to_owned(), b.to_owned()))
            .to_vec()
    };
    assert_eq!(blockers(&checklist), missing("PAYMENT_ACCOUNT_MISSING"));
    // Demo numbers block too. Finance proposes them, the director approves.
    let finance = w.user("money@medina.test", &["finance_officer"], &[]).await;
    let director = w.user("boss@medina.test", &["director"], &[]).await;
    let demo = approve_payment_accounts(&w.app, &finance.token, &director.token).await;
    let (_, checklist) = Call::get(GO_LIVE).token(&admin.token).send(&w.app).await;
    let mut want = vec![
        ("DEMO_PAYMENT_ACCOUNT".to_owned(), "MAIN".to_owned()),
        ("DEMO_PAYMENT_ACCOUNT".to_owned(), "MAIN".to_owned()),
    ];
    want.extend(missing("DEMO_PAYMENT_ACCOUNT"));
    let mut got = blockers(&checklist);
    got.sort();
    want.sort();
    assert_eq!(got, want, "{checklist}");
    // Real numbers (made up, test only): nothing left.
    let mut real = demo.clone();
    for (i, a) in real["accounts"]
        .as_array_mut()
        .expect("accounts")
        .iter_mut()
        .enumerate()
    {
        a["number"] = if a["kind"] == "mpesa_till" {
            json!(format!("51234{i:02}"))
        } else {
            json!(format!("09003648{i:02}"))
        };
    }
    approve_payment_accounts_value(&w.app, &finance.token, &director.token, real).await;
    // The other organization's branch is not ours: it never blocks us.
    let (_, checklist) = Call::get(GO_LIVE).token(&admin.token).send(&w.app).await;
    assert_eq!(checklist["blockers"], json!([]), "{checklist}");

    let (status, request) = Call::post(GO_LIVE)
        .token(&admin.token)
        .idempotency("live-2")
        .json(json!({"reason": "real codes in place"}))
        .send(&w.app)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{request}");
    let path = |step: &str| format!("{GO_LIVE}/{}/{step}", request["id"].as_str().unwrap());
    let (status, body) = go_live_step(&w, &admin, &path("approve"), "a1").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "two people: {body}");
    assert_eq!(body["code"], "SELF_APPROVAL");
    let (status, body) = go_live_step(&w, &second, &path("approve"), "a2").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "approved");
    let (_, status_now) = Call::get("/api/v1/compliance/status")
        .token(&admin.token)
        .send(&w.app)
        .await;
    assert_eq!(status_now["mode"], "live");
    assert_eq!(status_now["watermark"], Value::Null);

    // Going back to demo is refused even straight in the database.
    let back = sqlx::query(
        "UPDATE organization_compliance SET gs1_mode = 'demo' WHERE organization_id = $1",
    )
    .bind(w.org.id.as_uuid())
    .execute(&w.pool)
    .await;
    assert!(back.is_err(), "no demo after live");
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_database_check_digit_matches_the_gs1_module(pool: PgPool) {
    for digits in [
        "9521234000013",
        "9521234000014",
        "395212340000010013",
        "395212340000010014",
        "09521234001010",
        "96385074",
        "12",
        "1x3",
    ] {
        let sql: bool = sqlx::query_scalar("SELECT public.gs1_check_digit_ok($1)")
            .bind(digits)
            .fetch_one(&pool)
            .await
            .expect("query");
        assert_eq!(sql, medina_domain::gs1::check_digit_ok(digits), "{digits}");
    }
}
