//! Liveness and readiness queries.

use serde::Serialize;

use crate::ports::readiness::{DependencyCheck, ReadinessProbe};

#[derive(Debug, Clone, Serialize)]
pub struct ReadinessReport {
    pub ready: bool,
    pub checks: Vec<DependencyCheck>,
}

/// Ready only when every required dependency reports healthy.
pub async fn readiness<P: ReadinessProbe>(probe: &P) -> ReadinessReport {
    let checks = probe.check().await;
    let ready = !checks.is_empty() && checks.iter().all(|c| c.ok);
    ReadinessReport { ready, checks }
}
