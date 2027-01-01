//! Reading one row of the product template the client fills in: brand name, generic name,
//! strength and form, how the item is packed, who makes it and who sells it to Medina.
//! Pure functions: the caller supplies what each dosage form means (`template_forms` has
//! the template's own).
//!
//! The same rule as the product list (`list_import`): a row is read completely or it goes to
//! review with its reasons. A strength, pack or unit that could mean two things is never
//! settled here. Prices and VAT are not read: they stay in the staged row.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::classification::{DosageForm, ReleaseType, Route};
use super::list_import::{
    Candidate, CandidateIngredient, MappedForm, Parsed, Reasons, ReviewReason, fits_name,
    form_wording_key, ingredient_names, is_blank, names_a_release, simple_unit,
};
use super::manufacturer_import::MAX_CODE_CHARS;
use super::naming::{catalogue_text, normalize_name};
use super::packaging::MAX_FACTOR;
use super::strength::{MeasurementUnit, Strength};
use crate::shared::amount::PositiveAmount;

/// Longest size text of a device (`DeviceAttributes::size`).
const MAX_SIZE_CHARS: usize = 100;

/// Where the template's columns are, found by the words its headers start with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemColumns {
    pub code: usize,
    pub brand: usize,
    pub generic: usize,
    pub strength: usize,
    pub form: usize,
    pub sold_by: usize,
    pub pieces: usize,
    pub piece: usize,
    pub manufacturer: Option<usize>,
    pub supplier: Option<usize>,
    /// Files filled in before the template had it do not.
    pub cold_chain: Option<usize>,
}

impl ItemColumns {
    /// Finds each column by name; `Err` lists the needed columns not found. A header may go
    /// on after the name, as the template's do: "BRAND NAME (name on the box)".
    pub fn find(header: &[String]) -> Result<Self, Vec<&'static str>> {
        let names: Vec<String> = header.iter().map(|h| normalize_name(h)).collect();
        let at = |accepted: &[&str]| {
            names.iter().position(|n| {
                accepted.iter().any(|a| {
                    n.strip_prefix(a)
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
                })
            })
        };
        let mut missing = Vec::new();
        let mut need = |column: &'static str, accepted: &[&str]| {
            at(accepted).unwrap_or_else(|| {
                missing.push(column);
                0
            })
        };
        let found = Self {
            code: need("item code", &["item code"]),
            brand: need("brand name", &["brand name"]),
            generic: need("generic name", &["generic name"]),
            strength: need("strength", &["strength"]),
            form: need("form", &["form", "dosage form"]),
            sold_by: need("sold by the", &["sold by"]),
            pieces: need("pieces in each", &["pieces in each"]),
            piece: need("one piece is a", &["one piece is"]),
            manufacturer: at(&["manufacturer"]),
            supplier: at(&["main supplier", "supplier"]),
            cold_chain: at(&["cold chain"]),
        };
        if missing.is_empty() {
            Ok(found)
        } else {
            Err(missing)
        }
    }
}

/// What each form in the template's own list means, so a file can be read without anyone
/// mapping them first. An approved mapping for the same wording is used instead. Wordings
/// that name no single form or route always need a person.
pub fn template_forms() -> impl Iterator<Item = (&'static str, MappedForm)> {
    use DosageForm as F;
    use ReleaseType::{Extended, Immediate, NotApplicable};
    let medicine = |dosage_form, route, release_type| MappedForm::Medicine {
        dosage_form,
        route,
        release_type,
    };
    [
        ("Tablet", medicine(F::Tablet, Route::Oral, Immediate)),
        (
            "Tablet (slow release)",
            medicine(F::Tablet, Route::Oral, Extended),
        ),
        ("Capsule", medicine(F::Capsule, Route::Oral, Immediate)),
        ("Syrup", medicine(F::Syrup, Route::Oral, NotApplicable)),
        (
            "Suspension",
            medicine(F::Suspension, Route::Oral, NotApplicable),
        ),
        ("Oral drops", medicine(F::Drops, Route::Oral, NotApplicable)),
        (
            "Eye drops",
            medicine(F::Drops, Route::Ophthalmic, NotApplicable),
        ),
        ("Ear drops", medicine(F::Drops, Route::Otic, NotApplicable)),
        (
            "Injection into a vein (IV)",
            medicine(F::Injection, Route::Intravenous, NotApplicable),
        ),
        (
            "Injection into a muscle (IM)",
            medicine(F::Injection, Route::Intramuscular, NotApplicable),
        ),
        (
            "Injection under the skin (SC)",
            medicine(F::Injection, Route::Subcutaneous, NotApplicable),
        ),
        ("Cream", medicine(F::Cream, Route::Topical, NotApplicable)),
        (
            "Ointment",
            medicine(F::Ointment, Route::Topical, NotApplicable),
        ),
        ("Gel", medicine(F::Gel, Route::Topical, NotApplicable)),
        ("Lotion", medicine(F::Lotion, Route::Topical, NotApplicable)),
        (
            "Inhaler",
            medicine(F::Inhaler, Route::Inhalation, NotApplicable),
        ),
        (
            "Suppository",
            medicine(F::Suppository, Route::Rectal, NotApplicable),
        ),
        (
            "Pessary",
            medicine(F::Pessary, Route::Vaginal, NotApplicable),
        ),
        ("Not a medicine", MappedForm::Other),
        ("Nasal drops or spray", MappedForm::Review),
        ("Injection (more than one way)", MappedForm::Review),
        ("Powder", MappedForm::Review),
        ("Other", MappedForm::Review),
    ]
    .into_iter()
}

