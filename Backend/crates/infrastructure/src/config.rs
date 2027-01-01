//! Environment configuration, validated at startup.

use std::net::SocketAddr;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("required environment variable {0} is not set")]
    Missing(&'static str),
    #[error("environment variable {name} is invalid: {reason}")]
    Invalid { name: &'static str, reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    Json,
    Pretty,
}

/// Database settings shared by every binary.
#[derive(Clone)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
    pub acquire_timeout: Duration,
}

impl std::fmt::Debug for DatabaseConfig {
    // Never print the connection string: it can contain credentials.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatabaseConfig")
            .field("url", &"<redacted>")
            .field("max_connections", &self.max_connections)
            .field("acquire_timeout", &self.acquire_timeout)
            .finish()
    }
}

#[derive(Debug, Clone)]
pub struct ApiConfig {
    pub bind_addr: SocketAddr,
    pub request_timeout: Duration,
}

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    pub poll_interval: Duration,
    pub lease: Duration,
    pub heartbeat: Duration,
}

/// Deployment environment. Anything other than `development` fails closed: plain-HTTP
/// identity-provider URLs and development seeding are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEnv {
    Development,
    Production,
}

/// OIDC resource-server settings (Keycloak realm, ADR 0004).
#[derive(Debug, Clone)]
pub struct AuthConfig {
    /// Exact `iss` claim, e.g. `https://id.example.com/realms/medina`.
    pub issuer: String,
    /// Required `aud` entry in access tokens.
    pub audience: String,
    pub jwks_url: String,
    /// Clock skew tolerated on `exp`/`nbf`/`iat`.
    pub leeway: Duration,
}

#[derive(Debug, Clone, Copy)]
pub struct LogConfig {
    pub format: LogFormat,
}

type Lookup<'a> = &'a dyn Fn(&str) -> Option<String>;

fn env_lookup(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

fn required(get: Lookup<'_>, name: &'static str) -> Result<String, ConfigError> {
    get(name).ok_or(ConfigError::Missing(name))
}

fn parsed<T: std::str::FromStr>(
    get: Lookup<'_>,
    name: &'static str,
    default: T,
) -> Result<T, ConfigError>
where
    T::Err: std::fmt::Display,
{
    match get(name) {
        None => Ok(default),
        Some(raw) => raw
            .trim()
            .parse()
            .map_err(|e: T::Err| ConfigError::Invalid {
                name,
                reason: e.to_string(),
            }),
    }
}

fn positive_secs(
    get: Lookup<'_>,
    name: &'static str,
    default: u64,
) -> Result<Duration, ConfigError> {
    let secs: u64 = parsed(get, name, default)?;
    if secs == 0 {
        return Err(ConfigError::Invalid {
            name,
            reason: "must be greater than zero".into(),
        });
    }
    Ok(Duration::from_secs(secs))
}

impl DatabaseConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(&env_lookup)
    }

    pub fn from_lookup(get: Lookup<'_>) -> Result<Self, ConfigError> {
        let url = required(get, "DATABASE_URL")?;
        if !(url.starts_with("postgres://") || url.starts_with("postgresql://")) {
            return Err(ConfigError::Invalid {
                name: "DATABASE_URL",
                reason: "must be a postgres:// URL".into(),
            });
        }
        let max_connections: u32 = parsed(get, "DATABASE_MAX_CONNECTIONS", 10)?;
        if !(1..=200).contains(&max_connections) {
            return Err(ConfigError::Invalid {
                name: "DATABASE_MAX_CONNECTIONS",
                reason: "must be between 1 and 200".into(),
            });
        }
        Ok(Self {
            url,
            max_connections,
            acquire_timeout: positive_secs(get, "DATABASE_ACQUIRE_TIMEOUT_SECS", 5)?,
        })
    }
}

impl ApiConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(&env_lookup)
    }

    pub fn from_lookup(get: Lookup<'_>) -> Result<Self, ConfigError> {
        Ok(Self {
            bind_addr: parsed(
                get,
                "API_BIND_ADDR",
                SocketAddr::from(([127, 0, 0, 1], 8080)),
            )?,
            request_timeout: positive_secs(get, "API_REQUEST_TIMEOUT_SECS", 30)?,
        })
    }
}

