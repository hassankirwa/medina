//! Ingredient strength as a typed quantity: `500 mg` or `250 mg / 5 mL`.
//!
//! Measurement units (mg, mL…) are a separate type from inventory units (tablet, bottle…,
//! increment 2b) so the two can never be mixed in one conversion (Agent Instructions §4).
//! Strengths are kept exactly as entered: 50 mg/mL and 250 mg/5 mL are not rewritten into
//! each other, because inferring equivalence is a reviewer's call, not the system's.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::shared::amount::PositiveAmount;

use super::{CatalogueError, catalogue_enum};

catalogue_enum!(
    /// Unit of an amount of substance or volume. Never an inventory unit.
    MeasurementUnit, "unit" {
        Mcg => "mcg",
        Mg => "mg",
        G => "g",
        Ml => "ml",
        Iu => "iu",
        Mmol => "mmol",
        Percent => "percent",
    }
);

impl MeasurementUnit {
    /// Conventional printed symbol.
    pub const fn symbol(self) -> &'static str {
        match self {
            MeasurementUnit::Mcg => "mcg",
            MeasurementUnit::Mg => "mg",
            MeasurementUnit::G => "g",
            MeasurementUnit::Ml => "mL",
            MeasurementUnit::Iu => "IU",
            MeasurementUnit::Mmol => "mmol",
            MeasurementUnit::Percent => "%",
        }
    }

    /// Units a concentration can be "per": a mass or a volume (mg/mL, mg/g).
    pub const fn can_be_denominator(self) -> bool {
        matches!(
            self,
            MeasurementUnit::Mcg | MeasurementUnit::Mg | MeasurementUnit::G | MeasurementUnit::Ml
        )
    }
}

/// Raw strength fields as received and stored; validated into [`Strength`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrengthParts {
    pub amount: PositiveAmount,
    pub unit: MeasurementUnit,
    pub per_amount: Option<PositiveAmount>,
    pub per_unit: Option<MeasurementUnit>,
}

/// A validated strength. Construct with [`Strength::new`]; deserializing validates too.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "StrengthParts", into = "StrengthParts")]
pub struct Strength {
    amount: PositiveAmount,
    unit: MeasurementUnit,
    per: Option<(PositiveAmount, MeasurementUnit)>,
}

impl Strength {
    pub fn new(
        amount: PositiveAmount,
        unit: MeasurementUnit,
        per_amount: Option<PositiveAmount>,
        per_unit: Option<MeasurementUnit>,
    ) -> Result<Self, CatalogueError> {
        let per = match (per_amount, per_unit) {
            (None, None) => None,
            (Some(a), Some(u)) => Some((a, u)),
            (Some(_), None) => {
                return Err(CatalogueError::Invalid {
                    field: "per_unit",
                    message: "is required when per_amount is given",
                });
            }
            (None, Some(_)) => {
                return Err(CatalogueError::Invalid {
                    field: "per_amount",
                    message: "is required when per_unit is given",
                });
            }
        };
        if let Some((_, per_unit)) = per {
            // A percentage is already a ratio; "1 % per 5 mL" has no meaning.
            if unit == MeasurementUnit::Percent {
                return Err(CatalogueError::Invalid {
                    field: "per_unit",
                    message: "a percentage strength has no denominator",
                });
            }
            if !per_unit.can_be_denominator() {
                return Err(CatalogueError::Invalid {
                    field: "per_unit",
                    message: "must be mcg, mg, g or ml",
                });
            }
        }
        Ok(Self { amount, unit, per })
    }

    pub fn amount(&self) -> PositiveAmount {
        self.amount
    }

    pub fn unit(&self) -> MeasurementUnit {
        self.unit
    }

    pub fn per(&self) -> Option<(PositiveAmount, MeasurementUnit)> {
        self.per
    }

    /// Stable text for identity keys, independent of display formatting.
    pub fn key(&self) -> String {
        match self.per {
            Some((a, u)) => format!("{}{}/{}{}", self.amount, self.unit, a, u),
            None => format!("{}{}", self.amount, self.unit),
        }
    }
}

impl TryFrom<StrengthParts> for Strength {
    type Error = CatalogueError;
    fn try_from(p: StrengthParts) -> Result<Self, Self::Error> {
        Strength::new(p.amount, p.unit, p.per_amount, p.per_unit)
    }
}

