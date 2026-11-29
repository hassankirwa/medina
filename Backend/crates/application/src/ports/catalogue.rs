//! Catalogue persistence port (increment 2a, ADR 0009).
//!
//! Every command is one transaction: record state, review row (for review steps), audit
//! event and idempotency record commit together or not at all. Inputs arrive already
//! validated by `crate::catalogue`; the store adds what needs the database (parent names
//! for labels, locks, duplicate checks).

use std::future::Future;

use medina_domain::catalogue::atc::AtcCode;
use medina_domain::catalogue::classification::{DosageForm, ProductKind, ReleaseType, Route};
use medina_domain::catalogue::identity::{
    Contents, DeviceAttributes, FormulationIdentity, ProductShape,
};
use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, ReviewAction,
};
use medina_domain::catalogue::naming::{OriginalLabel, StockCode};
use medina_domain::catalogue::packaging::{
    self, AliasOwner, AliasSource, Conversion, Symbology, UnitCode, UnitRules,
};
use medina_domain::catalogue::strength::Strength;
use medina_domain::shared::ids::{
    AliasId, BarcodeId, BrandId, DuplicateFlagId, FormulationId, IngredientId, ManufacturerId,
    OrganizationId, ProductId, SkuId, SkuUomId, UserId,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

// ---------------------------------------------------------------------------
// Records as stored
// ---------------------------------------------------------------------------

/// Review columns shared by every catalogue record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordState {
    pub status: CatalogueStatus,
    pub version: i32,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ingredient {
    pub id: IngredientId,
    pub name: String,
    #[serde(flatten)]
    pub state: RecordState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manufacturer {
    pub id: ManufacturerId,
    pub name: String,
    pub country_code: Option<String>,
    #[serde(flatten)]
    pub state: RecordState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brand {
    pub id: BrandId,
    pub name: String,
    pub manufacturer_id: Option<ManufacturerId>,
    #[serde(flatten)]
    pub state: RecordState,
}

/// One active ingredient of a formulation, with its name for display. Listed in the order
/// entered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormulationIngredient {
    pub ingredient_id: IngredientId,
    pub ingredient_name: String,
    pub strength: Strength,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Formulation {
    pub id: FormulationId,
    pub ingredients: Vec<FormulationIngredient>,
    pub dosage_form: DosageForm,
    pub route: Route,
    pub release_type: ReleaseType,
    pub display_label: String,
    #[serde(flatten)]
    pub state: RecordState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Product {
    pub id: ProductId,
    pub kind: ProductKind,
    pub formulation_id: Option<FormulationId>,
    /// `None` while the manufacturer is not verified (ADR 0011).
    pub manufacturer_id: Option<ManufacturerId>,
    pub brand_id: Option<BrandId>,
    pub device_attributes: Option<DeviceAttributes>,
    /// Devices and other goods only; a medicine is named by its formulation.
    pub name: Option<String>,
    pub original_label: Option<OriginalLabel>,
    /// WHO ATC code, medicines only (2c).
    #[serde(default)]
    pub atc_code: Option<AtcCode>,
    pub display_label: String,
    #[serde(flatten)]
    pub state: RecordState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sku {
    pub id: SkuId,
    pub product_id: ProductId,
    pub stock_code: StockCode,
    pub base_unit: String,
    pub presentation: String,
    pub contents: Option<Contents>,
    pub display_label: String,
    #[serde(flatten)]
    pub state: RecordState,
}

/// One version of a SKU's unit: one unit is `numerator / denominator` base units (ADR 0010
/// §3). A new factor is a new version; old versions stay readable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkuUom {
    pub id: SkuUomId,
    pub sku_id: SkuId,
    pub unit_code: String,
    pub conversion_version: i32,
    pub numerator: u32,
    pub denominator: u32,
    pub can_sell: bool,
    pub can_purchase: bool,
    pub order_multiple: u32,
    pub description: Option<String>,
    #[serde(flatten)]
    pub state: RecordState,
}

/// A barcode printed on one unit of a SKU. `barcode` is the text as printed (`00123`);
/// `lookup_key` is what a scan is matched on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Barcode {
    pub id: BarcodeId,
    pub sku_id: SkuId,
    pub unit_code: String,
    pub barcode: String,
    pub symbology: Symbology,
    pub lookup_key: String,
    #[serde(flatten)]
    pub state: RecordState,
}

/// Another name staff search by. May repeat across owners (ADR 0010).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alias {
    pub id: AliasId,
    pub owner_type: AliasOwner,
    pub owner_id: uuid::Uuid,
    pub alias: String,
    pub source: AliasSource,
    #[serde(flatten)]
    pub state: RecordState,
}

/// An approved unit of an approved SKU, with the SKU's base unit: what a quantity in that
/// unit converts with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedUnit {
    pub base_unit: String,
    pub uom: SkuUom,
}

/// Any catalogue record. Serialized for audit events and idempotent replays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "entity", content = "record", rename_all = "snake_case")]
pub enum CatalogueRecord {
    Ingredient(Ingredient),
    Manufacturer(Manufacturer),
    Brand(Brand),
    Formulation(Formulation),
    Product(Product),
    Sku(Sku),
    SkuUom(SkuUom),
    Barcode(Barcode),
    Alias(Alias),
}

impl CatalogueRecord {
    pub fn state(&self) -> &RecordState {
        match self {
            CatalogueRecord::Ingredient(r) => &r.state,
            CatalogueRecord::Manufacturer(r) => &r.state,
            CatalogueRecord::Brand(r) => &r.state,
            CatalogueRecord::Formulation(r) => &r.state,
            CatalogueRecord::Product(r) => &r.state,
            CatalogueRecord::Sku(r) => &r.state,
            CatalogueRecord::SkuUom(r) => &r.state,
            CatalogueRecord::Barcode(r) => &r.state,
            CatalogueRecord::Alias(r) => &r.state,
        }
    }

    pub fn record_ref(&self) -> RecordRef {
        match self {
            CatalogueRecord::Ingredient(r) => RecordRef::Ingredient(r.id),
            CatalogueRecord::Manufacturer(r) => RecordRef::Manufacturer(r.id),
            CatalogueRecord::Brand(r) => RecordRef::Brand(r.id),
            CatalogueRecord::Formulation(r) => RecordRef::Formulation(r.id),
            CatalogueRecord::Product(r) => RecordRef::Product(r.id),
            CatalogueRecord::Sku(r) => RecordRef::Sku(r.id),
            CatalogueRecord::SkuUom(r) => RecordRef::SkuUom(r.id),
            CatalogueRecord::Barcode(r) => RecordRef::Barcode(r.id),
            CatalogueRecord::Alias(r) => RecordRef::Alias(r.id),
        }
    }
}

/// A typed reference to one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordRef {
    Ingredient(IngredientId),
    Manufacturer(ManufacturerId),
    Brand(BrandId),
    Formulation(FormulationId),
    Product(ProductId),
    Sku(SkuId),
    SkuUom(SkuUomId),
    Barcode(BarcodeId),
    Alias(AliasId),
}

