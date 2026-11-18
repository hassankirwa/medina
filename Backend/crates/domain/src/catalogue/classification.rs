//! Closed vocabularies that describe a formulation or product.
//!
//! These are classification words, not medicine facts: choosing the right one for a
//! product is the catalogue steward's job, checked by a second reviewer.

use super::catalogue_enum;

catalogue_enum!(
    /// Physical form of a medicine.
    DosageForm, "dosage_form" {
        Tablet => "tablet",
        Capsule => "capsule",
        Syrup => "syrup",
        Suspension => "suspension",
        Solution => "solution",
        Powder => "powder",
        Injection => "injection",
        Cream => "cream",
        Ointment => "ointment",
        Gel => "gel",
        Lotion => "lotion",
        Drops => "drops",
        Spray => "spray",
        Inhaler => "inhaler",
        Suppository => "suppository",
        Pessary => "pessary",
        Patch => "patch",
        Lozenge => "lozenge",
        Granules => "granules",
    }
);

catalogue_enum!(
    /// How a medicine is administered.
    Route, "route" {
        Oral => "oral",
        Sublingual => "sublingual",
        Buccal => "buccal",
        Topical => "topical",
        Transdermal => "transdermal",
        Ophthalmic => "ophthalmic",
        Otic => "otic",
        Nasal => "nasal",
        Inhalation => "inhalation",
        Intravenous => "intravenous",
        Intramuscular => "intramuscular",
        Subcutaneous => "subcutaneous",
        Rectal => "rectal",
        Vaginal => "vaginal",
    }
);

catalogue_enum!(
    /// Release profile. Products that differ only by release type are different medicines.
    ReleaseType, "release_type" {
        Immediate => "immediate",
        Extended => "extended",
        Delayed => "delayed",
        Modified => "modified",
        NotApplicable => "not_applicable",
    }
);

catalogue_enum!(
    /// Medicines need a formulation; devices carry device attributes instead (ADR 0009 §4).
    ProductKind, "product_kind" {
        Medicine => "medicine",
        Device => "device",
        Other => "other",
    }
);

impl ReleaseType {
    /// Words added to a display label; immediate release is the unstated default.
    pub fn label_suffix(self) -> Option<&'static str> {
        match self {
            ReleaseType::Extended => Some("extended-release"),
            ReleaseType::Delayed => Some("delayed-release"),
            ReleaseType::Modified => Some("modified-release"),
            ReleaseType::Immediate | ReleaseType::NotApplicable => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::CatalogueError;

    #[test]
    fn every_value_round_trips_through_text() {
        for &v in DosageForm::ALL {
            assert_eq!(v.as_str().parse::<DosageForm>(), Ok(v));
        }
        for &v in Route::ALL {
            assert_eq!(v.as_str().parse::<Route>(), Ok(v));
        }
        for &v in ReleaseType::ALL {
            assert_eq!(v.as_str().parse::<ReleaseType>(), Ok(v));
        }
        for &v in ProductKind::ALL {
            assert_eq!(v.as_str().parse::<ProductKind>(), Ok(v));
        }
    }

    #[test]
    fn unknown_values_name_their_field_and_are_not_guessed() {
        assert_eq!(
            "Tablet".parse::<DosageForm>(),
            Err(CatalogueError::UnknownValue {
                field: "dosage_form",
                value: "Tablet".into()
            })
        );
        assert!("tabs".parse::<DosageForm>().is_err());
        let long = "x".repeat(500);
        match long.parse::<Route>() {
            Err(CatalogueError::UnknownValue { value, .. }) => assert_eq!(value.len(), 50),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn serde_uses_the_stored_text() {
        assert_eq!(
            serde_json::to_string(&ReleaseType::NotApplicable).unwrap(),
            "\"not_applicable\""
        );
    }
}