/// How an item is packed: sold and bought by the `sale_unit`, which holds `pieces` of the
/// `piece` it is counted in. A single bottle is one bottle of one bottle.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ItemPack {
    /// Unit code, such as `box`.
    pub sale_unit: String,
    /// Unit code, such as `tablet`: the unit stock is counted in.
    pub piece: String,
    pub pieces: u32,
}

/// Units the template may name: the unit code, which is also what a person writes, and its
/// plural.
const UNITS: &[(&str, &str)] = &[
    ("tablet", "tablets"),
    ("capsule", "capsules"),
    ("sachet", "sachets"),
    ("vial", "vials"),
    ("ampoule", "ampoules"),
    ("bottle", "bottles"),
    ("tube", "tubes"),
    ("suppository", "suppositories"),
    ("pessary", "pessaries"),
    ("strip", "strips"),
    ("pack", "packs"),
    ("box", "boxes"),
    ("carton", "cartons"),
    ("piece", "pieces"),
];

fn unit_code(cell: &str) -> Option<&'static str> {
    let written = normalize_name(cell);
    UNITS
        .iter()
        .find(|(one, many)| written == *one || written == *many)
        .map(|(one, _)| *one)
}

impl ItemPack {
    /// `None` when a unit is not one Medina counts in, the number is not a whole number from
    /// 1, or a unit is said to hold several of itself ("a box of 10 boxes").
    fn read(sold_by: &str, pieces: &str, piece: &str) -> Option<Self> {
        let sale_unit = unit_code(sold_by)?;
        let piece = unit_code(piece)?;
        let digits = pieces.trim();
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let pieces: u32 = digits.parse().ok()?;
        if !(1..=MAX_FACTOR).contains(&pieces) || (sale_unit == piece && pieces != 1) {
            return None;
        }
        Some(Self {
            sale_unit: sale_unit.to_owned(),
            piece: piece.to_owned(),
            pieces,
        })
    }

    /// The item is sold in the very unit it is counted in.
    pub fn is_single(&self) -> bool {
        self.sale_unit == self.piece
    }

    /// What the stock item is called: "Box of 100 tablets", "Bottle".
    pub fn presentation(&self) -> String {
        let mut unit = self.sale_unit.clone();
        if let Some(first) = unit.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        if self.is_single() {
            return unit;
        }
        let piece = UNITS
            .iter()
            .find(|(one, _)| *one == self.piece)
            .filter(|_| self.pieces != 1)
            .map_or(self.piece.as_str(), |(_, many)| many);
        format!("{unit} of {} {piece}", self.pieces)
    }
}

/// A template row read completely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemCandidate {
    /// The item's code in the legacy system, kept with the stock item.
    pub code: String,
    /// The name on the box; absent when the box carries the generic name, or when it is
    /// itself the product's name (goods that are not medicines).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    /// As written; matched to a supplier only when suppliers are linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supplier: Option<String>,
    /// A medicine, a device or other goods.
    pub product: Candidate,
    pub pack: ItemPack,
    /// Kept cold; blank means it is not said, which reads as no.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cold_chain: bool,
}

