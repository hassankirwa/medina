//! Reading the legacy manufacturer list (2d.R4a): code and name per row. Pure functions.
//!
//! A code or name that appears on more than one row is not settled by picking one: every
//! such row goes to review. The country column is not read: the legacy list writes country
//! names in free text, and the catalogue takes ISO codes only, which a person enters.

use std::collections::HashMap;

use super::list_import::{Candidate, Parsed, ReviewReason};
use super::naming::{MAX_NAME_CHARS, catalogue_text, normalize_name};

/// Longest legacy code, in characters.
pub const MAX_CODE_CHARS: usize = 64;

/// Where the needed columns are, found by header name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ManufacturerColumns {
    pub code: usize,
    pub name: usize,
}

impl ManufacturerColumns {
    /// Finds each column by name; `Err` lists the columns not found.
    pub fn find(header: &[String]) -> Result<Self, Vec<&'static str>> {
        let names: Vec<String> = header.iter().map(|h| normalize_name(h)).collect();
        let find = |accepted: &[&str]| names.iter().position(|n| accepted.contains(&n.as_str()));
        let code = find(&["manufacturer code", "code"]);
        let name = find(&["description", "manufacturer name", "manufacturer", "name"]);
        match (code, name) {
            (Some(code), Some(name)) => Ok(Self { code, name }),
            _ => Err([("code", code), ("name", name)]
                .into_iter()
                .filter(|(_, found)| found.is_none())
                .map(|(column, _)| column)
                .collect()),
        }
    }
}

fn read_row(columns: &ManufacturerColumns, cells: &[String]) -> Parsed {
    let cell = |i: usize| cells.get(i).map_or("", String::as_str);
    if cells.iter().all(|c| c.trim().is_empty()) {
        return Parsed::Review(vec![ReviewReason::BlankRow]);
    }
    let mut reasons = Vec::new();
    let code = catalogue_text("code", cell(columns.code), MAX_CODE_CHARS).ok();
    if code.is_none() {
        reasons.push(ReviewReason::CodeMissing);
    }
    let raw_name = cell(columns.name);
    let name = catalogue_text("name", raw_name, MAX_NAME_CHARS).ok();
    if name.is_none() {
        reasons.push(if raw_name.trim().is_empty() {
            ReviewReason::NameMissing
        } else {
            ReviewReason::NameTooLong
        });
    }
    match (code, name) {
        (Some(code), Some(name)) if reasons.is_empty() => {
            Parsed::Candidate(Candidate::Manufacturer { code, name })
        }
        _ => Parsed::Review(reasons),
    }
}

/// Reads every row. Rows sharing a code (ignoring case) or a name (as `normalize_name`
/// compares them) all go to review, since the list does not say which one is right.
pub fn parse_manufacturer_rows(columns: &ManufacturerColumns, rows: &[Vec<String>]) -> Vec<Parsed> {
    let mut parsed: Vec<Parsed> = rows.iter().map(|cells| read_row(columns, cells)).collect();
    let mut codes: HashMap<String, usize> = HashMap::new();
    let mut names: HashMap<String, usize> = HashMap::new();
    for result in &parsed {
        if let Parsed::Candidate(Candidate::Manufacturer { code, name }) = result {
            *codes.entry(code.to_lowercase()).or_default() += 1;
            *names.entry(normalize_name(name)).or_default() += 1;
        }
    }
    for result in &mut parsed {
        let Parsed::Candidate(Candidate::Manufacturer { code, name }) = result else {
            continue;
        };
        let mut reasons = Vec::new();
        if codes[&code.to_lowercase()] > 1 {
            reasons.push(ReviewReason::CodeRepeated);
        }
        if names[&normalize_name(name)] > 1 {
            reasons.push(ReviewReason::NameRepeated);
        }
        if !reasons.is_empty() {
            *result = Parsed::Review(reasons);
        }
    }
    parsed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Vec<String> {
        ["MANUFACTURER_CODE", "DESCRIPTION", "COUNTRY", "initial"]
            .map(String::from)
            .to_vec()
    }

    /// Synthetic rows only: never the client's list.
    fn parse(rows: &[[&str; 4]]) -> Vec<Parsed> {
        let columns = ManufacturerColumns::find(&header()).expect("columns");
        let rows: Vec<Vec<String>> = rows.iter().map(|r| r.map(String::from).to_vec()).collect();
        parse_manufacturer_rows(&columns, &rows)
    }

    fn maker(code: &str, name: &str) -> Parsed {
        Parsed::Candidate(Candidate::Manufacturer {
            code: code.into(),
            name: name.into(),
        })
    }

    #[test]
    fn columns_are_found_by_name() {
        let found = ManufacturerColumns::find(&header()).expect("columns");
        assert_eq!((found.code, found.name), (0, 1));
        let other = ["Name", "Code"].map(String::from).to_vec();
        let found = ManufacturerColumns::find(&other).expect("columns");
        assert_eq!((found.code, found.name), (1, 0));
        assert_eq!(
            ManufacturerColumns::find(&["Country".into()]),
            Err(vec!["code", "name"])
        );
    }

    #[test]
    fn rows_become_manufacturers_with_their_code() {
        assert_eq!(
            parse(&[
                [" M001 ", " Synthetic Labs Ltd ", "SOMEWHERE", "-"],
                ["M002", "Test Pharma", "", ""],
            ]),
            [
                maker("M001", "Synthetic Labs Ltd"),
                maker("M002", "Test Pharma")
            ],
            "trimmed; the country cell is not read"
        );
    }

    #[test]
    fn missing_or_repeated_codes_and_names_go_to_review() {
        let long = "a".repeat(MAX_NAME_CHARS + 1);
        assert_eq!(
            parse(&[
                ["", "No Code Ltd", "", ""],
                ["M010", "", "", ""],
                ["M011", &long, "", ""],
                ["", "", "", ""],
                ["M020", "Twin Labs", "", ""],
                ["m020", "Other Labs", "", ""],
                ["M030", "Same Name Ltd", "", ""],
                ["M031", "SAME NAME LTD.", "", ""],
                ["M040", "Single Ltd", "", ""],
            ]),
            [
                Parsed::Review(vec![ReviewReason::CodeMissing]),
                Parsed::Review(vec![ReviewReason::NameMissing]),
                Parsed::Review(vec![ReviewReason::NameTooLong]),
                Parsed::Review(vec![ReviewReason::BlankRow]),
                Parsed::Review(vec![ReviewReason::CodeRepeated]),
                Parsed::Review(vec![ReviewReason::CodeRepeated]),
                Parsed::Review(vec![ReviewReason::NameRepeated]),
                Parsed::Review(vec![ReviewReason::NameRepeated]),
                maker("M040", "Single Ltd"),
            ]
        );
    }

    #[test]
    fn a_row_repeating_both_gets_both_reasons() {
        assert_eq!(
            parse(&[["M1", "Twin", "", ""], ["M1", "twin", "", ""]]),
            [
                Parsed::Review(vec![ReviewReason::CodeRepeated, ReviewReason::NameRepeated]),
                Parsed::Review(vec![ReviewReason::CodeRepeated, ReviewReason::NameRepeated]),
            ]
        );
    }
}
