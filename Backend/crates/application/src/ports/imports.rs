//! Persistence contract for staged import files (increment 2d.R2, ADR 0011).
//!
//! A staged run keeps the file's raw rows exactly as read. Nothing here touches the
//! catalogue or stock: parsing (2d.R3) and drafting (2d.R4) build on these rows.

use std::fmt;

use std::collections::BTreeMap;

use medina_domain::catalogue::lifecycle::{CatalogueEntity, ReviewAction};
use medina_domain::catalogue::list_import::{Candidate, MappedForm, ReviewReason};
use medina_domain::shared::ids::{
    FormMappingId, ImportRunId, ImportStepId, OrganizationId, UserId,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

/// What a file is expected to hold. Each kind has its own parser and review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportKind {
    /// The client's product list: names, generics, strengths, dosage forms (ADR 0011).
    CatalogueList,
    /// The legacy manufacturer list: code and name per row (2d.R4a).
    ManufacturerList,
    /// The product template a client fills in: product, pack and main supplier per row.
    ProductTemplate,
}

impl ImportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportKind::CatalogueList => "catalogue_list",
            ImportKind::ManufacturerList => "manufacturer_list",
            ImportKind::ProductTemplate => "product_template",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "catalogue_list" => Some(ImportKind::CatalogueList),
            "manufacturer_list" => Some(ImportKind::ManufacturerList),
            "product_template" => Some(ImportKind::ProductTemplate),
            _ => None,
        }
    }
}

impl fmt::Display for ImportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where a run is. It only moves forward (the database refuses going back).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportRunStatus {
    /// Raw rows kept; nothing parsed yet.
    Staged,
    /// Every row has a parsed candidate or a review reason (2d.R3).
    Parsed,
    /// Clean rows became catalogue drafts (2d.R4).
    Drafted,
}

impl ImportRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportRunStatus::Staged => "staged",
            ImportRunStatus::Parsed => "parsed",
            ImportRunStatus::Drafted => "drafted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "staged" => Some(ImportRunStatus::Staged),
            "parsed" => Some(ImportRunStatus::Parsed),
            "drafted" => Some(ImportRunStatus::Drafted),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRun {
    pub id: ImportRunId,
    pub kind: ImportKind,
    pub file_name: String,
    /// SHA-256 of the file as uploaded (hex). One run per file, kind and organization.
    pub sha256: String,
    pub size_bytes: i64,
    pub header: Vec<String>,
    pub row_count: i32,
    pub status: ImportRunStatus,
    pub version: i32,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Counts from the latest parse; absent until parsed.
    pub parse_summary: Option<ParseSummary>,
    /// Counts from drafting; absent until drafted.
    pub draft_summary: Option<DraftSummary>,
}

/// A step taken at once over every record a run drafted (2d.R4c).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchAction {
    /// The maker sends the run's drafts for review.
    Submit,
    /// A second person approves the run's records under review.
    Approve,
}

impl BatchAction {
    pub fn as_str(self) -> &'static str {
        match self {
            BatchAction::Submit => "submit",
            BatchAction::Approve => "approve",
        }
    }

    /// The review step taken on each record.
    pub fn review_action(self) -> ReviewAction {
        match self {
            BatchAction::Submit => ReviewAction::Submit,
            BatchAction::Approve => ReviewAction::Approve,
        }
    }
}

impl fmt::Display for BatchAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A long step over a run, run in the background by the worker (2d.R7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStepKind {
    /// Draft catalogue records from a parsed run.
    Draft,
    /// Submit every draft the run made ([`BatchAction::Submit`]).
    Submit,
    /// Approve every record the run drafted that is under review ([`BatchAction::Approve`]).
    Approve,
    /// Link a product template's approved stock items to their main suppliers.
    Link,
}

impl ImportStepKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportStepKind::Draft => "draft",
            ImportStepKind::Submit => "submit",
            ImportStepKind::Approve => "approve",
            ImportStepKind::Link => "link",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Draft, Self::Submit, Self::Approve, Self::Link]
            .into_iter()
            .find(|k| k.as_str() == value)
    }

    /// The batch action a review step takes; `None` for drafting and linking.
    pub fn batch(self) -> Option<BatchAction> {
        match self {
            ImportStepKind::Draft | ImportStepKind::Link => None,
            ImportStepKind::Submit => Some(BatchAction::Submit),
            ImportStepKind::Approve => Some(BatchAction::Approve),
        }
    }
}