impl WorkerConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(&env_lookup)
    }

    pub fn from_lookup(get: Lookup<'_>) -> Result<Self, ConfigError> {
        let cfg = Self {
            poll_interval: positive_secs(get, "WORKER_POLL_INTERVAL_SECS", 2)?,
            lease: positive_secs(get, "WORKER_LEASE_SECS", 60)?,
            heartbeat: positive_secs(get, "WORKER_HEARTBEAT_SECS", 20)?,
        };
        if cfg.heartbeat >= cfg.lease {
            return Err(ConfigError::Invalid {
                name: "WORKER_HEARTBEAT_SECS",
                reason: "must be shorter than WORKER_LEASE_SECS".into(),
            });
        }
        Ok(cfg)
    }
}

impl AppEnv {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(&env_lookup)
    }

    pub fn from_lookup(get: Lookup<'_>) -> Result<Self, ConfigError> {
        match get("APP_ENV").as_deref().map(str::trim) {
            None | Some("production") => Ok(AppEnv::Production),
            Some("development") => Ok(AppEnv::Development),
            Some(other) => Err(ConfigError::Invalid {
                name: "APP_ENV",
                reason: format!("expected 'development' or 'production', got '{other}'"),
            }),
        }
    }
}

fn http_url(name: &'static str, raw: &str, env: AppEnv) -> Result<String, ConfigError> {
    let url = raw.trim().trim_end_matches('/').to_owned();
    let secure = url.starts_with("https://");
    let plain = url.starts_with("http://");
    match (secure, plain, env) {
        (true, _, _) | (_, true, AppEnv::Development) => Ok(url),
        (false, true, AppEnv::Production) => Err(ConfigError::Invalid {
            name,
            reason: "must use https:// outside APP_ENV=development".into(),
        }),
        _ => Err(ConfigError::Invalid {
            name,
            reason: "must be an http(s) URL".into(),
        }),
    }
}

impl AuthConfig {
    pub fn from_env(env: AppEnv) -> Result<Self, ConfigError> {
        Self::from_lookup(&env_lookup, env)
    }

    pub fn from_lookup(get: Lookup<'_>, env: AppEnv) -> Result<Self, ConfigError> {
        let issuer = http_url("OIDC_ISSUER_URL", &required(get, "OIDC_ISSUER_URL")?, env)?;
        let jwks_url = match get("OIDC_JWKS_URL") {
            Some(raw) => http_url("OIDC_JWKS_URL", &raw, env)?,
            None => format!("{issuer}/protocol/openid-connect/certs"),
        };
        let audience = get("OIDC_AUDIENCE").unwrap_or_else(|| "medina-api".into());
        let leeway_secs: u64 = parsed(get, "OIDC_CLOCK_LEEWAY_SECS", 30)?;
        if leeway_secs > 300 {
            return Err(ConfigError::Invalid {
                name: "OIDC_CLOCK_LEEWAY_SECS",
                reason: "must be at most 300".into(),
            });
        }
        Ok(Self {
            issuer,
            audience: audience.trim().to_owned(),
            jwks_url,
            leeway: Duration::from_secs(leeway_secs),
        })
    }
}

impl LogConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(&env_lookup)
    }

    pub fn from_lookup(get: Lookup<'_>) -> Result<Self, ConfigError> {
        let format = match get("LOG_FORMAT").as_deref().map(str::trim) {
            None | Some("json") => LogFormat::Json,
            Some("pretty") => LogFormat::Pretty,
            Some(other) => {
                return Err(ConfigError::Invalid {
                    name: "LOG_FORMAT",
                    reason: format!("expected 'json' or 'pretty', got '{other}'"),
                });
            }
        };
        Ok(Self { format })
    }
}

/// How the SMTP connection is secured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpTls {
    /// Plain text: development only (Mailpit).
    None,
    /// Upgraded with STARTTLS, usually port 587.
    StartTls,
    /// TLS from the first byte, usually port 465.
    Tls,
}

impl SmtpTls {
    pub fn default_port(self) -> u16 {
        match self {
            SmtpTls::None => 1025,
            SmtpTls::StartTls => 587,
            SmtpTls::Tls => 465,
        }
    }
}

