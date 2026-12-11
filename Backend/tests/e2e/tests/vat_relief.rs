//! VAT bad-debt relief over HTTP (finance gaps G4): with `write_off_vat = claim_relief`,
//! finance asks for relief of the VAT in a posted write-off on the age or insolvency ground;
//! the director approves (never the requester), posting VR-YYYY-NNNNN Dr 2215 / Cr 6100 in
//! ADJ; KRA's refusal reverses it and a new claim may follow; a refund posts Dr bank / Cr 2215.
//! A write-off with a live claim is never reversed.
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.

mod invoice_floor;

use invoice_floor::*;
use medina_domain::finance::credit_control::{CreditControl, CreditControlInput, WriteOffVat};

const WO: &str = "/api/v1/finance/write-offs";
const VR: &str = "/api/v1/finance/vat-relief";

impl Floor {
    async fn relief(
        &self,
        user: &TestUser,
        w: &Value,
        key: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        self.post(user, &format!("{WO}/{}/vat-relief", id(w)), key, body)
            .await
    }

    async fn step_vr(
        &self,
        user: &TestUser,
        r: &Value,
        step: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let mut body = body;
        body["expected_version"] = json!(version(r));
        self.post(
            user,
            &format!("{VR}/{}/{step}", id(r)),
            &format!("{}-{step}-{}", id(r), version(r)),
            body,
        )
        .await
    }

