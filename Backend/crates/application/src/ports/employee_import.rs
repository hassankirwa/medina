//! Employee list import store: checked runs (`list_import_runs`, kind `employees`) and their
//! application.

use medina_domain::shared::ids::{ListImportRunId, OrganizationId, UserId};
use serde::{Deserialize, Serialize};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;
use crate::list_file::Values;
use crate::ports::customer_import::{ImportRowStatus, RowError};
use crate::ports::list_import::{ListRow, ListRun, ListRunSummary, NewListRun};
use crate::ports::store::{InviteMember, MembershipStatus};

/// Someone who already has access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownEmployee {
    pub id: UserId,
    pub email: String,
    pub name: String,
    pub status: MembershipStatus,
}

/// What applying the run did with a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EmployeeRowOutcome {
    Created { user_id: UserId },
    Skipped { reason: String },
}

/// One person of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmployeeImportRow {
    /// The row's number in the file, the header being row 1.
    pub row: u32,
    /// The values read, by field, as typed. Phone, department and job title are kept here only.
    pub values: Values,
    /// `Duplicate` is a row to confirm (`confirm` says why), `Existing` one left out
    /// (`left_out` says why).
    pub status: ImportRowStatus,
    pub errors: Vec<RowError>,
    pub notes: Vec<String>,
    /// Why the person applying must confirm the row: wide access, or a name already used.
    pub confirm: Vec<String>,
    pub left_out: Option<String>,
    /// Set when the run is applied.
    pub outcome: Option<EmployeeRowOutcome>,
}

impl ListRow for EmployeeImportRow {
    fn status(&self) -> ImportRowStatus {
        self.status
    }
}

pub type EmployeeImportRun = ListRun<EmployeeImportRow>;
pub type EmployeeImportSummary = ListRunSummary;
pub type NewEmployeeImport = NewListRun<EmployeeImportRow>;

/// What applying does with one row (by its position in the run's rows).
#[derive(Debug, Clone)]
pub enum EmployeeApplyAction {
    /// Invite the person unless, by then, the email has access.
    Invite(Box<InviteMember>),
    Skip {
        reason: String,
    },
}

pub trait EmployeeImportStore: Send + Sync {
    /// Every member of the organization, suspended ones included.
    fn known_employees(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<KnownEmployee>>> + Send;

    fn save_employee_import(
        &self,
        meta: &CommandMeta,
        run: &NewEmployeeImport,
    ) -> impl Future<Output = AppResult<EmployeeImportRun>> + Send;

    fn get_employee_import(
        &self,
        organization: OrganizationId,
        id: ListImportRunId,
    ) -> impl Future<Output = AppResult<Option<EmployeeImportRun>>> + Send;

    /// Newest first.
    fn list_employee_imports(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<EmployeeImportSummary>>> + Send;

    /// Applies a checked run in one transaction, as `apply_supplier_import` does. `known` is
    /// the members the rows were compared with: a row named like one added since is skipped.
    fn apply_employee_import(
        &self,
        meta: &CommandMeta,
        id: ListImportRunId,
        known: &[KnownEmployee],
        actions: &[EmployeeApplyAction],
    ) -> impl Future<Output = AppResult<EmployeeImportRun>> + Send;
}
