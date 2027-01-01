//! Supplier list import over HTTP (plan `four_imports_plan`, section 4): a checked file with
//! ok rows, errors, possible duplicates and suppliers already in Medina; applying it once;
//! codes given to rows without one; who may check and apply.
//!
//! Every supplier, code and phone number here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

struct Desk {
    w: World,
    /// procurement_officer: keeps suppliers and checks files.
    buyer: TestUser,
    /// branch_manager: applies them.
    head: TestUser,
    /// telesales_agent: neither.
    agent: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        let main = [w.main.id];
        Self {
            buyer: w
                .user("buyer@example.test", &["procurement_officer"], &main)
                .await,
            head: w
                .user("head@example.test", &["branch_manager"], &main)
                .await,
            agent: w
                .user("agent@example.test", &["telesales_agent"], &main)
                .await,
            w,
        }
    }

    async fn check_as(&self, user: &TestUser, csv: &str) -> (StatusCode, Value) {
        Call::post("/api/v1/supplier-imports?file_name=suppliers.csv")
            .token(&user.token)
            .csv(csv.as_bytes())
            .send(&self.w.app)
            .await
    }

    /// Checks a file as the buyer and returns the run.
    async fn check(&self, csv: &str) -> Value {
        let (s, run) = self.check_as(&self.buyer, csv).await;
        assert_eq!(s, StatusCode::CREATED, "{run}");
        run
    }

    async fn apply(&self, run: &Value, key: &str, confirm: &[u32]) -> (StatusCode, Value) {
        let id = run["id"].as_str().expect("id");
        Call::post(format!("/api/v1/supplier-imports/{id}/apply"))
            .token(&self.head.token)
            .idempotency(key)
            .json(json!({ "confirm_rows": confirm }))
            .send(&self.w.app)
            .await
    }

    async fn add(&self, code: &str, name: &str) {
        let (s, body) = Call::post("/api/v1/suppliers")
            .token(&self.buyer.token)
            .idempotency(&format!("add-{code}"))
            .json(json!({"code": code, "name": name, "synthetic": true}))
            .send(&self.w.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{body}");
    }

    async fn count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM suppliers")
            .fetch_one(&self.w.pool)
            .await
            .expect("count")
    }
}

fn row(run: &Value, n: u64) -> &Value {
    run["rows"]
        .as_array()
        .expect("rows")
        .iter()
        .find(|r| r["row"] == n)
        .expect("row")
}

const HEADER: &str = "Supplier code,Supplier name,Contact person,Contact's job,Phone,Email,Days to pay,Still buying from them?\n";

