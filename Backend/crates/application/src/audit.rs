//! Reading audit evidence.

use medina_domain::identity::Permission;

use crate::context::{Page, Paged};
use crate::error::AppResult;
use crate::identity::Principal;
use crate::ports::store::{AuditEvent, AuditFilter, AuditStore};

pub async fn list_events<S: AuditStore>(
    store: &S,
    principal: &Principal,
    filter: &AuditFilter,
    page: Page,
) -> AppResult<Paged<AuditEvent>> {
    principal.require(Permission::AuditRead)?;
    store
        .list_audit_events(principal.organization_id(), filter, page)
        .await
}
