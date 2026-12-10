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

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use crate::ports::transfers::TransferStore;
use crate::pricing::{own_costs, own_of};

use medina_domain::catalogue::lifecycle::CatalogueStatus;
use medina_domain::catalogue::naming::StockCode;
use medina_domain::identity::Permission;
use medina_domain::organization::BranchKind;
use medina_domain::pricing::{self, CostBasis, MAX_IMPORT_LINES, PriceCheck, PriceLevel, Seller};
use medina_domain::settings::PricingSettings;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, SkuId};
use rust_xlsxwriter::{Format, Workbook};
use time::Date;

use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::costing::CostStore;
use crate::ports::pricing::{PriceStore, PricedSku, SaleUnit, SkuPrice};
use crate::ports::settings::SettingsStore;
use crate::ports::store::{Branch, OrganizationStore};
use crate::pricing::{PriceListQuery, PriceListRow, can_read_cost, price_list_rows};
use crate::settings::effective_pricing;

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
    S: PriceStore + SettingsStore + OrganizationStore + TransferStore,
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

// ------------------------------------------------------------------------ import

/// Largest file an import reads.
pub const MAX_IMPORT_BYTES: usize = 10 * 1024 * 1024;

/// The file's column chosen for each field the import reads; `None` matches it by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnChoice {
    pub product_code: Option<String>,
    pub branch_code: Option<String>,
    pub price_level: Option<String>,
    pub new_price: Option<String>,
    pub effective_date: Option<String>,
}

impl ColumnChoice {
    fn chosen(&self, field: &str) -> Option<&str> {
        match field {
            "product_code" => self.product_code.as_deref(),
            "branch_code" => self.branch_code.as_deref(),
            "price_level" => self.price_level.as_deref(),
            "new_price" => self.new_price.as_deref(),
            "effective_date" => self.effective_date.as_deref(),
            _ => None,
        }
    }
}

/// Other names a column is recognised by, lower case with spaces and underscores removed.
fn aliases(field: &str) -> &'static [&'static str] {
    match field {
        "product_code" => &[
            "productcode",
            "code",
            "stockcode",
            "sku",
            "skucode",
            "itemcode",
        ],
        "branch_code" => &["branchcode", "branch", "list", "pricelist"],
        "price_level" => &["pricelevel", "level", "priceunit"],
        "new_price" => &["newprice", "newpricekes", "price", "newsellingprice"],
        "effective_date" => &["effectivedate", "effectivefrom", "date", "from"],
        _ => &[],
    }
}

pub(crate) fn squash(header: &str) -> String {
    header
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// One column of the file and the field it was matched to (`None`: ignored).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMatch {
    pub file_column: String,
    pub field: Option<&'static str>,
    /// The first data row's value.
    pub sample: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowResult {
    /// Becomes a line of the request (it may still be under the minimum or flagged).
    Ok,
    /// `new_price` is blank or the price already in force: left out.
    NoChange,
    /// Cannot be imported until the file is fixed: left out.
    Error,
}

/// One data row as checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedRow {
    /// The row's number in the file, the header being row 1.
    pub row: usize,
    pub product_code: String,
    pub price_level: String,
    pub sku: Option<PricedSku>,
    pub level: Option<PriceLevel>,
    pub unit_code: Option<String>,
    /// As typed in the file.
    pub new_price_text: String,
    /// Rounded by the pricing setting: what the request would set.
    pub new_price: Option<Decimal>,
    /// In force on the effective date on the file's list.
    pub current: Option<SkuPrice>,
    /// The new price against the cost; `None` without cost access.
    pub check: Option<PriceCheck>,
    pub result: RowResult,
    /// Why a row is an error, or what to know about an Ok row.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportCounts {
    pub ok: usize,
    pub no_change: usize,
    pub errors: usize,
    /// Ok rows under the branch minimum, or without a cost to check (approval needs the
    /// override). `None` without cost access.
    pub below_minimum: Option<usize>,
    pub margin_flagged: Option<usize>,
}

/// A file as the import reads it: nothing is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportCheck {
    pub file_name: String,
    pub format: FileFormat,
    /// The sheet read, for a workbook.
    pub sheet: Option<String>,
    pub columns: Vec<ColumnMatch>,
    /// The list the file is for: `None` before a row names one.
    pub list: Option<ImportList>,
    pub effective_from: Date,
    pub settings: Option<PricingSettings>,
    pub rows: Vec<CheckedRow>,
    pub counts: ImportCounts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportList {
    Organization,
    Branch(Branch),
}

