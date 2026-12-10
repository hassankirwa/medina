//! Customer list import shapes (plan `sales-customers`, phase 1b).

use std::collections::BTreeMap;

use medina_application::ports::customer_import::{
    CustomerImportRow, CustomerImportRun, ImportColumn, ImportCounts, ImportRowStatus,
    ImportRunStatus, ImportRunSummary, RowOutcome,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::customers::DuplicateCandidateDto;

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CustomerImportStatusDto {
    /// Checked, not applied yet.
    Checked,
    Applied,
}

impl From<ImportRunStatus> for CustomerImportStatusDto {
    fn from(s: ImportRunStatus) -> Self {
        match s {
            ImportRunStatus::Checked => Self::Checked,
            ImportRunStatus::Applied => Self::Applied,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CustomerImportRowStatusDto {
    /// Creates a customer when applied.
    Ok,
    /// May be a customer already in Medina or an earlier row: created only when confirmed.
    Duplicate,
    /// Its legacy code is already a customer's: left out (updates are not imported).
    Existing,
    /// Fix the file: left out.
    Error,
}

impl From<ImportRowStatus> for CustomerImportRowStatusDto {
    fn from(s: ImportRowStatus) -> Self {
        match s {
            ImportRowStatus::Ok => Self::Ok,
            ImportRowStatus::Duplicate => Self::Duplicate,
            ImportRowStatus::Existing => Self::Existing,
            ImportRowStatus::Error => Self::Error,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerImportColumnDto {
    pub file_column: String,
    /// The field it was read as; null when ignored.
    pub field: Option<String>,
    pub sample: String,
}

impl From<ImportColumn> for CustomerImportColumnDto {
    fn from(c: ImportColumn) -> Self {
        Self {
            file_column: c.file_column,
            field: c.field,
            sample: c.sample,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerImportRowErrorDto {
    /// The column (`kra_pin`, `home_branch_code`, …).
    pub field: String,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ExistingCustomerDto {
    pub id: Uuid,
    #[schema(example = "CUS-00118")]
    pub code: String,
    pub name: String,
    pub legacy_code: String,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CustomerImportOutcomeKindDto {
    Created,
    Skipped,
}

/// What applying did with the row.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerImportOutcomeDto {
    pub kind: CustomerImportOutcomeKindDto,
    pub customer_id: Option<Uuid>,
    pub customer_code: Option<String>,
    /// Why it was skipped.
    pub reason: Option<String>,
}

impl From<RowOutcome> for CustomerImportOutcomeDto {
    fn from(o: RowOutcome) -> Self {
        match o {
            RowOutcome::Created { customer_id, code } => Self {
                kind: CustomerImportOutcomeKindDto::Created,
                customer_id: Some(customer_id.as_uuid()),
                customer_code: Some(code),
                reason: None,
            },
            RowOutcome::Skipped { reason } => Self {
                kind: CustomerImportOutcomeKindDto::Skipped,
                customer_id: None,
                customer_code: None,
                reason: Some(reason),
            },
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerImportRowDto {
    /// The row's number in the file (the header is row 1).
    pub row: u32,
    /// The values read, by field, as typed.
    pub values: BTreeMap<String, String>,
    pub status: CustomerImportRowStatusDto,
    pub errors: Vec<CustomerImportRowErrorDto>,
    pub notes: Vec<String>,
    pub candidates: Vec<DuplicateCandidateDto>,
    /// The earlier row of the file it may be.
    pub same_as_row: Option<u32>,
    pub existing: Option<ExistingCustomerDto>,
    /// Once applied.
    pub outcome: Option<CustomerImportOutcomeDto>,
}

impl From<CustomerImportRow> for CustomerImportRowDto {
    fn from(r: CustomerImportRow) -> Self {
        Self {
            row: r.row,
            values: r.values,
            status: r.status.into(),
            errors: r
                .errors
                .into_iter()
                .map(|e| CustomerImportRowErrorDto {
                    field: e.field,
                    message: e.message,
                })
                .collect(),
            notes: r.notes,
            candidates: r.candidates.into_iter().map(Into::into).collect(),
            same_as_row: r.same_as_row,
            existing: r.existing.map(|e| ExistingCustomerDto {
                id: e.id.as_uuid(),
                code: e.code,
                name: e.name,
                legacy_code: e.legacy_code,
            }),
            outcome: r.outcome.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerImportCountsDto {
    pub total: u32,
    pub ok: u32,
    pub duplicate: u32,
    pub existing: u32,
    pub error: u32,
    /// Once applied.
    pub created: Option<u32>,
    pub skipped: Option<u32>,
}

impl From<ImportCounts> for CustomerImportCountsDto {
    fn from(c: ImportCounts) -> Self {
        Self {
            total: c.total,
            ok: c.ok,
            duplicate: c.duplicate,
            existing: c.existing,
            error: c.error,
            created: c.created,
            skipped: c.skipped,
        }
    }
}

/// A customer list file as checked, with every row; applied or not.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerImportDto {
    pub id: Uuid,
    pub file_name: String,
    pub sheet: Option<String>,
    pub status: CustomerImportStatusDto,
    pub columns: Vec<CustomerImportColumnDto>,
    pub rows: Vec<CustomerImportRowDto>,
    pub counts: CustomerImportCountsDto,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
}

impl From<CustomerImportRun> for CustomerImportDto {
    fn from(r: CustomerImportRun) -> Self {
        Self {
            id: r.id.as_uuid(),
            file_name: r.file_name,
            sheet: r.sheet,
            status: r.status.into(),
            columns: r.columns.into_iter().map(Into::into).collect(),
            rows: r.rows.into_iter().map(Into::into).collect(),
            counts: r.counts.into(),
            checked_by_name: r.checked_by_name,
            checked_at: r.checked_at,
            applied_by_name: r.applied_by_name,
            applied_at: r.applied_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerImportSummaryDto {
    pub id: Uuid,
    pub file_name: String,
    pub status: CustomerImportStatusDto,
    pub counts: CustomerImportCountsDto,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
}

impl From<ImportRunSummary> for CustomerImportSummaryDto {
    fn from(r: ImportRunSummary) -> Self {
        Self {
            id: r.id.as_uuid(),
            file_name: r.file_name,
            status: r.status.into(),
            counts: r.counts.into(),
            checked_by_name: r.checked_by_name,
            checked_at: r.checked_at,
            applied_by_name: r.applied_by_name,
            applied_at: r.applied_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerImportPage {
    pub items: Vec<CustomerImportSummaryDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ApplyCustomerImportRequest {
    /// Row numbers of possible duplicates the person confirmed as different customers.
    #[serde(default)]
    pub confirm_rows: Vec<u32>,
}
