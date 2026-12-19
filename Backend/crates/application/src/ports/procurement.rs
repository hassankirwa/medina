//! Procurement store (increment 7, ADR 0013): suppliers, supplier items and purchase orders.

use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::organization::Code;
use medina_domain::procurement::Contact;
use medina_domain::procurement::order::{IssueMethod, OrderAction, PurchaseOrderStatus};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, OrganizationId, PurchaseOrderId, SkuId, SkuUomId, SupplierId, SupplierItemId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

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
    /// Typed text, checked by the application: suppliers whose code or name has a word
    /// starting with it, in search form.
    pub text: Option<String>,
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

/// A supplier item found by searching every supplier, with who sells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierOffer {
    pub supplier_code: String,
    pub supplier_name: String,
    pub item: SupplierItem,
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

    /// Active items, of suppliers that can be ordered from, holding every one of `words`
    /// (lower case). A word that is a stock code (`sku-23`) matches that SKU only.
    fn search_offers(
        &self,
        organization: OrganizationId,
        words: &[String],
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<SupplierOffer>>> + Send;
}

/// Prices as exact text in replays and audit events, never through a float.
mod price_text {
    use medina_domain::shared::amount::Decimal;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<Decimal>, s: S) -> Result<S::Ok, S::Error> {
        match value {
            Some(d) => s.serialize_some(&d.to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Decimal>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|t| Decimal::from_str_exact(&t).map_err(serde::de::Error::custom))
            .transpose()
    }
}

/// One SKU ordered in one purchase unit, with the unit version and factor it was written with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrderLine {
    pub line_no: i16,
    pub sku_id: SkuId,
    pub supplier_item_id: SupplierItemId,
    pub sku_uom_id: SkuUomId,
    pub unit_code: String,
    pub conversion_version: i32,
    /// One unit is `numerator / denominator` base units.
    pub numerator: i32,
    pub denominator: i32,
    /// In the line's unit.
    pub quantity: i64,
    pub base_quantity: i64,
    /// KES per unit; a reference for the invoice, not a valuation (BD-07).
    #[serde(with = "price_text")]
    pub unit_price: Option<Decimal>,
    /// Received so far (step 7.3), in the line's unit.
    pub received_quantity: i64,
    /// Free goods received, in the line's unit; never counted against the order.
    pub bonus_quantity: i64,
}

impl PurchaseOrderLine {
    /// Still to come, in the line's unit.
    pub fn outstanding(&self) -> i64 {
        self.quantity - self.received_quantity
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurchaseOrder {
    pub id: PurchaseOrderId,
    /// Per organization, from 1, without gaps.
    pub number: i64,
    pub supplier_id: SupplierId,
    /// The receiving site.
    pub branch_id: BranchId,
    pub status: PurchaseOrderStatus,
    pub expected_on: Option<Date>,
    pub notes: Option<String>,
    pub lines: Vec<PurchaseOrderLine>,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub approved_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    /// The approver's comment when the order was last sent back to draft.
    pub return_comment: Option<String>,
    pub issue_method: Option<IssueMethod>,
    pub issue_reference: Option<String>,
    pub issued_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub issued_at: Option<OffsetDateTime>,
    /// Who cancelled or closed the order, and why.
    pub ended_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
    pub end_reason: Option<String>,
    pub version: i32,
}

/// A line as asked for; the store finds the unit version, factor and supplier item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewOrderLine {
    pub sku: SkuId,
    pub unit: UnitCode,
    pub quantity: u64,
    #[serde(with = "price_text")]
    pub unit_price: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewPurchaseOrder {
    pub supplier: SupplierId,
    pub branch: BranchId,
    pub expected_on: Option<Date>,
    pub notes: Option<String>,
    pub lines: Vec<NewOrderLine>,
}

/// Changes to a draft; `None` leaves a field as it is, `Some(None)` clears it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderChanges {
    pub expected_on: Option<Option<Date>>,
    pub notes: Option<Option<String>>,
    /// Replaces every line.
    pub lines: Option<Vec<NewOrderLine>>,
}

impl OrderChanges {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// How an order was sent to the supplier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub method: IssueMethod,
    pub reference: Option<String>,
}

/// One lifecycle step: a reason for return, cancel and close; how it was sent for issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OrderStep {
    pub action: OrderAction,
    pub reason: Option<String>,
    pub issue: Option<Issue>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderFilter {
    pub status: Option<PurchaseOrderStatus>,
    pub supplier: Option<SupplierId>,
    pub branch: Option<BranchId>,
    /// Typed text, checked by the application: the order number, or a word starting the
    /// supplier's code or name, in search form.
    pub text: Option<String>,
}

/// What an order's document needs beyond the order (plan purchase-order-documents B.1).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderDocumentFacts {
    pub organization_name: String,
    /// The supplier's own code for each line's item, by line number; lines without one are
    /// left out.
    pub supplier_item_codes: std::collections::BTreeMap<i16, String>,
}

pub trait PurchaseOrderStore: Send + Sync {
    /// The supplier must be able to take orders and the site be active; every line needs an
    /// approved SKU, an approved purchase unit and an active item of the supplier.
    fn create_order(
        &self,
        meta: &CommandMeta,
        new: &NewPurchaseOrder,
    ) -> impl Future<Output = AppResult<PurchaseOrder>> + Send;

    /// Only a draft; lines are checked as when created.
    fn update_order(
        &self,
        meta: &CommandMeta,
        id: PurchaseOrderId,
        expected_version: i32,
        changes: &OrderChanges,
    ) -> impl Future<Output = AppResult<PurchaseOrder>> + Send;

    /// Takes `step` under a lock on the order, with [`crate::purchase_orders::decide_step`].
    fn order_step(
        &self,
        meta: &CommandMeta,
        id: PurchaseOrderId,
        step: &OrderStep,
    ) -> impl Future<Output = AppResult<PurchaseOrder>> + Send;

    fn get_order(
        &self,
        organization: OrganizationId,
        id: PurchaseOrderId,
    ) -> impl Future<Output = AppResult<Option<PurchaseOrder>>> + Send;

    /// Newest first.
    fn list_orders(
        &self,
        organization: OrganizationId,
        filter: &OrderFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<PurchaseOrder>>> + Send;

    /// The organization's name and the supplier item codes of the order's lines.
    fn order_document_facts(
        &self,
        organization: OrganizationId,
        id: PurchaseOrderId,
    ) -> impl Future<Output = AppResult<OrderDocumentFacts>> + Send;
}
