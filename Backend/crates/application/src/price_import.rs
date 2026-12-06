//! Price list export and import (BD-45, plan `branch-pricing` phase 2, design B2).
//!
//! An export is what one list sells at today: the organization list (as the main warehouse
//! sells it) or one branch (its own prices, else the organization's), at one or both
//! levels, as Excel or CSV. The person edits `new_price` and imports the file back; an
//! import only ever creates a draft price change request, never a live price.
//!
//! Columns: `product_code`, `branch_code` (`ORG` or a branch code), `price_level`
//! (`WHOLESALE_BOX`: the level and the sale unit), `new_price` and `effective_date` are
//! read on import; every other column is information and is ignored, costs included.
//! Cost columns are written only for cost readers (BD-43).
//!
//! Amounts are written as exact text, never as floating-point numbers.

use medina_domain::identity::Permission;
use medina_domain::organization::BranchKind;
use medina_domain::pricing::PriceLevel;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::BranchId;
use rust_xlsxwriter::{Format, Workbook};

use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::pricing::PriceStore;
use crate::ports::settings::SettingsStore;
use crate::ports::store::OrganizationStore;
use crate::pricing::{PriceListQuery, PriceListRow, can_read_cost, price_list_rows};

/// `branch_code` of the organization list.
pub const ORGANIZATION_CODE: &str = "ORG";

/// The columns an import reads, in the order an export writes them.
pub const IMPORT_COLUMNS: [&str; 5] = [
    "product_code",
    "branch_code",
    "price_level",
    "new_price",
    "effective_date",
];
/// Information for the person editing the file; ignored on import.
const INFO_COLUMNS: [&str; 5] = [
    "product_name",
    "sale_unit",
    "current_price",
    "source",
    "organization_price",
];
/// Cost readers only; ignored on import.
const COST_COLUMNS: [&str; 5] = [
    "cost",
    "minimum_price",
    "markup_percent",
    "margin_percent",
    "below_minimum",
];

/// Which list an export is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportList {
    /// The organization list, as the main warehouse sells from it. Cost readers only: a
    /// quoter exports the branch they quote at.
    Organization,
    /// What one branch sells at: its own prices, else the organization's.
    Branch(BranchId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileFormat {
    Xlsx,
    Csv,
}

impl FileFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Xlsx => "xlsx",
            Self::Csv => "csv",
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Self::Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Self::Csv => "text/csv; charset=utf-8",
        }
    }
}

/// A file to download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFile {
    pub file_name: String,
    pub format: FileFormat,
    pub bytes: Vec<u8>,
}

/// `WHOLESALE_BOX`: a level and a sale unit, as the file names them.
pub fn level_code(level: PriceLevel, unit_code: &str) -> String {
    format!("{}_{}", level.as_str(), unit_code).to_uppercase()
}

/// One list's prices today, ready to edit and import back. Needs `pricing.manage`,
/// `pricing.approve` or `pricing.quote` at the branch; the organization list and the cost
/// columns need `pricing.manage` or `pricing.approve`.
pub async fn export<S>(
    store: &S,
    principal: &Principal,
    list: ExportList,
    levels: &[PriceLevel],
    format: FileFormat,
) -> AppResult<ExportFile>
where
    S: PriceStore + SettingsStore + OrganizationStore,
{
    let costs = can_read_cost(principal);
    let levels = if levels.is_empty() {
        PriceLevel::ALL
    } else {
        levels
    };
    let mut rows: Vec<(PriceLevel, PriceListRow)> = Vec::new();
    let mut day = None;
    let mut code = ORGANIZATION_CODE.to_string();
    for level in levels {
        let branch = match list {
            ExportList::Branch(b) => Some(b),
            ExportList::Organization => None,
        };
        let all = price_list_rows(
            store,
            principal,
            &PriceListQuery {
                branch,
                level: Some(*level),
                ..Default::default()
            },
        )
        .await?;
        day = Some(all.day);
        match list {
            ExportList::Organization => {
                if !costs {
                    return Err(AppError::Forbidden(
                        "exporting the organization list needs pricing.manage or pricing.approve"
                            .into(),
                    ));
                }
                rows.extend(
                    all.rows
                        .into_iter()
                        .filter(|r| r.branch.kind == BranchKind::MainWarehouse)
                        .map(|r| (*level, r)),
                );
            }
            ExportList::Branch(b) => {
                let site = all.sites.iter().find(|s| s.id == b);
                match site {
                    Some(s) if s.kind == BranchKind::Branch => code = s.code.clone(),
                    Some(_) => {
                        return Err(AppError::field(
                            "branch_id",
                            "the main warehouse sells from the organization list: export that instead",
                        ));
                    }
                    None => return Err(AppError::NotFound("branch")),
                }
                rows.extend(all.rows.into_iter().map(|r| (*level, r)));
            }
        }
    }
    rows.sort_by(|(la, a), (lb, b)| {
        (
            a.listed.stock_code.to_string(),
            *la,
            std::cmp::Reverse(a.listed.base_quantity),
        )
            .cmp(&(
                b.listed.stock_code.to_string(),
                *lb,
                std::cmp::Reverse(b.listed.base_quantity),
            ))
    });
    let table = table(&rows, &code, costs);
    let bytes = match format {
        FileFormat::Csv => write_csv(&table)?,
        FileFormat::Xlsx => write_xlsx(&table)?,
    };
    let day = day.map(|d| d.to_string()).unwrap_or_default();
    Ok(ExportFile {
        file_name: format!(
            "prices-{}-{day}.{}",
            code.to_lowercase(),
            format.extension()
        ),
        format,
        bytes,
    })
}

