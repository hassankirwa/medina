//! The customer page as the hub (plan `customer-hub`, H1; BD-56): one summary for the page's
//! header and tabs, and documents kept with the customer.
//!
//! - The summary reads the customer, its credit figures, its licence status and how much each
//!   tab holds, in one call. The balance and age bands come from a [`BalanceSource`]: today the
//!   balances finance records (BD-48); the finance ledger once it is live, with nothing else on
//!   the page changing. The credit arithmetic is Phase 2's (`credit::figures` and the domain's
//!   `credit::position`), not repeated here. Age bands only for credit roles (BD-51).
//! - Documents (a licence scan, a signed agreement) are PDF, JPEG or PNG up to 10 MiB, typed
//!   by their bytes. Whoever reads customers lists and downloads them; uploading needs
//!   `customers.manage` at the home branch; only the uploader or a super administrator removes
//!   one. Each upload and removal is audited on the customer.

use medina_domain::identity::Permission;
use medina_domain::sales::customers::{
    self, DocumentKind, LicenceStatus, MAX_DOCUMENT_BYTES, licence_status,
};
use medina_domain::shared::ids::{CustomerDocumentId, CustomerId};
use sha2::{Digest, Sha256};
use time::Date;

use crate::credit;
use crate::customers::{get_customer, require_for};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::credit::{CreditFigures, CreditStore};
use crate::ports::customer_hub::{CustomerDocument, CustomerDocumentStore, NewDocument};
use crate::ports::customers::{Customer, CustomerStore};
use crate::ports::pricing::PriceStore;
use crate::ports::store::OrganizationStore;
use crate::price_agreements::{self, AgreementQuery, AgreementStatus};

/// Where a customer's balance and age bands come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BalanceSource {
    /// The latest balance finance recorded by hand or from a balance file (BD-48).
    Recorded,
    // Ledger: the finance sub-ledger, from its cut-over date (plan `customer-hub` §3).
}

impl BalanceSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recorded => "recorded",
        }
    }
}

/// The source in force. One place to switch at the finance cut-over.
pub const BALANCE_SOURCE: BalanceSource = BalanceSource::Recorded;

/// A customer's credit figures from `source`.
async fn figures_from<S: CreditStore>(
    source: BalanceSource,
    store: &S,
    principal: &Principal,
    id: CustomerId,
) -> AppResult<CreditFigures> {
    match source {
        BalanceSource::Recorded => Ok(credit::figures(store, principal, &[id])
            .await?
            .remove(&id)
            .unwrap_or_default()),
    }
}

/// How much each tab of the customer page holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabCounts {
    pub contacts: usize,
    pub addresses: usize,
    pub documents: i64,
    /// Agreements active today; `None` when the caller may not read agreements.
    pub active_agreements: Option<usize>,
    pub open_limit_request: bool,
}

/// The customer page's header and tab counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerHubSummary {
    pub customer: Customer,
    /// Today at the customer's home branch (the main warehouse for a walk-in account).
    pub today: Date,
    pub licence_status: LicenceStatus,
    /// Days until the licence expires (negative once expired); `None` without a date.
    pub licence_days_left: Option<i64>,
    pub balance_source: BalanceSource,
    pub figures: CreditFigures,
    /// The caller sees the age bands (BD-51).
    pub credit_detail: bool,
    pub counts: TabCounts,
}

/// The customer page's header in one call. Requires `customers.read`.
pub async fn summary<S>(
    store: &S,
    principal: &Principal,
    id: CustomerId,
) -> AppResult<CustomerHubSummary>
where
    S: CustomerStore + CreditStore + PriceStore + OrganizationStore + CustomerDocumentStore,
{
    let customer = get_customer(store, principal, id).await?;
    let org = principal.organization_id();
    let today = store.local_date(org, customer.home_branch_id).await?;
    let figures = figures_from(BALANCE_SOURCE, store, principal, id).await?;
    let active_agreements = match price_agreements::list_agreements(
        store,
        principal,
        &AgreementQuery {
            customer: Some(id),
            status: Some(AgreementStatus::Active),
            ..AgreementQuery::default()
        },
    )
    .await
    {
        Ok(found) => Some(found.len()),
        Err(AppError::Forbidden(_)) => None,
        Err(e) => return Err(e),
    };
    let documents = store.count_documents(org, id).await?;
    let expires = customer.ppb_licence_expires_on;
    Ok(CustomerHubSummary {
        today,
        licence_status: licence_status(expires, today),
        licence_days_left: expires.map(|d| (d - today).whole_days()),
        balance_source: BALANCE_SOURCE,
        credit_detail: credit::reads_detail(principal),
        counts: TabCounts {
            contacts: customer.contacts.len(),
            addresses: customer.addresses.len(),
            documents,
            active_agreements,
            open_limit_request: figures.pending.is_some(),
        },
        figures,
        customer,
    })
}

