//! What the runs of every list import in `list_import_runs` have (suppliers, employees),
//! whatever their rows are.

use medina_domain::shared::ids::ListImportRunId;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::ports::customer_import::{ImportColumn, ImportCounts, ImportRowStatus, ImportRunStatus};

/// A row of a run: what it came to when checked.
pub trait ListRow {
    fn status(&self) -> ImportRowStatus;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListRun<R> {
    pub id: ListImportRunId,
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub status: ImportRunStatus,
    pub columns: Vec<ImportColumn>,
    pub rows: Vec<R>,
    pub counts: ImportCounts,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
}

/// A run without its rows, for the history list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRunSummary {
    pub id: ListImportRunId,
    pub file_name: String,
    pub status: ImportRunStatus,
    pub counts: ImportCounts,
    pub checked_by_name: String,
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    pub applied_at: Option<OffsetDateTime>,
}

/// A checked file to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewListRun<R> {
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub columns: Vec<ImportColumn>,
    pub rows: Vec<R>,
}
