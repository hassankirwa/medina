//! Product VAT classes (plan `finance-revision` 10B, F4; ADR 0021): proposed by finance and
//! approved by a second person; an approved class decides each invoice line's VAT (exempt
//! lines carry none, standard lines 16%); with `vat.classes_required` on, an unclassified
//! product is neither confirmed on an order nor invoiced; a month's sales by VAT treatment.
//!
//! Fixtures are synthetic; prices and rates are test values.

mod invoice_floor;

use invoice_floor::*;

const CLASSES: &str = "/api/v1/finance/vat-classes";

/// A second product sold by the strip of 10 at 50.00, with 20 boxes in the MAIN store.
async fn second_product(f: &Floor) -> (Uuid, Uuid) {
    let cat = Catalogue {
        w: &f.w,
        maker: f.w.user("maker2@example.test", CATALOGUE_EDITOR, &[]).await,
        checker: f
            .w
            .user("checker2@example.test", CATALOGUE_EDITOR, &[])
            .await,
    };
    let (sku, _) = cat.boxed_sku("Synthtax").await;
    let product: Uuid = sqlx::query_scalar("SELECT product_id FROM skus WHERE id = $1")
        .bind(sku)
        .fetch_one(&f.w.pool)
        .await
        .expect("product");
    sqlx::query(
        "INSERT INTO sku_costs (organization_id, sku_id, average_cost, version)
         VALUES ($1, $2, 2.00, 1)",
    )
    .bind(f.w.org.id.as_uuid())
    .bind(sku)
    .execute(&f.w.pool)
    .await
    .expect("cost");
    let today = f.today().await;
    let (s, mut change) = f
        .post(
            &f.finance,
            CHANGES,
            "second-list",
            json!({"sku_id": sku, "effective_from": today, "reason": "List price",
                   "lines": [{"level": "wholesale", "unit_code": "strip", "price": "50"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{change}");
    for (who, step) in [(&f.finance, "submit"), (&f.director, "approve")] {
        let (s, body) = f
            .post(
                who,
                &format!("{CHANGES}/{}/{step}", id(&change)),
                &format!("second-{step}"),
                json!({"expected_version": version(&change)}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
        change = body;
    }
    let meta = CommandMeta {
        organization_id: f.w.org.id,
        actor: Actor::User {
            user_id: f.clerk.user_id,
            session_id: None,
        },
        request_id: None,
        idempotency: None,
    };
    post_stock(
        &f.w.directory,
        &f.clerk,
        &meta,
        &NewPosting {
            site: f.w.main.id,
            kind: PostingKind::Receipt,
            source: PostingSource {
                kind: "goods_receipt".into(),
                id: Uuid::now_v7(),
            },
            reason: None,
            lines: vec![PostingLine {
                location_id: f.store,
                sku_id: SkuId::from_uuid(sku),
                batch: BatchRef::Lot {
                    lot_number: LotNumber::parse("TAX-1").expect("lot"),
                    expiry: Expiry::parse("2031-06-30").expect("expiry"),
                    manufactured_on: None,
                },
                bucket: StockBucket::Available,
                quantity: 20,
                unit: UnitCode::parse("unit", "box").expect("unit"),
            }],
        },
    )
    .await
    .expect("receipt");
    (product, sku)
}

async fn propose(f: &Floor, who: &TestUser, k: &str, proposals: Value) -> (StatusCode, Value) {
    f.post(who, CLASSES, k, json!({ "proposals": proposals }))
        .await
}

async fn decide(
    f: &Floor,
    who: &TestUser,
    k: &str,
    class: &Value,
    action: &str,
    note: Option<&str>,
) -> (StatusCode, Value) {
    f.post(
        who,
        &format!("{CLASSES}/{}/decision", id(class)),
        k,
        json!({"action": action, "expected_version": class["version"], "note": note}),
    )
    .await
}

/// An order of one box of the first product and one strip of the second, confirmed and
/// handed over at the counter.
async fn mixed_order(f: &Floor, k: &str, customer: &str, second: Uuid) -> (StatusCode, Value) {
    let (s, o) = f
        .post(
            &f.seller,
            ORDERS,
            k,
            json!({"customer_id": customer, "site_id": f.w.main.id,
                   "channel": "phone", "source_reference": "0700 000 000",
                   "fulfilment": "collect",
                   "lines": [{"sku_id": f.sku, "unit_code": "box", "quantity": 1},
                             {"sku_id": second, "unit_code": "strip", "quantity": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{o}");
    f.post(
        &f.seller,
        &format!("{ORDERS}/{}/confirm", id(&o)),
        &format!("{k}-confirm"),
        json!({"expected_version": version(&o)}),
    )
    .await
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_approved_class_decides_each_lines_vat(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    // The settings' default is 16%: only the class makes the first product exempt.
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 10).await;
    let (second_product_id, second_sku) = second_product(&f).await;
    let customer = f.customer("Example Pharmacy").await;
    let admin = f.w.admin("admin@example.test").await;

    // Classes required: an order of unclassified products is refused.
    let (_, settings) = Call::get("/api/v1/compliance/settings")
        .token(&admin.token)
        .send(&f.w.app)
        .await;
    let (s, body) = Call::patch("/api/v1/compliance/settings")
        .token(&admin.token)
        .json(json!({"expected_version": settings["version"],
                     "changes": {"vat.classes_required": "true"},
                     "reason": "No product sold without a VAT class"}))
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (s, refused) = mixed_order(&f, "order-early", &customer, second_sku).await;
    assert_eq!(refused["code"], "PRODUCT_NOT_CLASSIFIED", "{s} {refused}");
    let message = refused["message"].as_str().unwrap_or_default();
    assert!(
        message.contains("Synthinv") && message.contains("Synthtax"),
        "{message}"
    );

    // Finance proposes both at once; the HS code is required and kept as digits.
    let (s, bad) = propose(
        &f,
        &f.finance,
        "bad",
        json!([{"product_id": f.product, "vat_class": "exempt", "hs_code": "30",
                "reason": "Medicine"}]),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");
    let (s, proposed) = propose(
        &f,
        &f.finance,
        "both",
        json!([
            {"product_id": f.product, "vat_class": "exempt", "hs_code": "3004.90",
             "reason": "HS 3004.90, First Schedule", "valid_from": "2026-01-01"},
            {"product_id": second_product_id, "vat_class": "standard", "hs_code": "3401.11",
             "reason": "HS 3401.11, soap: standard rate", "valid_from": "2026-01-01"}
        ]),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{proposed}");
    let (exempt, standard) = (&proposed[0], &proposed[1]);
    assert_eq!(exempt["vat_class_label"], "Exempt");
    // One waiting proposal a product.
    let (s, twice) = propose(
        &f,
        &f.finance,
        "again",
        json!([{"product_id": f.product, "vat_class": "standard", "hs_code": "3004.90",
                "reason": "Second thoughts"}]),
    )
    .await;
    assert_eq!(
        (s, twice["code"].as_str()),
        (StatusCode::CONFLICT, Some("VAT_CLASS_PENDING")),
        "{twice}"
    );
    // Waiting is not approved: still refused.
    let (_, refused) = mixed_order(&f, "order-waiting", &customer, second_sku).await;
    assert_eq!(refused["code"], "PRODUCT_NOT_CLASSIFIED", "{refused}");
    let (s, unclassified) = Call::get(format!("{CLASSES}/unclassified"))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{unclassified}");
    assert_eq!(
        unclassified.as_array().map(Vec::len),
        Some(2),
        "{unclassified}"
    );

    // An unknown product is refused.
    let (s, own) = propose(
        &f,
        &f.finance,
        "own",
        json!([{"product_id": Uuid::nil(), "vat_class": "exempt", "hs_code": "3004",
                "reason": "Unknown product"}]),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND, "{own}");
    // A reject needs a note; the finance officer may not decide.
    let (s, _) = decide(&f, &f.finance, "fin-approve", exempt, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, body) = decide(&f, &f.director, "no-note", standard, "reject", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    for (k, class) in [("approve-1", exempt), ("approve-2", standard)] {
        let (s, body) = decide(&f, &f.director, k, class, "approve", None).await;
        assert_eq!(s, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "approved");
    }
    // The database keeps the rule too: a class decided by its proposer is refused.
    let raw = sqlx::query("UPDATE product_vat_classes SET decided_by = proposed_by WHERE id = $1")
        .bind(Uuid::parse_str(&id(exempt)).expect("id"))
        .execute(&f.w.pool)
        .await;
    assert!(raw.is_err(), "a decided class never changes");

    // Classified: sold, delivered and invoiced, VAT on the standard line only.
    let (s, order) = mixed_order(&f, "order-1", &customer, second_sku).await;
    assert_eq!(s, StatusCode::OK, "{order}");
    let (_, now) = Call::get(format!("{WH}/orders/{}", id(&order)))
        .token(&f.seller.token)
        .send(&f.w.app)
        .await;
    let (s, handed) = f
        .post(
            &f.seller,
            &format!("{WH}/orders/{}/hand-over", id(&order)),
            "order-1-hand",
            json!({"expected_version": version(&now)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{handed}");
    let made = f.generate("g1").await.expect("generate");
    assert_eq!(made.len(), 1);
    let inv = f.invoice(made[0]).await;
    let lines: Vec<(String, Option<String>, String, String)> = inv
        .lines
        .iter()
        .map(|l| {
            (
                l.tax_code.clone(),
                l.tax_rate.map(|r| r.to_string()),
                l.net.to_string(),
                l.vat.to_string(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        vec![
            ("EX".into(), None, "320.00".into(), "0.00".into()),
            (
                "S16".into(),
                Some("16".into()),
                "50.00".into(),
                "8.00".into()
            ),
        ]
    );
    assert_eq!(
        (inv.vat.to_string(), inv.gross.to_string()),
        ("8.00".into(), "378.00".into())
    );
    f.issue("issue-1", inv.id).await.expect("issue");

    // The month's sales by VAT treatment.
    let month = &f.today().await[..7];
    let (s, report) = Call::get(format!(
        "/api/v1/finance/reports/sales-by-vat-class?month={month}"
    ))
    .token(&f.finance.token)
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{report}");
    let rows: Vec<(String, String, String)> = report["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .map(|r| {
            (
                r["label"].as_str().unwrap_or_default().to_owned(),
                r["net"].as_str().unwrap_or_default().to_owned(),
                r["vat"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Exempt".into(), "320.00".into(), "0.00".into()),
            ("Standard".into(), "50.00".into(), "8.00".into()),
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_proposer_withdraws_and_a_second_person_decides(pool: PgPool) {
    let f = Floor::new(pool).await;
    // Someone who both proposes and approves still needs a second person.
    let both =
        f.w.user(
            "both@example.test",
            &["finance_officer", "director"],
            &[f.w.main.id],
        )
        .await;
    let (s, proposed) = propose(
        &f,
        &both,
        "p1",
        json!([{"product_id": f.product, "vat_class": "zero_rated", "hs_code": "3004",
                "reason": "Zero-rated by schedule"}]),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{proposed}");
    let class = &proposed[0];
    let (s, own) = decide(&f, &both, "self", class, "approve", None).await;
    assert_eq!(own["code"], "SELF_APPROVAL", "{s} {own}");
    let (s, other) = decide(&f, &f.finance, "other-withdraw", class, "withdraw", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{other}");
    let (s, gone) = decide(&f, &both, "withdraw", class, "withdraw", None).await;
    assert_eq!(s, StatusCode::OK, "{gone}");
    assert_eq!(gone["status"], "withdrawn");
    let (s, again) = decide(&f, &both, "withdraw-again", &gone, "withdraw", None).await;
    assert_eq!(again["code"], "VAT_CLASS_DECIDED", "{s} {again}");
    // Proposed again after a withdrawal; listed newest first.
    let (s, _) = propose(
        &f,
        &f.finance,
        "p2",
        json!([{"product_id": f.product, "vat_class": "exempt", "hs_code": "3004",
                "reason": "Exempt after all"}]),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, list) = Call::get(format!("{CLASSES}?product_id={}", f.product))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let statuses: Vec<&str> = list
        .as_array()
        .expect("list")
        .iter()
        .map(|c| c["status"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(statuses, ["proposed", "withdrawn"]);
}
