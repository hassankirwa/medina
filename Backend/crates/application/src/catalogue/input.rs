//! Raw catalogue input from callers, validated into [`CatalogueDraft`]s.
//!
//! Errors name the exact input field, including nested ones such as
//! `ingredients[1].strength.per_unit`, so a form can point at the wrong box.

use std::str::FromStr;

use medina_domain::catalogue::CatalogueError;
use medina_domain::catalogue::atc::AtcCode;
use medina_domain::catalogue::classification::{DosageForm, ProductKind, ReleaseType, Route};
use medina_domain::catalogue::identity::{
    Contents, DeviceAttributes, FormulationIdentity, ProductShape,
};
use medina_domain::catalogue::lifecycle::CatalogueEntity;
use medina_domain::catalogue::naming::{
    MAX_NAME_CHARS, OriginalLabel, catalogue_text, normalize_name,
};
use medina_domain::catalogue::packaging::{
    AliasOwner, AliasSource, Barcode, Conversion, Symbology, UnitCode, UnitRules,
};
use medina_domain::catalogue::strength::{MeasurementUnit, Strength};
use medina_domain::shared::amount::PositiveAmount;
use medina_domain::shared::ids::{
    BrandId, FormulationId, IngredientId, ManufacturerId, ProductId, SkuId,
};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::ports::catalogue::{
    CatalogueDraft, NewAlias, NewBarcode, NewBrand, NewFormulation, NewIngredient, NewManufacturer,
    NewProduct, NewSku, NewSkuUom,
};

