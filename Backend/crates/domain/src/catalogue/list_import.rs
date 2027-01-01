//! Reading one row of the client's product list into a catalogue candidate (2d.R3,
//! ADR 0011). Pure functions: the caller supplies the approved dosage-form mappings.
//!
//! The parser only reads what a row says. It never splits a single strength across
//! ingredients, never picks a route or release type a reviewed mapping does not give, and
//! never infers a pack size. A row it cannot read completely gets review reasons instead
//! of a candidate.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use super::atc::AtcCode;
use super::catalogue_enum;
use super::classification::{DosageForm, ReleaseType, Route};
use super::identity::MAX_INGREDIENTS;
use super::item_import::ItemCandidate;
use super::naming::{MAX_NAME_CHARS, OriginalLabel, catalogue_text, normalize_name};
use super::strength::{MeasurementUnit, Strength};
use crate::shared::amount::PositiveAmount;

/// Longest device size text (`DeviceAttributes::size`).
const MAX_SIZE_CHARS: usize = 100;

/// What an approved mapping says rows with one dosage-form wording are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MappedForm {
    Medicine {
        dosage_form: DosageForm,
        route: Route,
        release_type: ReleaseType,
    },
    Device,
    /// Goods that are neither (toothpaste, condoms…), as a reviewer decides.
    Other,
    /// The wording is too vague to map ("Tablet / Capsule"): every such row needs a person.
    Review,
}

/// Key a dosage-form wording is mapped under: case, spaces and punctuation ignored.
pub fn form_wording_key(raw: &str) -> String {
    normalize_name(raw)
}

catalogue_enum!(
    /// Why a row did not become a candidate. Stable codes, shown to reviewers.
    ReviewReason, "review_reason" {
        BlankRow => "blank_row",
        NameMissing => "name_missing",
        NameTooLong => "name_too_long",
        FormUnmapped => "form_unmapped",
        FormNeedsReview => "form_needs_review",
        GenericMissing => "generic_missing",
        IngredientUnreadable => "ingredient_unreadable",
        StrengthMissing => "strength_missing",
        StrengthUnreadable => "strength_unreadable",
        UnitUnknown => "unit_unknown",
        UnitAmbiguous => "unit_ambiguous",
        StrengthCountMismatch => "strength_count_mismatch",
        ReleaseTypeInName => "release_type_in_name",
        DeviceAttributesMissing => "device_attributes_missing",
        CodeMissing => "code_missing",
        CodeRepeated => "code_repeated",
        NameRepeated => "name_repeated",
        ExampleRow => "example_row",
        PackUnreadable => "pack_unreadable",
        PackRepeated => "pack_repeated",
        ColdChainUnreadable => "cold_chain_unreadable",
    }
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateIngredient {
    /// As written in the generic-name cell, trimmed.
    pub name: String,
    pub strength: Strength,
}

/// A row read completely: enough for a draft, with nothing added that the row or an
/// approved mapping does not say. `label` is the product cell verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Candidate {
    Medicine {
        label: String,
        ingredients: Vec<CandidateIngredient>,
        dosage_form: DosageForm,
        route: Route,
        release_type: ReleaseType,
        /// The row's WHO ATC code, when its cell holds exactly one (2c); a search aid,
        /// so a blank or unreadable cell does not keep the row from the catalogue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        atc_code: Option<AtcCode>,
    },
    Device {
        label: String,
        /// Strength value and unit cells as written ("10 ML", "18 GAUGE").
        size: String,
    },
    Other {
        label: String,
    },
    /// A row of a manufacturer list (`catalogue::manufacturer_import`).
    Manufacturer {
        /// The legacy system's code, kept to link its items later.
        code: String,
        name: String,
    },
    /// A row of the product template (`catalogue::item_import`).
    Item(Box<ItemCandidate>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Parsed {
    Candidate(Candidate),
    /// At least one reason, each once, in the order found.
    Review(Vec<ReviewReason>),
}

/// Where the needed columns are in a file, found by header name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListColumns {
    pub name: usize,
    pub generic: usize,
    pub strength_value: usize,
    pub strength_unit: usize,
    pub dosage_form: usize,
    /// Optional: the WHO ATC code column, when the file has one.
    pub atc: Option<usize>,
}

/// Accepted header names of the optional ATC code column.
const ATC_NAMES: &[&str] = &["who atc code", "atc code", "atc"];

/// Accepted header names per column, compared with [`normalize_name`].
const COLUMN_NAMES: [(&str, &[&str]); 5] = [
    ("product", &["product sku", "product", "product name"]),
    (
        "generic name",
        &["generic name inn", "generic name", "generic"],
    ),
    ("strength value", &["strength value"]),
    ("strength unit", &["strength unit"]),
    ("dosage form", &["dosage form"]),
];

impl ListColumns {
    /// Finds each column by name; `Err` lists the columns not found.
    pub fn find(header: &[String]) -> Result<Self, Vec<&'static str>> {
        let names: Vec<String> = header.iter().map(|h| normalize_name(h)).collect();
        let mut found = Vec::new();
        let mut missing = Vec::new();
        for (column, accepted) in COLUMN_NAMES {
            match names.iter().position(|n| accepted.contains(&n.as_str())) {
                Some(index) => found.push(index),
                None => missing.push(column),
            }
        }
        if !missing.is_empty() {
            return Err(missing);
        }
        Ok(Self {
            name: found[0],
            generic: found[1],
            strength_value: found[2],
            strength_unit: found[3],
            dosage_form: found[4],
            atc: names.iter().position(|n| ATC_NAMES.contains(&n.as_str())),
        })
    }
}

