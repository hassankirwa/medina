//! Customer hub store (plan `customer-hub`, H1): documents kept with a customer and the counts
//! the customer page's tabs show.

use medina_domain::sales::customers::DocumentKind;
use medina_domain::shared::ids::{CustomerDocumentId, CustomerId, OrganizationId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// A document kept with a customer, without its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomerDocument {
    pub id: CustomerDocumentId,
    pub customer_id: CustomerId,
    pub kind: DocumentKind,
    pub file_name: String,
    /// `application/pdf`, `image/jpeg` or `image/png`, read from the bytes.
    pub content_type: String,
    pub size_bytes: i32,
    /// Hex SHA-256 of the bytes.
    pub sha256: String,
    pub note: Option<String>,
    pub uploaded_by: UserId,
    pub uploaded_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub uploaded_at: OffsetDateTime,
}

/// A checked document to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewDocument {
    pub kind: DocumentKind,
    pub file_name: String,
    pub content_type: &'static str,
    pub sha256: String,
    pub note: Option<String>,
    pub content: Vec<u8>,
}

pub trait CustomerDocumentStore: Send + Sync {
    /// Stores the document and audits it on the customer. `DUPLICATE_DOCUMENT` when the
    /// customer already has a document with the same bytes.
    fn add_document(
        &self,
        meta: &CommandMeta,
        customer: CustomerId,
        document: &NewDocument,
    ) -> impl Future<Output = AppResult<CustomerDocument>> + Send;

    /// Newest first.
    fn list_documents(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<Vec<CustomerDocument>>> + Send;

    fn count_documents(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
    ) -> impl Future<Output = AppResult<i64>> + Send;

    fn get_document(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        id: CustomerDocumentId,
    ) -> impl Future<Output = AppResult<Option<CustomerDocument>>> + Send;

    /// The document with its bytes.
    fn document_content(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        id: CustomerDocumentId,
    ) -> impl Future<Output = AppResult<Option<(CustomerDocument, Vec<u8>)>>> + Send;

    /// Deletes the document and audits it on the customer (the event keeps its details, not
    /// its bytes).
    fn remove_document(
        &self,
        meta: &CommandMeta,
        customer: CustomerId,
        id: CustomerDocumentId,
    ) -> impl Future<Output = AppResult<()>> + Send;
}