impl RecordRef {
    pub fn entity(self) -> CatalogueEntity {
        match self {
            RecordRef::Ingredient(_) => CatalogueEntity::Ingredient,
            RecordRef::Manufacturer(_) => CatalogueEntity::Manufacturer,
            RecordRef::Brand(_) => CatalogueEntity::Brand,
            RecordRef::Formulation(_) => CatalogueEntity::Formulation,
            RecordRef::Product(_) => CatalogueEntity::Product,
            RecordRef::Sku(_) => CatalogueEntity::Sku,
            RecordRef::SkuUom(_) => CatalogueEntity::SkuUom,
            RecordRef::Barcode(_) => CatalogueEntity::Barcode,
            RecordRef::Alias(_) => CatalogueEntity::Alias,
        }
    }

    pub fn uuid(self) -> uuid::Uuid {
        match self {
            RecordRef::Ingredient(id) => id.as_uuid(),
            RecordRef::Manufacturer(id) => id.as_uuid(),
            RecordRef::Brand(id) => id.as_uuid(),
            RecordRef::Formulation(id) => id.as_uuid(),
            RecordRef::Product(id) => id.as_uuid(),
            RecordRef::Sku(id) => id.as_uuid(),
            RecordRef::SkuUom(id) => id.as_uuid(),
            RecordRef::Barcode(id) => id.as_uuid(),
            RecordRef::Alias(id) => id.as_uuid(),
        }
    }