/// Cell text meaning "nothing here".
pub(super) fn is_blank(cell: &str) -> bool {
    let t = cell.trim();
    t.is_empty() || ["n/a", "na", "-", "none", "nil"].contains(&t.to_lowercase().as_str())
}

/// Review reasons in the order found, each once.
#[derive(Default)]
pub(super) struct Reasons(Vec<ReviewReason>);

impl Reasons {
    pub(super) fn add(&mut self, reason: ReviewReason) {
        if !self.0.contains(&reason) {
            self.0.push(reason);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn into_vec(self) -> Vec<ReviewReason> {
        self.0
    }
}

/// Reads one row. `forms` holds the approved mappings by [`form_wording_key`].
pub fn parse_row(
    columns: &ListColumns,
    cells: &[String],
    forms: &HashMap<String, MappedForm>,
) -> Parsed {
    let cell = |i: usize| cells.get(i).map_or("", String::as_str);
    if cells.iter().all(|c| c.trim().is_empty()) {
        return Parsed::Review(vec![ReviewReason::BlankRow]);
    }
    let mut reasons = Reasons::default();

    let raw_label = cell(columns.name);
    let label = if raw_label.trim().is_empty() {
        reasons.add(ReviewReason::NameMissing);
        None
    } else {
        match OriginalLabel::parse(raw_label) {
            Ok(label) => Some(label.as_str().to_owned()),
            Err(_) => {
                reasons.add(ReviewReason::NameTooLong);
                None
            }
        }
    };

    let form = forms.get(&form_wording_key(cell(columns.dosage_form)));
    let candidate = match form {
        None => {
            reasons.add(ReviewReason::FormUnmapped);
            None
        }
        Some(MappedForm::Review) => {
            reasons.add(ReviewReason::FormNeedsReview);
            None
        }
        Some(MappedForm::Other) => {
            named(label, &mut reasons).map(|label| Candidate::Other { label })
        }
        Some(MappedForm::Device) => {
            let label = named(label, &mut reasons);
            let size = device_size(cell(columns.strength_value), cell(columns.strength_unit));
            if size.is_none() {
                reasons.add(ReviewReason::DeviceAttributesMissing);
            }
            label
                .zip(size)
                .map(|(label, size)| Candidate::Device { label, size })
        }
        Some(MappedForm::Medicine {
            dosage_form,
            route,
            release_type,
        }) => {
            if *release_type == ReleaseType::Immediate && names_a_release(raw_label) {
                reasons.add(ReviewReason::ReleaseTypeInName);
            }
            let ingredients = medicine_ingredients(
                cell(columns.generic),
                cell(columns.strength_value),
                cell(columns.strength_unit),
                &mut reasons,
            );
            label
                .zip(ingredients)
                .map(|(label, ingredients)| Candidate::Medicine {
                    label,
                    ingredients,
                    dosage_form: *dosage_form,
                    route: *route,
                    release_type: *release_type,
                    atc_code: columns.atc.and_then(|i| AtcCode::from_cell(cell(i))),
                })
        }
    };
    match candidate {
        Some(candidate) if reasons.is_empty() => Parsed::Candidate(candidate),
        _ => Parsed::Review(reasons.into_vec()),
    }
}

/// Words that state a release profile. An immediate-release mapping with one of these in
/// the name is a contradiction for a person to settle, not for the parser to pick.
const RELEASE_WORDS: &[&str] = &[
    "sr",
    "xr",
    "mr",
    "er",
    "cr",
    "xl",
    "la",
    "cd",
    "ec",
    "retard",
    "sustained",
    "extended",
    "modified",
    "prolonged",
    "controlled",
    "delayed",
    "enteric",
];

pub(super) fn names_a_release(label: &str) -> bool {
    normalize_name(label)
        .split(' ')
        .any(|word| RELEASE_WORDS.contains(&word))
}

/// A device or other good is named by its label, which must fit a catalogue name
/// (200 characters) as well as a source label (500).
fn named(label: Option<String>, reasons: &mut Reasons) -> Option<String> {
    let label = label?;
    if fits_name(&label) {
        Some(label)
    } else {
        reasons.add(ReviewReason::NameTooLong);
        None
    }
}

/// What the catalogue accepts as a name: printable text of at most 200 characters with a
/// letter or digit, still within 200 once case and punctuation are folded.
pub(super) fn fits_name(text: &str) -> bool {
    let normalized = normalize_name(text);
    catalogue_text("name", text, MAX_NAME_CHARS).is_ok()
        && !normalized.is_empty()
        && normalized.chars().count() <= MAX_NAME_CHARS
}

/// A device is told apart by its size, taken verbatim from the strength cells.
fn device_size(value: &str, unit: &str) -> Option<String> {
    if is_blank(value) || is_blank(unit) {
        return None;
    }
    let size = format!("{} {}", value.trim(), unit.trim());
    catalogue_text("size", &size, MAX_SIZE_CHARS).ok()
}

/// Separators between ingredient names in a combination ("A + B", "A / B", "A and B").
fn split_generic(generic: &str) -> Vec<String> {
    let mut text = format!(" {} ", generic.trim());
    for word in [" and ", " AND ", " And ", " & "] {
        text = text.replace(word, "+");
    }
    text.split(['+', '/', ','])
        .map(|part| part.trim().to_owned())
        .collect()
}

/// The ingredients a generic-name cell lists, each once; `None` with the reason added.
pub(super) fn ingredient_names(generic: &str, reasons: &mut Reasons) -> Option<Vec<String>> {
    if is_blank(generic) {
        reasons.add(ReviewReason::GenericMissing);
        return None;
    }
    let names = split_generic(generic);
    let mut seen = HashSet::new();
    let readable = names.len() <= MAX_INGREDIENTS
        && names
            .iter()
            .all(|n| fits_name(n) && seen.insert(normalize_name(n)));
    if readable {
        return Some(names);
    }
    reasons.add(ReviewReason::IngredientUnreadable);
    None
}

fn medicine_ingredients(
    generic: &str,
    value: &str,
    unit: &str,
    reasons: &mut Reasons,
) -> Option<Vec<CandidateIngredient>> {
    let names = ingredient_names(generic, reasons);

    if is_blank(value) {
        reasons.add(ReviewReason::StrengthMissing);
        return None;
    }
    let Some(amounts) = value
        .split('/')
        .map(|v| PositiveAmount::parse("strength", v).ok())
        .collect::<Option<Vec<_>>>()
    else {
        reasons.add(ReviewReason::StrengthUnreadable);
        return None;
    };
    let Some(spec) = parse_unit(unit) else {
        reasons.add(ReviewReason::UnitUnknown);
        return None;
    };
    let names = names?;
    if amounts.len() != names.len() {
        reasons.add(ReviewReason::StrengthCountMismatch);
        return None;
    }
    let strengths: Vec<Option<Strength>> = match spec {
        UnitSpec::Single {
            unit,
            per,
            per_written,
        } => {
            // "500 / 125" with "MG/ML" could be mg/mL each, or mg and mL apart.
            if names.len() > 1 && per.is_some() && !per_written {
                reasons.add(ReviewReason::UnitAmbiguous);
                return None;
            }
            amounts
                .iter()
                .map(|a| Strength::new(*a, unit, per.map(|p| p.0), per.map(|p| p.1)).ok())
                .collect()
        }
        UnitSpec::Parts(units) if units.len() == names.len() => amounts
            .iter()
            .zip(units)
            .map(|(a, u)| Strength::new(*a, u, None, None).ok())
            .collect(),
        UnitSpec::Parts(_) => {
            reasons.add(ReviewReason::UnitUnknown);
            return None;
        }
    };
    let Some(strengths) = strengths.into_iter().collect::<Option<Vec<_>>>() else {
        reasons.add(ReviewReason::UnitUnknown);
        return None;
    };
    Some(
        names
            .into_iter()
            .zip(strengths)
            .map(|(name, strength)| CandidateIngredient { name, strength })
            .collect(),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UnitSpec {
    /// One unit for every amount, maybe "per" something: MG, MG/5ML, G/100ML.
    Single {
        unit: MeasurementUnit,
        per: Option<(PositiveAmount, MeasurementUnit)>,
        /// The "per" amount was written ("5ML"), not implied ("ML").
        per_written: bool,
    },
    /// One unit per amount: "MG / IU / MG".
    Parts(Vec<MeasurementUnit>),
}

pub(super) fn simple_unit(text: &str) -> Option<MeasurementUnit> {
    Some(match text {
        "MCG" | "µG" | "UG" => MeasurementUnit::Mcg,
        "MG" => MeasurementUnit::Mg,
        "G" | "GM" => MeasurementUnit::G,
        "ML" => MeasurementUnit::Ml,
        "IU" => MeasurementUnit::Iu,
        "MMOL" => MeasurementUnit::Mmol,
        "%" => MeasurementUnit::Percent,
        _ => return None,
    })
}

/// "5ML" → (5, mL); "ML" → (1, mL).
fn per_part(text: &str) -> Option<(PositiveAmount, MeasurementUnit, bool)> {
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let unit = simple_unit(unit)?;
    if number.is_empty() {
        let one = PositiveAmount::parse("per_amount", "1").ok()?;
        Some((one, unit, false))
    } else {
        Some((
            PositiveAmount::parse("per_amount", number).ok()?,
            unit,
            true,
        ))
    }
}

fn parse_unit(raw: &str) -> Option<UnitSpec> {
    let text: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_uppercase)
        .collect();
    if text.is_empty() {
        return None;
    }
    let parts: Vec<&str> = text.split('/').collect();
    if let [single] = parts.as_slice() {
        return simple_unit(single).map(|unit| UnitSpec::Single {
            unit,
            per: None,
            per_written: false,
        });
    }
    if let [first, second] = parts.as_slice()
        && let Some(unit) = simple_unit(first)
        && let Some((amount, per_unit, written)) = per_part(second)
        && per_unit.can_be_denominator()
    {
        return Some(UnitSpec::Single {
            unit,
            per: Some((amount, per_unit)),
            per_written: written,
        });
    }
    parts
        .iter()
        .map(|p| simple_unit(p))
        .collect::<Option<Vec<_>>>()
        .map(UnitSpec::Parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Vec<String> {
        [
            "Product / SKU",
            "generic_name (INN)",
            "strength_value",
            "strength_unit",
            "dosage_form",
            "who_atc_code",
        ]
        .map(String::from)
        .to_vec()
    }

    fn columns() -> ListColumns {
        ListColumns::find(&header()).expect("columns")
    }

    fn forms() -> HashMap<String, MappedForm> {
        let tablet = MappedForm::Medicine {
            dosage_form: DosageForm::Tablet,
            route: Route::Oral,
            release_type: ReleaseType::Immediate,
        };
        let syrup = MappedForm::Medicine {
            dosage_form: DosageForm::Syrup,
            route: Route::Oral,
            release_type: ReleaseType::Immediate,
        };
        let sr_tablet = MappedForm::Medicine {
            dosage_form: DosageForm::Tablet,
            route: Route::Oral,
            release_type: ReleaseType::Extended,
        };
        [
            ("Tablet", tablet),
            ("Syrup", syrup),
            ("TABLET (SUSTAINED RELEASE)", sr_tablet),
            ("Medical Supply / Device", MappedForm::Device),
            ("Toothpaste", MappedForm::Other),
            ("Tablet / Capsule", MappedForm::Review),
        ]
        .into_iter()
        .map(|(w, f)| (form_wording_key(w), f))
        .collect()
    }

    /// Synthetic rows only: never the client's list.
    fn parse(cells: [&str; 5]) -> Parsed {
        let mut row: Vec<String> = cells.map(String::from).to_vec();
        row.push("X00XX00".into());
        parse_row(&columns(), &row, &forms())
    }

    fn reasons(cells: [&str; 5]) -> Vec<ReviewReason> {
        match parse(cells) {
            Parsed::Review(reasons) => reasons,
            Parsed::Candidate(c) => panic!("expected review, got {c:?}"),
        }
    }

    fn medicine(cells: [&str; 5]) -> Vec<(String, String)> {
        match parse(cells) {
            Parsed::Candidate(Candidate::Medicine { ingredients, .. }) => ingredients
                .into_iter()
                .map(|i| (i.name, i.strength.key()))
                .collect(),
            other => panic!("expected a medicine, got {other:?}"),
        }
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn columns_are_found_by_name_in_any_order() {
        let mut shuffled = header();
        shuffled.reverse();
        let found = ListColumns::find(&shuffled).expect("columns");
        assert_eq!(found.name, 5);
        assert_eq!(found.dosage_form, 1);
        assert_eq!(
            ListColumns::find(&["Product".into(), "Generic".into()]),
            Err(vec!["strength value", "strength unit", "dosage form"])
        );
    }

    #[test]
    fn a_plain_medicine_row_becomes_a_candidate() {
        let parsed = parse([" Synthol 10mg Tabs ", "Synthol", "10", "MG", "TABLET"]);
        assert_eq!(
            parsed,
            Parsed::Candidate(Candidate::Medicine {
                label: " Synthol 10mg Tabs ".into(),
                ingredients: vec![CandidateIngredient {
                    name: "Synthol".into(),
                    strength: Strength::new(
                        PositiveAmount::parse("a", "10").expect("amount"),
                        MeasurementUnit::Mg,
                        None,
                        None
                    )
                    .expect("strength"),
                }],
                dosage_form: DosageForm::Tablet,
                route: Route::Oral,
                release_type: ReleaseType::Immediate,
                atc_code: Some(AtcCode::parse("X00XX00").expect("code")),
            }),
            "the label is kept verbatim; the form comes from the mapping, any case"
        );
    }

    #[test]
    fn concentrations_are_read_as_written() {
        assert_eq!(
            medicine(["Synthol Syrup", "Synthol", "125", "MG / 5ML", "Syrup"]),
            pairs(&[("Synthol", "125mg/5ml")])
        );
        assert_eq!(
            medicine(["Synthol Syrup", "Synthol", "2.5", "mg/ml", "Syrup"]),
            pairs(&[("Synthol", "2.5mg/1ml")])
        );
        assert_eq!(
            medicine(["Synthol Syrup", "Synthol", "1", "G/100ML", "Syrup"]),
            pairs(&[("Synthol", "1g/100ml")])
        );
        assert_eq!(
            medicine(["Synthol Tab", "Synthol", "50", "GM", "Tablet"]),
            pairs(&[("Synthol", "50g")])
        );
    }

    #[test]
    fn combinations_need_one_strength_per_ingredient() {
        assert_eq!(
            medicine([
                "Combo Tab",
                "Synthol + Testine",
                "500 / 125",
                "MG",
                "Tablet"
            ]),
            pairs(&[("Synthol", "500mg"), ("Testine", "125mg")])
        );
        assert_eq!(
            medicine([
                "Combo Syrup",
                "Synthol and Testine",
                "250/62.5",
                "MG/5ML",
                "Syrup"
            ]),
            pairs(&[("Synthol", "250mg/5ml"), ("Testine", "62.5mg/5ml")])
        );
        assert_eq!(
            medicine([
                "Triple",
                "Synthol, Testine & Fakeol",
                "1 / 2 / 3",
                "MG / IU / MG",
                "Tablet"
            ]),
            pairs(&[("Synthol", "1mg"), ("Testine", "2iu"), ("Fakeol", "3mg")])
        );
        // The single strength column is never split across ingredients by guesswork.
        assert_eq!(
            reasons(["Combo Tab", "Synthol/Testine", "500", "MG", "Tablet"]),
            [ReviewReason::StrengthCountMismatch]
        );
        assert_eq!(
            reasons(["One", "Synthol", "500 / 125", "MG", "Tablet"]),
            [ReviewReason::StrengthCountMismatch]
        );
        assert_eq!(
            reasons(["Combo", "Synthol + Testine", "5 / 1", "MG / ML", "Syrup"]),
            [ReviewReason::UnitAmbiguous],
            "mg/mL each, or mg and mL apart"
        );
        assert_eq!(
            reasons([
                "Combo",
                "Synthol + Testine",
                "5 / 1",
                "MG / IU / MG",
                "Tablet"
            ]),
            [ReviewReason::UnitUnknown]
        );
        assert_eq!(
            reasons(["Combo", "Synthol + synthol", "5 / 1", "MG", "Tablet"]),
            [ReviewReason::IngredientUnreadable]
        );
    }

    #[test]
    fn unreadable_strengths_and_units_go_to_review() {
        assert_eq!(
            reasons(["Synthol", "Synthol", "", "", "Tablet"]),
            [ReviewReason::StrengthMissing]
        );
        assert_eq!(
            reasons(["Synthol", "Synthol", "N/A", "N/A", "Tablet"]),
            [ReviewReason::StrengthMissing]
        );
        for value in ["10-x", "x 10", "0", "1,000", "10 mg"] {
            assert_eq!(
                reasons(["Synthol", "Synthol", value, "MG", "Tablet"]),
                [ReviewReason::StrengthUnreadable],
                "{value}"
            );
        }
        for unit in [
            "",
            "L",
            "MIU",
            "MCG / DOSE",
            "G / SACHET",
            "% / 5ML",
            "INCH",
        ] {
            assert_eq!(
                reasons(["Synthol", "Synthol", "10", unit, "Tablet"]),
                [ReviewReason::UnitUnknown],
                "{unit:?}"
            );
        }
    }

    #[test]
    fn the_form_mapping_decides_the_kind_and_its_route() {
        assert_eq!(
            reasons(["Synthol", "Synthol", "10", "MG", "Caplet"]),
            [ReviewReason::FormUnmapped]
        );
        assert_eq!(
            reasons(["Synthol", "Synthol", "10", "MG", ""]),
            [ReviewReason::FormUnmapped]
        );
        assert_eq!(
            reasons(["Synthol", "Synthol", "10", "MG", "tablet/capsule"]),
            [ReviewReason::FormNeedsReview]
        );
        assert_eq!(
            parse(["Mint Paste", "", "", "", "TOOTHPASTE"]),
            Parsed::Candidate(Candidate::Other {
                label: "Mint Paste".into()
            })
        );
    }

    #[test]
    fn a_release_word_contradicting_the_mapping_goes_to_review() {
        for name in [
            "Synthol SR 10mg",
            "Synthol-XR",
            "Synthol Retard",
            "Synthol (EC)",
        ] {
            assert_eq!(
                reasons([name, "Synthol", "10", "MG", "Tablet"]),
                [ReviewReason::ReleaseTypeInName],
                "{name}"
            );
        }
        assert!(matches!(
            parse([
                "Synthol SR 10mg",
                "Synthol",
                "10",
                "MG",
                "Tablet (Sustained Release)"
            ]),
            Parsed::Candidate(Candidate::Medicine {
                release_type: ReleaseType::Extended,
                ..
            })
        ));
        assert!(
            matches!(
                parse(["Larvex Tablets", "Synthol", "10", "MG", "Tablet"]),
                Parsed::Candidate(_)
            ),
            "only whole words count"
        );
    }

    #[test]
    fn devices_are_told_apart_by_their_written_size() {
        assert_eq!(
            parse(["Test Syringe", "N/A", "10", "ML", "Medical Supply / Device"]),
            Parsed::Candidate(Candidate::Device {
                label: "Test Syringe".into(),
                size: "10 ML".into()
            })
        );
        assert_eq!(
            reasons([
                "Test Gloves",
                "N/A",
                "N/A",
                "N/A",
                "Medical Supply / Device"
            ]),
            [ReviewReason::DeviceAttributesMissing]
        );
    }

    #[test]
    fn every_reason_is_reported_once() {
        assert_eq!(
            reasons(["", "", "x", "", "Tablet"]),
            [
                ReviewReason::NameMissing,
                ReviewReason::GenericMissing,
                ReviewReason::StrengthUnreadable
            ]
        );
        let blank: Vec<String> = ["", " ", "", "", "", ""].map(String::from).to_vec();
        assert_eq!(
            parse_row(&columns(), &blank, &forms()),
            Parsed::Review(vec![ReviewReason::BlankRow])
        );
        let long = "a".repeat(501);
        assert_eq!(
            reasons([&long, "Synthol", "10", "MG", "Tablet"]),
            [ReviewReason::NameTooLong]
        );
    }

    #[test]
    fn candidates_fit_the_catalogue_limits() {
        // A label up to 500 characters names a medicine (it is kept as source wording), but
        // a device or other good is named by its label, which must fit 200.
        let long = "a".repeat(201);
        assert!(matches!(
            parse([&long, "Synthol", "10", "MG", "Tablet"]),
            Parsed::Candidate(Candidate::Medicine { .. })
        ));
        assert_eq!(
            reasons([&long, "N/A", "10", "ML", "Medical Supply / Device"]),
            [ReviewReason::NameTooLong]
        );
        assert_eq!(
            reasons([&long, "N/A", "", "", "Toothpaste"]),
            [ReviewReason::NameTooLong]
        );
        // 150 characters, but lower-casing "İ" adds a combining dot: over 200 once folded.
        let grows = "İ".repeat(150);
        assert_eq!(
            reasons([&grows, "N/A", "", "", "Toothpaste"]),
            [ReviewReason::NameTooLong]
        );
        let fits = "a".repeat(200);
        assert!(matches!(
            parse([&fits, "N/A", "", "", "Toothpaste"]),
            Parsed::Candidate(Candidate::Other { .. })
        ));

        // Ingredient names need a letter or digit, and at most 20 of them.
        assert_eq!(
            reasons(["Mix", "Synthol + --", "1 / 2", "MG", "Tablet"]),
            [ReviewReason::IngredientUnreadable]
        );
        let names = |n: usize| (1..=n).map(|i| format!("I{i}")).collect::<Vec<_>>();
        let values = |n: usize| (1..=n).map(|i| i.to_string()).collect::<Vec<_>>();
        assert_eq!(
            medicine([
                "Mix",
                &names(20).join(" + "),
                &values(20).join(" / "),
                "MG",
                "Tablet"
            ])
            .len(),
            20
        );
        assert_eq!(
            reasons([
                "Mix",
                &names(21).join(" + "),
                &values(21).join(" / "),
                "MG",
                "Tablet"
            ]),
            [ReviewReason::IngredientUnreadable]
        );
    }

    #[test]
    fn short_rows_read_missing_cells_as_blank() {
        let row: Vec<String> = vec!["Synthol".into(), "Synthol".into()];
        assert_eq!(
            parse_row(&columns(), &row, &forms()),
            Parsed::Review(vec![ReviewReason::FormUnmapped])
        );
    }

    #[test]
    fn candidates_and_mappings_round_trip_as_json() {
        let Parsed::Candidate(candidate) = parse([
            "Combo Syrup",
            "Synthol + Testine",
            "250/62.5",
            "MG/5ML",
            "Syrup",
        ]) else {
            panic!("candidate");
        };
        let json = serde_json::to_value(&candidate).expect("json");
        assert_eq!(json["kind"], "medicine");
        assert_eq!(json["dosage_form"], "syrup");
        let back: Candidate = serde_json::from_value(json).expect("back");
        assert_eq!(back, candidate);
        for form in forms().into_values() {
            let json = serde_json::to_value(form).expect("json");
            assert_eq!(
                serde_json::from_value::<MappedForm>(json).expect("back"),
                form
            );
        }
    }

    #[test]
    fn a_medicine_keeps_one_readable_atc_code() {
        let columns = columns();
        assert_eq!(columns.atc, Some(5));
        let atc = |cell: &str| {
            let cells: Vec<String> = ["Synthol 10mg Tabs", "Synthol", "10", "MG", "Tablet", cell]
                .map(String::from)
                .to_vec();
            match parse_row(&columns, &cells, &forms()) {
                Parsed::Candidate(Candidate::Medicine { atc_code, .. }) => {
                    atc_code.map(String::from)
                }
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(atc(" j01ca04 ").as_deref(), Some("J01CA04"));
        assert_eq!(atc("J01").as_deref(), Some("J01"));
        for unreadable in ["", "N/A", "J01CA04 / J01CR02", "J01CA04 (synthol)"] {
            assert_eq!(
                atc(unreadable),
                None,
                "{unreadable}: the row is still a candidate"
            );
        }
        let without: Vec<String> = header()[..5].to_vec();
        assert_eq!(ListColumns::find(&without).expect("columns").atc, None);
    }
}
