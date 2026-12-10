//! Organization structure: branches and stock locations.

pub mod documents;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Validation failure for organization structure input.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StructureError {
    #[error(
        "{field} must be 1-{max} characters of A-Z, 0-9{extra}, starting with a letter or digit"
    )]
    InvalidCode {
        field: &'static str,
        max: usize,
        extra: &'static str,
    },
    #[error("{field} must be 1-200 characters")]
    InvalidName { field: &'static str },
    #[error("unknown {field} '{value}'")]
    UnknownValue { field: &'static str, value: String },
}

fn valid_code(raw: &str, max: usize, allow_dot: bool) -> bool {
    let mut chars = raw.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    raw.len() <= max
        && (first.is_ascii_uppercase() || first.is_ascii_digit())
        && chars.all(|c| {
            c.is_ascii_uppercase()
                || c.is_ascii_digit()
                || c == '-'
                || c == '_'
                || (allow_dot && c == '.')
        })
}

/// Organization or branch code: `A-Z0-9_-`, up to 20 characters. Input is upper-cased.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Code(String);

impl Code {
    pub fn parse(field: &'static str, raw: &str) -> Result<Self, StructureError> {
        let value = raw.trim().to_ascii_uppercase();
        if valid_code(&value, 20, false) {
            Ok(Self(value))
        } else {
            Err(StructureError::InvalidCode {
                field,
                max: 20,
                extra: ", '-', '_'",
            })
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Location code: `A-Z0-9_.-`, up to 40 characters, unique within the organization.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct LocationCode(String);

impl LocationCode {
    pub fn parse(raw: &str) -> Result<Self, StructureError> {
        let value = raw.trim().to_ascii_uppercase();
        if valid_code(&value, 40, true) {
            Ok(Self(value))
        } else {
            Err(StructureError::InvalidCode {
                field: "code",
                max: 40,
                extra: ", '-', '_', '.'",
            })
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Human-readable name, trimmed, 1–200 characters.
pub fn display_name(field: &'static str, raw: &str) -> Result<String, StructureError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 200 {
        Err(StructureError::InvalidName { field })
    } else {
        Ok(trimmed.to_owned())
    }
}

macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident, $field:literal { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
        }

        impl FromStr for $name {
            type Err = StructureError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($text => Ok($name::$variant),)+
                    other => Err(StructureError::UnknownValue { field: $field, value: other.to_owned() }),
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

text_enum!(
    /// The organization has one main warehouse (central procurement) and many branches.
    BranchKind, "kind" {
        MainWarehouse => "main_warehouse",
        Branch => "branch",
    }
);

text_enum!(
    /// Stock-holding location type. Transit (on the way) and dispatch (picked, staged for the
    /// truck) are location types, not stock buckets; stock there is never sold or reserved.
    LocationType, "location_type" {
        Warehouse => "warehouse",
        Store => "store",
        Bin => "bin",
        Transit => "transit",
        Dispatch => "dispatch",
    }
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_normalized_to_upper_case() {
        assert_eq!(Code::parse("code", " br-01 ").unwrap().as_str(), "BR-01");
    }

    #[test]
    fn invalid_codes_are_rejected() {
        for bad in ["", "-X", "A B", "ÄB", "ABCDEFGHIJKLMNOPQRSTU", "A.B"] {
            assert!(Code::parse("code", bad).is_err(), "{bad:?} accepted");
        }
    }

    #[test]
    fn location_codes_allow_dots() {
        assert_eq!(
            LocationCode::parse("main.a-01").unwrap().as_str(),
            "MAIN.A-01"
        );
        assert!(LocationCode::parse(".A").is_err());
    }

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(display_name("name", "  Main  ").unwrap(), "Main");
        assert!(display_name("name", "   ").is_err());
        assert!(display_name("name", &"x".repeat(201)).is_err());
    }

    #[test]
    fn enums_round_trip() {
        assert_eq!(
            "main_warehouse".parse::<BranchKind>(),
            Ok(BranchKind::MainWarehouse)
        );
        assert_eq!(LocationType::Transit.as_str(), "transit");
        assert!("depot".parse::<LocationType>().is_err());
    }
}
