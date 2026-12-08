//! Journal entries over HTTP (plan `finance`, phase 2; ADR 0015): the list with its filters,
//! one entry with lines, matches and reversal links, reversing with a reason, and who may do
//! what. Entries are posted through the store, as the document phases will.
//!
//! Every customer, code and amount here is made up.

use axum::http::StatusCode;
use medina_application::context::{Actor, CommandMeta, IdempotencyKey};
use medina_application::ports::finance::{FinanceStore, NewMatch, PostedEntry};
use medina_domain::finance::entry::{EntryDraft, LineDraft, Partner, Side, Source};
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{CustomerId, FinanceAccountId, FinanceJournalId, UserId};
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Date, Month};
use uuid::Uuid;

struct Desk {
    w: World,
    /// finance_officer: reads, posts and reverses (`finance.read`, `finance.manage`).
    finance: TestUser,
    finance_id: UserId,
    /// auditor: reads only.
    auditor: TestUser,
    /// director: reads and approves.
    director: TestUser,
    /// telesales_agent at BR-A: follows up balances (`finance.collections`), no journals.
    agent: TestUser,
    /// sales_clerk at BR-A: takes payments at the till (`finance.counter`), no journals.
    clerk: TestUser,
    customer: CustomerId,
}

fn day(d: u8) -> Date {
    Date::from_calendar_date(2026, Month::December, d).expect("date")
}

fn m(text: &str) -> Money {
    Money::parse("amount", text).expect(text)
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let head = w
            .user("head@example.test", &["branch_manager"], &[w.br_a.id])
            .await;
        let finance = w
            .named_user_in(
                &w.org,
                "joseph@example.test",
                "Joseph Otieno",
                &["finance_officer"],
                &[w.br_a.id],
            )
            .await;
        let finance_id = finance.user_id(&w.app).await;
        let (s, c) = Call::post("/api/v1/customers")
            .token(&head.token)
            .idempotency("customer-coast")
            .json(json!({
                "name": "Coast Care Pharmacy", "customer_type": "pharmacy", "home_branch_id": w.br_a.id,
                "price_level": "wholesale", "payment_terms": "days30",
            }))
            .send(&w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{c}");
        let customer = CustomerId::from_uuid(c["id"].as_str().expect("id").parse().expect("uuid"));
        Self {
            auditor: w.user("auditor@example.test", &["auditor"], &[]).await,
            director: w.user("director@example.test", &["director"], &[]).await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &[w.br_a.id])
                .await,
            clerk: w
                .user("clerk@example.test", &["sales_clerk"], &[w.br_a.id])
                .await,
            finance,
            finance_id,
            customer,
            w,
        }
    }

    fn meta(&self) -> CommandMeta {
        CommandMeta {
            organization_id: self.w.org.id,
            actor: Actor::User {
                user_id: self.finance_id,
                session_id: None,
            },
            request_id: None,
            idempotency: Some(IdempotencyKey {
                key: Uuid::now_v7().to_string(),
                request_hash: "a".repeat(64),
            }),
        }
    }

    async fn id(&self, table: &str, code: &str) -> Uuid {
        let sql = match table {
            "account" => "SELECT id FROM finance_accounts WHERE organization_id = $1 AND code = $2",
            _ => "SELECT id FROM finance_journals WHERE organization_id = $1 AND code = $2",
        };
        sqlx::query_scalar(sql)
            .bind(self.w.org.id.as_uuid())
            .bind(code)
            .fetch_one(&self.w.pool)
            .await
            .expect(code)
    }

    async fn post(
        &self,
        journal: &str,
        money_account: &str,
        receivable_side: Side,
        amount: &str,
        date: Date,
    ) -> PostedEntry {
        let receivable = FinanceAccountId::from_uuid(self.id("account", "1100").await);
        let other = FinanceAccountId::from_uuid(self.id("account", money_account).await);
        let line = |account, partner, side| LineDraft {
            account,
            partner,
            description: None,
            tax_code: None,
            due_date: None,
            side,
            amount: m(amount),
        };
        let entry = EntryDraft {
            branch: self.w.br_a.id,
            journal: FinanceJournalId::from_uuid(self.id("journal", journal).await),
            date,
            source: Source {
                kind: if receivable_side == Side::Debit {
                    "opening_invoice"
                } else {
                    "customer_payment"
                }
                .into(),
                id: Uuid::now_v7(),
            },
            description: None,
            approved_by: None,
            lines: vec![
                line(
                    receivable,
                    Partner::Customer(self.customer),
                    receivable_side,
                ),
                line(other, Partner::None, receivable_side.opposite()),
            ],
        };
        self.w
            .directory
            .post_entry(&self.meta(), &entry)
            .await
            .expect("posted")
    }

    async fn get(&self, user: &TestUser, path: &str) -> (StatusCode, Value) {
        Call::get(path).token(&user.token).send(&self.w.app).await
    }

    async fn reverse(
        &self,
        user: &TestUser,
        id: Uuid,
        key: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        Call::post(format!("/api/v1/finance/entries/{id}/reverse"))
            .token(&user.token)
            .idempotency(key)
            .json(body)
            .send(&self.w.app)
            .await
    }
}

