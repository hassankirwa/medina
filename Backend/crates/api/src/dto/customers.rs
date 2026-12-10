//! Customer shapes (plan `sales-customers`, phase 1).

use crate::dto::credit::CreditSummaryDto;
use medina_application::customers::{AddressInput, ContactInput, CustomerInput};
use medina_application::ports::credit::CreditFigures;
use medina_application::ports::customers::{
    Address, Customer, CustomerSummary, DeliveryRoute, DuplicateCandidate, DuplicateReason,
    LicenceFilter,
};
use medina_domain::sales::customers::{
    Contact, ContactPurpose, CustomerStatus, CustomerType, DocumentStyle, PaymentTerms,
    StatusSource, Weekday,
};
use medina_domain::shared::ids::{BranchId, CustomerContactId, DeliveryRouteId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::prices::PriceLevelDto;

/// A DTO enum mirroring a domain enum, variant for variant, with conversions both ways.
macro_rules! mirror {
    ($(#[$meta:meta])* $dto:ident <=> $domain:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $dto { $($variant),+ }

        impl From<$dto> for $domain {
            fn from(v: $dto) -> Self {
                match v { $($dto::$variant => Self::$variant),+ }
            }
        }

        impl From<$domain> for $dto {
            fn from(v: $domain) -> Self {
                match v { $($domain::$variant => Self::$variant),+ }
            }
        }
    };
}

mirror!(
    /// `walk_in` is the counter's cash account: it has no home branch. `retail_outlet` is a
    /// shop without a pharmacy licence: it buys general sale products only (BD-58).
    CustomerTypeDto <=> CustomerType { Pharmacy, Clinic, Hospital, WalkIn, RetailOutlet }
);
mirror!(
    /// `plain`: the customer's quotations, order confirmations and share texts carry no Medina
    /// name, logo, address or contacts (BD-58).
    DocumentStyleDto <=> DocumentStyle { Branded, Plain }
);
mirror!(
    /// How long the customer has to pay: cash, or 7, 14, 30 or 60 days.
    PaymentTermsDto <=> PaymentTerms { Cash, Days7, Days14, Days30, Days60 }
);
mirror!(
    /// `on_hold`: new orders are saved as drafts but not confirmed. `blocked`: no new orders.
    CustomerStatusDto <=> CustomerStatus { Active, OnHold, Blocked }
);
mirror!(
    /// Who set a customer's status: a person, or the finance credit rules.
    StatusSourceDto <=> StatusSource { Person, CreditRule }
);
mirror!(
    /// What a contact is called about; each purpose has at most one primary contact.
    ContactPurposeDto <=> ContactPurpose { Orders, Accounts, Deliveries, Owner }
);
mirror!(
    WeekdayDto <=> Weekday { Mon, Tue, Wed, Thu, Fri, Sat, Sun }
);
mirror!(
    /// Why another customer may be the same business.
    DuplicateReasonDto <=> DuplicateReason { SameName, SamePhone, SameKraPin }
);

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CustomerContactRequest {
    /// On an edit, the contact's `id` as read: it keeps the same id. Absent for a new one.
    pub id: Option<Uuid>,
    #[schema(example = "Amina Hassan")]
    pub name: String,
    pub purpose: ContactPurposeDto,
    /// A Kenyan number in any common form (`0712 345 678`, `+254712345678`).
    #[schema(example = "0712 345 678")]
    pub phone: Option<String>,
    pub email: Option<String>,
    /// The one to call first for this purpose.
    #[serde(default)]
    pub is_primary: bool,
    /// Customer statements go to this contact.
    #[serde(default)]
    pub receives_statements: bool,
    /// Invoices go to this contact.
    #[serde(default)]
    pub receives_invoices: bool,
}

impl From<&CustomerContactRequest> for ContactInput {
    fn from(c: &CustomerContactRequest) -> Self {
        Self {
            id: c.id.map(CustomerContactId::from_uuid),
            name: c.name.clone(),
            purpose: c.purpose.into(),
            phone: c.phone.clone(),
            email: c.email.clone(),
            is_primary: c.is_primary,
            receives_statements: c.receives_statements,
            receives_invoices: c.receives_invoices,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CustomerAddressRequest {
    #[schema(example = "Main shop")]
    pub label: String,
    #[schema(example = "Links Road, Nyali")]
    pub address: String,
    #[schema(example = "Mombasa")]
    pub town: Option<String>,
    /// One of `GET /delivery-routes`.
    pub route_id: Option<Uuid>,
    #[serde(default)]
    pub delivery_days: Vec<WeekdayDto>,
    /// At most one; the first address is the default when none is.
    #[serde(default)]
    pub is_default: bool,
}

/// A customer as typed: for creating one, and for editing one (every field is replaced).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CustomerRequest {
    /// Only on an edit: the `version` you last read.
    pub expected_version: Option<i32>,
    #[schema(example = "Coast Care Pharmacy")]
    pub name: String,
    pub customer_type: CustomerTypeDto,
    /// A letter, 9 digits, a letter.
    #[schema(example = "P051234567X")]
    pub kra_pin: Option<String>,
    pub ppb_licence: Option<String>,
    /// `YYYY-MM-DD`: the licence is valid through this day. The customer page warns 30 days
    /// ahead.
    #[schema(example = "2027-06-30")]
    pub ppb_licence_expires_on: Option<String>,
    /// Required except for `walk_in`. Creating or moving a customer needs
    /// `customers.manage` at this branch.
    pub home_branch_id: Option<Uuid>,
    pub price_level: PriceLevelDto,
    pub payment_terms: PaymentTermsDto,
    /// Branded or plain documents (BD-58). Left out: branded on creation, kept as it is on
    /// an edit.
    #[serde(default)]
    pub document_style: Option<DocumentStyleDto>,
    pub notes: Option<String>,
    /// The customer's code in the previous system.
    pub legacy_code: Option<String>,
    /// Up to 200, in order.
    #[serde(default)]
    pub contacts: Vec<CustomerContactRequest>,
    /// Up to 20, in order.
    #[serde(default)]
    pub addresses: Vec<CustomerAddressRequest>,
    /// You saw the `POSSIBLE_DUPLICATE` candidates and this is a different customer.
    #[serde(default)]
    pub confirm_not_duplicate: bool,
}

impl From<&CustomerRequest> for CustomerInput {
    fn from(r: &CustomerRequest) -> Self {
        Self {
            name: r.name.clone(),
            customer_type: r.customer_type.into(),
            kra_pin: r.kra_pin.clone(),
            ppb_licence: r.ppb_licence.clone(),
            ppb_licence_expires_on: r.ppb_licence_expires_on.clone(),
            home_branch_id: r.home_branch_id.map(BranchId::from_uuid),
            price_level: r.price_level.into(),
            payment_terms: r.payment_terms.into(),
            document_style: r.document_style.map(Into::into),
            notes: r.notes.clone(),
            legacy_code: r.legacy_code.clone(),
            contacts: r.contacts.iter().map(Into::into).collect(),
            addresses: r
                .addresses
                .iter()
                .map(|a| AddressInput {
                    label: a.label.clone(),
                    address: a.address.clone(),
                    town: a.town.clone(),
                    route_id: a.route_id.map(DeliveryRouteId::from_uuid),
                    delivery_days: a.delivery_days.iter().map(|d| (*d).into()).collect(),
                    is_default: a.is_default,
                })
                .collect(),
            confirm_not_duplicate: r.confirm_not_duplicate,
        }
    }
}

/// One contact added or edited on its own; the customer's other contacts stay as they are.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ContactChangeRequest {
    /// The customer's `version` you last read.
    pub expected_version: i32,
    #[schema(example = "Amina Hassan")]
    pub name: String,
    pub purpose: ContactPurposeDto,
    #[schema(example = "0712 345 678")]
    pub phone: Option<String>,
    pub email: Option<String>,
    #[serde(default)]
    pub is_primary: bool,
    #[serde(default)]
    pub receives_statements: bool,
    #[serde(default)]
    pub receives_invoices: bool,
}

impl From<&ContactChangeRequest> for ContactInput {
    fn from(c: &ContactChangeRequest) -> Self {
        Self {
            id: None,
            name: c.name.clone(),
            purpose: c.purpose.into(),
            phone: c.phone.clone(),
            email: c.email.clone(),
            is_primary: c.is_primary,
            receives_statements: c.receives_statements,
            receives_invoices: c.receives_invoices,
        }
    }
}

/// Customers by licence expiry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LicenceFilterDto {
    /// Expires within 30 days, not yet expired.
    Expiring,
    Expired,
}

impl From<LicenceFilterDto> for LicenceFilter {
    fn from(v: LicenceFilterDto) -> Self {
        match v {
            LicenceFilterDto::Expiring => Self::Expiring,
            LicenceFilterDto::Expired => Self::Expired,
        }
    }
}

/// Holds, releases, blocks or unblocks a customer.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CustomerStatusRequest {
    pub expected_version: i32,
    pub status: CustomerStatusDto,
    /// Why (1-500 characters).
    #[schema(example = "Overdue KES 12,400.00 not cleared by Friday")]
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerContactDto {
    /// Stays the same while the contact is edited.
    pub id: Uuid,
    pub name: String,
    pub purpose: ContactPurposeDto,
    /// As typed.
    pub phone: Option<String>,
    /// E.164.
    #[schema(example = "+254712345678")]
    pub phone_normalized: Option<String>,
    pub email: Option<String>,
    pub is_primary: bool,
    pub receives_statements: bool,
    pub receives_invoices: bool,
}

impl From<Contact> for CustomerContactDto {
    fn from(c: Contact) -> Self {
        Self {
            id: c.id.map(|i| i.as_uuid()).unwrap_or_default(),
            name: c.name,
            purpose: c.purpose.into(),
            phone: c.phone,
            phone_normalized: c.phone_normalized,
            email: c.email,
            is_primary: c.is_primary,
            receives_statements: c.receives_statements,
            receives_invoices: c.receives_invoices,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerAddressDto {
    pub label: String,
    pub address: String,
    pub town: Option<String>,
    pub route_id: Option<Uuid>,
    #[schema(example = "M2")]
    pub route_code: Option<String>,
    pub route_name: Option<String>,
    pub delivery_days: Vec<WeekdayDto>,
    pub is_default: bool,
}

impl From<Address> for CustomerAddressDto {
    fn from(a: Address) -> Self {
        Self {
            label: a.label,
            address: a.address,
            town: a.town,
            route_id: a.route_id.map(|r| r.as_uuid()),
            route_code: a.route_code,
            route_name: a.route_name,
            delivery_days: a.delivery_days.into_iter().map(Into::into).collect(),
            is_default: a.is_default,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerDto {
    pub id: Uuid,
    #[schema(example = "CUS-00118")]
    pub code: String,
    pub name: String,
    pub customer_type: CustomerTypeDto,
    pub kra_pin: Option<String>,
    pub ppb_licence: Option<String>,
    /// `YYYY-MM-DD`: the licence is valid through this day.
    pub ppb_licence_expires_on: Option<String>,
    /// Absent for a walk-in account, which serves every branch.
    pub home_branch_id: Option<Uuid>,
    pub home_branch_name: Option<String>,
    pub price_level: PriceLevelDto,
    pub payment_terms: PaymentTermsDto,
    pub document_style: DocumentStyleDto,
    pub status: CustomerStatusDto,
    /// Why it is on hold or blocked.
    pub status_reason: Option<String>,
    /// Who set the status: a person, or the finance credit rules (`credit_rule`).
    pub status_source: StatusSourceDto,
    pub notes: Option<String>,
    pub legacy_code: Option<String>,
    /// Made up: screens should say so.
    pub synthetic: bool,
    pub contacts: Vec<CustomerContactDto>,
    pub addresses: Vec<CustomerAddressDto>,
    /// Credit limit, latest balance and what is left (BD-51: the age bands only for credit
    /// managers and approvers).
    pub credit: CreditSummaryDto,
    /// Send back as `expected_version` when editing or changing the status.
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<Customer> for CustomerDto {
    fn from(c: Customer) -> Self {
        Self {
            id: c.id.as_uuid(),
            code: c.code,
            name: c.name,
            customer_type: c.customer_type.into(),
            kra_pin: c.kra_pin,
            ppb_licence: c.ppb_licence,
            ppb_licence_expires_on: c.ppb_licence_expires_on.map(|d| d.to_string()),
            home_branch_id: c.home_branch_id.map(|b| b.as_uuid()),
            home_branch_name: c.home_branch_name,
            price_level: c.price_level.into(),
            payment_terms: c.payment_terms.into(),
            document_style: c.document_style.into(),
            status: c.status.into(),
            status_reason: c.status_reason,
            status_source: c.status_source.into(),
            notes: c.notes,
            legacy_code: c.legacy_code,
            synthetic: c.synthetic,
            contacts: c.contacts.into_iter().map(Into::into).collect(),
            addresses: c.addresses.into_iter().map(Into::into).collect(),
            credit: CreditSummaryDto::new(&CreditFigures::default(), false),
            version: c.version,
            created_at: c.created_at,
            updated_at: c.updated_at,
        }
    }
}

/// One row of the customer list. Last order arrives with sales orders.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerSummaryDto {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub customer_type: CustomerTypeDto,
    pub home_branch_id: Option<Uuid>,
    pub home_branch_name: Option<String>,
    pub price_level: PriceLevelDto,
    pub payment_terms: PaymentTermsDto,
    pub status: CustomerStatusDto,
    pub status_reason: Option<String>,
    /// From the default delivery address.
    pub town: Option<String>,
    pub route_code: Option<String>,
    pub route_name: Option<String>,
    /// The primary orders contact's number, else the first contact's.
    pub primary_phone: Option<String>,
    pub contacts_count: i64,
    /// `YYYY-MM-DD`: the licence is valid through this day.
    pub ppb_licence_expires_on: Option<String>,
    /// Always null until sales orders exist.
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_order_at: Option<OffsetDateTime>,
    pub synthetic: bool,
    /// Credit limit, latest balance and what is left (BD-51: the age bands only for credit
    /// managers and approvers).
    pub credit: CreditSummaryDto,
}

impl From<CustomerSummary> for CustomerSummaryDto {
    fn from(c: CustomerSummary) -> Self {
        Self {
            id: c.id.as_uuid(),
            code: c.code,
            name: c.name,
            customer_type: c.customer_type.into(),
            home_branch_id: c.home_branch_id.map(|b| b.as_uuid()),
            home_branch_name: c.home_branch_name,
            price_level: c.price_level.into(),
            payment_terms: c.payment_terms.into(),
            status: c.status.into(),
            status_reason: c.status_reason,
            town: c.town,
            route_code: c.route_code,
            route_name: c.route_name,
            primary_phone: c.primary_phone,
            contacts_count: c.contacts_count,
            ppb_licence_expires_on: c.ppb_licence_expires_on.map(|d| d.to_string()),
            last_order_at: None,
            synthetic: c.synthetic,
            credit: CreditSummaryDto::new(&CreditFigures::default(), false),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerPage {
    /// By name.
    pub items: Vec<CustomerSummaryDto>,
    pub next_cursor: Option<Uuid>,
}

/// Another customer that may be the same business. Also the shape of each entry in a
/// `POSSIBLE_DUPLICATE` error's `details.candidates`.
#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateCandidateDto {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub home_branch_name: Option<String>,
    pub status: CustomerStatusDto,
    pub reasons: Vec<DuplicateReasonDto>,
}

impl From<DuplicateCandidate> for DuplicateCandidateDto {
    fn from(c: DuplicateCandidate) -> Self {
        Self {
            id: c.id.as_uuid(),
            code: c.code,
            name: c.name,
            home_branch_name: c.home_branch_name,
            status: c.status.into(),
            reasons: c.reasons.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateCandidates {
    pub items: Vec<DuplicateCandidateDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeliveryRouteDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    #[schema(example = "M2")]
    pub code: String,
    #[schema(example = "Nyali")]
    pub name: String,
    pub active: bool,
}

impl From<DeliveryRoute> for DeliveryRouteDto {
    fn from(r: DeliveryRoute) -> Self {
        Self {
            id: r.id.as_uuid(),
            branch_id: r.branch_id.as_uuid(),
            code: r.code,
            name: r.name,
            active: r.active,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeliveryRouteList {
    /// By code.
    pub items: Vec<DeliveryRouteDto>,
}
