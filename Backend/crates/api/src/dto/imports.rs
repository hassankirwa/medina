//! Import runs, their rows, dosage-form mappings, batch review and the queued steps that
//! draft and review (increment 2d, ADR 0011).

use std::collections::BTreeMap;

use medina_application::ports::imports::{
    BatchAction, BatchReview, DraftSummary, FormMapping, FormMappingStatus, ImportKind, ImportRows,
    ImportRun, ImportRunStatus, ImportStep, ImportStepKind, ImportStepStatus, LeftOut, LinkSummary,
    NotLinked, ParseSummary, StagedRow, StepError, UnmappedForm,
};
use medina_domain::catalogue::list_import::MappedForm;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// What a file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportKindDto {
    /// The client's product list: names, generics, strengths, dosage forms.
    CatalogueList,
    /// The legacy manufacturer list: code and name per row.
    ManufacturerList,
    /// The product template a client fills in: product, pack and main supplier per row.
    ProductTemplate,
}

impl From<ImportKindDto> for ImportKind {
    fn from(kind: ImportKindDto) -> Self {
        match kind {
            ImportKindDto::CatalogueList => ImportKind::CatalogueList,
            ImportKindDto::ManufacturerList => ImportKind::ManufacturerList,
            ImportKindDto::ProductTemplate => ImportKind::ProductTemplate,
        }
    }
}

