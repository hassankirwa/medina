//! Finance's governed settings over HTTP (plan `finance` phase 3; ADR 0007): finance proposes
//! the account mapping (A3) and tax codes (A4), the director approves, the auditor reads, and a
//! document uses the tax rate in force on its own date. Every rate here is a sample: Medina's
//! rates wait for the accountant (BD-05).

use axum::http::StatusCode;
use medina_application::finance_settings;
use medina_domain::shared::amount::Decimal;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Date, Month};

struct Desk {
    w: World,
    finance: TestUser,
    director: TestUser,
    auditor: TestUser,
    agent: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        Self {
            finance: w
                .user("finance@example.test", &["finance_officer"], &[w.br_a.id])
                .await,
            director: w.user("director@example.test", &["director"], &[]).await,
            auditor: w.user("auditor@example.test", &["auditor"], &[]).await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            w,
        }
    }

    async fn call(
        &self,
        user: &TestUser,
        method: &str,
        path: &str,
        key: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut c = match method {
            "POST" => Call::post(path),
            "PATCH" => Call::patch(path),
            _ => Call::get(path),
        }
        .token(&user.token);
        if let Some(k) = key {
            c = c.idempotency(k);
        }
        if let Some(b) = body {
            c = c.json(b);
        }
        c.send(&self.w.app).await
    }

    /// Proposes, submits and approves (by the director) a value under `base`.
    async fn approved(&self, base: &str, value: Value, tag: &str) -> Value {
        let (s, draft) = self
            .call(
                &self.finance,
                "POST",
                &format!("{base}/proposals"),
                Some(&format!("{tag}-p")),
                Some(
                    json!({"value": value, "comment": "Sample, to be confirmed by the accountant"}),
                ),
            )
            .await;
        assert_eq!(s, StatusCode::CREATED, "{draft}");
        let id = draft["id"].as_str().expect("id").to_owned();
        let (s, sent) = self
            .call(
                &self.finance,
                "POST",
                &format!("{base}/proposals/{id}/submit"),
                Some(&format!("{tag}-s")),
                Some(json!({})),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{sent}");
        let (s, done) = self
            .call(
                &self.director,
                "POST",
                &format!("{base}/proposals/{id}/approve"),
                Some(&format!("{tag}-a")),
                Some(json!({})),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{done}");
        done
    }
}

fn tax_value() -> Value {
    json!({
        "codes": [
            {"code": "S16", "name": "VAT standard", "kind": "vat_standard",
             "rates": [{"rate": "14", "valid_from": "2020-04-01"}, {"rate": "16", "valid_from": "2021-01-01"}],
             "account_code": "2200", "input_account_code": "1300"},
            {"code": "Z0", "name": "Zero-rated", "kind": "vat_zero",
             "rates": [{"rate": "0", "valid_from": "2020-01-01"}], "account_code": "2200"},
            {"code": "EX", "name": "Exempt", "kind": "vat_exempt", "rates": []},
            {"code": "WHV2", "name": "Withholding VAT", "kind": "withholding_vat",
             "rates": [{"rate": "2", "valid_from": "2020-01-01"}], "account_code": "1150"}
        ],
        "kra_pin": "P051234567X",
        "registered_name": "Medina Remedies Limited"
    })
}

fn fields(body: &Value) -> Vec<String> {
    body["details"]["fields"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|f| f["field"].as_str().unwrap_or("").to_owned())
                .collect()
        })
        .unwrap_or_default()
}

