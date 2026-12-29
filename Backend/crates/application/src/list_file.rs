//! Reading a list file a client filled in (customers, suppliers, employees): the first sheet, its first
//! row naming the columns, each matched to a field by the field's name or an alias.

use std::collections::{BTreeMap, BTreeSet};

use crate::error::{AppError, AppResult};
use crate::ports::customer_import::{ImportColumn, ImportRowStatus};
use crate::price_import::{MAX_IMPORT_BYTES, format_of, read_cells, squash};

/// Most data rows a file may have.
pub const MAX_IMPORT_ROWS: usize = 5000;

/// A row's values by field, as typed; blank cells are left out.
pub type Values = BTreeMap<String, String>;

/// What a kind of list looks like.
pub(crate) struct ListShape {
    /// The fields read. Only `name` must have a column.
    pub fields: &'static [&'static str],
    /// Other names a column is recognised by, squashed (lower case, letters and digits only).
    pub aliases: fn(&str) -> &'static [&'static str],
    /// Whose name the `name` column is, for messages: "customer", "supplier".
    pub subject: &'static str,
}

/// A file as read: rows by their number in the file, the header being row 1.
#[derive(Debug)]
pub(crate) struct ListFile {
    pub sheet: Option<String>,
    pub columns: Vec<ImportColumn>,
    pub rows: Vec<(u32, Values)>,
}

pub(crate) fn read_list(shape: &ListShape, file_name: &str, bytes: &[u8]) -> AppResult<ListFile> {
    let format = format_of(file_name)?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(AppError::field("file", "is over 10 MiB"));
    }
    let (sheet, mut cells) = read_cells(format, bytes)?;
    if cells.is_empty() {
        return Err(AppError::field("file", "is empty"));
    }
    let (_, header) = cells.remove(0);
    if cells.len() > MAX_IMPORT_ROWS {
        return Err(AppError::field(
            "file",
            format!(
                "has {} rows; an import reads up to {MAX_IMPORT_ROWS}",
                cells.len()
            ),
        ));
    }
    let mut at: BTreeMap<&'static str, usize> = BTreeMap::new();
    for &field in shape.fields {
        let find = |matches: &dyn Fn(&str) -> bool| {
            header
                .iter()
                .enumerate()
                .filter(|(i, _)| !at.values().any(|j| j == i))
                .find(|(_, h)| matches(&squash(h)))
                .map(|(i, _)| i)
        };
        let found = find(&|h| h == squash(field))
            .or_else(|| find(&|h| (shape.aliases)(field).contains(&h)));
        if let Some(i) = found {
            at.insert(field, i);
        }
    }
    if !at.contains_key("name") {
        let subject = shape.subject;
        let names: Vec<String> = header
            .iter()
            .filter(|h| !h.trim().is_empty())
            .take(30)
            .map(|h| format!("\"{}\"", h.trim()))
            .collect();
        return Err(AppError::field(
            "columns.name",
            if names.is_empty() {
                format!(
                    "no column of the file is the {subject}'s name: the first row has no column names"
                )
            } else {
                format!(
                    "no column of the file is the {subject}'s name; name one \"name\" ({} found)",
                    names.join(", ")
                )
            },
        ));
    }
    let columns = header
        .iter()
        .enumerate()
        .map(|(i, h)| ImportColumn {
            file_column: h.clone(),
            field: at
                .iter()
                .find(|(_, j)| **j == i)
                .map(|(f, _)| (*f).to_string()),
            sample: cells
                .first()
                .and_then(|(_, r)| r.get(i))
                .cloned()
                .unwrap_or_default(),
        })
        .collect();
    let rows = cells
        .into_iter()
        .map(|(n, r)| {
            let values = at
                .iter()
                .map(|(f, &i)| ((*f).to_string(), r.get(i).cloned().unwrap_or_default()))
                .filter(|(_, v)| !v.trim().is_empty())
                .collect();
            (u32::try_from(n).unwrap_or(u32::MAX), values)
        })
        .collect();
    Ok(ListFile {
        sheet,
        columns,
        rows,
    })
}

/// What an example row left in the file is told.
pub(crate) const EXAMPLE_ROW: &str = "this is the example row: delete it from the file";

/// Whether a row is a template's example, which its code says: `EXAMPLE`, `Example 2`. The
/// name does not decide it, since a real business may be called Example.
pub(crate) fn is_example(code: &str) -> bool {
    let code = code.trim().to_lowercase();
    code.strip_prefix("example").is_some_and(|rest| {
        rest.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '_'))
    })
}

/// The rows named in `confirmed` that are not waiting to be confirmed, as a list to show.
pub(crate) fn unknown_confirmations(
    rows: impl Iterator<Item = (u32, ImportRowStatus)>,
    confirmed: &BTreeSet<u32>,
) -> Option<String> {
    let waiting: BTreeSet<u32> = rows
        .filter(|(_, s)| *s == ImportRowStatus::Duplicate)
        .map(|(n, _)| n)
        .collect();
    let unknown: Vec<String> = confirmed.difference(&waiting).map(u32::to_string).collect();
    (!unknown.is_empty()).then(|| unknown.join(", "))
}

/// Several phone numbers in one cell, as the templates say to write them.
pub(crate) fn phones(cell: &str) -> Vec<&str> {
    cell.split([';', '/', '|'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_code_makes_an_example_row() {
        for code in ["EXAMPLE", " example ", "Example 2", "example-3"] {
            assert!(is_example(code), "{code}");
        }
        for code in ["", "C001", "EXAMPLEX", "EXAMPLE PHARMACY"] {
            assert!(!is_example(code), "{code}");
        }
    }

    #[test]
    fn phones_are_split() {
        assert_eq!(
            phones("0700 1; 0700 2 /0700 3"),
            ["0700 1", "0700 2", "0700 3"]
        );
        assert!(phones(" ; ").is_empty());
    }
}
