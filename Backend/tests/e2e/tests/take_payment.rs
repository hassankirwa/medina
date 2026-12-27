//! Take payment (plan `finance-revision` section 6, F4; ADR 0021). Done when: one order is
//! paid with balance, M-Pesa and cash in one step; a failure in one line saves none; a cash
//! order cannot be handed over at the counter unpaid by any route, API included.
//!
//! Codes, names and amounts are made up.

mod invoice_floor;

use invoice_floor::*;

/// A customer on cash terms at MAIN.
async fn cash_customer(f: &Floor, name: &str) -> String {
    let (s, c) = f
        .post(
            &f.head,
            "/api/v1/customers",
            &format!("cash-{}", name.replace(' ', "-")),
            json!({
                "name": name, "customer_type": "pharmacy",
                "home_branch_id": f.w.main.id, "price_level": "wholesale",
                "payment_terms": "cash",
                "addresses": [{"label": "Shop", "address": "2 Example Road",
                               "town": "Mombasa", "is_default": true}],
            }),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{c}");
    id(&c)
}

/// An M-Pesa payment that arrived at MAIN's till and waits. MAIN gets a made-up till first.
async fn arrived(f: &Floor, code: &str, amount: &str) -> Uuid {
    sqlx::query(
        "INSERT INTO branch_payment_accounts (organization_id, branch_id, kind, label, number,
             start_date)
         VALUES ($1, $2, 'mpesa_till', 'MAIN till (test)', '5550001', '2026-01-01')
         ON CONFLICT DO NOTHING",
    )
    .bind(f.w.org.id.as_uuid())
    .bind(f.w.main.id.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("till");
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO payment_receipts (id, organization_id, branch_id, account_kind, source,
             code, amount, received_at, payer_name)
         VALUES ($1, $2, $3, 'mpesa_till', 'daraja', $4, $5::numeric, now(), 'TEST PAYER')",
    )
    .bind(id)
    .bind(f.w.org.id.as_uuid())
    .bind(f.w.main.id.as_uuid())
    .bind(code)
    .bind(amount)
    .execute(&f.w.pool)
    .await
    .expect("receipt");
    id
}

async fn count(f: &Floor, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql)
        .fetch_one(&f.w.pool)
        .await
        .expect("count")
}

async fn take(f: &Floor, k: &str, order: &Value, body: Value) -> (StatusCode, Value) {
    f.post(
        &f.seller,
        &format!("{ORDERS}/{}/take-payment", id(order)),
        k,
        body,
    )
    .await
}

async fn hand_over(f: &Floor, k: &str, order: &Value) -> (StatusCode, Value) {
    let (_, now) = Call::get(format!("{WH}/orders/{}", id(order)))
        .token(&f.seller.token)
        .send(&f.w.app)
        .await;
    f.post(
        &f.seller,
        &format!("{WH}/orders/{}/hand-over", id(order)),
        k,
        json!({"expected_version": version(&now)}),
    )
    .await
}

