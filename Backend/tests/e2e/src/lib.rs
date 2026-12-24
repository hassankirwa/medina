//! Shared helpers for database-backed end-to-end tests.
//!
//! Tests use `#[sqlx::test]`, which creates an isolated database per test from
//! `DATABASE_URL`. Tests fail (they are never skipped) when it is not set.
//!
//! Access tokens are signed with a test-only RSA key (`tests/fixtures/jwt`) and checked by
//! the production verifier. There is no authentication bypass in test builds.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, Response, StatusCode};
use http_body_util::BodyExt;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header};
use medina_api::{AppState, router};
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::members::{self, AccessInput};
use medina_application::imports::ImportStepHandler;
use medina_application::jobs::{JobRunner, RunnerConfig, TickOutcome};
use medina_application::organization;
use medina_application::ports::mail::{
    DisabledMailer, MailError, Mailer, OutgoingEmail, SendFuture, SentEmail,
};
use medina_application::ports::store::{Branch, Organization, OrganizationStore};
use medina_domain::organization::{BranchKind, Code};
use medina_domain::shared::ids::{BranchId, UserId};
use medina_infrastructure::config::AuthConfig;
use medina_infrastructure::oidc::JwtVerifier;
use medina_infrastructure::postgres::PgDirectory;
use medina_infrastructure::postgres::jobs::PgJobQueue;
use medina_infrastructure::postgres::readiness::PgReadiness;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

pub const ISSUER: &str = "https://idp.test/realms/medina";
pub const AUDIENCE: &str = "medina-api";
pub const KID: &str = "test-key-1";

const PRIVATE_KEY: &[u8] = include_bytes!("../../fixtures/jwt/TEST_ONLY_rs256_private.pem");
const PUBLIC_KEY: &[u8] = include_bytes!("../../fixtures/jwt/TEST_ONLY_rs256_public.pem");
pub const UNTRUSTED_PRIVATE_KEY: &[u8] =
    include_bytes!("../../fixtures/jwt/TEST_ONLY_untrusted_private.pem");

pub fn auth_config() -> AuthConfig {
    AuthConfig {
        issuer: ISSUER.into(),
        audience: AUDIENCE.into(),
        jwks_url: format!("{ISSUER}/protocol/openid-connect/certs"),
        leeway: Duration::from_secs(5),
    }
}

pub fn verifier() -> JwtVerifier {
    let key = DecodingKey::from_rsa_pem(PUBLIC_KEY).expect("test public key");
    JwtVerifier::with_static_keys(&auth_config(), vec![(KID.into(), Algorithm::RS256, key)])
}

pub fn app(pool: PgPool) -> Router {
    app_with_timeout(pool, Duration::from_secs(10))
}

/// The app with another request timeout (the rehearsal uses the production default).
/// Email is disabled.
pub fn app_with_timeout(pool: PgPool, request_timeout: Duration) -> Router {
    build(pool, request_timeout, Arc::new(DisabledMailer))
}

/// The app sending email through `mailer` (a [`CaptureMailer`] in tests).
pub fn app_with_mailer(pool: PgPool, mailer: Arc<dyn Mailer>) -> Router {
    build(pool, Duration::from_secs(10), mailer)
}

fn build(pool: PgPool, request_timeout: Duration, mailer: Arc<dyn Mailer>) -> Router {
    router(
        AppState {
            readiness: PgReadiness::new(pool.clone()),
            verifier: verifier(),
            directory: PgDirectory::new(pool),
            mailer,
        },
        request_timeout,
    )
}

/// Keeps every email instead of sending it; fails each send with a reason once told to.
#[derive(Default)]
pub struct CaptureMailer {
    sent: Mutex<Vec<OutgoingEmail>>,
    failure: Mutex<Option<String>>,
}

impl CaptureMailer {
    /// What was sent so far.
    pub fn sent(&self) -> Vec<OutgoingEmail> {
        self.sent.lock().expect("lock").clone()
    }

