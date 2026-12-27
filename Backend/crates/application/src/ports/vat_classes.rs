//! Storage for each product's VAT class (plan `finance-revision` 10B).

use std::future::Future;

use medina_domain::finance::vat_class::{VatClass, VatClassStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{OrganizationId, UserId};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// One proposed or decided class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VatClassRecord {
    pub id: Uuid,
    pub product_id: Uuid,
    pub product_name: String,
    pub vat_class: VatClass,
    pub hs_code: String,
    pub kra_item_code: Option<String>,
    pub reason: String,
    pub valid_from: Date,
    pub status: VatClassStatus,
    pub proposed_by: UserId,
    pub proposed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub proposed_at: OffsetDateTime,
    pub decided_by: Option<UserId>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_note: Option<String>,
    pub version: i32,
}

/// A class as proposed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVatClass {
    pub product_id: Uuid,
    pub vat_class: VatClass,
    pub hs_code: String,
    pub kra_item_code: Option<String>,
    pub reason: String,
    pub valid_from: Date,
}

/// An approved product with no approved class on the day asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnclassifiedProduct {
    pub product_id: Uuid,
    pub product_name: String,
    /// A class waits for a second person's decision.
    pub proposed: Option<VatClass>,
}

/// Issued sales of one VAT treatment in a period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VatClassSales {
    /// `vat_standard`, `vat_zero` or `vat_exempt`.
    pub tax_kind: String,
    pub lines: i64,
    pub net: Decimal,
    pub vat: Decimal,
    pub gross: Decimal,
}

/// What filters the list.
#[derive(Debug, Clone, Default)]
pub struct VatClassFilter {
    pub status: Option<VatClassStatus>,
    pub product_id: Option<Uuid>,
    pub limit: i64,
}

pub trait VatClassStore: Send + Sync {
    /// Newest first.
    fn list_vat_classes(
        &self,
        organization: OrganizationId,
        filter: &VatClassFilter,
    ) -> impl Future<Output = AppResult<Vec<VatClassRecord>>> + Send;

    fn get_vat_class(
        &self,
        organization: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<VatClassRecord>>> + Send;

    /// Approved products without an approved class on `on`, by name.
    fn unclassified_products(
        &self,
        organization: OrganizationId,
        on: Date,
    ) -> impl Future<Output = AppResult<Vec<UnclassifiedProduct>>> + Send;

    /// Saves every proposal or none, with an audit event each. `NOT_FOUND` for an unknown
    /// product; `VAT_CLASS_PENDING` when one already waits for a decision.
    fn propose_vat_classes(
        &self,
        meta: &CommandMeta,
        proposals: &[NewVatClass],
    ) -> impl Future<Output = AppResult<Vec<VatClassRecord>>> + Send;

    /// Approves, rejects or withdraws a proposal still at `expected_version`. The database
    /// refuses an approval by the person who proposed it.
    fn decide_vat_class(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        decision: VatClassStatus,
        note: Option<&str>,
    ) -> impl Future<Output = AppResult<VatClassRecord>> + Send;

    /// Issued invoice lines from `from` to `to` inclusive, by VAT treatment.
    fn sales_by_vat_class(
        &self,
        organization: OrganizationId,
        from: Date,
        to: Date,
    ) -> impl Future<Output = AppResult<Vec<VatClassSales>>> + Send;
}