#[sqlx::test(migrations = "../../migrations")]
async fn balance_mpesa_and_cash_pay_an_order_in_one_step_or_not_at_all(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 10).await;
    let customer = cash_customer(&f, "Cash Pharmacy").await;
    // 3 boxes at 320: 960 to pay (no VAT settings in force).
    let order = f.confirmed("order-1", &customer, 3).await;

    // Not paid: the counter refuses to hand over, through the API as anywhere.
    let (s, refused) = hand_over(&f, "hand-early", &order).await;
    assert_eq!(
        (s, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("NOT_PAID")),
        "{refused}"
    );
    assert!(
        refused["message"]
            .as_str()
            .unwrap_or_default()
            .contains("KES 960.00 still to pay"),
        "{refused}"
    );

    // 200 the customer left earlier, confirmed cash at this branch.
    let (s, earlier) = f
        .post(
            &f.finance,
            "/api/v1/finance/payments",
            "earlier",
            json!({"customer_id": customer, "branch_id": f.w.main.id, "method": "cash",
                   "amount": "200.00"}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{earlier}");
    let receipt = arrived(&f, "QATAKE0001", "500.00").await;
    let payments = || count(&f, "SELECT count(*) FROM customer_payments");
    let before = payments().await;

    // Too little: 200 + 500 + 100 leaves 160. Nothing is saved.
    let (s, short) = take(
        &f,
        "short",
        &order,
        json!({"balance": "200", "mpesa_codes": ["QATAKE0001"], "cash": "100"}),
    )
    .await;
    assert_eq!(short["code"], "NOT_ENOUGH", "{s} {short}");
    assert_eq!(short["message"], "KES 160.00 still to pay");
    // One unknown code fails the whole step, and counts as a wrong code.
    let (s, unknown) = take(
        &f,
        "unknown",
        &order,
        json!({"balance": "200", "mpesa_codes": ["QATAKE0001", "QANOPE0002"], "cash": "300"}),
    )
    .await;
    assert_eq!(unknown["code"], "MPESA_CODE", "{s} {unknown}");
    assert_eq!(payments().await, before, "a failure in one line saves none");
    assert_eq!(count(&f, "SELECT count(*) FROM payment_takings").await, 0);
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM payment_receipts WHERE status = 'waiting'"
        )
        .await,
        1
    );
    assert_eq!(
        count(
            &f,
            "SELECT count(*) FROM payment_code_attempts WHERE outcome <> 'confirmed'"
        )
        .await,
        1
    );

    // 200 balance + 500 M-Pesa + 300 cash handed over: 40 change.
    let body = json!({"balance": "200", "mpesa_codes": ["QATAKE0001"], "cash": "300"});
    let (s, taken) = take(&f, "take-1", &order, body.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{taken}");
    assert!(
        taken["reference"]
            .as_str()
            .unwrap_or_default()
            .starts_with("PT-"),
        "{taken}"
    );
    let lines: Vec<(&str, &str, &str)> = taken["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| {
            (
                l["method"].as_str().unwrap_or_default(),
                l["amount"].as_str().unwrap_or_default(),
                l["held"].as_str().unwrap_or_default(),
            )
        })
        .collect();
    assert_eq!(
        lines,
        [
            ("balance", "200.00", "200.00"),
            ("mpesa", "500.00", "500.00"),
            ("cash", "260.00", "260.00")
        ]
    );
    assert_eq!(taken["change_given"], "40.00");
    assert_eq!(payments().await, before + 2);
    // The same request again replays the same receipt.
    let (s, again) = take(&f, "take-1", &order, body).await;
    assert_eq!((s, &again["id"]), (StatusCode::CREATED, &taken["id"]));
    let (s, paid) = Call::get(format!("{ORDERS}/{}/payment", id(&order)))
        .token(&f.seller.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{paid}");
    assert_eq!(
        (&paid["paid"], &paid["due"]),
        (&json!(true), &json!("0.00"))
    );
    let status: String = sqlx::query_scalar("SELECT status FROM payment_receipts WHERE id = $1")
        .bind(receipt)
        .fetch_one(&f.w.pool)
        .await
        .expect("receipt");
    assert_eq!(status, "confirmed");
    // Paid again: nothing left.
    let (_, nothing) = take(&f, "take-2", &order, json!({"cash": "10"})).await;
    assert_eq!(nothing["code"], "ORDER_PAID", "{nothing}");

    // Paid: handed over. Undo is refused once goods have left.
    let (s, handed) = hand_over(&f, "hand", &order).await;
    assert_eq!(s, StatusCode::OK, "{handed}");
    let (s, undo) = f
        .post(
            &f.seller,
            &format!("/api/v1/payment-takings/{}/undo", id(&taken)),
            "undo",
            json!({"expected_version": taken["version"], "reason": "Wrong order"}),
        )
        .await;
    assert_eq!(undo["code"], "HANDED_OVER", "{s} {undo}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_undone_payment_frees_the_money_and_the_head_may_let_goods_go_early(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.receive("LOT-1", 10).await;
    let customer = cash_customer(&f, "Cash Pharmacy").await;
    let order = f.confirmed("order-1", &customer, 1).await;
    let (s, taken) = take(&f, "take", &order, json!({"cash": "320"})).await;
    assert_eq!(s, StatusCode::CREATED, "{taken}");
    let (s, body) = f
        .post(
            &f.seller,
            &format!("/api/v1/payment-takings/{}/undo", id(&taken)),
            "undo-no-reason",
            json!({"expected_version": taken["version"], "reason": " "}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, undone) = f
        .post(
            &f.seller,
            &format!("/api/v1/payment-takings/{}/undo", id(&taken)),
            "undo",
            json!({"expected_version": taken["version"], "reason": "Customer changed their mind"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{undone}");
    assert_eq!(undone["status"], "undone");
    // The cash stays on the customer's account; the order is unpaid again.
    let (_, payment) = Call::get(format!("{ORDERS}/{}/payment", id(&order)))
        .token(&f.seller.token)
        .send(&f.w.app)
        .await;
    assert_eq!(payment["due"], "320.00", "{payment}");
    let (s, _) = hand_over(&f, "hand-unpaid", &order).await;
    assert_eq!(s, StatusCode::CONFLICT);

    // The seller cannot let it go early; the head of branch can, with a reason.
    let release = |who: &TestUser, reason: &str| {
        let body = json!({"kind": "hand_over_early", "reason": reason});
        let path = format!("{ORDERS}/{}/payment-releases", id(&order));
        let token = who.token.clone();
        let app = f.w.app.clone();
        async move { Call::post(path).token(&token).json(body).send(&app).await }
    };
    let (s, _) = release(&f.seller, "Regular customer").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, released) = release(&f.head, "Pays at month end, agreed by phone").await;
    assert_eq!(s, StatusCode::CREATED, "{released}");
    let (s, handed) = hand_over(&f, "hand-released", &order).await;
    assert_eq!(s, StatusCode::OK, "{handed}");
    // The release is on the day's exceptions.
    let (s, day) = Call::get("/api/v1/finance/day")
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{day}");
    assert_eq!(day["releases"][0]["kind"], "hand_over_early", "{day}");
}