impl fmt::Display for ImportStepKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Queued until the worker has run it; then done or failed, for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStepStatus {
    Queued,
    Done,
    Failed,
}

impl ImportStepStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportStepStatus::Queued => "queued",
            ImportStepStatus::Done => "done",
            ImportStepStatus::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        [Self::Queued, Self::Done, Self::Failed]
            .into_iter()
            .find(|k| k.as_str() == value)
    }
}

/// Why a step failed: the error the request would have answered with, had it run then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepError {
    pub code: String,
    pub message: String,
}

/// A long step someone asked for, and what came of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportStep {
    pub id: ImportStepId,
    pub run_id: ImportRunId,
    pub step: ImportStepKind,
    pub status: ImportStepStatus,
    pub requested_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// When done: the [`DraftSummary`] of a draft step, the [`BatchReview`] of a batch, the
    /// [`LinkSummary`] of a link step.
    pub result: Option<serde_json::Value>,
    pub error: Option<StepError>,
}

/// A record a batch step left as it was, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub entity: CatalogueEntity,
    pub record_id: uuid::Uuid,
    /// Stable code: `DUPLICATE_UNRESOLVED`, `INCOMPLETE_RECORD` (a record it depends on
    /// is not approved), `SELF_APPROVAL` or `INVALID_STATE` (not in the status the step
    /// needs).
    pub code: String,
    pub message: String,
}

/// What a batch step did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchReview {
    pub run_id: ImportRunId,
    pub action: BatchAction,
    /// Records the step was taken on, by kind.
    pub reviewed: BTreeMap<String, i64>,
    /// Records already past the step (submitted or approved by an earlier batch or by
    /// hand), left alone.
    pub already: i64,
    /// Records left as they were, in the order they were tried.
    pub left_out: Vec<LeftOut>,
}

/// A row whose stock item was not linked to its supplier, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotLinked {
    pub row_number: i32,
    /// File line of the row.
    pub line: i32,
    /// The item's code in the file.
    pub code: String,
    /// The supplier as the row names it.
    pub supplier: String,
    /// Stable code: `SUPPLIER_NOT_FOUND`, `SUPPLIER_AMBIGUOUS` (several have the name),
    /// `SUPPLIER_INACTIVE`, `UNVERIFIED_SKU` (the stock item is not approved) or
    /// `INVALID_UOM` (it has no approved unit to buy in).
    pub reason: String,
    pub message: String,
}

/// What linking a run's stock items to their suppliers did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSummary {
    pub run_id: ImportRunId,
    pub linked: i64,
    /// The supplier already had the item.
    pub already: i64,
    /// Rows that name no supplier.
    pub without_supplier: i64,
    /// Rows left as they were, in file order.
    pub not_linked: Vec<NotLinked>,
}

/// What drafting a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftSummary {
    /// Rows whose record (the manufacturer, the product, or a template row's stock item) is
    /// a new draft, waiting for
    /// submission and a second person's approval.
    pub drafted: i64,
    /// Rows whose record was already in the catalogue (same legacy code imported before,
    /// same name, or same identity), linked instead of drafted again.
    pub linked: i64,
    /// Rows left in review: no candidate.
    pub in_review: i64,
    /// New drafts by kind (`ingredient`, `formulation`, `product`, `manufacturer`, `brand`,
    /// `sku`, `sku_uom`), counting everything a row needed.
    #[serde(default)]
    pub created: BTreeMap<String, i64>,
}

/// What the latest parse of a run found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseSummary {
    pub candidates: i64,
    pub in_review: i64,
    /// Rows per review reason code (a row may have several reasons).
    pub reasons: BTreeMap<String, i64>,
    /// Dosage-form wordings with no approved mapping, most rows first: what to map next.
    pub unmapped_forms: Vec<UnmappedForm>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnmappedForm {
    /// As first seen in the file.
    pub wording: String,
    pub rows: i64,
}

