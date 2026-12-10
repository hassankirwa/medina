//! Customer store (plan `sales-customers`, phase 1): customers, their contacts and delivery
//! addresses, and the branches' delivery routes.

use medina_domain::pricing::PriceLevel;
use medina_domain::sales::customers::{
    AddressLines, Contact, CustomerStatus, CustomerType, DocumentStyle, PaymentTerms, StatusSource,
    Weekday,
};
use medina_domain::shared::ids::{BranchId, CustomerId, DeliveryRouteId, OrganizationId};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

/// A delivery route of a branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRoute {
    pub id: DeliveryRouteId,
    pub branch_id: BranchId,
    pub code: String,
    pub name: String,
    pub active: bool,
}

/// A delivery address as stored, with its route's code and name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub label: String,
    pub address: String,
    pub town: Option<String>,
    pub route_id: Option<DeliveryRouteId>,
    pub route_code: Option<String>,
    pub route_name: Option<String>,
    pub delivery_days: Vec<Weekday>,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Customer {
    pub id: CustomerId,
    /// CUS-00001.
    pub code: String,
    pub name: String,
    pub customer_type: CustomerType,
    pub kra_pin: Option<String>,
    pub ppb_licence: Option<String>,
    /// The licence is valid through this day.
    pub ppb_licence_expires_on: Option<Date>,
    /// `None` only for a walk-in account, which serves every branch.
    pub home_branch_id: Option<BranchId>,
    pub home_branch_name: Option<String>,
    pub price_level: PriceLevel,
    pub payment_terms: PaymentTerms,
    pub document_style: DocumentStyle,
    pub status: CustomerStatus,
    pub status_reason: Option<String>,
    /// Who set the status: a person or the finance credit rules (plan `finance` phase 8).
    pub status_source: StatusSource,
    pub notes: Option<String>,
    pub legacy_code: Option<String>,
    pub synthetic: bool,
    /// In order.
    pub contacts: Vec<Contact>,
    /// In order; one is the default when there are any.
    pub addresses: Vec<Address>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// One row of the customer list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomerSummary {
    pub id: CustomerId,
    pub code: String,
    pub name: String,
    pub customer_type: CustomerType,
    pub home_branch_id: Option<BranchId>,
    pub home_branch_name: Option<String>,
    pub price_level: PriceLevel,
    pub payment_terms: PaymentTerms,
    pub status: CustomerStatus,
    pub status_reason: Option<String>,
    /// From the default delivery address.
    pub town: Option<String>,
    pub route_code: Option<String>,
    pub route_name: Option<String>,
    /// The primary orders contact's number, else the first contact's that has one.
    pub primary_phone: Option<String>,
    pub contacts_count: i64,
    pub ppb_licence_expires_on: Option<Date>,
    pub synthetic: bool,
}

/// A delivery address to write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewAddress {
    pub lines: AddressLines,
    pub route_id: Option<DeliveryRouteId>,
    pub is_default: bool,
}

/// Every field of a customer as written on create and on edit (an edit replaces them all).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CustomerFields {
    pub name: String,
    pub name_key: String,
    pub customer_type: CustomerType,
    pub kra_pin: Option<String>,
    pub ppb_licence: Option<String>,
    pub ppb_licence_expires_on: Option<Date>,
    pub home_branch_id: Option<BranchId>,
    pub price_level: PriceLevel,
    pub payment_terms: PaymentTerms,
    pub document_style: DocumentStyle,
    pub notes: Option<String>,
    pub legacy_code: Option<String>,
    pub contacts: Vec<Contact>,
    pub addresses: Vec<NewAddress>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomerFilter {
    /// Checked text in search form: a word of the code or name starts with it.
    pub text: Option<String>,
    /// National digits of a phone number the text may be (`712345`).
    pub phone_digits: Option<String>,
    pub home_branch: Option<BranchId>,
    pub customer_type: Option<CustomerType>,
    pub route: Option<DeliveryRouteId>,
    pub status: Option<CustomerStatus>,
    /// Only customers whose latest balance is above their credit limit.
    pub over_limit: bool,
    /// Only customers whose licence expires within 30 days, or has expired, on `today`.
    pub licence: Option<LicenceFilter>,
    /// The organization's local date, set with `licence`.
    pub today: Option<Date>,
}