impl ItemCandidate {
    /// Two rows with the same key describe the same item in the same pack.
    fn key(&self) -> String {
        let name = |n: &Option<String>| n.as_deref().map(normalize_name).unwrap_or_default();
        let what = match &self.product {
            Candidate::Medicine {
                label,
                ingredients,
                dosage_form,
                route,
                release_type,
                ..
            } => {
                let mut parts: Vec<String> = ingredients
                    .iter()
                    .map(|i| format!("{}={}", normalize_name(&i.name), i.strength.key()))
                    .collect();
                parts.sort();
                format!(
                    "{}|{}|{dosage_form}|{route}|{release_type}",
                    normalize_name(label),
                    parts.join(";")
                )
            }
            Candidate::Device { label, size } => {
                format!("{}|{}", normalize_name(label), normalize_name(size))
            }
            Candidate::Other { label } => normalize_name(label),
            Candidate::Manufacturer { .. } | Candidate::Item(_) => String::new(),
        };
        format!(
            "{what}|{}|{}|{}/{}/{}",
            name(&self.brand),
            name(&self.manufacturer),
            self.pack.sale_unit,
            self.pack.pieces,
            self.pack.piece
        )
    }
}

/// Whether a code marks a template's example row: `EXAMPLE`, `Example 2`.
pub fn is_example_code(code: &str) -> bool {
    let code = code.trim().to_lowercase();
    code.strip_prefix("example").is_some_and(|rest| {
        rest.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '_'))
    })
}

/// A name in an optional column: absent when blank, refused when the catalogue would not
/// take it.
fn optional_name(cell: &str, reasons: &mut Reasons) -> Option<String> {
    if is_blank(cell) {
        return None;
    }
    if fits_name(cell) {
        return Some(cell.trim().to_owned());
    }
    reasons.add(ReviewReason::NameTooLong);
    None
}

fn read_row(
    columns: &ItemColumns,
    cells: &[String],
    forms: &HashMap<String, MappedForm>,
) -> Parsed {
    let cell = |i: usize| cells.get(i).map_or("", String::as_str);
    if cells.iter().all(|c| c.trim().is_empty()) {
        return Parsed::Review(vec![ReviewReason::BlankRow]);
    }
    if is_example_code(cell(columns.code)) {
        return Parsed::Review(vec![ReviewReason::ExampleRow]);
    }
    let mut reasons = Reasons::default();
    let code = catalogue_text("code", cell(columns.code), MAX_CODE_CHARS).ok();
    if code.is_none() {
        reasons.add(ReviewReason::CodeMissing);
    }
    let written = cell(columns.brand).trim();
    let name = if is_blank(written) {
        reasons.add(ReviewReason::NameMissing);
        None
    } else if fits_name(written) {
        Some(written.to_owned())
    } else {
        reasons.add(ReviewReason::NameTooLong);
        None
    };
    let product = read_product(columns, cells, forms, name, &mut reasons);
    let optional = |column: Option<usize>, reasons: &mut Reasons| {
        column.and_then(|i| optional_name(cell(i), reasons))
    };
    let manufacturer = optional(columns.manufacturer, &mut reasons);
    let supplier = optional(columns.supplier, &mut reasons);
    let pack = ItemPack::read(
        cell(columns.sold_by),
        cell(columns.pieces),
        cell(columns.piece),
    );
    if pack.is_none() {
        reasons.add(ReviewReason::PackUnreadable);
    }
    let cold_chain = match columns
        .cold_chain
        .map(|i| normalize_name(cell(i)))
        .as_deref()
    {
        Some("yes") => true,
        None | Some("" | "no") => false,
        Some(_) => {
            reasons.add(ReviewReason::ColdChainUnreadable);
            false
        }
    };
    match (code, product, pack) {
        (Some(code), Some((product, brand)), Some(pack)) if reasons.is_empty() => {
            Parsed::Candidate(Candidate::Item(Box::new(ItemCandidate {
                code,
                brand,
                manufacturer,
                supplier,
                product,
                pack,
                cold_chain,
            })))
        }
        _ => Parsed::Review(reasons.into_vec()),
    }
}