/// The import columns and one example row, nothing else. Anyone who reads prices may have it.
pub fn template(principal: &Principal, format: FileFormat) -> AppResult<ExportFile> {
    if !(can_read_cost(principal) || principal.access.has(Permission::PriceQuote)) {
        return Err(AppError::Forbidden(
            "pricing.manage, pricing.approve or pricing.quote is required".into(),
        ));
    }
    let table = vec![
        IMPORT_COLUMNS.iter().map(|c| c.to_string()).collect(),
        vec![
            "SKU-000101".into(),
            ORGANIZATION_CODE.into(),
            "WHOLESALE_BOX".into(),
            "320.00".into(),
            String::new(),
        ],
    ];
    let bytes = match format {
        FileFormat::Csv => write_csv(&table)?,
        FileFormat::Xlsx => write_xlsx(&table)?,
    };
    Ok(ExportFile {
        file_name: format!("price-import-template.{}", format.extension()),
        format,
        bytes,
    })
}

fn text(d: Option<Decimal>, places: u32) -> String {
    d.map(|d| d.round_dp(places).to_string())
        .unwrap_or_default()
}

/// The header and one row per price, as text.
fn table(rows: &[(PriceLevel, PriceListRow)], code: &str, costs: bool) -> Vec<Vec<String>> {
    let mut header: Vec<String> = IMPORT_COLUMNS
        .iter()
        .chain(INFO_COLUMNS.iter())
        .map(|c| c.to_string())
        .collect();
    if costs {
        header.extend(COST_COLUMNS.iter().map(|c| c.to_string()));
    }
    let mut out = vec![header];
    for (level, r) in rows {
        let l = &r.listed;
        let level = level_code(*level, &l.unit_code);
        let mut row = vec![
            l.stock_code.to_string(),
            code.to_string(),
            level,
            String::new(),
            String::new(),
            l.product_label.clone(),
            l.unit_code.clone(),
            text(Some(l.price), 2),
            if l.branch_id.is_some() {
                "branch".into()
            } else {
                "organization".into()
            },
            text(r.organization_price, 2),
        ];
        if costs {
            let c = r.check.as_ref();
            let cost = c.and_then(|c| {
                if r.branch.kind == BranchKind::Branch {
                    c.branch_cost
                } else {
                    c.unit_cost
                }
            });
            row.extend([
                text(cost, 2),
                text(c.and_then(|c| c.minimum_price), 2),
                text(c.and_then(|c| c.markup_percent), 2),
                text(c.and_then(|c| c.margin_percent), 2),
                match c.and_then(|c| c.below_minimum) {
                    Some(true) => "yes".into(),
                    Some(false) => "no".into(),
                    None => "not checked".into(),
                },
            ]);
        }
        out.push(row);
    }
    out
}

fn write_csv(table: &[Vec<String>]) -> AppResult<Vec<u8>> {
    let mut w = csv::Writer::from_writer(Vec::new());
    for row in table {
        w.write_record(row).map_err(AppError::internal)?;
    }
    w.into_inner().map_err(AppError::internal)
}

fn write_xlsx(table: &[Vec<String>]) -> AppResult<Vec<u8>> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name("Prices").map_err(AppError::internal)?;
    let bold = Format::new().set_bold();
    let read_only = Format::new().set_font_color("#6B7280");
    let editable = IMPORT_COLUMNS.len();
    for (r, row) in table.iter().enumerate() {
        for (c, value) in row.iter().enumerate() {
            let (r, c) = (
                u32::try_from(r).map_err(AppError::internal)?,
                u16::try_from(c).map_err(AppError::internal)?,
            );
            if r == 0 {
                sheet.write_string_with_format(r, c, value, &bold)
            } else if usize::from(c) < editable {
                sheet.write_string(r, c, value)
            } else {
                sheet.write_string_with_format(r, c, value, &read_only)
            }
            .map_err(AppError::internal)?;
        }
    }
    sheet.set_freeze_panes(1, 0).map_err(AppError::internal)?;
    sheet.autofit();
    book.save_to_buffer().map_err(AppError::internal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_back_xlsx(bytes: Vec<u8>) -> Vec<Vec<String>> {
        use calamine::{Reader, Xlsx};
        let mut book: Xlsx<_> = Xlsx::new(std::io::Cursor::new(bytes)).expect("xlsx");
        let range = book.worksheet_range("Prices").expect("sheet");
        range
            .rows()
            .map(|r| r.iter().map(|c| c.to_string()).collect())
            .collect()
    }

    fn sample() -> Vec<Vec<String>> {
        vec![
            vec!["product_code".into(), "new_price".into()],
            vec!["SKU-000101".into(), "320.00".into()],
        ]
    }

    #[test]
    fn an_xlsx_export_reads_back_as_written() {
        let bytes = write_xlsx(&sample()).expect("write");
        assert_eq!(read_back_xlsx(bytes), sample());
    }

    #[test]
    fn a_csv_export_reads_back_as_written() {
        let bytes = write_csv(&sample()).expect("write");
        let mut r = csv::ReaderBuilder::new()
            .has_headers(false)
            .from_reader(bytes.as_slice());
        let rows: Vec<Vec<String>> = r
            .records()
            .map(|x| x.expect("row").iter().map(String::from).collect())
            .collect();
        assert_eq!(rows, sample());
    }

    #[test]
    fn a_level_code_names_the_level_and_the_unit() {
        assert_eq!(level_code(PriceLevel::Wholesale, "box"), "WHOLESALE_BOX");
        assert_eq!(level_code(PriceLevel::Retail, "strip"), "RETAIL_STRIP");
    }
}