impl From<Strength> for StrengthParts {
    fn from(s: Strength) -> Self {
        StrengthParts {
            amount: s.amount,
            unit: s.unit,
            per_amount: s.per.map(|(a, _)| a),
            per_unit: s.per.map(|(_, u)| u),
        }
    }
}

/// `500 mg`, `1 %`, `10 mg/mL`, `250 mg/5 mL`.
impl fmt::Display for Strength {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.unit == MeasurementUnit::Percent {
            write!(f, "{}%", self.amount)?;
        } else {
            write!(f, "{} {}", self.amount, self.unit.symbol())?;
        }
        match self.per {
            Some((a, u)) if a.to_string() == "1" => write!(f, "/{}", u.symbol()),
            Some((a, u)) => write!(f, "/{} {}", a, u.symbol()),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MeasurementUnit::*;

    fn amt(raw: &str) -> PositiveAmount {
        PositiveAmount::parse("amount", raw).unwrap()
    }

    fn strength(a: &str, u: MeasurementUnit, per: Option<(&str, MeasurementUnit)>) -> Strength {
        Strength::new(amt(a), u, per.map(|(p, _)| amt(p)), per.map(|(_, pu)| pu)).unwrap()
    }

    #[test]
    fn displays_conventional_labels() {
        assert_eq!(strength("500", Mg, None).to_string(), "500 mg");
        assert_eq!(
            strength("250", Mg, Some(("5", Ml))).to_string(),
            "250 mg/5 mL"
        );
        assert_eq!(strength("10", Mg, Some(("1", Ml))).to_string(), "10 mg/mL");
        assert_eq!(strength("1", Percent, None).to_string(), "1%");
        assert_eq!(strength("100000", Iu, None).to_string(), "100000 IU");
    }

    #[test]
    fn denominator_needs_both_parts() {
        assert_eq!(
            Strength::new(amt("250"), Mg, Some(amt("5")), None),
            Err(CatalogueError::Invalid {
                field: "per_unit",
                message: "is required when per_amount is given"
            })
        );
        assert_eq!(
            Strength::new(amt("250"), Mg, None, Some(Ml)),
            Err(CatalogueError::Invalid {
                field: "per_amount",
                message: "is required when per_unit is given"
            })
        );
    }

    #[test]
    fn denominator_must_be_a_mass_or_volume() {
        for bad in [Iu, Percent, Mmol] {
            assert!(Strength::new(amt("1"), Mg, Some(amt("1")), Some(bad)).is_err());
        }
        assert!(Strength::new(amt("1"), Percent, Some(amt("5")), Some(Ml)).is_err());
        assert!(Strength::new(amt("2"), Mg, Some(amt("1")), Some(G)).is_ok());
    }

    #[test]
    fn equivalent_concentrations_are_not_merged() {
        // 50 mg/mL and 250 mg/5 mL may be the same medicine; a reviewer decides, not code.
        let a = strength("50", Mg, Some(("1", Ml)));
        let b = strength("250", Mg, Some(("5", Ml)));
        assert_ne!(a, b);
        assert_ne!(a.key(), b.key());
        // Different strengths and units stay different too.
        assert_ne!(
            strength("500", Mg, None).key(),
            strength("250", Mg, None).key()
        );
        assert_ne!(
            strength("0.5", G, None).key(),
            strength("500", Mg, None).key()
        );
    }

    #[test]
    fn keys_ignore_formatting_of_the_same_amount() {
        let a = strength("500.0", Mg, None);
        let b = strength("500", Mg, None);
        assert_eq!(a, b);
        assert_eq!(a.key(), "500mg");
    }

    #[test]
    fn json_round_trips_and_validates() {
        let s = strength("250", Mg, Some(("5", Ml)));
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"amount": "250", "unit": "mg", "per_amount": "5", "per_unit": "ml"})
        );
        assert_eq!(serde_json::from_value::<Strength>(json).unwrap(), s);
        let bad = serde_json::json!({"amount": "1", "unit": "percent", "per_amount": "5", "per_unit": "ml"});
        assert!(serde_json::from_value::<Strength>(bad).is_err());
    }
}
