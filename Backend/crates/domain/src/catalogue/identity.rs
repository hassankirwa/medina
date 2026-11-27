//! What makes two catalogue records "the same thing", and how a product is shaped.
//!
//! Identity keys only raise duplicate flags for a person to resolve (ADR 0009 §5); they never
//! merge records. Keys use record IDs (ingredient, manufacturer, brand) rather than names, so
//! a renamed brand does not change what a product is.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::shared::amount::PositiveAmount;
use crate::shared::ids::{BrandId, FormulationId, IngredientId, ManufacturerId, ProductId};

use super::CatalogueError;
use super::classification::{DosageForm, ProductKind, ReleaseType, Route};
use super::naming::{OriginalLabel, normalize_name};
use super::strength::{MeasurementUnit, Strength};

/// Most active ingredients in one formulation.
pub const MAX_INGREDIENTS: usize = 20;

/// Validated identity of a formulation. Ingredients are held sorted by ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulationIdentity {
    ingredients: Vec<(IngredientId, Strength)>,
    form: DosageForm,
    route: Route,
    release: ReleaseType,
}

impl FormulationIdentity {
    /// One row per ingredient (combinations keep each strength), no ingredient twice.
    pub fn new(
        mut ingredients: Vec<(IngredientId, Strength)>,
        form: DosageForm,
        route: Route,
        release: ReleaseType,
    ) -> Result<Self, CatalogueError> {
        if ingredients.is_empty() || ingredients.len() > MAX_INGREDIENTS {
            return Err(CatalogueError::Invalid {
                field: "ingredients",
                message: "must list 1 to 20 active ingredients",
            });
        }
        ingredients.sort_by_key(|(id, _)| *id);
        if ingredients.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err(CatalogueError::Invalid {
                field: "ingredients",
                message: "an ingredient can appear only once",
            });
        }
        Ok(Self {
            ingredients,
            form,
            route,
            release,
        })
    }

    pub fn ingredients(&self) -> &[(IngredientId, Strength)] {
        &self.ingredients
    }

    pub fn form(&self) -> DosageForm {
        self.form
    }

    pub fn route(&self) -> Route {
        self.route
    }

    pub fn release(&self) -> ReleaseType {
        self.release
    }

    /// Same key = possible duplicate. Any difference in strength, form, route or release
    /// type gives a different key, so those medicines are never flagged as the same.
    pub fn key(&self) -> String {
        let parts: Vec<String> = self
            .ingredients
            .iter()
            .map(|(id, s)| format!("{id}={}", s.key()))
            .collect();
        format!(
            "{}|{}|{}|{}",
            parts.join(";"),
            self.form,
            self.route,
            self.release
        )
    }
}

/// Display label such as "Amoxicillin 500 mg + Clavulanic acid 125 mg tablet" or
/// "Nifedipine 20 mg extended-release tablet". `ingredients` are (name, strength) in the
/// order to print.
pub fn formulation_label(
    ingredients: &[(&str, &Strength)],
    form: DosageForm,
    release: ReleaseType,
) -> String {
    let actives: Vec<String> = ingredients
        .iter()
        .map(|(name, strength)| format!("{name} {strength}"))
        .collect();
    match release.label_suffix() {
        Some(suffix) => format!("{} {suffix} {form}", actives.join(" + ")),
        None => format!("{} {form}", actives.join(" + ")),
    }
}

/// An amount with a measurement unit, such as 60 mL in a bottle or 5 mL syringe capacity.
/// Information only: contents never imply a stock unit (a 60 mL bottle is one bottle).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "ContentsParts", into = "ContentsParts")]
pub struct Contents {
    amount: PositiveAmount,
    unit: MeasurementUnit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContentsParts {
    pub amount: PositiveAmount,
    pub unit: MeasurementUnit,
}

impl Contents {
    pub fn new(amount: PositiveAmount, unit: MeasurementUnit) -> Result<Self, CatalogueError> {
        if !unit.can_be_denominator() {
            return Err(CatalogueError::Invalid {
                field: "contents_unit",
                message: "must be mcg, mg, g or ml",
            });
        }
        Ok(Self { amount, unit })
    }