/// Customers by licence expiry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LicenceFilter {
    /// Expires within 30 days, not yet expired.
    Expiring,
    Expired,
}

/// What a new or edited customer is compared on for possible duplicates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DuplicateProbe {
    pub name_key: String,
    pub kra_pin: Option<String>,
    /// E.164.
    pub phones: Vec<String>,
    /// The customer being edited, never its own duplicate.
    pub exclude: Option<CustomerId>,
}

/// Why another customer may be the same business.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateReason {
    SameName,
    SamePhone,
    SameKraPin,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateCandidate {
    pub id: CustomerId,
    pub code: String,
    pub name: String,
    pub home_branch_name: Option<String>,
    pub status: CustomerStatus,
    pub reasons: Vec<DuplicateReason>,
}

/// What creating a customer came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateOutcome {
    Created(Box<Customer>),
    /// Nothing was written: these customers may be the same business.
    PossibleDuplicates(Vec<DuplicateCandidate>),
}

pub trait CustomerStore: Send + Sync {
    /// Numbers the customer, writes its contacts and addresses, and audits it. With `probe`,
    /// first looks for possible duplicates (after the idempotency claim, so a retry replays
    /// the customer it created instead of finding it as a duplicate).
    fn create_customer(
        &self,
        meta: &CommandMeta,
        fields: &CustomerFields,
        synthetic: bool,
        probe: Option<&DuplicateProbe>,
    ) -> impl Future<Output = AppResult<CreateOutcome>> + Send;

    /// Replaces every field, contact and address; `VersionConflict` when stale.
    fn update_customer(
        &self,
        meta: &CommandMeta,
        id: CustomerId,
        expected_version: i32,
        fields: &CustomerFields,
    ) -> impl Future<Output = AppResult<Customer>> + Send;

    fn set_status(
        &self,
        meta: &CommandMeta,
        id: CustomerId,
        expected_version: i32,
        status: CustomerStatus,
        reason: &str,
    ) -> impl Future<Output = AppResult<Customer>> + Send;

    /// The finance credit rules' status path (plan `finance` phase 8.1, rule 1): holds an
    /// active customer (`to` on hold) or releases a hold the rules placed (`to` active), with
    /// the reason and the facts behind it, as the service `service:credit-rules`. Checked again
    /// under the customer's row lock: a blocked customer, a person's hold or a customer already
    /// so is left alone (`None`). Raises the version, so a stale form gets 409; keeps
    /// `updated_by`; writes the history and a service audit event. `seen` is the latest status
    /// change when the rules read the facts: a later change (a person's release during the
    /// run) leaves the customer alone too.
    fn apply_credit_rule_status(
        &self,
        organization: OrganizationId,
        id: CustomerId,
        to: CustomerStatus,
        reason: &str,
        facts: &serde_json::Value,
        seen: Option<uuid::Uuid>,
    ) -> impl Future<Output = AppResult<Option<Customer>>> + Send;

    fn get_customer(
        &self,
        organization: OrganizationId,
        id: CustomerId,
    ) -> impl Future<Output = AppResult<Option<Customer>>> + Send;

    /// By name.
    fn list_customers(
        &self,
        organization: OrganizationId,
        filter: &CustomerFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<CustomerSummary>>> + Send;

    /// Up to 10 customers sharing the name key, a phone or the KRA PIN.
    fn find_duplicates(
        &self,
        organization: OrganizationId,
        probe: &DuplicateProbe,
    ) -> impl Future<Output = AppResult<Vec<DuplicateCandidate>>> + Send;

    /// Active and inactive routes, by code; with `branch`, only that branch's.
    fn list_routes(
        &self,
        organization: OrganizationId,
        branch: Option<BranchId>,
    ) -> impl Future<Output = AppResult<Vec<DeliveryRoute>>> + Send;

    /// Adds a route, or returns the one with this code (development seed only).
    fn ensure_route(
        &self,
        organization: OrganizationId,
        branch: BranchId,
        code: &str,
        name: &str,
    ) -> impl Future<Output = AppResult<DeliveryRoute>> + Send;
}
