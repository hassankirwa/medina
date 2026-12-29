//! Catalogue: medicine and product identity (ADR 0009, increment 2a).
//!
//! Hierarchy: ingredient → formulation → product → SKU. Every record follows one review
//! lifecycle, and approved identity is never rewritten. Pure rules only; no I/O.

pub mod atc;
pub mod classification;
pub mod identity;
pub mod item_import;
pub mod lifecycle;
pub mod list_import;
pub mod manufacturer_import;
pub mod naming;
pub mod packaging;
pub mod profile;
pub mod strength;

use crate::shared::amount::AmountError;

use lifecycle::{CatalogueStatus, ReviewAction};

/// Why catalogue input or a catalogue state change was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CatalogueError {
    #[error("{field} must be 1-{max} characters with no control characters")]
    InvalidText { field: &'static str, max: usize },
    #[error("unknown {field} '{value}'")]
    UnknownValue { field: &'static str, value: String },
    #[error(transparent)]
    Amount(#[from] AmountError),
    #[error("{field}: {message}")]
    Invalid {
        field: &'static str,
        message: &'static str,
    },
    #[error("cannot {action} a record that is {status}")]
    InvalidTransition {
        status: CatalogueStatus,
        action: ReviewAction,
    },
    #[error("a record cannot be approved by someone who drafted, edited or submitted it")]
    SelfApproval,
    /// Caller bug: approval was asked for without the record's makers. Refused rather than
    /// letting four-eyes review silently pass.
    #[error("approval requires the record's drafter and submitter")]
    MakersUnknown,
    #[error("{field} cannot be changed while the record is {status}")]
    Locked {
        field: &'static str,
        status: CatalogueStatus,
    },
}

impl CatalogueError {
    /// Input field the error refers to, when there is one (for field-level API errors).
    pub fn field(&self) -> Option<&'static str> {
        match self {
            CatalogueError::InvalidText { field, .. }
            | CatalogueError::UnknownValue { field, .. }
            | CatalogueError::Invalid { field, .. }
            | CatalogueError::Locked { field, .. } => Some(field),
            CatalogueError::Amount(error) => Some(error.field()),
            CatalogueError::InvalidTransition { .. }
            | CatalogueError::SelfApproval
            | CatalogueError::MakersUnknown => None,
        }
    }
}

/// Closed set of values stored as snake_case text, as `text_enum!` does for organization.
macro_rules! catalogue_enum {
    ($(#[$meta:meta])* $name:ident, $field:literal { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, ::serde::Serialize, ::serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($variant),+ }

        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$variant),+];

            pub const fn as_str(self) -> &'static str {
                match self { $($name::$variant => $text),+ }
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = $crate::catalogue::CatalogueError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($text => Ok($name::$variant),)+
                    other => Err($crate::catalogue::CatalogueError::UnknownValue {
                        field: $field,
                        value: other.chars().take(50).collect(),
                    }),
                }
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}
pub(crate) use catalogue_enum;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::amount::PositiveAmount;

    #[test]
    fn errors_report_their_field() {
        let amount = PositiveAmount::parse("amount", "0").unwrap_err();
        assert_eq!(CatalogueError::from(amount).field(), Some("amount"));
        assert_eq!(CatalogueError::SelfApproval.field(), None);
    }
}
