//! Import staging (increment 2d.R2, ADR 0011, PRD §14).
//!
//! A file is read once into a run of raw rows, kept exactly as read, so every later step
//! (parsing in 2d.R3, drafts in 2d.R4) can point back at the row it came from. Staging the
//! same file again returns the first run: its SHA-256 identifies it.
//!
//! Parsing (2d.R3) reads each row into a catalogue candidate or review reasons, using only
//! dosage-form mappings a second person approved (ADR 0011 decision 4).
//!
//! Permissions: `imports.stage` to stage and parse files, propose mappings and read;
//! `imports.approve` to approve or retire a mapping (never one you proposed).
//!
//! Drafting and batch review are long (about 20 s for 5,000 rows, 2d.R6), so a request
//! only asks for them: the step is kept and queued as a job, and the worker runs it as the
//! maker who asked (2d.R7, ADR 0003).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use medina_domain::catalogue::classification::{DosageForm, ReleaseType, Route};
use medina_domain::catalogue::identity::{FormulationIdentity, Maker, product_key, sku_key};
use medina_domain::catalogue::item_import::{
    ItemColumns, ItemPack, parse_item_rows, template_forms,
};
use medina_domain::catalogue::list_import::{
    Candidate, ListColumns, MappedForm, Parsed, ReviewReason, form_wording_key, parse_row,
};
use medina_domain::catalogue::manufacturer_import::{ManufacturerColumns, parse_manufacturer_rows};
use medina_domain::catalogue::naming::catalogue_text;
use medina_domain::identity::Permission;
use medina_domain::shared::ids::{
    BrandId, FormMappingId, FormulationId, ImportRunId, ImportStepId, IngredientId, ManufacturerId,
    ProductId, SkuId, UserId,
};
use sha2::{Digest, Sha256};

use crate::catalogue::{
    BrandInput, CatalogueInput, DeviceAttributesInput, IngredientInput, ProductInput, SkuInput,
    SkuUomInput,
};
use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::jobs::{HandlerFuture, JobFailure, JobHandler};
use crate::ports::catalogue::{CatalogueDraft, NewFormulation, NewProduct, NewSku, NewSkuUom};
use crate::ports::imports::{
    BatchAction, FormMapping, FormMappingAction, FormMappingStatus, ImportKind, ImportRow,
    ImportRows, ImportRun, ImportRunStatus, ImportStep, ImportStepKind, ImportStepStatus,
    ImportStore, NewFormMapping, NewImportRun, ParseSummary, RowPage, RowResult, Staged, StepError,
    UnmappedForm,
};
use crate::ports::jobs::ClaimedJob;
use crate::price_import::{MAX_IMPORT_BYTES, format_of, read_cells};

/// Largest file accepted. The client's list is a few hundred kilobytes.
pub const MAX_FILE_BYTES: usize = 20 * 1024 * 1024;
/// Most records after the header.
pub const MAX_ROWS: usize = 50_000;
/// Most cells in one record.
pub const MAX_COLUMNS: usize = 200;
/// Longest file name, in characters (`import_runs.file_name`).
pub const MAX_FILE_NAME_CHARS: usize = 255;

fn file_error(code: &'static str, message: String) -> AppError {
    AppError::InvalidValue {
        code,
        field: "file".into(),
        message,
    }
}

fn check_file_name(file_name: &str) -> AppResult<()> {
    let chars = file_name.chars().count();
    if chars == 0 || chars > MAX_FILE_NAME_CHARS {
        return Err(AppError::field(
            "file_name",
            format!("must be 1 to {MAX_FILE_NAME_CHARS} characters"),
        ));
    }
    if file_name.trim() != file_name {
        return Err(AppError::field(
            "file_name",
            "must not start or end with spaces",
        ));
    }
    if file_name.contains(['/', '\\']) || file_name.chars().any(char::is_control) {
        return Err(AppError::field(
            "file_name",
            "must be a file name only, without folders or control characters",
        ));
    }
    Ok(())
}

/// 1-based line of a byte offset.
fn line_of(bytes: &[u8], offset: usize) -> usize {
    bytes[..offset].iter().filter(|&&b| b == b'\n').count() + 1
}

/// Line numbers of record starts, counted forward once through the file.
struct Lines<'a> {
    bytes: &'a [u8],
    offset: usize,
    line: usize,
}

impl<'a> Lines<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            offset: 0,
            line: 1,
        }
    }

    /// Line of the record the reader reports at `offset`. The reported offset can sit on the
    /// line break that ended the previous record (CRLF files) or before skipped blank lines,
    /// so line breaks there are stepped over first.
    fn at(&mut self, offset: u64) -> AppResult<i32> {
        let mut start = usize::try_from(offset).map_err(AppError::internal)?;
        while matches!(self.bytes.get(start), Some(b'\r' | b'\n')) {
            start += 1;
        }
        let start = start.max(self.offset).min(self.bytes.len());
        self.line += self.bytes[self.offset..start]
            .iter()
            .filter(|&&b| b == b'\n')
            .count();
        self.offset = start;
        i32::try_from(self.line).map_err(AppError::internal)
    }
}

/// Reads a CSV file into a run to stage: UTF-8 (a leading byte-order mark is dropped),
/// comma-separated, quoted cells may hold commas and line breaks, rows may differ in width.
/// The first record names the columns; blank lines are skipped. Cells are kept as read,
/// spaces included. The hash is of the bytes as given, so the same file always matches.
pub fn read_csv(kind: ImportKind, file_name: &str, bytes: &[u8]) -> AppResult<NewImportRun> {
    check_file_name(file_name)?;
    if bytes.is_empty() {
        return Err(AppError::field("file", "the file is empty"));
    }
    if bytes.len() > MAX_FILE_BYTES {
        return Err(file_error(
            "FILE_TOO_LARGE",
            format!(
                "the file is {} bytes; the most accepted is {MAX_FILE_BYTES}",
                bytes.len()
            ),
        ));
    }
    let sha256 = hex::encode(Sha256::digest(bytes));
    let size_bytes = i64::try_from(bytes.len()).map_err(AppError::internal)?;

    // The CSV reader skips a leading UTF-8 byte-order mark itself (tested below).
    let body = bytes;
    if let Err(e) = std::str::from_utf8(body) {
        return Err(file_error(
            "NOT_UTF8",
            format!(
                "line {} is not UTF-8 text; save the file as \"CSV UTF-8\"",
                line_of(body, e.valid_up_to())
            ),
        ));
    }

    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(body);
    let mut lines = Lines::new(body);
    let mut header: Option<Vec<String>> = None;
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|e| {
            let line = e.position().map_or(0, csv::Position::line);
            file_error(
                "MALFORMED_CSV",
                format!("the file is not valid CSV near line {line}"),
            )
        })?;
        if record.len() > MAX_COLUMNS {
            return Err(file_error(
                "TOO_MANY_COLUMNS",
                format!(
                    "a row has {} cells; the most accepted is {MAX_COLUMNS}",
                    record.len()
                ),
            ));
        }
        let cells: Vec<String> = record.iter().map(str::to_owned).collect();
        if header.is_none() {
            header = Some(check_header(cells)?);
            continue;
        }
        if rows.len() == MAX_ROWS {
            return Err(file_error(
                "TOO_MANY_ROWS",
                format!("the file has more than {MAX_ROWS} rows after the header"),
            ));
        }
        let line = lines.at(record.position().map_or(0, csv::Position::byte))?;
        rows.push(ImportRow {
            row_number: i32::try_from(rows.len() + 1).map_err(AppError::internal)?,
            line,
            cells,
        });
    }
    let Some(header) = header else {
        return Err(AppError::field(
            "file",
            "the first row must name the columns",
        ));
    };
    if rows.is_empty() {
        return Err(AppError::field(
            "file",
            "the file has no rows after the header",
        ));
    }
    Ok(NewImportRun {
        kind,
        file_name: file_name.to_owned(),
        sha256,
        size_bytes,
        header,
        rows,
    })
}