    /// From now on, every send fails as the mail server would, with `reason`.
    pub fn fail_with(&self, reason: &str) {
        *self.failure.lock().expect("lock") = Some(reason.to_owned());
    }
}

impl Mailer for CaptureMailer {
    fn sender(&self) -> Option<String> {
        Some("Medina Test <no-reply@medina.test>".into())
    }

    fn send<'a>(&'a self, email: &'a OutgoingEmail) -> SendFuture<'a> {
        Box::pin(async move {
            if let Some(reason) = self.failure.lock().expect("lock").clone() {
                return Err(MailError::Failed(reason));
            }
            let mut sent = self.sent.lock().expect("lock");
            sent.push(email.clone());
            Ok(SentEmail {
                message_id: format!("<{}@medina.test>", sent.len()),
            })
        })
    }
}

pub fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

/// Claims shaped like a Keycloak access token. Modify fields to test rejections.
pub fn claims(subject: &str, email: &str) -> Value {
    let now = now();
    json!({
        "iss": ISSUER,
        "aud": [AUDIENCE, "account"],
        "sub": subject,
        "typ": "Bearer",
        "azp": "medina-web",
        "iat": now,
        "exp": now + 300,
        "sid": format!("sid-{subject}"),
        "email": email,
        "email_verified": true,
        "name": "Test User",
    })
}

pub fn sign(claims: &Value) -> String {
    sign_with(claims, PRIVATE_KEY, KID)
}

pub fn sign_with(claims: &Value, private_pem: &[u8], kid: &str) -> String {
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some(kid.into());
    let key = EncodingKey::from_rsa_pem(private_pem).expect("test private key");
    jsonwebtoken::encode(&header, claims, &key).expect("sign token")
}

/// Token for a Keycloak user with this subject and verified email.
pub fn token_for(subject: &str, email: &str) -> String {
    sign(&claims(subject, email))
}

pub async fn get(app: Router, path: &str) -> Response<Body> {
    send(
        app,
        Request::get(path).body(Body::empty()).expect("request"),
    )
    .await
}

pub async fn send(app: Router, request: Request<Body>) -> Response<Body> {
    app.oneshot(request).await.expect("infallible router")
}

pub async fn json(response: Response<Body>) -> Value {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    if bytes.is_empty() {
        return Value::Null;
    }
    serde_json::from_slice(&bytes).expect("JSON body")
}

/// An authenticated API call. Returns status and JSON body (`Null` when empty).
pub struct Call<'a> {
    method: Method,
    path: String,
    token: Option<&'a str>,
    body: Option<Value>,
    /// A non-JSON body with its content type (a CSV upload).
    raw: Option<(&'static str, Vec<u8>)>,
    headers: Vec<(String, String)>,
}