impl ImportList {
    pub fn branch(&self) -> Option<&Branch> {
        match self {
            Self::Organization => None,
            Self::Branch(b) => Some(b),
        }
    }
}

/// The file's format from its name.
pub fn format_of(file_name: &str) -> AppResult<FileFormat> {
    let lower = file_name.trim().to_lowercase();
    if lower.ends_with(".csv") {
        Ok(FileFormat::Csv)
    } else if [".xlsx", ".xls", ".xlsm", ".ods"]
        .iter()
        .any(|e| lower.ends_with(e))
    {
        Ok(FileFormat::Xlsx)
    } else {
        Err(AppError::field(
            "file_name",
            "must end in .xlsx, .xls or .csv",
        ))
    }
}

/// A row of the file: its number (the first row is 1) and its cells as text.
pub(crate) type FileRow = (usize, Vec<String>);

/// The cells of the file as text, first sheet (or the one named "Prices"), blank rows left
/// out. Numbers typed in Excel come back in their shortest decimal form, never rounded.
pub(crate) fn read_cells(
    format: FileFormat,
    bytes: &[u8],
) -> AppResult<(Option<String>, Vec<FileRow>)> {
    let unreadable =
        |e: &dyn std::fmt::Display| AppError::field("file", format!("could not be read: {e}"));
    let mut rows = Vec::new();
    let sheet = match format {
        FileFormat::Csv => {
            let text = std::str::from_utf8(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes))
                .map_err(|_| {
                    AppError::field("file", "must be UTF-8 CSV: in Excel, save as CSV UTF-8")
                })?;
            let mut reader = csv::ReaderBuilder::new()
                .has_headers(false)
                .flexible(true)
                .from_reader(text.as_bytes());
            for (i, record) in reader.records().enumerate() {
                let record = record.map_err(|e| unreadable(&e))?;
                rows.push((i + 1, record.iter().map(|c| c.trim().to_string()).collect()));
            }
            None
        }
        FileFormat::Xlsx => {
            use calamine::{Data, Reader};
            let mut book =
                calamine::open_workbook_auto_from_rs(std::io::Cursor::new(bytes.to_vec()))
                    .map_err(|e| unreadable(&e))?;
            let names = book.sheet_names();
            let name = names
                .iter()
                .find(|n| n.eq_ignore_ascii_case("prices"))
                .or_else(|| names.first())
                .cloned()
                .ok_or_else(|| AppError::field("file", "has no sheet"))?;
            let range = book.worksheet_range(&name).map_err(|e| unreadable(&e))?;
            let first = range.start().map_or(0, |(r, _)| r as usize);
            for (i, row) in range.rows().enumerate() {
                let cells = row
                    .iter()
                    .map(|c| match c {
                        Data::Empty => String::new(),
                        Data::String(s) => s.trim().to_string(),
                        Data::Int(n) => n.to_string(),
                        Data::Float(f) => f.to_string(),
                        Data::Bool(b) => b.to_string(),
                        Data::DateTime(d) => excel_day(d.as_f64()),
                        Data::DateTimeIso(s) => s.chars().take(10).collect(),
                        other => other.to_string(),
                    })
                    .collect();
                rows.push((first + i + 1, cells));
            }
            Some(name)
        }
    };
    rows.retain(|(_, cells): &(usize, Vec<String>)| cells.iter().any(|c| !c.is_empty()));
    Ok((sheet, rows))
}

/// An Excel date serial (days since 1899-12-30) as YYYY-MM-DD.
fn excel_day(serial: f64) -> String {
    let base = Date::from_calendar_date(1899, time::Month::December, 30).expect("a date");
    if !serial.is_finite() || !(0.0..3_000_000.0).contains(&serial) {
        return serial.to_string();
    }
    #[allow(clippy::cast_possible_truncation)]
    let days = serial.floor() as i64;
    base.checked_add(time::Duration::days(days))
        .map_or_else(|| serial.to_string(), |d| d.to_string())
}