#[sqlx::test(migrations = "../../migrations")]
async fn finance_proposes_tax_the_director_approves_and_documents_use_the_dated_rate(pool: PgPool) {
    let d = Desk::new(pool).await;
    let base = "/api/v1/settings/finance-tax";
    let (s, none) = d.call(&d.finance, "GET", base, None, None).await;
    assert_eq!(s, StatusCode::OK, "{none}");
    assert!(
        none["effective"].is_null(),
        "nothing is in force until approved"
    );
    let refused = finance_settings::effective_tax(&d.w.directory, d.w.org.id).await;
    assert!(matches!(
        refused,
        Err(medina_application::AppError::Precondition {
            code: "TAX_SETTINGS_NOT_APPROVED",
            ..
        })
    ));

    let mut wrong = tax_value();
    wrong["codes"][0]["account_code"] = json!("4000");
    wrong["codes"][3]["account_code"] = json!("9999");
    wrong["codes"][1]["rates"][0]["rate"] = json!("16");
    let (s, e) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals"),
            Some("bad"),
            Some(json!({"value": wrong, "comment": "x"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert!(
        fields(&e).contains(&"value.codes[1].rates[0].rate".to_owned()),
        "{e}"
    );
    let mut off_chart = tax_value();
    off_chart["codes"][0]["account_code"] = json!("4000");
    off_chart["codes"][3]["account_code"] = json!("9999");
    let (s, e) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals"),
            Some("bad-2"),
            Some(json!({"value": off_chart, "comment": "x"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert_eq!(
        fields(&e),
        ["value.codes[0].account_code", "value.codes[3].account_code"],
        "sales is not a tax account; 9999 is not on the chart: {e}"
    );

    // Finance drafts and submits; it cannot decide; the director approves.
    let (s, draft) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals"),
            Some("p1"),
            Some(json!({"value": tax_value(), "comment": "Sample rates"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{draft}");
    assert_eq!(draft["value"]["codes"][0]["rates"][1]["rate"], "16");
    assert_eq!(draft["status"], "draft");
    let id = draft["id"].as_str().expect("id");
    let (s, e) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals"),
            Some("p2"),
            Some(json!({"value": tax_value(), "comment": "Again"})),
        )
        .await;
    assert_eq!(
        (s, e["code"].as_str()),
        (StatusCode::CONFLICT, Some("PROPOSAL_PENDING"))
    );
    let (s, _) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals/{id}/submit"),
            Some("s1"),
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals/{id}/approve"),
            Some("a0"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "finance proposes, the director decides"
    );
    let (s, done) = d
        .call(
            &d.director,
            "POST",
            &format!("{base}/proposals/{id}/approve"),
            Some("a1"),
            Some(json!({})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{done}");
    assert_eq!(done["status"], "approved");
    assert_eq!(done["created_by_name"], "Test User");

    let (s, view) = d.call(&d.auditor, "GET", base, None, None).await;
    assert_eq!(s, StatusCode::OK, "the auditor reads: {view}");
    assert_eq!(view["effective"]["id"], done["id"]);
    let (s, _) = d.call(&d.agent, "GET", base, None, None).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = d
        .call(
            &d.auditor,
            "POST",
            &format!("{base}/proposals"),
            Some("aud"),
            Some(json!({"value": tax_value(), "comment": "x"})),
        )
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "the auditor changes nothing");

    let (_, tax) = finance_settings::effective_tax(&d.w.directory, d.w.org.id)
        .await
        .expect("in force");
    let day = |y, m, dd| Date::from_calendar_date(y, m, dd).expect("date");
    let s16 = tax.code("S16").expect("S16");
    assert_eq!(
        s16.rate_on(day(2020, Month::December, 31)),
        Some(Decimal::from(14))
    );
    assert_eq!(
        s16.rate_on(day(2026, Month::December, 8)),
        Some(Decimal::from(16))
    );
    assert_eq!(
        tax.code("EX")
            .expect("EX")
            .rate_on(day(2026, Month::December, 8)),
        None
    );

    let (s, history) = d
        .call(&d.finance, "GET", &format!("{base}/history"), None, None)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(history["items"].as_array().expect("items").len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_account_mapping_names_only_medinas_accounts_and_is_approved_by_the_director(
    pool: PgPool,
) {
    let d = Desk::new(pool).await;
    let base = "/api/v1/settings/finance-accounts";
    let (s, e) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals"),
            Some("bad"),
            Some(json!({"value": {"accounts": [
                {"account_code": "1100", "package_code": "1200"},
                {"account_code": "7777", "package_code": "7777"},
                {"account_code": "1100", "package_code": "1201"}
            ]}, "comment": "x"})),
        )
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert_eq!(
        fields(&e),
        ["value.accounts[2].account_code"],
        "mapped twice: {e}"
    );
    let (s, e) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals"),
            Some("bad-2"),
            Some(json!({"value": {"accounts": [{"account_code": "7777", "package_code": "7777"}]}, "comment": "x"})),
        )
        .await;
    assert_eq!(
        (s, fields(&e)),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            vec!["value.accounts[0].account_code".to_owned()]
        )
    );

    let done = d
        .approved(
            base,
            json!({"accounts": [
                {"account_code": "2100", "package_code": "2100"},
                {"account_code": "1100", "package_code": "1200-AR"}
            ]}),
            "map",
        )
        .await;
    assert_eq!(
        done["value"]["accounts"][0]["account_code"], "1100",
        "sorted by code"
    );
    let (_, mapping) = finance_settings::effective_accounts(&d.w.directory, d.w.org.id)
        .await
        .expect("read")
        .expect("in force");
    assert_eq!(mapping.package_code("1100"), Some("1200-AR"));
    assert_eq!(mapping.package_code("4000"), None, "not mapped yet");

    // A later edit to a draft makes the editor one of its makers.
    let (s, draft) = d
        .call(
            &d.finance,
            "POST",
            &format!("{base}/proposals"),
            Some("map-2"),
            Some(json!({"value": {"accounts": [{"account_code": "1100", "package_code": "1100"}]}, "comment": "Package codes changed"})),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{draft}");
    let (s, edited) = d
        .call(
            &d.director,
            "PATCH",
            &format!("{base}/proposals/{}", draft["id"].as_str().expect("id")),
            None,
            Some(json!({"expected_version": draft["version"], "comment": "Director edits"})),
        )
        .await;
    assert_eq!(
        s,
        StatusCode::FORBIDDEN,
        "the director decides, finance drafts: {edited}"
    );
}
