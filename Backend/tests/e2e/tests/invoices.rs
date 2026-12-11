//! Sales invoices over HTTP (plan `finance` phase 7.4; designs F1–F3; gate Q1; BD-58 part 3):
//! who may read, generate, issue and cancel; deliveries ready to invoice; the invoice list and
//! its filters; bulk issue where one refusal never stops the others; share links to the
//! invoices contact; and the PDF in both styles: a plain one keeps the seller's KRA PIN in
//! small print and has no Medina contact block.
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.

mod invoice_floor;

use invoice_floor::*;

const INVOICES: &str = "/api/v1/finance/invoices";
const SETTINGS: &str = "/api/v1/settings/finance-invoicing";

impl Floor {
    async fn api_get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    /// An accounts contact flagged to receive invoices.
    async fn contact(&self, customer: &str, email: &str, phone: &str) {
        sqlx::query(
            "INSERT INTO customer_contacts (id, organization_id, customer_id, position, name,
                 purpose, phone, phone_normalized, email, is_primary, receives_invoices)
             VALUES ($1, $2, $3, 1, 'Accounts desk', 'accounts', $4, $4, $5, true, true)",
        )
        .bind(Uuid::now_v7())
        .bind(self.w.org.id.as_uuid())
        .bind(customer.parse::<Uuid>().expect("uuid"))
        .bind(phone)
        .bind(email)
        .execute(&self.w.pool)
        .await
        .expect("contact");
    }

    async fn pdf_text(&self, id: &str) -> String {
        let (s, headers, bytes) = Call::get(format!("{INVOICES}/{id}/pdf"))
            .token(&self.finance.token)
            .send_raw(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(headers["content-type"], "application/pdf");
        assert!(bytes.starts_with(b"%PDF-"));
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn finance_generates_issues_in_bulk_and_shares_invoices_in_the_customers_style(pool: PgPool) {
    let f = Floor::new(pool).await;
    f.tax().await;
    // The invoicing settings go through the routes: finance proposes, the director approves.
    let (s, body) = f.api_get(&f.finance, SETTINGS).await;
    assert_eq!(
        (s, &body["effective"]),
        (StatusCode::OK, &Value::Null),
        "{body}"
    );
    let (s, p) = f
        .post(
            &f.finance,
            &format!("{SETTINGS}/proposals"),
            "inv-settings",
            json!({"comment": "Provisional defaults (BD-05)",
                   "value": {"default_tax_code": "S16", "rounding": "per_line",
                             "invoice_timing": "per_delivery", "etims_enabled": true,
                             "products": []}}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{p}");
    for (who, step) in [(&f.finance, "submit"), (&f.director, "approve")] {
        let (s, body) = f
            .post(
                who,
                &format!("{SETTINGS}/proposals/{}/{step}", id(&p)),
                &format!("inv-settings-{step}"),
                json!({}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
    let (s, body) = f.api_get(&f.seller, SETTINGS).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");

    f.receive("LOT-1", 10).await;
    let plain = f.customer("Example Pharmacy").await;
    let branded = f.customer("Branded Chemist").await;
    let held = f.customer("Balance Only Pharmacy").await;
    sqlx::query("UPDATE customers SET document_style = 'plain' WHERE id = $1")
        .bind(plain.parse::<Uuid>().expect("uuid"))
        .execute(&f.w.pool)
        .await
        .expect("plain");
    f.contact(&plain, "accounts@example.test", "+254700000001")
        .await;
    // Q4: an uploaded balance without opening invoices holds the customer's first invoice.
    let director = f.director.user_id(&f.w.app).await;
    sqlx::query(
        "INSERT INTO customer_balances (id, organization_id, customer_id, as_of, balance,
             not_due, days_1_30, days_31_60, days_61_90, days_90_plus, source, recorded_by)
         VALUES ($1, $2, $3, current_date - 3, 5000, 5000, 0, 0, 0, 0, 'manual', $4)",
    )
    .bind(Uuid::now_v7())
    .bind(f.w.org.id.as_uuid())
    .bind(held.parse::<Uuid>().expect("uuid"))
    .bind(director.as_uuid())
    .execute(&f.w.pool)
    .await
    .expect("balance");
    f.delivered("order-plain", &plain, 1).await;
    f.delivered("order-branded", &branded, 2).await;
    f.delivered("order-held", &held, 1).await;

    // Ready to invoice: three deliveries; a seller may not look.
    let (s, ready) = f
        .api_get(&f.finance, &format!("{INVOICES}/ready-to-invoice"))
        .await;
    assert_eq!(s, StatusCode::OK, "{ready}");
    assert_eq!(ready.as_array().expect("list").len(), 3);
    let (s, one) = f
        .api_get(
            &f.finance,
            &format!("{INVOICES}/ready-to-invoice?customer_id={branded}"),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{one}");
    assert_eq!(one[0]["quantity"], 2);
    assert_eq!(one[0]["unit_price"], "320.00");
    for path in [format!("{INVOICES}/ready-to-invoice"), INVOICES.to_owned()] {
        let (s, body) = f.api_get(&f.seller, &path).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{path}: {body}");
    }

    // Only finance generates, with an Idempotency-Key; again makes nothing new.
    let (s, body) = f
        .post(
            &f.seller,
            &format!("{INVOICES}/generate"),
            "gen-seller",
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = Call::post(format!("{INVOICES}/generate"))
        .token(&f.finance.token)
        .json(json!({}))
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "no key: {body}");
    let (s, made) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/generate"),
            "gen-1",
            json!({}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{made}");
    assert_eq!(made["invoice_ids"].as_array().expect("ids").len(), 3);
    let (_, again) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/generate"),
            "gen-2",
            json!({}),
        )
        .await;
    assert_eq!(again["invoice_ids"], json!([]));
    let (_, ready) = f
        .api_get(&f.finance, &format!("{INVOICES}/ready-to-invoice"))
        .await;
    assert_eq!(ready, json!([]));

    // The list: drafts, by customer, searched by name; paged.
    let (s, drafts) = f
        .api_get(&f.director, &format!("{INVOICES}?status=draft"))
        .await;
    assert_eq!(s, StatusCode::OK, "{drafts}");
    assert_eq!(drafts["items"].as_array().expect("items").len(), 3);
    let (_, page) = f.api_get(&f.finance, &format!("{INVOICES}?limit=2")).await;
    assert_eq!(page["items"].as_array().expect("items").len(), 2);
    let after = page["next_cursor"].as_str().expect("cursor");
    let (_, rest) = f
        .api_get(&f.finance, &format!("{INVOICES}?limit=2&after={after}"))
        .await;
    assert_eq!(rest["items"].as_array().expect("items").len(), 1);
    assert_eq!(rest["next_cursor"], Value::Null);
    let find = |name: &str| {
        drafts["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|i| i["customer_name"] == name)
            .cloned()
            .expect("invoice")
    };
    let (plain_inv, branded_inv, held_inv) = (
        find("Example Pharmacy"),
        find("Branded Chemist"),
        find("Balance Only Pharmacy"),
    );
    assert_eq!(plain_inv["document_style"], "plain");
    assert_eq!(branded_inv["gross"], "742.40");
    let (_, searched) = f
        .api_get(&f.finance, &format!("{INVOICES}?q=branded"))
        .await;
    assert_eq!(searched["items"][0]["id"], branded_inv["id"]);
    let (s, bad) = f
        .api_get(
            &f.finance,
            &format!("{INVOICES}?from=2026-12-31&to=2026-12-01"),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");

    // Bulk issue: the held customer is refused, the others are issued.
    let items: Vec<Value> = [&plain_inv, &branded_inv, &held_inv]
        .iter()
        .map(|i| json!({"id": i["id"], "expected_version": i["version"]}))
        .collect();
    let (s, body) = f
        .post(
            &f.director,
            &format!("{INVOICES}/issue"),
            "bulk-director",
            json!({"invoices": items}),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "the director approves, finance issues: {body}"
    );
    let (s, bulk) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/issue"),
            "bulk-1",
            json!({"invoices": items}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{bulk}");
    let results = bulk["results"].as_array().expect("results");
    assert_eq!(
        results
            .iter()
            .map(|r| r["issued"].clone())
            .collect::<Vec<_>>(),
        [json!(true), json!(true), json!(false)]
    );
    assert_eq!(results[2]["error"]["code"], "OPENING_INVOICES_REQUIRED");
    assert!(
        results[0]["code"]
            .as_str()
            .is_some_and(|c| c.starts_with("INV-")),
        "{bulk}"
    );
    // The same key answers the issued ones again; the refused one is tried again.
    let (s, retry) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/issue"),
            "bulk-1",
            json!({"invoices": items}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{retry}");
    assert_eq!(retry["results"][0]["code"], results[0]["code"]);
    assert_eq!(
        retry["results"][2]["error"]["code"],
        "OPENING_INVOICES_REQUIRED"
    );
    let (s, twice) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/issue"),
            "bulk-twice",
            json!({"invoices": [items[0].clone(), items[0].clone()]}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{twice}");

    // One invoice: posted entry, balance, seller, eTIMS, share links to the invoices contact.
    let (s, inv) = f
        .api_get(&f.finance, &format!("{INVOICES}/{}", id(&plain_inv)))
        .await;
    assert_eq!(s, StatusCode::OK, "{inv}");
    assert_eq!(inv["status"], "issued");
    assert!(
        inv["entry_code"]
            .as_str()
            .is_some_and(|c| c.starts_with("JE-"))
    );
    assert_eq!(inv["balance_due"], "371.20");
    assert_eq!(inv["seller_kra_pin"], "P051999888K");
    assert_eq!(inv["etims"]["enabled"], true);
    assert_eq!(inv["lines"][0]["tax_code"], "S16");
    assert_eq!(inv["share"]["email"], "accounts@example.test");
    let mail = inv["share"]["email_link"].as_str().expect("mailto");
    assert!(mail.starts_with("mailto:accounts@example.test?subject=Invoice%20INV-"));
    assert!(
        !mail.contains("MEDINA"),
        "a plain customer's message names no Medina"
    );
    let wa = inv["share"]["whatsapp_link"].as_str().expect("wa");
    assert!(wa.starts_with("https://wa.me/254700000001?text="), "{wa}");
    let (_, other) = f
        .api_get(&f.finance, &format!("{INVOICES}/{}", id(&branded_inv)))
        .await;
    assert_eq!(other["share"]["email_link"], Value::Null, "no contact");

    // Document details (7.8): governed; a bad logo is refused; anyone signed in reads them.
    const DOCS: &str = "/api/v1/settings/organization-documents";
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{DOCS}/proposals"),
            "docs-bad",
            json!({"comment": "Letterhead", "value": {"registered_address": "P.O. Box 1, Nairobi",
                   "phone": "+254 700 000 000", "email": "not-an-email", "website": "",
                   "logo": "data:image/svg+xml;base64,PHN2Zz4="}}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let text = body.to_string();
    assert!(
        text.contains("value.email") && text.contains("value.logo"),
        "{body}"
    );
    let (s, docs) = f
        .post(
            &f.finance,
            &format!("{DOCS}/proposals"),
            "docs",
            json!({"comment": "Letterhead", "value": {"registered_address": "P.O. Box 1, Nairobi",
                   "phone": "+254 700 000 000", "email": "info@synthinv.test", "website": "",
                   "logo": null}}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{docs}");
    for (who, step) in [(&f.finance, "submit"), (&f.director, "approve")] {
        let (s, body) = f
            .post(
                who,
                &format!("{DOCS}/proposals/{}/{step}", id(&docs)),
                &format!("docs-{step}"),
                json!({}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
    let (s, body) = f.api_get(&f.seller, DOCS).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{body}");
    let (s, body) = f
        .api_get(&f.seller, "/api/v1/organization/document-details")
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["registered_address"], "P.O. Box 1, Nairobi");

    // PDFs: plain keeps the seller in small print and has no contact block; branded has it.
    let text = f.pdf_text(&id(&plain_inv)).await;
    assert!(text.contains("Seller KRA PIN: P051999888K"));
    assert!(text.contains("Seller: Synthetic Remedies Limited"));
    assert!(text.contains("eTIMS invoice: pending"));
    assert!(!text.contains("Issued from"), "no contact block");
    assert!(!text.contains("MEDINA (test)"), "no organization name");
    assert!(!text.contains("Nairobi") && !text.contains("info@synthinv.test"));
    let text = f.pdf_text(&id(&branded_inv)).await;
    assert!(text.contains("Issued from MAIN"));
    assert!(text.contains("P.O. Box 1, Nairobi") && text.contains("info@synthinv.test"));
    assert!(text.contains("MEDINA (test)"));
    assert!(text.contains("Seller KRA PIN: P051999888K"));
    let (s, _) = Call::get(format!("{INVOICES}/{}/pdf", id(&plain_inv)))
        .token(&f.seller.token)
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Cancel: only a draft, with the version and a reason; its delivery is free again.
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/{}/cancel", id(&plain_inv)),
            "cancel-issued",
            json!({"expected_version": inv["version"], "reason": "Wrong customer"}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/{}/cancel", id(&held_inv)),
            "cancel-held",
            json!({"expected_version": held_inv["version"], "reason": " "}),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, cancelled) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/{}/cancel", id(&held_inv)),
            "cancel-held-2",
            json!({"expected_version": held_inv["version"], "reason": "Waiting for opening invoices"}),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled");
    let (_, ready) = f
        .api_get(&f.finance, &format!("{INVOICES}/ready-to-invoice"))
        .await;
    assert_eq!(ready.as_array().expect("list").len(), 1);

    // A single issue answers a version conflict.
    let (s, body) = f
        .post(
            &f.finance,
            &format!("{INVOICES}/{}/issue", id(&branded_inv)),
            "issue-again",
            json!({"expected_version": branded_inv["version"]}),
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");

    // Month end (7.6): the delivery whose draft was cancelled holds this month's close.
    let month = &f.today().await[..7];
    let (s, view) = f
        .api_get(&f.finance, &format!("/api/v1/finance/periods/{month}"))
        .await;
    assert_eq!(s, StatusCode::OK, "{view}");
    let check = view["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["key"] == "deliveries_invoiced")
        .cloned()
        .expect("check");
    assert_eq!(
        (&check["ok"], &check["blocking"], &check["detail"]),
        (
            &json!(false),
            &json!(true),
            &json!("1 delivery in the month not on an issued invoice")
        )
    );
    assert_eq!(view["figures"]["deliveries_not_invoiced"], 1, "{view}");

    // A 450 KB logo fits the body limit of a documents proposal (its base64 is ~600 KB), on
    // create and edit; the history leaves the logo off, the proposal keeps it.
    // A PNG header (IHDR, 100 × 100: logos are at most 2000 × 2000 pixels), padded to size.
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    png.extend_from_slice(&[0, 0, 0, 13]);
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&100u32.to_be_bytes());
    png.extend_from_slice(&100u32.to_be_bytes());
    png.resize(450 * 1024, 7);
    let logo = format!("data:image/png;base64,{}", base64(&png));
    let value = |website: &str| {
        json!({"registered_address": "P.O. Box 1, Nairobi", "phone": "+254 700 000 000",
               "email": "info@synthinv.test", "website": website, "logo": logo})
    };
    let (s, big) = f
        .post(
            &f.finance,
            &format!("{DOCS}/proposals"),
            "docs-logo",
            json!({"comment": "With the logo", "value": value("")}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{big}");
    let (s, edited) = Call::patch(format!("{DOCS}/proposals/{}", id(&big)))
        .token(&f.finance.token)
        .json(
            json!({"expected_version": version(&big), "comment": "With the logo",
                     "value": value("https://synthinv.test")}),
        )
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{edited}");
    let (_, history) = f.api_get(&f.finance, &format!("{DOCS}/history")).await;
    assert_eq!(history["items"][0]["id"], big["id"]);
    assert_eq!(history["items"][0]["value"]["logo"], Value::Null);
    let (_, one) = f
        .api_get(&f.finance, &format!("{DOCS}/proposals/{}", id(&big)))
        .await;
    assert_eq!(one["value"]["logo"].as_str(), Some(logo.as_str()));
}

/// Standard base64 with padding.
fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ABC[(n >> (18 - 6 * i)) as usize & 63]));
            } else {
                out.push('=');
            }
        }
    }
    out
}