/// `WHOLESALE_BOX` back into a level and a unit code.
fn parse_level(raw: &str) -> Option<(PriceLevel, String)> {
    let lower = raw.trim().to_lowercase();
    let (level, unit) = lower.split_once(['_', ' ', '-'])?;
    let level = PriceLevel::ALL.iter().find(|l| l.as_str() == level)?;
    let unit = unit.trim();
    (!unit.is_empty()).then(|| (*level, unit.to_string()))
}

/// Reads an import file and checks every row against the catalogue, the list, the price in
/// force on `effective_from` (default today) and the branch minimum. Nothing is stored:
/// the rows that come back Ok are what a request would set. Requires `pricing.manage` and
/// an approved pricing setting.
pub async fn check_import<S>(
    store: &S,
    principal: &Principal,
    file_name: &str,
    bytes: &[u8],
    effective_from: Option<&str>,
    choice: &ColumnChoice,
) -> AppResult<ImportCheck>
where
    S: PriceStore + CostStore + SettingsStore + OrganizationStore + TransferStore,
{
    principal.require(Permission::PricingManage)?;
    let org = principal.organization_id();
    let format = format_of(file_name)?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(AppError::field("file", "is over 10 MiB"));
    }
    let (_, settings) = effective_pricing(store, org).await?;
    let today = store.latest_local_date(org).await?;
    let effective_from = match effective_from.map(str::trim).filter(|s| !s.is_empty()) {
        None => today,
        Some(raw) => {
            let date = Date::parse(raw, &time::format_description::well_known::Iso8601::DATE)
                .map_err(|_| {
                    AppError::field("effective_from", "must be a date such as 2027-01-01")
                })?;
            pricing::effective_from("effective_from", date, today)
                .map_err(|e| AppError::field(e.field, e.message))?
        }
    };
    let (sheet, mut cells) = read_cells(format, bytes)?;
    if cells.is_empty() {
        return Err(AppError::field("file", "is empty"));
    }
    let (_, header) = cells.remove(0);
    if cells.len() > MAX_IMPORT_LINES {
        return Err(AppError::field(
            "file",
            format!(
                "has {} rows; an import reads up to {MAX_IMPORT_LINES}",
                cells.len()
            ),
        ));
    }

    // Match the columns: the choice where given, else by name.
    let mut at: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut errors: Vec<FieldError> = Vec::new();
    // Named in the error, so the person can choose one without opening the file again.
    let mut names: Vec<String> = header
        .iter()
        .filter(|h| !h.trim().is_empty())
        .take(30)
        .map(|h| format!("\"{}\"", h.trim()))
        .collect();
    if header.len() > 30 {
        names.push("…".into());
    }
    let names = names.join(", ");
    for field in IMPORT_COLUMNS {
        let found = match choice.chosen(field) {
            Some(name) => header.iter().position(|h| h.trim() == name.trim()),
            None => header
                .iter()
                .position(|h| squash(h) == squash(field))
                .or_else(|| {
                    header
                        .iter()
                        .position(|h| aliases(field).contains(&squash(h).as_str()))
                }),
        };
        match found {
            Some(i) if !at.values().any(|&j| j == i) => {
                at.insert(field, i);
            }
            _ if field == "effective_date" => {}
            _ => errors.push(FieldError {
                field: format!("columns.{field}"),
                message: if names.is_empty() {
                    "no column of the file matches: the first row has no column names".into()
                } else {
                    format!("no column of the file matches; choose one of {names}")
                },
            }),
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let columns = header
        .iter()
        .enumerate()
        .map(|(i, h)| ColumnMatch {
            file_column: h.clone(),
            field: at.iter().find(|(_, j)| **j == i).map(|(f, _)| *f),
            sample: cells
                .first()
                .and_then(|(_, r)| r.get(i))
                .cloned()
                .unwrap_or_default(),
        })
        .collect();
    let cell = |row: &[String], field: &str| -> String {
        at.get(field)
            .and_then(|&i| row.get(i))
            .cloned()
            .unwrap_or_default()
    };

    // Everything the rows name, read once.
    let codes: Vec<StockCode> = cells
        .iter()
        .filter_map(|(_, r)| StockCode::parse(&cell(r, "product_code")).ok())
        .collect();
    let skus = store.skus_by_stock_code(org, &codes).await?;
    let branches = store.list_branches(org).await?;
    let costs = crate::pricing::can_read_cost(principal);

    // The list: the first row that names one.
    let mut list: Option<ImportList> = None;
    let mut list_code: Option<String> = None;
    for (_, r) in &cells {
        let code = cell(r, "branch_code").to_uppercase();
        if code == ORGANIZATION_CODE {
            list = Some(ImportList::Organization);
        } else if let Some(b) = branches.iter().find(|b| {
            b.code.eq_ignore_ascii_case(&code) && b.kind == BranchKind::Branch && b.active
        }) {
            list = Some(ImportList::Branch(b.clone()));
        } else {
            continue;
        }
        list_code = Some(code);
        break;
    }
    let branch_id = list.as_ref().and_then(ImportList::branch).map(|b| b.id);
    let seller = if branch_id.is_some() {
        Seller::Branch
    } else {
        Seller::Organization
    };

    let mut units: BTreeMap<SkuId, Vec<SaleUnit>> = BTreeMap::new();
    let mut in_force: BTreeMap<SkuId, Vec<SkuPrice>> = BTreeMap::new();
    // Each SKU's company average and, on a branch's list, the branch's own (ADR 0014).
    let mut averages: BTreeMap<SkuId, (Option<Decimal>, Option<Decimal>)> = BTreeMap::new();
    let mut seen: Vec<(SkuId, PriceLevel, String)> = Vec::new();
    let mut rows = Vec::with_capacity(cells.len());
    for (number, r) in &cells {
        let product_code = cell(r, "product_code");
        let price_level = cell(r, "price_level");
        let typed = cell(r, "new_price");
        let mut row = CheckedRow {
            row: *number,
            product_code: product_code.clone(),
            price_level: price_level.clone(),
            sku: None,
            level: None,
            unit_code: None,
            new_price_text: typed.clone(),
            new_price: None,
            current: None,
            check: None,
            result: RowResult::Error,
            notes: Vec::new(),
        };
        let problem = |row: &mut CheckedRow, note: String| row.notes.push(note);

        // The list.
        let code = cell(r, "branch_code").to_uppercase();
        if Some(&code) != list_code.as_ref() {
            let note = if code.is_empty() {
                "branch_code is blank: ORG for the organization list, or a branch code".into()
            } else if branches
                .iter()
                .any(|b| b.code.eq_ignore_ascii_case(&code) && b.kind == BranchKind::MainWarehouse)
            {
                format!(
                    "{code} is the main warehouse, which sells from the organization list: use ORG"
                )
            } else if code == ORGANIZATION_CODE
                || branches.iter().any(|b| b.code.eq_ignore_ascii_case(&code))
            {
                format!(
                    "another list: this file is for {}; import each list in its own file",
                    list_code.as_deref().unwrap_or("?")
                )
            } else {
                format!("unknown branch code {code}")
            };
            problem(&mut row, note);
        }
        // The SKU.
        let sku = StockCode::parse(&product_code)
            .ok()
            .and_then(|c| skus.iter().find(|s| s.stock_code == c));
        match sku {
            None if product_code.is_empty() => problem(&mut row, "product_code is blank".into()),
            None => problem(&mut row, format!("unknown product code {product_code}")),
            Some(s) if s.status != CatalogueStatus::Approved => {
                problem(
                    &mut row,
                    format!(
                        "{} is {}: only an approved SKU is priced",
                        s.stock_code, s.status
                    ),
                );
            }
            Some(s) => row.sku = Some(s.clone()),
        }
        // The level and unit.
        match parse_level(&price_level) {
            None => problem(
                &mut row,
                format!("price_level {price_level:?} is not like WHOLESALE_BOX or RETAIL_STRIP"),
            ),
            Some((level, unit)) => {
                if let Some(s) = row.sku.clone() {
                    if let Entry::Vacant(e) = units.entry(s.id) {
                        e.insert(store.sale_units(org, s.id).await?);
                    }
                    let sold = &units[&s.id];
                    if sold.iter().any(|u| u.unit_code == unit) {
                        row.level = Some(level);
                        row.unit_code = Some(unit);
                    } else {
                        let names: Vec<&str> = sold.iter().map(|u| u.unit_code.as_str()).collect();
                        problem(
                            &mut row,
                            format!(
                                "{} is not sold per {unit}; it is sold per {}",
                                s.stock_code,
                                names.join(", ")
                            ),
                        );
                    }
                }
            }
        }
        // The price.
        if typed.is_empty() {
            row.result = if row.notes.is_empty() {
                RowResult::NoChange
            } else {
                RowResult::Error
            };
            if row.result == RowResult::NoChange {
                row.notes.push("new_price is blank: left as it is".into());
            }
            rows.push(row);
            continue;
        }
        if typed.contains(',') {
            problem(
                &mut row,
                format!(
                    "{typed} is not a number: use a dot for cents and no thousands separator (299.00)"
                ),
            );
        } else {
            match pricing::price("new_price", &typed, settings.rounding) {
                Ok((_, rounded)) => row.new_price = Some(rounded),
                Err(e) => problem(&mut row, format!("{typed}: {}", e.message)),
            }
        }
        // A row may set a date only if it is the request's.
        let date = cell(r, "effective_date");
        if !date.is_empty() && date != effective_from.to_string() {
            problem(
                &mut row,
                format!(
                    "effective_date {date} differs from the request's {effective_from}; one request takes effect on one date"
                ),
            );
        }
        if let (Some(s), Some(level), Some(unit)) =
            (row.sku.clone(), row.level, row.unit_code.clone())
        {
            if seen
                .iter()
                .any(|(k, l, u)| *k == s.id && *l == level && *u == unit)
            {
                problem(
                    &mut row,
                    "the same product, level and unit is in the file twice".into(),
                );
            } else {
                seen.push((s.id, level, unit.clone()));
            }
            if let Entry::Vacant(e) = in_force.entry(s.id) {
                let (now, _) = store.prices(org, s.id, effective_from, branch_id).await?;
                e.insert(now);
            }
            row.current = in_force[&s.id]
                .iter()
                .find(|p| p.level == level && p.unit_code == unit)
                .cloned();
            if costs {
                if let Entry::Vacant(e) = averages.entry(s.id) {
                    let avg = store
                        .sku_cost(org, s.id)
                        .await?
                        .and_then(|c| c.average_cost);
                    let at: Vec<_> = branch_id.into_iter().collect();
                    let own = own_costs(store, org, &[s.id], &at).await?;
                    e.insert((avg, own_of(&own, branch_id, s.id)));
                }
                let base = units[&s.id]
                    .iter()
                    .find(|u| u.unit_code == unit)
                    .map_or(1, |u| u.base_quantity);
                if let Some(price) = row.new_price {
                    let (average, own) = averages[&s.id];
                    let basis =
                        CostBasis::new(seller, pricing::unit_cost(average, base), Some(&settings))
                            .with_branch_cost(seller, pricing::unit_cost(own, base));
                    row.check = Some(pricing::check(price, basis, Some(&settings)));
                }
            }
        }
        row.result = if !row.notes.is_empty() {
            RowResult::Error
        } else if row.current.as_ref().map(|c| c.price) == row.new_price {
            row.notes.push("already the price: left as it is".into());
            RowResult::NoChange
        } else {
            if let Some(c) = &row.check {
                if c.needs_override() {
                    row.notes.push(match c.minimum_price {
                        Some(m) => format!("under the minimum {m}: approval needs the override"),
                        None => "no cost to check against: approval needs the override".into(),
                    });
                } else if c.margin_flagged == Some(true) {
                    row.notes.push("margin under the flag".into());
                }
            }
            RowResult::Ok
        };
        rows.push(row);
    }
    let ok: Vec<&CheckedRow> = rows.iter().filter(|r| r.result == RowResult::Ok).collect();
    let counts = ImportCounts {
        ok: ok.len(),
        no_change: rows
            .iter()
            .filter(|r| r.result == RowResult::NoChange)
            .count(),
        errors: rows.iter().filter(|r| r.result == RowResult::Error).count(),
        below_minimum: costs.then(|| {
            ok.iter()
                .filter(|r| r.check.as_ref().is_some_and(PriceCheck::needs_override))
                .count()
        }),
        margin_flagged: costs.then(|| {
            ok.iter()
                .filter(|r| {
                    r.check
                        .as_ref()
                        .is_some_and(|c| c.margin_flagged == Some(true))
                })
                .count()
        }),
    };
    Ok(ImportCheck {
        file_name: file_name.trim().to_string(),
        format,
        sheet,
        columns,
        list,
        effective_from,
        settings: costs.then_some(settings),
        rows,
        counts,
    })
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
