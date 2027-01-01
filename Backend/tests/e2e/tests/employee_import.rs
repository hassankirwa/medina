//! Employee list import over HTTP (plan `four_imports_plan`, section 5): people invited from a
//! file with their role and branch, wide access confirmed first, nobody's access changed, and
//! an invited person signing in.
//!
//! Every person and email here is made up.

use axum::http::StatusCode;
use medina_e2e::*;
use serde_json::{Value, json};
use sqlx::PgPool;

struct Desk {
    w: World,
    admin: TestUser,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool).await;
        // The names a file uses; codes stay as they are.
        for (id, name) in [
            (w.main.id, "Nairobi"),
            (w.br_a.id, "Kakamega (dev)"),
            (w.br_b.id, "Mombasa"),
        ] {
            sqlx::query("UPDATE branches SET name = $2 WHERE id = $1")
                .bind(id.as_uuid())
                .bind(name)
                .execute(&w.pool)
                .await
                .expect("name");
        }
        Self {
            admin: w.admin("admin@example.test").await,
            w,
        }
    }

    async fn check_as(&self, user: &TestUser, csv: &str) -> (StatusCode, Value) {
        Call::post("/api/v1/employee-imports?file_name=employees.csv")
            .token(&user.token)
            .csv(csv.as_bytes())
            .send(&self.w.app)
            .await
    }

    async fn check(&self, csv: &str) -> Value {
        let (s, run) = self.check_as(&self.admin, csv).await;
        assert_eq!(s, StatusCode::CREATED, "{run}");
        run
    }

    async fn apply(&self, run: &Value, key: &str, confirm: &[u32]) -> (StatusCode, Value) {
        let id = run["id"].as_str().expect("id");
        Call::post(format!("/api/v1/employee-imports/{id}/apply"))
            .token(&self.admin.token)
            .idempotency(key)
            .json(json!({ "confirm_rows": confirm }))
            .send(&self.w.app)
            .await
    }

    async fn members(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM memberships WHERE organization_id = $1")
            .bind(self.w.org.id.as_uuid())
            .fetch_one(&self.w.pool)
            .await
            .expect("count")
    }

    async fn me(&self, email: &str) -> (StatusCode, Value) {
        Call::get("/api/v1/me")
            .token(&TestUser::new(email).token)
            .send(&self.w.app)
            .await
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

const HEADER: &str = "Full name,Email,Phone,Department,Job title,Branch,Role in the system,Joining the January training?,,Role (guide)\n";

#[sqlx::test(migrations = "../../migrations")]
async fn people_are_invited_from_a_file_and_sign_in(pool: PgPool) {
    let d = Desk::new(pool).await;
    d.w.user("old@example.test", &["telesales_agent"], &[d.w.br_a.id])
        .await;
    let before = d.members().await;
    let file = format!(
        "{HEADER}\
         EXAMPLE: Jane Example,jane@example.test,,Sales,Telesales,Nairobi,Telesales agent,Yes,,Telesales agent\n\
         Synthetic Agent,agent@example.test,0700 000 101,Sales,Telesales,Kakamega,Telesales agent,Yes,,Director\n\
         Synthetic Director,director@example.test,,Management,Director,All branches,Director,No,,\n\
         Changed Name,OLD@example.test,,,,All branches,System administrator,,,\n\
         Synthetic Cleaner,,,Other,Cleaner,Nairobi,Does not use the system,No,,\n\
         Synthetic Lost,lost@example.test,,,,BR-A,Sales clerk,,,\n\
         Synthetic Finance,finance@example.test,,,,Nairobi,Finance officer,,,\n\
         ,,,,,,,,,Head of branch\n"
    );
    let run = d.check(&file).await;
    assert_eq!(
        run["counts"],
        json!({"total": 7, "ok": 1, "duplicate": 2, "existing": 2, "error": 2,
               "created": null, "skipped": null}),
        "{run}"
    );
    assert_eq!(row(&run, 2)["errors"][0]["field"], "name");
    assert_eq!(row(&run, 4)["confirm"].as_array().expect("why").len(), 2);
    assert_eq!(row(&run, 6)["left_out"], "does not use the system");
    assert_eq!(row(&run, 7)["errors"][0]["field"], "branch");
    assert_eq!(d.members().await, before, "checking invites nobody");

    let (s, _) = d.apply(&run, "bad", &[3]).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

    // The director is confirmed, the finance officer is not.
    let (s, applied) = d.apply(&run, "apply-1", &[4]).await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    assert_eq!(applied["counts"]["created"], 2);
    assert_eq!(row(&applied, 8)["outcome"]["kind"], "skipped");
    assert_eq!(d.members().await, before + 2);

    // They sign in with that email: the role and branch are the file's, and no more.
    let (s, agent) = d.me("agent@example.test").await;
    assert_eq!(s, StatusCode::OK, "{agent}");
    assert_eq!(agent["display_name"], "Synthetic Agent");
    assert_eq!(agent["roles"], json!(["telesales_agent"]));
    assert_eq!(agent["all_branches"], false);
    assert_eq!(agent["branches"].as_array().expect("branches").len(), 1);
    assert_eq!(
        agent["branches"][0]["branch"]["id"],
        d.w.br_a.id.as_uuid().to_string()
    );
    let (_, director) = d.me("director@example.test").await;
    assert_eq!(director["roles"], json!(["director"]));
    assert_eq!(director["all_branches"], true);
    for email in [
        "finance@example.test",
        "lost@example.test",
        "jane@example.test",
    ] {
        let (s, _) = d.me(email).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{email}");
    }
    // Nobody's access is changed by a file.
    let (_, old) = d.me("old@example.test").await;
    assert_eq!(old["roles"], json!(["telesales_agent"]));
    assert_eq!(old["display_name"], "Test User");
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events
         WHERE action = 'identity.member.invited' AND changes ? 'import_run_id'",
    )
    .fetch_one(&d.w.pool)
    .await
    .expect("audit");
    assert_eq!(audited, 2);

    // Again, with the same key and a new one: the applied run, nobody more invited.
    for (key, confirm) in [("apply-1", &[4][..]), ("apply-2", &[])] {
        let (s, again) = d.apply(&run, key, confirm).await;
        assert_eq!(s, StatusCode::OK, "{again}");
        assert_eq!(again["counts"]["created"], 2);
    }
    let second = d.check(&file).await;
    let (s, refused) = d.apply(&second, "apply-3", &[]).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "FILE_ALREADY_IMPORTED");
    assert_eq!(d.members().await, before + 2);
    let (_, runs) = Call::get("/api/v1/employee-imports")
        .token(&d.admin.token)
        .send(&d.w.app)
        .await;
    assert_eq!(runs["items"].as_array().expect("items").len(), 2);
}

