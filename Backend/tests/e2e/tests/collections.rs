//! Collections and the credit profile (plan `finance` phase 8.5, 8.6; designs F11, F10b):
//! collection calls are Telesales calls with purpose `collections`, logged by
//! `finance.collections` holders at the customer's home branch and never taking an order;
//! follow-ups are collection callbacks; a customer is assigned to one collector; one current
//! promise per customer, a new one supersedes it, kept / partly kept / broken from payments;
//! the credit rules stamp a broken promise once and warn; notes are append-only; the worklist
//! filters; My Tasks lists credit holds, broken promises and write-offs to the right people;
//! month end waits for write-offs to be decided; the credit profile follows BD-51.
//!
//! Fixtures are synthetic ("Synthinv"); prices and rates are test values.

mod invoice_floor;

use invoice_floor::*;
use medina_application::credit_rules;
use medina_domain::finance::credit_control::CreditControl;
use medina_domain::shared::ids::CustomerId;
use medina_infrastructure::postgres::PgDirectory;
use time::{Date, Duration};

const CALLS: &str = "/api/v1/calls";
const CALLBACKS: &str = "/api/v1/callbacks";
const COLLECTIONS: &str = "/api/v1/finance/collections";

fn fields(body: &Value) -> Vec<String> {
    body["details"]["fields"]
        .as_array()
        .map(|f| {
            f.iter()
                .filter_map(|x| x["field"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

async fn get(f: &Floor, who: &TestUser, path: &str) -> (StatusCode, Value) {
    Call::get(path).token(&who.token).send(&f.w.app).await
}

fn parse_day(s: &str) -> Date {
    Date::parse(s, &time::format_description::well_known::Iso8601::DATE).expect("date")
}

async fn promise(
    f: &Floor,
    who: &TestUser,
    key: &str,
    customer: &str,
    body: Value,
) -> (StatusCode, Value) {
    f.post(
        who,
        &format!("{COLLECTIONS}/customers/{customer}/promises"),
        key,
        body,
    )
    .await
}

async fn user_uuid(f: &Floor, email: &str) -> Uuid {
    sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(email)
        .fetch_one(&f.w.pool)
        .await
        .expect("user id")
}

async fn start(
    f: &Floor,
    who: &TestUser,
    key: &str,
    customer: &str,
    site: Uuid,
) -> (StatusCode, Value) {
    Call::post(CALLS)
        .token(&who.token)
        .idempotency(key)
        .json(
            json!({"site_id": site, "customer_id": customer, "purpose": "collections",
                     "direction": "outbound"}),
        )
        .send(&f.w.app)
        .await
}

async fn end(
    f: &Floor,
    who: &TestUser,
    key: &str,
    call: &Value,
    outcome: &str,
) -> (StatusCode, Value) {
    Call::post(format!("{CALLS}/{}/end", id(call)))
        .token(&who.token)
        .idempotency(key)
        .json(
            json!({"expected_version": version(call), "outcome": outcome,
                     "notes": "Owner promised a transfer"}),
        )
        .send(&f.w.app)
        .await
}

async fn assign(f: &Floor, who: &TestUser, customer: &str, assignee: Value) -> (StatusCode, Value) {
    Call::put(format!("{COLLECTIONS}/customers/{customer}/assignee"))
        .token(&who.token)
        .json(json!({"assignee_id": assignee}))
        .send(&f.w.app)
        .await
}

async fn tasks(f: &Floor, who: &TestUser, t: &str) -> (StatusCode, Value) {
    Call::get(format!("/api/v1/my-tasks?type={t}"))
        .token(&who.token)
        .send(&f.w.app)
        .await
}

/// An issued invoice of 5 boxes for each customer (30-day terms, due in 30 days; above the
/// sample rule's KES 1,000 floor).
async fn invoiced(f: &Floor, customers: &[&String]) {
    f.tax().await;
    f.invoicing("inv", Floor::defaults())
        .await
        .expect("settings");
    f.receive("LOT-1", 40).await;
    for (i, c) in customers.iter().enumerate() {
        f.delivered(&format!("order-{i}"), c, 5).await;
    }
    for (i, inv) in f.generate("g1").await.expect("generate").iter().enumerate() {
        f.issue(&format!("issue-{i}"), *inv).await.expect("issue");
    }
}

/// Moves a customer's open invoices `days` into the past (a fixture: time passing).
async fn age(f: &Floor, customer: &str, days: i64) {
    let id: Uuid = customer.parse().expect("uuid");
    f.unguarded(
        &format!(
            "UPDATE finance_open_items SET due_date = due_date - {days}
             WHERE customer_id = $1"
        ),
        id,
    )
    .await;
    f.unguarded(
        &format!(
            "UPDATE finance_lines SET due_date = due_date - {days} WHERE customer_id = $1
               AND due_date IS NOT NULL"
        ),
        id,
    )
    .await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn collection_calls_promises_notes_and_the_worklist(pool: PgPool) {
    let f = Floor::new(pool.clone()).await;
    let a = f.customer("Example Pharmacy").await;
    let b = f.customer("Second Pharmacy").await;
    let c = f.customer("Third Pharmacy").await;
    invoiced(&f, &[&a, &b]).await;
    let main = [f.w.main.id];
    let agent =
        f.w.user("agent@example.test", &["telesales_agent"], &main)
            .await;
    let agent_id = agent.user_id(&f.w.app).await.as_uuid();
    let today = parse_day(&f.today().await);

    // A collection call: the agent at the customer's home branch; not elsewhere; finance
    // officers log them too (no sales.callback.manage); a sales clerk does not.
    let main_id = f.w.main.id.as_uuid();
    let (s, elsewhere) = start(&f, &agent, "call-a", &a, f.w.br_a.id.as_uuid()).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{elsewhere}");
    assert_eq!(fields(&elsewhere), ["site_id"]);
    let (s, call) = start(&f, &agent, "call-main", &a, main_id).await;
    assert_eq!(s, StatusCode::CREATED, "{call}");
    assert_eq!(call["purpose"], "collections");
    let (s, fin_call) = start(&f, &f.finance, "call-fin", &a, main_id).await;
    assert_eq!(s, StatusCode::CREATED, "{fin_call}");
    let (s, _) = start(&f, &f.seller, "call-seller", &a, main_id).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // A collection call takes no order.
    let (s, refused) = end(&f, &agent, "end-order", &call, "order_taken").await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(fields(&refused), ["outcome"]);
    let (s, ended) = end(&f, &agent, "end", &call, "information").await;
    assert_eq!(s, StatusCode::OK, "{ended}");
    let (s, _) = end(&f, &f.finance, "end-fin", &fin_call, "no_answer").await;
    assert_eq!(s, StatusCode::OK);

    // Finance reads every collection call; a sales call is not one.
    let (s, list) = get(
        &f,
        &f.finance,
        &format!("{CALLS}?purpose=collections&customer_id={a}"),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{list}");
    assert_eq!(list["items"].as_array().expect("items").len(), 2);

    // A follow-up is a collection callback; its assignee must collect.
    let due = (time::OffsetDateTime::now_utc() + Duration::days(2))
        .format(&time::format_description::well_known::Rfc3339)
        .expect("rfc3339");
    let follow = |assignee: Uuid| {
        json!({"site_id": f.w.main.id, "customer_id": a, "purpose": "collections",
               "assignee_id": assignee, "due_at": due, "reason": "Check the transfer",
               "call_id": id(&fin_call)})
    };
    let (s, cb) = f
        .post(&f.finance, CALLBACKS, "cb-agent", follow(agent_id))
        .await;
    assert_eq!(s, StatusCode::CREATED, "{cb}");
    assert_eq!(cb["purpose"], "collections");
    let seller_id = f.seller.user_id(&f.w.app).await.as_uuid();
    let (s, wrong) = f
        .post(&f.finance, CALLBACKS, "cb-seller", follow(seller_id))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{wrong}");
    assert_eq!(fields(&wrong), ["assignee_id"]);

    // Assignment: to a collector, once; never to someone who does not collect.
    let (s, done) = assign(&f, &f.finance, &a, json!(agent_id)).await;
    assert_eq!((s, done["changed"].clone()), (StatusCode::OK, json!(true)));
    let (_, again) = assign(&f, &f.finance, &a, json!(agent_id)).await;
    assert_eq!(again["changed"], false);
    let (s, _) = assign(&f, &f.finance, &a, json!(seller_id)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, _) = assign(&f, &f.seller, &a, json!(agent_id)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // Promises: at most 30 days ahead, not in the past, from a collection call of the customer.
    let day = |d: Date| d.to_string();
    for (key, body, field) in [
        (
            "p-far",
            json!({"amount": "100.00", "due_on": day(today + Duration::days(31))}),
            "due_on",
        ),
        (
            "p-past",
            json!({"amount": "100.00", "due_on": day(today - Duration::days(1))}),
            "due_on",
        ),
        (
            "p-zero",
            json!({"amount": "0", "due_on": day(today)}),
            "amount",
        ),
        (
            "p-call",
            json!({"amount": "100.00", "due_on": day(today), "call_id": id(&fin_call)}),
            "call_id",
        ),
    ] {
        let (s, e) = promise(
            &f,
            &agent,
            key,
            if field == "call_id" { &b } else { &a },
            body,
        )
        .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{key}: {e}");
        assert_eq!(fields(&e), [field], "{key}");
    }
    let (s, first) = promise(
        &f,
        &agent,
        "p1",
        &a,
        json!({"amount": "100.00", "due_on": day(today + Duration::days(5)),
               "call_id": id(&call), "note": "Transfer after the tender pays"}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{first}");
    assert_eq!(
        (first["status"].clone(), first["paid"].clone()),
        (json!("open"), json!("0.00"))
    );
    // A retry replays it; a new promise supersedes the open one.
    let (_, replay) = promise(
        &f,
        &agent,
        "p1",
        &a,
        json!({"amount": "100.00", "due_on": day(today + Duration::days(5)),
               "call_id": id(&call), "note": "Transfer after the tender pays"}),
    )
    .await;
    assert_eq!(replay["id"], first["id"]);
    let (s, second) = promise(
        &f,
        &agent,
        "p2",
        &a,
        json!({"amount": "150.00", "due_on": day(today + Duration::days(10))}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{second}");
    let (_, list) = get(
        &f,
        &f.finance,
        &format!("{COLLECTIONS}/customers/{a}/promises"),
    )
    .await;
    let statuses: Vec<&str> = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|p| p["status"].as_str().expect("status"))
        .collect();
    assert_eq!(statuses, ["open", "superseded"]);
    let current: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM payment_promises WHERE customer_id = $1::uuid AND replaced_by IS NULL",
    )
    .bind(&a)
    .fetch_one(&pool)
    .await
    .expect("current");
    assert_eq!(current, 1);

    // Paying the amount keeps it.
    let lines = f.open_lines(&a).await;
    let (s, paid) = f
        .post(
            &f.finance,
            "/api/v1/finance/payments",
            "pay-a",
            json!({"customer_id": a, "method": "cash", "amount": "150.00",
                   "allocations": [{"line_id": lines[0].0, "amount": "150.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{paid}");
    let (_, list) = get(
        &f,
        &f.finance,
        &format!("{COLLECTIONS}/customers/{a}/promises"),
    )
    .await;
    assert_eq!(list["items"][0]["status"], "kept");
    assert_eq!(list["items"][0]["paid"], "150.00");

    // Notes are append-only, and may suggest a write-off.
    let (s, note) = f
        .post(
            &agent,
            &format!("{COLLECTIONS}/customers/{b}/notes"),
            "note-1",
            json!({"body": "Shop closed; owner unreachable", "suggests_write_off": true}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{note}");
    let changed = sqlx::query("UPDATE collection_notes SET body = 'x' WHERE id = $1::uuid")
        .bind(id(&note))
        .execute(&pool)
        .await;
    assert!(changed.is_err(), "notes never change");
    let (_, notes) = get(
        &f,
        &f.finance,
        &format!("{COLLECTIONS}/customers/{b}/notes"),
    )
    .await;
    assert_eq!(notes["items"][0]["suggests_write_off"], true);

    // The worklist: B owes 61 days overdue; C has only a broken promise (written as of ten
    // days ago); A's promise is kept and nothing of A is overdue, so A is not listed.
    age(&f, &b, 91).await;
    let maker = user_uuid(&f, "fin@example.test").await;
    sqlx::query(
        "INSERT INTO payment_promises (id, organization_id, customer_id, amount, promised_on,
             due_on, created_by)
         VALUES ($1, $2, $3::uuid, 500, $4, $5, $6)",
    )
    .bind(Uuid::now_v7())
    .bind(f.w.org.id.as_uuid())
    .bind(&c)
    .bind(today - Duration::days(10))
    .bind(today - Duration::days(3))
    .bind(maker)
    .execute(&pool)
    .await
    .expect("old promise");
    let (s, w) = get(&f, &agent, COLLECTIONS).await;
    assert_eq!(s, StatusCode::OK, "{w}");
    let names: Vec<&str> = w["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|r| r["customer_name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["Second Pharmacy", "Third Pharmacy"], "{w}");
    assert_eq!(w["total"], 2);
    assert_eq!(w["items"][0]["oldest_days"], 61);
    assert_eq!(w["items"][1]["promise"]["status"], "broken");
    let (_, broken) = get(&f, &f.finance, &format!("{COLLECTIONS}?broken_only=true")).await;
    assert_eq!(broken["items"][0]["customer_name"], "Third Pharmacy");
    assert_eq!(broken["total"], 1);
    let (_, band) = get(&f, &f.finance, &format!("{COLLECTIONS}?band=61_90")).await;
    assert_eq!(band["items"][0]["customer_name"], "Second Pharmacy");
    assert_eq!(band["total"], 1);
    let (_, mine) = get(
        &f,
        &f.finance,
        &format!("{COLLECTIONS}?assignee_id={agent_id}"),
    )
    .await;
    assert_eq!(mine["total"], 0, "A, the one assigned, is not on the list");
    let (s, _) = get(&f, &f.seller, COLLECTIONS).await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // G1: the collectors list: active holders of finance.collections, read like the worklist.
    let (s, collectors) = get(&f, &agent, "/api/v1/finance/collectors").await;
    assert_eq!(s, StatusCode::OK, "{collectors}");
    let ids: Vec<&str> = collectors["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|c| c["user_id"].as_str().expect("id"))
        .collect();
    assert!(ids.contains(&agent_id.to_string().as_str()), "{collectors}");
    let seller_id = f.seller.user_id(&f.w.app).await.as_uuid().to_string();
    assert!(
        !ids.contains(&seller_id.as_str()),
        "a seller does not collect"
    );
    let (s, _) = get(&f, &f.seller, "/api/v1/finance/collectors").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = "../../migrations")]
async fn broken_promises_warn_tasks_route_and_the_credit_profile(pool: PgPool) {
    let f = Floor::new(pool.clone()).await;
    let a = f.customer("Example Pharmacy").await;
    let b = f.customer("Second Pharmacy").await;
    invoiced(&f, &[&a, &b]).await;
    f.credit_control("cc", &CreditControl::sample()).await;
    let org = f.w.org.id;
    let dir = PgDirectory::new(pool.clone());
    let main = [f.w.main.id];
    let agent =
        f.w.user("agent@example.test", &["telesales_agent"], &main)
            .await;
    let agent_id = agent.user_id(&f.w.app).await.as_uuid();
    let other =
        f.w.user("agent2@example.test", &["telesales_agent"], &main)
            .await;
    let today = parse_day(&f.today().await);

    // B promises 100.00 in 5 days and pays nothing; its invoice is then 61 days overdue.
    let (s, p) = promise(
        &f,
        &agent,
        "p-b",
        &b,
        json!({"amount": "100.00", "due_on": (today + Duration::days(5)).to_string()}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{p}");
    let (s, _) = Call::put(format!("{COLLECTIONS}/customers/{b}/assignee"))
        .token(&f.finance.token)
        .json(json!({"assignee_id": agent_id}))
        .send(&f.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);

    // The run 91 days on stamps the promise broken once (two runs, one stamp, one audit) and
    // warns about it besides holding B for the overdue invoice.
    let as_of = today + Duration::days(91);
    let b_id = CustomerId::from_uuid(b.parse().expect("uuid"));
    for _ in 0..2 {
        credit_rules::run(&dir, org, as_of, Some(b_id))
            .await
            .expect("run")
            .expect("settings");
    }
    let (stamped, audits): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM payment_promises WHERE id = $1::uuid AND broken_at IS NOT NULL),
                (SELECT count(*) FROM audit_events WHERE object_id = $1::uuid
                   AND action = 'finance.promise.broken' AND actor_label = 'service:credit-rules')",
    )
    .bind(id(&p))
    .fetch_one(&pool)
    .await
    .expect("stamp");
    assert_eq!((stamped, audits), (1, 1));
    let warnings: Value =
        sqlx::query_scalar("SELECT warnings FROM credit_rule_states WHERE customer_id = $1::uuid")
            .bind(&b)
            .fetch_one(&pool)
            .await
            .expect("state");
    assert_eq!(warnings[0]["rule"], "broken_promise", "{warnings}");
    assert_eq!(warnings[0]["key"], format!("promise:{}", id(&p)));
    assert_eq!(
        f.customer_row(&b).await["status_source"],
        "credit_rule",
        "held by the rules"
    );

    // My Tasks (on today's date, so the invoice is aged): the broken promise for the assignee
    // and finance, not another agent; the credit hold for finance and the head of the home
    // branch, not an agent; a write-off for the director, never its requester.
    age(&f, &b, 91).await;
    let ids = |v: &Value| -> Vec<String> {
        v["items"]
            .as_array()
            .expect("items")
            .iter()
            .map(|t| t["document_id"].as_str().expect("id").to_owned())
            .collect()
    };
    for (who, t, want) in [
        (&agent, "broken_promise", vec![b.clone()]),
        (&f.finance, "broken_promise", vec![b.clone()]),
        (&other, "broken_promise", vec![]),
        (&f.finance, "credit_hold", vec![b.clone()]),
        (&f.head, "credit_hold", vec![b.clone()]),
        (&agent, "credit_hold", vec![]),
    ] {
        let (s, v) = tasks(&f, who, t).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(ids(&v), want, "{t}: {v}");
    }
    let lines = f.open_lines(&b).await;
    let (s, wo) = f
        .post(
            &f.finance,
            "/api/v1/finance/write-offs",
            "wo-b",
            json!({"customer_id": b, "reason": "Shop closed",
                   "lines": [{"line_id": lines[0].0, "amount": "10.00"}]}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{wo}");
    let (_, dir_tasks) = tasks(&f, &f.director, "write_off").await;
    assert_eq!(ids(&dir_tasks), [id(&wo)]);
    assert_eq!(dir_tasks["items"][0]["self_created"], false);
    let (_, fin_tasks) = tasks(&f, &f.finance, "write_off").await;
    assert_eq!(fin_tasks["items"], json!([]), "finance does not approve");

    // Month end: an undecided write-off blocks the close of its month.
    let month = &f.today().await[..7];
    let (s, view) = get(&f, &f.finance, &format!("/api/v1/finance/periods/{month}")).await;
    assert_eq!(s, StatusCode::OK, "{view}");
    let check = view["checks"]
        .as_array()
        .expect("checks")
        .iter()
        .find(|c| c["key"] == "write_offs_decided")
        .expect("check")
        .clone();
    assert_eq!(
        (check["ok"].clone(), check["blocking"].clone()),
        (json!(false), json!(true))
    );

    // The credit profile: finance and the director; not an agent (BD-51).
    let path = format!("/api/v1/finance/receivables/customers/{b}/credit-profile");
    let (s, profile) = get(&f, &f.finance, &path).await;
    assert_eq!(s, StatusCode::OK, "{profile}");
    assert_eq!(profile["status"], "on_hold");
    assert!(profile["exposure"]["ageing"].is_object(), "{profile}");
    assert_eq!(profile["behaviour"]["terms_days"], 30);
    assert_eq!(profile["behaviour"]["invoices_due"], 1);
    assert_eq!(profile["behaviour"]["paid_late"], 1);
    assert_eq!(profile["behaviour"]["oldest_overdue"]["days"], 61);
    // Still open by today's date; the run dated 91 days on stamped it broken.
    assert_eq!(profile["behaviour"]["promise"]["status"], "open");
    assert!(profile["behaviour"]["promise"]["broken_at"].is_string());
    assert_eq!(profile["rules"]["holds"][0]["rule"], "overdue");
    assert_eq!(profile["suggestion"]["kind"], "not_enough_history");
    assert_eq!(profile["history"][0]["by"], "service:credit-rules");
    assert_eq!(profile["history"][0]["to_status"], "on_hold");
    let (s, _) = get(&f, &f.director, &path).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = get(&f, &agent, &path).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

/// Review fixes: money recorded before a promise does not keep it (finding 7); a promise
/// replaced after its date passed short is stamped broken by the replacement (8); the payment
/// record looks at the suggested limit's months, not a fixed 12 (2).
#[sqlx::test(migrations = "../../migrations")]
async fn promises_count_later_money_and_the_record_follows_the_setting(pool: PgPool) {
    use medina_application::ports::collections::CollectionsStore;

    let f = Floor::new(pool.clone()).await;
    let a = f.customer("Example Pharmacy").await;
    let b = f.customer("Second Pharmacy").await;
    invoiced(&f, &[&a, &b]).await;
    let org = f.w.org.id;
    let dir = PgDirectory::new(pool.clone());
    let today = parse_day(&f.today().await);

    // A pays 100.00 this morning, then promises 100.00: the promise is still open.
    let (s, paid) = f
        .post(
            &f.finance,
            "/api/v1/finance/payments",
            "pay-a",
            json!({"customer_id": a, "method": "cash", "amount": "100.00",
                   "date": today.to_string()}),
        )
        .await;
    assert_eq!(s, StatusCode::CREATED, "{paid}");
    let (s, first) = promise(
        &f,
        &f.finance,
        "p-a1",
        &a,
        json!({"amount": "100.00", "due_on": (today + Duration::days(5)).to_string()}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{first}");
    assert_eq!(first["status"], "open", "{first}");
    assert_eq!(first["paid"], "0.00", "{first}");

    // Its date passes short before the rules job runs (a fixture: time passing); a new
    // promise replaces it and stamps it broken, once, with an audit event.
    f.unguarded(
        "UPDATE payment_promises SET promised_on = promised_on - 10, due_on = due_on - 10
         WHERE id = $1",
        id(&first).parse().expect("uuid"),
    )
    .await;
    let (s, second) = promise(
        &f,
        &f.finance,
        "p-a2",
        &a,
        json!({"amount": "50.00", "due_on": (today + Duration::days(3)).to_string()}),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{second}");
    let (stamped, audits): (bool, i64) = sqlx::query_as(
        "SELECT (SELECT broken_at IS NOT NULL FROM payment_promises WHERE id = $1::uuid),
                (SELECT count(*) FROM audit_events WHERE object_id = $1::uuid
                   AND action = 'finance.promise.broken')",
    )
    .bind(id(&first))
    .fetch_one(&pool)
    .await
    .expect("stamp");
    assert_eq!((stamped, audits), (true, 1));

    // B's invoice, moved about 10 months back: six months look at nothing invoiced, twelve
    // see it with 9 months of history.
    let b_id = CustomerId::from_uuid(b.parse().expect("uuid"));
    let back = |days: i64| {
        format!(
            "UPDATE finance_entries SET entry_date = entry_date - {days},
                 year = extract(year FROM entry_date - {days})::int
             WHERE id IN (SELECT entry_id FROM finance_lines WHERE customer_id = $1)"
        )
    };
    f.unguarded(&back(300), b_id.as_uuid()).await;
    let six = dir
        .payment_behaviour(org, b_id, today, 6)
        .await
        .expect("six");
    assert_eq!(six.months_of_history, 6);
    assert!(six.invoiced.is_zero(), "{six:?}");
    let twelve = dir
        .payment_behaviour(org, b_id, today, 12)
        .await
        .expect("twelve");
    assert_eq!(twelve.months_of_history, 9);
    assert!(!twelve.invoiced.is_zero(), "{twelve:?}");
    // About two years back: 24 months count past 12, so a 20-month minimum can be met.
    f.unguarded(&back(400), b_id.as_uuid()).await;
    let long = dir
        .payment_behaviour(org, b_id, today, 24)
        .await
        .expect("long");
    assert!(long.months_of_history >= 22, "{long:?}");
    assert!(!long.invoiced.is_zero(), "{long:?}");
}