    /// The entry's lines as (account, debit, credit), in order.
    async fn entry_lines(&self, entry: &Value) -> Vec<(String, String, String)> {
        sqlx::query_as(
            "SELECT a.code, l.debit::text, l.credit::text FROM finance_lines l
             JOIN finance_accounts a ON a.id = l.account_id
             WHERE l.entry_id = $1::uuid ORDER BY l.line_no",
        )
        .bind(entry.as_str().expect("entry id"))
        .fetch_all(&self.w.pool)
        .await
        .expect("lines")
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn vat_relief_is_claimed_by_four_eyes_refused_or_refunded_and_blocks_reversal(pool: PgPool) {
    let f = Floor::new(pool.clone()).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.credit_control("cc", &CreditControl::sample()).await;
    f.receive("LOT-1", 20).await;
    let customer = f.customer("Example Pharmacy").await;

    // Two invoices of 5 boxes: 1,856.00 each, 256.00 of it VAT.
    f.delivered("order-1", &customer, 5).await;
    f.delivered("order-2", &customer, 5).await;
    for (i, inv) in f.generate("g1").await.expect("generate").iter().enumerate() {
        f.issue(&format!("issue-{i}"), *inv).await.expect("issue");
    }
    let open = f.open_lines(&customer).await;
    let (first, second) = (open[0].0.clone(), open[1].0.clone());
    let (s, w) = f
        .post(
            &f.finance,
            WO,
            "wo-1",
            json!({"customer_id": customer, "reason": "Pharmacy in liquidation",
                   "lines": [{"line_id": first, "amount": "1856.00"},
                             {"line_id": second, "amount": "928.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{w}");
    let insolvent =
        json!({"ground": "insolvency", "note": "Gazette notice 4521: winding-up order"});

    // Only a posted write-off has VAT to relieve.
    let (s, body) = f.relief(&f.finance, &w, "early", insolvent.clone()).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, w) = f
        .post(
            &f.director,
            &format!("{WO}/{}/approve", id(&w)),
            "wo-1-approve",
            json!({"expected_version": version(&w)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{w}");

    // The sample setting writes off the gross only.
    let (s, body) = f.relief(&f.finance, &w, "off", insolvent.clone()).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "VAT_RELIEF_OFF");
    f.credit_control(
        "cc-relief",
        &CreditControlInput {
            write_off_vat: WriteOffVat::ClaimRelief,
            ..CreditControl::sample()
        },
    )
    .await;

    // Age: today's invoices are not three years old. Insolvency: a note and evidence.
    let (s, body) = f
        .relief(&f.finance, &w, "age", json!({"ground": "age"}))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "RELIEF_NOT_DUE");
    let (s, body) = f
        .relief(&f.finance, &w, "no-note", json!({"ground": "insolvency"}))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = f
        .relief(&f.finance, &w, "no-evidence", insolvent.clone())
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "RELIEF_EVIDENCE_REQUIRED");
    let (s, body) = f.relief(&f.seller, &w, "seller", insolvent.clone()).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = Call::post(format!("{WO}/{}/evidence?file_name=gazette.pdf", id(&w)))
        .token(&f.finance.token)
        .bytes("application/octet-stream", b"%PDF-1.7 synthetic gazette")
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");

    // 256.00 of the first invoice and half of the second's: 384.00.
    let (s, r) = f.relief(&f.finance, &w, "vr-1", insolvent.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{r}");
    assert_eq!(
        (&r["status"], &r["amount"], &r["ground"]),
        (&json!("requested"), &json!("384.00"), &json!("insolvency"))
    );
    let vats: Vec<&str> = r["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .map(|l| l["vat"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(vats, ["256.00", "128.00"]);
    let (_, again) = f.relief(&f.finance, &w, "vr-1", insolvent.clone()).await;
    assert_eq!(again["id"], r["id"], "the same key answers the same claim");
    let (s, body) = f.relief(&f.finance, &w, "vr-2", insolvent.clone()).await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "VAT_RELIEF_LIVE");

    // A live claim keeps the write-off from being reversed.
    let (_, w) = Call::get(format!("{WO}/{}", id(&w)))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(w["relief"][0]["id"], r["id"]);
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{WO}/{}/reverse", id(&w)),
            "wo-reverse-1",
            json!({"expected_version": version(&w), "comment": "Paid after all"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "VAT_RELIEF_LIVE");

    // Four eyes: finance can't approve; the director approves.
    let (s, body) = f.step_vr(&f.finance, &r, "approve", json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, claimed) = f
        .step_vr(
            &f.director,
            &r,
            "approve",
            json!({"comment": "Evidence seen"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{claimed}");
    let year = &f.today().await[..4];
    assert_eq!(claimed["status"], "claimed");
    assert_eq!(claimed["code"], format!("VR-{year}-00001"));
    assert_eq!(
        f.entry_lines(&claimed["entry_id"]).await,
        [
            ("2215".into(), "384.00".into(), "0".into()),
            ("6100".into(), "0".into(), "384.00".into())
        ]
    );
    let journal: String = sqlx::query_scalar(
        "SELECT j.code FROM finance_entries e JOIN finance_journals j ON j.id = e.journal_id
         WHERE e.id = $1::uuid",
    )
    .bind(claimed["entry_id"].as_str().expect("entry"))
    .fetch_one(&pool)
    .await
    .expect("journal");
    assert_eq!(journal, "ADJ");

    // Not from the journal: KRA's answer is recorded on the claim.
    let (s, body) = f
        .post(
            &f.finance,
            &format!(
                "/api/v1/finance/entries/{}/reverse",
                claimed["entry_id"].as_str().expect("entry")
            ),
            "journal-reverse",
            json!({"entry_date": f.today().await, "reason": "From the journal"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "USE_VAT_RELIEF_REFUSED");

    // KRA refused: a reason, then the relief is reversed and a new claim may follow.
    let (s, body) = f.step_vr(&f.finance, &claimed, "refused", json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, refused) = f
        .step_vr(
            &f.finance,
            &claimed,
            "refused",
            json!({"comment": "KRA asked for the liquidator's certificate"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{refused}");
    assert_eq!(refused["status"], "refused");
    assert_eq!(
        f.entry_lines(&refused["outcome_entry_id"]).await,
        [
            ("2215".into(), "0".into(), "384.00".into()),
            ("6100".into(), "384.00".into(), "0".into())
        ]
    );

    // A second claim: the director rejects it never without a reason; then a third is refunded.
    let (s, r2) = f.relief(&f.finance, &w, "vr-2b", insolvent.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{r2}");
    let (s, body) = f.step_vr(&f.director, &r2, "reject", json!({})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, rejected) = f
        .step_vr(
            &f.director,
            &r2,
            "reject",
            json!({"comment": "Wait for the certificate"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{rejected}");
    assert_eq!(rejected["status"], "rejected");
    let (s, r3) = f.relief(&f.finance, &w, "vr-3", insolvent.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{r3}");
    let (s, claimed) = f.step_vr(&f.director, &r3, "approve", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{claimed}");
    assert_eq!(claimed["code"], format!("VR-{year}-00002"));
    let (s, refunded) = f
        .step_vr(
            &f.finance,
            &claimed,
            "refunded",
            json!({"comment": "KRA refund received"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{refunded}");
    assert_eq!(refunded["status"], "refunded");
    assert_eq!(
        f.entry_lines(&refunded["outcome_entry_id"]).await,
        [
            ("1020".into(), "384.00".into(), "0".into()),
            ("2215".into(), "0".into(), "384.00".into())
        ]
    );
    let (s, body) = f
        .step_vr(&f.finance, &refunded, "refused", json!({"comment": "late"}))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // A refunded claim stays live: the write-off is never reversed now.
    let (_, w) = Call::get(format!("{WO}/{}", id(&w)))
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    assert_eq!(w["relief"].as_array().map(Vec::len), Some(3));
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{WO}/{}/reverse", id(&w)),
            "wo-reverse-2",
            json!({"expected_version": version(&w), "comment": "Paid after all"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "VAT_RELIEF_LIVE");

    // The database holds four eyes too.
    let own = sqlx::query(
        "UPDATE vat_relief_claims SET status = 'rejected', decided_by = requested_by,
             decided_at = now(), decision_comment = 'mine'
         WHERE id = $1::uuid",
    )
    .bind(id(&r3))
    .execute(&pool)
    .await;
    assert!(own.is_err(), "a refunded claim never changes");

    // Every step is audited, in order.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_events WHERE object_type = 'vat_relief_claim' ORDER BY seq",
    )
    .fetch_all(&pool)
    .await
    .expect("audit");
    assert_eq!(
        actions,
        [
            "finance.vat_relief_requested",
            "finance.vat_relief_claimed",
            "finance.vat_relief_refused",
            "finance.vat_relief_requested",
            "finance.vat_relief_rejected",
            "finance.vat_relief_requested",
            "finance.vat_relief_claimed",
            "finance.vat_relief_refunded",
        ]
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn old_invoices_qualify_on_age_and_the_requester_never_approves(pool: PgPool) {
    let f = Floor::new(pool.clone()).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.credit_control(
        "cc",
        &CreditControlInput {
            write_off_vat: WriteOffVat::ClaimRelief,
            ..CreditControl::sample()
        },
    )
    .await;
    f.receive("LOT-1", 20).await;
    let customer = f.customer("Example Pharmacy").await;
    f.delivered("order-1", &customer, 5).await;
    let invoices = f.generate("g1").await.expect("generate");
    f.issue("issue-0", invoices[0]).await.expect("issue");
    // The invoice dates from four years ago (a fixture past the issued invoice's guard).
    f.unguarded(
        "UPDATE sales_invoices SET invoice_date = (invoice_date - interval '4 years')::date, year = year - 4
         WHERE id = $1",
        invoices[0].as_uuid(),
    )
    .await;
    let open = f.open_lines(&customer).await;
    let boss =
        f.w.user(
            "boss@example.test",
            &["finance_officer", "director"],
            &[f.w.main.id],
        )
        .await;
    let (s, w) = f
        .post(
            &f.finance,
            WO,
            "wo-1",
            json!({"customer_id": customer, "reason": "Four years unpaid",
                   "lines": [{"line_id": open[0].0, "amount": "1856.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{w}");
    let (s, w) = f
        .post(
            &f.director,
            &format!("{WO}/{}/approve", id(&w)),
            "wo-1-approve",
            json!({"expected_version": version(&w)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{w}");

    let (s, r) = f
        .relief(&boss, &w, "vr-age", json!({"ground": "age"}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{r}");
    assert_eq!(r["amount"], "256.00");
    let (s, body) = f.step_vr(&boss, &r, "approve", json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "SELF_APPROVAL");

    // It waits on the director's list, never the requester's.
    let (_, tasks) = Call::get("/api/v1/my-tasks")
        .token(&f.director.token)
        .send(&f.w.app)
        .await;
    assert!(
        tasks.to_string().contains(&id(&w)),
        "the director sees the claim: {tasks}"
    );

    // Withdrawn by the requester; nothing posted.
    let (s, gone) = f
        .step_vr(&boss, &r, "withdraw", json!({"comment": "Asked too early"}))
        .await;
    assert_eq!(s, StatusCode::OK, "{gone}");
    assert_eq!(
        (&gone["status"], &gone["entry_id"]),
        (&json!("withdrawn"), &Value::Null)
    );
}

/// Review fixes: the VAT relieved is the VAT the invoice still carries after its posted credit
/// notes, over what it still grosses after them, in both directions (a note on the taxed part
/// leaves less VAT; a note on the untaxed part leaves the VAT whole). And on age, only the lines
/// that carry VAT need to be old.
#[sqlx::test(migrations = "../../migrations")]
async fn relief_is_net_of_credit_notes_and_age_reads_only_taxed_lines(pool: PgPool) {
    let f = Floor::new(pool.clone()).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.credit_control(
        "cc",
        &CreditControlInput {
            write_off_vat: WriteOffVat::ClaimRelief,
            ..CreditControl::sample()
        },
    )
    .await;
    f.receive("LOT-1", 20).await;
    let customer = f.customer("Example Pharmacy").await;

    // 5 boxes: 1,600.00 + 256.00 VAT = 1,856.00; a damaged box credited: 320.00 + 51.20.
    f.delivered("order-1", &customer, 5).await;
    let made = f.generate("g1").await.expect("generate");
    let invoice = f.issue("issue-1", made[0]).await.expect("issue");
    let invoice_id = invoice.id.as_uuid();
    let (s, note) = f
        .post(
            &f.finance,
            "/api/v1/finance/credit-notes",
            "cn-1",
            json!({"invoice_id": invoice_id, "reason": "damage", "note": "Crushed box",
                   "lines": [{"invoice_line_no": 1, "quantity": 1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{note}");
    let (s, note) = f
        .post(
            &f.finance,
            &format!("/api/v1/finance/credit-notes/{}/submit", id(&note)),
            "cn-1-submit",
            json!({"expected_version": version(&note)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{note}");
    let (s, note) = f
        .post(
            &f.director,
            &format!("/api/v1/finance/credit-notes/{}/approve", id(&note)),
            "cn-1-approve",
            json!({"expected_version": version(&note), "comment": "Seen"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{note}");
    assert_eq!(
        (&note["vat"], &note["gross"]),
        (&json!("51.20"), &json!("371.20"))
    );
    // A fixture: the invoice also carried 5,000.00 of untaxed goods (the floor sells one
    // standard-rated product), so the credit note's share of VAT is no longer the invoice's.
    f.unguarded(
        "UPDATE sales_invoices SET gross = gross + 5000, net = net + 5000 WHERE id = $1",
        invoice_id,
    )
    .await;

    let open = f.open_lines(&customer).await;
    let (s, w) = f
        .post(
            &f.finance,
            WO,
            "wo-1",
            json!({"customer_id": customer, "reason": "Pharmacy in liquidation",
                   "lines": [{"line_id": open[0].0, "amount": "1484.80"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{w}");
    let (s, w) = f
        .post(
            &f.director,
            &format!("{WO}/{}/approve", id(&w)),
            "wo-1-approve",
            json!({"expected_version": version(&w)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{w}");
    let (s, body) = Call::post(format!("{WO}/{}/evidence?file_name=gazette.pdf", id(&w)))
        .token(&f.finance.token)
        .bytes("application/octet-stream", b"%PDF-1.7 synthetic gazette")
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    let insolvent = json!({"ground": "insolvency", "note": "Gazette notice 4521"});

    // The note took back taxed goods: 204.80 of VAT left in 6,484.80; 1,484.80 written off
    // carries 204.80 × 1,484.80 / 6,484.80 = 46.89 (on the original totals it would be 55.44).
    let (s, r) = f.relief(&f.finance, &w, "vr-1", insolvent.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{r}");
    assert_eq!(r["amount"], "46.89", "{r}");
    let (s, gone) = f
        .step_vr(&f.finance, &r, "withdraw", json!({"comment": "Redo"}))
        .await;
    assert_eq!(s, StatusCode::OK, "{gone}");

    // The other direction: the note took back untaxed goods only (a fixture: its VAT is 0), so
    // the invoice keeps its 256.00: 256.00 × 1,484.80 / 6,484.80 = 58.62.
    f.unguarded(
        "UPDATE credit_notes SET vat = 0, net = gross WHERE invoice_id = $1",
        invoice_id,
    )
    .await;
    let (s, r) = f.relief(&f.finance, &w, "vr-2", insolvent.clone()).await;
    assert_eq!(s, StatusCode::CREATED, "{r}");
    assert_eq!(r["amount"], "58.62", "{r}");
    let (s, _) = f
        .step_vr(&f.finance, &r, "withdraw", json!({"comment": "Redo"}))
        .await;
    assert_eq!(s, StatusCode::OK);

    // Age: the invoice is four years old; a second, recent invoice written off with it carries
    // no VAT (a fixture), so it does not hold the relief back.
    f.unguarded(
        "UPDATE sales_invoices SET invoice_date = (invoice_date - interval '4 years')::date, year = year - 4
         WHERE id = $1",
        invoice_id,
    )
    .await;
    f.delivered("order-2", &customer, 1).await;
    let made = f.generate("g2").await.expect("generate");
    let recent = f.issue("issue-2", made[0]).await.expect("issue");
    f.unguarded(
        "UPDATE sales_invoices SET vat = 0, gross = net WHERE id = $1",
        recent.id.as_uuid(),
    )
    .await;
    // The first invoice is written off whole: the recent one is all that is open.
    let open = f.open_lines(&customer).await;
    assert_eq!(open.len(), 1, "{open:?}");
    let recent_line = open[0].0.clone();
    let (s, w2) = f
        .post(
            &f.finance,
            WO,
            "wo-2",
            json!({"customer_id": customer, "reason": "Recent, no VAT",
                   "lines": [{"line_id": recent_line, "amount": "100.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{w2}");
    let (s, w2) = f
        .post(
            &f.director,
            &format!("{WO}/{}/approve", id(&w2)),
            "wo-2-approve",
            json!({"expected_version": version(&w2)}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{w2}");
    // Alone, the recent untaxed invoice has nothing to relieve.
    let (s, body) = f
        .relief(&f.finance, &w2, "vr-none", json!({"ground": "age"}))
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], "NO_VAT_TO_RELIEVE");
    // The old taxed one qualifies on age.
    let (s, r) = f
        .relief(&f.finance, &w, "vr-age", json!({"ground": "age"}))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{r}");
}
