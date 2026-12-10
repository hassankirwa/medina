//! Write-offs over HTTP (plan `finance` phase 8.4, rule 5; gate Q2, Q3): finance requests with
//! a reason and evidence; the director approves, never the requester (the database holds the
//! rule too); amounts never pass what is due, checked again at approval; approval posts
//! WO-YYYY-NNNNN in the Adjustments journal (Dr 6100 Bad debts, Cr 1100 Receivables matched to
//! each invoice) and queues a credit rules run for the customer; a closed month refuses it;
//! reversal re-opens the invoices.
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.

mod invoice_floor;

use invoice_floor::*;
use medina_domain::finance::credit_control::CreditControl;

const WO: &str = "/api/v1/finance/write-offs";

fn fields(body: &Value) -> Vec<String> {
    body["details"]["fields"]
        .as_array()
        .map(|f| {
            f.iter()
                .map(|f| f["field"].as_str().unwrap_or_default().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

impl Floor {
    async fn step_wo(
        &self,
        user: &TestUser,
        w: &Value,
        step: &str,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        self.post(
            user,
            &format!("{WO}/{}/{step}", id(w)),
            &format!("{}-{step}-{}", id(w), version(w)),
            json!({"expected_version": version(w), "comment": comment}),
        )
        .await
    }

    async fn evidence(
        &self,
        user: &TestUser,
        w: &Value,
        name: &str,
        body: &[u8],
    ) -> (StatusCode, Value) {
        Call::post(format!("{WO}/{}/evidence?file_name={name}", id(w)))
            .token(&user.token)
            .bytes("application/octet-stream", body)
            .send(&self.w.app)
            .await
    }

    async fn rules_runs(&self, customer: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE kind = 'credit_rules'
               AND payload->>'customer_id' = $1",
        )
        .bind(customer)
        .fetch_one(&self.w.pool)
        .await
        .expect("jobs")
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn write_offs_take_four_eyes_stay_within_what_is_due_and_reverse_to_open(pool: PgPool) {
    let f = Floor::new(pool.clone()).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.credit_control("cc", &CreditControl::sample()).await;
    f.receive("LOT-1", 20).await;
    let customer = f.customer("Example Pharmacy").await;
    // Finance officer and director in one person: may request and approve, never the same one.
    let boss =
        f.w.user(
            "boss@example.test",
            &["finance_officer", "director"],
            &[f.w.main.id],
        )
        .await;

    // Two invoices of 5 boxes: 1,856.00 each.
    f.delivered("order-1", &customer, 5).await;
    f.delivered("order-2", &customer, 5).await;
    for (i, inv) in f.generate("g1").await.expect("generate").iter().enumerate() {
        f.issue(&format!("issue-{i}"), *inv).await.expect("issue");
    }
    let open = f.open_lines(&customer).await;
    assert_eq!(open.len(), 2);
    let (first, second) = (open[0].0.clone(), open[1].0.clone());

    // Only finance requests; never more than is due, nor an invoice of someone else.
    let ask = |amount: &str| {
        json!({"customer_id": customer, "reason": "Pharmacy closed; owner cannot be traced",
               "lines": [{"line_id": first, "amount": "1856.00"},
                         {"line_id": second, "amount": amount}]})
    };
    let (s, body) = f.post(&f.seller, WO, "seller", ask("100.00")).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = f.post(&f.finance, WO, "too-much", ask("1856.01")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["lines[1].amount"]);
    let (s, body) = f
        .post(
            &f.finance,
            WO,
            "foreign",
            json!({"customer_id": customer, "reason": "x",
                   "lines": [{"line_id": Uuid::now_v7(), "amount": "1"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["lines[0].line_id"]);

    let (s, w) = f.post(&f.finance, WO, "wo-1", ask("100.00")).await;
    assert_eq!(s, StatusCode::CREATED, "{w}");
    assert_eq!(
        (&w["status"], &w["amount"], &w["code"]),
        (&json!("requested"), &json!("1956.00"), &Value::Null)
    );
    let (_, again) = f.post(&f.finance, WO, "wo-1", ask("100.00")).await;
    assert_eq!(
        again["id"], w["id"],
        "the same key answers the same write-off"
    );

    // Evidence: PDF, JPEG or PNG only, at most five.
    let (s, body) = f
        .evidence(&f.finance, &w, "note.html", b"<html></html>")
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    for n in 0..5 {
        let (s, body) = f
            .evidence(
                &f.finance,
                &w,
                &format!("letter-{n}.pdf"),
                b"%PDF-1.7 synthetic",
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
    }
    let (s, body) = f.evidence(&f.finance, &w, "six.pdf", b"%PDF-1.7 six").await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "EVIDENCE_LIMIT");
    let (_, w) = Call::get(format!("{WO}/{}", id(&w)))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(w["evidence"].as_array().map(Vec::len), Some(5));

    // Four eyes: finance cannot approve; the boss cannot approve their own request, and the
    // database refuses it too.
    let (s, body) = f.step_wo(&f.finance, &w, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, own) = f
        .post(
            &boss,
            WO,
            "boss-own",
            json!({"customer_id": customer, "reason": "Own request",
                   "lines": [{"line_id": second, "amount": "1.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{own}");
    let (s, body) = f.step_wo(&boss, &own, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "SELF_APPROVAL");
    let refused = sqlx::query(
        "UPDATE write_offs SET status = 'rejected', decided_by = requested_by,
             decided_at = now(), decision_comment = 'mine'
         WHERE id = $1::uuid",
    )
    .bind(id(&own))
    .execute(&pool)
    .await;
    assert!(refused.is_err(), "the database holds four eyes");
    let (s, body) = f
        .step_wo(&boss, &own, "withdraw", Some("Raised by mistake"))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "withdrawn");

    // The director approves: WO-YYYY-00001 in ADJ, the first invoice settled, the second down
    // by 100.00, and the customer's credit rules queued.
    let runs_before = f.rules_runs(&customer).await;
    let (s, posted) = f.step_wo(&f.director, &w, "approve", Some("Agreed")).await;
    assert_eq!(s, StatusCode::OK, "{posted}");
    let year = &f.today().await[..4];
    assert_eq!(posted["status"], "posted");
    assert_eq!(posted["code"], format!("WO-{year}-00001"));
    let open = f.open_lines(&customer).await;
    assert_eq!(open, vec![(second.clone(), "1756.00".to_owned())]);
    let (journal, debit, account): (String, String, String) = sqlx::query_as(
        "SELECT j.code, l.debit::text, a.code
         FROM write_offs w JOIN finance_entries e ON e.id = w.entry_id
         JOIN finance_journals j ON j.id = e.journal_id
         JOIN finance_lines l ON l.entry_id = e.id AND l.line_no = 1
         JOIN finance_accounts a ON a.id = l.account_id
         WHERE w.id = $1::uuid",
    )
    .bind(id(&posted))
    .fetch_one(&pool)
    .await
    .expect("entry");
    assert_eq!(
        (journal.as_str(), debit.as_str(), account.as_str()),
        ("ADJ", "1956.00", "6100")
    );
    assert_eq!(f.rules_runs(&customer).await, runs_before + 1);
    let (s, body) = f
        .step_wo(&f.director, &posted, "reject", Some("Too late"))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // What is due is checked again at approval: a payment lands between request and approval.
    let (s, w2) = f
        .post(
            &f.finance,
            WO,
            "wo-2",
            json!({"customer_id": customer, "reason": "The rest of the debt",
                   "lines": [{"line_id": second, "amount": "1756.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{w2}");
    let (s, paid) = f
        .post(
            &f.finance,
            "/api/v1/finance/payments",
            "pay-part",
            json!({"customer_id": customer, "method": "cash", "amount": "100",
                   "allocations": [{"line_id": second, "amount": "100"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{paid}");
    let (s, body) = f.step_wo(&f.director, &w2, "approve", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "WRITE_OFF_EXCEEDS_DUE");
    let (s, body) = f.step_wo(&f.director, &w2, "reject", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = f
        .step_wo(&f.director, &w2, "reject", Some("Paid in part since"))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    // Its journal entry is not reversed from the journal: that would leave the invoices
    // settled and the write-off without a reason (review finding 3).
    let (s, body) = f
        .post(
            &f.finance,
            &format!(
                "/api/v1/finance/entries/{}/reverse",
                posted["entry_id"].as_str().expect("entry")
            ),
            "journal-reverse",
            json!({"entry_date": f.today().await, "reason": "From the journal"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "USE_WRITE_OFF_REVERSE");

    // Reversal re-opens both invoices and runs the rules again.
    let (s, body) = f.step_wo(&f.finance, &posted, "reverse", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, reversed) = f
        .step_wo(
            &f.finance,
            &posted,
            "reverse",
            Some("The customer reopened and will pay"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{reversed}");
    assert_eq!(reversed["status"], "reversed");
    assert!(reversed["reversal_entry_id"].is_string());
    let mut open = f.open_lines(&customer).await;
    open.sort();
    let mut expected = vec![
        (first.clone(), "1856.00".to_owned()),
        (second.clone(), "1756.00".to_owned()),
    ];
    expected.sort();
    assert_eq!(open, expected);
    // Approval, the payment in between and the reversal each queued one.
    assert_eq!(f.rules_runs(&customer).await, runs_before + 3);

    // A closed month refuses the posting, and nothing is numbered.
    let (s, w3) = f
        .post(
            &f.finance,
            WO,
            "wo-3",
            json!({"customer_id": customer, "reason": "Again",
                   "lines": [{"line_id": first, "amount": "10.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{w3}");
    let director = f.director.user_id(&f.w.app).await;
    sqlx::query(
        "INSERT INTO finance_periods (organization_id, month, status, changed_by)
         VALUES ($1, date_trunc('month', $2::date)::date, 'closed', $3)",
    )
    .bind(f.w.org.id.as_uuid())
    .bind(f.today().await)
    .bind(director.as_uuid())
    .execute(&pool)
    .await
    .expect("close month");
    let (s, body) = f.step_wo(&f.director, &w3, "approve", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "PERIOD_CLOSED");
    let (_, w3) = Call::get(format!("{WO}/{}", id(&w3)))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(
        (&w3["status"], &w3["code"]),
        (&json!("requested"), &Value::Null)
    );

    // Every step is audited, in order.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_id = $1::uuid ORDER BY seq",
    )
    .bind(id(&posted))
    .fetch_all(&pool)
    .await
    .expect("audit");
    let mut wanted = vec!["finance.write_off_requested".to_owned()];
    wanted.extend((0..5).map(|_| "finance.write_off_evidence_added".to_owned()));
    wanted.extend([
        "finance.write_off_posted".to_owned(),
        "finance.write_off_reversed".to_owned(),
    ]);
    assert_eq!(actions, wanted);

    // The list finds it by customer and status.
    let (s, page) = Call::get(format!("{WO}?customer_id={customer}&status=reversed"))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(page["items"].as_array().map(Vec::len), Some(1));
}
