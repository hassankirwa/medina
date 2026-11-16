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
    fn unknown_log_format_is_rejected() {
        assert!(LogConfig::from_lookup(&lookup(&[("LOG_FORMAT", "xml")])).is_err());
    }
}