/// The product a row names, and its brand.
fn read_product(
    columns: &ItemColumns,
    cells: &[String],
    forms: &HashMap<String, MappedForm>,
    name: Option<String>,
    reasons: &mut Reasons,
) -> Option<(Candidate, Option<String>)> {
    let cell = |i: usize| cells.get(i).map_or("", String::as_str);
    let (generic, strength) = (cell(columns.generic).trim(), cell(columns.strength).trim());
    match forms.get(&form_wording_key(cell(columns.form))) {
        None => {
            reasons.add(ReviewReason::FormUnmapped);
            None
        }
        Some(MappedForm::Review) => {
            reasons.add(ReviewReason::FormNeedsReview);
            None
        }
        Some(MappedForm::Medicine {
            dosage_form,
            route,
            release_type,
        }) => {
            if *release_type == ReleaseType::Immediate && names_a_release(cell(columns.brand)) {
                reasons.add(ReviewReason::ReleaseTypeInName);
            }
            let names = ingredient_names(generic, reasons);
            let strengths = if is_blank(strength) {
                reasons.add(ReviewReason::StrengthMissing);
                None
            } else {
                // Without readable names there is no count to hold the strengths to.
                names.as_ref().and_then(|names| {
                    strengths_of(strength, names.len())
                        .map_err(|reason| reasons.add(reason))
                        .ok()
                })
            };
            let label = name?;
            let ingredients = names?
                .into_iter()
                .zip(strengths?)
                .map(|(name, strength)| CandidateIngredient { name, strength })
                .collect();
            // A box that only carries the generic name has no brand.
            let brand = (normalize_name(&label) != normalize_name(generic)).then(|| label.clone());
            Some((
                Candidate::Medicine {
                    label,
                    ingredients,
                    dosage_form: *dosage_form,
                    route: *route,
                    release_type: *release_type,
                    atc_code: None,
                },
                brand,
            ))
        }
        Some(form @ (MappedForm::Device | MappedForm::Other)) => {
            let size = if is_blank(strength) {
                None
            } else if let Ok(size) = catalogue_text("size", strength, MAX_SIZE_CHARS) {
                Some(size)
            } else {
                reasons.add(ReviewReason::NameTooLong);
                None
            };
            if *form == MappedForm::Device && size.is_none() {
                reasons.add(ReviewReason::DeviceAttributesMissing);
            }
            // With a generic name ("Dressing"), the name on the box is its brand.
            let generic = optional_name(generic, reasons);
            let name = name?;
            let (label, brand) = match generic {
                Some(generic) if normalize_name(&generic) != normalize_name(&name) => {
                    (generic, Some(name))
                }
                _ => (name, None),
            };
            if *form == MappedForm::Device {
                return size.map(|size| (Candidate::Device { label, size }, brand));
            }
            // Other goods have no size of their own: two sizes are two names.
            let label = match size {
                Some(size) => format!("{label} {size}"),
                None => label,
            };
            if !fits_name(&label) {
                reasons.add(ReviewReason::NameTooLong);
                return None;
            }
            Some((Candidate::Other { label }, brand))
        }
    }
}

/// Reads every row. Rows sharing a code (ignoring case), and rows with the same item in the
/// same pack under different codes, all go to review: the file does not say which is right.
pub fn parse_item_rows<'a>(
    columns: &ItemColumns,
    rows: impl Iterator<Item = &'a [String]>,
    forms: &HashMap<String, MappedForm>,
) -> Vec<Parsed> {
    let mut parsed: Vec<Parsed> = rows.map(|cells| read_row(columns, cells, forms)).collect();
    let mut codes: HashMap<String, usize> = HashMap::new();
    let mut items: HashMap<String, usize> = HashMap::new();
    for result in &parsed {
        if let Parsed::Candidate(Candidate::Item(item)) = result {
            *codes.entry(item.code.to_lowercase()).or_default() += 1;
            *items.entry(item.key()).or_default() += 1;
        }
    }
    for result in &mut parsed {
        let Parsed::Candidate(Candidate::Item(item)) = result else {
            continue;
        };
        let mut reasons = Reasons::default();
        if codes[&item.code.to_lowercase()] > 1 {
            reasons.add(ReviewReason::CodeRepeated);
        }
        if items[&item.key()] > 1 {
            reasons.add(ReviewReason::PackRepeated);
        }
        if !reasons.is_empty() {
            *result = Parsed::Review(reasons.into_vec());
        }
    }
    parsed
}

/// One written part of a strength: "500MG", "125", "ML".
struct Part {
    amount: Option<PositiveAmount>,
    unit: Option<MeasurementUnit>,
}

fn read_part(text: &str) -> Result<Part, ReviewReason> {
    let split = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let amount = (!number.is_empty())
        .then(|| PositiveAmount::parse("strength", number))
        .transpose()
        .map_err(|_| ReviewReason::StrengthUnreadable)?;
    let unit = if unit.is_empty() {
        None
    } else if unit.contains(|c: char| c.is_ascii_digit() || c == ',') {
        // "1,000MG", "10-20MG": not one plain amount.
        return Err(ReviewReason::StrengthUnreadable);
    } else {
        Some(simple_unit(unit).ok_or(ReviewReason::UnitUnknown)?)
    };
    if amount.is_none() && unit.is_none() {
        return Err(ReviewReason::StrengthUnreadable);
    }
    Ok(Part { amount, unit })
}

