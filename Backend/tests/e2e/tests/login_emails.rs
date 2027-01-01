//! Invitation and password-reset emails, from the API through the worker to a stand-in for
//! Keycloak's user administration that answers as Keycloak 26.8 does.
//!
//! Every person and email here is made up.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Form, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use medina_application::jobs::{JobRunner, RunnerConfig, TickOutcome};
use medina_application::login_emails::LoginEmailHandler;
use medina_e2e::*;
use medina_infrastructure::config::KeycloakAdminConfig;
use medina_infrastructure::keycloak::KeycloakAdmin;
use medina_infrastructure::postgres::PgDirectory;
use medina_infrastructure::postgres::jobs::PgJobQueue;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::HashMap;

const SECRET: &str = "synthetic-secret";

#[derive(Default)]
struct Realm {
    logins: Vec<Value>,
    /// `(login id, actions, query)` of each email asked for.
    emails: Vec<(String, Value, HashMap<String, String>)>,
    mail_down: bool,
}

type Shared = Arc<Mutex<Realm>>;
type Answer = (StatusCode, Json<Value>);

fn answer(status: u16, body: Value) -> Answer {
    (StatusCode::from_u16(status).expect("status"), Json(body))
}

fn signed_in(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .is_some_and(|v| v == "Bearer service-token")
}

async fn token(Form(form): Form<HashMap<String, String>>) -> Answer {
    if form.get("grant_type").map(String::as_str) == Some("client_credentials")
        && form.get("client_id").map(String::as_str) == Some("medina-user-admin")
        && form.get("client_secret").map(String::as_str) == Some(SECRET)
    {
        answer(200, json!({"access_token": "service-token"}))
    } else {
        answer(401, json!({"error": "unauthorized_client"}))
    }
}