/// Reads a filled-in template (Excel or CSV) into a run to stage: the first sheet, whose
/// first row names the columns. Blank rows are left out; a row's `line` is its row in the
/// sheet. A file without the template's columns is refused here, while the person who has
/// it is still looking.
pub fn read_template(file_name: &str, bytes: &[u8]) -> AppResult<NewImportRun> {
    check_file_name(file_name)?;
    let format = format_of(file_name)?;
    if bytes.is_empty() {
        return Err(AppError::field("file", "the file is empty"));
    }
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(file_error(
            "FILE_TOO_LARGE",
            format!(
                "the file is {} bytes; the most accepted is {MAX_IMPORT_BYTES}",
                bytes.len()
            ),
        ));
    }
    let (_, mut cells) = read_cells(format, bytes)?;
    if cells.is_empty() {
        return Err(AppError::field("file", "the file is empty"));
    }
    let (_, header) = cells.remove(0);
    if let Some(wide) = std::iter::once(&header)
        .chain(cells.iter().map(|(_, row)| row))
        .map(Vec::len)
        .find(|width| *width > MAX_COLUMNS)
    {
        return Err(file_error(
            "TOO_MANY_COLUMNS",
            format!("a row has {wide} cells; the most accepted is {MAX_COLUMNS}"),
        ));
    }
    let header = check_header(header)?;
    ItemColumns::find(&header).map_err(|m| missing_columns(&m))?;
    if cells.is_empty() {
        return Err(AppError::field(
            "file",
            "the file has no rows after the header",
        ));
    }
    if cells.len() > MAX_ROWS {
        return Err(file_error(
            "TOO_MANY_ROWS",
            format!("the file has more than {MAX_ROWS} rows after the header"),
        ));
    }
    let rows = (1..)
        .zip(cells)
        .map(|(row_number, (line, cells))| {
            Ok(ImportRow {
                row_number,
                line: i32::try_from(line).map_err(AppError::internal)?,
                cells,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    Ok(NewImportRun {
        kind: ImportKind::ProductTemplate,
        file_name: file_name.to_owned(),
        sha256: hex::encode(Sha256::digest(bytes)),
        size_bytes: i64::try_from(bytes.len()).map_err(AppError::internal)?,
        header,
        rows,
    })
}

/// The header must name at least one column, and no name twice (ignoring case and the
/// spaces around it), since later steps find columns by name. Blank names are allowed:
/// spreadsheets often export empty trailing columns.
fn check_header(cells: Vec<String>) -> AppResult<Vec<String>> {
    let mut seen = HashSet::new();
    for name in &cells {
        let key = name.trim().to_lowercase();
        if key.is_empty() {
            continue;
        }
        if !seen.insert(key) {
            return Err(AppError::field(
                "file",
                format!("column \"{}\" appears twice in the header", name.trim()),
            ));
        }
    }
    if seen.is_empty() {
        return Err(AppError::field(
            "file",
            "the first row must name the columns",
        ));
    }
    Ok(cells)
}

/// Stages the client's product list (ADR 0011). Staging a file already staged returns its
/// run with `created: false`.
pub async fn stage_catalogue_list<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<Staged> {
    principal.require(Permission::ImportStage)?;
    let run = read_csv(ImportKind::CatalogueList, file_name, bytes)?;
    store
        .stage(&principal.command(request_id, None), &run)
        .await
}

/// Stages the legacy manufacturer list (a CSV saved from the legacy export).
pub async fn stage_manufacturer_list<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<Staged> {
    principal.require(Permission::ImportStage)?;
    let run = read_csv(ImportKind::ManufacturerList, file_name, bytes)?;
    store
        .stage(&principal.command(request_id, None), &run)
        .await
}

/// The Excel template given to the client, built into the program: one file, so the download
/// and the copy in the docs never differ.
const PRODUCT_TEMPLATE: &[u8] =
    include_bytes!("../../../docs/braison/templates/medina_products_template.xlsx");

/// The product template (Excel): dropdowns, instructions and grey example rows, which an
/// import refuses.
pub fn product_template(principal: &Principal) -> AppResult<&'static [u8]> {
    principal.require(Permission::ImportStage)?;
    Ok(PRODUCT_TEMPLATE)
}

/// Stages a filled-in product template (Excel or CSV) and reads its rows at once. A file
/// given before is returned as it is now, and read only if it was not yet.
pub async fn stage_product_template<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<Staged> {
    principal.require(Permission::ImportStage)?;
    let run = read_template(file_name, bytes)?;
    let meta = principal.command(request_id, None);
    let mut staged = store.stage(&meta, &run).await?;
    if staged.run.status == ImportRunStatus::Staged {
        staged.run = store
            .parse_run(&meta, staged.run.id, staged.run.version)
            .await?;
    }
    Ok(staged)
}

pub async fn get_run<S: ImportStore>(
    store: &S,
    principal: &Principal,
    run: ImportRunId,
) -> AppResult<ImportRun> {
    principal.require(Permission::ImportStage)?;
    store
        .get_run(principal.organization_id(), run)
        .await?
        .ok_or(AppError::NotFound("import run"))
}

pub async fn list_runs<S: ImportStore>(
    store: &S,
    principal: &Principal,
    page: Page,
) -> AppResult<Paged<ImportRun>> {
    principal.require(Permission::ImportStage)?;
    store.list_runs(principal.organization_id(), page).await
}

/// A run's rows in file order with their latest parse. `after` is the last row number
/// already seen; `reason` (a review reason code) keeps only rows with that reason.
pub async fn list_rows<S: ImportStore>(
    store: &S,
    principal: &Principal,
    run: ImportRunId,
    limit: Option<u32>,
    after: Option<i32>,
    reason: Option<&str>,
) -> AppResult<ImportRows> {
    principal.require(Permission::ImportStage)?;
    let limit = Page::new(limit, None)?.limit;
    if after.is_some_and(|a| a < 0) {
        return Err(AppError::field("after", "must be a row number"));
    }
    let reason = reason
        .map(|r| {
            r.parse::<ReviewReason>()
                .map_err(|_| AppError::field("reason", "is not a review reason code"))
        })
        .transpose()?;
    let page = RowPage {
        limit,
        after,
        reason,
    };
    store
        .list_rows(principal.organization_id(), run, page)
        .await?
        .ok_or(AppError::NotFound("import run"))
}

// ---------------------------------------------------------------------------
// Dosage-form mappings (ADR 0011 decision 4)
// ---------------------------------------------------------------------------

/// Longest mapped wording, in characters (`import_form_mappings.wording`).
pub const MAX_WORDING_CHARS: usize = 200;

/// A proposed meaning for one wording, as received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormMappingInput {
    pub wording: String,
    /// `medicine`, `device`, `other` or `review`.
    pub outcome: String,
    pub dosage_form: Option<String>,
    pub route: Option<String>,
    pub release_type: Option<String>,
}

impl FormMappingInput {
    /// A medicine needs form, route and release type; other outcomes take none of them.
    pub fn validate(&self) -> AppResult<NewFormMapping> {
        let wording = catalogue_text("wording", &self.wording, MAX_WORDING_CHARS)?;
        let wording_key = form_wording_key(&wording);
        if wording_key.is_empty() {
            return Err(AppError::field("wording", "must contain a letter or digit"));
        }
        let medicine_fields = [
            ("dosage_form", &self.dosage_form),
            ("route", &self.route),
            ("release_type", &self.release_type),
        ];
        let form = match self.outcome.as_str() {
            "medicine" => {
                let missing: Vec<FieldError> = medicine_fields
                    .iter()
                    .filter(|(_, v)| v.is_none())
                    .map(|(field, _)| FieldError {
                        field: (*field).into(),
                        message: "is required for a medicine".into(),
                    })
                    .collect();
                if !missing.is_empty() {
                    return Err(AppError::Validation(missing));
                }
                let text = |v: &Option<String>| v.as_deref().unwrap_or_default().to_owned();
                MappedForm::Medicine {
                    dosage_form: text(&self.dosage_form).parse::<DosageForm>()?,
                    route: text(&self.route).parse::<Route>()?,
                    release_type: text(&self.release_type).parse::<ReleaseType>()?,
                }
            }
            "device" | "other" | "review" => {
                if let Some((field, _)) = medicine_fields.iter().find(|(_, v)| v.is_some()) {
                    return Err(AppError::field(*field, "is only given for a medicine"));
                }
                match self.outcome.as_str() {
                    "device" => MappedForm::Device,
                    "other" => MappedForm::Other,
                    _ => MappedForm::Review,
                }
            }
            _ => {
                return Err(AppError::field(
                    "outcome",
                    "must be medicine, device, other or review",
                ));
            }
        };
        Ok(NewFormMapping {
            wording,
            wording_key,
            form,
        })
    }
}

/// Approving is a second person's call; retiring takes a mapping out of use (it is kept).
pub fn decide_mapping_review(
    current: &FormMapping,
    actor: UserId,
    action: FormMappingAction,
) -> AppResult<()> {
    match (action, current.status) {
        (FormMappingAction::Approve, FormMappingStatus::Proposed) => {
            if current.created_by == actor {
                Err(AppError::SelfApproval)
            } else {
                Ok(())
            }
        }
        (FormMappingAction::Retire, FormMappingStatus::Proposed | FormMappingStatus::Approved) => {
            Ok(())
        }
        (_, status) => Err(AppError::InvalidState(format!("this mapping is {status}"))),
    }
}

pub async fn propose_form_mapping<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &FormMappingInput,
) -> AppResult<FormMapping> {
    principal.require(Permission::ImportStage)?;
    let mapping = input.validate()?;
    store
        .propose_form_mapping(&principal.command(request_id, Some(idempotency)), &mapping)
        .await
}

pub async fn review_form_mapping<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    mapping: FormMappingId,
    expected_version: i32,
    action: FormMappingAction,
) -> AppResult<FormMapping> {
    principal.require(Permission::ImportApprove)?;
    store
        .review_form_mapping(
            &principal.command(request_id, None),
            mapping,
            expected_version,
            action,
        )
        .await
}