/// Longest unit description (`sku_uoms.description` CHECK).
pub const MAX_UNIT_DESCRIPTION_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngredientInput {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManufacturerInput {
    pub name: String,
    pub country_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrandInput {
    pub name: String,
    pub manufacturer_id: Option<ManufacturerId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrengthInput {
    pub amount: String,
    pub unit: String,
    pub per_amount: Option<String>,
    pub per_unit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulationIngredientInput {
    pub ingredient_id: IngredientId,
    pub strength: StrengthInput,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulationInput {
    pub ingredients: Vec<FormulationIngredientInput>,
    pub dosage_form: String,
    pub route: String,
    pub release_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentsInput {
    pub amount: String,
    pub unit: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceAttributesInput {
    pub capacity: Option<ContentsInput>,
    pub size: Option<String>,
    pub gauge: Option<u16>,
    pub sterile: Option<bool>,
    pub needle_included: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductInput {
    pub kind: String,
    pub formulation_id: Option<FormulationId>,
    /// Left out while the manufacturer is not verified (ADR 0011).
    pub manufacturer_id: Option<ManufacturerId>,
    pub brand_id: Option<BrandId>,
    pub device_attributes: Option<DeviceAttributesInput>,
    pub name: Option<String>,
    pub original_label: Option<String>,
    /// WHO ATC code; medicines only (2c).
    pub atc_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkuInput {
    pub product_id: ProductId,
    pub base_unit: String,
    pub presentation: String,
    pub contents: Option<ContentsInput>,
}

/// One unit of a SKU: one unit is `numerator / denominator` base units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkuUomInput {
    pub sku_id: SkuId,
    pub unit_code: String,
    pub numerator: u64,
    pub denominator: u64,
    pub can_sell: bool,
    pub can_purchase: bool,
    pub order_multiple: u64,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarcodeInput {
    pub sku_id: SkuId,
    pub unit_code: String,
    pub barcode: String,
    pub symbology: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasInput {
    pub owner_type: String,
    pub owner_id: Uuid,
    pub alias: String,
    pub source: String,
}

/// Input for creating or editing any record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogueInput {
    Ingredient(IngredientInput),
    Manufacturer(ManufacturerInput),
    Brand(BrandInput),
    Formulation(FormulationInput),
    Product(ProductInput),
    Sku(SkuInput),
    SkuUom(SkuUomInput),
    Barcode(BarcodeInput),
    Alias(AliasInput),
}

impl CatalogueInput {
    pub fn entity(&self) -> CatalogueEntity {
        match self {
            CatalogueInput::Ingredient(_) => CatalogueEntity::Ingredient,
            CatalogueInput::Manufacturer(_) => CatalogueEntity::Manufacturer,
            CatalogueInput::Brand(_) => CatalogueEntity::Brand,
            CatalogueInput::Formulation(_) => CatalogueEntity::Formulation,
            CatalogueInput::Product(_) => CatalogueEntity::Product,
            CatalogueInput::Sku(_) => CatalogueEntity::Sku,
            CatalogueInput::SkuUom(_) => CatalogueEntity::SkuUom,
            CatalogueInput::Barcode(_) => CatalogueEntity::Barcode,
            CatalogueInput::Alias(_) => CatalogueEntity::Alias,
        }
    }

    /// Validates every field; nothing is filled in on the caller's behalf.
    pub fn validate(&self) -> AppResult<CatalogueDraft> {
        Ok(match self {
            CatalogueInput::Ingredient(i) => {
                let (name, normalized_name) = name(&i.name)?;
                CatalogueDraft::Ingredient(NewIngredient {
                    name,
                    normalized_name,
                })
            }
            CatalogueInput::Manufacturer(m) => {
                let (name, normalized_name) = name(&m.name)?;
                CatalogueDraft::Manufacturer(NewManufacturer {
                    name,
                    normalized_name,
                    country_code: m.country_code.as_deref().map(country_code).transpose()?,
                })
            }
            CatalogueInput::Brand(b) => {
                let (name, normalized_name) = name(&b.name)?;
                CatalogueDraft::Brand(NewBrand {
                    name,
                    normalized_name,
                    manufacturer_id: b.manufacturer_id,
                })
            }
            CatalogueInput::Formulation(f) => CatalogueDraft::Formulation(formulation(f)?),
            CatalogueInput::Product(p) => CatalogueDraft::Product(product(p)?),
            CatalogueInput::Sku(s) => CatalogueDraft::Sku(NewSku {
                product_id: s.product_id,
                base_unit: base_unit(&s.base_unit)?,
                presentation: catalogue_text("presentation", &s.presentation, MAX_NAME_CHARS)?,
                contents: s
                    .contents
                    .as_ref()
                    .map(|c| contents("contents", c))
                    .transpose()?,
            }),
            CatalogueInput::SkuUom(u) => CatalogueDraft::SkuUom(NewSkuUom {
                sku_id: u.sku_id,
                unit_code: UnitCode::parse("unit_code", &u.unit_code)?,
                // Every base unit is discrete in 2b, so a unit is a whole number of them.
                conversion: Conversion::for_discrete_base(u.numerator, u.denominator)?,
                rules: UnitRules::new(u.can_sell, u.can_purchase, u.order_multiple)?,
                description: u
                    .description
                    .as_deref()
                    .map(|d| catalogue_text("description", d, MAX_UNIT_DESCRIPTION_CHARS))
                    .transpose()?,
            }),
            CatalogueInput::Barcode(b) => CatalogueDraft::Barcode(NewBarcode {
                sku_id: b.sku_id,
                unit_code: UnitCode::parse("unit_code", &b.unit_code)?,
                barcode: Barcode::parse(Symbology::from_str(&b.symbology)?, &b.barcode)?,
            }),
            CatalogueInput::Alias(a) => {
                let alias = catalogue_text("alias", &a.alias, MAX_NAME_CHARS)?;
                let normalized_alias = comparison_form("alias", &alias)?;
                CatalogueDraft::Alias(NewAlias {
                    owner_type: AliasOwner::from_str(&a.owner_type)?,
                    owner_id: a.owner_id,
                    alias,
                    normalized_alias,
                    source: AliasSource::from_str(&a.source)?,
                })
            }
        })
    }
}

/// Puts a domain error on `field`, for nested or renamed inputs.
fn at(field: String, error: impl Into<CatalogueError>) -> AppError {
    let error = error.into();
    let message = match &error {
        CatalogueError::Invalid { message, .. } => (*message).to_owned(),
        other => other.to_string(),
    };
    match AppError::from(error) {
        AppError::Validation(_) => AppError::field(field, message),
        other => other,
    }
}

/// Display name plus its comparison form.
fn name(raw: &str) -> AppResult<(String, String)> {
    let name = catalogue_text("name", raw, MAX_NAME_CHARS)?;
    let normalized = comparison_form("name", &name)?;
    Ok((name, normalized))
}

/// `normalize_name(text)`, which must not be empty and must fit the same 200 characters as
/// the text: lower-casing can lengthen it ("İ" becomes "i" plus a combining dot, folded to
/// "i "), and the stored column is bounded.
fn comparison_form(field: &str, text: &str) -> AppResult<String> {
    let normalized = normalize_name(text);
    if normalized.is_empty() {
        return Err(AppError::field(field, "must contain a letter or digit"));
    }
    if normalized.chars().count() > MAX_NAME_CHARS {
        return Err(AppError::field(
            field,
            format!(
                "is too long once case and punctuation are folded (over {MAX_NAME_CHARS} characters)"
            ),
        ));
    }
    Ok(normalized)
}

/// ISO 3166-1 alpha-2, e.g. `KE`, `IN`. Lower case is accepted.
fn country_code(raw: &str) -> AppResult<String> {
    let code = raw.trim().to_ascii_uppercase();
    if code.len() != 2 || !code.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(AppError::field(
            "country_code",
            "must be a two-letter country code such as KE",
        ));
    }
    Ok(code)
}

/// Inventory unit code (`tablet`, `bottle`…), same format as 2b's unit table.
fn base_unit(raw: &str) -> AppResult<String> {
    Ok(UnitCode::parse("base_unit", raw)?.into())
}

fn amount(field: String, raw: &str) -> AppResult<PositiveAmount> {
    PositiveAmount::parse("amount", raw).map_err(|e| at(field, e))
}

fn unit(field: String, raw: &str) -> AppResult<MeasurementUnit> {
    MeasurementUnit::from_str(raw).map_err(|e| at(field, e))
}

fn strength(prefix: &str, s: &StrengthInput) -> AppResult<Strength> {
    let per_amount = s
        .per_amount
        .as_deref()
        .map(|a| amount(format!("{prefix}.per_amount"), a))
        .transpose()?;
    let per_unit = s
        .per_unit
        .as_deref()
        .map(|u| unit(format!("{prefix}.per_unit"), u))
        .transpose()?;
    Strength::new(
        amount(format!("{prefix}.amount"), &s.amount)?,
        unit(format!("{prefix}.unit"), &s.unit)?,
        per_amount,
        per_unit,
    )
    .map_err(|e| {
        let leaf = e.field().unwrap_or("amount");
        at(format!("{prefix}.{leaf}"), e)
    })
}

fn contents(prefix: &str, c: &ContentsInput) -> AppResult<Contents> {
    Contents::new(
        amount(format!("{prefix}.amount"), &c.amount)?,
        unit(format!("{prefix}.unit"), &c.unit)?,
    )
    .map_err(|e| at(format!("{prefix}.unit"), e))
}

fn formulation(f: &FormulationInput) -> AppResult<NewFormulation> {
    let ingredients = f
        .ingredients
        .iter()
        .enumerate()
        .map(|(i, row)| {
            let strength = strength(&format!("ingredients[{i}].strength"), &row.strength)?;
            Ok((row.ingredient_id, strength))
        })
        .collect::<AppResult<Vec<_>>>()?;
    let label_order = ingredients.iter().map(|(id, _)| *id).collect();
    let identity = FormulationIdentity::new(
        ingredients,
        DosageForm::from_str(&f.dosage_form)?,
        Route::from_str(&f.route)?,
        ReleaseType::from_str(&f.release_type)?,
    )?;
    Ok(NewFormulation {
        identity,
        label_order,
    })
}

fn device(d: &DeviceAttributesInput) -> AppResult<DeviceAttributes> {
    let attributes = DeviceAttributes {
        capacity: d
            .capacity
            .as_ref()
            .map(|c| contents("device_attributes.capacity", c))
            .transpose()?,
        size: d.size.clone(),
        gauge: d.gauge,
        sterile: d.sterile,
        needle_included: d.needle_included,
    };
    attributes.validate().map_err(|e| {
        let field = match e.field() {
            Some("device_attributes") | None => "device_attributes".to_owned(),
            Some(leaf) => format!("device_attributes.{leaf}"),
        };
        at(field, e)
    })
}

fn product(p: &ProductInput) -> AppResult<NewProduct> {
    let kind = ProductKind::from_str(&p.kind).map_err(|e| at("kind".into(), e))?;
    let device = p.device_attributes.as_ref().map(device).transpose()?;
    let shape = ProductShape::new(kind, p.formulation_id, device)?;
    let name = match (&shape, p.name.as_deref()) {
        (ProductShape::Medicine { .. }, Some(_)) => {
            return Err(AppError::field(
                "name",
                "a medicine is named by its formulation; leave name out",
            ));
        }
        (ProductShape::Medicine { .. }, None) => None,
        (_, Some(raw)) => Some(catalogue_text("name", raw, MAX_NAME_CHARS)?),
        (_, None) => {
            return Err(AppError::field(
                "name",
                "is required for devices and other goods",
            ));
        }
    };
    let original_label = p
        .original_label
        .as_deref()
        .map(OriginalLabel::parse)
        .transpose()?;
    // Without a manufacturer, the source wording is what identifies the product (ADR 0011).
    if p.manufacturer_id.is_none() && original_label.is_none() {
        return Err(AppError::field(
            "original_label",
            "is required while the manufacturer is not verified; give the source wording",
        ));
    }
    let atc_code = p.atc_code.as_deref().map(AtcCode::parse).transpose()?;
    if atc_code.is_some() && !matches!(shape, ProductShape::Medicine { .. }) {
        return Err(AppError::field(
            "atc_code",
            "only a medicine has an ATC code",
        ));
    }
    Ok(NewProduct {
        shape,
        manufacturer_id: p.manufacturer_id,
        brand_id: p.brand_id,
        name,
        original_label,
        atc_code,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field_of(result: AppResult<CatalogueDraft>) -> String {
        match result {
            Err(AppError::Validation(fields)) => fields[0].field.clone(),
            other => panic!("expected a validation error, got {other:?}"),
        }
    }

    fn mg(amount: &str) -> StrengthInput {
        StrengthInput {
            amount: amount.into(),
            unit: "mg".into(),
            per_amount: None,
            per_unit: None,
        }
    }

    fn tablet(ingredients: Vec<FormulationIngredientInput>) -> CatalogueInput {
        CatalogueInput::Formulation(FormulationInput {
            ingredients,
            dosage_form: "tablet".into(),
            route: "oral".into(),
            release_type: "immediate".into(),
        })
    }

    fn row(strength: StrengthInput) -> FormulationIngredientInput {
        FormulationIngredientInput {
            ingredient_id: IngredientId::new(),
            strength,
        }
    }

    fn product(kind: &str) -> ProductInput {
        ProductInput {
            kind: kind.into(),
            formulation_id: None,
            manufacturer_id: Some(ManufacturerId::new()),
            brand_id: None,
            device_attributes: None,
            name: None,
            original_label: None,
            atc_code: None,
        }
    }

    #[test]
    fn names_are_trimmed_and_get_a_comparison_form() {
        let draft = CatalogueInput::Ingredient(IngredientInput {
            name: "  Co-Trimoxazole ".into(),
        })
        .validate()
        .unwrap();
        assert_eq!(
            draft,
            CatalogueDraft::Ingredient(NewIngredient {
                name: "Co-Trimoxazole".into(),
                normalized_name: "co trimoxazole".into(),
            })
        );
        let punctuation_only = CatalogueInput::Ingredient(IngredientInput { name: "--".into() });
        assert_eq!(field_of(punctuation_only.validate()), "name");
    }

    #[test]
    fn a_comparison_form_longer_than_the_column_is_refused() {
        // 200 characters that fold to 399 ("i i i …"); the column holds 200.
        let dotted = "\u{130}".repeat(MAX_NAME_CHARS);
        assert_eq!(
            normalize_name(&dotted).chars().count(),
            2 * MAX_NAME_CHARS - 1
        );
        let ingredient = CatalogueInput::Ingredient(IngredientInput {
            name: dotted.clone(),
        });
        assert_eq!(field_of(ingredient.validate()), "name");
        let alias = CatalogueInput::Alias(AliasInput {
            owner_type: "sku".into(),
            owner_id: Uuid::now_v7(),
            alias: dotted,
            source: "staff".into(),
        });
        assert_eq!(field_of(alias.validate()), "alias");
        // Exactly at the limit is fine.
        let full = CatalogueInput::Ingredient(IngredientInput {
            name: "a".repeat(MAX_NAME_CHARS),
        });
        assert!(full.validate().is_ok());
    }

    #[test]
    fn country_codes_are_two_letters() {
        let maker = |code: &str| {
            CatalogueInput::Manufacturer(ManufacturerInput {
                name: "Cosmos".into(),
                country_code: Some(code.into()),
            })
            .validate()
        };
        match maker(" ke").unwrap() {
            CatalogueDraft::Manufacturer(m) => assert_eq!(m.country_code.as_deref(), Some("KE")),
            other => panic!("unexpected draft {other:?}"),
        }
        for bad in ["KEN", "K1", ""] {
            assert_eq!(field_of(maker(bad)), "country_code");
        }
    }

    #[test]
    fn formulation_errors_point_at_the_exact_row_and_part() {
        let bad_amount = tablet(vec![row(mg("500")), row(mg("0"))]);
        assert_eq!(
            field_of(bad_amount.validate()),
            "ingredients[1].strength.amount"
        );

        let mut half_ratio = mg("250");
        half_ratio.per_amount = Some("5".into());
        assert_eq!(
            field_of(tablet(vec![row(half_ratio)]).validate()),
            "ingredients[0].strength.per_unit"
        );

        let mut bad_unit = mg("1");
        bad_unit.unit = "tablet".into();
        assert_eq!(
            field_of(tablet(vec![row(bad_unit)]).validate()),
            "ingredients[0].strength.unit"
        );

        assert_eq!(field_of(tablet(vec![]).validate()), "ingredients");

        let mut unknown_form = tablet(vec![row(mg("500"))]);
        if let CatalogueInput::Formulation(f) = &mut unknown_form {
            f.dosage_form = "pill".into();
        }
        assert_eq!(field_of(unknown_form.validate()), "dosage_form");
    }

    #[test]
    fn labels_keep_the_entered_ingredient_order() {
        let first = row(mg("500"));
        let second = row(mg("125"));
        let entered = vec![second.ingredient_id, first.ingredient_id];
        match tablet(vec![second, first]).validate().unwrap() {
            CatalogueDraft::Formulation(f) => assert_eq!(f.label_order, entered),
            other => panic!("unexpected draft {other:?}"),
        }
    }

    #[test]
    fn a_valid_formulation_keeps_every_strength() {
        let draft = tablet(vec![row(mg("500")), row(mg("125"))])
            .validate()
            .unwrap();
        match draft {
            CatalogueDraft::Formulation(f) => assert_eq!(f.identity.ingredients().len(), 2),
            other => panic!("unexpected draft {other:?}"),
        }
    }

    #[test]
    fn products_are_named_by_kind() {
        let mut medicine = product("medicine");
        medicine.formulation_id = Some(FormulationId::new());
        assert!(CatalogueInput::Product(medicine.clone()).validate().is_ok());
        medicine.name = Some("Panadol".into());
        assert_eq!(
            field_of(CatalogueInput::Product(medicine).validate()),
            "name"
        );

        let mut other = product("other");
        assert_eq!(
            field_of(CatalogueInput::Product(other.clone()).validate()),
            "name"
        );
        other.name = Some("Cotton wool 400 g".into());
        assert!(CatalogueInput::Product(other).validate().is_ok());

        assert_eq!(
            field_of(CatalogueInput::Product(product("food")).validate()),
            "kind"
        );
        assert_eq!(
            field_of(CatalogueInput::Product(product("device")).validate()),
            "device_attributes"
        );
    }

    #[test]
    fn an_unverified_manufacturer_needs_the_source_wording() {
        let mut gloves = product("other");
        gloves.name = Some("Surgical gloves".into());
        gloves.manufacturer_id = None;
        assert_eq!(
            field_of(CatalogueInput::Product(gloves.clone()).validate()),
            "original_label"
        );
        gloves.original_label = Some("SURGICAL GLOVES STERILE 7.5".into());
        let Ok(CatalogueDraft::Product(draft)) = CatalogueInput::Product(gloves).validate() else {
            panic!("an unverified product with its source wording is a valid draft");
        };
        assert_eq!(draft.manufacturer_id, None);
    }

    #[test]
    fn device_attribute_errors_are_nested() {
        let mut syringe = product("device");
        syringe.name = Some("Syringe".into());
        syringe.device_attributes = Some(DeviceAttributesInput {
            gauge: Some(0),
            ..Default::default()
        });
        assert_eq!(
            field_of(CatalogueInput::Product(syringe.clone()).validate()),
            "device_attributes.gauge"
        );
        syringe.device_attributes = Some(DeviceAttributesInput {
            capacity: Some(ContentsInput {
                amount: "5".into(),
                unit: "iu".into(),
            }),
            ..Default::default()
        });
        assert_eq!(
            field_of(CatalogueInput::Product(syringe).validate()),
            "device_attributes.capacity.unit"
        );
    }

    #[test]
    fn units_are_whole_factors_with_trading_rules() {
        let unit = |numerator, denominator, order_multiple| {
            CatalogueInput::SkuUom(SkuUomInput {
                sku_id: SkuId::new(),
                unit_code: "pack".into(),
                numerator,
                denominator,
                can_sell: true,
                can_purchase: true,
                order_multiple,
                description: Some(" pack of 100 ".into()),
            })
        };
        match unit(200, 2, 1).validate() {
            Ok(CatalogueDraft::SkuUom(u)) => {
                assert_eq!(u.conversion.numerator(), 100);
                assert_eq!(u.conversion.denominator(), 1);
                assert_eq!(u.unit_code.as_str(), "pack");
                assert_eq!(u.description.as_deref(), Some("pack of 100"));
            }
            other => panic!("expected a unit draft, got {other:?}"),
        }
        assert_eq!(field_of(unit(3, 2, 1).validate()), "denominator");
        assert_eq!(field_of(unit(0, 1, 1).validate()), "numerator");
        assert_eq!(field_of(unit(100, 1, 0).validate()), "order_multiple");
        let mut bad_code = unit(100, 1, 1);
        if let CatalogueInput::SkuUom(u) = &mut bad_code {
            u.unit_code = "Pack".into();
        }
        assert_eq!(field_of(bad_code.validate()), "unit_code");
    }

    #[test]
    fn barcodes_keep_their_text_and_check_the_symbology() {
        let barcode = |symbology: &str, text: &str| {
            CatalogueInput::Barcode(BarcodeInput {
                sku_id: SkuId::new(),
                unit_code: "pack".into(),
                barcode: text.into(),
                symbology: symbology.into(),
            })
        };
        match barcode("internal", " 00123 ").validate() {
            Ok(CatalogueDraft::Barcode(b)) => assert_eq!(b.barcode.as_str(), "00123"),
            other => panic!("expected a barcode draft, got {other:?}"),
        }
        assert_eq!(
            field_of(barcode("gtin13", "4006381333932").validate()),
            "barcode"
        );
        assert!(barcode("gtin13", "4006381333931").validate().is_ok());
        assert_eq!(
            field_of(barcode("ean", "4006381333931").validate()),
            "symbology"
        );
    }

    #[test]
    fn aliases_get_a_comparison_form_and_known_vocabularies() {
        let alias = |owner: &str, text: &str, source: &str| {
            CatalogueInput::Alias(AliasInput {
                owner_type: owner.into(),
                owner_id: Uuid::now_v7(),
                alias: text.into(),
                source: source.into(),
            })
        };
        match alias("ingredient", " Amoxy-500 ", "staff").validate() {
            Ok(CatalogueDraft::Alias(a)) => {
                assert_eq!(a.alias, "Amoxy-500");
                assert_eq!(a.normalized_alias, normalize_name("Amoxy-500"));
                assert_eq!(a.owner_type, AliasOwner::Ingredient);
                assert_eq!(a.source, AliasSource::Staff);
            }
            other => panic!("expected an alias draft, got {other:?}"),
        }
        assert_eq!(
            field_of(alias("ingredient", "--", "staff").validate()),
            "alias"
        );
        assert_eq!(
            field_of(alias("supplier", "Amoxy", "staff").validate()),
            "owner_type"
        );
        assert_eq!(
            field_of(alias("sku", "Amoxy", "whatsapp").validate()),
            "source"
        );
    }

    #[test]
    fn skus_need_a_unit_code_and_whole_contents() {
        let sku = |unit: &str, contents: Option<ContentsInput>| {
            CatalogueInput::Sku(SkuInput {
                product_id: ProductId::new(),
                base_unit: unit.into(),
                presentation: "bottle".into(),
                contents,
            })
            .validate()
        };
        assert!(sku("bottle", None).is_ok());
        for bad in ["Bottle", "2tabs", "", "tablet-10"] {
            assert_eq!(field_of(sku(bad, None)), "base_unit");
        }
        let excess = ContentsInput {
            amount: "60.0000001".into(),
            unit: "ml".into(),
        };
        assert_eq!(field_of(sku("bottle", Some(excess))), "contents.amount");
    }
}