fn codes(page: &Value) -> Vec<&str> {
    page["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|e| e["code"].as_str().expect("code"))
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn finance_lists_filters_opens_and_reverses_entries(pool: PgPool) {
    let d = Desk::new(pool).await;
    let invoice = d.post("SAL", "4000", Side::Debit, "9500", day(4)).await;
    let payment = d.post("MPESA", "1010", Side::Credit, "9500", day(5)).await;
    d.w.directory
        .match_lines(
            &d.meta(),
            &NewMatch {
                debit_line: invoice.lines[0].id,
                credit_line: payment.lines[0].id,
                amount: m("9500"),
            },
        )
        .await
        .expect("matched");

    let (s, page) = d.get(&d.finance, "/api/v1/finance/entries").await;
    assert_eq!(s, StatusCode::OK, "{page}");
    assert_eq!(codes(&page), ["JE-2026-00002", "JE-2026-00001"]);
    let row = &page["items"][1];
    assert_eq!(row["journal_name"], "Sales");
    assert_eq!(row["total"], "9500.00", "amounts are strings with cents");
    assert_eq!(row["partner_name"], "Coast Care Pharmacy");
    assert_eq!(row["status"], "posted");
    assert_eq!(row["branch_name"], d.w.br_a.name);

    let mpesa = d.id("journal", "MPESA").await;
    let (_, only) = d
        .get(
            &d.finance,
            &format!("/api/v1/finance/entries?journal_id={mpesa}&period=2026-12"),
        )
        .await;
    assert_eq!(codes(&only), ["JE-2026-00002"]);
    let (_, none) = d
        .get(&d.finance, "/api/v1/finance/entries?period=2026-11")
        .await;
    assert_eq!(codes(&none), Vec::<&str>::new());
    let (s, bad) = d
        .get(&d.finance, "/api/v1/finance/entries?period=2026-13")
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{bad}");

    let (s, one) = d
        .get(
            &d.finance,
            &format!("/api/v1/finance/entries/{}", invoice.id.as_uuid()),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{one}");
    assert_eq!(one["posted_by_name"], "Joseph Otieno");
    assert_eq!(one["total"], "9500.00");
    assert_eq!(one["lines"][0]["account_code"], "1100");
    assert_eq!(one["lines"][0]["side"], "debit");
    assert_eq!(one["lines"][0]["balance_due"], "0.00");
    assert_eq!(
        one["lines"][0]["matches"][0]["other_entry_code"],
        "JE-2026-00002"
    );
    assert!(one["lines"][1]["balance_due"].is_null());

    let body = json!({"entry_date": "2026-12-09", "reason": "Bounced cheque"});
    let (s, refused) = d
        .reverse(&d.finance, invoice.id.as_uuid(), "rev-1", body.clone())
        .await;
    assert_eq!(
        (s, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("MATCHED_PAYMENTS")),
        "{refused}"
    );

    let (s, reversal) = d
        .reverse(&d.finance, payment.id.as_uuid(), "rev-2", body.clone())
        .await;
    assert_eq!(
        s,
        StatusCode::CONFLICT,
        "the payment is matched too: {reversal}"
    );

    let fresh = d.post("SAL", "4000", Side::Debit, "1450", day(6)).await;
    let (s, reversal) = d
        .reverse(&d.finance, fresh.id.as_uuid(), "rev-3", body.clone())
        .await;
    assert_eq!(s, StatusCode::CREATED, "{reversal}");
    assert_eq!(reversal["code"], "JE-2026-00004");
    assert_eq!(reversal["reverses"]["code"], "JE-2026-00003");
    assert_eq!(reversal["reverses"]["reason"], "Bounced cheque");
    let (s, again) = d
        .reverse(&d.finance, fresh.id.as_uuid(), "rev-3", body.clone())
        .await;
    assert_eq!(
        (s, &again["id"]),
        (StatusCode::CREATED, &reversal["id"]),
        "a retry gets the same reversal"
    );
    let (s, twice) = d
        .reverse(&d.finance, fresh.id.as_uuid(), "rev-4", body)
        .await;
    assert_eq!(
        (s, twice["code"].as_str()),
        (StatusCode::CONFLICT, Some("ALREADY_REVERSED"))
    );

    let (_, original) = d
        .get(
            &d.finance,
            &format!("/api/v1/finance/entries/{}", fresh.id.as_uuid()),
        )
        .await;
    assert_eq!(original["status"], "reversed");
    assert_eq!(original["reversed_by"]["code"], "JE-2026-00004");
    let (_, reversed) = d
        .get(&d.finance, "/api/v1/finance/entries?status=reversed")
        .await;
    assert_eq!(codes(&reversed), ["JE-2026-00003"]);

    for (body, field) in [
        (
            json!({"entry_date": "09/12/2026", "reason": "x"}),
            "entry_date",
        ),
        (
            json!({"entry_date": "2026-12-09", "reason": "  "}),
            "reason",
        ),
    ] {
        let (s, e) = d
            .reverse(
                &d.finance,
                invoice.id.as_uuid(),
                &format!("bad-{field}"),
                body,
            )
            .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
        assert!(e.to_string().contains(field), "{e}");
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_finance_readers_see_journals_and_only_finance_reverses(pool: PgPool) {
    let d = Desk::new(pool).await;
    let entry = d.post("SAL", "4000", Side::Debit, "100", day(4)).await;
    let one = format!("/api/v1/finance/entries/{}", entry.id.as_uuid());

    for reader in [&d.finance, &d.auditor, &d.director] {
        for path in [
            "/api/v1/finance/entries",
            one.as_str(),
            "/api/v1/finance/accounts",
            "/api/v1/finance/journals",
        ] {
            let (s, body) = d.get(reader, path).await;
            assert_eq!(s, StatusCode::OK, "{} {path}: {body}", reader.email);
        }
    }
    for outsider in [&d.agent, &d.clerk] {
        for path in [
            "/api/v1/finance/entries",
            one.as_str(),
            "/api/v1/finance/accounts",
        ] {
            let (s, _) = d.get(outsider, path).await;
            assert_eq!(s, StatusCode::FORBIDDEN, "{} {path}", outsider.email);
        }
    }
    let body = json!({"entry_date": "2026-12-09", "reason": "Wrong customer"});
    for reader in [&d.auditor, &d.director] {
        let (s, _) = d
            .reverse(reader, entry.id.as_uuid(), "no", body.clone())
            .await;
        assert_eq!(
            s,
            StatusCode::FORBIDDEN,
            "{} reads but does not reverse",
            reader.email
        );
    }

    let (_, accounts) = d.get(&d.auditor, "/api/v1/finance/accounts").await;
    assert!(
        accounts
            .as_array()
            .expect("accounts")
            .iter()
            .any(|a| a["code"] == "1100" && a["kind"] == "receivable")
    );
    let (_, journals) = d.get(&d.auditor, "/api/v1/finance/journals").await;
    assert!(
        journals
            .as_array()
            .expect("journals")
            .iter()
            .any(|j| j["code"] == "MPESA" && j["kind"] == "mpesa")
    );

    let (_, me) = d.get(&d.finance, "/api/v1/me").await;
    let perms = me["organization_permissions"]
        .as_array()
        .expect("permissions");
    for p in ["finance.read", "finance.manage", "finance.collections"] {
        assert!(perms.contains(&json!(p)), "finance officer has {p}: {me}");
    }

    let stranger =
        d.w.user_in(
            &d.w.other_org,
            "other@example.test",
            &["finance_officer"],
            &[d.w.other_branch.id],
        )
        .await;
    let (s, _) = d.get(&stranger, &one).await;
    assert_eq!(
        s,
        StatusCode::NOT_FOUND,
        "another organization's entry is hidden"
    );
}
