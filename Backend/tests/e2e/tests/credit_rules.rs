//! The finance credit rules (plan `finance` phase 8.1-8.3; gate Q1, Q4): an invoice past 60
//! days overdue holds the customer with the reason, through the Customers command as the
//! service `service:credit-rules`; paying it releases the hold in the run the payment queues;
//! a person's hold and a block are never touched; concurrent runs change a customer once; a
//! rerun on the same day changes nothing; a stale customer form gets 409; after a person
//! releases an auto-hold the same facts do not hold again within the grace.
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.

mod invoice_floor;

use std::time::Duration;

use invoice_floor::*;
use medina_application::credit_rules::{self, CreditRulesHandler, RulesPayload};
use medina_application::customers::apply_credit_rule_status;
use medina_application::jobs::{JobRunner, RunnerConfig, TickOutcome};
use medina_application::ports::credit_rules::{CreditRulesStore, RulesRun};
use medina_domain::finance::credit_control::CreditControl;
use medina_domain::platform::jobs::RetryPolicy;
use medina_domain::sales::customers::CustomerStatus;
use medina_domain::shared::ids::{CustomerId, OrganizationId};
use medina_infrastructure::postgres::PgDirectory;
use medina_infrastructure::postgres::jobs::PgJobQueue;
use time::Date;

fn runner(pool: &PgPool) -> JobRunner<PgJobQueue> {
    JobRunner::new(
        PgJobQueue::new(pool.clone()),
        RunnerConfig {
            worker_id: "credit-rules-test".into(),
            lease: Duration::from_secs(30),
            heartbeat: Duration::from_secs(10),
            retry: RetryPolicy {
                base: Duration::from_secs(60),
                max: Duration::from_secs(600),
            },
        },
    )
    .register(CreditRulesHandler::new(PgDirectory::new(pool.clone())))
}

/// Runs every job that is due.
async fn drain(pool: &PgPool) {
    let runner = runner(pool);
    loop {
        match runner.tick().await.expect("tick") {
            TickOutcome::Idle => break,
            TickOutcome::Succeeded(_) => {}
            other => panic!("job did not succeed: {other:?}"),
        }
    }
}

async fn history(pool: &PgPool, customer: &str) -> Vec<(String, String, String, Option<Uuid>)> {
    sqlx::query_as(
        "SELECT to_status::text, source::text, reason, changed_by FROM customer_status_changes
         WHERE customer_id = $1::uuid ORDER BY changed_at, id",
    )
    .bind(customer)
    .fetch_all(pool)
    .await
    .expect("history")
}

fn status(c: &Value) -> (&str, &str) {
    (
        c["status"].as_str().expect("status"),
        c["status_source"].as_str().expect("source"),
    )
}

async fn set_status(
    f: &Floor,
    who: &TestUser,
    c: &Value,
    to: &str,
    reason: &str,
) -> (StatusCode, Value) {
    Call::post(format!("/api/v1/customers/{}/status", id(c)))
        .token(&who.token)
        .json(json!({"expected_version": version(c), "status": to, "reason": reason}))
        .send(&f.w.app)
        .await
}