/// Every role the template offers exists in Medina.
#[sqlx::test(migrations = "../../migrations")]
async fn every_role_of_the_template_can_be_given(pool: PgPool) {
    let d = Desk::new(pool).await;
    let roles = [
        "Telesales agent",
        "Sales clerk",
        "Sales supervisor",
        "Procurement officer",
        "Receiving clerk",
        "Receiving verifier",
        "Warehouse operator",
        "Branch operator",
        "Head of branch",
        "Finance officer",
        "Director",
        "System administrator",
    ];
    let rows: String = roles
        .iter()
        .enumerate()
        .map(|(i, r)| format!("Synthetic Person {i},p{i}@example.test,,,,Mombasa,{r},,,\n"))
        .collect();
    let run = d.check(&format!("{HEADER}{rows}")).await;
    assert_eq!(run["counts"]["ok"], 9, "{run}");
    let (s, applied) = d.apply(&run, "apply", &[11, 12, 13]).await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    assert_eq!(applied["counts"]["created"], 12);
    for (i, name) in roles.iter().enumerate() {
        let given: String = sqlx::query_scalar(
            "SELECT r.name FROM users u JOIN memberships m ON m.user_id = u.id
             JOIN membership_roles mr ON mr.membership_id = m.id
             JOIN roles r ON r.code = mr.role_code WHERE u.email = $1",
        )
        .bind(format!("p{i}@example.test"))
        .fetch_one(&d.w.pool)
        .await
        .expect("role");
        assert_eq!(&given, name);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn files_applied_together_invite_a_person_once(pool: PgPool) {
    let d = Desk::new(pool).await;
    let before = d.members().await;
    let one = "Synthetic Same,same@example.test,,,,Mombasa,Sales clerk,,,\n";
    let a = d
        .check(&format!(
            "{HEADER}{one}Synthetic A,a@example.test,,,,Mombasa,Sales clerk,,,\n"
        ))
        .await;
    let b = d
        .check(&format!(
            "{HEADER}{one}Synthetic B,b@example.test,,,,Mombasa,Sales clerk,,,\n"
        ))
        .await;
    let ((sa, ra), (sb, rb)) = tokio::join!(d.apply(&a, "a", &[]), d.apply(&b, "b", &[]));
    assert_eq!((sa, sb), (StatusCode::OK, StatusCode::OK), "{ra} {rb}");
    assert_eq!(d.members().await, before + 3);
}

/// A failure part way leaves nobody invited, and the run can be applied again.
#[sqlx::test(migrations = "../../migrations")]
async fn a_failed_import_invites_nobody(pool: PgPool) {
    let d = Desk::new(pool).await;
    let before = d.members().await;
    let run = d
        .check(&format!(
            "{HEADER}Synthetic One,1@example.test,,,,Mombasa,Sales clerk,,,\n\
             Synthetic Two,2@example.test,,,,Mombasa,Sales clerk,,,\n"
        ))
        .await;
    sqlx::raw_sql(
        "CREATE FUNCTION fail_two() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN IF NEW.email = '2@example.test' THEN RAISE EXCEPTION 'test'; END IF; RETURN NEW; END $$;
         CREATE TRIGGER fail_two BEFORE INSERT ON users FOR EACH ROW EXECUTE FUNCTION fail_two();",
    )
    .execute(&d.w.pool)
    .await
    .expect("trigger");
    let (s, _) = d.apply(&run, "apply", &[]).await;
    assert_eq!(s, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(d.members().await, before);
    sqlx::raw_sql("DROP TRIGGER fail_two ON users")
        .execute(&d.w.pool)
        .await
        .expect("drop");
    let (s, applied) = d.apply(&run, "apply", &[]).await;
    assert_eq!(s, StatusCode::OK, "{applied}");
    assert_eq!(d.members().await, before + 2);
}

/// Whoever may not invite one person may not invite a file of them, nor read one.
#[sqlx::test(migrations = "../../migrations")]
async fn only_those_who_invite_may_import(pool: PgPool) {
    let d = Desk::new(pool).await;
    let file = format!("{HEADER}Synthetic One,1@example.test,,,,Mombasa,Sales clerk,,,\n");
    let run = d.check(&file).await;
    let id = run["id"].as_str().expect("id");
    // Both import permissions, and reading users, are not enough.
    let head =
        d.w.user(
            "head@example.test",
            &["branch_manager", "director"],
            &[d.w.br_a.id],
        )
        .await;
    let (s, _) = d.check_as(&head, &file).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    for path in [
        "/api/v1/employee-imports".to_string(),
        "/api/v1/employee-imports/template".to_string(),
        format!("/api/v1/employee-imports/{id}"),
    ] {
        let (s, _) = Call::get(&path).token(&head.token).send(&d.w.app).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{path}");
    }
    let (s, _) = Call::post(format!("/api/v1/employee-imports/{id}/apply"))
        .token(&head.token)
        .idempotency("head")
        .json(json!({}))
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::FORBIDDEN);

    // One kind of run is not another's.
    let (s, _) = Call::get(format!("/api/v1/supplier-imports/{id}"))
        .token(&head.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Another organization's administrator does not see it.
    let other =
        d.w.user_in(&d.w.other_org, "other@example.test", &["system_admin"], &[])
            .await;
    let (s, _) = Call::get(format!("/api/v1/employee-imports/{id}"))
        .token(&other.token)
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}
