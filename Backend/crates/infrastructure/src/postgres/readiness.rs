//! Readiness: database reachable and every embedded migration applied.

use std::collections::HashSet;

use medina_application::ports::readiness::{DependencyCheck, ReadinessProbe};
use sqlx::PgPool;

use super::MIGRATOR;

#[derive(Clone)]
pub struct PgReadiness {
    pool: PgPool,
}

impl PgReadiness {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn check_database(&self) -> DependencyCheck {
        match sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&self.pool)
            .await
        {
            Ok(_) => DependencyCheck {
                name: "database",
                ok: true,
                detail: "reachable".into(),
            },
            Err(error) => {
                tracing::warn!(%error, "readiness: database unreachable");
                DependencyCheck {
                    name: "database",
                    ok: false,
                    detail: "unreachable".into(),
                }
            }
        }
    }

    async fn check_schema(&self) -> DependencyCheck {
        let applied = super::applied_migration_versions(&self.pool).await;
        let applied: HashSet<i64> = match applied {
            Ok(rows) => rows.into_iter().collect(),
            Err(error) => {
                tracing::warn!(%error, "readiness: migration table unavailable");
                return DependencyCheck {
                    name: "schema",
                    ok: false,
                    detail: "migrations not applied".into(),
                };
            }
        };
        let pending = MIGRATOR
            .iter()
            .filter(|m| m.migration_type.is_up_migration() && !applied.contains(&m.version))
            .count();
        if pending == 0 {
            DependencyCheck {
                name: "schema",
                ok: true,
                detail: "up to date".into(),
            }
        } else {
            DependencyCheck {
                name: "schema",
                ok: false,
                detail: format!("{pending} pending migration(s)"),
            }
        }
    }
}

impl ReadinessProbe for PgReadiness {
    async fn check(&self) -> Vec<DependencyCheck> {
        let database = self.check_database().await;
        if !database.ok {
            return vec![
                database,
                DependencyCheck {
                    name: "schema",
                    ok: false,
                    detail: "not checked".into(),
                },
            ];
        }
        let schema = self.check_schema().await;
        vec![database, schema]
    }
}
