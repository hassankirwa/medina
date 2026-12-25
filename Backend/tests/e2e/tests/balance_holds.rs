//! Balance holds over HTTP (plan `finance-revision` F3). Done when:
//! - a salesperson without finance rights uses KES 2,000 on an order, and the issued invoice
//!   shows the rest owed;
//! - two people trying to hold the same KES 2,000 at once: only one succeeds;
//! - cancelling the order makes it available again;
//! - a part-invoiced order uses the hold across both invoices, never more than its total;
//! - a balance received at another branch needs a Balance approver at the selling branch; a
//!   salesperson can do it only once an admin gives them the role; no money entry is posted
//!   between branches;
//! - finance cannot re-allocate held money by accident.
//!
//! Fixtures are synthetic ("Synthinv"); amounts are test values. A box sells at 320.00 plus
//! 16% VAT: 371.20.

mod invoice_floor;

use invoice_floor::*;
use medina_domain::shared::ids::BranchId;

const PAYMENTS: &str = "/api/v1/finance/payments";

fn order_path(order: &Value) -> String {
    format!("{ORDERS}/{}", id(order))
}

impl Floor {
    async fn ready(pool: PgPool) -> Self {
        let f = Self::new(pool).await;
        f.tax().await;
        f.invoicing("inv", Self::defaults())
            .await
            .expect("settings");
        f.receive("LOT-1", 200).await;
        f
    }

