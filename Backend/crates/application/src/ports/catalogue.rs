//! Catalogue persistence port (increment 2a, ADR 0009).
//!
//! Every command is one transaction: record state, review row (for review steps), audit
//! event and idempotency record commit together or not at all. Inputs arrive already
//! validated by `crate::catalogue`; the store adds what needs the database (parent names
//! for labels, locks, duplicate checks).

use std::future::Future;

use medina_domain::catalogue::classification::{DosageForm, ProductKind, ReleaseType, Route};
use medina_domain::catalogue::identity::{
    Contents, DeviceAttributes, FormulationIdentity, ProductShape,
};
use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, ReviewAction,
};
use medina_domain::catalogue::naming::{OriginalLabel, StockCode};
use medina_domain::catalogue::strength::Strength;
use medina_domain::shared::ids::{
    BrandId, DuplicateFlagId, FormulationId, IngredientId, ManufacturerId, OrganizationId,
    ProductId, SkuId, UserId,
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
    pub manufacturer_id: ManufacturerId,
    pub brand_id: Option<BrandId>,
    pub device_attributes: Option<DeviceAttributes>,
    /// Devices and other goods only; a medicine is named by its formulation.
    pub name: Option<String>,
    pub original_label: Option<OriginalLabel>,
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
    pub manufacturer_id: ManufacturerId,
    pub brand_id: Option<BrandId>,
    /// Required for devices and other goods; a medicine is named by its formulation.
    pub name: Option<String>,
    pub original_label: Option<OriginalLabel>,
}

/// The stock code comes from the database sequence; the label from the product's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSku {
    pub product_id: ProductId,
    pub base_unit: String,
    pub presentation: String,
    pub contents: Option<Contents>,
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

    /// Replaces a draft's fields. Locks the row, then: `NotFound`, `VersionConflict`, and
    /// `catalogue::ensure_draft(status)` before writing. Recomputes label, key and flags.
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

    /// Records of one kind whose status is in `statuses`, oldest first by ID.
    fn list(
        &self,
        organization: OrganizationId,
        entity: CatalogueEntity,
        statuses: &[CatalogueStatus],
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<CatalogueRecord>>> + Send;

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