/// Mappings with any of `statuses` (all when empty).
pub async fn list_form_mappings<S: ImportStore>(
    store: &S,
    principal: &Principal,
    statuses: &[FormMappingStatus],
    page: Page,
) -> AppResult<Paged<FormMapping>> {
    principal.require(Permission::ImportStage)?;
    let statuses = if statuses.is_empty() {
        FormMappingStatus::ALL
    } else {
        statuses
    };
    store
        .list_form_mappings(principal.organization_id(), statuses, page)
        .await
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// A run can be parsed again (after more mappings are approved) until drafts are made.
pub fn decide_parse(run: &ImportRun) -> AppResult<()> {
    if run.status == ImportRunStatus::Drafted {
        return Err(AppError::InvalidState(
            "drafts were made from this run; stage the file again to parse anew".into(),
        ));
    }
    Ok(())
}

fn missing_columns(missing: &[&str]) -> AppError {
    AppError::Precondition {
        code: "MISSING_COLUMNS",
        message: format!("the header has no column for: {}", missing.join(", ")),
    }
}

/// Reads every row of a run of `kind`. A product list uses the approved mappings (any
/// others are ignored), a template also its own forms; a manufacturer list needs none. Results are in the
/// order of `rows`.
pub fn parse_rows(
    kind: ImportKind,
    header: &[String],
    rows: &[ImportRow],
    mappings: &[FormMapping],
) -> AppResult<(Vec<RowResult>, ParseSummary)> {
    match kind {
        ImportKind::CatalogueList => parse_catalogue_rows(header, rows, mappings),
        ImportKind::ManufacturerList => {
            let columns = ManufacturerColumns::find(header).map_err(|m| missing_columns(&m))?;
            let cells: Vec<Vec<String>> = rows.iter().map(|r| r.cells.clone()).collect();
            Ok(summarize(parse_manufacturer_rows(&columns, &cells)))
        }
        ImportKind::ProductTemplate => {
            let columns = ItemColumns::find(header).map_err(|m| missing_columns(&m))?;
            // The template's own forms are known; what the organization approved wins.
            let mut forms: HashMap<String, MappedForm> = template_forms()
                .map(|(wording, form)| (form_wording_key(wording), form))
                .collect();
            forms.extend(approved_forms(mappings));
            let parsed = parse_item_rows(&columns, rows.iter().map(|r| r.cells.as_slice()), &forms);
            let unmapped = unmapped_forms(&parsed, rows, columns.form);
            let (results, mut summary) = summarize(parsed);
            summary.unmapped_forms = unmapped;
            Ok((results, summary))
        }
    }
}

/// The approved mappings' meanings by wording key.
fn approved_forms(mappings: &[FormMapping]) -> HashMap<String, MappedForm> {
    mappings
        .iter()
        .filter(|m| m.status == FormMappingStatus::Approved)
        .map(|m| (m.wording_key.clone(), m.form))
        .collect()
}

/// Form wordings (cell `column`) of the rows with no approved mapping, most rows first.
fn unmapped_forms(parsed: &[Parsed], rows: &[ImportRow], column: usize) -> Vec<UnmappedForm> {
    // In the order first seen, found by key.
    let mut unmapped: Vec<UnmappedForm> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (row, parsed) in rows.iter().zip(parsed) {
        if !matches!(parsed, Parsed::Review(r) if r.contains(&ReviewReason::FormUnmapped)) {
            continue;
        }
        let wording = row.cells.get(column).map_or("", String::as_str).trim();
        let at = *at.entry(form_wording_key(wording)).or_insert_with(|| {
            unmapped.push(UnmappedForm {
                wording: wording.to_owned(),
                rows: 0,
            });
            unmapped.len() - 1
        });
        unmapped[at].rows += 1;
    }
    // Stable sort: ties keep file order.
    unmapped.sort_by_key(|form| std::cmp::Reverse(form.rows));
    unmapped
}

/// Results and counts, without the tally of unmapped wordings.
fn summarize(parsed: Vec<Parsed>) -> (Vec<RowResult>, ParseSummary) {
    let mut summary = ParseSummary::default();
    let results = parsed
        .into_iter()
        .map(|p| match p {
            Parsed::Candidate(candidate) => {
                summary.candidates += 1;
                RowResult {
                    candidate: Some(candidate),
                    reasons: Vec::new(),
                }
            }
            Parsed::Review(reasons) => {
                summary.in_review += 1;
                for reason in &reasons {
                    *summary
                        .reasons
                        .entry(reason.as_str().to_owned())
                        .or_default() += 1;
                }
                RowResult {
                    candidate: None,
                    reasons,
                }
            }
        })
        .collect();
    (results, summary)
}

fn parse_catalogue_rows(
    header: &[String],
    rows: &[ImportRow],
    mappings: &[FormMapping],
) -> AppResult<(Vec<RowResult>, ParseSummary)> {
    let columns = ListColumns::find(header).map_err(|m| missing_columns(&m))?;
    let forms = approved_forms(mappings);
    let parsed: Vec<Parsed> = rows
        .iter()
        .map(|row| parse_row(&columns, &row.cells, &forms))
        .collect();
    let unmapped = unmapped_forms(&parsed, rows, columns.dosage_form);
    let (results, mut summary) = summarize(parsed);
    summary.unmapped_forms = unmapped;
    Ok((results, summary))
}

/// Drafting follows a parse; drafts are made once per run.
pub fn decide_draft(run: &ImportRun) -> AppResult<()> {
    match run.status {
        ImportRunStatus::Parsed => {}
        ImportRunStatus::Staged => {
            return Err(AppError::InvalidState(
                "parse the run before drafting from it".into(),
            ));
        }
        ImportRunStatus::Drafted => {
            return Err(AppError::InvalidState(
                "drafts were already made from this run".into(),
            ));
        }
    }
    Ok(())
}

// Drafts from one product-list row (2d.R4b). The store finds or drafts each in turn: the
// ingredients, the formulation over their IDs, then the product. Nothing is added that
// the row or an approved mapping does not say: no manufacturer, brand, SKU or pack size.

/// A draft ingredient named as the row writes it.
pub fn ingredient_draft(name: &str) -> AppResult<CatalogueDraft> {
    CatalogueInput::Ingredient(IngredientInput {
        name: name.to_owned(),
    })
    .validate()
}

/// The formulation a medicine row describes, over its ingredients' IDs in the row's order
/// (which the formulation keeps for its label).
pub fn formulation_draft(
    candidate: &Candidate,
    ingredients: &[IngredientId],
) -> AppResult<NewFormulation> {
    let Candidate::Medicine {
        ingredients: parts,
        dosage_form,
        route,
        release_type,
        ..
    } = candidate
    else {
        return Err(AppError::internal("only a medicine row has a formulation"));
    };
    if parts.len() != ingredients.len() {
        return Err(AppError::internal(
            "one ingredient ID is needed per ingredient of the row",
        ));
    }
    let identity = FormulationIdentity::new(
        ingredients
            .iter()
            .zip(parts)
            .map(|(id, part)| (*id, part.strength.clone()))
            .collect(),
        *dosage_form,
        *route,
        *release_type,
    )?;
    Ok(NewFormulation {
        identity,
        label_order: ingredients.to_vec(),
    })
}

/// The product a row describes, with no manufacturer: the row's label is kept as the
/// source wording that identifies it until one is verified (ADR 0011). A device is named
/// by its label and told apart by its size; other goods by their label. `formulation` is
/// the medicine's. Returns the identity key too, to find the same product already there.
pub fn product_draft(
    candidate: &Candidate,
    formulation: Option<FormulationId>,
) -> AppResult<(NewProduct, String)> {
    branded_product_draft(candidate, formulation, None, None)
}

/// As [`product_draft`], for a row that also says who makes the product and its brand. With
/// a manufacturer, the product is identified by them and not by the source wording.
pub fn branded_product_draft(
    candidate: &Candidate,
    formulation: Option<FormulationId>,
    manufacturer: Option<ManufacturerId>,
    brand: Option<BrandId>,
) -> AppResult<(NewProduct, String)> {
    let (kind, label, device_attributes, name) = match candidate {
        Candidate::Medicine { label, .. } => ("medicine", label, None, None),
        Candidate::Device { label, size } => (
            "device",
            label,
            Some(DeviceAttributesInput {
                size: Some(size.clone()),
                ..DeviceAttributesInput::default()
            }),
            Some(label.clone()),
        ),
        Candidate::Other { label } => ("other", label, None, Some(label.clone())),
        Candidate::Manufacturer { .. } => {
            return Err(AppError::internal("a manufacturer row has no product"));
        }
        Candidate::Item(_) => {
            return Err(AppError::internal("draft the product inside the item"));
        }
    };
    let draft = CatalogueInput::Product(ProductInput {
        kind: kind.to_owned(),
        formulation_id: formulation,
        manufacturer_id: manufacturer,
        brand_id: brand,
        device_attributes,
        name,
        original_label: Some(label.clone()),
        atc_code: match candidate {
            Candidate::Medicine { atc_code, .. } => {
                atc_code.as_ref().map(|c| c.as_str().to_owned())
            }
            _ => None,
        },
    })
    .validate()?;
    let CatalogueDraft::Product(product) = draft else {
        return Err(AppError::internal("a product input made another kind"));
    };
    let maker = match (manufacturer, product.original_label.as_ref()) {
        (Some(manufacturer), _) => Maker::Manufacturer(manufacturer),
        (None, Some(source)) => Maker::Unverified(source),
        (None, None) => {
            return Err(AppError::internal(
                "an unverified product without its source wording",
            ));
        }
    };
    let key = product_key(
        &product.shape,
        maker,
        brand,
        product.name.as_deref().unwrap_or_default(),
    );
    Ok((product, key))
}

/// A template row's brand, owned by its manufacturer when the row names one.
pub fn brand_draft(name: &str, manufacturer: Option<ManufacturerId>) -> AppResult<CatalogueDraft> {
    CatalogueInput::Brand(BrandInput {
        name: name.to_owned(),
        manufacturer_id: manufacturer,
    })
    .validate()
}

/// The stock item a template row's pack describes: counted in its pieces, named by the pack
/// ("Box of 100 tablets"). Returns the identity key too.
pub fn sku_draft(product: ProductId, pack: &ItemPack) -> AppResult<(NewSku, String)> {
    let draft = CatalogueInput::Sku(SkuInput {
        product_id: product,
        base_unit: pack.piece.clone(),
        presentation: pack.presentation(),
        contents: None,
    })
    .validate()?;
    let CatalogueDraft::Sku(sku) = draft else {
        return Err(AppError::internal("a SKU input made another kind"));
    };
    let key = sku_key(product, &sku.presentation, None);
    Ok((sku, key))
}

/// The one unit a template row's item is sold and bought in. Splitting packs is off
/// (BD-03), so no other unit is drafted.
pub fn sale_unit_draft(sku: SkuId, pack: &ItemPack) -> AppResult<NewSkuUom> {
    let draft = CatalogueInput::SkuUom(SkuUomInput {
        sku_id: sku,
        unit_code: pack.sale_unit.clone(),
        numerator: u64::from(pack.pieces),
        denominator: 1,
        can_sell: true,
        can_purchase: true,
        order_multiple: 1,
        description: None,
    })
    .validate()?;
    match draft {
        CatalogueDraft::SkuUom(unit) => Ok(unit),
        _ => Err(AppError::internal("a unit input made another kind")),
    }
}

/// Asks for catalogue drafts from a parsed run's candidates (or links rows to records the
/// catalogue already has); the worker makes them. Needs `imports.stage` and
/// `catalogue.draft`: the drafts are the caller's, and a second person approves them.
pub async fn request_draft<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    run: ImportRunId,
    expected_version: i32,
) -> AppResult<ImportStep> {
    principal.require(Permission::ImportStage)?;
    principal.require(Permission::CatalogueDraft)?;
    store
        .request_step(
            &principal.command(request_id, None),
            run,
            ImportStepKind::Draft,
            Some(expected_version),
        )
        .await
}

/// Batch steps follow drafting (2d.R4c).
pub fn decide_batch(run: &ImportRun) -> AppResult<()> {
    match run.status {
        ImportRunStatus::Drafted => Ok(()),
        ImportRunStatus::Staged | ImportRunStatus::Parsed => Err(AppError::InvalidState(
            "draft records from the run before submitting or approving them".into(),
        )),
    }
}

/// Only a product template names suppliers, and its stock items exist once drafted.
pub fn decide_link(run: &ImportRun) -> AppResult<()> {
    if run.kind != ImportKind::ProductTemplate {
        return Err(AppError::InvalidState(
            "only a product template names suppliers to link".into(),
        ));
    }
    decide_batch(run)
}

/// The step that follows `done` by itself. For a product template, drafts go for review as
/// soon as they are made, and suppliers are linked as soon as anything is approved. A step
/// that changed nothing, such as the maker trying to approve, is followed by none.
pub fn next_step(kind: ImportKind, done: &ImportStep) -> Option<ImportStepKind> {
    if kind != ImportKind::ProductTemplate || done.status != ImportStepStatus::Done {
        return None;
    }
    let made_any = |field: &str| {
        done.result
            .as_ref()
            .and_then(|r| r.get(field)?.as_object())
            .is_some_and(|counts| !counts.is_empty())
    };
    match done.step {
        ImportStepKind::Draft if made_any("created") => Some(ImportStepKind::Submit),
        ImportStepKind::Approve if made_any("reviewed") => Some(ImportStepKind::Link),
        _ => None,
    }
}

/// The code a batch step lists a record under when the catalogue's review refuses it for
/// that record alone: open or confirmed duplicate flags, a parent not approved, the caller
/// among its makers, or a status the step does not apply to. Any other error (`None`)
/// stops the batch.
pub fn left_out_code(error: &AppError) -> Option<&'static str> {
    match error {
        AppError::Precondition { code, .. } => Some(code),
        AppError::SelfApproval => Some("SELF_APPROVAL"),
        AppError::InvalidState(_) => Some("INVALID_STATE"),
        _ => None,
    }
}

/// Asks for a batch step over a run's drafts; the worker takes it. Submitting sends every
/// draft the run made for review, as their maker: it needs `imports.stage` and
/// `catalogue.draft` (the permission to submit a single record). Approving approves every
/// record the run drafted that is under review, as a second person, each record keeping
/// the four-eyes rule: it needs `imports.approve` and `catalogue.approve`.
pub async fn request_batch<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: Option<IdempotencyKey>,
    run: ImportRunId,
    action: BatchAction,
) -> AppResult<ImportStep> {
    let (step, needs) = match action {
        BatchAction::Submit => (
            ImportStepKind::Submit,
            [Permission::ImportStage, Permission::CatalogueDraft],
        ),
        BatchAction::Approve => (
            ImportStepKind::Approve,
            [Permission::ImportApprove, Permission::CatalogueApprove],
        ),
    };
    for permission in needs {
        principal.require(permission)?;
    }
    store
        .request_step(&principal.command(request_id, idempotency), run, step, None)
        .await
}

/// Asks to link a product template's stock items to their main suppliers; the worker does
/// it as the caller. Needs `imports.stage` and `procurement.supplier.manage` (the permission
/// to add one supplier item).
pub async fn request_link<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: Option<IdempotencyKey>,
    run: ImportRunId,
) -> AppResult<ImportStep> {
    principal.require(Permission::ImportStage)?;
    principal.require(Permission::SupplierManage)?;
    store
        .request_step(
            &principal.command(request_id, idempotency),
            run,
            ImportStepKind::Link,
            None,
        )
        .await
}

/// One step of a run, to follow it until it is done. Needs `imports.stage`.
pub async fn get_step<S: ImportStore>(
    store: &S,
    principal: &Principal,
    run: ImportRunId,
    step: ImportStepId,
) -> AppResult<ImportStep> {
    principal.require(Permission::ImportStage)?;
    store
        .get_step(principal.organization_id(), run, step)
        .await?
        .ok_or(AppError::NotFound("import step"))
}

/// A run's steps, newest first. Needs `imports.stage`.
pub async fn list_steps<S: ImportStore>(
    store: &S,
    principal: &Principal,
    run: ImportRunId,
    page: Page,
) -> AppResult<Paged<ImportStep>> {
    principal.require(Permission::ImportStage)?;
    store
        .list_steps(principal.organization_id(), run, page)
        .await
}