/// One row's parse: a candidate, or the reasons a person must look at it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowResult {
    pub candidate: Option<Candidate>,
    pub reasons: Vec<ReviewReason>,
}

/// A staged row with its latest parse, if any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedRow {
    pub row_number: i32,
    pub line: i32,
    pub cells: Vec<String>,
    pub result: Option<RowResult>,
}

/// One record of the file after the header, as read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRow {
    /// 1 is the first record after the header.
    pub row_number: i32,
    /// File line the record starts on.
    pub line: i32,
    pub cells: Vec<String>,
}

/// A file read and checked by `imports::read_csv` or `imports::read_template`, ready to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImportRun {
    pub kind: ImportKind,
    pub file_name: String,
    pub sha256: String,
    pub size_bytes: i64,
    pub header: Vec<String>,
    pub rows: Vec<ImportRow>,
}

/// The run for a file, and whether this call staged it (`false`: the same file was staged
/// before, and nothing was written).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staged {
    pub run: ImportRun,
    pub created: bool,
}

/// Rows of one run in file order, after `after` (a row number); with `reason`, only rows
/// whose latest parse gave that reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPage {
    pub limit: u32,
    pub after: Option<i32>,
    pub reason: Option<ReviewReason>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRows {
    pub items: Vec<StagedRow>,
    /// Row number to pass as `after` for the next page; absent on the last page.
    pub next_after: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormMappingStatus {
    Proposed,
    Approved,
    Retired,
}

impl FormMappingStatus {
    pub const ALL: &'static [FormMappingStatus] = &[
        FormMappingStatus::Proposed,
        FormMappingStatus::Approved,
        FormMappingStatus::Retired,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            FormMappingStatus::Proposed => "proposed",
            FormMappingStatus::Approved => "approved",
            FormMappingStatus::Retired => "retired",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|s| s.as_str() == value)
    }
}