async fn find(
    State(realm): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Answer {
    assert!(signed_in(&headers));
    assert_eq!(q["exact"], "true");
    let realm = realm.lock().expect("lock");
    let found: Vec<&Value> = realm
        .logins
        .iter()
        .filter(|l| l["email"].as_str() == Some(&q["email"].to_lowercase()))
        .collect();
    answer(200, json!(found))
}

async fn create(
    State(realm): State<Shared>,
    headers: HeaderMap,
    Json(mut login): Json<Value>,
) -> Answer {
    assert!(signed_in(&headers));
    for name in ["firstName", "lastName"] {
        if login[name].as_str().is_some_and(|n| n.contains(['(', ')'])) {
            return answer(
                400,
                json!({"errorMessage": "error-person-name-invalid-character"}),
            );
        }
    }
    let mut realm = realm.lock().expect("lock");
    let email = login["email"].as_str().expect("email").to_lowercase();
    login["email"] = json!(email);
    login["id"] = json!(format!("login-{}", realm.logins.len() + 1));
    realm.logins.push(login);
    answer(201, json!({}))
}

async fn one(State(realm): State<Shared>, Path(id): Path<String>) -> Answer {
    let realm = realm.lock().expect("lock");
    match realm.logins.iter().find(|l| l["id"] == json!(id)) {
        Some(login) => answer(200, login.clone()),
        None => answer(404, json!({"error": "User not found"})),
    }
}

async fn email(
    State(realm): State<Shared>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    Json(actions): Json<Value>,
) -> Answer {
    assert!(signed_in(&headers));
    let mut realm = realm.lock().expect("lock");
    if realm.mail_down {
        return answer(
            500,
            json!({"errorMessage": "Failed to send execute actions email"}),
        );
    }
    realm.emails.push((id, actions, q));
    answer(204, json!(null))
}

struct Desk {
    w: World,
    app: Router,
    admin: TestUser,
    realm: Shared,
    url: String,
}

impl Desk {
    async fn new(pool: PgPool) -> Self {
        let w = World::new(pool.clone()).await;
        let realm = Shared::default();
        let keycloak = Router::new()
            .route("/realms/medina/protocol/openid-connect/token", post(token))
            .route("/admin/realms/medina/users", get(find).post(create))
            .route("/admin/realms/medina/users/{id}", get(one))
            .route(
                "/admin/realms/medina/users/{id}/execute-actions-email",
                put(email),
            )
            .with_state(realm.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        tokio::spawn(async move { axum::serve(listener, keycloak).await.expect("serve") });
        Self {
            admin: w.admin("admin@example.test").await,
            app: app_with_login_emails(pool),
            w,
            realm,
            url,
        }
    }

    async fn invite(&self, email: &str, name: &str) -> Value {
        let (s, member) = Call::post("/api/v1/users")
            .token(&self.admin.token)
            .idempotency(&format!("invite-{email}"))
            .json(json!({
                "email": email, "display_name": name, "roles": ["telesales_agent"],
                "branch_ids": [self.w.br_a.id.as_uuid()],
            }))
            .send(&self.app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{member}");
        member
    }

    async fn ask_as(&self, user: &TestUser, id: &str, key: &str) -> (StatusCode, Value) {
        Call::post(format!("/api/v1/users/{id}/login-email"))
            .token(&user.token)
            .idempotency(key)
            .send(&self.app)
            .await
    }

    async fn ask(&self, id: &str, key: &str) -> (StatusCode, Value) {
        self.ask_as(&self.admin, id, key).await
    }

    async fn login_email(&self, id: &str) -> Value {
        let (s, member) = Call::get(format!("/api/v1/users/{id}"))
            .token(&self.admin.token)
            .send(&self.app)
            .await;
        assert_eq!(s, StatusCode::OK, "{member}");
        member["login_email"].clone()
    }

    /// One turn of the worker, with every waiting retry due now.
    async fn tick(&self, secret: Option<&str>) -> TickOutcome {
        sqlx::query("UPDATE jobs SET run_after = now() WHERE status = 'queued'")
            .execute(&self.w.pool)
            .await
            .expect("due");
        let keycloak = secret.map(|secret| {
            KeycloakAdmin::new(KeycloakAdminConfig {
                url: self.url.clone(),
                realm: "medina".into(),
                client_id: "medina-user-admin".into(),
                client_secret: secret.into(),
                web_app_url: "http://localhost:5173/".into(),
            })
            .expect("client")
        });
        JobRunner::new(
            PgJobQueue::new(self.w.pool.clone()),
            RunnerConfig {
                worker_id: "e2e-worker".into(),
                lease: Duration::from_secs(60),
                heartbeat: Duration::from_secs(20),
                retry: Default::default(),
            },
        )
        .register(LoginEmailHandler::new(
            PgDirectory::new(self.w.pool.clone()),
            keycloak,
        ))
        .tick()
        .await
        .expect("queue")
    }

    async fn deliver(&self) {
        let outcome = self.tick(Some(SECRET)).await;
        assert!(matches!(outcome, TickOutcome::Succeeded(_)), "{outcome:?}");
    }

    async fn audited(&self, action: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action = $1")
            .bind(action)
            .fetch_one(&self.w.pool)
            .await
            .expect("count")
    }
}

fn id(member: &Value) -> &str {
    member["user_id"].as_str().expect("id")
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_invited_person_is_emailed_a_link_and_signs_in(pool: PgPool) {
    let d = Desk::new(pool).await;
    let member = d
        .invite("Clerk@example.test", "Synthetic Clerk (demo)")
        .await;
    assert_eq!(member["login_email"]["purpose"], "invitation");
    assert_eq!(member["login_email"]["status"], "pending");

    d.deliver().await;
    assert_eq!(d.login_email(id(&member)).await["status"], "sent");
    {
        let realm = d.realm.lock().expect("lock");
        assert_eq!(realm.logins.len(), 1);
        let login = &realm.logins[0];
        assert_eq!(login["firstName"], "Synthetic");
        assert_eq!(login["lastName"], "Clerk demo");
        assert_eq!(login["emailVerified"], false);
        assert!(login.get("credentials").is_none(), "no password is made up");
        let (to, actions, query) = &realm.emails[0];
        assert_eq!(to, "login-1");
        assert_eq!(*actions, json!(["VERIFY_EMAIL", "UPDATE_PASSWORD"]));
        assert_eq!(query["lifespan"], "259200");
        assert_eq!(query["redirect_uri"], "http://localhost:5173/");
    }

    // A second link uses the same login.
    let (s, again) = d.ask(id(&member), "again").await;
    assert_eq!(s, StatusCode::ACCEPTED, "{again}");
    assert_eq!(again["login_email"]["purpose"], "invitation");
    d.deliver().await;
    {
        let realm = d.realm.lock().expect("lock");
        assert_eq!((realm.logins.len(), realm.emails.len()), (1, 2));
    }
    assert_eq!(d.audited("identity.login_email.requested").await, 2);
    assert_eq!(d.audited("identity.login_email.sent").await, 2);

    let clerk = TestUser::new("clerk@example.test");
    clerk.user_id(&d.app).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn someone_who_signs_in_gets_a_reset_for_their_own_login(pool: PgPool) {
    let d = Desk::new(pool).await;
    let agent =
        d.w.user("agent@example.test", &["telesales_agent"], &[d.w.br_a.id])
            .await;
    let user = agent.user_id(&d.app).await.to_string();
    assert_eq!(
        d.login_email(&user).await,
        Value::Null,
        "the CLI emails nobody"
    );
    let login = |email: &str, enabled: bool| {
        d.realm.lock().expect("lock").logins =
            vec![json!({"id": agent.subject, "email": email, "enabled": enabled})];
    };

    login("agent@example.test", true);
    let (s, member) = d.ask(&user, "reset-1").await;
    assert_eq!(s, StatusCode::ACCEPTED, "{member}");
    assert_eq!(member["login_email"]["purpose"], "password_reset");
    // The same press again is the same email; a new one waits for it.
    let (s, _) = d.ask(&user, "reset-1").await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let (s, refused) = d.ask(&user, "reset-2").await;
    assert_eq!(s, StatusCode::CONFLICT, "{refused}");
    d.deliver().await;
    {
        let realm = d.realm.lock().expect("lock");
        let (to, actions, query) = &realm.emails[0];
        assert_eq!((to, realm.emails.len()), (&agent.subject, 1));
        assert_eq!(*actions, json!(["UPDATE_PASSWORD"]));
        assert_eq!(query["lifespan"], "86400");
    }

    // Never to an address Medina does not show, nor to a login that is switched off.
    for (key, email, enabled, why) in [
        ("moved", "elsewhere@example.test", true, "different email"),
        ("off", "agent@example.test", false, "switched off"),
    ] {
        login(email, enabled);
        let (s, _) = d.ask(&user, key).await;
        assert_eq!(s, StatusCode::ACCEPTED);
        let outcome = d.tick(Some(SECRET)).await;
        assert!(
            matches!(outcome, TickOutcome::DeadLettered(_)),
            "{outcome:?}"
        );
        let email = d.login_email(&user).await;
        assert!(
            email["error"].as_str().expect("why").contains(why),
            "{email}"
        );
    }
    assert_eq!(d.realm.lock().expect("lock").emails.len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn a_failed_email_is_retried_then_shown_and_can_be_sent_again(pool: PgPool) {
    let d = Desk::new(pool).await;
    d.realm.lock().expect("lock").mail_down = true;
    let member = d.invite("clerk@example.test", "Synthetic Clerk").await;
    for _ in 0..4 {
        let outcome = d.tick(Some(SECRET)).await;
        assert!(matches!(outcome, TickOutcome::Retried(_)), "{outcome:?}");
        assert_eq!(d.login_email(id(&member)).await["status"], "pending");
    }
    let outcome = d.tick(Some(SECRET)).await;
    assert!(
        matches!(outcome, TickOutcome::DeadLettered(_)),
        "{outcome:?}"
    );
    let email = d.login_email(id(&member)).await;
    assert_eq!(email["status"], "failed");
    assert!(
        email["error"]
            .as_str()
            .expect("why")
            .contains("mail settings"),
        "{email}"
    );
    assert_eq!(d.audited("identity.login_email.failed").await, 1);

    // A wrong secret, or no Keycloak at all, fails at once rather than waiting for ever.
    for (key, secret, why) in [
        ("secret", Some("wrong"), "KEYCLOAK_CLIENT_SECRET"),
        ("none", None, "not set up"),
    ] {
        let (s, _) = d.ask(id(&member), key).await;
        assert_eq!(s, StatusCode::ACCEPTED);
        let outcome = d.tick(secret).await;
        assert!(
            matches!(outcome, TickOutcome::DeadLettered(_)),
            "{outcome:?}"
        );
        let email = d.login_email(id(&member)).await;
        assert!(
            email["error"].as_str().expect("why").contains(why),
            "{email}"
        );
    }

    d.realm.lock().expect("lock").mail_down = false;
    let (s, _) = d.ask(id(&member), "works").await;
    assert_eq!(s, StatusCode::ACCEPTED);
    d.deliver().await;
    assert_eq!(d.login_email(id(&member)).await["status"], "sent");
    assert_eq!(d.realm.lock().expect("lock").logins.len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn only_user_managers_ask_and_only_for_people_with_access(pool: PgPool) {
    let d = Desk::new(pool).await;
    let member = d.invite("clerk@example.test", "Synthetic Clerk").await;
    let director =
        d.w.user("director@example.test", &["director"], &[d.w.br_a.id])
            .await;
    let (s, _) = d.ask_as(&director, id(&member), "no").await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let stranger =
        d.w.user_in(
            &d.w.other_org,
            "stranger@example.test",
            &["telesales_agent"],
            &[d.w.other_branch.id],
        )
        .await;
    let stranger = stranger.user_id(&d.app).await.to_string();
    let (s, _) = d.ask(&stranger, "other").await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // Suspended before the worker got to it: the queued email does not go out.
    let (s, body) = Call::post(format!("/api/v1/users/{}/suspend", id(&member)))
        .token(&d.admin.token)
        .idempotency("suspend")
        .json(json!({"expected_version": member["version"], "reason": "test"}))
        .send(&d.app)
        .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let outcome = d.tick(Some(SECRET)).await;
    assert!(
        matches!(outcome, TickOutcome::DeadLettered(_)),
        "{outcome:?}"
    );
    assert!(d.realm.lock().expect("lock").logins.is_empty());
    let (s, body) = d.ask(id(&member), "suspended").await;
    assert_eq!(s, StatusCode::CONFLICT, "{body}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn an_import_emails_everyone_it_invites_only_where_it_is_set_up(pool: PgPool) {
    let d = Desk::new(pool).await;
    sqlx::query("UPDATE branches SET name = 'Kakamega' WHERE id = $1")
        .bind(d.w.br_a.id.as_uuid())
        .execute(&d.w.pool)
        .await
        .expect("name");
    let import = async |app: &Router, n: u8| {
        let file = format!(
            "Full name,Email,Branch,Role in the system\n\
             Synthetic One,one{n}@example.test,Kakamega,Telesales agent\n\
             Synthetic Two,two{n}@example.test,Kakamega,Sales clerk\n"
        )
        // Names repeat between the two files: keep them apart.
        .replace("Synthetic", if n == 1 { "First" } else { "Second" });
        let (s, run) = Call::post("/api/v1/employee-imports?file_name=people.csv")
            .token(&d.admin.token)
            .csv(file.as_bytes())
            .send(app)
            .await;
        assert_eq!(s, StatusCode::CREATED, "{run}");
        let (s, done) = Call::post(format!(
            "/api/v1/employee-imports/{}/apply",
            run["id"].as_str().expect("id")
        ))
        .token(&d.admin.token)
        .idempotency(&format!("apply-{n}"))
        .json(json!({"confirm_rows": []}))
        .send(app)
        .await;
        assert_eq!(s, StatusCode::OK, "{done}");
        assert_eq!(done["counts"]["created"], 2, "{done}");
    };

    // Not set up: people are invited, nobody is emailed, and the button says why.
    import(&d.w.app, 1).await;
    assert_eq!(d.audited("identity.login_email.requested").await, 0);
    let (_, page) = Call::get("/api/v1/users")
        .token(&d.admin.token)
        .send(&d.w.app)
        .await;
    assert_eq!(page["login_emails_enabled"], false);
    let someone = page["items"][1]["user_id"].as_str().expect("id").to_owned();
    let (s, body) = Call::post(format!("/api/v1/users/{someone}/login-email"))
        .token(&d.admin.token)
        .idempotency("off")
        .send(&d.w.app)
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(body["code"], "LOGIN_EMAIL_NOT_SET_UP", "{body}");

    import(&d.app, 2).await;
    d.deliver().await;
    d.deliver().await;
    assert_eq!(d.realm.lock().expect("lock").emails.len(), 2);
    let (_, page) = Call::get("/api/v1/users")
        .token(&d.admin.token)
        .send(&d.app)
        .await;
    assert_eq!(page["login_emails_enabled"], true);
}