impl From<ImportKind> for ImportKindDto {
    fn from(kind: ImportKind) -> Self {
        match kind {
            ImportKind::CatalogueList => ImportKindDto::CatalogueList,
            ImportKind::ManufacturerList => ImportKindDto::ManufacturerList,
            ImportKind::ProductTemplate => ImportKindDto::ProductTemplate,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportRunStatusDto {
    /// Raw rows kept; nothing parsed yet.
    Staged,
    /// Every row has a candidate or review reasons; may be parsed again.
    Parsed,
    /// Clean rows became catalogue drafts; the parse is fixed.
    Drafted,
}

impl From<ImportRunStatus> for ImportRunStatusDto {
    fn from(status: ImportRunStatus) -> Self {
        match status {
            ImportRunStatus::Staged => ImportRunStatusDto::Staged,
            ImportRunStatus::Parsed => ImportRunStatusDto::Parsed,
            ImportRunStatus::Drafted => ImportRunStatusDto::Drafted,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct UnmappedFormDto {
    /// As first seen in the file.
    pub wording: String,
    pub rows: i64,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ParseSummaryDto {
    pub candidates: i64,
    pub in_review: i64,
    /// Rows per review reason code (a row may have several).
    pub reasons: BTreeMap<String, i64>,
    /// Dosage-form wordings with no approved mapping, most rows first: what to map next.
    pub unmapped_forms: Vec<UnmappedFormDto>,
}

impl From<ParseSummary> for ParseSummaryDto {
    fn from(s: ParseSummary) -> Self {
        Self {
            candidates: s.candidates,
            in_review: s.in_review,
            reasons: s.reasons,
            unmapped_forms: s
                .unmapped_forms
                .into_iter()
                .map(|UnmappedForm { wording, rows }| UnmappedFormDto { wording, rows })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DraftSummaryDto {
    /// Rows whose own record (manufacturer, product or stock item) is a new draft.
    pub drafted: i64,
    /// Rows whose record was already in the catalogue, linked instead.
    pub linked: i64,
    /// Rows left in review.
    pub in_review: i64,
    /// New drafts by kind, everything a row needed included.
    pub created: BTreeMap<String, i64>,
}

impl From<DraftSummary> for DraftSummaryDto {
    fn from(s: DraftSummary) -> Self {
        Self {
            drafted: s.drafted,
            linked: s.linked,
            in_review: s.in_review,
            created: s.created,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ImportRunDto {
    pub id: Uuid,
    pub kind: ImportKindDto,
    pub file_name: String,
    /// SHA-256 of the file as uploaded (hex). One run per file, kind and organization.
    pub sha256: String,
    pub size_bytes: i64,
    pub header: Vec<String>,
    pub row_count: i32,
    pub status: ImportRunStatusDto,
    /// Send back as `expected_version` to parse or draft.
    pub version: i32,
    pub created_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Counts from the latest parse; absent until parsed.
    pub parse_summary: Option<ParseSummaryDto>,
    /// Counts from drafting; absent until drafted.
    pub draft_summary: Option<DraftSummaryDto>,
}

impl From<ImportRun> for ImportRunDto {
    fn from(r: ImportRun) -> Self {
        Self {
            id: r.id.as_uuid(),
            kind: r.kind.into(),
            file_name: r.file_name,
            sha256: r.sha256,
            size_bytes: r.size_bytes,
            header: r.header,
            row_count: r.row_count,
            status: r.status.into(),
            version: r.version,
            created_by: r.created_by.as_uuid(),
            created_at: r.created_at,
            parse_summary: r.parse_summary.map(Into::into),
            draft_summary: r.draft_summary.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ImportRunPage {
    pub items: Vec<ImportRunDto>,
    /// Pass as `after` for the next page; absent on the last page.
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ImportRowDto {
    /// 1 is the first record after the header.
    pub row_number: i32,
    /// File line the record starts on.
    pub line: i32,
    /// Cells as read, in header order.
    pub cells: Vec<String>,
    /// false until the run is parsed.
    pub parsed: bool,
    /// What the row was read as (`kind`: `medicine`, `device`, `other`, `manufacturer` or
    /// `item`), when it was read completely.
    #[schema(value_type = Option<Object>)]
    pub candidate: Option<serde_json::Value>,
    /// Why a person must look at the row, when it was not.
    pub reasons: Vec<String>,
}

impl ImportRowDto {
    fn from_row(row: StagedRow) -> Result<Self, serde_json::Error> {
        let (parsed, candidate, reasons) = match row.result {
            None => (false, None, Vec::new()),
            Some(result) => (
                true,
                result.candidate.map(serde_json::to_value).transpose()?,
                result
                    .reasons
                    .into_iter()
                    .map(|r| r.as_str().to_owned())
                    .collect(),
            ),
        };
        Ok(Self {
            row_number: row.row_number,
            line: row.line,
            cells: row.cells,
            parsed,
            candidate,
            reasons,
        })
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ImportRowPage {
    pub items: Vec<ImportRowDto>,
    /// Row number to pass as `after` for the next page; absent on the last page.
    pub next_after: Option<i32>,
}

impl TryFrom<ImportRows> for ImportRowPage {
    type Error = serde_json::Error;

    fn try_from(rows: ImportRows) -> Result<Self, Self::Error> {
        Ok(Self {
            items: rows
                .items
                .into_iter()
                .map(ImportRowDto::from_row)
                .collect::<Result<_, _>>()?,
            next_after: rows.next_after,
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FormMappingStatusDto {
    Proposed,
    Approved,
    Retired,
}

impl From<FormMappingStatusDto> for FormMappingStatus {
    fn from(s: FormMappingStatusDto) -> Self {
        match s {
            FormMappingStatusDto::Proposed => FormMappingStatus::Proposed,
            FormMappingStatusDto::Approved => FormMappingStatus::Approved,
            FormMappingStatusDto::Retired => FormMappingStatus::Retired,
        }
    }
}

impl From<FormMappingStatus> for FormMappingStatusDto {
    fn from(s: FormMappingStatus) -> Self {
        match s {
            FormMappingStatus::Proposed => FormMappingStatusDto::Proposed,
            FormMappingStatus::Approved => FormMappingStatusDto::Approved,
            FormMappingStatus::Retired => FormMappingStatusDto::Retired,
        }
    }
}

/// What rows with one dosage-form wording are.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct FormMappingRequest {
    /// The wording as it appears in the file; case, spaces and punctuation are ignored.
    #[schema(example = "TABLET")]
    pub wording: String,
    /// `medicine`, `device`, `other` or `review` (too vague: every such row needs a person).
    #[schema(example = "medicine")]
    pub outcome: String,
    /// Medicines only, e.g. `tablet`.
    pub dosage_form: Option<String>,
    /// Medicines only, e.g. `oral`.
    pub route: Option<String>,
    /// Medicines only: `immediate`, `modified`, `extended`, `delayed`…
    pub release_type: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FormMappingDto {
    pub id: Uuid,
    pub wording: String,
    /// The wording as compared: case, spaces and punctuation ignored.
    pub wording_key: String,
    /// `medicine`, `device`, `other` or `review`.
    pub outcome: String,
    pub dosage_form: Option<String>,
    pub route: Option<String>,
    pub release_type: Option<String>,
    pub status: FormMappingStatusDto,
    /// Send back as `expected_version` to approve or retire.
    pub version: i32,
    pub created_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub approved_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
}

impl From<FormMapping> for FormMappingDto {
    fn from(m: FormMapping) -> Self {
        let (outcome, dosage_form, route, release_type) = match m.form {
            MappedForm::Medicine {
                dosage_form,
                route,
                release_type,
            } => (
                "medicine",
                Some(dosage_form.as_str().to_owned()),
                Some(route.as_str().to_owned()),
                Some(release_type.as_str().to_owned()),
            ),
            MappedForm::Device => ("device", None, None, None),
            MappedForm::Other => ("other", None, None, None),
            MappedForm::Review => ("review", None, None, None),
        };
        Self {
            id: m.id.as_uuid(),
            wording: m.wording,
            wording_key: m.wording_key,
            outcome: outcome.to_owned(),
            dosage_form,
            route,
            release_type,
            status: m.status.into(),
            version: m.version,
            created_by: m.created_by.as_uuid(),
            created_at: m.created_at,
            approved_by: m.approved_by.map(|u| u.as_uuid()),
            approved_at: m.approved_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct FormMappingPage {
    pub items: Vec<FormMappingDto>,
    /// Pass as `after` for the next page; absent on the last page.
    pub next_cursor: Option<Uuid>,
}

/// The version you last read, for a step that changes a run or a mapping.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ExpectedVersion {
    pub expected_version: i32,
}

/// A record a batch step left as it was.
#[derive(Debug, Serialize, ToSchema)]
pub struct LeftOutDto {
    /// `manufacturer`, `ingredient`, `formulation` or `product`.
    pub entity: String,
    pub record_id: Uuid,
    /// `DUPLICATE_UNRESOLVED`, `INCOMPLETE_RECORD` (a record it depends on is not
    /// approved), `SELF_APPROVAL` or `INVALID_STATE`.
    pub code: String,
    pub message: String,
}

impl From<LeftOut> for LeftOutDto {
    fn from(l: LeftOut) -> Self {
        Self {
            entity: l.entity.as_str().to_owned(),
            record_id: l.record_id,
            code: l.code,
            message: l.message,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BatchReviewDto {
    pub run_id: Uuid,
    /// `submit` or `approve`.
    pub action: String,
    /// Records the step was taken on, by kind.
    pub reviewed: BTreeMap<String, i64>,
    /// Records already past the step, left alone.
    pub already: i64,
    /// Records left as they were, in the order tried; settle them and run the step again.
    pub left_out: Vec<LeftOutDto>,
}

impl From<BatchReview> for BatchReviewDto {
    fn from(b: BatchReview) -> Self {
        Self {
            run_id: b.run_id.as_uuid(),
            action: BatchAction::as_str(b.action).to_owned(),
            reviewed: b.reviewed,
            already: b.already,
            left_out: b.left_out.into_iter().map(Into::into).collect(),
        }
    }
}

/// A long step over a run, run in the background.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportStepKindDto {
    Draft,
    Submit,
    Approve,
    /// Link a product template's stock items to their main suppliers.
    Link,
}

impl From<ImportStepKind> for ImportStepKindDto {
    fn from(k: ImportStepKind) -> Self {
        match k {
            ImportStepKind::Draft => Self::Draft,
            ImportStepKind::Submit => Self::Submit,
            ImportStepKind::Approve => Self::Approve,
            ImportStepKind::Link => Self::Link,
        }
    }
}

/// `queued` until the worker has run the step; then `done` or `failed`, for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportStepStatusDto {
    Queued,
    Done,
    Failed,
}

impl From<ImportStepStatus> for ImportStepStatusDto {
    fn from(s: ImportStepStatus) -> Self {
        match s {
            ImportStepStatus::Queued => Self::Queued,
            ImportStepStatus::Done => Self::Done,
            ImportStepStatus::Failed => Self::Failed,
        }
    }
}

/// Why a step failed: the code and message the request would have had, had it run then.
#[derive(Debug, Serialize, ToSchema)]
pub struct StepErrorDto {
    /// As for any request: `VERSION_CONFLICT`, `INVALID_STATE`, `INTERNAL`…
    pub code: String,
    pub message: String,
}

impl From<StepError> for StepErrorDto {
    fn from(e: StepError) -> Self {
        Self {
            code: e.code,
            message: e.message,
        }
    }
}

/// A row whose stock item was not linked to its supplier.
#[derive(Debug, Serialize, ToSchema)]
pub struct NotLinkedDto {
    pub row_number: i32,
    /// File line of the row.
    pub line: i32,
    /// The item's code in the file.
    pub code: String,
    /// The supplier as the row names it.
    pub supplier: String,
    /// `SUPPLIER_NOT_FOUND`, `SUPPLIER_AMBIGUOUS`, `SUPPLIER_INACTIVE`, `UNVERIFIED_SKU` or
    /// `INVALID_UOM`.
    pub reason: String,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LinkSummaryDto {
    pub linked: i64,
    /// The supplier already had the item.
    pub already: i64,
    /// Rows that name no supplier.
    pub without_supplier: i64,
    /// Rows left as they were, in file order.
    pub not_linked: Vec<NotLinkedDto>,
}

impl From<LinkSummary> for LinkSummaryDto {
    fn from(s: LinkSummary) -> Self {
        Self {
            linked: s.linked,
            already: s.already,
            without_supplier: s.without_supplier,
            not_linked: s
                .not_linked
                .into_iter()
                .map(
                    |NotLinked {
                         row_number,
                         line,
                         code,
                         supplier,
                         reason,
                         message,
                     }| NotLinkedDto {
                        row_number,
                        line,
                        code,
                        supplier,
                        reason,
                        message,
                    },
                )
                .collect(),
        }
    }
}

/// A draft, submit, approve or link step: poll `GET /api/v1/imports/{run_id}/steps/{id}` until
/// it is no longer `queued`.
#[derive(Debug, Serialize, ToSchema)]
pub struct ImportStepDto {
    pub id: Uuid,
    pub run_id: Uuid,
    pub step: ImportStepKindDto,
    pub status: ImportStepStatusDto,
    /// The person who asked; the worker acted as them.
    pub requested_by: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub finished_at: Option<OffsetDateTime>,
    /// A done draft step's counts.
    pub draft_summary: Option<DraftSummaryDto>,
    /// A done submit or approve step's review.
    pub batch: Option<BatchReviewDto>,
    /// A done link step's counts.
    pub link_summary: Option<LinkSummaryDto>,
    /// A failed step's error.
    pub error: Option<StepErrorDto>,
}

impl ImportStepDto {
    /// Fails only if a stored result does not read back as its step's result.
    pub fn from_step(s: ImportStep) -> Result<Self, serde_json::Error> {
        let (mut draft_summary, mut batch, mut link_summary) = (None, None, None);
        if let Some(result) = s.result {
            match s.step {
                ImportStepKind::Draft => {
                    draft_summary = Some(serde_json::from_value::<DraftSummary>(result)?.into());
                }
                ImportStepKind::Submit | ImportStepKind::Approve => {
                    batch = Some(serde_json::from_value::<BatchReview>(result)?.into());
                }
                ImportStepKind::Link => {
                    link_summary = Some(serde_json::from_value::<LinkSummary>(result)?.into());
                }
            }
        }
        Ok(Self {
            id: s.id.as_uuid(),
            run_id: s.run_id.as_uuid(),
            step: s.step.into(),
            status: s.status.into(),
            requested_by: s.requested_by.as_uuid(),
            requested_at: s.requested_at,
            finished_at: s.finished_at,
            draft_summary,
            batch,
            link_summary,
            error: s.error.map(Into::into),
        })
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ImportStepPage {
    pub items: Vec<ImportStepDto>,
    /// Pass as `after` for the next page; absent on the last page.
    pub next_cursor: Option<Uuid>,
}
