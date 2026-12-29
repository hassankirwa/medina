//! Supplier list import store: checked runs (`list_import_runs`, kind `suppliers`) and their
//! application. Shapes shared with the customer import come from there.

use medina_domain::organization::Code;
use medina_domain::procurement::Contact;
use medina_domain::shared::ids::{ListImportRunId, OrganizationId, SupplierId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;
use crate::list_file::Values;
use crate::ports::customer_import::{
    ImportColumn, ImportCounts, ImportRowStatus, ImportRunStatus, RowError,
};

/// A supplier already in Medina that a row is, or may be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownSupplier {
    pub id: SupplierId,
    pub code: String,
    pub name: String,
}

/// What applying the run did with a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SupplierRowOutcome {
    Created {
        supplier_id: SupplierId,
        code: String,
    },
    Skipped {
        reason: String,
    },
}

/// One data row of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplierImportRow {
    /// The row's number in the file, the header being row 1.
    pub row: u32,
    /// The values read, by field, as typed.
    pub values: Values,
    pub status: ImportRowStatus,
    pub errors: Vec<RowError>,
    /// What to know about the row (a code to be given, a supplier loaded as inactive).
    pub notes: Vec<String>,
    /// Suppliers already in Medina with the same name.
    pub candidates: Vec<KnownSupplier>,
    /// The earlier row of the file with the same name.
    pub same_as_row: Option<u32>,
    /// The supplier already holding the row's code.
    pub existing: Option<KnownSupplier>,
    /// Set when the run is applied.
    pub outcome: Option<SupplierRowOutcome>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplierImportRun {
    pub id: ListImportRunId,
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub status: ImportRunStatus,
    pub columns: Vec<ImportColumn>,
    pub rows: Vec<SupplierImportRow>,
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
pub struct SupplierImportSummary {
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
pub struct NewSupplierImport {
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub columns: Vec<ImportColumn>,
    pub rows: Vec<SupplierImportRow>,
}

/// A supplier a row describes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedSupplier {
    /// `None`: the next free `SUP-0001` is given when the run is applied.
    pub code: Option<Code>,
    pub name: String,
    pub payment_terms_days: Option<i32>,
    pub contacts: Vec<Contact>,
    pub active: bool,
}

/// What applying does with one row (by its position in the run's rows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupplierApplyAction {
    /// Create the supplier unless, by then, its code is taken.
    Create(Box<ImportedSupplier>),
    Skip {
        reason: String,
    },
}

pub trait SupplierImportStore: Send + Sync {
    /// Every supplier's code and name, inactive ones included.
    fn known_suppliers(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<KnownSupplier>>> + Send;

    fn save_supplier_import(
        &self,
        meta: &CommandMeta,
        run: &NewSupplierImport,
    ) -> impl Future<Output = AppResult<SupplierImportRun>> + Send;

    fn get_supplier_import(
        &self,
        organization: OrganizationId,
        id: ListImportRunId,
    ) -> impl Future<Output = AppResult<Option<SupplierImportRun>>> + Send;

    /// Newest first.
    fn list_supplier_imports(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<SupplierImportSummary>>> + Send;

    /// Applies a checked run in one transaction: one action per row, in the run's row order.
    /// An applied run is returned as it is; `FILE_ALREADY_IMPORTED` when another run of the
    /// same file was applied. `known` is the suppliers the rows were compared with: a row
    /// named like one added since is skipped.
    fn apply_supplier_import(
        &self,
        meta: &CommandMeta,
        id: ListImportRunId,
        known: &[KnownSupplier],
        actions: &[SupplierApplyAction],
    ) -> impl Future<Output = AppResult<SupplierImportRun>> + Send;
}
