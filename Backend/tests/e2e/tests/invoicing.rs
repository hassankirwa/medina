//! Sales invoices from deliveries (plan `finance` phase 7.1–7.3), through the application and
//! the database (the invoice routes come with 7.4): drafts generated once from deliveries,
//! even by concurrent calls; issue posts INV-<year>-<n> to the ledger; cancelling a draft or
//! reversing an invoice frees its deliveries; a customer known by an uploaded balance waits
//! for its opening invoices (Q4); a closed month refuses; and credit used is always the
//! ledger balance plus what is not yet invoiced, with VAT (Q3).
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.

mod invoice_floor;

use invoice_floor::*;

#[sqlx::test(migrations = "../../migrations")]
async fn deliveries_are_invoiced_once_issued_to_the_ledger_and_freed_by_cancel_or_reversal(
    pool: PgPool,
) {
    let f = Floor::new(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    f.receive("LOT-1", 10).await;

    // Nothing is invoiced before the tax codes and the invoicing settings are approved.
    assert_eq!(
        code_of(&f.generate("g0").await.unwrap_err()),
        "TAX_SETTINGS_NOT_APPROVED"
    );
    f.tax().await;
    assert_eq!(
        code_of(&f.generate("g0b").await.unwrap_err()),
        "INVOICING_SETTINGS_NOT_APPROVED"
    );
    // A withholding code is not a sales code; an unknown product is refused.
    let mut bad = Floor::defaults();
    bad.default_tax_code = "WHV2".into();
    bad.products = vec![ProductTaxCodeInput {
        product_id: Uuid::now_v7().to_string(),
        tax_code: "EX".into(),
    }];
    let AppError::Validation(errors) = f.invoicing("bad", bad).await.unwrap_err() else {
        panic!("validation");
    };
    let fields: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
    assert_eq!(
        fields,
        ["value.default_tax_code", "value.products[0].product_id"]
    );
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    // The finance officer generates; a seller does not.
    let seller = authenticate(
        &verifier(),
        &f.w.directory,
        &f.seller.token,
        Some(f.w.org.id),
    )
    .await
    .expect("seller");
    assert!(matches!(
        invoicing::generate_drafts(&f.w.directory, &seller, None, key("g-seller")).await,
        Err(AppError::Forbidden(_))
    ));

    // Delivered: 2 boxes at 320.00 = 640.00, VAT 102.40, counted with VAT until invoiced.
    let order = f.delivered("order-1", &customer, 2).await;
    f.credit_is(&customer, "0.00", "742.40").await;

    // Eight generations at once make one draft.
    let mut set = tokio::task::JoinSet::new();
    for i in 0..8 {
        let (dir, fin) = (f.w.directory.clone(), f.fin.clone());
        set.spawn(async move {
            invoicing::generate_drafts(&dir, &fin, None, key(&format!("g-par-{i}"))).await
        });
    }
    let mut made = Vec::new();
    while let Some(r) = set.join_next().await {
        made.extend(r.expect("task").expect("generate"));
    }
    assert_eq!(made.len(), 1, "one draft from eight calls");
    assert_eq!(f.drafts().await, 1);
    f.invoiced_within_delivered().await;
    // Generating again makes nothing; a replay answers with the first call's drafts.
    assert_eq!(f.generate("g-again").await.expect("again"), []);
    assert!(f.generate("g-par-3").await.expect("replay").len() <= 1);

    let draft = f.invoice(made[0]).await;
    assert_eq!(draft.status, InvoiceStatus::Draft);
    assert_eq!(draft.code, None);
    assert_eq!(draft.order_id.as_uuid().to_string(), id(&order));
    assert_eq!(
        (
            draft.net.to_string(),
            draft.vat.to_string(),
            draft.gross.to_string()
        ),
        ("640.00".into(), "102.40".into(), "742.40".into())
    );
    // The order already said so when it was confirmed.
    let totals = |v: &Value| {
        ["total", "vat", "total_with_vat"].map(|k| v[k].as_str().unwrap_or_default().to_owned())
    };
    assert_eq!(totals(&order), ["640.00", "102.40", "742.40"]);
    // So does a draft and its review, also for a customer with no credit test.
    let (s, quote) = f
        .post(
            &f.seller,
            ORDERS,
            "vat-quote",
            json!({"customer_id": customer, "site_id": f.w.main.id,
                   "channel": "phone", "source_reference": "0700 000 000",
                   "fulfilment": "collect",
                   "lines": [{"sku_id": f.sku, "unit_code": "box", "quantity": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{quote}");
    assert_eq!(quote["preview"]["credit"], Value::Null);
    assert_eq!(totals(&quote), ["320.00", "51.20", "371.20"]);
    assert_eq!(totals(&quote["preview"]), ["320.00", "51.20", "371.20"]);
    assert_eq!(draft.customer_kra_pin.as_deref(), Some("P051234567X"));
    assert_eq!(draft.lines.len(), 1);
    assert_eq!(draft.lines[0].tax_code, "S16");
    assert_eq!(draft.lines[0].quantity, 2);
    assert_eq!(
        (draft.due_date - draft.invoice_date).whole_days(),
        30,
        "days30 terms"
    );
    // A draft is not invoiced yet: credit is unchanged.
    f.credit_is(&customer, "0.00", "742.40").await;

    // Cancelling the draft frees the delivery; the next generation drafts it again.
    let cancelled = f.cancel(draft.id).await;
    assert_eq!(cancelled.status, InvoiceStatus::Cancelled);
    assert!(cancelled.lines[0].released_at.is_some());
    let again = f.generate("g-after-cancel").await.expect("generate");
    assert_eq!(again.len(), 1);
    f.invoiced_within_delivered().await;

    // Issue: INV-<year>-00001, one Sales entry.
    let issued = f.issue("issue-1", again[0]).await.expect("issue");
    let year = &f.today().await[..4];
    assert_eq!(issued.status, InvoiceStatus::Issued);
    assert_eq!(
        issued.code.as_deref(),
        Some(format!("INV-{year}-00001").as_str())
    );
    let lines: Vec<(String, String, String, Option<Uuid>)> = sqlx::query_as(
        "SELECT a.code, l.debit::text, l.credit::text, l.customer_id
         FROM finance_lines l JOIN finance_accounts a ON a.id = l.account_id
         WHERE l.entry_id = $1 ORDER BY l.line_no",
    )
    .bind(issued.entry_id.expect("entry").as_uuid())
    .fetch_all(&f.w.pool)
    .await
    .expect("lines");
    let customer_id: Uuid = customer.parse().expect("uuid");
    assert_eq!(
        lines,
        [
            (
                "1100".into(),
                "742.40".into(),
                "0".into(),
                Some(customer_id)
            ),
            ("4000".into(), "0".into(), "640.00".into(), None),
            ("2200".into(), "0".into(), "102.40".into(), None),
        ]
    );
    let (journal, source, due): (String, String, time::Date) = sqlx::query_as(
        "SELECT j.code, e.source_type, oi.due_date FROM finance_entries e
         JOIN finance_journals j ON j.id = e.journal_id
         JOIN finance_lines fl ON fl.entry_id = e.id
         JOIN finance_open_items oi ON oi.line_id = fl.id
         WHERE e.id = $1",
    )
    .bind(issued.entry_id.expect("entry").as_uuid())
    .fetch_one(&f.w.pool)
    .await
    .expect("entry");
    assert_eq!(
        (journal.as_str(), source.as_str(), due),
        ("SAL", "sales_invoice", issued.due_date)
    );
    // Issued: the ledger holds it and open orders no longer do.
    f.credit_is(&customer, "742.40", "0.00").await;
    // A replay returns the invoice; issuing it again is refused; nothing more to generate.
    assert_eq!(
        f.issue("issue-1", issued.id).await.expect("replay").id,
        issued.id
    );
    assert_eq!(
        code_of(&f.issue("issue-2", issued.id).await.unwrap_err()),
        "INVALID_STATE"
    );
    assert_eq!(f.generate("g-after-issue").await.expect("generate"), []);
    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_type = 'sales_invoice' AND object_id = $1
         ORDER BY seq",
    )
    .bind(issued.id.as_uuid())
    .fetch_all(&f.w.pool)
    .await
    .expect("audit");
    assert_eq!(
        audit,
        [
            "finance.sales_invoice_drafted",
            "finance.sales_invoice_issued"
        ]
    );

    // Reversing its entry reverses the invoice and frees the delivery.
    f.reverse("reverse-1", &issued).await;
    let reversed = f.invoice(issued.id).await;
    assert_eq!(reversed.status, InvoiceStatus::Reversed);
    assert!(reversed.lines.iter().all(|l| l.released_at.is_some()));
    f.credit_is(&customer, "0.00", "742.40").await;
    let redrafted = f.generate("g-after-reverse").await.expect("generate");
    assert_eq!(redrafted.len(), 1);
    f.credit_is(&customer, "0.00", "742.40").await;
    let second = f.issue("issue-3", redrafted[0]).await.expect("issue");
    assert_eq!(
        second.code.as_deref(),
        Some(format!("INV-{year}-00002").as_str())
    );
    f.credit_is(&customer, "742.40", "0.00").await;
    f.invoiced_within_delivered().await;
    // An issued invoice can't be cancelled, and the database keeps its figures.
    let v = second.version;
    let err = invoicing::cancel_draft(
        &f.w.directory,
        &f.fin,
        None,
        key("cancel-issued"),
        second.id,
        v,
        "No",
    )
    .await
    .unwrap_err();
    assert_eq!(code_of(&err), "INVALID_STATE");
    let refused = sqlx::query("UPDATE sales_invoices SET net = 1, gross = 1 + vat WHERE id = $1")
        .bind(second.id.as_uuid())
        .execute(&f.w.pool)
        .await;
    assert!(refused.is_err(), "issued figures are fixed");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_uploaded_balance_waits_for_opening_invoices_and_a_closed_month_refuses(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 10).await;
    let known = f.customer("Balance Only Pharmacy").await;
    let fresh = f.customer("Fresh Pharmacy").await;
    let director = f.director.user_id(&f.w.app).await;
    // The old system's balance was uploaded, dated before the delivery.
    sqlx::query(
        "INSERT INTO customer_balances (id, organization_id, customer_id, as_of, balance,
             not_due, days_1_30, days_31_60, days_61_90, days_90_plus, source, recorded_by)
         VALUES ($1, $2, $3, current_date - 3, 5000, 5000, 0, 0, 0, 0, 'manual', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(f.w.org.id.as_uuid())
    .bind(known.parse::<Uuid>().expect("uuid"))
    .bind(director.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("balance");
    f.delivered("order-known", &known, 1).await;
    f.delivered("order-fresh", &fresh, 1).await;
    // 320.00 + 51.20 VAT, on top of the recorded 5,000.00.
    f.credit_is(&known, "5000.00", "371.20").await;
    let made = f.generate("g1").await.expect("generate");
    assert_eq!(made.len(), 2);
    let mut by_customer = Vec::new();
    for id in &made {
        let inv = f.invoice(*id).await;
        by_customer.push((inv.customer_id.as_uuid().to_string(), inv));
    }
    let of = |c: &str| {
        by_customer
            .iter()
            .find(|(id, _)| id == c)
            .map(|(_, i)| i.id)
            .expect("invoice")
    };
    let err = f.issue("issue-known", of(&known)).await.unwrap_err();
    assert_eq!(code_of(&err), "OPENING_INVOICES_REQUIRED");
    assert_eq!(f.invoice(of(&known)).await.status, InvoiceStatus::Draft);

    // A closed month refuses to post, and nothing is numbered.
    sqlx::query(
        "INSERT INTO finance_periods (organization_id, month, status, changed_by)
         VALUES ($1, date_trunc('month', $2::date)::date, 'closed', $3)",
    )
    .bind(f.w.org.id.as_uuid())
    .bind(f.today().await)
    .bind(director.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("close month");
    let err = f.issue("issue-fresh", of(&fresh)).await.unwrap_err();
    assert_eq!(code_of(&err), "PERIOD_CLOSED");
    let fresh_now = f.invoice(of(&fresh)).await;
    assert_eq!(
        (fresh_now.status, fresh_now.code),
        (InvoiceStatus::Draft, None)
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn overrides_timing_and_rounding_follow_the_settings(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    // The product is exempt; whole orders are invoiced once complete; VAT per invoice.
    let mut input = Floor::defaults();
    input.invoice_timing = "per_order_complete".into();
    input.rounding = "per_invoice".into();
    input.products = vec![ProductTaxCodeInput {
        product_id: f.product.to_string(),
        tax_code: "EX".into(),
    }];
    f.invoicing("inv", input).await.expect("settings");
    f.receive("LOT-1", 10).await;
    let customer = f.customer("Example Pharmacy").await;
    // Confirmed, not delivered: counted without VAT (exempt), never invoiced yet.
    f.confirmed("order-open", &customer, 1).await;
    f.delivered("order-1", &customer, 2).await;
    f.credit_is(&customer, "0.00", "960.00").await;
    let made = f.generate("g1").await.expect("generate");
    assert_eq!(made.len(), 1, "only the completed order");
    let inv = f.invoice(made[0]).await;
    assert_eq!(inv.lines[0].tax_code, "EX");
    assert_eq!(inv.lines[0].tax_rate, None);
    assert_eq!(
        (inv.vat.to_string(), inv.gross.to_string()),
        ("0.00".into(), "640.00".into())
    );
    let issued = f.issue("issue-1", inv.id).await.expect("issue");
    let exempt: String = sqlx::query_scalar(
        "SELECT a.code FROM finance_lines l JOIN finance_accounts a ON a.id = l.account_id
         WHERE l.entry_id = $1 AND l.credit > 0",
    )
    .bind(issued.entry_id.expect("entry").as_uuid())
    .fetch_one(&f.w.pool)
    .await
    .expect("sales line");
    assert_eq!(exempt, "4020");
    f.credit_is(&customer, "640.00", "320.00").await;
}

/// A pseudo-random run of deliveries, generations, issues, cancellations and reversals:
/// after every step, nothing invoiced passes what was delivered and credit used is the
/// ledger balance plus what is not invoiced.
#[sqlx::test(migrations = "../../migrations")]
async fn invoiced_never_passes_delivered_whatever_the_order_of_steps(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 100).await;
    let customer = f.customer("Example Pharmacy").await;
    let mut seed: u64 = 0x5eed_1234_abcd_0042;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let mut orders = 0;
    for step in 0..24 {
        match next(5) {
            0 if orders < 8 => {
                orders += 1;
                let boxes = i64::try_from(1 + next(3)).expect("boxes");
                f.delivered(&format!("order-{orders}"), &customer, boxes)
                    .await;
            }
            1 => {
                f.generate(&format!("g-{step}")).await.expect("generate");
            }
            2 | 3 => {
                let pick: Option<(Uuid, String)> = sqlx::query_as(
                    "SELECT id, status FROM sales_invoices WHERE status IN ('draft', 'issued')
                     ORDER BY id OFFSET $1 LIMIT 1",
                )
                .bind(i64::try_from(next(3)).expect("offset"))
                .fetch_optional(&f.w.pool)
                .await
                .expect("pick");
                match pick {
                    Some((id, status)) if status == "draft" => {
                        let id = SalesInvoiceId::from_uuid(id);
                        if next(2) == 0 {
                            f.issue(&format!("i-{step}"), id).await.expect("issue");
                        } else {
                            f.cancel(id).await;
                        }
                    }
                    Some((id, _)) => {
                        let inv = f.invoice(SalesInvoiceId::from_uuid(id)).await;
                        f.reverse(&format!("r-{step}"), &inv).await;
                    }
                    None => {}
                }
            }
            _ => {}
        }
        f.invoiced_within_delivered().await;
        let (balance, open, used) = f.credit(&customer).await;
        let cents = |s: &str| s.replace('.', "").parse::<i64>().expect("cents");
        assert_eq!(
            cents(balance.as_str().unwrap_or("0.00")) + cents(&open),
            cents(&used),
            "step {step}"
        );
    }
    // Everything delivered and invoiced: open orders are nil, the ledger holds it all.
    f.generate("g-last").await.expect("generate");
    let drafts: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM sales_invoices WHERE status = 'draft' ORDER BY id")
            .fetch_all(&f.w.pool)
            .await
            .expect("drafts");
    for (i, id) in drafts.into_iter().enumerate() {
        f.issue(&format!("i-last-{i}"), SalesInvoiceId::from_uuid(id))
            .await
            .expect("issue");
    }
    let delivered: String = sqlx::query_scalar(
        "SELECT (sum(d.quantity * l.unit_price) * 1.16)::numeric(16,2)::text
         FROM sales_deliveries d
         JOIN sales_order_lines l ON l.order_id = d.order_id AND l.line_no = d.line_no",
    )
    .fetch_one(&f.w.pool)
    .await
    .expect("delivered");
    if orders > 0 {
        f.credit_is(&customer, &delivered, "0.00").await;
    }
}

/// Review fixes (plan `finance` phase 7 decision log): a delivery dated on or before the
/// customer's recorded balance was billed by the old system (G11): never drafted, never in the
/// ready list, open orders, month end or My Tasks. With timing `per_order_complete`, a delivery
/// of an order not yet complete is not due: month end lists it for information only.
#[sqlx::test(migrations = "../../migrations")]
async fn deliveries_billed_before_or_waiting_for_their_order_are_not_due(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 10).await;
    let known = f.customer("Balance Pharmacy").await;
    let fresh = f.customer("Fresh Pharmacy").await;
    let director = f.director.user_id(&f.w.app).await;
    let old = f.delivered("order-old", &known, 1).await;
    let due = f.delivered("order-due", &fresh, 1).await;
    // Both handed over three days ago; the old system's balance is dated the day after.
    for o in [&old, &due] {
        f.unguarded(
            "UPDATE sales_deliveries SET delivered_on = delivered_on - 3 WHERE order_id = $1",
            id(o).parse().expect("uuid"),
        )
        .await;
    }
    sqlx::query(
        "INSERT INTO customer_balances (id, organization_id, customer_id, as_of, balance,
             not_due, days_1_30, days_31_60, days_61_90, days_90_plus, source, recorded_by)
         VALUES ($1, $2, $3, $4::date - 2, 5000, 5000, 0, 0, 0, 0, 'manual', $5)",
    )
    .bind(Uuid::now_v7())
    .bind(f.w.org.id.as_uuid())
    .bind(known.parse::<Uuid>().expect("uuid"))
    .bind(f.today().await)
    .bind(director.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("balance");
    let month: String = sqlx::query_scalar("SELECT to_char($1::date - 3, 'YYYY-MM')")
        .bind(f.today().await)
        .fetch_one(&f.w.pool)
        .await
        .expect("month");
    let check = |want: &'static str| {
        let f = &f;
        let month = month.clone();
        async move {
            let (s, view) = Call::get(format!("/api/v1/finance/periods/{month}"))
                .token(&f.finance.token)
                .send(&f.w.app)
                .await;
            assert_eq!(s, StatusCode::OK, "{view}");
            view["checks"]
                .as_array()
                .expect("checks")
                .iter()
                .find(|c| c["key"] == want)
                .cloned()
                .expect("check")
        }
    };
    let tasks = || async {
        let (s, t) = Call::get("/api/v1/my-tasks?type=deliveries_to_invoice")
            .token(&f.finance.token)
            .send(&f.w.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{t}");
        t["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|i| i["document_id"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };

    // Only the fresh customer's delivery is due, wherever it is counted.
    let (s, ready) = Call::get("/api/v1/finance/invoices/ready-to-invoice")
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{ready}");
    let customers: Vec<&Value> = ready
        .as_array()
        .expect("list")
        .iter()
        .map(|r| &r["customer_id"])
        .collect();
    assert_eq!(customers, [&json!(fresh)]);
    assert_eq!(tasks().await, [id(&due)]);
    f.credit_is(&known, "5000.00", "0.00").await;
    let late = check("deliveries_invoiced").await;
    assert_eq!(
        (&late["ok"], &late["detail"]),
        (
            &json!(false),
            &json!("1 delivery in the month not on an issued invoice")
        )
    );
    let made = f.generate("g1").await.expect("generate");
    assert_eq!(made.len(), 1, "never the old system's delivery");
    assert_eq!(
        f.invoice(made[0]).await.customer_id.as_uuid().to_string(),
        fresh
    );
    f.issue("issue-1", made[0]).await.expect("issue");
    assert_eq!(check("deliveries_invoiced").await["ok"], true);

    // Whole orders: a delivery of an order with a box still to deliver waits for it.
    let mut whole = Floor::defaults();
    whole.invoice_timing = "per_order_complete".into();
    f.invoicing("inv2", whole).await.expect("settings");
    let open = f.delivered("order-open", &fresh, 1).await;
    let open_id: Uuid = id(&open).parse().expect("uuid");
    f.unguarded(
        "UPDATE sales_deliveries SET delivered_on = delivered_on - 3 WHERE order_id = $1",
        open_id,
    )
    .await;
    f.unguarded(
        "UPDATE sales_order_lines SET quantity = quantity + 1 WHERE order_id = $1",
        open_id,
    )
    .await;
    let waiting = check("deliveries_invoiced").await;
    assert_eq!(
        (&waiting["ok"], &waiting["detail"]),
        (
            &json!(true),
            &json!("1 delivery waiting for the order to complete (invoiced then)")
        )
    );
    assert!(tasks().await.is_empty());
    assert!(f.generate("g2").await.expect("generate").is_empty());
}

/// Review fixes: every issued invoice names the seller, so issuing needs the registered name
/// and KRA PIN in the approved tax settings (`SELLER_DETAILS_MISSING`).
#[sqlx::test(migrations = "../../migrations")]
async fn issuing_needs_the_sellers_registered_name_and_kra_pin(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 10).await;
    let customer = f.customer("Example Pharmacy").await;
    f.delivered("order-1", &customer, 1).await;
    let made = f.generate("g1").await.expect("generate");
    // The approved tax settings without the seller's KRA PIN (as before 7.4 asked for it).
    f.unguarded(
        "UPDATE setting_proposals SET value = value - 'kra_pin'
         WHERE organization_id = $1 AND key = 'finance_tax'",
        f.w.org.id.as_uuid(),
    )
    .await;
    let err = f.issue("issue-1", made[0]).await.unwrap_err();
    assert_eq!(code_of(&err), "SELLER_DETAILS_MISSING");
    assert_eq!(f.invoice(made[0]).await.status, InvoiceStatus::Draft);
}