/// Medina's own Keycloak account, for invitation and password-reset emails. Only the worker
/// needs it.
#[derive(Clone)]
pub struct KeycloakAdminConfig {
    /// Where the worker reaches Keycloak, without the realm: `http://keycloak:8080`.
    pub url: String,
    pub realm: String,
    pub client_id: String,
    /// Secret: never printed.
    pub client_secret: String,
    /// The web app, where a person lands after choosing a password.
    pub web_app_url: String,
}

impl std::fmt::Debug for KeycloakAdminConfig {
    // Never print the secret.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeycloakAdminConfig")
            .field("url", &self.url)
            .field("realm", &self.realm)
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .field("web_app_url", &self.web_app_url)
            .finish()
    }
}

impl KeycloakAdminConfig {
    /// `None` (no login emails) when `KEYCLOAK_URL` is unset.
    pub fn from_env(env: AppEnv) -> Result<Option<Self>, ConfigError> {
        Self::from_lookup(&env_lookup, env)
    }

    pub fn from_lookup(get: Lookup<'_>, env: AppEnv) -> Result<Option<Self>, ConfigError> {
        let Some(url) = get("KEYCLOAK_URL") else {
            return Ok(None);
        };
        let or = |name: &str, default: &str| {
            get(name).map_or_else(|| default.to_owned(), |v| v.trim().to_owned())
        };
        Ok(Some(Self {
            url: http_url("KEYCLOAK_URL", &url, env)?,
            realm: or("KEYCLOAK_REALM", "medina"),
            client_id: or("KEYCLOAK_CLIENT_ID", "medina-user-admin"),
            client_secret: required(get, "KEYCLOAK_CLIENT_SECRET")?,
            // With a trailing slash: Keycloak accepts `https://host/*`.
            web_app_url: http_url("WEB_APP_URL", &required(get, "WEB_APP_URL")?, env)? + "/",
        }))
    }
}

/// Whether the API offers login emails. It never needs the account itself, so its secret can
/// stay with the worker.
pub fn login_emails_enabled() -> bool {
    env_lookup("KEYCLOAK_URL").is_some()
}

/// The SMTP server Medina sends email through (plan purchase-order-documents C.1).
#[derive(Clone)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub tls: SmtpTls,
    pub username: Option<String>,
    /// Secret: never printed.
    pub password: Option<String>,
    /// `Medina <no-reply@medina.test>`.
    pub from: String,
}

impl std::fmt::Debug for SmtpConfig {
    // Never print the password.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SmtpConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("from", &self.from)
            .finish()
    }
}

/// Outgoing email; `smtp` is `None` (email disabled) when `SMTP_HOST` is unset.
#[derive(Debug, Clone)]
pub struct MailConfig {
    pub smtp: Option<SmtpConfig>,
}

/// The development sender when `MAIL_FROM` is unset.
pub const DEV_MAIL_FROM: &str = "Medina <no-reply@medina.test>";

impl MailConfig {
    pub fn from_env(env: AppEnv) -> Result<Self, ConfigError> {
        Self::from_lookup(&env_lookup, env)
    }

