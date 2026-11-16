//! Access-token verification, account linking and session revocation.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::http::StatusCode;
use jsonwebtoken::jwk::{Jwk, JwkSet, PublicKeyUse};
use jsonwebtoken::{Algorithm, EncodingKey, Header};
use medina_application::ports::identity::{TokenError, TokenVerifier};
use medina_e2e::*;
use medina_infrastructure::config::AuthConfig;
use medina_infrastructure::oidc::JwtVerifier;
use serde_json::json;
use sqlx::PgPool;

async fn me(world: &World, token: &str) -> (StatusCode, serde_json::Value) {
    Call::get("/api/v1/me").token(token).send(&world.app).await
}

#[sqlx::test(migrations = "../../migrations")]
async fn missing_or_malformed_credentials_are_401(pool: PgPool) {
    let world = World::new(pool).await;
    let (status, body) = Call::get("/api/v1/me").send(&world.app).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], "UNAUTHENTICATED");

    let (status, _) = Call::get("/api/v1/me")
        .header("authorization", "Basic dXNlcjpwYXNz")
        .send(&world.app)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = me(&world, "not-a-jwt").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn unauthorized_response_advertises_bearer(pool: PgPool) {
    let world = World::new(pool).await;
    let res = get(world.app.clone(), "/api/v1/me").await;
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(res.headers()["www-authenticate"], "Bearer");
}