    /// The reference for a record of `entity` with this ID.
    pub fn new(entity: CatalogueEntity, id: uuid::Uuid) -> Self {
        match entity {
            CatalogueEntity::Ingredient => RecordRef::Ingredient(IngredientId::from_uuid(id)),
            CatalogueEntity::Manufacturer => RecordRef::Manufacturer(ManufacturerId::from_uuid(id)),
            CatalogueEntity::Brand => RecordRef::Brand(BrandId::from_uuid(id)),
            CatalogueEntity::Formulation => RecordRef::Formulation(FormulationId::from_uuid(id)),
            CatalogueEntity::Product => RecordRef::Product(ProductId::from_uuid(id)),
            CatalogueEntity::Sku => RecordRef::Sku(SkuId::from_uuid(id)),
            CatalogueEntity::SkuUom => RecordRef::SkuUom(SkuUomId::from_uuid(id)),
            CatalogueEntity::Barcode => RecordRef::Barcode(BarcodeId::from_uuid(id)),
            CatalogueEntity::Alias => RecordRef::Alias(AliasId::from_uuid(id)),
        }
    }
}

/// A possible duplicate raised by the store when identity keys match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DuplicateFlag {
    pub id: DuplicateFlagId,
    pub entity: CatalogueEntity,
    pub entity_id: uuid::Uuid,
    pub candidate_id: uuid::Uuid,
    pub reason: String,
    pub resolution: DuplicateResolution,
    pub resolved_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub resolved_at: Option<OffsetDateTime>,
    pub resolution_note: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub version: i32,
}

// ---------------------------------------------------------------------------
// Validated input
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewIngredient {
    pub name: String,
    pub normalized_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewManufacturer {
    pub name: String,
    pub normalized_name: String,
    pub country_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBrand {
    pub name: String,
    pub normalized_name: String,
    pub manufacturer_id: Option<ManufacturerId>,
}

/// The store builds the label from ingredient names in `label_order` and stores
/// `identity.key()`. The identity sorts by ID for a stable key; the label keeps the order
/// the pharmacist entered ("Amoxicillin + Clavulanic acid", not the reverse).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFormulation {
    pub identity: FormulationIdentity,
    /// Ingredient IDs as entered; the store keeps this order to rebuild the label.
    pub label_order: Vec<IngredientId>,
}

/// The store builds the label: the formulation label for a medicine, `name` otherwise,
/// with the brand name in front when there is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProduct {
    pub shape: ProductShape,
    /// `None` while the manufacturer is not verified; `original_label` is then required.
    pub manufacturer_id: Option<ManufacturerId>,
    pub brand_id: Option<BrandId>,
    /// Required for devices and other goods; a medicine is named by its formulation.
    pub name: Option<String>,
    pub original_label: Option<OriginalLabel>,
    pub atc_code: Option<AtcCode>,
}

/// The stock code comes from the database sequence; the label from the product's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSku {
    pub product_id: ProductId,
    pub base_unit: String,
    pub presentation: String,
    pub contents: Option<Contents>,
}

/// The store numbers the version (one more than the unit's last) and checks the SKU: it must
/// be approved, and its base unit's own row must be 1 / 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSkuUom {
    pub sku_id: SkuId,
    pub unit_code: UnitCode,
    pub conversion: Conversion,
    pub rules: UnitRules,
    pub description: Option<String>,
}

/// The store refuses a code already approved or pending in the organization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBarcode {
    pub sku_id: SkuId,
    pub unit_code: UnitCode,
    pub barcode: packaging::Barcode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewAlias {
    pub owner_type: AliasOwner,
    pub owner_id: uuid::Uuid,
    pub alias: String,
    pub normalized_alias: String,
    pub source: AliasSource,
}

/// A validated draft of any record: what create stores, and what an edit replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogueDraft {
    Ingredient(NewIngredient),
    Manufacturer(NewManufacturer),
    Brand(NewBrand),
    Formulation(NewFormulation),
    Product(NewProduct),
    Sku(NewSku),
    SkuUom(NewSkuUom),
    Barcode(NewBarcode),
    Alias(NewAlias),
}

impl CatalogueDraft {
    pub fn entity(&self) -> CatalogueEntity {
        match self {
            CatalogueDraft::Ingredient(_) => CatalogueEntity::Ingredient,
            CatalogueDraft::Manufacturer(_) => CatalogueEntity::Manufacturer,
            CatalogueDraft::Brand(_) => CatalogueEntity::Brand,
            CatalogueDraft::Formulation(_) => CatalogueEntity::Formulation,
            CatalogueDraft::Product(_) => CatalogueEntity::Product,
            CatalogueDraft::Sku(_) => CatalogueEntity::Sku,
            CatalogueDraft::SkuUom(_) => CatalogueEntity::SkuUom,
            CatalogueDraft::Barcode(_) => CatalogueEntity::Barcode,
            CatalogueDraft::Alias(_) => CatalogueEntity::Alias,
        }
    }
}

