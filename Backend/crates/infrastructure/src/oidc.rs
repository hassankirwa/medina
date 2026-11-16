//! Keycloak (OIDC) access-token verification for the API resource server.
//!
//! Tokens are verified locally against the realm's published signing keys (JWKS): signature,
//! algorithm allow-list, `iss`, `aud`, `exp`/`nbf`/`iat` and token type. Keys are cached and
//! refreshed when a token names an unknown `kid` (key rotation) or the cache is stale.
//! Verification fails closed: no keys means no access.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use jsonwebtoken::jwk::{JwkSet, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use medina_application::ports::identity::{TokenError, TokenVerifier, VerifiedToken};
use medina_application::ports::readiness::DependencyCheck;
use serde::Deserialize;
use time::OffsetDateTime;
use tokio::sync::{Mutex, RwLock};

use crate::config::AuthConfig;

/// Asymmetric algorithms only. HMAC is never accepted: the API holds no shared secret.
const ALLOWED: &[Algorithm] = &[
    Algorithm::RS256,
    Algorithm::RS384,
    Algorithm::RS512,
    Algorithm::PS256,
    Algorithm::PS384,
    Algorithm::PS512,
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::EdDSA,
];

/// Re-fetch keys at most this often when an unknown `kid` appears (limits abuse).
const MIN_REFRESH_INTERVAL: Duration = Duration::from_secs(30);
/// Refresh keys older than this on the next verification.
const MAX_KEY_AGE: Duration = Duration::from_secs(3600);
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_TOKEN_LEN: usize = 16 * 1024;

#[derive(Clone)]
struct SigningKey {
    /// Algorithm pinned by the JWK (`alg`), if published.
    algorithm: Option<Algorithm>,
    key: DecodingKey,
}

enum KeySource {
    Remote {
        url: String,
        http: reqwest::Client,
    },
    /// Fixed keys, for tests. Never refreshed.
    Static,
}

#[derive(Default)]
struct KeyCache {
    keys: HashMap<String, SigningKey>,
    fetched_at: Option<Instant>,
    last_attempt: Option<Instant>,
}

struct Inner {
    min_refresh: Duration,
    issuer: String,
    audience: String,
    leeway: Duration,
    source: KeySource,
    cache: RwLock<KeyCache>,
    refresh: Mutex<()>,
}

/// Cheap to clone; shares one key cache.
#[derive(Clone)]
pub struct JwtVerifier {
    inner: Arc<Inner>,
}

#[derive(Debug, Deserialize)]
struct Claims {
    iss: String,
    sub: String,
    iat: Option<i64>,
    exp: i64,
    sid: Option<String>,
    /// Keycloak sets `Bearer` on access tokens and `ID` on ID tokens.
    typ: Option<String>,
    email: Option<String>,
    email_verified: Option<bool>,
    name: Option<String>,
}

impl JwtVerifier {
    /// Verifier that loads keys from the configured JWKS URL on first use.
    pub fn remote(config: &AuthConfig) -> Result<Self, reqwest::Error> {
        Self::remote_with_refresh_interval(config, MIN_REFRESH_INTERVAL)
    }

    /// As [`JwtVerifier::remote`], with a custom minimum interval between refreshes
    /// triggered by unknown key IDs (tests use a short one).
    pub fn remote_with_refresh_interval(
        config: &AuthConfig,
        min_refresh: Duration,
    ) -> Result<Self, reqwest::Error> {
        // One TLS crypto stack for the process: `ring`, already used by sqlx's rustls.
        // Err means a provider is already installed, which is fine.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder()
            .timeout(FETCH_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self::build(
            config,
            KeySource::Remote {
                url: config.jwks_url.clone(),
                http,
            },
            KeyCache::default(),
            min_refresh,
        ))
    }

    /// Verifier with fixed keys `(kid, algorithm, key)`, for tests.
    pub fn with_static_keys(
        config: &AuthConfig,
        keys: Vec<(String, Algorithm, DecodingKey)>,
    ) -> Self {
        let keys = keys
            .into_iter()
            .map(|(kid, alg, key)| {
                (
                    kid,
                    SigningKey {
                        algorithm: Some(alg),
                        key,
                    },
                )
            })
            .collect();
        Self::build(
            config,
            KeySource::Static,
            KeyCache {
                keys,
                fetched_at: Some(Instant::now()),
                last_attempt: None,
            },
            MIN_REFRESH_INTERVAL,
        )
    }

