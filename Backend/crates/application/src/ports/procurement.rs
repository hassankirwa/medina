//! Procurement store (increment 7, ADR 0013): suppliers and supplier items.

use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::organization::Code;
use medina_domain::procurement::Contact;
use medina_domain::shared::ids::{OrganizationId, SkuId, SupplierId, SupplierItemId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Supplier {
    pub id: SupplierId,
    pub code: String,
    pub name: String,
    pub payment_terms_days: Option<i32>,
    pub blocked: bool,
    pub blocked_reason: Option<String>,
    /// A made-up supplier (development and the prototype); never changes.
    pub synthetic: bool,
    pub active: bool,
    /// In order.
    pub contacts: Vec<Contact>,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl Supplier {
    /// May be sent a new purchase order.
    pub fn can_order(&self) -> bool {
        self.active && !self.blocked
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewSupplier {
    pub code: Code,
    pub name: String,
    pub payment_terms_days: Option<i32>,
    pub synthetic: bool,
    pub contacts: Vec<Contact>,
}

/// Fields to change; `None` leaves a field as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SupplierChanges {
    pub name: Option<String>,
    pub payment_terms_days: Option<i32>,
    /// Blocked or not, with the reason when blocked.
    pub block: Option<(bool, Option<String>)>,
    pub active: Option<bool>,
    /// Replaces every contact.
    pub contacts: Option<Vec<Contact>>,
}

impl SupplierChanges {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SupplierFilter {
    pub active: Option<bool>,
    pub blocked: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplierItem {
    pub id: SupplierItemId,
    pub supplier_id: SupplierId,
    pub sku_id: SkuId,
    /// The purchase unit (an approved `sku_uoms` unit that can be bought).
    pub unit_code: String,
    pub supplier_item_code: Option<String>,
    pub preferred: bool,
    pub active: bool,
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSupplierItem {
    pub supplier: SupplierId,
    pub sku: SkuId,
    pub unit: UnitCode,
    pub supplier_item_code: Option<String>,
    pub preferred: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SupplierItemChanges {
    pub supplier_item_code: Option<String>,
    pub preferred: Option<bool>,
    pub active: Option<bool>,
}

impl SupplierItemChanges {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

pub trait ProcurementStore: Send + Sync {
    fn create_supplier(
        &self,
        meta: &CommandMeta,
        new: &NewSupplier,
    ) -> impl Future<Output = AppResult<Supplier>> + Send;

    fn update_supplier(
        &self,
        meta: &CommandMeta,
        id: SupplierId,
        expected_version: i32,
        changes: &SupplierChanges,
    ) -> impl Future<Output = AppResult<Supplier>> + Send;

    fn get_supplier(
        &self,
        organization: OrganizationId,
        id: SupplierId,
    ) -> impl Future<Output = AppResult<Option<Supplier>>> + Send;

    /// By code.
    fn list_suppliers(
        &self,
        organization: OrganizationId,
        filter: &SupplierFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<Supplier>>> + Send;

    /// The SKU must be approved and `unit` one of its approved units that can be bought.
    fn create_item(
        &self,
        meta: &CommandMeta,
        new: &NewSupplierItem,
    ) -> impl Future<Output = AppResult<SupplierItem>> + Send;

    fn update_item(
        &self,
        meta: &CommandMeta,
        supplier: SupplierId,
        item: SupplierItemId,
        expected_version: i32,
        changes: &SupplierItemChanges,
    ) -> impl Future<Output = AppResult<SupplierItem>> + Send;

    /// A supplier's items, oldest first; with `sku`, only that SKU's.
    fn list_items(
        &self,
        organization: OrganizationId,
        supplier: SupplierId,
        sku: Option<SkuId>,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<SupplierItem>>> + Send;
}
