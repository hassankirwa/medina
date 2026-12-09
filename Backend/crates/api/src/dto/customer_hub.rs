//! Customer hub shapes (plan `customer-hub`, H1): the customer page's summary and the
//! documents kept with a customer.

use medina_application::customer_hub::CustomerHubSummary;
use medina_application::ports::customer_hub::CustomerDocument;
use medina_domain::sales::customers::{DocumentKind, LicenceStatus};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::credit::CreditSummaryDto;
use crate::dto::customers::{
    CustomerStatusDto, CustomerTypeDto, DocumentStyleDto, PaymentTermsDto,
};
use crate::dto::prices::PriceLevelDto;

/// Where a customer's pharmacy board licence stands today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LicenceStatusDto {
    /// No expiry date recorded.
    None,
    Ok,
    /// Expires within 30 days: warn.
    Expiring,
    /// Expired: confirming an order is blocked unless a head of branch overrides it (once
    /// orders exist).
    Expired,
}

impl From<LicenceStatus> for LicenceStatusDto {
    fn from(s: LicenceStatus) -> Self {
        match s {
            LicenceStatus::None => Self::None,
            LicenceStatus::Ok => Self::Ok,
            LicenceStatus::Expiring => Self::Expiring,
            LicenceStatus::Expired => Self::Expired,
        }
    }
}

/// Where the balance and age bands come from: `recorded` (finance's recorded balances, BD-48)
/// until the finance ledger takes over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountSourceDto {
    Recorded,
}

/// How much each tab of the customer page holds.
#[derive(Debug, Serialize, ToSchema)]
pub struct HubCountsDto {
    pub contacts: i64,
    pub addresses: i64,
    pub documents: i64,
    /// Agreements active today; null when the caller may not read agreements.
    pub active_agreements: Option<i64>,
    pub open_limit_request: bool,
}

/// The customer page's header and tab counts, in one call.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerHubSummaryDto {
    pub id: Uuid,
    #[schema(example = "CUS-00118")]
    pub code: String,
    pub name: String,
    pub customer_type: CustomerTypeDto,
    pub status: CustomerStatusDto,
    pub status_reason: Option<String>,
    pub home_branch_id: Option<Uuid>,
    pub home_branch_name: Option<String>,
    pub price_level: PriceLevelDto,
    pub payment_terms: PaymentTermsDto,
    /// `plain`: documents carry no Medina branding (BD-58).
    pub document_style: DocumentStyleDto,
    pub synthetic: bool,
    pub version: i32,
    /// Today at the home branch (`YYYY-MM-DD`).
    pub today: String,
    pub ppb_licence: Option<String>,
    pub ppb_licence_expires_on: Option<String>,
    pub licence_status: LicenceStatusDto,
    /// Days until the licence expires, negative once expired; null without a date.
    pub licence_days_left: Option<i64>,
    pub balance_source: AccountSourceDto,
    /// Limit, balance (as of), open orders, used, available, overdue; the age bands only for
    /// `customers.credit.manage` or `customers.credit.approve` holders (BD-51).
    pub credit: CreditSummaryDto,
    pub counts: HubCountsDto,
}

fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

impl From<CustomerHubSummary> for CustomerHubSummaryDto {
    fn from(s: CustomerHubSummary) -> Self {
        let c = s.customer;
        Self {
            id: c.id.as_uuid(),
            code: c.code,
            name: c.name,
            customer_type: c.customer_type.into(),
            status: c.status.into(),
            status_reason: c.status_reason,
            home_branch_id: c.home_branch_id.map(|b| b.as_uuid()),
            home_branch_name: c.home_branch_name,
            price_level: c.price_level.into(),
            payment_terms: c.payment_terms.into(),
            document_style: c.document_style.into(),
            synthetic: c.synthetic,
            version: c.version,
            today: s.today.to_string(),
            ppb_licence: c.ppb_licence,
            ppb_licence_expires_on: c.ppb_licence_expires_on.map(|d| d.to_string()),
            licence_status: s.licence_status.into(),
            licence_days_left: s.licence_days_left,
            balance_source: AccountSourceDto::Recorded,
            credit: CreditSummaryDto::new(&s.figures, s.credit_detail),
            counts: HubCountsDto {
                contacts: count(s.counts.contacts),
                addresses: count(s.counts.addresses),
                documents: s.counts.documents,
                active_agreements: s.counts.active_agreements.map(count),
                open_limit_request: s.counts.open_limit_request,
            },
        }
    }
}

/// What a document kept with a customer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKindDto {
    Licence,
    AgreementScan,
    Other,
}

impl From<DocumentKindDto> for DocumentKind {
    fn from(k: DocumentKindDto) -> Self {
        match k {
            DocumentKindDto::Licence => Self::Licence,
            DocumentKindDto::AgreementScan => Self::AgreementScan,
            DocumentKindDto::Other => Self::Other,
        }
    }
}

impl From<DocumentKind> for DocumentKindDto {
    fn from(k: DocumentKind) -> Self {
        match k {
            DocumentKind::Licence => Self::Licence,
            DocumentKind::AgreementScan => Self::AgreementScan,
            DocumentKind::Other => Self::Other,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerDocumentDto {
    pub id: Uuid,
    pub kind: DocumentKindDto,
    #[schema(example = "ppb-licence-2027.pdf")]
    pub file_name: String,
    #[schema(example = "application/pdf")]
    pub content_type: String,
    pub size_bytes: i64,
    pub note: Option<String>,
    pub uploaded_by: Uuid,
    pub uploaded_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub uploaded_at: OffsetDateTime,
    /// The caller may remove it: they uploaded it, or they are a super administrator.
    pub can_remove: bool,
}

impl CustomerDocumentDto {
    pub fn new(d: CustomerDocument, can_remove: bool) -> Self {
        Self {
            id: d.id.as_uuid(),
            kind: d.kind.into(),
            file_name: d.file_name,
            content_type: d.content_type,
            size_bytes: i64::from(d.size_bytes),
            note: d.note,
            uploaded_by: d.uploaded_by.as_uuid(),
            uploaded_by_name: d.uploaded_by_name,
            uploaded_at: d.uploaded_at,
            can_remove,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerDocumentList {
    /// Newest first.
    pub items: Vec<CustomerDocumentDto>,
}