#[sqlx::test(migrations = "../../migrations")]
async fn a_file_is_checked_then_applied_once(pool: PgPool) {
    let d = Desk::new(pool).await;
    d.add("SYN-OLD", "Synthetic Old Supplier").await;
    d.add("SYN-NAME", "Synthetic Twin Ltd").await;
    let file = format!(
        "{HEADER}\
         EXAMPLE,Example Supplier Ltd,John Example,Sales representative,0700 000 003,orders@example.test,90,Yes\n\
         syn-1,Synthetic One,A Person,Rep,0700 000 101; 0700 000 102,one@example.test,90 days,Yes\n\
         ,Synthetic Two,,,,,,No\n\
         SYN-OLD,Renamed In The File,,,,,30,Yes\n\
         SYN-4,Synthetic Twin,,,,,,\n\
         SYN-5,Synthetic One Limited,,,,,,\n\
         SYN-6,Synthetic Six,,,,,soon,\n"
    );
    let run = d.check(&file).await;
    assert_eq!(
        run["counts"],
        json!({"total": 7, "ok": 2, "duplicate": 2, "existing": 1, "error": 2,
               "created": null, "skipped": null})
    );
    assert_eq!(row(&run, 2)["errors"][0]["field"], "code");
    assert_eq!(row(&run, 5)["existing"]["code"], "SYN-OLD");
    assert_eq!(row(&run, 6)["candidates"][0]["code"], "SYN-NAME");
    assert_eq!(row(&run, 7)["same_as_row"], 3);
    assert_eq!(row(&run, 8)["errors"][0]["field"], "payment_terms_days");
    assert_eq!(d.count().await, 2, "checking creates nothing");

    // Confirming a row that is not a possible duplicate is refused.
    let (s, _) = d.apply(&run, "bad", &[3]).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // Row 7 is confirmed as a different supplier; row 6 is not.
    let (s, applied) = d.apply(&run, "apply-1", &[7]).await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    assert_eq!(applied["status"], "applied");
    assert_eq!(applied["counts"]["created"], 3);
    assert_eq!(applied["counts"]["skipped"], 4);
    assert_eq!(row(&applied, 4)["outcome"]["supplier_code"], "SUP-0001");
    for n in [2, 5, 6, 8] {
        assert_eq!(row(&applied, n)["outcome"]["kind"], "skipped", "row {n}");
    }

    // What was created, as the suppliers page reads it: real, with its contacts and terms.
    let id = row(&applied, 3)["outcome"]["supplier_id"]
        .as_str()
        .expect("id");
    let (s, one) = Call::get(format!("/api/v1/suppliers/{id}"))
        .token(&d.buyer.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(one["code"], "SYN-1");
    assert_eq!(one["payment_terms_days"], 90);
    assert_eq!(one["synthetic"], false);
    assert_eq!(one["active"], true);
    assert_eq!(one["contacts"].as_array().expect("contacts").len(), 2);
    let id = row(&applied, 4)["outcome"]["supplier_id"]
        .as_str()
        .expect("id");
    let (_, two) = Call::get(format!("/api/v1/suppliers/{id}"))
        .token(&d.buyer.token)
        .send(&d.w.app)
        .await;
    assert_eq!(two["active"], false);
    assert_eq!(two["payment_terms_days"], Value::Null);
    // The supplier already in Medina is untouched.
    let name: String = sqlx::query_scalar("SELECT name FROM suppliers WHERE code = 'SYN-OLD'")
        .fetch_one(&d.w.pool)
        .await
        .expect("name");
    assert_eq!(name, "Synthetic Old Supplier");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events
         WHERE action = 'procurement.supplier.created' AND changes ? 'import_run_id'",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("audit");
    assert_eq!(audited, 3);

    // The same key again, then a new key: the same applied run, nothing more created.
    for key in ["apply-1", "apply-2"] {
        let confirm: &[u32] = if key == "apply-1" { &[7] } else { &[] };
        let (s, again) = d.apply(&run, key, confirm).await;
        assert_eq!(s, StatusCode::OK, "{again}");
        assert_eq!(again["counts"]["created"], 3);
    }
    assert_eq!(d.count().await, 5);

    // The same file checked again cannot be applied.
    let second = d.check(&file).await;
    assert_eq!(row(&second, 3)["status"], "existing");
    let (s, refused) = d.apply(&second, "apply-3", &[]).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "FILE_ALREADY_IMPORTED");

    let (s, runs) = Call::get("/api/v1/supplier-imports")
        .token(&d.head.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(runs["items"].as_array().expect("items").len(), 2);
    assert_eq!(runs["items"][1]["status"], "applied");
}

#[sqlx::test(migrations = "../../migrations")]
async fn given_codes_never_take_one_the_file_or_medina_uses(pool: PgPool) {
    let d = Desk::new(pool).await;
    d.add("SUP-0007", "Synthetic Seven").await;
    // The row without a code comes first; SUP-0008 is used further down.
    let run = d
        .check(&format!(
            "{HEADER},Synthetic A,,,,,,\nSUP-0008,Synthetic B,,,,,,\n,Synthetic C,,,,,,\n"
        ))
        .await;
    let (s, applied) = d.apply(&run, "apply", &[]).await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    let codes: Vec<_> = [2, 3, 4]
        .iter()
        .map(|n| {
            row(&applied, *n)["outcome"]["supplier_code"]
                .as_str()
                .expect("code")
        })
        .collect();
    assert_eq!(codes, ["SUP-0009", "SUP-0008", "SUP-0010"]);
}

/// Two different files with the same supplier, applied at the same moment.
#[sqlx::test(migrations = "../../migrations")]
async fn files_applied_together_do_not_double_a_supplier(pool: PgPool) {
    let d = Desk::new(pool).await;
    let a = d
        .check(&format!(
            "{HEADER},Synthetic Same,,,,,,\n,Synthetic A,,,,,,\n"
        ))
        .await;
    let b = d
        .check(&format!(
            "{HEADER},Synthetic Same,,,,,,\n,Synthetic B,,,,,,\n"
        ))
        .await;
    let ((sa, ra), (sb, rb)) = tokio::join!(d.apply(&a, "a", &[]), d.apply(&b, "b", &[]));
    assert_eq!((sa, sb), (StatusCode::OK, StatusCode::OK), "{ra} {rb}");
    assert_eq!(d.count().await, 3);
    let codes: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM suppliers WHERE code IN ('SUP-0001', 'SUP-0002', 'SUP-0003')",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("codes");
    assert_eq!(codes, 3);
}

/// A failure part way leaves nothing behind, and the run can be applied again.
#[sqlx::test(migrations = "../../migrations")]
async fn a_failed_import_creates_nothing(pool: PgPool) {
    let d = Desk::new(pool).await;
    let run = d
        .check(&format!(
            "{HEADER}SYN-1,Synthetic One,,,,,,\nSYN-2,Synthetic Two,,,,,,\n"
        ))
        .await;
    sqlx::raw_sql(
        "CREATE FUNCTION fail_syn_2() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN IF NEW.code = 'SYN-2' THEN RAISE EXCEPTION 'test'; END IF; RETURN NEW; END $$;
         CREATE TRIGGER fail_syn_2 BEFORE INSERT ON suppliers
             FOR EACH ROW EXECUTE FUNCTION fail_syn_2();",
    )
    .execute(&d.w.pool)
    .await
    .expect("trigger");
    let (s, _) = d.apply(&run, "apply", &[]).await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(d.count().await, 0);

    sqlx::raw_sql("DROP TRIGGER fail_syn_2 ON suppliers")
        .execute(&d.w.pool)
        .await
        .expect("drop");
    let (s, applied) = d.apply(&run, "apply", &[]).await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    assert_eq!(d.count().await, 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn who_may_check_and_apply(pool: PgPool) {
    let d = Desk::new(pool).await;
    let file = format!("{HEADER}SYN-1,Synthetic One,,,,,,\n");
    let (s, _) = d.check_as(&d.agent, &file).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    for path in [
        "/api/v1/supplier-imports",
        "/api/v1/supplier-imports/template",
    ] {
        let (s, _) = Call::get(path).token(&d.agent.token).send(&d.w.app).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{path}");
    }
    let (s, _, bytes) = Call::get("/api/v1/supplier-imports/template")
        .token(&d.buyer.token)
        .send_raw(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        String::from_utf8(bytes)
            .expect("utf-8")
            .starts_with("Supplier code,Supplier name,")
    );

    // The buyer checks but does not apply.
    let run = d.check(&file).await;
    let id = run["id"].as_str().expect("id");
    let (s, _) = Call::post(format!("/api/v1/supplier-imports/{id}/apply"))
        .token(&d.buyer.token)
        .idempotency("buyer-apply")
        .json(json!({}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(d.count().await, 0);

    let (s, err) = d
        .check_as(&d.buyer, "Supplier code,Phone\nSYN-1,0700000001\n")
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(err["details"]["fields"][0]["field"], "columns.name");
}
