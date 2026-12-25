//! Who is acting, in which organization, and how a command is deduplicated.

use medina_domain::shared::ids::{OrganizationId, UserId};
use serde::{Deserialize, Serialize};

/// The actor recorded on audit events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Actor {
    /// An authenticated user, with the identity-provider session they acted through.
    User {
        user_id: UserId,
        session_id: Option<String>,
    },
    /// An operator running the `medina` CLI with direct database access.
    OperatorCli { label: String },
    /// A paired device acting on its own, such as the payment checker phone (finance F2).
    Service { label: String },
}

impl Actor {
    pub fn user_id(&self) -> Option<UserId> {
        match self {
            Actor::User { user_id, .. } => Some(*user_id),
            Actor::OperatorCli { .. } | Actor::Service { .. } => None,
        }
    }
}

/// Client-supplied deduplication for a state-changing command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdempotencyKey {
    /// The key from the `Idempotency-Key` header (1–200 visible ASCII characters).
    pub key: String,
    /// SHA-256 (hex) of the operation and its canonical request body.
    pub request_hash: String,
}

/// Everything a store needs to perform one command atomically with its audit event.
#[derive(Debug, Clone)]
pub struct CommandMeta {
    pub organization_id: OrganizationId,
    pub actor: Actor,
    pub request_id: Option<String>,
    pub idempotency: Option<IdempotencyKey>,
}

/// Bounded cursor pagination over time-ordered (UUIDv7) IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    pub limit: u32,
    pub after: Option<uuid::Uuid>,
}

impl Page {
    pub const DEFAULT_LIMIT: u32 = 50;
    pub const MAX_LIMIT: u32 = 200;

    pub fn new(limit: Option<u32>, after: Option<uuid::Uuid>) -> Result<Self, crate::AppError> {
        let limit = limit.unwrap_or(Self::DEFAULT_LIMIT);
        if !(1..=Self::MAX_LIMIT).contains(&limit) {
            return Err(crate::AppError::field(
                "limit",
                format!("must be between 1 and {}", Self::MAX_LIMIT),
            ));
        }
        Ok(Self { limit, after })
    }
}

/// One page of results plus the cursor for the next page (absent on the last page).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paged<T> {
    pub items: Vec<T>,
    pub next_cursor: Option<uuid::Uuid>,
}
