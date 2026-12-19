//! Supplier shapes (increment 7, ADR 0013).

use medina_application::ports::names::Names;
use medina_application::ports::procurement::{Supplier, SupplierItem};
use medina_application::procurement::{ContactInput, ItemInput, SupplierEdit, SupplierInput};
use medina_domain::procurement::Contact;
use medina_domain::shared::ids::SkuId;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ContactDto {
    #[schema(example = "Synthetic Sales Desk")]
    pub name: String,
    #[schema(example = "orders")]
    pub role: Option<String>,
    /// Digits, spaces, `( ) -` and a leading `+`.
    #[schema(example = "+254 700 000 000")]
    pub phone: Option<String>,
    #[schema(example = "orders@example.test")]
    pub email: Option<String>,
}

impl From<&ContactDto> for ContactInput {
    fn from(c: &ContactDto) -> Self {
        Self {
            name: c.name.clone(),
            role: c.role.clone(),
            phone: c.phone.clone(),
            email: c.email.clone(),
        }
    }
}

impl From<Contact> for ContactDto {
    fn from(c: Contact) -> Self {
        Self {
            name: c.name,
            role: c.role,
            phone: c.phone,
            email: c.email,
        }
    }
}

/// A new supplier.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SupplierRequest {
    /// Unique in the organization: `A-Z0-9_-`, up to 20 characters, upper-cased.
    #[schema(example = "SYN-SUP-01")]
    pub code: String,
    #[schema(example = "Synthetic Supplies Ltd")]
    pub name: String,
    /// 0 (cash) to 365.
    pub payment_terms_days: Option<i32>,
    /// A made-up supplier (all prototype suppliers). Never changes after creation.
    pub synthetic: bool,
    /// Up to 20, in order.
    #[serde(default)]
    pub contacts: Vec<ContactDto>,
}

impl From<&SupplierRequest> for SupplierInput {
    fn from(r: &SupplierRequest) -> Self {
        Self {
            code: r.code.clone(),
            name: r.name.clone(),
            payment_terms_days: r.payment_terms_days,
            synthetic: r.synthetic,
            contacts: r.contacts.iter().map(Into::into).collect(),
        }
    }
}

/// Changes to a supplier; absent fields stay as they are. Code and `synthetic` never change.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SupplierPatch {
    /// The `version` you last read.
    pub expected_version: i32,
    pub name: Option<String>,
    pub payment_terms_days: Option<i32>,
    /// A blocked supplier gets no new purchase order; `blocked_reason` is required with true.
    pub blocked: Option<bool>,
    pub blocked_reason: Option<String>,
    pub active: Option<bool>,
    /// Replaces every contact; `[]` removes them all.
    pub contacts: Option<Vec<ContactDto>>,
}

impl From<&SupplierPatch> for SupplierEdit {
    fn from(p: &SupplierPatch) -> Self {
        Self {
            name: p.name.clone(),
            payment_terms_days: p.payment_terms_days,
            blocked: p.blocked,
            blocked_reason: p.blocked_reason.clone(),
            active: p.active,
            contacts: p
                .contacts
                .as_ref()
                .map(|c| c.iter().map(Into::into).collect()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierDto {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    pub payment_terms_days: Option<i32>,
    pub blocked: bool,
    pub blocked_reason: Option<String>,
    /// A made-up supplier: screens should say so.
    pub synthetic: bool,
    pub active: bool,
    /// Can be sent a new purchase order: active and not blocked.
    pub can_order: bool,
    pub contacts: Vec<ContactDto>,
    /// Send back as `expected_version` when editing.
    pub version: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl From<Supplier> for SupplierDto {
    fn from(s: Supplier) -> Self {
        Self {
            can_order: s.can_order(),
            id: s.id.as_uuid(),
            code: s.code,
            name: s.name,
            payment_terms_days: s.payment_terms_days,
            blocked: s.blocked,
            blocked_reason: s.blocked_reason,
            synthetic: s.synthetic,
            active: s.active,
            contacts: s.contacts.into_iter().map(Into::into).collect(),
            version: s.version,
            created_at: s.created_at,
            updated_at: s.updated_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierPage {
    /// By code.
    pub items: Vec<SupplierDto>,
    pub next_cursor: Option<Uuid>,
}

/// A SKU the supplier sells, in one purchase unit.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SupplierItemRequest {
    /// An approved SKU.
    pub sku_id: Uuid,
    /// One of the SKU's approved units that can be bought.
    #[schema(example = "box")]
    pub unit_code: String,
    /// The supplier's own code, as on their invoices.
    #[schema(example = "SS-4410")]
    pub supplier_item_code: Option<String>,
    /// The supplier to order this SKU and unit from by default; one per SKU and unit.
    #[serde(default)]
    pub preferred: bool,
}

impl From<&SupplierItemRequest> for ItemInput {
    fn from(r: &SupplierItemRequest) -> Self {
        Self {
            sku_id: SkuId::from_uuid(r.sku_id),
            unit_code: r.unit_code.clone(),
            supplier_item_code: r.supplier_item_code.clone(),
            preferred: r.preferred,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SupplierItemPatch {
    pub expected_version: i32,
    pub supplier_item_code: Option<String>,
    pub preferred: Option<bool>,
    /// Reactivating checks the unit can still be bought.
    pub active: Option<bool>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierItemDto {
    pub id: Uuid,
    pub supplier_id: Uuid,
    pub sku_id: Uuid,
    #[schema(example = "SKU-000004")]
    pub stock_code: String,
    pub sku_label: String,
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

impl SupplierItemDto {
    /// `names` from `medina_application::names::for_supplier_items`.
    pub fn named(i: SupplierItem, names: &Names) -> Self {
        let (stock_code, sku_label) = names.sku(i.sku_id);
        Self {
            stock_code,
            sku_label,
            id: i.id.as_uuid(),
            supplier_id: i.supplier_id.as_uuid(),
            sku_id: i.sku_id.as_uuid(),
            unit_code: i.unit_code,
            supplier_item_code: i.supplier_item_code,
            preferred: i.preferred,
            active: i.active,
            version: i.version,
            created_at: i.created_at,
            updated_at: i.updated_at,
        }
    }
}

/// An item and the supplier that sells it.
#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierOfferDto {
    #[schema(example = "SUP-01")]
    pub supplier_code: String,
    pub supplier_name: String,
    pub item: SupplierItemDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierOfferList {
    pub items: Vec<SupplierOfferDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierItemPage {
    pub items: Vec<SupplierItemDto>,
    pub next_cursor: Option<Uuid>,
}
