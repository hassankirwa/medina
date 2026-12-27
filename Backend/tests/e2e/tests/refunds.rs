//! Refunds to customers over HTTP (plan `finance-revision` section 8, F6; ADR 0024). Done when:
//! - held money cannot be refunded;
//! - the preparer cannot approve;
//! - the customer statement shows the payment and the refund clearly.
//!
//! Every name, number, amount and reference here is made up. A box sells at 371.20.

mod invoice_floor;
use invoice_floor::*;

const REFUNDS: &str = "/api/v1/finance/refunds";
const PAYMENTS: &str = "/api/v1/finance/payments";

struct Shop {
    f: Floor,
    /// Holds both finance's and the director's roles: still never two people.
    both: TestUser,
    customer: String,
    today: String,
}

impl Shop {
    async fn new(pool: PgPool) -> Self {
        let f = Floor::new(pool).await;
        f.tax().await;
        f.invoicing("inv", Floor::defaults())
            .await
            .expect("settings");
        f.receive("LOT-1", 200).await;
        sqlx::query(
            "INSERT INTO organization_compliance (organization_id, daily_close_from)
             VALUES ($1, current_date - 40)
             ON CONFLICT (organization_id) DO UPDATE SET daily_close_from = EXCLUDED.daily_close_from",
        )
        .bind(f.w.org.id.as_uuid())
        .execute(&f.w.pool)
        .await
        .expect("start");
        sqlx::query(
            "INSERT INTO branch_payment_accounts (organization_id, branch_id, kind, label, number,
                 paybill, start_date)
             VALUES ($1, $2, 'mpesa_till', 'MAIN till (test)', '5550001', NULL, '2026-01-01'),
                    ($1, $2, 'gulf_bank', 'MAIN Gulf (test)', '555000111', '555111', '2026-01-01')
             ON CONFLICT DO NOTHING",
        )
        .bind(f.w.org.id.as_uuid())
        .bind(f.w.main.id.as_uuid())
        .execute(&f.w.pool)
        .await
        .expect("accounts");
        Self {
            both: f
                .w
                .user(
                    "both@example.test",
                    &["finance_officer", "director"],
                    &[f.w.main.id],
                )
                .await,
            customer: f.customer("Synthetic Refund Pharmacy").await,
            today: f.today().await,
            f,
        }
    }

    async fn go(&self, user: &TestUser, path: &str, body: Value) -> (StatusCode, Value) {
        self.f
            .post(user, path, &Uuid::new_v4().to_string(), body)
            .await
    }

    async fn get(&self, user: &TestUser, path: &str) -> Value {
        let (s, v) = Call::get(path).token(&user.token).send(&self.f.w.app).await;
        assert_eq!(s, StatusCode::OK, "{path}: {v}");
        v
    }

    async fn cash(&self, amount: &str) -> Value {
        let (s, p) = self
            .go(
                &self.f.seller,
                PAYMENTS,
                json!({"customer_id": self.customer, "method": "cash", "amount": amount,
                       "at_counter": true, "branch_id": self.f.w.main.id,
                       "paid_by": "Synthetic Payer"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        p
    }

    /// Recorded by finance on MAIN's till, not yet confirmed.
    async fn mpesa(&self, amount: &str, reference: &str) -> Value {
        let (s, p) = self
            .go(
                &self.f.finance,
                PAYMENTS,
                json!({"customer_id": self.customer, "method": "mpesa", "amount": amount,
                       "date": self.today, "reference": reference}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{p}");
        p
    }

    async fn confirm(&self, payment: &Value) {
        let (s, b) = self
            .go(
                &self.f.seller,
                &format!("/api/v1/customer-payments/{}/hand-check", id(payment)),
                json!({"note": "Saw it in the till messages"}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{b}");
    }

    async fn options(&self) -> Value {
        self.get(
            &self.f.seller,
            &format!("{REFUNDS}/options?customer_id={}", self.customer),
        )
        .await
    }

    /// The options' line for a payment (null when nothing is left of it).
    async fn source(&self, payment: &Value) -> Value {
        self.options().await["sources"]
            .as_array()
            .expect("sources")
            .iter()
            .find(|s| s["credit"]["payment_id"] == payment["id"])
            .cloned()
            .unwrap_or_default()
    }

    /// An M-Pesa number of the customer's, saved by the seller and checked by finance.
    async fn number(&self) -> Value {
        let (s, a) = self
            .go(
                &self.f.seller,
                &format!("/api/v1/customers/{}/refund-accounts", self.customer),
                json!({"kind": "mpesa", "number": "0712 000 111", "holder_name": "Synthetic Owner"}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{a}");
        let (s, a) = self
            .go(
                &self.f.finance,
                &format!("/api/v1/finance/refund-accounts/{}/check", id(&a)),
                json!({"expected_version": a["version"], "note": "Called the owner"}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{a}");
        a
    }

    async fn ask(
        &self,
        user: &TestUser,
        payment: &Value,
        amount: &str,
        extra: Value,
    ) -> (StatusCode, Value) {
        let mut body = json!({"customer_id": self.customer,
            "source_line_id": self.source(payment).await["credit"]["line_id"],
            "amount": amount, "method": "cash", "reason": "Ordered less than they paid"});
        for (k, v) in extra.as_object().expect("extra") {
            body[k] = v.clone();
        }
        self.go(user, REFUNDS, body).await
    }

    async fn step(
        &self,
        user: &TestUser,
        refund: &Value,
        step: &str,
        mut body: Value,
    ) -> (StatusCode, Value) {
        body["expected_version"] = refund["version"].clone();
        self.go(user, &format!("{REFUNDS}/{}/{step}", id(refund)), body)
            .await
    }

    async fn ok(&self, user: &TestUser, refund: &Value, step: &str, body: Value) -> Value {
        let (s, r) = self.step(user, refund, step, body).await;
        assert_eq!(s, StatusCode::OK, "{step}: {r}");
        r
    }

    /// Asked for by the seller, prepared, approved and sent by M-Pesa.
    async fn sent(&self, payment: &Value, account: &Value, amount: &str, reference: &str) -> Value {
        let (s, r) = self
            .ask(
                &self.f.seller,
                payment,
                amount,
                json!({"method": "mpesa", "refund_account_id": account["id"]}),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{r}");
        let r = self.ok(&self.f.finance, &r, "prepare", json!({})).await;
        let r = self.ok(&self.f.director, &r, "approve", json!({})).await;
        self.ok(
            &self.f.finance,
            &r,
            "send",
            json!({"reference": reference, "charge": "13"}),
        )
        .await
    }

    async fn payment(&self, payment: &Value) -> Value {
        self.get(&self.f.finance, &format!("{PAYMENTS}/{}", id(payment)))
            .await
    }

    /// The balance of the account with a code, or of MAIN's account of a kind.
    async fn balance(&self, account: &str) -> String {
        sqlx::query_scalar(
            "SELECT COALESCE(sum(l.debit - l.credit), 0)::numeric(14, 2)::text
             FROM finance_accounts a JOIN finance_lines l ON l.account_id = a.id
             WHERE a.organization_id = $1
               AND (a.code = $2 OR a.id IN (SELECT default_account_id FROM finance_journals
                                            WHERE branch_id = $3 AND kind::text = $2 AND active))",
        )
        .bind(self.f.w.org.id.as_uuid())
        .bind(account)
        .bind(self.f.w.main.id.as_uuid())
        .fetch_one(&self.f.w.pool)
        .await
        .expect("balance")
    }

    async fn whole(&self) {
        let open: i64 =
            sqlx::query_scalar("SELECT count(*) FROM finance_open_item_differences($1)")
                .bind(self.f.w.org.id.as_uuid())
                .fetch_one(&self.f.w.pool)
                .await
                .expect("open items");
        assert_eq!(open, 0, "finance_open_item_differences");
    }

    /// The step the refund waits for in the user's My Tasks, and whether they made it.
    async fn task(&self, user: &TestUser) -> Option<(String, bool)> {
        let v = self.get(user, "/api/v1/my-tasks?type=refund").await;
        v["items"].as_array().expect("items").first().map(|t| {
            (
                t["collection"].as_str().expect("step").to_owned(),
                t["self_created"] == true,
            )
        })
    }

    /// Imports MAIN's M-Pesa statement of `(reference, in, out)` lines for today.
    async fn till_statement(&self, lines: &[(&str, &str, &str)]) -> Value {
        let mut file = String::from(
            "Receipt No.,Completion Time,Initiation Time,Details,Transaction Status,Paid In,\
             Withdrawn,Balance,Balance Confirmed,Reason Type,Other Party Info,\
             Linked Transaction ID,A/C No.\n",
        );
        for (r, paid, out) in lines {
            file.push_str(&format!(
                "{r},{0} 09:00:00,{0} 09:00:00,Synthetic line,Completed,{paid},{out},0.00,true,Pay,,,\n",
                self.today
            ));
        }
        let journal: Uuid = sqlx::query_scalar(
            "SELECT id FROM finance_journals WHERE branch_id = $1 AND kind = 'mpesa' AND active",
        )
        .bind(self.f.w.main.id.as_uuid())
        .fetch_one(&self.f.w.pool)
        .await
        .expect("journal");
        let (s, i) = Call::post(format!(
            "/api/v1/finance/statement-imports?journal_id={journal}&file_name=till.csv"
        ))
        .token(&self.f.finance.token)
        .csv(file.as_bytes())
        .send(&self.f.w.app)
        .await;
        assert_eq!(s, StatusCode::CREATED, "{i}");
        i
    }

    async fn limit(&self, name: &str, limit: Option<&str>) {
        let mut input = medina_domain::finance::credit_control::CreditControl::sample();
        input.cash_refund_limit = limit.map(str::to_owned);
        self.f.credit_control(name, &input).await;
    }
}

fn refused(r: &(StatusCode, Value), code: &str) {
    assert_eq!(
        (r.0, &r.1["code"]),
        (StatusCode::CONFLICT, &json!(code)),
        "{}",
        r.1
    );
}

fn invalid(r: &(StatusCode, Value), field: &str) {
    assert_eq!(r.0, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.1);
    assert!(r.1.to_string().contains(field), "no {field}: {}", r.1);
}

fn own(r: &(StatusCode, Value)) {
    assert_eq!(
        (r.0, &r.1["code"]),
        (StatusCode::FORBIDDEN, &json!("SELF_APPROVAL")),
        "{}",
        r.1
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_refund_is_asked_for_prepared_approved_by_another_and_sent(pool: PgPool) {
    let s = Shop::new(pool).await;
    let f = &s.f;
    let paid = s.mpesa("5000", "TESTPAY001").await;

    // Not confirmed yet: nothing to give back.
    assert_eq!(s.source(&paid).await["refundable"], "0.00");
    let account = s.number().await;
    let by_mpesa = json!({"method": "mpesa", "refund_account_id": account["id"]});
    refused(
        &s.ask(&f.seller, &paid, "2000", by_mpesa.clone()).await,
        "NOT_CONFIRMED",
    );
    s.confirm(&paid).await;
    let source = s.source(&paid).await;
    assert_eq!(
        (&source["refundable"], &source["preferred_method"]),
        (&json!("5000.00"), &json!("mpesa")),
        "{source}"
    );

    // Only who may ask, at the branch that received it, and no more than there is.
    let away =
        f.w.user("away@example.test", &["sales_clerk"], &[f.w.br_a.id])
            .await;
    for user in [&away, &f.director] {
        let (st, b) = s.ask(user, &paid, "2000", by_mpesa.clone()).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{b}");
    }
    refused(
        &s.ask(&f.seller, &paid, "5000.01", by_mpesa.clone()).await,
        "NOT_REFUNDABLE",
    );
    invalid(
        &s.ask(&f.seller, &paid, "0", by_mpesa.clone()).await,
        "amount",
    );
    invalid(
        &s.ask(&f.seller, &paid, "10", json!({"method": "mpesa"}))
            .await,
        "refund_account_id",
    );
    invalid(
        &s.ask(&f.seller, &paid, "10", json!({})).await,
        "method_reason",
    );

    let (st, r) = s.ask(&f.seller, &paid, "2000", by_mpesa.clone()).await;
    assert_eq!(st, StatusCode::CREATED, "{r}");
    assert_eq!(
        (&r["status"], &r["small_cash"]),
        (&json!("requested"), &json!(false)),
        "{r}"
    );
    assert!(r["code"].as_str().expect("code").starts_with("RFD-"));
    // Set aside, and nothing posted yet.
    let source = s.source(&paid).await;
    assert_eq!(
        (
            &source["credit"]["open"],
            &source["credit"]["refunding"],
            &source["refundable"]
        ),
        (&json!("5000.00"), &json!("2000.00"), &json!("3000.00")),
        "{source}"
    );
    refused(
        &s.ask(&f.seller, &paid, "3000.01", by_mpesa.clone()).await,
        "BALANCE_HELD",
    );
    assert_eq!(s.balance("mpesa").await, "5000.00");
    let (st, _) = Call::get(format!("{REFUNDS}/{}", id(&r)))
        .token(&away.token)
        .send(&f.w.app)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Finance prepares; who prepared never approves, whatever else they may do.
    assert_eq!(s.task(&f.finance).await, Some(("prepare".into(), false)));
    assert_eq!(s.task(&f.director).await, None);
    for user in [&f.seller, &f.head] {
        let (st, _) = s.step(user, &r, "prepare", json!({})).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
    }
    let (st, b) = s.step(&f.director, &r, "approve", json!({})).await;
    assert_eq!(
        (st, &b["code"]),
        (StatusCode::CONFLICT, &json!("INVALID_STATE"))
    );
    let r = s
        .ok(&s.both, &r, "prepare", json!({"note": "Paid twice"}))
        .await;
    assert_eq!(r["status"], "prepared");
    own(&s.step(&s.both, &r, "approve", json!({})).await);
    assert_eq!(s.task(&s.both).await, Some(("approve".into(), true)));
    for user in [&f.finance, &f.seller, &f.head] {
        let (st, _) = s.step(user, &r, "approve", json!({})).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
    }
    let (st, _) = s
        .step(&f.finance, &r, "send", json!({"reference": "TESTREF001"}))
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let r = s.ok(&f.director, &r, "approve", json!({})).await;
    assert_eq!(s.task(&f.director).await, None);
    assert_eq!(s.task(&f.finance).await, Some(("send".into(), false)));

    // Sent: posted, matched to the payment, with the charge to Bank charges.
    invalid(
        &s.step(&f.finance, &r, "send", json!({})).await,
        "reference",
    );
    let (st, _) = s
        .step(&f.head, &r, "send", json!({"reference": "TESTREF001"}))
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let r = s
        .ok(
            &f.finance,
            &r,
            "send",
            json!({"reference": "TESTREF001", "charge": "13"}),
        )
        .await;
    assert_eq!(r["status"], "paid", "{r}");
    assert_eq!(s.balance("mpesa").await, "2987.00");
    assert_eq!(s.balance("6200").await, "13.00");
    assert_eq!(s.balance("1100").await, "-3000.00");
    let p = s.payment(&paid).await;
    assert_eq!(
        (
            &p["allocated"],
            &p["on_account"],
            &p["refunded"],
            &p["status"]
        ),
        (
            &json!("0.00"),
            &json!("3000.00"),
            &json!("2000.00"),
            &json!("on_account")
        ),
        "{p}"
    );
    assert_eq!(p["matches"], json!([]));

    // The customer's statement: the payment, then the refund that names it.
    let statement = s
        .get(
            &f.finance,
            &format!(
                "/api/v1/finance/receivables/customers/{}/statement?from={}&to={}",
                s.customer, s.today, s.today
            ),
        )
        .await;
    let line = |kind: &str| {
        statement["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .find(|l| l["kind"] == kind)
            .unwrap_or_else(|| panic!("no {kind} in {statement}"))
            .clone()
    };
    assert_eq!(line("payment")["document"], p["code"]);
    let given = line("refund");
    assert_eq!(given["document"], r["code"], "{given}");
    assert_eq!(given["debit"], "2000.00", "{given}");
    assert_eq!(
        given["detail"],
        format!(
            "M-Pesa TESTREF001, refund of {}",
            p["code"].as_str().expect("code")
        )
    );
    // The rest too: the payment is refunded in full.
    s.sent(&paid, &account, "3000", "TESTREF002").await;
    let p = s.payment(&paid).await;
    assert_eq!(
        (&p["status"], &p["refunded"]),
        (&json!("refunded"), &json!("5000.00")),
        "{p}"
    );
    assert_eq!(s.balance("1100").await, "0.00");
    s.whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn held_money_is_never_refunded_nor_refunded_twice(pool: PgPool) {
    let s = Shop::new(pool).await;
    let f = &s.f;
    let paid = s.cash("5000").await;
    let order = f.confirmed("o1", &s.customer, 10).await;
    let hold = format!("{ORDERS}/{}/balance-holds", id(&order));
    let (st, b) = s
        .go(
            &f.seller,
            &hold,
            json!({"amount": "3000", "agreed_by": "Owner"}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{b}");
    assert_eq!(s.source(&paid).await["refundable"], "2000.00");
    let r = s.ask(&f.seller, &paid, "2000.01", json!({})).await;
    refused(&r, "BALANCE_HELD");
    assert!(r.1["message"].as_str().expect("message").contains("2000"));

    // Two people ask for the same money at once: one gets it.
    let line = s.source(&paid).await["credit"]["line_id"].clone();
    let body = json!({"customer_id": s.customer, "source_line_id": line, "amount": "2000",
                      "method": "cash", "reason": "Overpaid"});
    let (a, b) = tokio::join!(
        s.go(&f.seller, REFUNDS, body.clone()),
        s.go(&f.head, REFUNDS, body.clone())
    );
    let created: Vec<_> = [&a, &b]
        .into_iter()
        .filter(|r| r.0 == StatusCode::CREATED)
        .collect();
    assert_eq!(created.len(), 1, "{a:?} {b:?}");
    let refund = created[0].1.clone();

    // What is asked for is not available to an order either.
    let other = f.confirmed("o2", &s.customer, 1).await;
    let (st, b) = s
        .go(
            &f.seller,
            &format!("{ORDERS}/{}/balance-holds", id(&other)),
            json!({"amount": "1", "agreed_by": "Owner"}),
        )
        .await;
    refused(&(st, b), "NOT_ENOUGH_BALANCE");

    // Finance refuses it with a reason: the money is available again.
    invalid(
        &s.step(&f.finance, &refund, "reject", json!({"reason": " "}))
            .await,
        "reason",
    );
    let r = s
        .ok(
            &f.finance,
            &refund,
            "reject",
            json!({"reason": "They will order again"}),
        )
        .await;
    assert_eq!(
        (&r["status"], &r["close_reason"]),
        (&json!("rejected"), &json!("They will order again"))
    );
    assert_eq!(s.source(&paid).await["refundable"], "2000.00");

    // Only who asked withdraws.
    let (_, r) = s.ask(&f.seller, &paid, "500", json!({})).await;
    let (st, _) = s
        .step(&f.head, &r, "withdraw", json!({"reason": "x"}))
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let r = s
        .ok(
            &f.seller,
            &r,
            "withdraw",
            json!({"reason": "Customer changed their mind"}),
        )
        .await;
    assert_eq!(r["status"], "withdrawn");
    let (st, _) = s.step(&f.finance, &r, "prepare", json!({})).await;
    assert_eq!(st, StatusCode::CONFLICT);
    s.whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_retried_request_answers_with_the_same_refund(pool: PgPool) {
    let s = Shop::new(pool).await;
    let paid = s.cash("800").await;
    let line = s.source(&paid).await["credit"]["line_id"].clone();
    let body = json!({"customer_id": s.customer, "source_line_id": line, "amount": "800",
                      "method": "cash", "reason": "Overpaid"});
    let (a, first) = s.f.post(&s.f.seller, REFUNDS, "same", body.clone()).await;
    let (b, second) = s.f.post(&s.f.seller, REFUNDS, "same", body).await;
    assert_eq!((a, b), (StatusCode::CREATED, StatusCode::CREATED));
    assert_eq!(first["id"], second["id"]);
    let list = s.get(&s.f.seller, &format!("{REFUNDS}?open=true")).await;
    assert_eq!(list["items"].as_array().expect("items").len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_customer_with_unpaid_invoices_is_refunded_only_with_a_reason(pool: PgPool) {
    let s = Shop::new(pool).await;
    let f = &s.f;
    let paid = s.cash("1000").await;
    f.delivered("d1", &s.customer, 1).await;
    for (i, draft) in f
        .generate("g1")
        .await
        .expect("generate")
        .into_iter()
        .enumerate()
    {
        f.issue(&format!("g1-{i}"), draft).await.expect("issue");
    }
    let options = s.options().await;
    let unpaid = options["unpaid"].as_array().expect("unpaid");
    assert_eq!(unpaid.len(), 1, "{options}");
    assert_eq!(unpaid[0]["balance_due"], "371.20");
    invalid(
        &s.ask(&f.seller, &paid, "500", json!({})).await,
        "unpaid_reason",
    );
    let (st, r) = s
        .ask(
            &f.seller,
            &paid,
            "500",
            json!({"unpaid_reason": "They pay invoices at month end"}),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{r}");
    assert_eq!(r["unpaid_now"], "371.20");

    // Moving the payment onto invoices never touches what is asked for.
    let p = s.payment(&paid).await;
    let (st, p) = s
        .go(
            &f.finance,
            &format!("{PAYMENTS}/{}/reallocate", id(&paid)),
            json!({"expected_version": p["version"], "reason": "Pay the invoice"}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{p}");
    assert_eq!(p["allocated"], "371.20");
    assert_eq!(s.source(&paid).await["refundable"], "128.80");
    // Nor does doing it again undo a sent refund.
    let r = s.ok(&f.finance, &r, "prepare", json!({})).await;
    let r = s.ok(&f.director, &r, "approve", json!({})).await;
    let r = s
        .ok(
            &f.seller,
            &r,
            "send",
            json!({"received_by": "Synthetic Owner"}),
        )
        .await;
    let (st, p) = s
        .go(
            &f.finance,
            &format!("{PAYMENTS}/{}/reallocate", id(&paid)),
            json!({"expected_version": p["version"], "reason": "Again"}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{p}");
    assert_eq!(
        (&p["allocated"], &p["refunded"], &p["on_account"]),
        (&json!("371.20"), &json!("500.00"), &json!("128.80")),
        "{p}"
    );
    // The payment is not reversed while its money is refunded, nor the refund's entry.
    let r2 = s
        .go(
            &f.finance,
            &format!("{PAYMENTS}/{}/reverse", id(&paid)),
            json!({"expected_version": p["version"], "reason": "Keyed twice"}),
        )
        .await;
    refused(&r2, "PAYMENT_HAS_REFUND");
    let r2 = s
        .go(
            &f.finance,
            &format!(
                "/api/v1/finance/entries/{}/reverse",
                r["entry_id"].as_str().expect("entry")
            ),
            json!({"entry_date": s.today, "reason": "Wrong"}),
        )
        .await;
    refused(&r2, "USE_REFUND_RETURN");
    s.whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn refunds_go_only_to_a_number_someone_else_checked(pool: PgPool) {
    let s = Shop::new(pool).await;
    let f = &s.f;
    let paid = s.mpesa("900", "TESTPAY002").await;
    s.confirm(&paid).await;
    let accounts = format!("/api/v1/customers/{}/refund-accounts", s.customer);
    let new = |kind: &str, number: &str, bank: Value| json!({"kind": kind, "number": number, "bank_name": bank, "holder_name": "Synthetic Owner"});
    invalid(
        &s.go(&f.seller, &accounts, new("mpesa", "12345", Value::Null))
            .await,
        "number",
    );
    invalid(
        &s.go(&f.seller, &accounts, new("bank", "0011223344", Value::Null))
            .await,
        "bank_name",
    );
    let (st, a) = s
        .go(
            &f.finance,
            &accounts,
            new("mpesa", "0712000222", Value::Null),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{a}");
    assert_eq!(a["number"], "+254712000222");
    refused(
        &s.go(
            &f.seller,
            &accounts,
            new("mpesa", "+254 712 000 222", Value::Null),
        )
        .await,
        "ACCOUNT_SAVED",
    );

    let (st, r) = s
        .ask(
            &f.seller,
            &paid,
            "900",
            json!({"method": "mpesa", "refund_account_id": a["id"]}),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{r}");
    refused(
        &s.step(&f.finance, &r, "prepare", json!({})).await,
        "ACCOUNT_NOT_CHECKED",
    );
    // Never checked by who saved it.
    let check = format!("/api/v1/finance/refund-accounts/{}/check", id(&a));
    let note = json!({"expected_version": a["version"], "note": "Called the owner"});
    own(&s.go(&f.finance, &check, note.clone()).await);
    let (st, _) = s.go(&f.seller, &check, note.clone()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, a) = s.go(&f.director, &check, note).await;
    assert_eq!(st, StatusCode::OK, "{a}");
    let r = s.ok(&f.finance, &r, "prepare", json!({})).await;

    // No longer used: the approval stops, and the refund starts again.
    let (st, a) = s
        .go(
            &f.finance,
            &format!("/api/v1/finance/refund-accounts/{}/retire", id(&a)),
            json!({"expected_version": a["version"], "reason": "Lost the phone"}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{a}");
    refused(
        &s.step(&f.director, &r, "approve", json!({})).await,
        "ACCOUNT_NOT_CHECKED",
    );
    let r = s
        .ok(
            &f.director,
            &r,
            "reject",
            json!({"reason": "Number no longer used"}),
        )
        .await;
    assert_eq!(r["status"], "rejected");

    // The database holds the line whatever the application does.
    for sql in [
        "UPDATE customer_refund_accounts SET number = '+254712000333'",
        "UPDATE customer_refunds SET amount = 1",
        "DELETE FROM customer_refunds",
    ] {
        assert!(
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .execute(&f.w.pool)
                .await
                .is_err(),
            "{sql}"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn small_cash_refunds_need_a_limit_and_another_person_at_the_branch(pool: PgPool) {
    let s = Shop::new(pool).await;
    let f = &s.f;
    let paid = s.cash("9000").await;

    // No limit set (the default): the director approves every one.
    let (_, r) = s.ask(&f.seller, &paid, "100", json!({})).await;
    assert_eq!(r["small_cash"], false, "{r}");
    let (st, _) = s.step(&f.head, &r, "approve", json!({})).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    s.ok(&f.seller, &r, "withdraw", json!({"reason": "Ask again"}))
        .await;

    s.limit("cc1", Some("1000")).await;
    assert_eq!(s.options().await["cash_limit"], "1000.00");
    let (_, over) = s.ask(&f.seller, &paid, "1000.01", json!({})).await;
    assert_eq!(over["small_cash"], false, "{over}");

    // The head of branch's own request goes to someone else.
    let (_, mine) = s.ask(&f.head, &paid, "200", json!({})).await;
    assert_eq!(mine["small_cash"], true, "{mine}");
    own(&s.step(&f.head, &mine, "approve", json!({})).await);
    assert_eq!(s.task(&f.head).await, Some(("small_cash".into(), true)));

    let (_, r) = s.ask(&f.seller, &paid, "700", json!({})).await;
    let r = s.ok(&f.head, &r, "approve", json!({})).await;
    assert_eq!(
        (&r["status"], &r["prepared_by_name"]),
        (&json!("approved"), &Value::Null),
        "{r}"
    );
    // The limit holds for all of one customer's in a day.
    let (_, second) = s.ask(&f.seller, &paid, "301", json!({})).await;
    refused(
        &s.step(&f.head, &second, "approve", json!({})).await,
        "OVER_CASH_LIMIT",
    );

    // The counter hands it over today, naming who took it.
    assert_eq!(s.task(&f.seller).await, Some(("hand_over".into(), false)));
    invalid(
        &s.step(&f.seller, &r, "send", json!({})).await,
        "received_by",
    );
    invalid(
        &s.step(
            &f.seller,
            &r,
            "send",
            json!({"received_by": "Owner", "reference": "X"}),
        )
        .await,
        "reference",
    );
    let (st, _) = s
        .step(&f.finance, &r, "send", json!({"received_by": "Owner"}))
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "finance has no till");
    let r = s
        .ok(
            &f.seller,
            &r,
            "send",
            json!({"received_by": "Synthetic Owner"}),
        )
        .await;
    assert_eq!(s.balance("cash").await, "8300.00");

    // The branch's day: received less given back is what the till should hold.
    let days = "/api/v1/finance/branch-days";
    let (st, day) = s
        .go(
            &f.seller,
            days,
            json!({"branch_id": f.w.main.id, "day": s.today, "counted": "8300"}),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{day}");
    let cash = &day["cash"];
    assert_eq!(
        (
            &cash["received"],
            &cash["returned"],
            &cash["other"],
            &cash["expected"],
            &day["difference"]
        ),
        (
            &json!("9000.00"),
            &json!("700.00"),
            &json!("0.00"),
            &json!("8300.00"),
            &json!("0.00")
        ),
        "{day}"
    );
    let (st, day) = s
        .go(
            &f.head,
            &format!("{days}/{}/close", id(&day)),
            json!({"expected_version": day["version"]}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{day}");

    // Closed: no more cash leaves today, and none comes back.
    let mine = s.ok(&f.finance, &mine, "prepare", json!({})).await;
    let mine = s.ok(&f.director, &mine, "approve", json!({})).await;
    refused(
        &s.step(&f.seller, &mine, "send", json!({"received_by": "Owner"}))
            .await,
        "DAY_CLOSED",
    );
    refused(
        &s.step(
            &f.finance,
            &r,
            "return",
            json!({"reason": "Customer brought it back"}),
        )
        .await,
        "DAY_CLOSED",
    );

    // The limit is taken away: what was within it now goes to the director.
    s.limit("cc2", None).await;
    refused(
        &s.step(&f.head, &second, "approve", json!({})).await,
        "OVER_CASH_LIMIT",
    );
    s.whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_sent_refund_is_found_on_the_statement_and_may_come_back(pool: PgPool) {
    let s = Shop::new(pool).await;
    let f = &s.f;
    let paid = s.mpesa("4000", "TESTPAY003").await;
    s.confirm(&paid).await;
    let account = s.number().await;
    let first = s.sent(&paid, &account, "1500", "TESTREF011").await;
    let second = s.sent(&paid, &account, "700", "TESTREF012").await;

    // One code sends one refund.
    let (_, r) = s
        .ask(
            &f.seller,
            &paid,
            "50",
            json!({"method": "mpesa", "refund_account_id": account["id"]}),
        )
        .await;
    let r = s.ok(&f.finance, &r, "prepare", json!({})).await;
    let r = s.ok(&f.director, &r, "approve", json!({})).await;
    refused(
        &s.step(&f.finance, &r, "send", json!({"reference": "testref011"}))
            .await,
        "REFERENCE_USED",
    );

    // Its own code and amount: matched by itself. The amount alone: only suggested.
    let import = s
        .till_statement(&[
            ("TESTPAY003", "4000.00", ""),
            ("TESTREF011", "", "-1513.00"),
            ("OTHERCODE1", "", "-713.00"),
        ])
        .await;
    let line = |reference: &str| {
        import["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .find(|l| l["reference"] == reference)
            .unwrap_or_else(|| panic!("no {reference} in {import}"))
            .clone()
    };
    assert_eq!(line("TESTREF011")["status"], "refund", "{import}");
    assert_eq!(line("OTHERCODE1")["status"], "unmatched");
    let read = |r: &Value| format!("{REFUNDS}/{}", id(r));
    let first = s.get(&f.finance, &read(&first)).await;
    assert_eq!(first["line"]["reference"], "TESTREF011", "{first}");
    let second = s.get(&f.finance, &read(&second)).await;
    assert_eq!(second["line"], Value::Null);
    assert_eq!(second["suggestions"][0]["reference"], "OTHERCODE1");
    let to = json!({"line_id": second["suggestions"][0]["line_id"],
                    "line_version": second["suggestions"][0]["line_version"]});
    let (st, _) = s.step(&f.head, &second, "match", to.clone()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let wrong = json!({"line_id": line("TESTPAY003")["id"], "line_version": 1});
    refused(
        &s.step(&f.finance, &second, "match", wrong).await,
        "LINE_DOES_NOT_FIT",
    );
    let second = s.ok(&f.finance, &second, "match", to).await;
    assert_eq!(second["line"]["reference"], "OTHERCODE1");

    // It came back. The statement match is undone first; the payment has its money again.
    let why = json!({"reason": "M-Pesa reversed it: wrong number"});
    refused(
        &s.step(&f.finance, &second, "return", why.clone()).await,
        "REFUND_ON_STATEMENT",
    );
    let second = s
        .ok(
            &f.finance,
            &second,
            "unmatch",
            json!({"reason": "It came back"}),
        )
        .await;
    let (st, _) = s.step(&f.seller, &second, "return", why.clone()).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(s.source(&paid).await["refundable"], "1750.00");
    let second = s.ok(&f.finance, &second, "return", why).await;
    assert_eq!(second["status"], "returned", "{second}");
    assert_eq!(s.source(&paid).await["refundable"], "2450.00");
    assert_eq!(s.payment(&paid).await["refunded"], "1500.00");
    let (st, _) = s
        .step(&f.finance, &second, "return", json!({"reason": "Again"}))
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    s.whole().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn late_and_open_refunds_show_in_reconciliation_and_month_end(pool: PgPool) {
    let s = Shop::new(pool).await;
    let f = &s.f;
    let paid = s.mpesa("4000", "TESTPAY004").await;
    s.confirm(&paid).await;
    let account = s.number().await;
    let month = &s.today[..7];
    let settled = || async {
        let v = s
            .get(&f.finance, &format!("/api/v1/finance/periods/{month}"))
            .await;
        v["checks"]
            .as_array()
            .expect("checks")
            .iter()
            .find(|c| c["key"] == "refunds_settled")
            .unwrap_or_else(|| panic!("no refunds_settled in {v}"))["ok"]
            .clone()
    };
    assert_eq!(settled().await, true);
    let (_, open) = s
        .ask(
            &f.seller,
            &paid,
            "50",
            json!({"method": "mpesa", "refund_account_id": account["id"]}),
        )
        .await;
    assert_eq!(settled().await, false);
    s.ok(&f.seller, &open, "withdraw", json!({"reason": "Mistake"}))
        .await;
    assert_eq!(settled().await, true);

    let sent = s.sent(&paid, &account, "1500", "TESTREF021").await;
    let late = || async {
        s.get(
            &f.finance,
            &format!("/api/v1/finance/reconciliation?day={}", s.today),
        )
        .await["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|i| i["kind"] == "refund_late")
            .cloned()
    };
    assert_eq!(late().await, None);
    f.unguarded(
        "UPDATE customer_refunds SET paid_on = paid_on - 20 WHERE id = $1",
        id(&sent).parse().expect("id"),
    )
    .await;
    let item = late().await.expect("late");
    assert_eq!(
        (&item["reference"], &item["amount"]),
        (&sent["code"], &json!("1500.00")),
        "{item}"
    );
    let (st, b) = s
        .go(
            &f.finance,
            "/api/v1/finance/reconciliation/explanations",
            json!({"kind": "refund_late", "object_id": sent["id"],
                   "reason": "M-Pesa sends the statement next week"}),
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT, "{b}");
    assert_eq!(
        late().await.expect("late")["explanation"],
        "M-Pesa sends the statement next week"
    );
}