    fn build(
        config: &AuthConfig,
        source: KeySource,
        cache: KeyCache,
        min_refresh: Duration,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                min_refresh,
                issuer: config.issuer.clone(),
                audience: config.audience.clone(),
                leeway: config.leeway,
                source,
                cache: RwLock::new(cache),
                refresh: Mutex::new(()),
            }),
        }
    }

    /// Readiness: signing keys are loaded (fetching them if needed).
    pub async fn check(&self) -> DependencyCheck {
        let stale = {
            let cache = self.inner.cache.read().await;
            cache.keys.is_empty() || cache.fetched_at.is_none_or(|t| t.elapsed() > MAX_KEY_AGE)
        };
        if stale {
            self.refresh(false).await;
        }
        let count = self.inner.cache.read().await.keys.len();
        DependencyCheck {
            name: "identity_provider",
            ok: count > 0,
            detail: if count > 0 {
                "signing keys loaded".into()
            } else {
                "signing keys unavailable".into()
            },
        }
    }

    async fn key_for(&self, kid: &str) -> Result<SigningKey, TokenError> {
        let (found, stale, empty) = {
            let cache = self.inner.cache.read().await;
            (
                cache.keys.get(kid).cloned(),
                cache.fetched_at.is_none_or(|t| t.elapsed() > MAX_KEY_AGE),
                cache.keys.is_empty(),
            )
        };
        if let Some(key) = found
            && !stale
        {
            return Ok(key);
        }
        // Unknown kid (rotation) or stale cache: refresh, rate-limited unless we have nothing.
        self.refresh(!empty).await;
        let cache = self.inner.cache.read().await;
        match cache.keys.get(kid) {
            Some(key) => Ok(key.clone()),
            None if cache.keys.is_empty() => {
                Err(TokenError::KeysUnavailable("no signing keys loaded".into()))
            }
            None => Err(TokenError::Invalid(format!(
                "unknown signing key id '{kid}'"
            ))),
        }
    }

    /// Fetch the JWKS. Keeps the previous keys if the fetch fails.
    async fn refresh(&self, rate_limited: bool) {
        let KeySource::Remote { url, http } = &self.inner.source else {
            return;
        };
        let _guard = self.inner.refresh.lock().await;
        {
            let cache = self.inner.cache.read().await;
            if rate_limited
                && cache
                    .last_attempt
                    .is_some_and(|t| t.elapsed() < self.inner.min_refresh)
            {
                return;
            }
        }
        let result = fetch_jwks(http, url).await;
        let mut cache = self.inner.cache.write().await;
        cache.last_attempt = Some(Instant::now());
        match result {
            Ok(keys) if !keys.is_empty() => {
                tracing::info!(count = keys.len(), "loaded identity provider signing keys");
                cache.keys = keys;
                cache.fetched_at = Some(Instant::now());
            }
            Ok(_) => tracing::error!("identity provider JWKS contains no usable signing keys"),
            Err(error) => tracing::warn!(%error, "failed to fetch identity provider JWKS"),
        }
    }
}

async fn fetch_jwks(
    http: &reqwest::Client,
    url: &str,
) -> Result<HashMap<String, SigningKey>, String> {
    let response = http.get(url).send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("JWKS endpoint returned {}", response.status()));
    }
    let set: JwkSet = response.json().await.map_err(|e| e.to_string())?;
    let mut keys = HashMap::new();
    for jwk in &set.keys {
        let Some(kid) = jwk.common.key_id.clone() else {
            continue;
        };
        // Keycloak also publishes encryption keys (`use: enc`); skip them.
        if matches!(jwk.common.public_key_use, Some(ref u) if *u != PublicKeyUse::Signature) {
            continue;
        }
        let algorithm = jwk
            .common
            .key_algorithm
            .and_then(|a| Algorithm::try_from(a).ok());
        if algorithm.is_some_and(|a| !ALLOWED.contains(&a)) {
            continue;
        }
        match DecodingKey::from_jwk(jwk) {
            Ok(key) if key.family() != jsonwebtoken::AlgorithmFamily::Hmac => {
                keys.insert(kid, SigningKey { algorithm, key });
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%kid, %error, "skipping unusable JWK"),
        }
    }
    Ok(keys)
}

fn invalid(reason: impl Into<String>) -> TokenError {
    TokenError::Invalid(reason.into())
}

fn timestamp(secs: i64, claim: &str) -> Result<OffsetDateTime, TokenError> {
    OffsetDateTime::from_unix_timestamp(secs).map_err(|_| invalid(format!("{claim} out of range")))
}

impl TokenVerifier for JwtVerifier {
    async fn verify(&self, token: &str) -> Result<VerifiedToken, TokenError> {
        if token.is_empty() || token.len() > MAX_TOKEN_LEN {
            return Err(invalid("token length out of bounds"));
        }
        let header =
            jsonwebtoken::decode_header(token).map_err(|e| invalid(format!("header: {e}")))?;
        if !ALLOWED.contains(&header.alg) {
            return Err(invalid(format!("algorithm {:?} not allowed", header.alg)));
        }
        let kid = header
            .kid
            .as_deref()
            .ok_or_else(|| invalid("missing kid"))?;
        let signing = self.key_for(kid).await?;
        if signing.algorithm.is_some_and(|a| a != header.alg) {
            return Err(invalid("algorithm does not match the signing key"));
        }
        if signing.key.family() != header.alg.family() {
            return Err(invalid("key type does not match algorithm"));
        }

        let mut validation = Validation::new(header.alg);
        validation.set_issuer(&[&self.inner.issuer]);
        validation.set_audience(&[&self.inner.audience]);
        validation.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
        validation.validate_nbf = true;
        validation.leeway = self.inner.leeway.as_secs();

        let claims = jsonwebtoken::decode::<Claims>(token, &signing.key, &validation)
            .map_err(|e| invalid(e.to_string()))?
            .claims;

        if claims
            .typ
            .as_deref()
            .is_some_and(|t| !t.eq_ignore_ascii_case("bearer"))
        {
            return Err(invalid("not an access token"));
        }
        if claims.sub.is_empty() {
            return Err(invalid("empty subject"));
        }
        let iat = claims.iat.ok_or_else(|| invalid("missing iat"))?;
        let issued_at = timestamp(iat, "iat")?;
        let leeway = time::Duration::try_from(self.inner.leeway).unwrap_or(time::Duration::ZERO);
        if issued_at > OffsetDateTime::now_utc() + leeway {
            return Err(invalid("token issued in the future"));
        }

        Ok(VerifiedToken {
            issuer: claims.iss,
            subject: claims.sub,
            session_id: claims.sid.filter(|s| !s.is_empty()),
            issued_at,
            expires_at: timestamp(claims.exp, "exp")?,
            email: claims.email,
            email_verified: claims.email_verified.unwrap_or(false),
            name: claims.name,
        })
    }
}