impl fmt::Display for FormMappingStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What one dosage-form wording means, as proposed by one person and approved by another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FormMapping {
    pub id: FormMappingId,
    pub wording: String,
    pub wording_key: String,
    pub form: MappedForm,
    pub status: FormMappingStatus,
    pub version: i32,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub approved_by: Option<UserId>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFormMapping {
    pub wording: String,
    pub wording_key: String,
    pub form: MappedForm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormMappingAction {
    Approve,
    Retire,
}

pub trait ImportStore: Send + Sync {
    /// In one transaction: keeps the run and all its rows, with audit event
    /// `imports.run.staged`. If the organization already staged a file of this kind with
    /// the same SHA-256, returns that run with `created: false` and writes nothing (two
    /// callers racing on one file get one run). `meta.actor` must be a user.
    fn stage(
        &self,
        meta: &CommandMeta,
        run: &NewImportRun,
    ) -> impl Future<Output = AppResult<Staged>> + Send;

    fn get_run(
        &self,
        organization: OrganizationId,
        run: ImportRunId,
    ) -> impl Future<Output = AppResult<Option<ImportRun>>> + Send;

    /// Runs newest first.
    fn list_runs(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<ImportRun>>> + Send;

    /// Proposes a mapping (idempotent by `meta.idempotency`). A wording with a mapping that
    /// is not retired is `Duplicate` (`FORM_MAPPING_EXISTS`).
    fn propose_form_mapping(
        &self,
        meta: &CommandMeta,
        mapping: &NewFormMapping,
    ) -> impl Future<Output = AppResult<FormMapping>> + Send;

    /// Locks the mapping (`NotFound`, `VersionConflict`) and applies
    /// `imports::decide_mapping_review` before writing.
    fn review_form_mapping(
        &self,
        meta: &CommandMeta,
        mapping: FormMappingId,
        expected_version: i32,
        action: FormMappingAction,
    ) -> impl Future<Output = AppResult<FormMapping>> + Send;

    /// Mappings with a status in `statuses`, oldest first.
    fn list_form_mappings(
        &self,
        organization: OrganizationId,
        statuses: &[FormMappingStatus],
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<FormMapping>>> + Send;

    /// Locks the run (`NotFound`, `VersionConflict`), applies `imports::decide_parse`, reads
    /// the approved mappings and every row, and applies `imports::parse_rows`. Replaces the
    /// run's row results, stores the summary, sets status `parsed` and writes audit event
    /// `imports.run.parsed`, in one transaction.
    fn parse_run(
        &self,
        meta: &CommandMeta,
        run: ImportRunId,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<ImportRun>> + Send;

    /// Asks for a long step over a run, in one transaction: claims `meta.idempotency` (a
    /// repeat returns the same step, as it is now), locks the run (`NotFound`), checks it
    /// is ready (a draft needs `expected_version` and `imports::decide_draft`; a batch
    /// `imports::decide_batch`; a link `imports::decide_link`), refuses while another step of
    /// the run is queued
    /// (`STEP_IN_PROGRESS`), keeps the step with `meta`'s person, session and request ID,
    /// enqueues job [`IMPORT_STEP_JOB`](crate::imports::IMPORT_STEP_JOB) for it and writes
    /// audit event `imports.run.<step>_requested`.
    fn request_step(
        &self,
        meta: &CommandMeta,
        run: ImportRunId,
        step: ImportStepKind,
        expected_version: Option<i32>,
    ) -> impl Future<Output = AppResult<ImportStep>> + Send;

    /// Runs a queued step as the person who asked for it, and records the outcome with it,
    /// in one transaction; a step already finished is returned as it is (jobs run at least
    /// once).
    ///
    /// Drafting locks the run, checks the version and `decide_draft` again, then for each
    /// candidate row, in file order: links the record already known by the row's legacy
    /// code, else the record with the same name, else drafts a new record through the
    /// catalogue's own rules (duplicate flags and audit included), and records which record
    /// the row became. It sets the run `drafted` with its summary and writes audit event
    /// `imports.run.drafted`.
    ///
    /// A batch takes its action on every record the run drafted (not those it linked) and
    /// not already past it (`already`), one at a time through the catalogue's own review
    /// (rules, review row and audit event per record), in dependency order: manufacturers,
    /// brands, ingredients, formulations, products, SKUs, units. A record the step cannot be
    /// taken on (see
    /// [`left_out_code`](crate::imports::left_out_code)) is left as it was and listed. It
    /// writes audit event `imports.run.<action>ed` with the counts.
    ///
    /// Linking takes each row of a product template that names a supplier: the active
    /// supplier with that name (`name_key`) gets the row's stock item in the unit it is sold
    /// by, preferred unless another supplier is, with the same rules and audit event as
    /// adding it by hand. A link that is already there, in use or stopped by a person, is
    /// left alone. Rows it cannot link are listed. It writes audit event
    /// `imports.run.linked` with the counts, and may be asked for again.
    ///
    /// A finished step queues the one [`next_step`](crate::imports::next_step) names, in the
    /// same transaction. Submitting is asked for as whoever drafted. Linking is asked for as
    /// whoever drafted, or else whoever approved, if they may keep suppliers now; when
    /// neither may, nobody is asked and someone who may links by hand.
    ///
    /// When the step is refused (any error but `Internal`), its work is undone and the step
    /// is kept `failed` with the error; an `Internal` error undoes everything and is
    /// returned, for the job to retry.
    fn run_step(&self, step: ImportStepId) -> impl Future<Output = AppResult<ImportStep>> + Send;

    /// Marks a step that is still queued `failed` with `error` (the job gave up on it).
    fn fail_step(
        &self,
        step: ImportStepId,
        error: &StepError,
    ) -> impl Future<Output = AppResult<ImportStep>> + Send;

    /// `None` when the step is not of this run in the organization.
    fn get_step(
        &self,
        organization: OrganizationId,
        run: ImportRunId,
        step: ImportStepId,
    ) -> impl Future<Output = AppResult<Option<ImportStep>>> + Send;

    /// The run's steps, newest first (`NotFound` when the run is not in the organization).
    fn list_steps(
        &self,
        organization: OrganizationId,
        run: ImportRunId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<ImportStep>>> + Send;

    /// `None` when the run is not in the organization.
    fn list_rows(
        &self,
        organization: OrganizationId,
        run: ImportRunId,
        page: RowPage,
    ) -> impl Future<Output = AppResult<Option<ImportRows>>> + Send;
}