fn checked(e: customers::CustomerError) -> AppError {
    AppError::field(e.field, e.message)
}

/// Keeps a document with a customer. Requires `customers.manage` at the home branch. The type
/// comes from the bytes; the same bytes twice on one customer are `DUPLICATE_DOCUMENT`.
#[allow(clippy::too_many_arguments)]
pub async fn upload_document<S: CustomerStore + CustomerDocumentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: CustomerId,
    kind: DocumentKind,
    file_name: &str,
    note: Option<&str>,
    content: &[u8],
) -> AppResult<CustomerDocument> {
    principal.require_somewhere(Permission::CustomersManage)?;
    let customer = get_customer(store, principal, id).await?;
    require_for(
        principal,
        Permission::CustomersManage,
        customer.home_branch_id,
    )?;
    let file_name = customers::document_file_name(file_name).map_err(checked)?;
    let note = customers::document_note(note).map_err(checked)?;
    let content_type = customers::document_content_type(content).map_err(checked)?;
    debug_assert!(content.len() <= MAX_DOCUMENT_BYTES);
    let document = NewDocument {
        kind,
        file_name,
        content_type,
        sha256: hex::encode(Sha256::digest(content)),
        note,
        content: content.to_vec(),
    };
    store
        .add_document(&principal.command(request_id, None), id, &document)
        .await
}

/// A customer's documents, newest first. Requires `customers.read`.
pub async fn list_documents<S: CustomerStore + CustomerDocumentStore>(
    store: &S,
    principal: &Principal,
    id: CustomerId,
) -> AppResult<Vec<CustomerDocument>> {
    get_customer(store, principal, id).await?;
    store.list_documents(principal.organization_id(), id).await
}

/// A document with its bytes, to download. Requires `customers.read`.
pub async fn document_content<S: CustomerStore + CustomerDocumentStore>(
    store: &S,
    principal: &Principal,
    id: CustomerId,
    document: CustomerDocumentId,
) -> AppResult<(CustomerDocument, Vec<u8>)> {
    get_customer(store, principal, id).await?;
    store
        .document_content(principal.organization_id(), id, document)
        .await?
        .ok_or(AppError::NotFound("document"))
}

/// Whether the caller may remove a document: its uploader or a super administrator.
pub fn may_remove(principal: &Principal, document: &CustomerDocument) -> bool {
    document.uploaded_by == principal.user_id || principal.roles.iter().any(|r| r == "super_admin")
}

/// Removes a document. Only its uploader or a super administrator, who must still read
/// customers.
pub async fn remove_document<S: CustomerStore + CustomerDocumentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: CustomerId,
    document: CustomerDocumentId,
) -> AppResult<()> {
    get_customer(store, principal, id).await?;
    let found = store
        .get_document(principal.organization_id(), id, document)
        .await?
        .ok_or(AppError::NotFound("document"))?;
    if !may_remove(principal, &found) {
        return Err(AppError::Forbidden(
            "only the uploader or a super administrator removes a document".into(),
        ));
    }
    store
        .remove_document(&principal.command(request_id, None), id, document)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::identity::Access;
    use medina_domain::shared::ids::UserId;
    use time::OffsetDateTime;

    fn document(by: UserId) -> CustomerDocument {
        CustomerDocument {
            id: CustomerDocumentId::new(),
            customer_id: CustomerId::new(),
            kind: DocumentKind::Licence,
            file_name: "licence.pdf".into(),
            content_type: "application/pdf".into(),
            size_bytes: 10,
            sha256: "0".repeat(64),
            note: None,
            uploaded_by: by,
            uploaded_by_name: None,
            uploaded_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    #[test]
    fn only_the_uploader_or_a_super_admin_removes_a_document() {
        let mut p = Principal::for_tests(Access::new(
            std::iter::empty(),
            medina_domain::identity::BranchScope::Only(std::collections::BTreeSet::new()),
        ));
        assert!(may_remove(&p, &document(p.user_id)));
        assert!(!may_remove(&p, &document(UserId::new())));
        p.roles = vec!["super_admin".into()];
        assert!(may_remove(&p, &document(UserId::new())));
    }

    #[test]
    fn the_balance_comes_from_recorded_balances_until_the_ledger() {
        assert_eq!(BALANCE_SOURCE, BalanceSource::Recorded);
        assert_eq!(BALANCE_SOURCE.as_str(), "recorded");
    }
}