/// How a step that was refused when it ran is recorded: the code and message the request
/// would have answered with. `None` for an internal failure, which the job retries.
pub fn step_error(error: &AppError) -> Option<StepError> {
    let code = match error {
        AppError::Internal(_) => return None,
        AppError::Unauthenticated(_) => "UNAUTHENTICATED",
        AppError::NotProvisioned => "NOT_PROVISIONED",
        AppError::AccountDisabled => "ACCOUNT_DISABLED",
        AppError::Forbidden(_) => "FORBIDDEN",
        AppError::NotFound(_) => "NOT_FOUND",
        AppError::Validation(_) => "VALIDATION_FAILED",
        AppError::InvalidValue { code, .. }
        | AppError::Duplicate { code, .. }
        | AppError::Precondition { code, .. }
        | AppError::Upstream { code, .. }
        | AppError::NeedsConfirmation { code, .. } => code,
        AppError::VersionConflict => "VERSION_CONFLICT",
        AppError::IdempotencyConflict => "IDEMPOTENCY_CONFLICT",
        AppError::InvalidState(_) => "INVALID_STATE",
        AppError::SelfApproval => "SELF_APPROVAL",
    };
    Some(StepError {
        code: code.to_owned(),
        message: error.to_string(),
    })
}

/// Job kind of a queued import step; the payload is `{"step_id": "<uuid>"}`.
pub const IMPORT_STEP_JOB: &str = "imports.run_step";

/// Runs queued import steps for the worker. A refused step is recorded on the step and the
/// job succeeds; an internal failure is retried, and once the job's last attempt fails the
/// step is marked failed (`INTERNAL`) so the run is free for another step.
pub struct ImportStepHandler<S> {
    store: S,
}

impl<S> ImportStepHandler<S> {
    pub fn new(store: S) -> Arc<Self> {
        Arc::new(Self { store })
    }
}

impl<S: ImportStore + 'static> ImportStepHandler<S> {
    async fn run(&self, job: &ClaimedJob) -> Result<(), JobFailure> {
        let step = job
            .payload
            .get("step_id")
            .and_then(|v| v.as_str())
            .and_then(|v| uuid::Uuid::parse_str(v).ok())
            .map(ImportStepId::from_uuid)
            .ok_or_else(|| JobFailure::permanent("payload without a step_id"))?;
        match self.store.run_step(step).await {
            Ok(_) => Ok(()),
            Err(AppError::Internal(detail)) => {
                if job.attempts >= job.max_attempts {
                    let error = StepError {
                        code: "INTERNAL".into(),
                        message: "the step could not be run; ask an operator".into(),
                    };
                    self.store
                        .fail_step(step, &error)
                        .await
                        .map_err(|e| JobFailure::transient(e.to_string()))?;
                }
                Err(JobFailure::transient(detail))
            }
            // The step itself is missing: nothing to run, ever.
            Err(other) => Err(JobFailure::permanent(other.to_string())),
        }
    }
}

impl<S: ImportStore + 'static> JobHandler for ImportStepHandler<S> {
    fn kind(&self) -> &'static str {
        IMPORT_STEP_JOB
    }

    fn handle<'a>(&'a self, job: &'a ClaimedJob) -> HandlerFuture<'a> {
        Box::pin(self.run(job))
    }
}