impl<'a> Call<'a> {
    pub fn new(method: Method, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            token: None,
            body: None,
            raw: None,
            headers: vec![],
        }
    }
    pub fn get(path: impl Into<String>) -> Self {
        Self::new(Method::GET, path)
    }
    pub fn post(path: impl Into<String>) -> Self {
        Self::new(Method::POST, path)
    }
    pub fn put(path: impl Into<String>) -> Self {
        Self::new(Method::PUT, path)
    }
    pub fn patch(path: impl Into<String>) -> Self {
        Self::new(Method::PATCH, path)
    }
    pub fn delete(path: impl Into<String>) -> Self {
        Self::new(Method::DELETE, path)
    }
    pub fn token(mut self, token: &'a str) -> Self {
        self.token = Some(token);
        self
    }
    pub fn json(mut self, body: Value) -> Self {
        self.body = Some(body);
        self
    }
    /// A CSV file as the body (`text/csv`).
    pub fn csv(mut self, bytes: &[u8]) -> Self {
        self.raw = Some(("text/csv", bytes.to_vec()));
        self
    }
    /// Any file as the body, with its content type.
    pub fn bytes(mut self, content_type: &'static str, bytes: &[u8]) -> Self {
        self.raw = Some((content_type, bytes.to_vec()));
        self
    }
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }
    pub fn idempotency(self, key: &str) -> Self {
        self.header("Idempotency-Key", key)
    }

    pub async fn send(self, app: &Router) -> (StatusCode, Value) {
        let response = send(app.clone(), self.request()).await;
        let status = response.status();
        (status, json(response).await)
    }

    /// The response as bytes with its headers: for file downloads.
    pub async fn send_raw(self, app: &Router) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let response = send(app.clone(), self.request()).await;
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.expect("body").to_bytes().to_vec();
        (parts.status, parts.headers, bytes)
    }

    fn request(self) -> Request<Body> {
        let mut builder = Request::builder().method(self.method).uri(&self.path);
        if let Some(token) = self.token {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        for (name, value) in &self.headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        match (self.body, self.raw) {
            (Some(body), _) => builder
                .header("content-type", "application/json")
                .body(Body::from(body.to_string())),
            (None, Some((content_type, bytes))) => builder
                .header("content-type", content_type)
                .body(Body::from(bytes)),
            (None, None) => builder.body(Body::empty()),
        }
        .expect("request")
    }
}

/// Two organizations with branches and users, created through application services.
pub struct World {
    pub app: Router,
    pub pool: PgPool,
    pub directory: PgDirectory,
    pub org: Organization,
    pub main: Branch,
    pub br_a: Branch,
    pub br_b: Branch,
    /// Another organization and its branch: must never be reachable from `org`.
    pub other_org: Organization,
    pub other_branch: Branch,
}

/// A user in `World`, with a token that links them on first use.
pub struct TestUser {
    pub email: String,
    pub subject: String,
    pub token: String,
}

impl TestUser {
    pub fn new(email: &str) -> Self {
        let subject = format!("kc-{}", uuid::Uuid::new_v4());
        Self {
            token: token_for(&subject, email),
            email: email.into(),
            subject,
        }
    }

    /// Link the user (first request) and return their Medina user ID.
    pub async fn user_id(&self, app: &Router) -> UserId {
        let (status, body) = Call::get("/api/v1/me").token(&self.token).send(app).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        UserId::from_uuid(
            body["user_id"]
                .as_str()
                .expect("user_id")
                .parse()
                .expect("uuid"),
        )
    }
}

pub fn operator() -> Actor {
    Actor::OperatorCli {
        label: "e2e".into(),
    }
}

fn meta(org: &Organization) -> CommandMeta {
    CommandMeta {
        organization_id: org.id,
        actor: operator(),
        request_id: None,
        idempotency: None,
    }
}

async fn org_with_branches(
    dir: &PgDirectory,
    code: &str,
    branches: &[(&str, BranchKind)],
) -> (Organization, Vec<Branch>) {
    let org = dir
        .create_organization(
            &Code::parse("code", code).expect("code"),
            &format!("{code} (test)"),
            &operator(),
        )
        .await
        .expect("org");
    let mut out = vec![];
    for (code, kind) in branches {
        out.push(
            organization::create_branch(
                dir,
                &meta(&org),
                code,
                &format!("{code} (test)"),
                *kind,
                None,
            )
            .await
            .expect("branch"),
        );
    }
    (org, out)
}

impl World {
    pub async fn new(pool: PgPool) -> Self {
        let directory = PgDirectory::new(pool.clone());
        let (org, mut b) = org_with_branches(
            &directory,
            "MEDINA",
            &[
                ("MAIN", BranchKind::MainWarehouse),
                ("BR-A", BranchKind::Branch),
                ("BR-B", BranchKind::Branch),
            ],
        )
        .await;
        let (other_org, mut ob) = org_with_branches(
            &directory,
            "OTHER",
            &[("O-MAIN", BranchKind::MainWarehouse)],
        )
        .await;
        let br_b = b.pop().expect("BR-B");
        let br_a = b.pop().expect("BR-A");
        let main = b.pop().expect("MAIN");
        Self {
            app: app(pool.clone()),
            pool,
            directory,
            org,
            main,
            br_a,
            br_b,
            other_branch: ob.pop().expect("O-MAIN"),
            other_org,
        }
    }