    /// Outside development the TLS mode and the sender must be set, and plain SMTP is refused.
    pub fn from_lookup(get: Lookup<'_>, env: AppEnv) -> Result<Self, ConfigError> {
        let Some(host) = get("SMTP_HOST").map(|h| h.trim().to_owned()) else {
            return Ok(Self { smtp: None });
        };
        let tls = match (get("SMTP_TLS").as_deref().map(str::trim), env) {
            (None, AppEnv::Development) | (Some("none"), AppEnv::Development) => SmtpTls::None,
            (None, AppEnv::Production) => return Err(ConfigError::Missing("SMTP_TLS")),
            (Some("none"), AppEnv::Production) => {
                return Err(ConfigError::Invalid {
                    name: "SMTP_TLS",
                    reason: "plain SMTP is refused outside APP_ENV=development".into(),
                });
            }
            (Some("starttls"), _) => SmtpTls::StartTls,
            (Some("tls"), _) => SmtpTls::Tls,
            (Some(other), _) => {
                return Err(ConfigError::Invalid {
                    name: "SMTP_TLS",
                    reason: format!("expected 'none', 'starttls' or 'tls', got '{other}'"),
                });
            }
        };
        let port: u16 = parsed(get, "SMTP_PORT", tls.default_port())?;
        if port == 0 {
            return Err(ConfigError::Invalid {
                name: "SMTP_PORT",
                reason: "must be greater than zero".into(),
            });
        }
        let username = get("SMTP_USERNAME").map(|u| u.trim().to_owned());
        let password = get("SMTP_PASSWORD");
        match (&username, &password) {
            (Some(_), None) => return Err(ConfigError::Missing("SMTP_PASSWORD")),
            (None, Some(_)) => return Err(ConfigError::Missing("SMTP_USERNAME")),
            _ => {}
        }
        let from = match (get("MAIL_FROM"), env) {
            (Some(from), _) => from.trim().to_owned(),
            (None, AppEnv::Development) => DEV_MAIL_FROM.to_owned(),
            (None, AppEnv::Production) => return Err(ConfigError::Missing("MAIL_FROM")),
        };
        if !from.contains('@') {
            return Err(ConfigError::Invalid {
                name: "MAIL_FROM",
                reason: "must be an address such as 'Medina <no-reply@example.com>'".into(),
            });
        }
        Ok(Self {
            smtp: Some(SmtpConfig {
                host,
                port,
                tls,
                username,
                password,
                from,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k| map.get(k).cloned()
    }

    #[test]
    fn database_url_is_required() {
        let err = DatabaseConfig::from_lookup(&lookup(&[])).unwrap_err();
        assert!(matches!(err, ConfigError::Missing("DATABASE_URL")));
    }

    #[test]
    fn database_url_must_be_postgres() {
        let err =
            DatabaseConfig::from_lookup(&lookup(&[("DATABASE_URL", "mysql://x")])).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "DATABASE_URL",
                ..
            }
        ));
    }

    #[test]
    fn database_debug_redacts_url() {
        let cfg = DatabaseConfig::from_lookup(&lookup(&[(
            "DATABASE_URL",
            "postgres://user:secret@host/db",
        )]))
        .unwrap();
        assert!(!format!("{cfg:?}").contains("secret"));
    }

    #[test]
    fn heartbeat_must_be_shorter_than_lease() {
        let err = WorkerConfig::from_lookup(&lookup(&[
            ("WORKER_LEASE_SECS", "10"),
            ("WORKER_HEARTBEAT_SECS", "10"),
        ]))
        .unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "WORKER_HEARTBEAT_SECS",
                ..
            }
        ));
    }

    #[test]
    fn invalid_bind_addr_is_rejected() {
        let err = ApiConfig::from_lookup(&lookup(&[("API_BIND_ADDR", "nope")])).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "API_BIND_ADDR",
                ..
            }
        ));
    }

    #[test]
    fn app_env_defaults_to_production() {
        assert_eq!(
            AppEnv::from_lookup(&lookup(&[])).unwrap(),
            AppEnv::Production
        );
        assert!(AppEnv::from_lookup(&lookup(&[("APP_ENV", "dev")])).is_err());
    }

    #[test]
    fn auth_derives_keycloak_jwks_url() {
        let cfg = AuthConfig::from_lookup(
            &lookup(&[("OIDC_ISSUER_URL", "https://id.example.test/realms/medina/")]),
            AppEnv::Production,
        )
        .unwrap();
        assert_eq!(cfg.issuer, "https://id.example.test/realms/medina");
        assert_eq!(
            cfg.jwks_url,
            "https://id.example.test/realms/medina/protocol/openid-connect/certs"
        );
        assert_eq!(cfg.audience, "medina-api");
    }

    #[test]
    fn plain_http_issuer_only_in_development() {
        let pairs = [("OIDC_ISSUER_URL", "http://localhost:8180/realms/medina")];
        assert!(AuthConfig::from_lookup(&lookup(&pairs), AppEnv::Production).is_err());
        assert!(AuthConfig::from_lookup(&lookup(&pairs), AppEnv::Development).is_ok());
    }

    #[test]
    fn issuer_is_required() {
        let err = AuthConfig::from_lookup(&lookup(&[]), AppEnv::Development).unwrap_err();
        assert!(matches!(err, ConfigError::Missing("OIDC_ISSUER_URL")));
    }

    #[test]
    fn unknown_log_format_is_rejected() {
        assert!(LogConfig::from_lookup(&lookup(&[("LOG_FORMAT", "xml")])).is_err());
    }

    #[test]
    fn email_is_disabled_without_a_host() {
        let cfg = MailConfig::from_lookup(&lookup(&[]), AppEnv::Production).unwrap();
        assert!(cfg.smtp.is_none());
    }

    #[test]
    fn login_emails_are_off_until_keycloak_is_named_and_then_need_the_rest() {
        let parse = |vars: &[(&'static str, &'static str)], env| {
            KeycloakAdminConfig::from_lookup(&lookup(vars), env)
        };
        assert!(parse(&[], AppEnv::Production).unwrap().is_none());
        let url = ("KEYCLOAK_URL", "http://keycloak:8080/");
        let secret = ("KEYCLOAK_CLIENT_SECRET", "synthetic-secret");
        let web = ("WEB_APP_URL", "http://localhost:5173");
        let err = parse(&[url, web], AppEnv::Development).unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Missing("KEYCLOAK_CLIENT_SECRET")
        ));
        let err = parse(&[url, secret], AppEnv::Development).unwrap_err();
        assert!(matches!(err, ConfigError::Missing("WEB_APP_URL")));
        assert!(parse(&[url, secret, web], AppEnv::Production).is_err());
        let cfg = parse(&[url, secret, web], AppEnv::Development)
            .unwrap()
            .unwrap();
        assert_eq!(
            (
                cfg.url.as_str(),
                cfg.realm.as_str(),
                cfg.web_app_url.as_str()
            ),
            ("http://keycloak:8080", "medina", "http://localhost:5173/")
        );
        assert!(!format!("{cfg:?}").contains("synthetic-secret"));
    }

    #[test]
    fn development_defaults_to_mailpit() {
        let cfg =
            MailConfig::from_lookup(&lookup(&[("SMTP_HOST", "localhost")]), AppEnv::Development)
                .unwrap()
                .smtp
                .unwrap();
        assert_eq!(
            (cfg.tls, cfg.port, cfg.from.as_str()),
            (SmtpTls::None, 1025, DEV_MAIL_FROM)
        );
    }

    #[test]
    fn production_needs_tls_and_a_sender() {
        let host = ("SMTP_HOST", "smtp.example.test");
        let err = MailConfig::from_lookup(&lookup(&[host]), AppEnv::Production).unwrap_err();
        assert!(matches!(err, ConfigError::Missing("SMTP_TLS")));
        let err =
            MailConfig::from_lookup(&lookup(&[host, ("SMTP_TLS", "none")]), AppEnv::Production)
                .unwrap_err();
        assert!(matches!(
            err,
            ConfigError::Invalid {
                name: "SMTP_TLS",
                ..
            }
        ));
        let err = MailConfig::from_lookup(
            &lookup(&[host, ("SMTP_TLS", "starttls")]),
            AppEnv::Production,
        )
        .unwrap_err();
        assert!(matches!(err, ConfigError::Missing("MAIL_FROM")));
        let cfg = MailConfig::from_lookup(
            &lookup(&[
                host,
                ("SMTP_TLS", "tls"),
                ("MAIL_FROM", "Medina <po@example.test>"),
            ]),
            AppEnv::Production,
        )
        .unwrap()
        .smtp
        .unwrap();
        assert_eq!((cfg.tls, cfg.port), (SmtpTls::Tls, 465));
    }

    #[test]
    fn smtp_credentials_come_in_pairs_and_the_password_is_never_printed() {
        let base = [("SMTP_HOST", "smtp.example.test"), ("SMTP_TLS", "starttls")];
        let err = MailConfig::from_lookup(
            &lookup(&[base[0], base[1], ("SMTP_USERNAME", "medina")]),
            AppEnv::Development,
        )
        .unwrap_err();
        assert!(matches!(err, ConfigError::Missing("SMTP_PASSWORD")));
        let cfg = MailConfig::from_lookup(
            &lookup(&[
                base[0],
                base[1],
                ("SMTP_USERNAME", "medina"),
                ("SMTP_PASSWORD", "hunter2-secret"),
                ("SMTP_PORT", "2525"),
            ]),
            AppEnv::Development,
        )
        .unwrap();
        let smtp = cfg.smtp.as_ref().unwrap();
        assert_eq!((smtp.port, smtp.tls), (2525, SmtpTls::StartTls));
        assert!(!format!("{cfg:?}").contains("hunter2"));
        assert!(
            MailConfig::from_lookup(
                &lookup(&[base[0], ("SMTP_TLS", "ssl")]),
                AppEnv::Development
            )
            .is_err()
        );
    }
}