#[sqlx::test(migrations = "../../migrations")]
async fn overdue_holds_payment_releases_and_people_keep_their_holds(pool: PgPool) {
    let f = Floor::new(pool.clone()).await;
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 20).await;
    let a = f.customer("Example Pharmacy").await;
    let b = f.customer("Second Pharmacy").await;
    let c = f.customer("Third Pharmacy").await;
    let d = f.customer("Fourth Pharmacy").await;
    let org = f.w.org.id;
    let dir = PgDirectory::new(pool.clone());
    let today = Date::parse(
        &f.today().await,
        &time::format_description::well_known::Iso8601::DATE,
    )
    .expect("today");
    // 30-day terms: due in 30 days; 61 days overdue 91 days from now.
    let as_of = today + time::Duration::days(91);

    f.delivered("order-a", &a, 5).await;
    f.delivered("order-b", &b, 5).await;
    for (i, inv) in f.generate("g1").await.expect("generate").iter().enumerate() {
        f.issue(&format!("issue-{i}"), *inv).await.expect("issue");
    }

    // Nothing runs on numbers nobody approved.
    assert_eq!(
        credit_rules::run(&dir, org, as_of, None)
            .await
            .expect("run"),
        None
    );
    f.credit_control("cc", &CreditControl::sample()).await;

    // A person holds C; the director blocks D. The rules leave both alone.
    let (s, held) = set_status(
        &f,
        &f.finance,
        &f.customer_row(&c).await,
        "on_hold",
        "Disputed delivery",
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{held}");
    let director =
        f.w.user("block@example.test", &["director"], &[f.w.main.id])
            .await;
    let (s, blocked) =
        set_status(&f, &director, &f.customer_row(&d).await, "blocked", "Fraud").await;
    assert_eq!(s, StatusCode::OK, "{blocked}");

    // Eight runs of B at once hold it once.
    let b_id = CustomerId::from_uuid(b.parse().expect("uuid"));
    let mut runs = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let dir = dir.clone();
        runs.spawn(async move { credit_rules::run(&dir, org, as_of, Some(b_id)).await });
    }
    let mut held_by = 0;
    while let Some(r) = runs.join_next().await {
        held_by += r.expect("join").expect("run").expect("settings").held;
    }
    assert_eq!(held_by, 1);
    assert_eq!(history(&pool, &b).await.len(), 1);

    // The daily job of that day holds A with the reason, as the service, and queues the next
    // day's run once.
    let a_before = f.customer_row(&a).await;
    dir.schedule_rules(&RulesRun {
        run_after: None,
        ..RulesRun::daily(org, as_of, (6, 0))
    })
    .await
    .expect("schedule");
    drain(&pool).await;
    let a_held = f.customer_row(&a).await;
    assert_eq!(status(&a_held), ("on_hold", "credit_rule"));
    let reason = a_held["status_reason"].as_str().expect("reason");
    assert!(
        reason.starts_with("Auto-hold: INV-") && reason.ends_with("61 days overdue (rule > 60)"),
        "{reason}"
    );
    let rows = history(&pool, &a).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (rows[0].0.as_str(), rows[0].1.as_str(), rows[0].3),
        ("on_hold", "credit_rule", None)
    );
    let (actor, label): (String, String) = sqlx::query_as(
        "SELECT actor_type::text, actor_label FROM audit_events
         WHERE object_id = $1::uuid AND action = 'customer.held'",
    )
    .bind(&a)
    .fetch_one(&pool)
    .await
    .expect("audit");
    assert_eq!(
        (actor.as_str(), label.as_str()),
        ("service", "service:credit-rules")
    );
    let next: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE kind = 'credit_rules' AND dedupe_key = $1",
    )
    .bind(format!(
        "credit_rules:{org}:{}",
        as_of + time::Duration::days(1)
    ))
    .fetch_one(&pool)
    .await
    .expect("next");
    assert_eq!(next, 1, "the next day's run is queued once");

    // A person's hold and a block are untouched; a stale form of A gets 409.
    assert_eq!(status(&f.customer_row(&c).await), ("on_hold", "person"));
    assert_eq!(status(&f.customer_row(&d).await), ("blocked", "person"));
    assert_eq!(history(&pool, &c).await.len(), 1);
    assert_eq!(history(&pool, &d).await.len(), 1);
    let (s, stale) = set_status(&f, &director, &a_before, "blocked", "By hand").await;
    assert_eq!(s, StatusCode::CONFLICT, "{stale}");

    // A rerun on the same day changes nothing: no history, same version, same state.
    let state_at: time::OffsetDateTime = sqlx::query_scalar(
        "SELECT evaluated_at FROM credit_rule_states WHERE customer_id = $1::uuid",
    )
    .bind(&a)
    .fetch_one(&pool)
    .await
    .expect("state");
    let again = credit_rules::run(&dir, org, as_of, None)
        .await
        .expect("rerun")
        .expect("settings");
    assert_eq!((again.held, again.released), (0, 0));
    assert_eq!(version(&f.customer_row(&a).await), version(&a_held));
    assert_eq!(history(&pool, &a).await.len(), 1);
    let state_again: time::OffsetDateTime = sqlx::query_scalar(
        "SELECT evaluated_at FROM credit_rule_states WHERE customer_id = $1::uuid",
    )
    .bind(&a)
    .fetch_one(&pool)
    .await
    .expect("state");
    assert_eq!(state_at, state_again);

    // Paying A in full releases it in the run the payment queued.
    let lines = f.open_lines(&a).await;
    let (s, paid) = f
        .post(
            &f.finance,
            "/api/v1/finance/payments",
            "pay-a",
            json!({"customer_id": a, "method": "cash", "amount": lines[0].1,
                   "allocations": [{"line_id": lines[0].0, "amount": lines[0].1}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{paid}");
    let queued: Value = sqlx::query_scalar(
        "SELECT payload FROM jobs WHERE kind = 'credit_rules' AND status = 'queued'
           AND payload->>'customer_id' = $1",
    )
    .bind(&a)
    .fetch_one(&pool)
    .await
    .expect("event run");
    let payload: RulesPayload = serde_json::from_value(queued).expect("payload");
    assert_eq!(payload.organization_id, org.as_uuid());
    drain(&pool).await;
    assert_eq!(status(&f.customer_row(&a).await), ("active", "credit_rule"));
    let rows = history(&pool, &a).await;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].2, "Auto-release: no credit rule holds any more");

    // Q1: a person releases B's auto-hold; within the grace the same invoice holds no more.
    let (s, released) = set_status(
        &f,
        &f.finance,
        &f.customer_row(&b).await,
        "active",
        "Promised to pay Friday",
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{released}");
    // Fixture: the release happened the day before the run looked (the invoice is only
    // overdue 91 days from now).
    f.unguarded(
        "UPDATE customer_status_changes SET changed_at = changed_at + interval '91 days'
         WHERE customer_id = $1 AND source = 'person'",
        b.parse().expect("uuid"),
    )
    .await;
    let after = credit_rules::run(&dir, org, today + time::Duration::days(92), Some(b_id))
        .await
        .expect("run")
        .expect("settings");
    assert_eq!(after.held, 0);
    assert_eq!(status(&f.customer_row(&b).await), ("active", "person"));
    let waived: Value =
        sqlx::query_scalar("SELECT waived FROM credit_rule_states WHERE customer_id = $1::uuid")
            .bind(&b)
            .fetch_one(&pool)
            .await
            .expect("state");
    assert_eq!(waived.as_array().map(Vec::len), Some(1));
    // After the 7 days the same invoice holds again.
    let later = credit_rules::run(&dir, org, today + time::Duration::days(99), Some(b_id))
        .await
        .expect("run")
        .expect("settings");
    assert_eq!(later.held, 1);
    assert_eq!(
        status(&f.customer_row(&b).await),
        ("on_hold", "credit_rule")
    );
}

/// Review fixes: a cheque reversed as bounced holds, a payment reversed as entered in error
/// does not, and a cheque must say which (finding 4); a status change after the rules read the
/// facts wins (6); a daily run that fails still queues the next day's (5).
#[sqlx::test(migrations = "../../migrations")]
async fn bounces_hold_mistakes_do_not_and_a_failed_day_queues_the_next(pool: PgPool) {
    let f = Floor::new(pool.clone()).await;
    f.credit_control("cc", &CreditControl::sample()).await;
    // Cheques are banked in the branch's own Gulf account (plan `finance-revision` F1).
    approve_payment_accounts(&f.w.app, &f.finance.token, &f.director.token).await;
    let a = f.customer("Example Pharmacy").await;
    let a_id = CustomerId::from_uuid(a.parse().expect("uuid"));
    let org = f.w.org.id;
    let dir = PgDirectory::new(pool.clone());
    let today = f.today().await;
    let pay = |key: &'static str, method: &'static str, reference: &'static str| {
        let mut body = json!({"customer_id": a, "method": method, "amount": "5000.00",
                              "date": today});
        if method == "cheque" {
            body["reference"] = json!(reference);
            body["cheque_bank"] = json!("Synthetic Bank");
            body["cheque_date"] = json!(today);
        }
        f.post(&f.finance, "/api/v1/finance/payments", key, body)
    };
    let reverse = |key: &'static str, p: &Value, kind: Value| {
        let mut body = json!({"expected_version": p["version"], "reason": "Test reversal"});
        if !kind.is_null() {
            body["kind"] = kind;
        }
        Call::post(format!("/api/v1/finance/payments/{}/reverse", id(p)))
            .token(&f.finance.token)
            .idempotency(key)
            .json(body)
            .send(&f.w.app)
    };

    // A cheque must say why; a mistake does not hold.
    let (s, mistake) = pay("pay-1", "cheque", "000101").await;
    assert_eq!(s, StatusCode::CREATED, "{mistake}");
    let (s, body) = reverse("rev-1a", &mistake, Value::Null).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["details"]["fields"][0]["field"], "kind", "{body}");
    let (s, body) = reverse("rev-1b", &mistake, json!("entered_in_error")).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["reversal_kind"], "entered_in_error");
    drain(&pool).await;
    assert_eq!(status(&f.customer_row(&a).await), ("active", "person"));

    // Only a cheque bounces.
    let (s, cash) = pay("pay-2", "cash", "CASH-1").await;
    assert_eq!(s, StatusCode::CREATED, "{cash}");
    let (s, body) = reverse("rev-2", &cash, json!("bounced")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // A bounce holds.
    let (s, bounced) = pay("pay-3", "cheque", "000102").await;
    assert_eq!(s, StatusCode::CREATED, "{bounced}");
    let (s, body) = reverse("rev-3", &bounced, json!("bounced")).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["reversal_kind"], "bounced");
    drain(&pool).await;
    assert_eq!(
        status(&f.customer_row(&a).await),
        ("on_hold", "credit_rule")
    );

    // A person releases; the rules acting on facts read before that change nothing.
    let (s, released) = set_status(
        &f,
        &f.finance,
        &f.customer_row(&a).await,
        "active",
        "Cheque replaced with cash",
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{released}");
    let held_before: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM customer_status_changes WHERE customer_id = $1
         AND source = 'credit_rule' ORDER BY changed_at DESC, id DESC LIMIT 1",
    )
    .bind(a_id.as_uuid())
    .fetch_optional(&pool)
    .await
    .expect("hold");
    let stale = apply_credit_rule_status(
        &dir,
        org,
        a_id,
        CustomerStatus::OnHold,
        "Auto-hold: stale",
        &json!({}),
        held_before,
    )
    .await
    .expect("stale run");
    assert!(stale.is_none(), "a release after the facts were read wins");
    assert_eq!(status(&f.customer_row(&a).await), ("active", "person"));

    // A day that fails for good still queues the next one.
    f.unguarded(
        "UPDATE setting_proposals SET value = '{\"broken\": true}'::jsonb
         WHERE organization_id = $1 AND key = 'finance_credit_control'",
        org.as_uuid(),
    )
    .await;
    let day = credit_rules::today_in_nairobi() + time::Duration::days(3);
    dir.schedule_rules(&RulesRun {
        run_after: None,
        ..RulesRun::daily(org, day, (6, 0))
    })
    .await
    .expect("schedule");
    let outcome = runner(&pool).tick().await.expect("tick");
    assert!(
        matches!(
            outcome,
            TickOutcome::Retried(_) | TickOutcome::DeadLettered(_)
        ),
        "{outcome:?}"
    );
    let next: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM jobs WHERE kind = 'credit_rules' AND dedupe_key = $1",
    )
    .bind(format!(
        "credit_rules:{org}:{}",
        day + time::Duration::days(1)
    ))
    .fetch_one(&pool)
    .await
    .expect("next");
    assert_eq!(
        next, 1,
        "the next day's run is queued before the failing one ran"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_worker_queues_each_organizations_day_once(pool: PgPool) {
    let w = World::new(pool.clone()).await;
    let dir = PgDirectory::new(pool.clone());
    credit_rules::schedule_today(&dir).await.expect("schedule");
    credit_rules::schedule_today(&dir).await.expect("again");
    let orgs: Vec<OrganizationId> = dir.organizations().await.expect("orgs");
    assert!(orgs.contains(&w.org.id) && orgs.contains(&w.other_org.id));
    let today = credit_rules::today_in_nairobi();
    for org in orgs {
        let (n, after): (i64, Option<time::OffsetDateTime>) = sqlx::query_as(
            "SELECT count(*), max(run_after) FROM jobs
             WHERE kind = 'credit_rules' AND dedupe_key = $1",
        )
        .bind(format!("credit_rules:{org}:{today}"))
        .fetch_one(&pool)
        .await
        .expect("jobs");
        assert_eq!(n, 1);
        assert_eq!(after, Some(credit_rules::run_time(today, (6, 0))));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn the_rules_are_a_governed_setting_with_a_sample(pool: PgPool) {
    let f = Floor::new(pool).await;
    const CC: &str = "/api/v1/settings/finance-credit-control";
    let (s, view) = Call::get(CC).token(&f.finance.token).send(&f.w.app).await;
    assert_eq!(s, StatusCode::OK, "{view}");
    assert_eq!(view["effective"], Value::Null);
    assert_eq!(
        view["sample"]["overdue"],
        json!({"mode": "hold", "days": 60, "ignore_under": "1000.00"})
    );
    assert_eq!(view["sample"]["broken_promise"]["mode"], "warn");
    let (s, view) = Call::get(CC).token(&f.seller.token).send(&f.w.app).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "{view}");

    let mut value = json!({"value": view_sample(&f).await, "comment": "Go-live numbers"});
    value["value"]["overdue"]["days"] = json!(0);
    value["value"]["exempt"] = json!([{"customer_id": Uuid::now_v7(), "reason": "Government"}]);
    let (s, body) = f
        .post(&f.finance, &format!("{CC}/proposals"), "bad", value.clone())
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let (s, body) = {
        value["value"]["overdue"]["days"] = json!(45);
        f.post(
            &f.finance,
            &format!("{CC}/proposals"),
            "unknown",
            value.clone(),
        )
        .await
    };
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["details"]["fields"][0]["field"],
        "value.exempt[0].customer_id"
    );
    value["value"]["exempt"] = json!([]);
    let (s, p) = f
        .post(&f.finance, &format!("{CC}/proposals"), "good", value)
        .await;
    assert_eq!(s, StatusCode::CREATED, "{p}");
    for (who, step) in [(&f.finance, "submit"), (&f.director, "approve")] {
        let (s, body) = f
            .post(
                who,
                &format!("{CC}/proposals/{}/{step}", id(&p)),
                &format!("cc-{step}"),
                json!({}),
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{body}");
    }
    let (_, view) = Call::get(CC).token(&f.director.token).send(&f.w.app).await;
    assert_eq!(view["effective"]["value"]["overdue"]["days"], 45);
}

async fn view_sample(f: &Floor) -> Value {
    let (_, view) = Call::get("/api/v1/settings/finance-credit-control")
        .token(&f.finance.token)
        .send(&f.w.app)
        .await;
    view["sample"].clone()
}