    pub fn amount(&self) -> PositiveAmount {
        self.amount
    }

    pub fn unit(&self) -> MeasurementUnit {
        self.unit
    }

    fn key(&self) -> String {
        format!("{}{}", self.amount, self.unit)
    }
}

/// `60 mL`, `500 mg`.
impl fmt::Display for Contents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.amount, self.unit.symbol())
    }
}

impl TryFrom<ContentsParts> for Contents {
    type Error = CatalogueError;
    fn try_from(p: ContentsParts) -> Result<Self, Self::Error> {
        Contents::new(p.amount, p.unit)
    }
}

impl From<Contents> for ContentsParts {
    fn from(c: Contents) -> Self {
        ContentsParts {
            amount: c.amount,
            unit: c.unit,
        }
    }
}

/// Describes a device instead of invented ingredients (ADR 0009 §4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceAttributes {
    pub capacity: Option<Contents>,
    pub size: Option<String>,
    pub gauge: Option<u16>,
    pub sterile: Option<bool>,
    pub needle_included: Option<bool>,
}

impl DeviceAttributes {
    /// At least one attribute, otherwise two different devices would be indistinguishable.
    pub fn validate(mut self) -> Result<Self, CatalogueError> {
        if let Some(size) = self.size.as_deref() {
            self.size = Some(super::naming::catalogue_text("size", size, 100)?);
        }
        if self.gauge.is_some_and(|g| g == 0 || g > 50) {
            return Err(CatalogueError::Invalid {
                field: "gauge",
                message: "must be between 1 and 50",
            });
        }
        if self == DeviceAttributes::default() {
            return Err(CatalogueError::Invalid {
                field: "device_attributes",
                message: "give at least one of capacity, size, gauge, sterile, needle_included",
            });
        }
        Ok(self)
    }

    fn key(&self) -> String {
        let opt = |v: Option<String>| v.unwrap_or_default();
        format!(
            "cap={};size={};gauge={};sterile={};needle={}",
            opt(self.capacity.as_ref().map(Contents::key)),
            opt(self.size.as_deref().map(normalize_name)),
            opt(self.gauge.map(|g| g.to_string())),
            opt(self.sterile.map(|b| b.to_string())),
            opt(self.needle_included.map(|b| b.to_string())),
        )
    }
}

/// What a product is built from, by kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProductShape {
    Medicine { formulation: FormulationId },
    Device { attributes: DeviceAttributes },
    Other,
}

impl ProductShape {
    /// Medicines need a formulation and no device attributes; devices the reverse; other
    /// goods neither. Nothing is filled in on the caller's behalf.
    pub fn new(
        kind: ProductKind,
        formulation: Option<FormulationId>,
        device: Option<DeviceAttributes>,
    ) -> Result<Self, CatalogueError> {
        let invalid = |field, message| Err(CatalogueError::Invalid { field, message });
        match (kind, formulation, device) {
            (ProductKind::Medicine, Some(formulation), None) => {
                Ok(ProductShape::Medicine { formulation })
            }
            (ProductKind::Medicine, Some(_), Some(_)) => {
                invalid("device_attributes", "only a device has device attributes")
            }
            (ProductKind::Medicine, None, _) => {
                invalid("formulation_id", "a medicine needs a formulation")
            }
            (ProductKind::Device, None, Some(attributes)) => Ok(ProductShape::Device {
                attributes: attributes.validate()?,
            }),
            (ProductKind::Device, None, None) => {
                invalid("device_attributes", "a device needs device attributes")
            }
            (ProductKind::Other, None, None) => Ok(ProductShape::Other),
            (_, Some(_), _) => invalid("formulation_id", "only a medicine has a formulation"),
            (_, None, Some(_)) => {
                invalid("device_attributes", "only a device has device attributes")
            }
        }
    }