    /// Runs queued jobs as the worker does, until none is left; returns how many ran.
    pub async fn run_jobs(&self) -> usize {
        let runner = JobRunner::new(
            PgJobQueue::new(self.pool.clone()),
            RunnerConfig {
                worker_id: "e2e-worker".into(),
                lease: Duration::from_secs(60),
                heartbeat: Duration::from_secs(20),
                retry: Default::default(),
            },
        )
        .register(ImportStepHandler::new(self.directory.clone()));
        let mut ran = 0;
        loop {
            match runner.tick().await.expect("job queue") {
                TickOutcome::Idle => return ran,
                TickOutcome::Succeeded(_) => ran += 1,
                other => panic!("a job did not succeed: {other:?}"),
            }
        }
    }

    /// Invite a user into `org` (as the CLI operator) and return a signed-in test user.
    pub async fn user(&self, email: &str, roles: &[&str], branches: &[BranchId]) -> TestUser {
        self.user_in(&self.org, email, roles, branches).await
    }

    pub async fn user_in(
        &self,
        org: &Organization,
        email: &str,
        roles: &[&str],
        branches: &[BranchId],
    ) -> TestUser {
        self.named_user_in(org, email, "Test User", roles, branches)
            .await
    }

    /// A user in `org` with a display name of their own, for tests that check who did what.
    pub async fn named_user_in(
        &self,
        org: &Organization,
        email: &str,
        display_name: &str,
        roles: &[&str],
        branches: &[BranchId],
    ) -> TestUser {
        let access = AccessInput {
            roles: roles.iter().map(|r| (*r).to_owned()).collect(),
            all_branches: false,
            branch_ids: branches.to_vec(),
        };
        members::invite_member(&self.directory, &meta(org), email, display_name, &access)
            .await
            .expect("invite");
        TestUser::new(email)
    }

    /// A system administrator with all-branch scope.
    pub async fn admin(&self, email: &str) -> TestUser {
        let access = AccessInput {
            roles: vec!["system_admin".into()],
            all_branches: true,
            branch_ids: vec![],
        };
        members::invite_member(&self.directory, &meta(&self.org), email, "Admin", &access)
            .await
            .expect("invite admin");
        TestUser::new(email)
    }
}

/// The role tests use to draft and approve catalogue records (BD-46: heads of branch draft
/// and approve). Given with no branch, it holds the organization-wide catalogue permissions
/// and reads no stock anywhere.
pub const CATALOGUE_EDITOR: &[&str] = &["branch_manager"];

/// Catalogue records made over HTTP: drafted by one editor and approved by another.
pub struct Catalogue<'a> {
    pub w: &'a World,
    pub maker: TestUser,
    pub checker: TestUser,
}

impl<'a> Catalogue<'a> {
    /// Two catalogue editors ([`CATALOGUE_EDITOR`], no branch granted).
    pub async fn new(w: &'a World) -> Self {
        Self {
            maker: w.user("maker@example.test", CATALOGUE_EDITOR, &[]).await,
            checker: w.user("checker@example.test", CATALOGUE_EDITOR, &[]).await,
            w,
        }
    }

    /// A draft record.
    pub async fn draft(&self, collection: &str, body: Value) -> Value {
        let (status, record) = Call::post(format!("/api/v1/catalogue/{collection}"))
            .token(&self.maker.token)
            .idempotency(&uuid::Uuid::new_v4().to_string())
            .json(body)
            .send(&self.w.app)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{record}");
        record
    }

