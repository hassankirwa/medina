//! Credit notes over HTTP (plan `finance` phase 7.5, rule 8, gate Q2): a supervisor raises
//! damage or short delivery but never a price correction; the director approves, never the
//! maker (the database holds the rule too); credit past what was invoiced is refused, counting
//! every live note; approval posts CN-YYYY-NNNNN and applies it to a part-paid invoice up to
//! what is still due, leaving the rest on account.
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.

mod invoice_floor;

use invoice_floor::*;

const NOTES: &str = "/api/v1/finance/credit-notes";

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
    async fn step_note(
        &self,
        user: &TestUser,
        note: &Value,
        step: &str,
        comment: Option<&str>,
    ) -> (StatusCode, Value) {
        self.post(
            user,
            &format!("{NOTES}/{}/{step}", id(note)),
            &format!("{}-{step}-{}", id(note), version(note)),
            json!({"expected_version": version(note), "comment": comment}),
        )
        .await
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn credit_notes_take_four_eyes_never_pass_the_invoice_and_apply_to_what_is_due(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 10).await;
    let customer = f.customer("Example Pharmacy").await;
    let main = [f.w.main.id];
    let supervisor =
        f.w.user("sup@example.test", &["sales_supervisor"], &main)
            .await;
    let elsewhere =
        f.w.user("sup.b@example.test", &["sales_supervisor"], &[f.w.br_b.id])
            .await;
    // Finance officer and director in one person: may raise and approve, never the same note.
    let boss =
        f.w.user("boss@example.test", &["finance_officer", "director"], &main)
            .await;

    // 5 boxes at 320.00: 1,600.00 + 256.00 VAT = 1,856.00.
    f.delivered("order-1", &customer, 5).await;
    let made = f.generate("g1").await.expect("generate");
    let invoice = f.issue("issue-1", made[0]).await.expect("issue");
    let invoice_id = invoice.id.as_uuid();
    assert_eq!(invoice.gross.to_string(), "1856.00");

    // Part-paid: 1,600.00 received against it, 256.00 still due.
    let (s, open) = Call::get(format!(
        "/api/v1/finance/customers/{customer}/open-invoices"
    ))
    .token(&f.finance.token)
    .send(&f.w.app)
    .await;
    assert_eq!(s, StatusCode::OK, "{open}");
    let line = open["invoices"][0]["line_id"]
        .as_str()
        .or_else(|| open[0]["line_id"].as_str())
        .expect("line")
        .to_owned();
    let (s, paid) = f
        .post(
            &f.finance,
            "/api/v1/finance/payments",
            "pay-1",
            json!({"customer_id": customer, "method": "cash", "amount": "1600",
                   "allocations": [{"line_id": line, "amount": "1600"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{paid}");

    // A supervisor finds the invoice among one of their sites' invoices, never another's.
    let main_site = f.w.main.id.as_uuid();
    for (who, query, status) in [
        (&supervisor, format!("?site_id={main_site}"), StatusCode::OK),
        (&supervisor, String::new(), StatusCode::UNPROCESSABLE_ENTITY),
        (
            &elsewhere,
            format!("?site_id={main_site}"),
            StatusCode::FORBIDDEN,
        ),
    ] {
        let (s, page) = Call::get(format!("/api/v1/finance/invoices{query}"))
            .token(&who.token)
            .send(&f.w.app)
            .await;
        assert_eq!(s, status, "{page}");
        if s == StatusCode::OK {
            assert_eq!(page["items"][0]["id"], json!(invoice_id));
        }
    }

    // A supervisor may not correct a price, nor raise at a site they are not granted, nor
    // raise anything on a draft.
    let (s, body) = f
        .post(
            &supervisor,
            NOTES,
            "sup-price",
            json!({"invoice_id": invoice_id, "reason": "price_correction",
                   "note": "Agreed a lower price",
                   "lines": [{"invoice_line_no": 1, "net": "10.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = f
        .post(
            &elsewhere,
            NOTES,
            "sup-b",
            json!({"invoice_id": invoice_id, "reason": "damage", "note": "Crushed box",
                   "lines": [{"invoice_line_no": 1, "quantity": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = f
        .post(
            &f.seller,
            NOTES,
            "seller",
            json!({"invoice_id": invoice_id, "reason": "damage", "note": "Crushed box",
                   "lines": [{"invoice_line_no": 1, "quantity": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");

    // The supervisor raises damage of one box: 320.00 + 51.20.
    let (s, damage) = f
        .post(
            &supervisor,
            NOTES,
            "sup-damage",
            json!({"invoice_id": invoice_id, "reason": "damage", "note": "Crushed box",
                   "lines": [{"invoice_line_no": 1, "quantity": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{damage}");
    assert_eq!(
        (&damage["status"], &damage["gross"], &damage["code"]),
        (&json!("draft"), &json!("371.20"), &Value::Null)
    );
    assert_eq!(damage["lines"][0]["tax_code"], "S16");
    // The same key answers the same note.
    let (_, again) = f
        .post(
            &supervisor,
            NOTES,
            "sup-damage",
            json!({"invoice_id": invoice_id, "reason": "damage", "note": "Crushed box",
                   "lines": [{"invoice_line_no": 1, "quantity": 1}]}),
        )
        .await;
    assert_eq!(again["id"], damage["id"]);

    // Over-credit: more than the line in one note, or past what is left over all live notes.
    let (s, body) = f
        .post(
            &f.finance,
            NOTES,
            "short-6",
            json!({"invoice_id": invoice_id, "reason": "short_delivery",
                   "note": "Never arrived", "lines": [{"invoice_line_no": 1, "quantity": 6}]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(fields(&body), ["lines[0].quantity"]);
    let (s, body) = f
        .post(
            &f.finance,
            NOTES,
            "short-5",
            json!({"invoice_id": invoice_id, "reason": "short_delivery",
                   "note": "Never arrived", "lines": [{"invoice_line_no": 1, "quantity": 5}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "CREDIT_EXCEEDS_INVOICE");
    let (s, body) = f
        .post(
            &f.finance,
            NOTES,
            "bad-lines",
            json!({"invoice_id": invoice_id, "reason": "damage", "note": " ",
                   "lines": [{"invoice_line_no": 9, "quantity": 1},
                             {"invoice_line_no": 1, "net": "5.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        fields(&body),
        ["note", "lines[0].invoice_line_no", "lines[1].quantity"]
    );

    // Submit (the maker only), then the director approves: posted and applied to what is due.
    let (s, body) = f.step_note(&f.finance, &damage, "submit", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "only the maker submits: {body}");
    let (s, submitted) = f.step_note(&supervisor, &damage, "submit", None).await;
    assert_eq!(s, StatusCode::OK, "{submitted}");
    // My Tasks (7.6): the director has it waiting; finance has none to decide.
    let (s, tasks) = Call::get("/api/v1/my-tasks?type=credit_note")
        .token(&f.director.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{tasks}");
    assert_eq!(tasks["total"], 1, "{tasks}");
    assert_eq!(tasks["items"][0]["document_id"], submitted["id"]);
    let (_, none) = Call::get("/api/v1/my-tasks?type=credit_note")
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(none["total"], 0, "{none}");
    let (s, body) = f.step_note(&f.finance, &submitted, "approve", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "finance does not approve: {body}");
    let (s, posted) = f
        .step_note(&f.director, &submitted, "approve", Some("Photos seen"))
        .await;
    assert_eq!(s, StatusCode::OK, "{posted}");
    assert_eq!(posted["status"], "posted");
    assert!(
        posted["code"]
            .as_str()
            .is_some_and(|c| c.starts_with("CN-") && c.len() == 13),
        "{posted}"
    );
    assert!(
        posted["entry_code"]
            .as_str()
            .is_some_and(|c| c.starts_with("JE-"))
    );
    assert_eq!(
        (&posted["applied"], &posted["on_account"]),
        (&json!("256.00"), &json!("115.20"))
    );
    let (_, inv) = Call::get(format!("/api/v1/finance/invoices/{invoice_id}"))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(inv["balance_due"], "0.00", "{inv}");
    // The ledger: Dr 4090 320.00, Dr VAT 51.20, Cr Receivables 371.20.
    let sides: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT a.code, l.debit::text, l.credit::text FROM finance_lines l
         JOIN finance_accounts a ON a.id = l.account_id
         JOIN credit_notes n ON n.entry_id = l.entry_id
         WHERE n.id = $1 ORDER BY l.line_no",
    )
    .bind(id(&posted).parse::<Uuid>().expect("uuid"))
    .fetch_all(&f.w.pool)
    .await
    .expect("lines");
    assert_eq!(
        sides,
        [
            ("4090".into(), "320.00".into(), "0".into()),
            ("2200".into(), "51.20".into(), "0".into()),
            ("1100".into(), "0".into(), "371.20".into()),
        ]
    );
    // The customer's ledger balance follows: 1,856.00 − 1,600.00 − 371.20.
    let (balance, _, _) = f.credit(&customer).await;
    assert_eq!(balance, json!("-115.20"));
    let (s, body) = f
        .step_note(&f.finance, &posted, "cancel", Some("Oops"))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "posted is fixed: {body}");

    // Four eyes: the boss raises a price correction and may not approve it.
    let (s, price) = f
        .post(
            &boss,
            NOTES,
            "boss-price",
            json!({"invoice_id": invoice_id, "reason": "price_correction",
                   "note": "Agreed 2.00 off", "lines": [{"invoice_line_no": 1, "net": "2.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{price}");
    assert_eq!(
        (&price["vat"], &price["gross"]),
        (&json!("0.32"), &json!("2.32"))
    );
    let (_, price) = f.step_note(&boss, &price, "submit", None).await;
    let (s, body) = f.step_note(&boss, &price, "approve", None).await;
    assert_eq!(
        (s, &body["code"]),
        (StatusCode::FORBIDDEN, &json!("SELF_APPROVAL"))
    );
    // The database refuses the same, whatever the application does.
    let refused = sqlx::query(
        "UPDATE credit_notes
         SET status = 'posted', decided_by = created_by, decided_at = now(),
             credit_date = current_date, year = extract(year FROM current_date)::smallint,
             number = 999, entry_id = (SELECT entry_id FROM credit_notes WHERE id = $2),
             applied = 0
         WHERE id = $1",
    )
    .bind(id(&price).parse::<Uuid>().expect("uuid"))
    .bind(id(&posted).parse::<Uuid>().expect("uuid"))
    .execute(&f.w.pool)
    .await
    .expect_err("four eyes");
    assert!(
        refused.to_string().contains("credit_notes_four_eyes"),
        "{refused}"
    );
    // Sent back needs a comment; the maker edits and submits again; the director approves.
    let (s, body) = f.step_note(&f.director, &price, "send_back", None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, back) = f
        .step_note(&f.director, &price, "send_back", Some("It was 3.00"))
        .await;
    assert_eq!((s, &back["status"]), (StatusCode::OK, &json!("sent_back")));
    let (s, edited) = Call::patch(format!("{NOTES}/{}", id(&back)))
        .token(&boss.token)
        .json(
            json!({"expected_version": version(&back), "reason": "price_correction",
                     "note": "Agreed 3.00 off", "lines": [{"invoice_line_no": 1, "net": "3.00"}]}),
        )
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{edited}");
    assert_eq!(edited["gross"], "3.48");
    let (_, resubmitted) = f.step_note(&boss, &edited, "submit", None).await;
    let (s, posted2) = f
        .step_note(&f.director, &resubmitted, "approve", None)
        .await;
    assert_eq!(s, StatusCode::OK, "{posted2}");
    // Nothing is due any more: all of it is on account.
    assert_eq!(
        (&posted2["applied"], &posted2["on_account"]),
        (&json!("0.00"), &json!("3.48"))
    );

    // Quantity and amount both count: 4 boxes are left, but 1,280.00 would pass the 1,600.00
    // invoiced with the 323.00 already credited, so 3 is the most. A cancelled draft frees
    // what it held.
    let (s, short) = f
        .post(
            &f.finance,
            NOTES,
            "short-3",
            json!({"invoice_id": invoice_id, "reason": "short_delivery",
                   "note": "Never arrived", "lines": [{"invoice_line_no": 1, "quantity": 3}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{short}");
    let (s, cancelled) = f
        .step_note(&f.finance, &short, "cancel", Some("Found in the van"))
        .await;
    assert_eq!(
        (s, &cancelled["status"]),
        (StatusCode::OK, &json!("cancelled"))
    );
    let (s, body) = f
        .post(
            &f.finance,
            NOTES,
            "short-3-again",
            json!({"invoice_id": invoice_id, "reason": "short_delivery",
                   "note": "Never arrived", "lines": [{"invoice_line_no": 1, "quantity": 3}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");

    // Reading: finance and the director see every note; a supervisor their sites' only.
    let (_, all) = Call::get(NOTES)
        .token(&f.director.token)
        .send(&f.w.app)
        .await;
    assert_eq!(all["items"].as_array().expect("items").len(), 4);
    let (_, mine) = Call::get(format!("{NOTES}?status=posted"))
        .token(&supervisor.token)
        .send(&f.w.app)
        .await;
    assert_eq!(mine["items"].as_array().expect("items").len(), 2);
    let (_, none) = Call::get(NOTES)
        .token(&elsewhere.token)
        .send(&f.w.app)
        .await;
    assert_eq!(none["items"], json!([]));
    let (s, _) = Call::get(format!("{NOTES}/{}", id(&posted)))
        .token(&elsewhere.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = Call::get(NOTES).token(&f.seller.token).send(&f.w.app).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // The supervisor reads the invoice of their site to raise against it.
    let (s, body) = Call::get(format!("/api/v1/finance/invoices/{invoice_id}"))
        .token(&supervisor.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");

    // Month end (7.6): the draft left unposted holds this month's close.
    let month = &f.today().await[..7];
    let (s, view) = Call::get(format!("/api/v1/finance/periods/{month}"))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{view}");
    let checks = view["checks"].as_array().expect("checks");
    let check = |key: &str| {
        checks
            .iter()
            .find(|c| c["key"] == key)
            .cloned()
            .expect("check")
    };
    assert_eq!(check("deliveries_invoiced")["ok"], true);
    assert_eq!(
        (
            &check("credit_notes_posted")["ok"],
            &check("credit_notes_posted")["blocking"]
        ),
        (&json!(false), &json!(true))
    );
}

/// Review fixes (plan `finance` phase 7 decision log): a credit note never credits more VAT
/// than was invoiced per line (a full credit takes the line's VAT as invoiced; partial credits
/// are capped by what is left); an invoice with a live credit note is not reversed; reversing
/// the note's own entry marks it reversed, frees what it held, and lets the invoice be reversed;
/// submit and approve re-check the invoice under its lock.
#[sqlx::test(migrations = "../../migrations")]
async fn credit_notes_never_pass_the_invoiced_vat_and_hold_the_invoice_until_reversed(
    pool: PgPool,
) {
    let f = Floor::new(pool).await;
    f.tax().await;
    let mut input = Floor::defaults();
    input.rounding = "per_invoice".into();
    f.invoicing("inv", input).await.expect("settings");
    f.receive("LOT-1", 10).await;
    let customer = f.customer("Example Pharmacy").await;
    let note_id = |n: &Value| id(n).parse::<Uuid>().expect("uuid");
    let raise = |k: &'static str, invoice: Uuid, lines: Value| {
        let f = &f;
        async move {
            f.post(
                &f.finance,
                NOTES,
                k,
                json!({"invoice_id": invoice, "reason": "damage", "note": "Crushed box",
                       "lines": lines}),
            )
            .await
        }
    };
    let approve = |n: Value| {
        let f = &f;
        async move {
            let (s, submitted) = f.step_note(&f.finance, &n, "submit", None).await;
            assert_eq!(s, StatusCode::OK, "{submitted}");
            let (s, posted) = f.step_note(&f.director, &submitted, "approve", None).await;
            assert_eq!(s, StatusCode::OK, "{posted}");
            posted
        }
    };

    // Two lines of one (a box, a strip) at 10.03, VAT rounded once per invoice: 20.06 net, VAT 3.21 with the
    // extra cent on line 1 (1.61 + 1.60). Crediting both in full leaves nothing due.
    f.delivered_at("order-two", &customer, &[("box", 1), ("strip", 1)], "10.03")
        .await;
    let made = f.generate("g1").await.expect("generate");
    let two = f.issue("issue-two", made[0]).await.expect("issue");
    let vats: Vec<String> = two.lines.iter().map(|l| l.vat.to_string()).collect();
    assert_eq!(vats, ["1.61", "1.60"]);
    let two_id = two.id.as_uuid();
    let (s, full) = raise(
        "full",
        two_id,
        json!([{"invoice_line_no": 1, "quantity": 1}, {"invoice_line_no": 2, "quantity": 1}]),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{full}");
    assert_eq!(
        (&full["vat"], &full["gross"]),
        (&json!("3.21"), &json!("23.27"))
    );
    let full = approve(full).await;
    assert_eq!(full["applied"], "23.27");
    let (_, inv) = Call::get(format!("/api/v1/finance/invoices/{two_id}"))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(inv["balance_due"], "0.00", "{inv}");

    // Three boxes at 10.05: 30.15 net, VAT 4.82. Three one-box notes take 1.61, 1.61 and the
    // 1.60 left, never 4.83.
    f.delivered_at("order-three", &customer, &[("box", 3)], "10.05")
        .await;
    let made = f.generate("g2").await.expect("generate");
    let three = f.issue("issue-three", made[0]).await.expect("issue");
    assert_eq!(
        (three.net.to_string(), three.vat.to_string()),
        ("30.15".into(), "4.82".into())
    );
    let three_id = three.id.as_uuid();
    let mut notes = Vec::new();
    for k in ["one-a", "one-b", "one-c"] {
        let (s, n) = raise(k, three_id, json!([{"invoice_line_no": 1, "quantity": 1}])).await;
        assert_eq!(s, StatusCode::CREATED, "{n}");
        notes.push(n);
    }
    let vats: Vec<&Value> = notes.iter().map(|n| &n["vat"]).collect();
    assert_eq!(vats, [&json!("1.61"), &json!("1.61"), &json!("1.60")]);
    // A live note holds the invoice: reversing it is refused until the note is gone.
    let entry = three.entry_id.expect("entry").as_uuid();
    let reverse = |k: &'static str, entry: Uuid| {
        let f = &f;
        async move {
            f.post(
                &f.finance,
                &format!("/api/v1/finance/entries/{entry}/reverse"),
                k,
                json!({"entry_date": f.today().await, "reason": "Invoiced in error"}),
            )
            .await
        }
    };
    let (s, body) = reverse("rev-held", entry).await;
    assert_eq!(
        (s, &body["code"]),
        (StatusCode::CONFLICT, &json!("INVOICE_HAS_CREDIT_NOTES"))
    );
    for n in &notes[1..] {
        let (s, body) = f
            .step_note(&f.finance, n, "cancel", Some("Raised twice"))
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
    let posted = approve(notes[0].clone()).await;
    let (s, body) = reverse("rev-posted", entry).await;
    assert_eq!(
        (s, &body["code"]),
        (StatusCode::CONFLICT, &json!("INVOICE_HAS_CREDIT_NOTES")),
        "a posted note holds it too"
    );
    // Undo the note: unmatch it from the invoice, reverse its entry. It is reversed and frees
    // its box: all three may be credited again.
    let matched: Uuid = sqlx::query_scalar(
        "SELECT m.id FROM finance_matches m JOIN finance_lines l ON l.id = m.credit_line_id
         JOIN credit_notes n ON n.entry_id = l.entry_id
         WHERE n.id = $1 AND m.undone_at IS NULL",
    )
    .bind(note_id(&posted))
    .fetch_one(&f.w.pool)
    .await
    .expect("match");
    medina_application::finance::unmatch(
        &f.w.directory,
        &f.fin,
        None,
        key("unmatch"),
        medina_domain::shared::ids::FinanceMatchId::from_uuid(matched),
        "Credit raised in error",
    )
    .await
    .expect("unmatch");
    let note_entry: Uuid = sqlx::query_scalar("SELECT entry_id FROM credit_notes WHERE id = $1")
        .bind(note_id(&posted))
        .fetch_one(&f.w.pool)
        .await
        .expect("entry");
    let (s, body) = reverse("rev-note", note_entry).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    let (_, now) = Call::get(format!("{NOTES}/{}", id(&posted)))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(now["status"], "reversed", "{now}");
    let (s, again) = raise(
        "all-three",
        three_id,
        json!([{"invoice_line_no": 1, "quantity": 3}]),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{again}");
    assert_eq!(again["vat"], "4.82");

    // A race lost before the fix: the invoice reversed while a note waited. Submit re-checks
    // the invoice under its lock and refuses.
    f.unguarded(
        "UPDATE sales_invoices SET status = 'reversed', reversed_at = now() WHERE id = $1",
        three_id,
    )
    .await;
    let (s, body) = f.step_note(&f.finance, &again, "submit", None).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    f.unguarded(
        "UPDATE sales_invoices SET status = 'issued', reversed_at = NULL WHERE id = $1",
        three_id,
    )
    .await;
    let (s, body) = f
        .step_note(&f.finance, &again, "cancel", Some("Not needed"))
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    // Nothing live is left: the invoice reverses.
    let (s, body) = reverse("rev-free", entry).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    assert_eq!(f.invoice(three.id).await.status, InvoiceStatus::Reversed);
    // A retry of an earlier raise answers its note, even now the invoice is reversed.
    let (s, replay) = raise(
        "all-three",
        three_id,
        json!([{"invoice_line_no": 1, "quantity": 3}]),
    )
    .await;
    assert!(s.is_success(), "{replay}");
    assert_eq!(replay["id"], again["id"]);
    // A new raise is refused.
    let (s, body) = raise(
        "late",
        three_id,
        json!([{"invoice_line_no": 1, "quantity": 1}]),
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
}