    pub fn kind(&self) -> ProductKind {
        match self {
            ProductShape::Medicine { .. } => ProductKind::Medicine,
            ProductShape::Device { .. } => ProductKind::Device,
            ProductShape::Other => ProductKind::Other,
        }
    }
}

/// Who makes a product: a known manufacturer, or not verified yet (ADR 0011).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Maker<'a> {
    Manufacturer(ManufacturerId),
    /// No manufacturer is known; the source wording identifies the product instead.
    Unverified(&'a OriginalLabel),
}

/// Possible-duplicate key for a product: shape + maker + brand.
///
/// `generic_name` is ignored for medicines (named by their formulation). Devices use it with
/// their attributes: attributes alone ("sterile") would call a syringe and gloves the same.
/// An unverified maker is keyed by the normalized source wording, so only products the
/// source names alike are flagged as possible duplicates.
pub fn product_key(
    shape: &ProductShape,
    maker: Maker<'_>,
    brand: Option<BrandId>,
    generic_name: &str,
) -> String {
    let brand = brand.map(|b| b.to_string()).unwrap_or_default();
    let maker = match maker {
        Maker::Manufacturer(m) => m.to_string(),
        Maker::Unverified(label) => format!("unverified:{}", normalize_name(label.as_str())),
    };
    let what = match shape {
        ProductShape::Medicine { formulation } => format!("medicine:{formulation}"),
        ProductShape::Device { attributes } => format!(
            "device:{}:{}",
            normalize_name(generic_name),
            attributes.key()
        ),
        ProductShape::Other => format!("other:{}", normalize_name(generic_name)),
    };
    format!("{what}|mfr={maker}|brand={brand}")
}

/// Possible-duplicate key for a SKU: product + presentation + contents.
pub fn sku_key(product: ProductId, presentation: &str, contents: Option<&Contents>) -> String {
    format!(
        "{product}|{}|{}",
        normalize_name(presentation),
        contents.map(Contents::key).unwrap_or_default()
    )
}

/// "Agycin (Azithromycin 250 mg tablet)" for a brand, otherwise the generic label.
pub fn product_label(generic: &str, brand: Option<&str>) -> String {
    match brand {
        Some(brand) => format!("{brand} ({generic})"),
        None => generic.to_owned(),
    }
}