    async fn step(&self, user: &TestUser, collection: &str, record: &Value, step: &str) {
        let (status, body) = Call::post(format!(
            "/api/v1/catalogue/{collection}/{}/{step}",
            record["id"].as_str().expect("id")
        ))
        .token(&user.token)
        .idempotency(&uuid::Uuid::new_v4().to_string())
        .json(json!({}))
        .send(&self.w.app)
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    /// A record drafted, submitted and approved.
    pub async fn approved(&self, collection: &str, body: Value) -> Value {
        let record = self.draft(collection, body).await;
        self.step(&self.maker, collection, &record, "submit").await;
        self.step(&self.checker, collection, &record, "approve")
            .await;
        record
    }

    /// An approved SKU counted in `capsule`, bought by the `box` of 100 and sold by the
    /// `strip` of 10, and a draft SKU of the same product. Returns `(approved, draft)` ids.
    pub async fn boxed_sku(&self, name: &str) -> (uuid::Uuid, uuid::Uuid) {
        let mf = self
            .approved(
                "manufacturers",
                json!({"name": format!("{name} Maker Ltd")}),
            )
            .await;
        let product = self
            .approved(
                "products",
                json!({"kind": "other", "manufacturer_id": mf["id"], "name": name}),
            )
            .await;
        let sku = self
            .approved(
                "skus",
                json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "box"}),
            )
            .await;
        let draft = self
            .draft(
                "skus",
                json!({"product_id": product["id"], "base_unit": "capsule", "presentation": "tin"}),
            )
            .await;
        for (unit, numerator, sell, buy) in [("box", 100, false, true), ("strip", 10, true, false)]
        {
            self.approved(
                "uoms",
                json!({"sku_id": sku["id"], "unit_code": unit, "numerator": numerator,
                       "can_sell": sell, "can_purchase": buy}),
            )
            .await;
        }
        let id = |v: &Value| v["id"].as_str().expect("id").parse().expect("uuid");
        (id(&sku), id(&draft))
    }
}

/// Approves the sample branch payment accounts (plan `finance-revision` F1): `maker` (with
/// `finance.manage`) proposes and submits them, `checker` (with `finance.approve`) approves.
/// Every branch then has a demo M-Pesa till and Gulf account taking payments from 2020.
/// Returns the approved value.
pub async fn approve_payment_accounts(app: &Router, maker: &str, checker: &str) -> Value {
    const BASE: &str = "/api/v1/settings/branch-payment-accounts";
    let (s, view) = Call::get(BASE).token(maker).send(app).await;
    assert_eq!(s, axum::http::StatusCode::OK, "{view}");
    // From 2020, so payments and statement lines dated in the past are taken too.
    let mut value = view["sample"].clone();
    for a in value["accounts"].as_array_mut().expect("accounts") {
        a["start_date"] = json!("2020-01-01");
    }
    approve_payment_accounts_value(app, maker, checker, value).await
}

/// Proposes `value` as the branch payment accounts and has `checker` approve it.
pub async fn approve_payment_accounts_value(
    app: &Router,
    maker: &str,
    checker: &str,
    value: Value,
) -> Value {
    const BASE: &str = "/api/v1/settings/branch-payment-accounts/proposals";
    let (s, p) = Call::post(BASE)
        .token(maker)
        .idempotency(&uuid::Uuid::new_v4().to_string())
        .json(serde_json::json!({"value": value, "comment": "Branch tills and Gulf accounts"}))
        .send(app)
        .await;
    assert_eq!(s, axum::http::StatusCode::CREATED, "{p}");
    let id = p["id"].as_str().expect("proposal id").to_owned();
    for (token, step) in [(maker, "submit"), (checker, "approve")] {
        let (s, body) = Call::post(format!("{BASE}/{id}/{step}"))
            .token(token)
            .idempotency(&uuid::Uuid::new_v4().to_string())
            .json(serde_json::json!({"comment": "Checked every digit"}))
            .send(app)
            .await;
        assert_eq!(s, axum::http::StatusCode::OK, "{step}: {body}");
    }
    value
}
