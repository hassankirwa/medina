//! Customer list import store (plan `sales-customers`, phase 1b): checked runs and their
//! application.

use std::collections::BTreeMap;

use medina_domain::shared::ids::{CustomerId, CustomerImportRunId, OrganizationId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;
use crate::ports::customers::{CustomerFields, DuplicateCandidate, DuplicateProbe};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportRunStatus {
    Checked,
    Applied,
}

impl ImportRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::Applied => "applied",
        }
    }
}

/// What a row came to when the file was checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportRowStatus {
    /// Creates a customer when applied.
    Ok,
    /// May be a customer already in Medina, or an earlier row of the file: created only when
    /// the person confirms it is a different customer.
    Duplicate,
    /// Its legacy code is already a customer's: left out (updates are not imported).
    Existing,
    /// Cannot be imported until the file is fixed.
    Error,
}

/// A field of a row that is wrong, named by its column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowError {
    pub field: String,
    pub message: String,
}

/// The customer that already has a row's legacy code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExistingCustomer {
    pub id: CustomerId,
    pub code: String,
    pub name: String,
    pub legacy_code: String,
}

/// What applying the run did with a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RowOutcome {
    Created {
        customer_id: CustomerId,
        code: String,
    },
    Skipped {
        reason: String,
    },
}

/// One data row of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomerImportRow {
    /// The row's number in the file, the header being row 1.
    pub row: u32,
    /// The values read, by field (`name`, `phone`, …), as typed.
    pub values: BTreeMap<String, String>,
    pub status: ImportRowStatus,
    pub errors: Vec<RowError>,
    /// What to know about the row (a default used, a credit limit kept for later).
    pub notes: Vec<String>,
    /// Customers already in Medina it may be.
    pub candidates: Vec<DuplicateCandidate>,
    /// The earlier row of the file it may be.
    pub same_as_row: Option<u32>,
    pub existing: Option<ExistingCustomer>,
    /// Set when the run is applied.
    pub outcome: Option<RowOutcome>,
}

/// A column of the file and the field it was read as (`None`: ignored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportColumn {
    pub file_column: String,
    pub field: Option<String>,
    /// The first data row's value.
    pub sample: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportCounts {
    pub total: u32,
    pub ok: u32,
    pub duplicate: u32,
    pub existing: u32,
    pub error: u32,
    /// Once applied.
    pub created: Option<u32>,
    pub skipped: Option<u32>,
}

impl ImportCounts {
    pub fn of(rows: &[CustomerImportRow]) -> Self {
        Self::of_statuses(rows.iter().map(|r| r.status))
    }

    pub fn of_statuses(rows: impl Iterator<Item = ImportRowStatus>) -> Self {
        let rows: Vec<ImportRowStatus> = rows.collect();
        let n = |s: ImportRowStatus| {
            u32::try_from(rows.iter().filter(|r| **r == s).count()).unwrap_or(u32::MAX)
        };
        Self {
            total: u32::try_from(rows.len()).unwrap_or(u32::MAX),
            ok: n(ImportRowStatus::Ok),
            duplicate: n(ImportRowStatus::Duplicate),
            existing: n(ImportRowStatus::Existing),
            error: n(ImportRowStatus::Error),
            created: None,
            skipped: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomerImportRun {
    pub id: CustomerImportRunId,
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub status: ImportRunStatus,
    pub columns: Vec<ImportColumn>,
    pub rows: Vec<CustomerImportRow>,
    pub counts: ImportCounts,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
}

/// A run without its rows, for the history list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRunSummary {
    pub id: CustomerImportRunId,
    pub file_name: String,
    pub status: ImportRunStatus,
    pub counts: ImportCounts,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
}

/// A checked file to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImportRun {
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub columns: Vec<ImportColumn>,
    pub rows: Vec<CustomerImportRow>,
}

/// What applying does with one row (by its position in the run's rows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyAction {
    /// Create the customer unless, by then, its legacy code is taken or (with a probe) it
    /// may be a customer already in Medina, created earlier in this run included.
    Create {
        fields: Box<CustomerFields>,
        probe: Option<DuplicateProbe>,
    },
    Skip {
        reason: String,
    },
}

pub trait CustomerImportStore: Send + Sync {
    fn save_import_run(
        &self,
        meta: &CommandMeta,
        run: &NewImportRun,
    ) -> impl Future<Output = AppResult<CustomerImportRun>> + Send;

    fn get_import_run(
        &self,
        organization: OrganizationId,
        id: CustomerImportRunId,
    ) -> impl Future<Output = AppResult<Option<CustomerImportRun>>> + Send;

    /// Newest first.
    fn list_import_runs(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<ImportRunSummary>>> + Send;

    /// The customers holding any of these legacy codes.
    fn customers_by_legacy_code(
        &self,
        organization: OrganizationId,
        codes: &[String],
    ) -> impl Future<Output = AppResult<Vec<ExistingCustomer>>> + Send;

    /// Applies a checked run in one transaction: one action per row, in the run's row order.
    /// An applied run is returned as it is; `FILE_ALREADY_IMPORTED` when another run of the
    /// same file was applied.
    fn apply_import_run(
        &self,
        meta: &CommandMeta,
        id: CustomerImportRunId,
        actions: &[ApplyAction],
    ) -> impl Future<Output = AppResult<CustomerImportRun>> + Send;
}