/// "Amoxil (Amoxicillin 250 mg/5 mL suspension), 100 mL bottle".
pub fn sku_label(product_label: &str, presentation: &str, contents: Option<&Contents>) -> String {
    match contents {
        Some(contents) => format!("{product_label}, {contents} {presentation}"),
        None => format!("{product_label}, {presentation}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::strength::MeasurementUnit::*;

    fn amt(raw: &str) -> PositiveAmount {
        PositiveAmount::parse("amount", raw).unwrap()
    }

    fn mg(raw: &str) -> Strength {
        Strength::new(amt(raw), Mg, None, None).unwrap()
    }

    fn tablet(
        ingredients: Vec<(IngredientId, Strength)>,
        release: ReleaseType,
    ) -> FormulationIdentity {
        FormulationIdentity::new(ingredients, DosageForm::Tablet, Route::Oral, release).unwrap()
    }

    #[test]
    fn combinations_keep_one_row_per_ingredient_in_a_stable_order() {
        let (amox, clav) = (IngredientId::new(), IngredientId::new());
        let a = tablet(
            vec![(amox, mg("500")), (clav, mg("125"))],
            ReleaseType::Immediate,
        );
        let b = tablet(
            vec![(clav, mg("125")), (amox, mg("500"))],
            ReleaseType::Immediate,
        );
        assert_eq!(a.ingredients().len(), 2);
        assert_eq!(a.key(), b.key());
    }

    #[test]
    fn formulation_needs_distinct_ingredients() {
        let id = IngredientId::new();
        for bad in [vec![], vec![(id, mg("1")), (id, mg("2"))]] {
            assert!(
                FormulationIdentity::new(
                    bad,
                    DosageForm::Tablet,
                    Route::Oral,
                    ReleaseType::Immediate
                )
                .is_err()
            );
        }
        let many = (0..=MAX_INGREDIENTS)
            .map(|_| (IngredientId::new(), mg("1")))
            .collect();
        assert!(
            FormulationIdentity::new(
                many,
                DosageForm::Tablet,
                Route::Oral,
                ReleaseType::Immediate
            )
            .is_err()
        );
    }

    #[test]
    fn strength_form_route_and_release_each_change_identity() {
        let id = IngredientId::new();
        let base = tablet(vec![(id, mg("500"))], ReleaseType::Immediate);
        let other_strength = tablet(vec![(id, mg("250"))], ReleaseType::Immediate);
        let other_release = tablet(vec![(id, mg("500"))], ReleaseType::Extended);
        let other_form = FormulationIdentity::new(
            vec![(id, mg("500"))],
            DosageForm::Capsule,
            Route::Oral,
            ReleaseType::Immediate,
        )
        .unwrap();
        let other_route = FormulationIdentity::new(
            vec![(id, mg("500"))],
            DosageForm::Tablet,
            Route::Sublingual,
            ReleaseType::Immediate,
        )
        .unwrap();
        let keys = [
            base.key(),
            other_strength.key(),
            other_release.key(),
            other_form.key(),
            other_route.key(),
        ];
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn labels_read_like_a_pharmacist_writes_them() {
        let (s500, s125) = (mg("500"), mg("125"));
        assert_eq!(
            formulation_label(
                &[("Amoxicillin", &s500), ("Clavulanic acid", &s125)],
                DosageForm::Tablet,
                ReleaseType::Immediate
            ),
            "Amoxicillin 500 mg + Clavulanic acid 125 mg tablet"
        );
        let s20 = mg("20");
        assert_eq!(
            formulation_label(
                &[("Nifedipine", &s20)],
                DosageForm::Tablet,
                ReleaseType::Extended
            ),
            "Nifedipine 20 mg extended-release tablet"
        );
        assert_eq!(
            product_label("Azithromycin 250 mg tablet", Some("Agycin")),
            "Agycin (Azithromycin 250 mg tablet)"
        );
        assert_eq!(
            product_label("Paracetamol 500 mg tablet", None),
            "Paracetamol 500 mg tablet"
        );
    }

    #[test]
    fn product_shape_matches_its_kind() {
        let f = FormulationId::new();
        let device = DeviceAttributes {
            sterile: Some(true),
            ..Default::default()
        };
        assert!(matches!(
            ProductShape::new(ProductKind::Medicine, Some(f), None),
            Ok(ProductShape::Medicine { .. })
        ));
        assert!(ProductShape::new(ProductKind::Medicine, None, None).is_err());
        assert_eq!(
            ProductShape::new(ProductKind::Medicine, Some(f), Some(device.clone())),
            Err(CatalogueError::Invalid {
                field: "device_attributes",
                message: "only a device has device attributes"
            })
        );
        assert!(ProductShape::new(ProductKind::Device, None, Some(device.clone())).is_ok());
        // No invented ingredients for a syringe.
        assert!(ProductShape::new(ProductKind::Device, Some(f), Some(device.clone())).is_err());
        assert!(ProductShape::new(ProductKind::Device, None, None).is_err());
        assert!(
            ProductShape::new(ProductKind::Device, None, Some(DeviceAttributes::default()))
                .is_err()
        );
        assert!(ProductShape::new(ProductKind::Other, None, None).is_ok());
        assert!(ProductShape::new(ProductKind::Other, None, Some(device)).is_err());
        assert!(ProductShape::new(ProductKind::Other, Some(f), None).is_err());
    }

    #[test]
    fn device_attributes_are_validated() {
        let bad_gauge = DeviceAttributes {
            gauge: Some(0),
            ..Default::default()
        };
        assert!(bad_gauge.validate().is_err());
        let size = DeviceAttributes {
            size: Some("  23G x 1\"  ".into()),
            ..Default::default()
        };
        assert_eq!(size.validate().unwrap().size.as_deref(), Some("23G x 1\""));
        let syringe = DeviceAttributes {
            capacity: Some(Contents::new(amt("5"), Ml).unwrap()),
            ..Default::default()
        };
        assert!(syringe.validate().is_ok());
    }

    #[test]
    fn product_keys_separate_brands_manufacturers_and_presentations() {
        let shape = ProductShape::Medicine {
            formulation: FormulationId::new(),
        };
        let (m1, m2) = (ManufacturerId::new(), ManufacturerId::new());
        let brand = BrandId::new();
        let generic = product_key(&shape, Maker::Manufacturer(m1), None, "");
        assert_eq!(
            generic,
            product_key(&shape, Maker::Manufacturer(m1), None, "")
        );
        assert_ne!(
            generic,
            product_key(&shape, Maker::Manufacturer(m2), None, "")
        );
        assert_ne!(
            generic,
            product_key(&shape, Maker::Manufacturer(m1), Some(brand), "")
        );

        let sterile = ProductShape::Device {
            attributes: DeviceAttributes {
                sterile: Some(true),
                ..Default::default()
            },
        };
        assert_ne!(
            product_key(&sterile, Maker::Manufacturer(m1), None, "Syringe 5 mL"),
            product_key(
                &sterile,
                Maker::Manufacturer(m1),
                None,
                "Examination gloves"
            )
        );
        assert_eq!(
            product_key(&sterile, Maker::Manufacturer(m1), None, "Syringe 5 mL"),
            product_key(&sterile, Maker::Manufacturer(m1), None, "syringe 5 ml")
        );

        let p = ProductId::new();
        let bottle60 = Contents::new(amt("60"), Ml).unwrap();
        let bottle100 = Contents::new(amt("100"), Ml).unwrap();
        assert_eq!(
            sku_key(p, "Bottle", Some(&bottle60)),
            sku_key(p, " bottle ", Some(&bottle60))
        );
        assert_ne!(
            sku_key(p, "Bottle", Some(&bottle60)),
            sku_key(p, "Bottle", Some(&bottle100))
        );
    }

    #[test]
    fn an_unverified_maker_is_keyed_by_its_source_wording() {
        let shape = ProductShape::Medicine {
            formulation: FormulationId::new(),
        };
        let label = |raw: &str| OriginalLabel::parse(raw).unwrap();
        let (amoxil, amoxil_again, generic) = (
            label("AMOXIL 500MG CAPS 100S"),
            label("Amoxil 500mg caps, 100s"),
            label("AMOXICILLIN 500MG CAPS"),
        );
        let key = |l| product_key(&shape, Maker::Unverified(l), None, "");
        assert_eq!(key(&amoxil), key(&amoxil_again));
        assert_ne!(key(&amoxil), key(&generic));
        // Never equal to a known manufacturer's key, whatever the wording.
        let m = ManufacturerId::new();
        assert_ne!(
            key(&label(&m.to_string())),
            product_key(&shape, Maker::Manufacturer(m), None, "")
        );
    }

    #[test]
    fn contents_are_a_mass_or_volume() {
        assert!(Contents::new(amt("60"), Ml).is_ok());
        assert!(Contents::new(amt("1"), Percent).is_err());
        assert!(Contents::new(amt("1"), Iu).is_err());
    }

    #[test]
    fn sku_labels_add_contents_and_presentation() {
        let ml = Contents::new(amt("100"), MeasurementUnit::Ml).unwrap();
        assert_eq!(
            sku_label(
                "Amoxil (Amoxicillin 250 mg/5 mL suspension)",
                "bottle",
                Some(&ml)
            ),
            "Amoxil (Amoxicillin 250 mg/5 mL suspension), 100 mL bottle"
        );
        assert_eq!(
            sku_label("Paracetamol 500 mg tablet", "blister of 10", None),
            "Paracetamol 500 mg tablet, blister of 10"
        );
    }
}
