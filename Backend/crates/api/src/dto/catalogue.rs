//! Catalogue request and response shapes (increments 2a and 2b).
//!
//! Requests carry raw text for amounts and vocabularies: the application validates them and
//! names the exact field on error (`ingredients[1].strength.per_unit`). Unknown fields are
//! refused, so a typo such as `per_unt` cannot silently drop a denominator.

use medina_application::catalogue::{
    AliasInput, BarcodeInput, BrandInput, CatalogueInput, ContentsInput, ConvertedQuantity,
    DeviceAttributesInput, FormulationIngredientInput, FormulationInput, IngredientInput,
    ManufacturerInput, ProductInput, SkuInput, SkuUomInput, StrengthInput,
};
use medina_application::ports::catalogue::{CatalogueRecord, DuplicateFlag, RecordState};
use medina_domain::catalogue::classification::{DosageForm, ProductKind, ReleaseType, Route};
use medina_domain::catalogue::identity::{Contents, DeviceAttributes};
use medina_domain::catalogue::lifecycle::{CatalogueEntity, CatalogueStatus, DuplicateResolution};
use medina_domain::catalogue::packaging::{AliasOwner, AliasSource, Symbology, UnitUse};
use medina_domain::catalogue::strength::{MeasurementUnit, Strength};
use medina_domain::shared::ids::{
    BrandId, FormulationId, IngredientId, ManufacturerId, ProductId, SkuId,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::openapi::schema::{AnyOfBuilder, Object, ObjectBuilder, Schema, Type};
use utoipa::openapi::{Ref, RefOr};
use utoipa::{PartialSchema, ToSchema};
use uuid::Uuid;

/// String schema listing the stored values of a catalogue vocabulary.
fn text_enum(values: impl IntoIterator<Item = &'static str>, description: &str) -> Object {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(values))
        .description(Some(description))
        .build()
}

fn unit_schema() -> Object {
    text_enum(
        MeasurementUnit::ALL.iter().map(|u| u.as_str()),
        "Measurement unit (never an inventory unit)",
    )
}
fn per_unit_schema() -> Object {
    text_enum(
        MeasurementUnit::ALL
            .iter()
            .filter(|u| u.can_be_denominator())
            .map(|u| u.as_str()),
        "Denominator unit; give with per_amount",
    )
}
fn mass_or_volume_schema() -> Object {
    text_enum(
        MeasurementUnit::ALL
            .iter()
            .filter(|u| u.can_be_denominator())
            .map(|u| u.as_str()),
        "Mass or volume unit",
    )
}
pub(crate) fn dosage_form_schema() -> Object {
    text_enum(DosageForm::ALL.iter().map(|v| v.as_str()), "Dosage form")
}
pub(crate) fn route_schema() -> Object {
    text_enum(
        Route::ALL.iter().map(|v| v.as_str()),
        "Route of administration",
    )
}
pub(crate) fn release_type_schema() -> Object {
    text_enum(ReleaseType::ALL.iter().map(|v| v.as_str()), "Release type")
}
pub(crate) fn product_kind_schema() -> Object {
    text_enum(
        ProductKind::ALL.iter().map(|v| v.as_str()),
        "medicine (needs formulation_id), device (needs device_attributes) or other",
    )
}
fn status_schema() -> Object {
    text_enum(
        CatalogueStatus::ALL.iter().map(|v| v.as_str()),
        "Review status. Only approved records are operational",
    )
}
fn entity_schema() -> Object {
    text_enum(
        CatalogueEntity::ALL.iter().map(|v| v.as_str()),
        "Record kind",
    )
}
fn symbology_schema() -> Object {
    text_enum(
        Symbology::ALL.iter().map(|v| v.as_str()),
        "gtin8/12/13/14 (digits and GS1 check digit) or internal (1-48 visible ASCII characters)",
    )
}
fn alias_owner_schema() -> Object {
    text_enum(
        AliasOwner::ALL.iter().map(|v| v.as_str()),
        "Kind of record the alias names",
    )
}
fn alias_source_schema() -> Object {
    text_enum(
        AliasSource::ALL.iter().map(|v| v.as_str()),
        "Where the alias came from",
    )
}
fn unit_use_schema() -> Object {
    text_enum(UnitUse::ALL.iter().map(|v| v.as_str()), "sale or purchase")
}
fn default_denominator() -> u64 {
    1
}
fn default_order_multiple() -> u64 {
    1
}
fn resolution_schema() -> Object {
    text_enum(
        DuplicateResolution::ALL.iter().map(|v| v.as_str()),
        "Answer to a duplicate flag",
    )
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct IngredientRequest {
    /// International non-proprietary name, 1-200 characters. Unique in the organization,
    /// ignoring case and punctuation.
    #[schema(example = "Amoxicillin")]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ManufacturerRequest {
    #[schema(example = "Cosmos Ltd")]
    pub name: String,
    /// ISO 3166-1 alpha-2.
    #[schema(example = "KE")]
    pub country_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BrandRequest {
    #[schema(example = "Amoxil")]
    pub name: String,
    /// Brand owner when known; products using the brand must have this manufacturer.
    pub manufacturer_id: Option<Uuid>,
}

/// `500 mg`, or `250 mg` per `5 ml`. Amounts are decimal strings, kept exactly.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StrengthDto {
    #[schema(example = "250")]
    pub amount: String,
    #[schema(schema_with = unit_schema)]
    pub unit: String,
    #[schema(example = "5")]
    pub per_amount: Option<String>,
    #[schema(schema_with = per_unit_schema)]
    pub per_unit: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FormulationIngredientRequest {
    pub ingredient_id: Uuid,
    pub strength: StrengthDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FormulationRequest {
    /// 1-20 active ingredients, each once, in the order the label should print them.
    pub ingredients: Vec<FormulationIngredientRequest>,
    #[schema(schema_with = dosage_form_schema)]
    pub dosage_form: String,
    #[schema(schema_with = route_schema)]
    pub route: String,
    #[schema(schema_with = release_type_schema)]
    pub release_type: String,
}

/// An amount of mass or volume, e.g. 60 ml in a bottle. Information only.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ContentsDto {
    #[schema(example = "60")]
    pub amount: String,
    #[schema(schema_with = mass_or_volume_schema)]
    pub unit: String,
}

/// At least one attribute is required for a device.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceAttributesDto {
    pub capacity: Option<ContentsDto>,
    #[schema(example = "Medium")]
    pub size: Option<String>,
    /// 1-50.
    pub gauge: Option<u16>,
    pub sterile: Option<bool>,
    pub needle_included: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProductRequest {
    #[schema(schema_with = product_kind_schema)]
    pub kind: String,
    /// Medicines only.
    pub formulation_id: Option<Uuid>,
    /// Left out while the manufacturer is not verified; `original_label` is then required
    /// and identifies the product (ADR 0011).
    #[serde(default)]
    pub manufacturer_id: Option<Uuid>,
    pub brand_id: Option<Uuid>,
    /// Devices only.
    pub device_attributes: Option<DeviceAttributesDto>,
    /// Devices and other goods only; a medicine is named by its formulation.
    #[schema(example = "Disposable syringe 5 ml")]
    pub name: Option<String>,
    /// Source wording kept verbatim, e.g. a supplier's description. Required without a
    /// manufacturer.
    pub original_label: Option<String>,
    /// WHO ATC code at level 2 to 5 (`J01` to `J01CA04`); medicines only.
    #[serde(default)]
    #[schema(example = "J01CA04")]
    pub atc_code: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SkuRequest {
    pub product_id: Uuid,
    /// Base stock unit code (`tablet`, `bottle`…), lower case.
    #[schema(example = "bottle")]
    pub base_unit: String,
    #[schema(example = "bottle")]
    pub presentation: String,
    pub contents: Option<ContentsDto>,
}

/// One unit of a SKU and its exact factor to the base unit: one unit is
/// `numerator / denominator` base units. A carton of 20 packs of 100 capsules is 2000.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SkuUomRequest {
    /// An approved SKU.
    pub sku_id: Uuid,
    /// A code from the organization's unit list. The SKU's base unit needs a row too
    /// (numerator 1), which carries its sale rules.
    #[schema(example = "pack")]
    pub unit_code: String,
    /// Base units in one of this unit, 1 to 2147483647.
    #[schema(example = 100)]
    pub numerator: u64,
    /// Must be 1 while base units are discrete (no half tablets). Default 1.
    #[serde(default = "default_denominator")]
    #[schema(example = 1)]
    pub denominator: u64,
    pub can_sell: bool,
    pub can_purchase: bool,
    /// Quantities in this unit must be a multiple of it. Default 1.
    #[serde(default = "default_order_multiple")]
    #[schema(example = 1)]
    pub order_multiple: u64,
    /// How staff know it, e.g. "carton of 20 packs". Information only.
    #[schema(example = "pack of 100")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct BarcodeRequest {
    pub sku_id: Uuid,
    /// The unit the code is printed on; the SKU must have it.
    #[schema(example = "pack")]
    pub unit_code: String,
    /// As printed; leading zeros are kept.
    #[schema(example = "4006381333931")]
    pub barcode: String,
    #[schema(schema_with = symbology_schema)]
    pub symbology: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AliasRequest {
    #[schema(schema_with = alias_owner_schema)]
    pub owner_type: String,
    /// The ingredient, brand, product or SKU the alias names.
    pub owner_id: Uuid,
    /// 1-200 characters. Unique per owner, ignoring case and punctuation; may repeat across
    /// owners.
    #[schema(example = "Amoxy")]
    pub alias: String,
    #[schema(schema_with = alias_source_schema)]
    pub source: String,
}

/// A create body, parsed in the shape the path's collection names.
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum DraftRequest {
    Ingredient(IngredientRequest),
    Manufacturer(ManufacturerRequest),
    Brand(BrandRequest),
    Formulation(FormulationRequest),
    Product(ProductRequest),
    Sku(SkuRequest),
    SkuUom(SkuUomRequest),
    Barcode(BarcodeRequest),
    Alias(AliasRequest),
}

const DRAFT_DESCRIPTION: &str = "Takes the shape the path's collection names: an     `IngredientRequest` for `ingredients`, a `ManufacturerRequest` for `manufacturers`, and so     on. Some shapes overlap (a bare `name` fits three), hence `anyOf`.";

/// (name, schema) of each draft shape, in collection order.
fn draft_shapes() -> [(String, RefOr<Schema>); 9] {
    fn shape<T: ToSchema>() -> (String, RefOr<Schema>) {
        (T::name().into_owned(), T::schema())
    }
    [
        shape::<IngredientRequest>(),
        shape::<ManufacturerRequest>(),
        shape::<BrandRequest>(),
        shape::<FormulationRequest>(),
        shape::<ProductRequest>(),
        shape::<SkuRequest>(),
        shape::<SkuUomRequest>(),
        shape::<BarcodeRequest>(),
        shape::<AliasRequest>(),
    ]
}

fn register_draft_shapes(schemas: &mut Vec<(String, RefOr<Schema>)>) {
    schemas.extend(draft_shapes());
    StrengthDto::schemas(schemas);
    schemas.push((StrengthDto::name().into_owned(), StrengthDto::schema()));
    FormulationIngredientRequest::schemas(schemas);
    schemas.push((
        FormulationIngredientRequest::name().into_owned(),
        FormulationIngredientRequest::schema(),
    ));
    schemas.push((ContentsDto::name().into_owned(), ContentsDto::schema()));
    schemas.push((
        DeviceAttributesDto::name().into_owned(),
        DeviceAttributesDto::schema(),
    ));
}

// Written by hand: a derived untagged enum documents `oneOf`, which a bare `name` body fails
// because it matches three shapes.
impl PartialSchema for DraftRequest {
    fn schema() -> RefOr<Schema> {
        let any = draft_shapes()
            .into_iter()
            .fold(AnyOfBuilder::new(), |b, (name, _)| {
                b.item(Ref::from_schema_name(name))
            });
        RefOr::T(Schema::AnyOf(
            any.description(Some(DRAFT_DESCRIPTION)).build(),
        ))
    }
}

impl ToSchema for DraftRequest {
    fn schemas(schemas: &mut Vec<(String, RefOr<Schema>)>) {
        register_draft_shapes(schemas);
    }
}

/// Documents a replace body: the create shape plus `expected_version`. The handler reads the
/// JSON object directly.
pub struct ReplaceDraftRequest;

// Each shape refuses unknown fields, so `expected_version` must be added inside every
// branch; `allOf` with the shapes would accept no body at all.
impl PartialSchema for ReplaceDraftRequest {
    fn schema() -> RefOr<Schema> {
        let version: RefOr<Schema> = ObjectBuilder::new()
            .schema_type(Type::Integer)
            .format(Some(utoipa::openapi::schema::SchemaFormat::KnownFormat(
                utoipa::openapi::schema::KnownFormat::Int32,
            )))
            .description(Some(
                "The `version` you last read. A mismatch returns `VERSION_CONFLICT`.",
            ))
            .build()
            .into();
        let any =
            draft_shapes()
                .into_iter()
                .fold(AnyOfBuilder::new(), |b, (_, shape)| match shape {
                    RefOr::T(Schema::Object(mut object)) => {
                        object
                            .properties
                            .insert("expected_version".into(), version.clone());
                        object.required.push("expected_version".into());
                        b.item(Schema::Object(object))
                    }
                    other => b.item(other),
                });
        RefOr::T(Schema::AnyOf(
            any.description(Some(DRAFT_DESCRIPTION)).build(),
        ))
    }
}

impl ToSchema for ReplaceDraftRequest {
    fn schemas(schemas: &mut Vec<(String, RefOr<Schema>)>) {
        register_draft_shapes(schemas);
    }
}

fn strength(s: StrengthDto) -> StrengthInput {
    StrengthInput {
        amount: s.amount,
        unit: s.unit,
        per_amount: s.per_amount,
        per_unit: s.per_unit,
    }
}

fn contents(c: ContentsDto) -> ContentsInput {
    ContentsInput {
        amount: c.amount,
        unit: c.unit,
    }
}

impl From<DraftRequest> for CatalogueInput {
    fn from(request: DraftRequest) -> Self {
        match request {
            DraftRequest::Ingredient(r) => {
                CatalogueInput::Ingredient(IngredientInput { name: r.name })
            }
            DraftRequest::Manufacturer(r) => CatalogueInput::Manufacturer(ManufacturerInput {
                name: r.name,
                country_code: r.country_code,
            }),
            DraftRequest::Brand(r) => CatalogueInput::Brand(BrandInput {
                name: r.name,
                manufacturer_id: r.manufacturer_id.map(ManufacturerId::from_uuid),
            }),
            DraftRequest::Formulation(r) => CatalogueInput::Formulation(FormulationInput {
                ingredients: r
                    .ingredients
                    .into_iter()
                    .map(|i| FormulationIngredientInput {
                        ingredient_id: IngredientId::from_uuid(i.ingredient_id),
                        strength: strength(i.strength),
                    })
                    .collect(),
                dosage_form: r.dosage_form,
                route: r.route,
                release_type: r.release_type,
            }),
            DraftRequest::Product(r) => CatalogueInput::Product(ProductInput {
                kind: r.kind,
                formulation_id: r.formulation_id.map(FormulationId::from_uuid),
                manufacturer_id: r.manufacturer_id.map(ManufacturerId::from_uuid),
                brand_id: r.brand_id.map(BrandId::from_uuid),
                device_attributes: r.device_attributes.map(|d| DeviceAttributesInput {
                    capacity: d.capacity.map(contents),
                    size: d.size,
                    gauge: d.gauge,
                    sterile: d.sterile,
                    needle_included: d.needle_included,
                }),
                name: r.name,
                original_label: r.original_label,
                atc_code: r.atc_code,
            }),
            DraftRequest::Sku(r) => CatalogueInput::Sku(SkuInput {
                product_id: ProductId::from_uuid(r.product_id),
                base_unit: r.base_unit,
                presentation: r.presentation,
                contents: r.contents.map(contents),
            }),
            DraftRequest::SkuUom(r) => CatalogueInput::SkuUom(SkuUomInput {
                sku_id: SkuId::from_uuid(r.sku_id),
                unit_code: r.unit_code,
                numerator: r.numerator,
                denominator: r.denominator,
                can_sell: r.can_sell,
                can_purchase: r.can_purchase,
                order_multiple: r.order_multiple,
                description: r.description,
            }),
            DraftRequest::Barcode(r) => CatalogueInput::Barcode(BarcodeInput {
                sku_id: SkuId::from_uuid(r.sku_id),
                unit_code: r.unit_code,
                barcode: r.barcode,
                symbology: r.symbology,
            }),
            DraftRequest::Alias(r) => CatalogueInput::Alias(AliasInput {
                owner_type: r.owner_type,
                owner_id: r.owner_id,
                alias: r.alias,
                source: r.source,
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// Responses
// ---------------------------------------------------------------------------

/// Review state shared by every catalogue record.
#[derive(Debug, Serialize, ToSchema)]
pub struct ReviewStateDto {
    #[schema(schema_with = status_schema)]
    pub status: String,
    pub version: i32,
    pub created_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub updated_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub approved_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
}

impl From<RecordState> for ReviewStateDto {
    fn from(s: RecordState) -> Self {
        Self {
            status: s.status.as_str().to_owned(),
            version: s.version,
            created_by: s.created_by.as_uuid(),
            created_at: s.created_at,
            updated_by: s.updated_by.as_uuid(),
            updated_at: s.updated_at,
            submitted_by: s.submitted_by.map(|u| u.as_uuid()),
            submitted_at: s.submitted_at,
            approved_by: s.approved_by.map(|u| u.as_uuid()),
            approved_at: s.approved_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct IngredientDto {
    pub id: Uuid,
    pub name: String,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ManufacturerDto {
    pub id: Uuid,
    pub name: String,
    pub country_code: Option<String>,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BrandDto {
    pub id: Uuid,
    pub name: String,
    pub manufacturer_id: Option<Uuid>,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FormulationIngredientDto {
    pub ingredient_id: Uuid,
    pub ingredient_name: String,
    pub strength: StrengthDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FormulationDto {
    pub id: Uuid,
    /// In the order the label prints them.
    pub ingredients: Vec<FormulationIngredientDto>,
    #[schema(schema_with = dosage_form_schema)]
    pub dosage_form: String,
    #[schema(schema_with = route_schema)]
    pub route: String,
    #[schema(schema_with = release_type_schema)]
    pub release_type: String,
    #[schema(example = "Amoxicillin 500 mg + Clavulanic acid 125 mg tablet")]
    pub display_label: String,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProductDto {
    pub id: Uuid,
    #[schema(schema_with = product_kind_schema)]
    pub kind: String,
    pub formulation_id: Option<Uuid>,
    /// `null` while the manufacturer is not verified.
    pub manufacturer_id: Option<Uuid>,
    /// False while the manufacturer is not verified; screens should say so (ADR 0011).
    pub manufacturer_verified: bool,
    pub brand_id: Option<Uuid>,
    pub device_attributes: Option<DeviceAttributesDto>,
    pub name: Option<String>,
    pub original_label: Option<String>,
    /// WHO ATC code; medicines only.
    pub atc_code: Option<String>,
    #[schema(example = "Amoxil (Amoxicillin 500 mg capsule)")]
    pub display_label: String,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SkuDto {
    pub id: Uuid,
    pub product_id: Uuid,
    /// Assigned by the system; never reused.
    #[schema(example = "SKU-000123")]
    pub stock_code: String,
    pub base_unit: String,
    pub presentation: String,
    pub contents: Option<ContentsDto>,
    #[schema(example = "Amoxil (Amoxicillin 500 mg capsule), pack of 100")]
    pub display_label: String,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

/// One version of a SKU's unit. Superseded versions stay readable as `inactive`.
#[derive(Debug, Serialize, ToSchema)]
pub struct SkuUomDto {
    pub id: Uuid,
    pub sku_id: Uuid,
    #[schema(example = "pack")]
    pub unit_code: String,
    /// 1 for the unit's first version; each new factor is the next.
    pub conversion_version: i32,
    /// One unit is `numerator / denominator` base units.
    #[schema(example = 100)]
    pub numerator: u32,
    #[schema(example = 1)]
    pub denominator: u32,
    pub can_sell: bool,
    pub can_purchase: bool,
    pub order_multiple: u32,
    pub description: Option<String>,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BarcodeDto {
    pub id: Uuid,
    pub sku_id: Uuid,
    pub unit_code: String,
    /// As printed.
    #[schema(example = "00123")]
    pub barcode: String,
    #[schema(schema_with = symbology_schema)]
    pub symbology: String,
    /// What a scan is matched on: a valid GTIN as 14 digits, other codes as printed.
    pub lookup_key: String,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AliasDto {
    pub id: Uuid,
    #[schema(schema_with = alias_owner_schema)]
    pub owner_type: String,
    pub owner_id: Uuid,
    pub alias: String,
    #[schema(schema_with = alias_source_schema)]
    pub source: String,
    #[serde(flatten)]
    pub review: ReviewStateDto,
}

/// Any catalogue record; `entity` says which.
#[derive(Debug, Serialize, ToSchema)]
#[serde(tag = "entity", rename_all = "snake_case")]
pub enum CatalogueRecordDto {
    Ingredient(IngredientDto),
    Manufacturer(ManufacturerDto),
    Brand(BrandDto),
    Formulation(FormulationDto),
    Product(ProductDto),
    Sku(SkuDto),
    SkuUom(SkuUomDto),
    Barcode(BarcodeDto),
    Alias(AliasDto),
}

fn strength_dto(s: &Strength) -> StrengthDto {
    StrengthDto {
        amount: s.amount().to_string(),
        unit: s.unit().as_str().to_owned(),
        per_amount: s.per().map(|(a, _)| a.to_string()),
        per_unit: s.per().map(|(_, u)| u.as_str().to_owned()),
    }
}

fn contents_dto(c: &Contents) -> ContentsDto {
    ContentsDto {
        amount: c.amount().to_string(),
        unit: c.unit().as_str().to_owned(),
    }
}

fn device_dto(d: DeviceAttributes) -> DeviceAttributesDto {
    DeviceAttributesDto {
        capacity: d.capacity.as_ref().map(contents_dto),
        size: d.size,
        gauge: d.gauge,
        sterile: d.sterile,
        needle_included: d.needle_included,
    }
}

impl From<CatalogueRecord> for CatalogueRecordDto {
    fn from(record: CatalogueRecord) -> Self {
        match record {
            CatalogueRecord::Ingredient(r) => Self::Ingredient(IngredientDto {
                id: r.id.as_uuid(),
                name: r.name,
                review: r.state.into(),
            }),
            CatalogueRecord::Manufacturer(r) => Self::Manufacturer(ManufacturerDto {
                id: r.id.as_uuid(),
                name: r.name,
                country_code: r.country_code,
                review: r.state.into(),
            }),
            CatalogueRecord::Brand(r) => Self::Brand(BrandDto {
                id: r.id.as_uuid(),
                name: r.name,
                manufacturer_id: r.manufacturer_id.map(|m| m.as_uuid()),
                review: r.state.into(),
            }),
            CatalogueRecord::Formulation(r) => Self::Formulation(FormulationDto {
                id: r.id.as_uuid(),
                ingredients: r
                    .ingredients
                    .iter()
                    .map(|i| FormulationIngredientDto {
                        ingredient_id: i.ingredient_id.as_uuid(),
                        ingredient_name: i.ingredient_name.clone(),
                        strength: strength_dto(&i.strength),
                    })
                    .collect(),
                dosage_form: r.dosage_form.as_str().to_owned(),
                route: r.route.as_str().to_owned(),
                release_type: r.release_type.as_str().to_owned(),
                display_label: r.display_label,
                review: r.state.into(),
            }),
            CatalogueRecord::Product(r) => Self::Product(ProductDto {
                id: r.id.as_uuid(),
                kind: r.kind.as_str().to_owned(),
                formulation_id: r.formulation_id.map(|f| f.as_uuid()),
                manufacturer_id: r.manufacturer_id.map(|m| m.as_uuid()),
                manufacturer_verified: r.manufacturer_id.is_some(),
                brand_id: r.brand_id.map(|b| b.as_uuid()),
                device_attributes: r.device_attributes.map(device_dto),
                name: r.name,
                original_label: r.original_label.map(|l| l.as_str().to_owned()),
                atc_code: r.atc_code.map(String::from),
                display_label: r.display_label,
                review: r.state.into(),
            }),
            CatalogueRecord::Sku(r) => Self::Sku(SkuDto {
                id: r.id.as_uuid(),
                product_id: r.product_id.as_uuid(),
                stock_code: r.stock_code.to_string(),
                base_unit: r.base_unit,
                presentation: r.presentation,
                contents: r.contents.as_ref().map(contents_dto),
                display_label: r.display_label,
                review: r.state.into(),
            }),
            CatalogueRecord::SkuUom(r) => Self::SkuUom(SkuUomDto {
                id: r.id.as_uuid(),
                sku_id: r.sku_id.as_uuid(),
                unit_code: r.unit_code,
                conversion_version: r.conversion_version,
                numerator: r.numerator,
                denominator: r.denominator,
                can_sell: r.can_sell,
                can_purchase: r.can_purchase,
                order_multiple: r.order_multiple,
                description: r.description,
                review: r.state.into(),
            }),
            CatalogueRecord::Barcode(r) => Self::Barcode(BarcodeDto {
                id: r.id.as_uuid(),
                sku_id: r.sku_id.as_uuid(),
                unit_code: r.unit_code,
                barcode: r.barcode,
                symbology: r.symbology.as_str().to_owned(),
                lookup_key: r.lookup_key,
                review: r.state.into(),
            }),
            CatalogueRecord::Alias(r) => Self::Alias(AliasDto {
                id: r.id.as_uuid(),
                owner_type: r.owner_type.as_str().to_owned(),
                owner_id: r.owner_id,
                alias: r.alias,
                source: r.source.as_str().to_owned(),
                review: r.state.into(),
            }),
        }
    }
}

/// A quantity converted exactly to base units.
#[derive(Debug, Serialize, ToSchema)]
pub struct ConversionDto {
    pub sku_id: Uuid,
    #[schema(example = "pack")]
    pub unit_code: String,
    #[schema(schema_with = unit_use_schema)]
    pub unit_use: String,
    #[schema(example = 10)]
    pub quantity: u64,
    /// The unit version used; stock documents will record it.
    pub conversion_version: i32,
    #[schema(example = 100)]
    pub numerator: u32,
    #[schema(example = 1)]
    pub denominator: u32,
    #[schema(example = "capsule")]
    pub base_unit: String,
    #[schema(example = 1000)]
    pub base_quantity: u64,
}

impl From<ConvertedQuantity> for ConversionDto {
    fn from(c: ConvertedQuantity) -> Self {
        Self {
            sku_id: c.sku_id.as_uuid(),
            unit_code: c.unit_code,
            unit_use: c.unit_use.as_str().to_owned(),
            quantity: c.quantity,
            conversion_version: c.conversion_version,
            numerator: c.numerator,
            denominator: c.denominator,
            base_unit: c.base_unit,
            base_quantity: c.base_quantity,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CataloguePage {
    pub items: Vec<CatalogueRecordDto>,
    /// Pass as `after` for the next page; absent on the last page.
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DuplicateFlagDto {
    pub id: Uuid,
    #[schema(schema_with = entity_schema)]
    pub entity: String,
    /// The record the flag was raised on; only this side is blocked from approval.
    pub entity_id: Uuid,
    /// The existing record it may duplicate.
    pub candidate_id: Uuid,
    #[schema(example = "same_identity")]
    pub reason: String,
    #[schema(schema_with = resolution_schema)]
    pub resolution: String,
    pub resolved_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub resolved_at: Option<OffsetDateTime>,
    pub resolution_note: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub version: i32,
}

impl From<DuplicateFlag> for DuplicateFlagDto {
    fn from(f: DuplicateFlag) -> Self {
        Self {
            id: f.id.as_uuid(),
            entity: f.entity.as_str().to_owned(),
            entity_id: f.entity_id,
            candidate_id: f.candidate_id,
            reason: f.reason,
            resolution: f.resolution.as_str().to_owned(),
            resolved_by: f.resolved_by.map(|u| u.as_uuid()),
            resolved_at: f.resolved_at,
            resolution_note: f.resolution_note,
            created_at: f.created_at,
            version: f.version,
        }
    }
}

#[cfg(test)]
mod schema_tests {
    use super::*;

    fn branches<T: PartialSchema>() -> Vec<serde_json::Value> {
        let json = serde_json::to_value(T::schema()).expect("serializes");
        assert!(
            json.get("oneOf").is_none(),
            "a bare `name` matches three shapes"
        );
        json["anyOf"].as_array().expect("anyOf").clone()
    }

    #[test]
    fn draft_bodies_are_any_of_the_nine_shapes() {
        let names: Vec<_> = branches::<DraftRequest>()
            .iter()
            .map(|b| b["$ref"].as_str().unwrap_or_default().to_owned())
            .collect();
        assert_eq!(names.len(), 9);
        assert!(
            names.iter().all(|n| n.starts_with("#/components/schemas/")),
            "{names:?}"
        );
    }

    #[test]
    fn every_replace_shape_requires_expected_version() {
        let shapes = branches::<ReplaceDraftRequest>();
        assert_eq!(shapes.len(), 9);
        for shape in shapes {
            assert_eq!(shape["additionalProperties"], false, "{shape}");
            assert!(
                shape["properties"]["expected_version"].is_object(),
                "{shape}"
            );
            let required = shape["required"].as_array().expect("required");
            assert!(required.contains(&"expected_version".into()), "{shape}");
        }
    }
}