/// A review step asked for by `actor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewRequest {
    pub actor: UserId,
    pub action: ReviewAction,
    pub comment: Option<String>,
}

/// A person's answer to a duplicate flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlagResolution {
    pub actor: UserId,
    pub resolution: DuplicateResolution,
    pub note: Option<String>,
}

/// What the store reads, with the record locked, before deciding a review step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewContext {
    pub status: CatalogueStatus,
    /// `created_by`, `submitted_by` and every actor of a create or edit audit event.
    pub makers: Vec<UserId>,
    /// Parent kinds (manufacturer, formulation…) that are not approved yet.
    pub unapproved_parents: Vec<CatalogueEntity>,
    /// Flags raised *on this record* (it is `entity_id`) that are still open or resolved as
    /// a real duplicate. Flags where it is only the candidate never block it: marking B as a
    /// copy of A must not stop A from being approved.
    pub blocking_duplicate_flags: u32,
    /// Required parts that are absent (e.g. a formulation with no ingredient rows).
    pub missing: Vec<&'static str>,
}

// ---------------------------------------------------------------------------
// Port
// ---------------------------------------------------------------------------

pub trait CatalogueStore: Send + Sync {
    /// Inserts a draft made by the actor, and raises duplicate flags *on the new record*
    /// against existing records with the same identity key. Referenced records must exist in
    /// the organization (else `NotFound`); a used name is `Duplicate`. A product's brand, if
    /// it has a manufacturer, must have the product's manufacturer (field error `brand_id`).
    fn create_draft(
        &self,
        meta: &CommandMeta,
        draft: &CatalogueDraft,
    ) -> impl Future<Output = AppResult<CatalogueRecord>> + Send;

    /// Replaces a draft's fields. Locks the row, then: `NotFound`, `VersionConflict`,
    /// `catalogue::decide_base_unit_change` for a SKU, and `catalogue::ensure_draft(status)`
    /// before writing. Recomputes label, key and flags. A unit version keeps its SKU and unit.
    fn update_draft(
        &self,
        meta: &CommandMeta,
        target: RecordRef,
        expected_version: i32,
        draft: &CatalogueDraft,
    ) -> impl Future<Output = AppResult<CatalogueRecord>> + Send;

    /// Locks the row, loads a [`ReviewContext`], and applies
    /// `catalogue::decide_review(&context, request)`; on success writes the new status,
    /// the review columns and a `catalogue_reviews` row. Approval refreshes the display
    /// label, since parent names are frozen from then on.
    fn review(
        &self,
        meta: &CommandMeta,
        target: RecordRef,
        request: &ReviewRequest,
    ) -> impl Future<Output = AppResult<CatalogueRecord>> + Send;

    fn get(
        &self,
        organization: OrganizationId,
        target: RecordRef,
    ) -> impl Future<Output = AppResult<Option<CatalogueRecord>>> + Send;

    /// Records of one kind whose status is in `statuses`, oldest first by ID. `parent` is the
    /// SKU of units and barcodes, or the owner of aliases
    /// (`catalogue::accepts_parent_filter`).
    fn list(
        &self,
        organization: OrganizationId,
        entity: CatalogueEntity,
        statuses: &[CatalogueStatus],
        parent: Option<uuid::Uuid>,
        text: Option<&str>,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<CatalogueRecord>>> + Send;

    /// The approved version of `unit` on `sku`, if both are approved.
    fn approved_unit(
        &self,
        organization: OrganizationId,
        sku: SkuId,
        unit: &UnitCode,
    ) -> impl Future<Output = AppResult<Option<ApprovedUnit>>> + Send;

    /// Flags where the record is either side, newest first.
    fn list_duplicate_flags(
        &self,
        organization: OrganizationId,
        target: RecordRef,
    ) -> impl Future<Output = AppResult<Vec<DuplicateFlag>>> + Send;

    /// Locks the flag (`NotFound`, `VersionConflict`), loads the makers of the flagged
    /// record and applies `catalogue::decide_resolution(&makers, resolution)` before writing.
    fn resolve_duplicate_flag(
        &self,
        meta: &CommandMeta,
        flag: DuplicateFlagId,
        expected_version: i32,
        resolution: &FlagResolution,
    ) -> impl Future<Output = AppResult<DuplicateFlag>> + Send;
}
