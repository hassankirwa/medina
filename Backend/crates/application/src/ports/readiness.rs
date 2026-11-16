use serde::Serialize;

/// Result of checking one required dependency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DependencyCheck {
    pub name: &'static str,
    pub ok: bool,
    /// Operator-safe description. Never contains SQL, credentials or connection strings.
    pub detail: String,
}

/// Checks the dependencies the process needs to serve traffic.
pub trait ReadinessProbe: Send + Sync {
    fn check(&self) -> impl Future<Output = Vec<DependencyCheck>> + Send;
}