/// Parses a staged run (of any kind) with the mappings approved now.
pub async fn parse_catalogue_list<S: ImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    run: ImportRunId,
    expected_version: i32,
) -> AppResult<ImportRun> {
    principal.require(Permission::ImportStage)?;
    store
        .parse_run(&principal.command(request_id, None), run, expected_version)
        .await
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Mutex;

    use medina_domain::identity::{Access, BranchScope};
    use medina_domain::shared::ids::OrganizationId;
    use time::OffsetDateTime;

    use super::*;
    use crate::context::CommandMeta;

    fn read(bytes: &[u8]) -> AppResult<NewImportRun> {
        read_csv(ImportKind::CatalogueList, "list.csv", bytes)
    }

    /// A synthetic medicine row: `parts` are (name, mg).
    fn medicine(label: &str, parts: &[(&str, &str)]) -> Candidate {
        use medina_domain::catalogue::list_import::CandidateIngredient;
        use medina_domain::catalogue::strength::{MeasurementUnit, Strength};
        use medina_domain::shared::amount::PositiveAmount;
        Candidate::Medicine {
            label: label.into(),
            ingredients: parts
                .iter()
                .map(|(name, mg)| CandidateIngredient {
                    name: (*name).into(),
                    strength: Strength::new(
                        PositiveAmount::parse("a", mg).expect("amount"),
                        MeasurementUnit::Mg,
                        None,
                        None,
                    )
                    .expect("strength"),
                })
                .collect(),
            dosage_form: DosageForm::Tablet,
            route: Route::Oral,
            release_type: ReleaseType::Immediate,
            atc_code: None,
        }
    }

    #[test]
    fn batch_steps_follow_drafting() {
        assert_eq!(decide_batch(&staged_run(ImportRunStatus::Drafted)), Ok(()));
        for status in [ImportRunStatus::Staged, ImportRunStatus::Parsed] {
            assert!(matches!(
                decide_batch(&staged_run(status)),
                Err(AppError::InvalidState(_))
            ));
        }
    }

    #[test]
    fn only_refusals_about_one_record_leave_it_out() {
        let precondition = AppError::Precondition {
            code: "DUPLICATE_UNRESOLVED",
            message: "x".into(),
        };
        assert_eq!(left_out_code(&precondition), Some("DUPLICATE_UNRESOLVED"));
        assert_eq!(
            left_out_code(&AppError::SelfApproval),
            Some("SELF_APPROVAL")
        );
        assert_eq!(
            left_out_code(&AppError::InvalidState("x".into())),
            Some("INVALID_STATE")
        );
        for stop in [
            AppError::internal("x"),
            AppError::VersionConflict,
            AppError::NotFound("record"),
            AppError::Forbidden("x".into()),
        ] {
            assert_eq!(left_out_code(&stop), None, "{stop:?}");
        }
    }

    #[test]
    fn a_medicine_row_gives_its_ingredients_and_formulation() {
        let CatalogueDraft::Ingredient(ingredient) = ingredient_draft(" Synthol ").expect("valid")
        else {
            panic!("an ingredient");
        };
        assert_eq!(ingredient.normalized_name, "synthol");

        let row = medicine("Mix 500/125", &[("Bmol", "500"), ("Asid", "125")]);
        let (b, a) = (IngredientId::new(), IngredientId::new());
        let formulation = formulation_draft(&row, &[b, a]).expect("valid");
        assert_eq!(
            formulation.label_order,
            [b, a],
            "the row's order, for the label"
        );
        let mut strengths: Vec<_> = formulation
            .identity
            .ingredients()
            .iter()
            .map(|(id, s)| (*id, s.key()))
            .collect();
        strengths.sort();
        let mut expected = vec![(b, "500mg".to_owned()), (a, "125mg".to_owned())];
        expected.sort();
        assert_eq!(
            strengths, expected,
            "each ingredient keeps its own strength"
        );
        assert_eq!(formulation.identity.form(), DosageForm::Tablet);
        assert_eq!(formulation.identity.route(), Route::Oral);
        assert_eq!(formulation.identity.release(), ReleaseType::Immediate);

        assert!(matches!(
            formulation_draft(&row, &[b]),
            Err(AppError::Internal(_))
        ));
        assert!(matches!(
            formulation_draft(&Candidate::Other { label: "X".into() }, &[]),
            Err(AppError::Internal(_))
        ));
    }

    #[test]
    fn products_are_drafted_unverified_with_their_source_wording() {
        use medina_domain::catalogue::identity::ProductShape;

        let row = medicine("Synthol 10mg Tabs", &[("Synthol", "10")]);
        let formulation = FormulationId::new();
        let (product, key) = product_draft(&row, Some(formulation)).expect("valid");
        assert_eq!(product.shape, ProductShape::Medicine { formulation });
        assert_eq!((product.manufacturer_id, product.brand_id), (None, None));
        assert_eq!(product.name, None, "a medicine is named by its formulation");
        assert_eq!(
            product.original_label.as_ref().map(|l| l.as_str()),
            Some("Synthol 10mg Tabs")
        );
        assert!(key.contains("|mfr=unverified:synthol 10mg tabs|"), "{key}");
        assert!(
            product_draft(&row, None).is_err(),
            "a medicine needs its formulation"
        );
        let renamed = medicine("Synthol Tablets", &[("Synthol", "10")]);
        assert_ne!(
            product_draft(&renamed, Some(formulation)).expect("valid").1,
            key,
            "different wording is a different unverified product"
        );

        let device = Candidate::Device {
            label: "Test Syringe".into(),
            size: "10 ML".into(),
        };
        let (product, device_key) = product_draft(&device, None).expect("valid");
        match &product.shape {
            ProductShape::Device { attributes } => {
                assert_eq!(attributes.size.as_deref(), Some("10 ML"));
                assert_eq!(
                    (
                        attributes.capacity.as_ref(),
                        attributes.gauge,
                        attributes.sterile
                    ),
                    (None, None, None),
                    "only the size the row gives"
                );
            }
            other => panic!("expected a device, got {other:?}"),
        }
        assert_eq!(product.name.as_deref(), Some("Test Syringe"));
        let bigger = Candidate::Device {
            label: "Test Syringe".into(),
            size: "20 ML".into(),
        };
        assert_ne!(product_draft(&bigger, None).expect("valid").1, device_key);

        let other = Candidate::Other {
            label: "Test Toothpaste".into(),
        };
        let (product, _) = product_draft(&other, None).expect("valid");
        assert_eq!(product.shape, ProductShape::Other);
        assert_eq!(product.name.as_deref(), Some("Test Toothpaste"));
        assert_eq!(
            product.original_label.as_ref().map(|l| l.as_str()),
            Some("Test Toothpaste")
        );

        assert!(matches!(
            product_draft(
                &Candidate::Manufacturer {
                    code: "M1".into(),
                    name: "X".into()
                },
                None
            ),
            Err(AppError::Internal(_))
        ));
    }

    fn code(result: AppResult<NewImportRun>) -> &'static str {
        match result {
            Err(AppError::InvalidValue { code, .. }) => code,
            other => panic!("expected a coded file error, got {other:?}"),
        }
    }

    fn field(result: AppResult<NewImportRun>) -> (String, String) {
        match result {
            Err(AppError::Validation(errors)) => {
                (errors[0].field.clone(), errors[0].message.clone())
            }
            other => panic!("expected a field error, got {other:?}"),
        }
    }

    fn cells(run: &NewImportRun) -> Vec<Vec<&str>> {
        run.rows
            .iter()
            .map(|r| r.cells.iter().map(String::as_str).collect())
            .collect()
    }

    #[test]
    fn rows_are_kept_as_read_with_their_number_and_line() {
        let run = read(
            b"\xEF\xBB\xBFName,Generic\r\n Panadol 500mg ,Paracetamol\r\n\r\n\"Syrup, 100ml\",\"two\nlines\"\r\nGloves\r\n",
        )
        .expect("valid file");
        assert_eq!(
            run.header,
            ["Name", "Generic"],
            "the byte-order mark is dropped"
        );
        assert_eq!(
            cells(&run),
            [
                vec![" Panadol 500mg ", "Paracetamol"],
                vec!["Syrup, 100ml", "two\nlines"],
                vec!["Gloves"],
            ],
            "cells keep their spaces, quoted commas and line breaks; widths may differ"
        );
        let numbers: Vec<(i32, i32)> = run.rows.iter().map(|r| (r.row_number, r.line)).collect();
        assert_eq!(
            numbers,
            [(1, 2), (2, 4), (3, 6)],
            "row numbers count records; lines point into the file past blank and wrapped lines"
        );
        assert_eq!(run.size_bytes, 84, "every byte, the mark included");
        assert_eq!(run.file_name, "list.csv");
    }

    #[test]
    fn the_hash_is_of_the_file_as_given() {
        let plain = read(b"Name\nPanadol\n").expect("valid");
        assert_eq!(
            plain.sha256,
            hex::encode(Sha256::digest(b"Name\nPanadol\n")),
            "SHA-256 of the exact bytes"
        );
        let with_bom = read(b"\xEF\xBB\xBFName\nPanadol\n").expect("valid");
        assert_ne!(
            with_bom.sha256, plain.sha256,
            "the mark is part of the file"
        );
        assert_eq!(with_bom.rows, plain.rows);
    }

    #[test]
    fn files_that_cannot_be_read_are_refused_with_a_reason() {
        assert_eq!(
            field(read(b"")),
            ("file".into(), "the file is empty".into())
        );
        assert_eq!(code(read(b"Name\nPana\xFFdol\n")), "NOT_UTF8");
        match read(b"Name\nok\nPana\xFFdol\n") {
            Err(AppError::InvalidValue { message, .. }) => {
                assert!(message.starts_with("line 3 "), "{message}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            field(read(b"Name\n")),
            (
                "file".into(),
                "the file has no rows after the header".into()
            )
        );
        assert_eq!(
            field(read(b" , \nPanadol,x\n")),
            ("file".into(), "the first row must name the columns".into())
        );
        assert_eq!(
            field(read(b"Name, name ,\nPanadol,x,y\n")),
            (
                "file".into(),
                "column \"name\" appears twice in the header".into()
            )
        );
    }

    #[test]
    fn a_header_may_have_blank_trailing_columns() {
        let run = read(b"Name,,\nPanadol,,\n").expect("valid");
        assert_eq!(run.header, ["Name", "", ""]);
    }

    #[test]
    fn size_row_and_column_limits_are_enforced() {
        let big = vec![b'a'; MAX_FILE_BYTES + 1];
        assert_eq!(code(read(&big)), "FILE_TOO_LARGE");

        let mut at_limit = String::from("Name\n");
        at_limit.push_str(&"x\n".repeat(MAX_ROWS));
        assert_eq!(
            read(at_limit.as_bytes()).expect("at the limit").rows.len(),
            MAX_ROWS
        );
        at_limit.push_str("x\n");
        assert_eq!(code(read(at_limit.as_bytes())), "TOO_MANY_ROWS");

        let wide = format!("Name\n{}\n", vec!["x"; MAX_COLUMNS + 1].join(","));
        assert_eq!(code(read(wide.as_bytes())), "TOO_MANY_COLUMNS");
        let widest = format!("Name\n{}\n", vec!["x"; MAX_COLUMNS].join(","));
        assert!(read(widest.as_bytes()).is_ok());
    }

    #[test]
    fn file_names_are_names_only() {
        let named = |name: &str| read_csv(ImportKind::CatalogueList, name, b"Name\nx\n");
        assert!(named("Pharmacy list (Nov).csv").is_ok());
        assert!(named(&"a".repeat(MAX_FILE_NAME_CHARS)).is_ok());
        for bad in [
            "",
            "../list.csv",
            "C:\\lists\\list.csv",
            "list\n.csv",
            " list.csv",
            &"a".repeat(MAX_FILE_NAME_CHARS + 1),
        ] {
            assert_eq!(field(named(bad)).0, "file_name", "{bad:?}");
        }
    }

    // -- mappings and parsing ---------------------------------------------------------

    fn input(
        wording: &str,
        outcome: &str,
        medicine: Option<(&str, &str, &str)>,
    ) -> FormMappingInput {
        FormMappingInput {
            wording: wording.into(),
            outcome: outcome.into(),
            dosage_form: medicine.map(|m| m.0.into()),
            route: medicine.map(|m| m.1.into()),
            release_type: medicine.map(|m| m.2.into()),
        }
    }

    fn fields(result: AppResult<NewFormMapping>) -> Vec<String> {
        match result {
            Err(AppError::Validation(errors)) => errors.into_iter().map(|e| e.field).collect(),
            other => panic!("expected field errors, got {other:?}"),
        }
    }

    #[test]
    fn a_mapping_says_exactly_what_its_outcome_needs() {
        let tablet = input(
            "  TABLET (Oral) ",
            "medicine",
            Some(("tablet", "oral", "immediate")),
        )
        .validate()
        .expect("valid");
        assert_eq!(tablet.wording, "TABLET (Oral)", "trimmed for display");
        assert_eq!(tablet.wording_key, "tablet oral");
        assert_eq!(
            tablet.form,
            MappedForm::Medicine {
                dosage_form: DosageForm::Tablet,
                route: Route::Oral,
                release_type: ReleaseType::Immediate
            }
        );
        assert_eq!(
            input("Gloves", "device", None)
                .validate()
                .expect("valid")
                .form,
            MappedForm::Device
        );
        assert_eq!(
            input("Tablet / Capsule", "review", None)
                .validate()
                .expect("valid")
                .form,
            MappedForm::Review
        );

        let mut half = input("Tablet", "medicine", Some(("tablet", "oral", "immediate")));
        half.route = None;
        half.release_type = None;
        assert_eq!(fields(half.validate()), ["route", "release_type"]);
        assert_eq!(
            fields(input("Gloves", "device", Some(("tablet", "oral", "immediate"))).validate()),
            ["dosage_form"]
        );
        assert_eq!(
            fields(input("Gloves", "gadget", None).validate()),
            ["outcome"]
        );
        assert_eq!(fields(input("  ", "device", None).validate()), ["wording"]);
        assert_eq!(
            fields(input("( / )", "device", None).validate()),
            ["wording"]
        );
        assert!(
            input("Tablet", "medicine", Some(("caplet", "oral", "immediate")))
                .validate()
                .is_err()
        );
    }

    fn mapping(status: FormMappingStatus, created_by: UserId) -> FormMapping {
        FormMapping {
            id: FormMappingId::new(),
            wording: "Tablet".into(),
            wording_key: "tablet".into(),
            form: MappedForm::Device,
            status,
            version: 1,
            created_by,
            created_at: OffsetDateTime::UNIX_EPOCH,
            approved_by: None,
            approved_at: None,
        }
    }

    #[test]
    fn a_second_person_approves_and_anyone_may_retire() {
        let maker = UserId::new();
        let checker = UserId::new();
        let proposed = mapping(FormMappingStatus::Proposed, maker);
        assert_eq!(
            decide_mapping_review(&proposed, maker, FormMappingAction::Approve),
            Err(AppError::SelfApproval)
        );
        assert_eq!(
            decide_mapping_review(&proposed, checker, FormMappingAction::Approve),
            Ok(())
        );
        assert_eq!(
            decide_mapping_review(&proposed, maker, FormMappingAction::Retire),
            Ok(())
        );
        let approved = mapping(FormMappingStatus::Approved, maker);
        assert!(matches!(
            decide_mapping_review(&approved, checker, FormMappingAction::Approve),
            Err(AppError::InvalidState(_))
        ));
        assert_eq!(
            decide_mapping_review(&approved, checker, FormMappingAction::Retire),
            Ok(())
        );
        let retired = mapping(FormMappingStatus::Retired, maker);
        for action in [FormMappingAction::Approve, FormMappingAction::Retire] {
            assert!(matches!(
                decide_mapping_review(&retired, checker, action),
                Err(AppError::InvalidState(_))
            ));
        }
    }

    fn staged_run(status: ImportRunStatus) -> ImportRun {
        ImportRun {
            id: ImportRunId::new(),
            kind: ImportKind::CatalogueList,
            file_name: "list.csv".into(),
            sha256: "a".repeat(64),
            size_bytes: 10,
            header: vec!["Name".into()],
            row_count: 1,
            status,
            version: 1,
            created_by: UserId::new(),
            created_at: OffsetDateTime::UNIX_EPOCH,
            parse_summary: None,
            draft_summary: None,
        }
    }

    #[test]
    fn drafts_follow_a_parse_once() {
        let manufacturers = |status| ImportRun {
            kind: ImportKind::ManufacturerList,
            ..staged_run(status)
        };
        assert_eq!(
            decide_draft(&manufacturers(ImportRunStatus::Parsed)),
            Ok(())
        );
        for status in [ImportRunStatus::Staged, ImportRunStatus::Drafted] {
            assert!(matches!(
                decide_draft(&manufacturers(status)),
                Err(AppError::InvalidState(_))
            ));
        }
        assert_eq!(
            decide_draft(&staged_run(ImportRunStatus::Parsed)),
            Ok(()),
            "product lists too, since 2d.R4b"
        );
    }

    #[test]
    fn a_manufacturer_list_parses_without_mappings() {
        let header: Vec<String> = ["MANUFACTURER_CODE", "DESCRIPTION", "COUNTRY"]
            .map(String::from)
            .to_vec();
        let rows: Vec<ImportRow> = [["M1", "Synthetic Labs", ""], ["M2", "", ""]]
            .iter()
            .enumerate()
            .map(|(i, cells)| ImportRow {
                row_number: i32::try_from(i + 1).expect("small"),
                line: i32::try_from(i + 2).expect("small"),
                cells: cells.map(String::from).to_vec(),
            })
            .collect();
        let (results, summary) =
            parse_rows(ImportKind::ManufacturerList, &header, &rows, &[]).expect("parsed");
        assert!(matches!(
            &results[0].candidate,
            Some(medina_domain::catalogue::list_import::Candidate::Manufacturer { code, .. }) if code == "M1"
        ));
        assert_eq!(results[1].reasons, [ReviewReason::NameMissing]);
        assert_eq!((summary.candidates, summary.in_review), (1, 1));
        assert_eq!(summary.reasons.get("name_missing"), Some(&1));
        assert!(summary.unmapped_forms.is_empty());
        assert!(matches!(
            parse_rows(
                ImportKind::ManufacturerList,
                &["Name".to_owned()],
                &rows,
                &[]
            ),
            Err(AppError::Precondition {
                code: "MISSING_COLUMNS",
                ..
            })
        ));
    }

    #[test]
    fn a_run_is_parsed_again_until_drafts_are_made() {
        assert_eq!(decide_parse(&staged_run(ImportRunStatus::Staged)), Ok(()));
        assert_eq!(decide_parse(&staged_run(ImportRunStatus::Parsed)), Ok(()));
        assert!(matches!(
            decide_parse(&staged_run(ImportRunStatus::Drafted)),
            Err(AppError::InvalidState(_))
        ));
    }

    fn approved(wording: &str, form: MappedForm) -> FormMapping {
        FormMapping {
            wording: wording.into(),
            wording_key: form_wording_key(wording),
            form,
            status: FormMappingStatus::Approved,
            ..mapping(FormMappingStatus::Approved, UserId::new())
        }
    }

    fn rows(cells: &[[&str; 5]]) -> Vec<ImportRow> {
        cells
            .iter()
            .enumerate()
            .map(|(i, row)| ImportRow {
                row_number: i32::try_from(i + 1).expect("small"),
                line: i32::try_from(i + 2).expect("small"),
                cells: row.map(String::from).to_vec(),
            })
            .collect()
    }

    fn list_header() -> Vec<String> {
        [
            "Product / SKU",
            "Generic Name",
            "Strength Value",
            "Strength Unit",
            "Dosage Form",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn parsing_uses_approved_mappings_and_counts_what_needs_review() {
        let tablet = MappedForm::Medicine {
            dosage_form: DosageForm::Tablet,
            route: Route::Oral,
            release_type: ReleaseType::Immediate,
        };
        let mut proposed_only = approved("Capsule", MappedForm::Device);
        proposed_only.status = FormMappingStatus::Proposed;
        let mut retired = approved("Gel", MappedForm::Other);
        retired.status = FormMappingStatus::Retired;
        let mappings = [approved("Tablet", tablet), proposed_only, retired];
        let synthetic = rows(&[
            ["Synthol 10", "Synthol", "10", "MG", "TABLET"],
            ["Synthol Gel", "Synthol", "1", "%", "Gel"],
            ["Synthol Caps", "Synthol", "10", "MG", "Capsule"],
            ["Other Caps", "Testine", "5", "MG", "capsule"],
            ["Combo", "Synthol + Testine", "10", "MG", "Tablet"],
            ["", "", "", "", ""],
            ["Synthol Spray", "Synthol", "1", "MG", "Spray"],
        ]);
        let (results, summary) = parse_rows(
            ImportKind::CatalogueList,
            &list_header(),
            &synthetic,
            &mappings,
        )
        .expect("parsed");
        assert_eq!(results.len(), 7);
        assert!(results[0].candidate.is_some() && results[0].reasons.is_empty());
        assert_eq!(
            results[1].reasons,
            [ReviewReason::FormUnmapped],
            "retired is not used"
        );
        assert_eq!(
            results[2].reasons,
            [ReviewReason::FormUnmapped],
            "proposed is not used"
        );
        assert_eq!(results[4].reasons, [ReviewReason::StrengthCountMismatch]);
        assert_eq!(results[5].reasons, [ReviewReason::BlankRow]);
        assert_eq!(summary.candidates, 1);
        assert_eq!(summary.in_review, 6);
        assert_eq!(
            summary.reasons,
            [
                ("blank_row".to_owned(), 1),
                ("form_unmapped".to_owned(), 4),
                ("strength_count_mismatch".to_owned(), 1),
            ]
            .into_iter()
            .collect()
        );
        assert_eq!(
            summary.unmapped_forms,
            [
                UnmappedForm {
                    wording: "Capsule".into(),
                    rows: 2
                },
                UnmappedForm {
                    wording: "Gel".into(),
                    rows: 1
                },
                UnmappedForm {
                    wording: "Spray".into(),
                    rows: 1
                },
            ],
            "most rows first, ties in file order; spellings of one wording counted together"
        );
    }

    #[test]
    fn a_list_without_the_needed_columns_is_refused() {
        match parse_rows(
            ImportKind::CatalogueList,
            &["Name".to_owned(), "Generic".to_owned()],
            &[],
            &[],
        ) {
            Err(AppError::Precondition { code, message }) => {
                assert_eq!(code, "MISSING_COLUMNS");
                assert!(message.contains("product"), "{message}");
                assert!(message.contains("dosage form"), "{message}");
            }
            other => panic!("{other:?}"),
        }
    }

    // -- product template -------------------------------------------------------------

    const TEMPLATE_HEADER: &str = "Item code,\"BRAND NAME\n(name on the box)\",GENERIC NAME,\
                                   STRENGTH,Form,Sold by the,Pieces in each,One piece is a,\
                                   Manufacturer,Main supplier\n";

    fn template(rows: &str) -> AppResult<NewImportRun> {
        read_template(
            "products.csv",
            format!("{TEMPLATE_HEADER}{rows}").as_bytes(),
        )
    }

    /// The product template's columns, as `ItemColumns` finds them.
    const TEMPLATE_COLUMNS: [&str; 15] = [
        "Item code",
        "BRAND NAME",
        "GENERIC NAME",
        "STRENGTH",
        "Form",
        "Sold by the",
        "Pieces in each",
        "One piece is a",
        "Buying price",
        "Wholesale price",
        "Retail price",
        "VAT",
        "Manufacturer",
        "Main supplier",
        "Cold chain",
    ];

    #[test]
    fn a_template_is_read_from_excel_with_its_sheet_rows() {
        let mut book = rust_xlsxwriter::Workbook::new();
        let sheet = book.add_worksheet();
        sheet.set_name("Products").expect("name");
        for (col, name) in (0..).zip(TEMPLATE_COLUMNS) {
            sheet.write_string(0, col, name).expect("header");
        }
        // Row 2 is left blank; the pack size is typed as a number.
        for (col, value) in (0..).zip(["SYN-1", "Synbrand", "Synthol", "500 mg", "Tablet", "Box"]) {
            sheet.write_string(2, col, value).expect("cell");
        }
        sheet.write_number(2, 6, 100.0).expect("pieces");
        sheet.write_string(2, 7, "Tablet").expect("piece");
        book.add_worksheet()
            .write_string(0, 0, "How to fill")
            .expect("second sheet");
        let bytes = book.save_to_buffer().expect("saved");

        let run = read_template("products.xlsx", &bytes).expect("readable");
        assert_eq!(run.kind, ImportKind::ProductTemplate);
        assert_eq!(run.header, TEMPLATE_COLUMNS);
        assert_eq!(
            run.rows.len(),
            1,
            "the first sheet only, blank rows left out"
        );
        assert_eq!((run.rows[0].row_number, run.rows[0].line), (1, 3));
        assert_eq!(run.rows[0].cells[6], "100");
        assert_eq!(run.sha256, hex::encode(Sha256::digest(&bytes)));

        let tablet = MappedForm::Medicine {
            dosage_form: DosageForm::Tablet,
            route: Route::Oral,
            release_type: ReleaseType::Immediate,
        };
        let (results, summary) = parse_rows(
            run.kind,
            &run.header,
            &run.rows,
            &[approved("Tablet", tablet)],
        )
        .expect("parsed");
        assert_eq!(summary.candidates, 1);
        assert!(matches!(results[0].candidate, Some(Candidate::Item(_))));
    }

    #[test]
    fn a_file_that_is_not_the_template_is_refused_when_it_is_given() {
        match read_template("list.csv", b"Name,Price\nx,1\n") {
            Err(AppError::Precondition { code, message }) => {
                assert_eq!(code, "MISSING_COLUMNS");
                assert!(message.contains("brand name"), "{message}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(field(read_template("products.pdf", b"x")).0, "file_name");
        assert_eq!(field(read_template("products.csv", b"")).0, "file");
        assert_eq!(
            field(template("")),
            (
                "file".into(),
                "the file has no rows after the header".into()
            )
        );
        let big = vec![b'a'; MAX_IMPORT_BYTES + 1];
        assert_eq!(code(read_template("products.csv", &big)), "FILE_TOO_LARGE");
        let mut long = "x\n".repeat(MAX_ROWS);
        assert_eq!(template(&long).expect("at the limit").rows.len(), MAX_ROWS);
        long.push_str("x\n");
        assert_eq!(code(template(&long)), "TOO_MANY_ROWS");
    }

    #[test]
    fn the_template_offered_is_one_the_import_reads_and_refuses_as_filled() {
        let maker = with(&[Permission::ImportStage]);
        assert!(matches!(
            product_template(&with(&[Permission::CatalogueRead])),
            Err(AppError::Forbidden(_))
        ));
        let bytes = product_template(&maker).expect("template");
        let run = read_template("t.xlsx", bytes).expect("readable");
        let (results, _) = parse_rows(run.kind, &run.header, &run.rows, &[]).expect("parsed");
        assert_eq!(results.len(), 3, "its three example rows");
        assert!(
            results
                .iter()
                .all(|r| r.reasons == [ReviewReason::ExampleRow])
        );
    }

    #[test]
    fn unmapped_forms_of_a_template_are_counted_once_per_wording() {
        let run = template(
            "A1,Syn A,Synthol,1 mg,Lozenge,Box,10,Tablet,,\n\
             A2,Syn B,Synthol,2 mg,LOZENGE,Box,10,Tablet,,\n\
             A3,Syn C,Synthol,1%,Paste,Tube,1,Tube,,\n",
        )
        .expect("readable");
        let (_, summary) = parse_rows(run.kind, &run.header, &run.rows, &[]).expect("parsed");
        assert_eq!((summary.candidates, summary.in_review), (0, 3));
        assert_eq!(
            summary.unmapped_forms,
            [
                UnmappedForm {
                    wording: "Lozenge".into(),
                    rows: 2
                },
                UnmappedForm {
                    wording: "Paste".into(),
                    rows: 1
                },
            ]
        );
    }

    #[test]
    fn the_templates_forms_need_no_mapping_but_an_approved_one_wins() {
        let run = template(
            "A1,Syn A,Synthol,1 mg,Tablet,Box,10,Tablet,,\n\
             A2,Syn B,Synthol,2 mg,Powder,Sachet,1,Sachet,,\n",
        )
        .expect("readable");
        let read = |mappings: &[FormMapping]| {
            parse_rows(run.kind, &run.header, &run.rows, mappings).expect("parsed")
        };
        let (results, summary) = read(&[]);
        assert_eq!((summary.candidates, summary.in_review), (1, 1));
        assert_eq!(summary.unmapped_forms, []);
        assert_eq!(results[1].reasons, [ReviewReason::FormNeedsReview]);

        let (results, _) = read(&[approved("Tablet", MappedForm::Review)]);
        assert_eq!(results[0].reasons, [ReviewReason::FormNeedsReview]);
    }

    #[test]
    fn a_template_goes_on_by_itself_when_a_step_did_something() {
        let done = |kind, result: serde_json::Value| ImportStep {
            status: ImportStepStatus::Done,
            result: Some(result),
            ..step(kind)
        };
        let next = |s: &ImportStep| next_step(ImportKind::ProductTemplate, s);
        use ImportStepKind::{Approve, Draft, Link, Submit};
        let drafted = done(Draft, serde_json::json!({"created": {"sku": 1}}));
        let approved = done(Approve, serde_json::json!({"reviewed": {"sku": 1}}));
        assert_eq!(next(&drafted), Some(Submit));
        assert_eq!(next(&approved), Some(Link));
        for quiet in [
            done(Draft, serde_json::json!({"created": {}})),
            done(Approve, serde_json::json!({"reviewed": {}})),
            done(Submit, serde_json::json!({"reviewed": {"sku": 1}})),
            done(Link, serde_json::json!({"linked": 1})),
            step(Draft),
        ] {
            assert_eq!(next(&quiet), None, "{quiet:?}");
        }
        for kind in [ImportKind::CatalogueList, ImportKind::ManufacturerList] {
            assert_eq!(next_step(kind, &drafted), None);
            assert_eq!(next_step(kind, &approved), None);
        }
    }

    #[tokio::test]
    async fn a_template_is_read_as_soon_as_it_is_given() {
        let store = FakeStore::default();
        let file = format!("{TEMPLATE_HEADER}A1,Syn A,Synthol,1 mg,Tablet,Box,10,Tablet,,\n");
        let maker = with(&[Permission::ImportStage]);
        let staged = stage_product_template(&store, &maker, None, "p.csv", file.as_bytes())
            .await
            .expect("staged");
        assert!(staged.created);
        assert_eq!(staged.run.status, ImportRunStatus::Parsed);
        assert!(store.parsed.lock().expect("lock").is_some());
    }

    #[test]
    fn an_item_is_one_stock_item_sold_in_one_unit() {
        let pack = |sale_unit: &str, pieces, piece: &str| ItemPack {
            sale_unit: sale_unit.into(),
            piece: piece.into(),
            pieces,
        };
        let product = ProductId::new();
        let (sku, key) = sku_draft(product, &pack("box", 100, "tablet")).expect("valid");
        assert_eq!(sku.base_unit, "tablet");
        assert_eq!(sku.presentation, "Box of 100 tablets");
        let (_, other) = sku_draft(product, &pack("box", 10, "tablet")).expect("valid");
        assert_ne!(key, other, "another pack is another stock item");

        let unit = sale_unit_draft(SkuId::new(), &pack("box", 100, "tablet")).expect("valid");
        assert_eq!(unit.unit_code.as_str(), "box");
        assert_eq!(unit.conversion.numerator(), 100);
        assert!(unit.rules.can_sell && unit.rules.can_purchase);
        let single = sale_unit_draft(SkuId::new(), &pack("bottle", 1, "bottle")).expect("valid");
        assert_eq!(single.conversion.numerator(), 1);
    }

    #[test]
    fn a_known_maker_and_brand_identify_the_product() {
        let row = medicine("Synbrand", &[("Synthol", "10")]);
        let formulation = Some(FormulationId::new());
        let (maker, brand) = (ManufacturerId::new(), BrandId::new());
        let (product, key) =
            branded_product_draft(&row, formulation, Some(maker), Some(brand)).expect("valid");
        assert_eq!(
            (product.manufacturer_id, product.brand_id),
            (Some(maker), Some(brand))
        );
        assert!(
            key.ends_with(&format!("|mfr={maker}|brand={brand}")),
            "{key}"
        );
        assert_ne!(
            branded_product_draft(&row, formulation, Some(maker), None)
                .expect("valid")
                .1,
            key
        );
    }

    #[test]
    fn only_a_drafted_template_can_be_linked() {
        let run = |kind, status| ImportRun {
            kind,
            ..staged_run(status)
        };
        assert_eq!(
            decide_link(&run(ImportKind::ProductTemplate, ImportRunStatus::Drafted)),
            Ok(())
        );
        for (kind, status) in [
            (ImportKind::ProductTemplate, ImportRunStatus::Parsed),
            (ImportKind::CatalogueList, ImportRunStatus::Drafted),
            (ImportKind::ManufacturerList, ImportRunStatus::Drafted),
        ] {
            assert!(matches!(
                decide_link(&run(kind, status)),
                Err(AppError::InvalidState(_))
            ));
        }
    }

    #[tokio::test]
    async fn linking_needs_the_supplier_permission_too() {
        let store = FakeStore::default();
        let id = ImportRunId::new();
        for only in [Permission::ImportStage, Permission::SupplierManage] {
            assert!(matches!(
                request_link(&store, &with(&[only]), None, None, id).await,
                Err(AppError::Forbidden(_))
            ));
        }
        let buyer = with(&[Permission::ImportStage, Permission::SupplierManage]);
        request_link(&store, &buyer, None, Some(key()), id)
            .await
            .expect("asked");
        let steps = store.steps.lock().expect("lock").clone();
        assert_eq!((steps[0].1, steps[0].2), (ImportStepKind::Link, None));
        assert_eq!(steps.len(), 1);
    }

    // -- use cases ------------------------------------------------------------------

    #[derive(Default)]
    struct FakeStore {
        staged: Mutex<Option<(CommandMeta, NewImportRun)>>,
        rows_asked: Mutex<Option<RowPage>>,
        proposed: Mutex<Option<(CommandMeta, NewFormMapping)>>,
        reviewed: Mutex<Option<(CommandMeta, i32, FormMappingAction)>>,
        listed: Mutex<Option<Vec<FormMappingStatus>>>,
        parsed: Mutex<Option<(CommandMeta, i32)>>,
        steps: Mutex<Vec<(CommandMeta, ImportStepKind, Option<i32>)>>,
        /// What `run_step` answers; `Ok` by default.
        run_error: Mutex<Option<AppError>>,
        failed: Mutex<Option<StepError>>,
        asked: Mutex<Option<(OrganizationId, ImportRunId, Option<ImportStepId>)>>,
    }

    fn step(kind: ImportStepKind) -> ImportStep {
        ImportStep {
            id: ImportStepId::new(),
            run_id: ImportRunId::new(),
            step: kind,
            status: ImportStepStatus::Queued,
            requested_by: UserId::new(),
            requested_at: OffsetDateTime::UNIX_EPOCH,
            finished_at: None,
            result: None,
            error: None,
        }
    }

    fn run_from(meta: &CommandMeta, new: &NewImportRun) -> ImportRun {
        ImportRun {
            kind: new.kind,
            file_name: new.file_name.clone(),
            sha256: new.sha256.clone(),
            size_bytes: new.size_bytes,
            header: new.header.clone(),
            created_by: meta.actor.user_id().expect("a user stages"),
            ..staged_run(ImportRunStatus::Staged)
        }
    }

    impl ImportStore for FakeStore {
        async fn stage(&self, meta: &CommandMeta, run: &NewImportRun) -> AppResult<Staged> {
            *self.staged.lock().expect("lock") = Some((meta.clone(), run.clone()));
            Ok(Staged {
                run: run_from(meta, run),
                created: true,
            })
        }

        async fn get_run(&self, _: OrganizationId, _: ImportRunId) -> AppResult<Option<ImportRun>> {
            Ok(None)
        }

        async fn list_runs(&self, _: OrganizationId, _: Page) -> AppResult<Paged<ImportRun>> {
            Ok(Paged {
                items: Vec::new(),
                next_cursor: None,
            })
        }

        async fn propose_form_mapping(
            &self,
            meta: &CommandMeta,
            new: &NewFormMapping,
        ) -> AppResult<FormMapping> {
            *self.proposed.lock().expect("lock") = Some((meta.clone(), new.clone()));
            Ok(mapping(FormMappingStatus::Proposed, UserId::new()))
        }

        async fn review_form_mapping(
            &self,
            meta: &CommandMeta,
            _: FormMappingId,
            expected_version: i32,
            action: FormMappingAction,
        ) -> AppResult<FormMapping> {
            *self.reviewed.lock().expect("lock") = Some((meta.clone(), expected_version, action));
            Ok(mapping(FormMappingStatus::Approved, UserId::new()))
        }

        async fn list_form_mappings(
            &self,
            _: OrganizationId,
            statuses: &[FormMappingStatus],
            _: Page,
        ) -> AppResult<Paged<FormMapping>> {
            *self.listed.lock().expect("lock") = Some(statuses.to_vec());
            Ok(Paged {
                items: Vec::new(),
                next_cursor: None,
            })
        }

        async fn request_step(
            &self,
            meta: &CommandMeta,
            _: ImportRunId,
            kind: ImportStepKind,
            expected_version: Option<i32>,
        ) -> AppResult<ImportStep> {
            self.steps
                .lock()
                .expect("lock")
                .push((meta.clone(), kind, expected_version));
            Ok(step(kind))
        }

        async fn run_step(&self, _: ImportStepId) -> AppResult<ImportStep> {
            match self.run_error.lock().expect("lock").take() {
                Some(error) => Err(error),
                None => Ok(step(ImportStepKind::Draft)),
            }
        }

        async fn fail_step(&self, _: ImportStepId, error: &StepError) -> AppResult<ImportStep> {
            *self.failed.lock().expect("lock") = Some(error.clone());
            Ok(step(ImportStepKind::Draft))
        }

        async fn get_step(
            &self,
            org: OrganizationId,
            run: ImportRunId,
            id: ImportStepId,
        ) -> AppResult<Option<ImportStep>> {
            *self.asked.lock().expect("lock") = Some((org, run, Some(id)));
            Ok(None)
        }

        async fn list_steps(
            &self,
            org: OrganizationId,
            run: ImportRunId,
            _: Page,
        ) -> AppResult<Paged<ImportStep>> {
            *self.asked.lock().expect("lock") = Some((org, run, None));
            Ok(Paged {
                items: Vec::new(),
                next_cursor: None,
            })
        }

        async fn parse_run(
            &self,
            meta: &CommandMeta,
            _: ImportRunId,
            expected_version: i32,
        ) -> AppResult<ImportRun> {
            *self.parsed.lock().expect("lock") = Some((meta.clone(), expected_version));
            Ok(staged_run(ImportRunStatus::Parsed))
        }

        async fn list_rows(
            &self,
            _: OrganizationId,
            _: ImportRunId,
            page: RowPage,
        ) -> AppResult<Option<ImportRows>> {
            *self.rows_asked.lock().expect("lock") = Some(page);
            Ok(Some(ImportRows {
                items: Vec::new(),
                next_after: None,
            }))
        }
    }

    fn with(permissions: &[Permission]) -> Principal {
        Principal::for_tests(Access::new(
            permissions.iter().copied(),
            BranchScope::Only(BTreeSet::new()),
        ))
    }

    #[tokio::test]
    async fn staging_needs_the_stage_permission_and_a_readable_file() {
        let store = FakeStore::default();
        let others = with(&[
            Permission::CatalogueDraft,
            Permission::CatalogueApprove,
            Permission::ImportApprove,
            Permission::ImportCommit,
        ]);
        let refused = stage_catalogue_list(&store, &others, None, "list.csv", b"Name\nx\n").await;
        assert!(
            matches!(refused, Err(AppError::Forbidden(_))),
            "{refused:?}"
        );
        assert!(store.staged.lock().expect("lock").is_none());

        let maker = with(&[Permission::ImportStage]);
        let unreadable = stage_catalogue_list(&store, &maker, None, "list.csv", b"").await;
        assert!(matches!(unreadable, Err(AppError::Validation(_))));
        assert!(
            store.staged.lock().expect("lock").is_none(),
            "nothing is staged"
        );

        let staged = stage_catalogue_list(
            &store,
            &maker,
            Some("req-1".into()),
            "list.csv",
            b"Name\nx\n",
        )
        .await
        .expect("staged");
        assert_eq!(staged.run.kind, ImportKind::CatalogueList);
        let (meta, run) = store.staged.lock().expect("lock").clone().expect("stored");
        assert_eq!(meta.organization_id, maker.organization_id());
        assert_eq!(meta.actor, maker.actor());
        assert_eq!(meta.request_id.as_deref(), Some("req-1"));
        assert!(
            meta.idempotency.is_none(),
            "the file hash is the deduplication"
        );
        assert_eq!(run.kind, ImportKind::CatalogueList);
        assert_eq!(run.rows.len(), 1);
    }

    #[tokio::test]
    async fn reading_runs_needs_the_stage_permission() {
        let store = FakeStore::default();
        let reader = with(&[Permission::CatalogueRead, Permission::ImportApprove]);
        let id = ImportRunId::new();
        assert!(matches!(
            get_run(&store, &reader, id).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            list_runs(&store, &reader, Page::new(None, None).expect("page")).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            list_rows(&store, &reader, id, None, None, None).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            list_form_mappings(&store, &reader, &[], Page::new(None, None).expect("page")).await,
            Err(AppError::Forbidden(_))
        ));

        let maker = with(&[Permission::ImportStage]);
        assert_eq!(
            get_run(&store, &maker, id).await,
            Err(AppError::NotFound("import run"))
        );
        assert!(
            list_runs(&store, &maker, Page::new(None, None).expect("page"))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn row_pages_are_bounded_and_filter_by_reason() {
        let store = FakeStore::default();
        let maker = with(&[Permission::ImportStage]);
        let id = ImportRunId::new();
        list_rows(&store, &maker, id, None, Some(40), Some("form_unmapped"))
            .await
            .expect("page");
        assert_eq!(
            *store.rows_asked.lock().expect("lock"),
            Some(RowPage {
                limit: Page::DEFAULT_LIMIT,
                after: Some(40),
                reason: Some(ReviewReason::FormUnmapped),
            })
        );
        for limit in [0, Page::MAX_LIMIT + 1] {
            assert!(matches!(
                list_rows(&store, &maker, id, Some(limit), None, None).await,
                Err(AppError::Validation(_))
            ));
        }
        assert!(matches!(
            list_rows(&store, &maker, id, None, Some(-1), None).await,
            Err(AppError::Validation(_))
        ));
        assert_eq!(
            list_rows(&store, &maker, id, None, None, Some("nonsense")).await,
            Err(AppError::field("reason", "is not a review reason code"))
        );
    }

    fn key() -> IdempotencyKey {
        IdempotencyKey {
            key: "k".into(),
            request_hash: "h".into(),
        }
    }

    #[tokio::test]
    async fn makers_propose_and_approvers_review_mappings() {
        let store = FakeStore::default();
        let maker = with(&[Permission::ImportStage]);
        let approver = with(&[Permission::ImportApprove]);
        let device = input("Gloves", "device", None);

        assert!(matches!(
            propose_form_mapping(&store, &approver, None, key(), &device).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            propose_form_mapping(&store, &maker, None, key(), &input("", "device", None)).await,
            Err(AppError::Validation(_))
        ));
        assert!(store.proposed.lock().expect("lock").is_none());
        propose_form_mapping(&store, &maker, None, key(), &device)
            .await
            .expect("proposed");
        let (meta, new) = store
            .proposed
            .lock()
            .expect("lock")
            .clone()
            .expect("stored");
        assert_eq!(meta.idempotency, Some(key()));
        assert_eq!(meta.actor, maker.actor());
        assert_eq!(new.wording_key, "gloves");

        let id = FormMappingId::new();
        assert!(matches!(
            review_form_mapping(&store, &maker, None, id, 1, FormMappingAction::Approve).await,
            Err(AppError::Forbidden(_))
        ));
        review_form_mapping(&store, &approver, None, id, 3, FormMappingAction::Retire)
            .await
            .expect("reviewed");
        let (meta, version, action) = store
            .reviewed
            .lock()
            .expect("lock")
            .clone()
            .expect("stored");
        assert_eq!(meta.actor, approver.actor());
        assert_eq!((version, action), (3, FormMappingAction::Retire));

        list_form_mappings(&store, &maker, &[], Page::new(None, None).expect("page"))
            .await
            .expect("listed");
        assert_eq!(
            store.listed.lock().expect("lock").clone(),
            Some(FormMappingStatus::ALL.to_vec()),
            "no filter lists every status"
        );
    }

    #[tokio::test]
    async fn parsing_needs_the_stage_permission() {
        let store = FakeStore::default();
        let approver = with(&[Permission::ImportApprove, Permission::CatalogueApprove]);
        let id = ImportRunId::new();
        assert!(matches!(
            parse_catalogue_list(&store, &approver, None, id, 1).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(store.parsed.lock().expect("lock").is_none());
        let maker = with(&[Permission::ImportStage]);
        parse_catalogue_list(&store, &maker, Some("r".into()), id, 2)
            .await
            .expect("parsed");
        let (meta, version) = store.parsed.lock().expect("lock").clone().expect("stored");
        assert_eq!(version, 2);
        assert_eq!(meta.request_id.as_deref(), Some("r"));
    }

    #[tokio::test]
    async fn manufacturer_lists_are_staged_like_product_lists() {
        let store = FakeStore::default();
        let reader = with(&[Permission::CatalogueDraft]);
        assert!(matches!(
            stage_manufacturer_list(&store, &reader, None, "m.csv", b"Code,Name\nM1,X\n").await,
            Err(AppError::Forbidden(_))
        ));
        let maker = with(&[Permission::ImportStage]);
        stage_manufacturer_list(&store, &maker, None, "m.csv", b"Code,Name\nM1,X\n")
            .await
            .expect("staged");
        let (_, run) = store.staged.lock().expect("lock").clone().expect("stored");
        assert_eq!(run.kind, ImportKind::ManufacturerList);
    }

    #[tokio::test]
    async fn drafting_is_asked_for_with_the_stage_and_draft_permissions() {
        let store = FakeStore::default();
        let id = ImportRunId::new();
        for only in [Permission::ImportStage, Permission::CatalogueDraft] {
            assert!(matches!(
                request_draft(&store, &with(&[only]), None, id, 1).await,
                Err(AppError::Forbidden(_))
            ));
        }
        assert!(store.steps.lock().expect("lock").is_empty());
        let maker = with(&[Permission::ImportStage, Permission::CatalogueDraft]);
        let asked = request_draft(&store, &maker, Some("r".into()), id, 4)
            .await
            .expect("asked");
        assert_eq!(asked.step, ImportStepKind::Draft);
        let steps = store.steps.lock().expect("lock").clone();
        let (meta, kind, version) = &steps[0];
        assert_eq!((*kind, *version), (ImportStepKind::Draft, Some(4)));
        assert_eq!(meta.actor, maker.actor());
        assert_eq!(meta.request_id.as_deref(), Some("r"));
    }

    #[tokio::test]
    async fn the_maker_asks_to_submit_and_a_second_person_to_approve() {
        let store = FakeStore::default();
        let id = ImportRunId::new();
        for only in [Permission::ImportStage, Permission::CatalogueDraft] {
            assert!(matches!(
                request_batch(&store, &with(&[only]), None, None, id, BatchAction::Submit).await,
                Err(AppError::Forbidden(_))
            ));
        }
        for only in [Permission::ImportApprove, Permission::CatalogueApprove] {
            assert!(matches!(
                request_batch(&store, &with(&[only]), None, None, id, BatchAction::Approve).await,
                Err(AppError::Forbidden(_))
            ));
        }
        assert!(store.steps.lock().expect("lock").is_empty());

        let maker = with(&[Permission::ImportStage, Permission::CatalogueDraft]);
        request_batch(&store, &maker, None, Some(key()), id, BatchAction::Submit)
            .await
            .expect("submit asked");
        let checker = with(&[Permission::ImportApprove, Permission::CatalogueApprove]);
        request_batch(&store, &checker, None, None, id, BatchAction::Approve)
            .await
            .expect("approve asked");
        let steps = store.steps.lock().expect("lock").clone();
        assert_eq!(
            steps.iter().map(|s| (s.1, s.2)).collect::<Vec<_>>(),
            [
                (ImportStepKind::Submit, None),
                (ImportStepKind::Approve, None)
            ]
        );
        assert_eq!(steps[0].0.idempotency, Some(key()));
        assert_eq!(steps[1].0.actor, checker.actor());
    }

    #[tokio::test]
    async fn steps_are_read_by_import_staff_of_the_organization() {
        let store = FakeStore::default();
        let (run, id) = (ImportRunId::new(), ImportStepId::new());
        let page = Page::new(None, None).expect("page");
        let approver = with(&[Permission::ImportApprove, Permission::CatalogueApprove]);
        assert!(matches!(
            get_step(&store, &approver, run, id).await,
            Err(AppError::Forbidden(_))
        ));
        assert!(matches!(
            list_steps(&store, &approver, run, page).await,
            Err(AppError::Forbidden(_))
        ));
        let maker = with(&[Permission::ImportStage]);
        assert_eq!(
            get_step(&store, &maker, run, id).await,
            Err(AppError::NotFound("import step"))
        );
        assert_eq!(
            *store.asked.lock().expect("lock"),
            Some((maker.organization_id(), run, Some(id)))
        );
        list_steps(&store, &maker, run, page).await.expect("listed");
        assert_eq!(
            *store.asked.lock().expect("lock"),
            Some((maker.organization_id(), run, None))
        );
    }

    #[test]
    fn a_refused_step_keeps_the_code_a_request_would_have_had() {
        let code = |e: AppError| step_error(&e).map(|s| s.code);
        assert_eq!(code(AppError::internal("db")), None, "retried, not kept");
        assert_eq!(
            code(AppError::VersionConflict).as_deref(),
            Some("VERSION_CONFLICT")
        );
        assert_eq!(
            code(AppError::InvalidState("x".into())).as_deref(),
            Some("INVALID_STATE")
        );
        assert_eq!(
            code(AppError::SelfApproval).as_deref(),
            Some("SELF_APPROVAL")
        );
        assert_eq!(
            code(AppError::Precondition {
                code: "DUPLICATE_UNRESOLVED",
                message: "m".into()
            })
            .as_deref(),
            Some("DUPLICATE_UNRESOLVED")
        );
        assert_eq!(
            code(AppError::NotFound("import run")).as_deref(),
            Some("NOT_FOUND")
        );
        assert_eq!(
            code(AppError::Forbidden("f".into())).as_deref(),
            Some("FORBIDDEN")
        );
        assert_eq!(
            code(AppError::field("f", "m")).as_deref(),
            Some("VALIDATION_FAILED")
        );
        assert_eq!(
            code(AppError::IdempotencyConflict).as_deref(),
            Some("IDEMPOTENCY_CONFLICT")
        );
        assert_eq!(
            code(AppError::Duplicate {
                code: "DUPLICATE_CODE",
                message: "m".into()
            })
            .as_deref(),
            Some("DUPLICATE_CODE")
        );
        let refused =
            step_error(&AppError::InvalidState("drafts were already made".into())).expect("kept");
        assert_eq!(refused.message, "drafts were already made");
    }

    fn job(payload: serde_json::Value, attempts: u32) -> ClaimedJob {
        ClaimedJob {
            id: medina_domain::shared::ids::JobId::new(),
            kind: IMPORT_STEP_JOB.into(),
            payload,
            payload_version: 1,
            attempts,
            max_attempts: 3,
        }
    }

    #[tokio::test]
    async fn the_handler_runs_the_step_and_retries_only_internal_failures() {
        use medina_domain::platform::jobs::FailureKind;

        let handler = ImportStepHandler::new(FakeStore::default());
        assert_eq!(handler.kind(), "imports.run_step");
        let payload = serde_json::json!({"step_id": ImportStepId::new()});
        assert_eq!(handler.handle(&job(payload.clone(), 1)).await, Ok(()));

        let failure = handler
            .handle(&job(serde_json::json!({}), 1))
            .await
            .expect_err("no step");
        assert_eq!(failure.kind, FailureKind::Permanent);

        *handler.store.run_error.lock().expect("lock") = Some(AppError::NotFound("import step"));
        let failure = handler
            .handle(&job(payload.clone(), 1))
            .await
            .expect_err("missing");
        assert_eq!(failure.kind, FailureKind::Permanent);

        *handler.store.run_error.lock().expect("lock") = Some(AppError::internal("db down"));
        let failure = handler
            .handle(&job(payload.clone(), 2))
            .await
            .expect_err("retried");
        assert_eq!(failure.kind, FailureKind::Transient);
        assert!(
            handler.store.failed.lock().expect("lock").is_none(),
            "attempts left: the step stays queued"
        );

        *handler.store.run_error.lock().expect("lock") = Some(AppError::internal("db down"));
        let failure = handler
            .handle(&job(payload, 3))
            .await
            .expect_err("last attempt");
        assert_eq!(failure.kind, FailureKind::Transient);
        assert_eq!(
            handler
                .store
                .failed
                .lock()
                .expect("lock")
                .as_ref()
                .map(|e| e.code.as_str()),
            Some("INTERNAL"),
            "the last attempt frees the run"
        );
    }
}