    async fn get_as(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    /// Cash paid on account at `branch`: confirmed money.
    async fn cash(&self, customer: &str, branch: BranchId, amount: &str) -> Value {
        let (s, p) = self
            .post(
                &self.finance,
                PAYMENTS,
                &Uuid::new_v4().to_string(),
                json!({"customer_id": customer, "branch_id": branch, "method": "cash",
                       "amount": amount}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        p
    }

    async fn use_balance(
        &self,
        user: &TestUser,
        order: &Value,
        body: Value,
    ) -> (StatusCode, Value) {
        self.post(
            user,
            &format!("{}/balance-holds", order_path(order)),
            &Uuid::new_v4().to_string(),
            body,
        )
        .await
    }

    async fn balance(&self, user: &TestUser, order: &Value) -> Value {
        let (s, b) = self
            .get_as(user, &format!("{}/balance", order_path(order)))
            .await;
        assert_eq!(s, StatusCode::OK, "{b}");
        b
    }

    async fn hold_step(
        &self,
        user: &TestUser,
        hold: &Value,
        step: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut body = body;
        body["expected_version"] = hold["version"].clone();
        self.post(
            user,
            &format!("/api/v1/balance-holds/{}/{step}", id(hold)),
            &Uuid::new_v4().to_string(),
            body,
        )
        .await
    }

    /// Hands over what the order holds at the counter.
    async fn hand_over(&self, order: &Value, k: &str) {
        let (_, now) = self
            .get_as(&self.seller, &format!("{WH}/orders/{}", id(order)))
            .await;
        let (s, handed) = self
            .post(
                &self.seller,
                &format!("{WH}/orders/{}/hand-over", id(order)),
                k,
                json!({"expected_version": version(&now)}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{handed}");
    }

    /// Generates and issues every draft; the issued invoices.
    async fn invoice_all(&self, k: &str) -> Vec<SalesInvoice> {
        let mut out = Vec::new();
        for (i, id) in self
            .generate(k)
            .await
            .expect("generate")
            .into_iter()
            .enumerate()
        {
            out.push(self.issue(&format!("{k}-{i}"), id).await.expect("issue"));
        }
        out
    }

    async fn invoice_due(&self, invoice: &SalesInvoice) -> String {
        sqlx::query_scalar(
            "SELECT oi.balance_due::text FROM finance_lines fl
             JOIN finance_open_items oi ON oi.line_id = fl.id AND oi.side = 'debit'
             WHERE fl.entry_id = $1",
        )
        .bind(invoice.entry_id.expect("entry").as_uuid())
        .fetch_one(&self.w.pool)
        .await
        .expect("due")
    }

    /// The ledger's own checks: nothing out of place.
    async fn ledger_is_whole(&self) {
        let open: i64 =
            sqlx::query_scalar("SELECT count(*) FROM finance_open_item_differences($1)")
                .bind(self.w.org.id.as_uuid())
                .fetch_one(&self.w.pool)
                .await
                .expect("open items");
        assert_eq!(open, 0, "finance_open_item_differences");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_salesperson_uses_a_balance_and_the_invoice_shows_the_rest_owed(pool: PgPool) {
    let f = Floor::ready(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    f.cash(&customer, f.w.main.id, "2000").await;
    let order = f.confirmed("o1", &customer, 27).await;

    // The salesperson (no finance rights) sees what can be used.
    let b = f.balance(&f.seller, &order).await;
    assert_eq!(b["money"]["available"], "2000.00", "{b}");
    assert_eq!(b["uninvoiced"], "10022.40");
    assert_eq!(b["still_to_pay"], "10022.40");

    // Who at the customer agreed is required; more than the order is refused.
    let (s, body) = f
        .use_balance(&f.seller, &order, json!({"amount": "2000"}))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "10022.41", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (s, b) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "2000", "agreed_by": "Owner, by phone"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!(b["holds"][0]["status"], "held");
    assert_eq!(b["holds"][0]["cross_branch"], false);
    assert_eq!(b["still_to_pay"], "8022.40");
    assert_eq!(b["money"]["available"], "0.00");
    assert_eq!(b["money"]["held"], "2000.00");

    // The money is spoken for: a second order cannot have it.
    let other = f.confirmed("o2", &customer, 1).await;
    let (s, body) = f
        .use_balance(
            &f.seller,
            &other,
            json!({"amount": "1", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "NOT_ENOUGH_BALANCE");

    // Finance issues: the invoice takes the hold in the same step. Finance does nothing else.
    f.hand_over(&order, "o1-hand").await;
    let issued = f.invoice_all("g1").await;
    assert_eq!(issued.len(), 1);
    assert_eq!(f.invoice_due(&issued[0]).await, "8022.40");
    let b = f.balance(&f.seller, &order).await;
    assert_eq!(b["holds"][0]["status"], "applied", "{b}");
    assert_eq!(b["holds"][0]["uses"][0]["amount"], "2000.00");
    assert_eq!(b["money"]["held"], "0.00");
    assert_eq!(b["still_to_pay"], "0.00");
    f.ledger_is_whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn two_people_holding_the_same_money_at_once_only_one_succeeds(pool: PgPool) {
    let f = Floor::ready(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    f.cash(&customer, f.w.main.id, "2000").await;
    let first = f.confirmed("o1", &customer, 10).await;
    let second = f.confirmed("o2", &customer, 10).await;
    let body = json!({"amount": "2000", "agreed_by": "Owner"});
    let ((s1, b1), (s2, b2)) = tokio::join!(
        f.use_balance(&f.seller, &first, body.clone()),
        f.use_balance(&f.head, &second, body.clone()),
    );
    let ok = [s1, s2].iter().filter(|s| **s == StatusCode::OK).count();
    assert_eq!(ok, 1, "{b1} {b2}");
    let refused = if s1 == StatusCode::OK { &b2 } else { &b1 };
    assert!(
        ["BALANCE_TAKEN", "NOT_ENOUGH_BALANCE"].contains(&refused["code"].as_str().unwrap_or("")),
        "{refused}"
    );
    let held: String = sqlx::query_scalar(
        "SELECT COALESCE(sum(amount), 0)::text FROM customer_balance_holds WHERE status = 'held'",
    )
    .fetch_one(&f.w.pool)
    .await
    .expect("held");
    assert_eq!(held, "2000.00");
}

#[sqlx::test(migrations = "../../migrations")]
async fn cancelling_or_reducing_the_order_gives_the_money_back(pool: PgPool) {
    let f = Floor::ready(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    f.cash(&customer, f.w.main.id, "3000").await;

    // Reduced: a two-line order loses a line, and the hold is cut to what is left.
    let (s, o) = f
        .post(
            &f.seller,
            ORDERS,
            "two-lines",
            json!({"customer_id": customer, "site_id": f.w.main.id, "channel": "phone",
                   "source_reference": "0700 000 000", "fulfilment": "collect",
                   "lines": [{"sku_id": f.sku, "unit_code": "box", "quantity": 5},
                             {"sku_id": f.sku, "unit_code": "strip", "quantity": 10}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{o}");
    let (s, order) = f
        .post(
            &f.seller,
            &format!("{ORDERS}/{}/confirm", id(&o)),
            "two-lines-confirm",
            json!({"expected_version": version(&o)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{order}");
    // 5 boxes and 10 strips: 1856.00 + 382.80.
    let (s, b) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "2238.80", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let (_, now) = f.get_as(&f.seller, &order_path(&order)).await;
    let (s, cut) = f
        .post(
            &f.seller,
            &format!("{}/cancel", order_path(&order)),
            "cancel-line-2",
            json!({"expected_version": version(&now), "line_no": 2, "reason": "Customer changed their mind"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{cut}");
    let b = f.balance(&f.seller, &order).await;
    // 5 boxes: 1856.00 still held; 382.80 back.
    assert_eq!(b["held"], "1856.00", "{b}");
    assert_eq!(b["money"]["available"], "1144.00");
    assert_eq!(b["holds"][0]["released"], "382.80");

    // Cancelled: everything comes back in the same step.
    let (_, now) = f.get_as(&f.seller, &order_path(&order)).await;
    let (s, gone) = f
        .post(
            &f.seller,
            &format!("{}/cancel", order_path(&order)),
            "cancel-all",
            json!({"expected_version": version(&now), "reason": "Customer cancelled"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{gone}");
    let b = f.balance(&f.seller, &order).await;
    assert_eq!(b["held"], "0.00", "{b}");
    assert_eq!(b["money"]["available"], "3000.00");
    assert_eq!(b["holds"][0]["status"], "released");
    assert_eq!(b["holds"][0]["release_reason"], "Customer cancelled");

    // Released by hand, with a reason.
    let again = f.confirmed("o3", &customer, 2).await;
    let (_, b) = f
        .use_balance(
            &f.seller,
            &again,
            json!({"amount": "500", "agreed_by": "Owner"}),
        )
        .await;
    let hold = b["holds"][0].clone();
    let (s, body) = f.hold_step(&f.seller, &hold, "release", json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, released) = f
        .hold_step(
            &f.seller,
            &hold,
            "release",
            json!({"reason": "Customer pays cash instead"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{released}");
    assert_eq!(released["status"], "released");
    assert_eq!(
        f.balance(&f.seller, &again).await["money"]["available"],
        "3000.00"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_part_invoiced_order_uses_the_hold_across_both_invoices(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 4).await;
    let customer = f.customer("Example Pharmacy").await;
    f.cash(&customer, f.w.main.id, "5000").await;
    // 10 boxes ordered, 4 in stock: 6 wait as a backorder. 3712.00 in all.
    let (s, o) = f
        .post(
            &f.seller,
            ORDERS,
            "part",
            json!({"customer_id": customer, "site_id": f.w.main.id, "channel": "phone",
                   "source_reference": "0700 000 000", "fulfilment": "collect",
                   "lines": [{"sku_id": f.sku, "unit_code": "box", "quantity": 10,
                              "if_short": "backorder"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{o}");
    let (s, order) = f
        .post(
            &f.seller,
            &format!("{ORDERS}/{}/confirm", id(&o)),
            "part-confirm",
            json!({"expected_version": version(&o)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{order}");
    let (s, b) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "3000", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");

    // First delivery: 4 boxes, 1484.80; all of it from the hold.
    f.hand_over(&order, "part-hand-1").await;
    let first = f.invoice_all("g1").await;
    assert_eq!(f.invoice_due(&first[0]).await, "0.00");
    let b = f.balance(&f.seller, &order).await;
    assert_eq!(b["holds"][0]["status"], "held", "{b}");
    assert_eq!(b["holds"][0]["remaining"], "1515.20");

    // The rest arrives and goes: 6 boxes, 2227.20; the hold pays 1515.20, 712.00 is owed.
    f.receive("LOT-2", 6).await;
    let (_, now) = f.get_as(&f.seller, &order_path(&order)).await;
    let (s, allocated) = f
        .post(
            &f.seller,
            &format!("{}/lines/1/allocate", order_path(&order)),
            "part-allocate",
            json!({"expected_version": version(&now)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{allocated}");
    f.hand_over(&order, "part-hand-2").await;
    let second = f.invoice_all("g2").await;
    assert_eq!(f.invoice_due(&second[0]).await, "712.00");
    let b = f.balance(&f.seller, &order).await;
    let hold = &b["holds"][0];
    assert_eq!(hold["status"], "applied", "{b}");
    assert_eq!(hold["applied"], "3000.00");
    assert_eq!(hold["uses"].as_array().expect("uses").len(), 2);
    assert_eq!(b["money"]["available"], "2000.00");
    f.ledger_is_whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn another_branch_balance_needs_a_balance_approver_and_moves_no_money(pool: PgPool) {
    let f = Floor::ready(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    // Overpaid at branch A; buying at MAIN.
    f.cash(&customer, f.w.br_a.id, "2000").await;
    let order = f.confirmed("o1", &customer, 27).await;
    let b = f.balance(&f.seller, &order).await;
    assert_eq!(
        b["money"]["credits"][0]["branch_id"],
        f.w.br_a.id.as_uuid().to_string()
    );

    let (s, b) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "2000", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let hold = b["holds"][0].clone();
    assert_eq!(hold["status"], "awaiting_approval");
    assert_eq!(hold["cross_branch"], true);
    // Set aside already: available is 0 while it waits.
    assert_eq!(b["money"]["available"], "0.00");

    // The salesperson without the role cannot confirm, even their own request.
    let (s, body) = f.hold_step(&f.seller, &hold, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");

    // It is on the head of branch's My Tasks.
    let (s, tasks) = f.get_as(&f.head, "/api/v1/my-tasks").await;
    assert_eq!(s, StatusCode::OK, "{tasks}");
    let task = tasks["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|t| t["type"] == "balance_hold")
        .cloned()
        .expect("balance hold task");
    assert_eq!(task["document_id"], hold["id"]);

    // An admin gives a salesperson the Balance approver role: they may confirm their own
    // request, logged as self-confirmed.
    let approver =
        f.w.user(
            "seller2@example.test",
            &["sales_clerk", "balance_approver"],
            &[f.w.main.id],
        )
        .await;
    let other = f.confirmed("o2", &customer, 1).await;
    f.cash(&customer, f.w.br_a.id, "100").await;
    let (s, b2) = f
        .use_balance(
            &approver,
            &other,
            json!({"amount": "100", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b2}");
    let (s, own) = f
        .hold_step(&approver, &b2["holds"][0], "confirm", json!({}))
        .await;
    assert_eq!(s, StatusCode::OK, "{own}");
    assert_eq!(own["self_approved"], true);
    let (s, list) = f
        .get_as(&f.head, "/api/v1/balance-holds?self_approved=true")
        .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().expect("rows").len(), 1);

    // The head of branch confirms the first.
    let (s, confirmed) = f.hold_step(&f.head, &hold, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{confirmed}");
    assert_eq!(confirmed["status"], "held");
    assert_eq!(confirmed["self_approved"], false);

    // Issued: one invoice entry, nothing posted between branches.
    let entries = |pool: PgPool| async move {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM finance_entries")
            .fetch_one(&pool)
            .await
            .expect("entries")
    };
    let before = entries(f.w.pool.clone()).await;
    f.hand_over(&order, "o1-hand").await;
    let issued = f.invoice_all("g1").await;
    assert_eq!(issued.len(), 1);
    assert_eq!(entries(f.w.pool.clone()).await, before + 1);
    assert_eq!(f.invoice_due(&issued[0]).await, "8022.40");

    // Finance's monthly report shows it.
    let (s, report) = f
        .get_as(&f.finance, "/api/v1/balance-holds/other-branch-report")
        .await;
    assert_eq!(s, StatusCode::OK, "{report}");
    assert_eq!(report[0]["amount"], "2000.00", "{report}");
    assert_eq!(
        report[0]["selling_branch_id"],
        f.w.main.id.as_uuid().to_string()
    );
    f.ledger_is_whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn finance_cannot_reallocate_or_reverse_held_money_by_accident(pool: PgPool) {
    let f = Floor::ready(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    let payment = f.cash(&customer, f.w.main.id, "2000").await;
    let order = f.confirmed("o1", &customer, 27).await;
    let (s, b) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "2000", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    // Another invoice is issued and owed.
    f.delivered("o2", &customer, 1).await;
    f.invoice_all("g1").await;

    // Re-allocating the payment oldest first would take the held money: refused.
    let (_, p) = f
        .get_as(&f.finance, &format!("{PAYMENTS}/{}", id(&payment)))
        .await;
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{PAYMENTS}/{}/reallocate", id(&payment)),
            "realloc",
            json!({"expected_version": p["version"], "reason": "Tidy up"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "BALANCE_HELD");

    // Reversing it names the order and waits for finance to confirm.
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{PAYMENTS}/{}/reverse", id(&payment)),
            "reverse-1",
            json!({"expected_version": p["version"], "reason": "Keyed twice"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "PAYMENT_HAS_HOLDS");
    assert!(body["message"].as_str().expect("message").contains("SO-"));
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{PAYMENTS}/{}/reverse", id(&payment)),
            "reverse-2",
            json!({"expected_version": p["version"], "reason": "Keyed twice",
                   "release_holds": true}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let b = f.balance(&f.seller, &order).await;
    assert_eq!(b["holds"][0]["status"], "released", "{b}");
    assert_eq!(b["held"], "0.00");
    f.ledger_is_whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn overdue_invoices_come_first_and_someone_else_allows_the_hold(pool: PgPool) {
    let f = Floor::ready(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    f.delivered("old", &customer, 1).await;
    let old = f.invoice_all("g0").await;
    // Its due date passed (a fixture: the API never backdates).
    f.unguarded(
        "UPDATE finance_open_items SET due_date = DATE '2026-01-31'
         WHERE line_id IN (SELECT id FROM finance_lines WHERE entry_id = $1)",
        old[0].entry_id.expect("entry").as_uuid(),
    )
    .await;
    // The payment went oldest first onto the old invoice; the rest is on account.
    f.cash(&customer, f.w.main.id, "2371.20").await;
    f.delivered("older", &customer, 1).await;
    let older = f.invoice_all("g00").await;
    f.unguarded(
        "UPDATE finance_open_items SET due_date = DATE '2026-01-31'
         WHERE line_id IN (SELECT id FROM finance_lines WHERE entry_id = $1)",
        older[0].entry_id.expect("entry").as_uuid(),
    )
    .await;
    let order = f.confirmed("o1", &customer, 5).await;
    let b = f.balance(&f.seller, &order).await;
    assert_eq!(b["overdue"].as_array().expect("overdue").len(), 1, "{b}");
    assert_eq!(b["money"]["available"], "2000.00");

    let (s, body) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "1000", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, b) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "1000", "agreed_by": "Owner",
                   "reason": "Owner promised to clear the old invoice on Friday"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let hold = b["holds"][0].clone();
    assert_eq!(hold["status"], "awaiting_approval");
    assert_eq!(hold["overdue"], true);
    let (s, body) = f.hold_step(&f.seller, &hold, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, ok) = f.hold_step(&f.head, &hold, "confirm", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{ok}");
    assert_eq!(ok["status"], "held");

    // The unpaid invoice can take the rest now, as a normal match (4.3).
    let (s, money) = f
        .post(
            &f.seller,
            &format!(
                "/api/v1/finance/invoices/{}/use-balance",
                older[0].id.as_uuid()
            ),
            "use-on-invoice",
            json!({"amount": "371.20", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{money}");
    assert_eq!(money["available"], "628.80");
    assert_eq!(f.invoice_due(&older[0]).await, "0.00");
    f.ledger_is_whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_order_awaiting_approval_loses_its_hold_with_its_stock_hold(pool: PgPool) {
    use medina_application::ports::reservations::ReservationStore;
    let f = Floor::ready(pool).await;
    let customer = f.customer("Example Pharmacy").await;
    f.cash(&customer, f.w.main.id, "1000").await;
    let order = f.confirmed("o1", &customer, 5).await;
    let (s, b) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "1000", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{b}");
    // A fixture: the order waits for approval and its 4-hour hold has just run out.
    f.unguarded(
        "UPDATE sales_orders SET status = 'awaiting_approval',
                hold_expires_at = now() - interval '1 minute' WHERE id = $1",
        id(&order).parse().expect("uuid"),
    )
    .await;
    f.w.directory.expire_due().await.expect("expiry");
    let b = f.balance(&f.seller, &order).await;
    assert_eq!(b["holds"][0]["status"], "released", "{b}");
    assert_eq!(
        b["holds"][0]["release_reason"],
        "the order's 4-hour hold ran out"
    );
    assert_eq!(b["money"]["available"], "1000.00");
    // Using it again waits for the order to be confirmed again.
    let (s, body) = f
        .use_balance(
            &f.seller,
            &order,
            json!({"amount": "1000", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "HOLD_EXPIRED");
}
