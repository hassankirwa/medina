//! WHO ATC codes (Anatomical Therapeutic Chemical classification), increment 2c.
//!
//! A code names a group at one of five levels: `J` (anatomical group), `J01` (therapeutic
//! subgroup), `J01C`, `J01CA` and `J01CA04` (chemical substance). The catalogue keeps one
//! code per medicine product, as the source gave it; it is a search aid, never part of a
//! product's identity.

use serde::{Deserialize, Serialize};

use super::CatalogueError;

/// An ATC code at level 2 to 5 (`J01`, `J01C`, `J01CA`, `J01CA04`), upper case. A level-1
/// code (one letter) is too broad to help a search and is not kept.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AtcCode(String);

/// The shapes of levels 2 to 5: letter, two digits, letter, letter, two digits.
fn is_code(code: &str) -> bool {
    let b = code.as_bytes();
    let letter = |i: usize| b[i].is_ascii_uppercase();
    let digit = |i: usize| b[i].is_ascii_digit();
    match b.len() {
        3 => letter(0) && digit(1) && digit(2),
        4 => letter(0) && digit(1) && digit(2) && letter(3),
        5 => letter(0) && digit(1) && digit(2) && letter(3) && letter(4),
        7 => letter(0) && digit(1) && digit(2) && letter(3) && letter(4) && digit(5) && digit(6),
        _ => false,
    }
}

impl AtcCode {
    /// One code, in any case, with surrounding spaces ignored.
    pub fn parse(raw: &str) -> Result<Self, CatalogueError> {
        let code = raw.trim().to_ascii_uppercase();
        if is_code(&code) {
            Ok(Self(code))
        } else {
            Err(CatalogueError::Invalid {
                field: "atc_code",
                message: "must be one WHO ATC code at level 2 to 5, e.g. J01 or J01CA04",
            })
        }
    }

    /// The code a source cell holds, if it holds exactly one: blank cells, several codes
    /// and codes with other words give `None`, so nothing is guessed from them.
    pub fn from_cell(cell: &str) -> Option<Self> {
        Self::parse(cell).ok()
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for AtcCode {
    type Error = CatalogueError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<AtcCode> for String {
    fn from(code: AtcCode) -> Self {
        code.0
    }
}

impl std::fmt::Display for AtcCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_at_levels_two_to_five_are_kept_upper_case() {
        for (raw, kept) in [
            ("J01", "J01"),
            ("j01c", "J01C"),
            (" J01CA ", "J01CA"),
            ("j01ca04", "J01CA04"),
        ] {
            assert_eq!(AtcCode::parse(raw).map(String::from), Ok(kept.to_owned()));
        }
    }

    #[test]
    fn anything_but_one_code_is_refused() {
        for raw in [
            "",
            "J",
            "J0",
            "J01C4",
            "J01CA0",
            "J01CA044",
            "01CA04",
            "J01CA04, J01CR02",
            "J01CA04 / J01CR02",
            "J01CA04 (amoxicillin)",
            "N/A",
            "JO1CA04",
            "J01ÇA04",
        ] {
            assert!(AtcCode::parse(raw).is_err(), "{raw}");
            assert_eq!(AtcCode::from_cell(raw), None, "{raw}");
        }
        assert_eq!(AtcCode::parse("x").unwrap_err().field(), Some("atc_code"));
    }

    #[test]
    fn serde_uses_the_code_and_checks_it() {
        let code = AtcCode::parse("J01CA04").unwrap();
        assert_eq!(serde_json::to_string(&code).unwrap(), "\"J01CA04\"");
        assert_eq!(
            serde_json::from_str::<AtcCode>("\"j01\"").unwrap().as_str(),
            "J01"
        );
        assert!(serde_json::from_str::<AtcCode>("\"J1\"").is_err());
    }
}