/// Reads a strength cell for `count` ingredients: `500 mg`, `125 mg/5 ml`, `500/125 mg`,
/// `200 mg/40 mg per 5 ml`, `10 mg/g`, `1% w/w`. There is one amount per ingredient, and
/// maybe one more: what they are dissolved in, in ml or g. An amount without a unit takes
/// the unit written after it ("500/125 mg" is 500 mg and 125 mg).
fn strengths_of(cell: &str, count: usize) -> Result<Vec<Strength>, ReviewReason> {
    let mut words: Vec<String> = cell
        .to_uppercase()
        .replace('+', "/")
        .split_whitespace()
        .map(|w| {
            if w == "PER" {
                "/".to_owned()
            } else {
                w.to_owned()
            }
        })
        .collect();
    // "1% w/w": the percentage already says it.
    if words.len() > 1
        && words
            .last()
            .is_some_and(|w| ["W/W", "W/V", "V/V"].contains(&w.as_str()))
    {
        words.pop();
        if !words.last().is_some_and(|w| w.ends_with('%')) {
            return Err(ReviewReason::UnitUnknown);
        }
    }
    let mut parts = words
        .concat()
        .split('/')
        .map(read_part)
        .collect::<Result<Vec<_>, _>>()?;
    let per = if parts.len() == count + 1 {
        // The last part says what the amounts are dissolved in: "/5 ml", "/ml", "/g".
        let last = parts.pop().ok_or(ReviewReason::StrengthUnreadable)?;
        let Some(unit @ (MeasurementUnit::Ml | MeasurementUnit::G)) = last.unit else {
            return Err(ReviewReason::StrengthCountMismatch);
        };
        let amount = match last.amount {
            Some(amount) => amount,
            None => PositiveAmount::parse("per_amount", "1")
                .map_err(|_| ReviewReason::StrengthUnreadable)?,
        };
        Some((amount, unit))
    } else {
        None
    };
    if parts.len() != count {
        return Err(ReviewReason::StrengthCountMismatch);
    }
    // "5 mg/5 ml" for two ingredients is one amount in 5 ml, not 5 mg and 5 ml.
    if count > 1 && per.is_none() && parts.iter().any(|p| p.unit == Some(MeasurementUnit::Ml)) {
        return Err(ReviewReason::StrengthCountMismatch);
    }
    let mut after = None;
    let mut strengths = Vec::with_capacity(count);
    for part in parts.into_iter().rev() {
        let unit = part.unit.or(after).ok_or(ReviewReason::UnitUnknown)?;
        after = Some(unit);
        let amount = part.amount.ok_or(ReviewReason::StrengthCountMismatch)?;
        strengths.push(
            Strength::new(amount, unit, per.map(|p| p.0), per.map(|p| p.1))
                .map_err(|_| ReviewReason::UnitUnknown)?,
        );
    }
    strengths.reverse();
    Ok(strengths)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The template's own headers, line breaks included.
    fn header() -> Vec<String> {
        [
            "Item code",
            "BRAND NAME\n(name on the box)",
            "GENERIC NAME\n(medicine inside)",
            "STRENGTH\n(of the generic)",
            "Form",
            "Sold by the",
            "Pieces in each",
            "One piece is a",
            "Buying price\n(KES, with VAT)",
            "VAT",
            "Manufacturer",
            "Main supplier",
        ]
        .map(String::from)
        .to_vec()
    }

    fn forms() -> HashMap<String, MappedForm> {
        let medicine = |dosage_form, route, release_type| MappedForm::Medicine {
            dosage_form,
            route,
            release_type,
        };
        [
            (
                "Tablet",
                medicine(DosageForm::Tablet, Route::Oral, ReleaseType::Immediate),
            ),
            (
                "Tablet (slow release)",
                medicine(DosageForm::Tablet, Route::Oral, ReleaseType::Extended),
            ),
            (
                "Syrup",
                medicine(DosageForm::Syrup, Route::Oral, ReleaseType::NotApplicable),
            ),
            ("Not a medicine", MappedForm::Other),
            ("Syringe", MappedForm::Device),
            ("Powder", MappedForm::Review),
        ]
        .into_iter()
        .map(|(w, f)| (form_wording_key(w), f))
        .collect()
    }

    /// Code, brand, generic, strength, form, sold by, pieces, piece, manufacturer, supplier.
    /// Synthetic rows only.
    fn row(c: [&str; 10]) -> Vec<String> {
        [
            c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7], "250", "Not sure", c[8], c[9],
        ]
        .map(String::from)
        .to_vec()
    }

    fn parse(rows: &[[&str; 10]]) -> Vec<Parsed> {
        let columns = ItemColumns::find(&header()).expect("columns");
        let rows: Vec<Vec<String>> = rows.iter().map(|r| row(*r)).collect();
        parse_item_rows(&columns, rows.iter().map(Vec::as_slice), &forms())
    }

    fn item(cells: [&str; 10]) -> ItemCandidate {
        match parse(&[cells]).remove(0) {
            Parsed::Candidate(Candidate::Item(item)) => *item,
            other => panic!("expected an item, got {other:?}"),
        }
    }

    fn reasons(cells: [&str; 10]) -> Vec<ReviewReason> {
        match parse(&[cells]).remove(0) {
            Parsed::Review(reasons) => reasons,
            Parsed::Candidate(c) => panic!("expected review, got {c:?}"),
        }
    }

    const SYNTHOL: [&str; 10] = [
        "SYN-1",
        "Synbrand",
        "Synthol",
        "500 mg",
        "Tablet",
        "Box",
        "100",
        "Tablet",
        "Synthetic Labs",
        "Synthetic Supplies Ltd",
    ];

    fn with(changes: &[(usize, &'static str)]) -> [&'static str; 10] {
        let mut cells = SYNTHOL;
        for (i, v) in changes {
            cells[*i] = v;
        }
        cells
    }

    #[test]
    fn columns_are_found_by_the_words_a_header_starts_with() {
        let found = ItemColumns::find(&header()).expect("columns");
        assert_eq!(
            (found.code, found.brand, found.generic, found.strength),
            (0, 1, 2, 3)
        );
        assert_eq!((found.manufacturer, found.supplier), (Some(10), Some(11)));
        let plain: Vec<String> = ["Item code", "Brand names", "Strength", "Form"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            ItemColumns::find(&plain),
            Err(vec![
                "brand name",
                "generic name",
                "sold by the",
                "pieces in each",
                "one piece is a"
            ])
        );
    }

    #[test]
    fn a_full_row_becomes_a_branded_medicine_in_its_pack() {
        let item = item(SYNTHOL);
        assert_eq!(item.code, "SYN-1");
        assert_eq!(item.brand.as_deref(), Some("Synbrand"));
        assert_eq!(item.manufacturer.as_deref(), Some("Synthetic Labs"));
        assert_eq!(item.supplier.as_deref(), Some("Synthetic Supplies Ltd"));
        let Candidate::Medicine {
            label,
            ingredients,
            release_type,
            ..
        } = &item.product
        else {
            panic!("{:?}", item.product);
        };
        assert_eq!(label, "Synbrand");
        assert_eq!(ingredients[0].name, "Synthol");
        assert_eq!(ingredients[0].strength.key(), "500mg");
        assert_eq!(*release_type, ReleaseType::Immediate);
        assert_eq!(item.pack.presentation(), "Box of 100 tablets");
        assert_eq!((item.pack.pieces, item.pack.is_single()), (100, false));
    }

    #[test]
    fn a_box_with_only_the_generic_name_has_no_brand() {
        assert_eq!(item(with(&[(1, " SYNTHOL ")])).brand, None);
        let bare = item(with(&[(8, ""), (9, "-")]));
        assert_eq!((bare.manufacturer, bare.supplier), (None, None));
    }

    #[test]
    fn strengths_are_read_as_written_or_not_at_all() {
        let keys = |cell: &str, count: usize| {
            strengths_of(cell, count)
                .map(|all| all.iter().map(Strength::key).collect::<Vec<_>>().join(" "))
        };
        for (cell, count, read) in [
            ("500 mg", 1, "500mg"),
            ("0.5MG", 1, "0.5mg"),
            ("125 mg/5 ml", 1, "125mg/5ml"),
            ("125mg per 5ml", 1, "125mg/5ml"),
            ("10 mg/ml", 1, "10mg/1ml"),
            ("20 mg / g", 1, "20mg/1g"),
            ("1%", 1, "1percent"),
            ("1 % w/w", 1, "1percent"),
            ("100 iu", 1, "100iu"),
            ("500/125 mg", 2, "500mg 125mg"),
            ("500 mg/125 mg", 2, "500mg 125mg"),
            ("500 mg + 125 mg", 2, "500mg 125mg"),
            ("200 mg/40 mg per 5 ml", 2, "200mg/5ml 40mg/5ml"),
            ("200/40 mg/5 ml", 2, "200mg/5ml 40mg/5ml"),
            ("1 mg/200 iu", 2, "1mg 200iu"),
        ] {
            assert_eq!(keys(cell, count).as_deref(), Ok(read), "{cell}");
        }
        use ReviewReason::{StrengthCountMismatch, StrengthUnreadable, UnitUnknown};
        for (cell, count, reason) in [
            ("500", 1, UnitUnknown),
            ("125/5 ml", 1, UnitUnknown),
            ("100 mcg/dose", 1, UnitUnknown),
            ("5 mg w/w", 1, UnitUnknown),
            ("1,000 mg", 1, StrengthUnreadable),
            ("10-20 mg", 1, StrengthUnreadable),
            ("0 mg", 1, StrengthUnreadable),
            ("5 mg//ml", 1, StrengthUnreadable),
            ("500/125 mg", 1, StrengthCountMismatch),
            ("500 mg", 2, StrengthCountMismatch),
            ("5 mg/5 ml", 2, StrengthCountMismatch),
            ("5 mg/ml", 2, StrengthCountMismatch),
            ("mg", 1, StrengthCountMismatch),
        ] {
            assert_eq!(keys(cell, count), Err(reason), "{cell} for {count}");
        }
    }

    #[test]
    fn cold_chain_is_yes_no_or_not_said() {
        let mut header = header();
        header.push("Cold chain\n(keep in the fridge?)".into());
        let columns = ItemColumns::find(&header).expect("columns");
        let read = |answer: &str| {
            let mut cells: Vec<String> = SYNTHOL.map(String::from).to_vec();
            // The price and VAT columns, which are not read.
            cells.splice(8..8, [String::new(), String::new()]);
            cells.push(answer.into());
            parse_item_rows(&columns, [cells.as_slice()].into_iter(), &forms()).remove(0)
        };
        for (answer, cold) in [("Yes", true), (" YES ", true), ("No", false), ("", false)] {
            match read(answer) {
                Parsed::Candidate(Candidate::Item(item)) => {
                    assert_eq!(item.cold_chain, cold, "{answer}");
                }
                other => panic!("{answer}: {other:?}"),
            }
        }
        assert_eq!(
            read("Maybe"),
            Parsed::Review(vec![ReviewReason::ColdChainUnreadable])
        );
        assert!(!item(SYNTHOL).cold_chain, "a file without the column");
    }

    #[test]
    fn the_templates_forms_each_have_one_meaning() {
        let keys: std::collections::HashSet<String> =
            template_forms().map(|(w, _)| form_wording_key(w)).collect();
        assert_eq!(keys.len(), template_forms().count());
        assert!(keys.iter().all(|k| !k.is_empty()));
    }

    #[test]
    fn combinations_need_one_strength_for_each_ingredient() {
        let combo = item(with(&[(2, "Synthol + Testine"), (3, "500/125 mg")]));
        let Candidate::Medicine { ingredients, .. } = combo.product else {
            panic!("a medicine");
        };
        assert_eq!(ingredients.len(), 2);
        assert_eq!(
            reasons(with(&[(2, "Synthol + Testine")])),
            [ReviewReason::StrengthCountMismatch]
        );
    }

    #[test]
    fn packs_are_whole_counts_of_a_known_unit() {
        let pack = |sold: &str, n: &str, piece: &str| ItemPack::read(sold, n, piece);
        let name = |sold: &str, n: &str, piece: &str| {
            pack(sold, n, piece)
                .map(|p| p.presentation())
                .unwrap_or_default()
        };
        assert_eq!(name("Bottle", "1", "Bottle"), "Bottle");
        assert_eq!(name("Box", "1", "Tube"), "Box of 1 tube");
        assert_eq!(
            name("box", "10", "Suppositories"),
            "Box of 10 suppositories"
        );
        for (sold, n, piece) in [
            ("Other", "1", "Piece"),
            ("Box", "100", "Other"),
            ("Box", "100", ""),
            ("Box", "", "Tablet"),
            ("Box", "0", "Tablet"),
            ("Box", "10.5", "Tablet"),
            ("Box", "10x10", "Tablet"),
            ("Box", "99999999999", "Tablet"),
            ("Box", "10", "Box"),
        ] {
            assert_eq!(pack(sold, n, piece), None, "{sold} of {n} {piece}");
        }
        assert_eq!(reasons(with(&[(6, "")])), [ReviewReason::PackUnreadable]);
    }

    #[test]
    fn goods_that_are_not_medicines_are_told_apart_by_size() {
        let dressing = with(&[
            (1, "Syndress"),
            (2, ""),
            (3, "6 x 10 cm"),
            (4, "Not a medicine"),
            (5, "Piece"),
            (6, "1"),
            (7, "Piece"),
        ]);
        let read = item(dressing);
        assert_eq!(
            read.product,
            Candidate::Other {
                label: "Syndress 6 x 10 cm".into()
            }
        );
        assert_eq!(read.brand, None);

        let mut syringe = dressing;
        syringe[4] = "Syringe";
        syringe[2] = "Test syringe";
        let read = item(syringe);
        assert_eq!(
            read.product,
            Candidate::Device {
                label: "Test syringe".into(),
                size: "6 x 10 cm".into()
            }
        );
        assert_eq!(read.brand.as_deref(), Some("Syndress"));
        syringe[3] = "";
        assert_eq!(reasons(syringe), [ReviewReason::DeviceAttributesMissing]);
    }

    #[test]
    fn a_row_that_is_not_complete_says_everything_missing() {
        assert_eq!(
            reasons(["", "", "", "", "Tablet", "", "", "", "", ""]),
            [
                ReviewReason::CodeMissing,
                ReviewReason::NameMissing,
                ReviewReason::GenericMissing,
                ReviewReason::StrengthMissing,
                ReviewReason::PackUnreadable
            ]
        );
        assert_eq!(
            reasons(with(&[(4, "Lozenge")])),
            [ReviewReason::FormUnmapped]
        );
        assert_eq!(
            reasons(with(&[(4, "Powder")])),
            [ReviewReason::FormNeedsReview]
        );
        assert_eq!(
            reasons(with(&[(1, "Synbrand SR")])),
            [ReviewReason::ReleaseTypeInName]
        );
        assert!(matches!(
            item(with(&[(1, "Synbrand SR"), (4, "Tablet (slow release)")])).product,
            Candidate::Medicine {
                release_type: ReleaseType::Extended,
                ..
            }
        ));
        let long: &'static str = Box::leak("x".repeat(201).into_boxed_str());
        for column in [1, 8, 9] {
            assert_eq!(
                reasons(with(&[(column, long)])),
                [ReviewReason::NameTooLong],
                "column {column}"
            );
        }
    }

    #[test]
    fn example_rows_are_never_read_as_products() {
        for code in ["EXAMPLE", "Example 1", "example-2"] {
            assert_eq!(
                reasons(with(&[(0, code)])),
                [ReviewReason::ExampleRow],
                "{code}"
            );
        }
        assert_eq!(item(with(&[(0, "EXAMPLIN")])).code, "EXAMPLIN");
    }

    #[test]
    fn repeated_codes_and_repeated_items_all_go_to_review() {
        let same_code = with(&[(0, "syn-1"), (3, "250 mg")]);
        let other_pack = with(&[(0, "SYN-3"), (6, "10")]);
        let same_item = with(&[(0, "SYN-4"), (1, "SYNBRAND"), (6, "10")]);
        let results = parse(&[SYNTHOL, same_code, other_pack, same_item]);
        let review = |r: ReviewReason| Parsed::Review(vec![r]);
        assert_eq!(results[0], review(ReviewReason::CodeRepeated));
        assert_eq!(results[1], review(ReviewReason::CodeRepeated));
        assert_eq!(results[2], review(ReviewReason::PackRepeated));
        assert_eq!(results[3], review(ReviewReason::PackRepeated));

        let apart = parse(&[
            SYNTHOL,
            other_pack,
            with(&[(0, "SYN-5"), (8, "Other Labs")]),
        ]);
        assert!(
            apart.iter().all(|r| matches!(r, Parsed::Candidate(_))),
            "another pack or another maker is another item"
        );
    }

    #[test]
    fn items_round_trip_as_json() {
        let candidate = Candidate::Item(Box::new(item(SYNTHOL)));
        let json = serde_json::to_value(&candidate).expect("json");
        assert_eq!(json["kind"], "item");
        assert_eq!(json["product"]["kind"], "medicine");
        assert_eq!(json["pack"]["sale_unit"], "box");
        assert_eq!(
            serde_json::from_value::<Candidate>(json).expect("back"),
            candidate
        );
    }
}