#[sqlx::test(migrations = "../../migrations")]
async fn tampered_tokens_are_rejected(pool: PgPool) {
    let world = World::new(pool).await;
    let user = world.admin("admin@example.test").await;
    let good = claims(&user.subject, &user.email);
    assert_eq!(me(&world, &sign(&good)).await.0, StatusCode::OK);

    let mut cases: Vec<(&str, String)> = vec![];

    // Signed by an attacker's key but claiming the trusted kid.
    cases.push((
        "forged signature",
        sign_with(&good, UNTRUSTED_PRIVATE_KEY, KID),
    ));

    let mut c = good.clone();
    c["iss"] = json!("https://evil.test/realms/medina");
    cases.push(("wrong issuer", sign(&c)));

    let mut c = good.clone();
    c["aud"] = json!("account");
    cases.push(("wrong audience", sign(&c)));

    let mut c = good.clone();
    c["exp"] = json!(now() - 120);
    c["iat"] = json!(now() - 600);
    cases.push(("expired", sign(&c)));

    let mut c = good.clone();
    c["iat"] = json!(now() + 3600);
    cases.push(("issued in the future", sign(&c)));

    let mut c = good.clone();
    c.as_object_mut().expect("object").remove("iat");
    cases.push(("missing iat", sign(&c)));

    let mut c = good.clone();
    c["typ"] = json!("ID");
    cases.push(("ID token instead of access token", sign(&c)));

    cases.push((
        "unknown kid",
        sign_with(
            &good,
            include_bytes!("../../fixtures/jwt/TEST_ONLY_rs256_private.pem"),
            "other-kid",
        ),
    ));

    // HMAC token "signed" with the public key text: classic algorithm-confusion attack.
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some(KID.into());
    let hmac_key = EncodingKey::from_secret(include_bytes!(
        "../../fixtures/jwt/TEST_ONLY_rs256_public.pem"
    ));
    cases.push((
        "HS256 algorithm confusion",
        jsonwebtoken::encode(&header, &good, &hmac_key).expect("encode"),
    ));

    // Unsigned token.
    let unsigned = {
        use base64_like::encode;
        format!(
            "{}.{}.",
            encode(br#"{"alg":"none","typ":"JWT","kid":"test-key-1"}"#),
            encode(good.to_string().as_bytes())
        )
    };
    cases.push(("alg none", unsigned));

    for (name, token) in cases {
        let (status, body) = me(&world, &token).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{name}: {body}");
        assert_eq!(body["code"], "UNAUTHENTICATED", "{name}");
    }
}

/// Minimal base64url (no padding) for building an unsigned token by hand.
mod base64_like {
    pub fn encode(input: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
            for i in 0..=chunk.len() {
                out.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        out
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn valid_identity_without_medina_access_is_not_provisioned(pool: PgPool) {
    let world = World::new(pool).await;
    let stranger = TestUser::new("stranger@example.test");
    let (status, body) = me(&world, &stranger.token).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "ACCOUNT_NOT_PROVISIONED");
}

#[sqlx::test(migrations = "../../migrations")]
async fn invitation_is_claimed_only_with_a_verified_email(pool: PgPool) {
    let world = World::new(pool.clone()).await;
    let user = world
        .user("agent@example.test", &["telesales_agent"], &[world.br_a.id])
        .await;

    let mut unverified = claims(&user.subject, &user.email);
    unverified["email_verified"] = json!(false);
    let (status, body) = me(&world, &sign(&unverified)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "ACCOUNT_NOT_PROVISIONED");
    let status: String = sqlx::query_scalar("SELECT status::text FROM users WHERE email = $1")
        .bind(&user.email)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        status, "invited",
        "unverified email must not link the account"
    );

    // Verified email links it, case-insensitively.
    let token = token_for(&user.subject, "AGENT@Example.test");
    let (status, body) = me(&world, &token).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["email"], "agent@example.test");

    // The link is by subject from now on: an email change in Keycloak does not matter...
    let (status, _) = me(&world, &token_for(&user.subject, "renamed@example.test")).await;
    assert_eq!(status, StatusCode::OK);
    // ...and a different Keycloak account with the same email cannot take it over.
    let (status, body) = me(&world, &token_for("someone-else", &user.email)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "ACCOUNT_NOT_PROVISIONED");

    let linked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action = 'identity.user.linked'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(linked, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn sign_out_rejects_the_session_but_not_new_sessions(pool: PgPool) {
    let world = World::new(pool).await;
    let user = world
        .user("agent@example.test", &["telesales_agent"], &[world.br_a.id])
        .await;
    assert_eq!(me(&world, &user.token).await.0, StatusCode::OK);

    let (status, _) = Call::post("/api/v1/me/sign-out")
        .token(&user.token)
        .send(&world.app)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, body) = me(&world, &user.token).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    // A refreshed token for the same Keycloak session is still rejected.
    let mut refreshed = claims(&user.subject, &user.email);
    refreshed["iat"] = json!(now() + 1);
    assert_eq!(
        me(&world, &sign(&refreshed)).await.0,
        StatusCode::UNAUTHORIZED
    );

    // A new sign-in (new sid) works.
    let mut fresh = claims(&user.subject, &user.email);
    fresh["sid"] = json!("a-new-session");
    assert_eq!(me(&world, &sign(&fresh)).await.0, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn admin_revocation_rejects_earlier_tokens(pool: PgPool) {
    let world = World::new(pool).await;
    let admin = world.admin("admin@example.test").await;
    let agent = world
        .user("agent@example.test", &["telesales_agent"], &[world.br_a.id])
        .await;
    let agent_id = agent.user_id(&world.app).await;

    let (status, body) = Call::post(format!("/api/v1/users/{agent_id}/revoke-sessions"))
        .token(&admin.token)
        .idempotency("revoke-1")
        .json(json!({"reason": "lost laptop"}))
        .send(&world.app)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(me(&world, &agent.token).await.0, StatusCode::UNAUTHORIZED);

    // A token issued after the revocation (next sign-in) is accepted.
    let mut later = claims(&agent.subject, &agent.email);
    later["iat"] = json!(now() + 2);
    later["sid"] = json!("after-revocation");
    assert_eq!(me(&world, &sign(&later)).await.0, StatusCode::OK);
}

#[sqlx::test(migrations = "../../migrations")]
async fn disabled_user_is_rejected(pool: PgPool) {
    let world = World::new(pool.clone()).await;
    let user = world
        .user("agent@example.test", &["telesales_agent"], &[world.br_a.id])
        .await;
    let id = user.user_id(&world.app).await;
    sqlx::query("UPDATE users SET status = 'disabled' WHERE id = $1")
        .bind(id.as_uuid())
        .execute(&pool)
        .await
        .unwrap();
    let (status, body) = me(&world, &user.token).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "ACCOUNT_DISABLED");
}

#[sqlx::test(migrations = "../../migrations")]
async fn member_of_two_organizations_must_select_one(pool: PgPool) {
    let world = World::new(pool).await;
    world.user("both@example.test", &["auditor"], &[]).await;
    let user = world
        .user_in(&world.other_org, "both@example.test", &["auditor"], &[])
        .await;

    let (status, body) = me(&world, &user.token).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    let (status, body) = Call::get("/api/v1/me")
        .token(&user.token)
        .header("x-organization-id", &world.other_org.id.to_string())
        .send(&world.app)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["organization"]["code"], "OTHER");

    let (status, _) = Call::get("/api/v1/me")
        .token(&user.token)
        .header("x-organization-id", &uuid::Uuid::new_v4().to_string())
        .send(&world.app)
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

// ---------------------------------------------------------------------------
// Remote JWKS: fetched over HTTP like Keycloak's certs endpoint, with key rotation.
// ---------------------------------------------------------------------------

fn jwk(private_pem: &[u8], kid: &str, use_: PublicKeyUse) -> Jwk {
    let key = EncodingKey::from_rsa_pem(private_pem).expect("key");
    let mut jwk = Jwk::from_encoding_key(&key, Algorithm::RS256).expect("jwk");
    jwk.common.key_id = Some(kid.into());
    jwk.common.public_key_use = Some(use_);
    jwk
}

/// Serves a JWKS whose contents can be swapped, counting fetches.
async fn jwks_server(keys: Arc<std::sync::Mutex<JwkSet>>, hits: Arc<AtomicUsize>) -> String {
    let app = axum::Router::new().route(
        "/certs",
        axum::routing::get(move || {
            let keys = keys.clone();
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                axum::Json(keys.lock().expect("lock").clone())
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move { axum::serve(listener, app).await.expect("serve") });
    format!("http://{addr}/certs")
}

#[tokio::test]
async fn remote_jwks_is_fetched_and_encryption_keys_are_ignored() {
    let trusted = include_bytes!("../../fixtures/jwt/TEST_ONLY_rs256_private.pem");
    let set = JwkSet {
        keys: vec![
            jwk(trusted, "sig-key", PublicKeyUse::Signature),
            // Keycloak also publishes an encryption key; a token claiming it must fail.
            jwk(UNTRUSTED_PRIVATE_KEY, "enc-key", PublicKeyUse::Encryption),
        ],
    };
    let hits = Arc::new(AtomicUsize::new(0));
    let url = jwks_server(Arc::new(std::sync::Mutex::new(set)), hits.clone()).await;
    let verifier = JwtVerifier::remote(&AuthConfig {
        jwks_url: url,
        ..auth_config()
    })
    .expect("verifier");

    let check = verifier.check().await;
    assert!(check.ok, "{check:?}");
    let c = claims("subject-1", "a@example.test");
    let ok = verifier
        .verify(&sign_with(&c, trusted, "sig-key"))
        .await
        .expect("valid");
    assert_eq!(ok.subject, "subject-1");
    assert_eq!(ok.session_id.as_deref(), Some("sid-subject-1"));
    assert!(ok.email_verified);

    let enc = verifier
        .verify(&sign_with(&c, UNTRUSTED_PRIVATE_KEY, "enc-key"))
        .await;
    assert!(matches!(enc, Err(TokenError::Invalid(_))), "{enc:?}");
}

#[tokio::test]
async fn rotated_key_is_picked_up_and_refresh_is_rate_limited() {
    let trusted = include_bytes!("../../fixtures/jwt/TEST_ONLY_rs256_private.pem");
    let keys = Arc::new(std::sync::Mutex::new(JwkSet {
        keys: vec![jwk(trusted, "old", PublicKeyUse::Signature)],
    }));
    let hits = Arc::new(AtomicUsize::new(0));
    let url = jwks_server(keys.clone(), hits.clone()).await;
    let verifier = JwtVerifier::remote_with_refresh_interval(
        &AuthConfig {
            jwks_url: url,
            ..auth_config()
        },
        std::time::Duration::from_millis(300),
    )
    .expect("verifier");
    let c = claims("subject-1", "a@example.test");

    verifier
        .verify(&sign_with(&c, trusted, "old"))
        .await
        .expect("old key");
    assert_eq!(hits.load(Ordering::SeqCst), 1, "first use loads keys");

    // Keycloak rotates to a new key: the first token with the new kid triggers a refresh.
    keys.lock().unwrap().keys = vec![jwk(trusted, "new", PublicKeyUse::Signature)];
    // Within the rate-limit window an unknown kid does not refetch...
    let res = verifier.verify(&sign_with(&c, trusted, "new")).await;
    assert!(matches!(res, Err(TokenError::Invalid(_))));
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "unknown kids must not hammer the IdP"
    );

    // After the window, the unknown kid triggers one refresh and the rotated key works.
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    let ok = verifier.verify(&sign_with(&c, trusted, "new")).await;
    assert!(ok.is_ok(), "{ok:?}");
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    // The retired key is gone after rotation.
    let old = verifier.verify(&sign_with(&c, trusted, "old")).await;
    assert!(matches!(old, Err(TokenError::Invalid(_))), "{old:?}");
}

#[tokio::test]
async fn unreachable_identity_provider_fails_closed() {
    let verifier = JwtVerifier::remote(&AuthConfig {
        jwks_url: "http://127.0.0.1:1/certs".into(),
        ..auth_config()
    })
    .expect("verifier");
    assert!(!verifier.check().await.ok);
    let res = verifier.verify(&token_for("s", "a@example.test")).await;
    assert!(
        matches!(res, Err(TokenError::KeysUnavailable(_))),
        "{res:?}"
    );
}
