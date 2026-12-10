//! Customer credit store (plan `sales-customers`, phase 2): credit limit requests, balances
//! recorded by finance, balance files, and each customer's credit figures.

use std::collections::BTreeMap;

use medina_domain::sales::credit::Ageing;
use medina_domain::sales::customers::CustomerStatus;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BalanceUploadRunId, BranchId, CreditLimitRequestId, CustomerBalanceId, CustomerId,
    CustomerImportRunId, OrganizationId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitRequestStatus {
    Submitted,
    Approved,
    Rejected,
    Withdrawn,
}

impl LimitRequestStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Withdrawn => "withdrawn",
        }
    }
}

impl std::str::FromStr for LimitRequestStatus {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "submitted" => Self::Submitted,
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "withdrawn" => Self::Withdrawn,
            other => return Err(format!("unknown limit request status {other}")),
        })
    }
}

/// A request to change a customer's credit limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditLimitRequest {
    pub id: CreditLimitRequestId,
    /// CLR-00001.
    pub code: String,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub home_branch_name: Option<String>,
    /// In force when the request was made; `None`: no credit.
    pub current_limit: Option<Decimal>,
    pub requested_limit: Decimal,
    pub reason: String,
    pub status: LimitRequestStatus,
    /// The customer import whose file gave this opening limit.
    pub import_run_id: Option<CustomerImportRunId>,
    pub requested_by: UserId,
    pub requested_by_name: String,
    pub requested_at: OffsetDateTime,
    pub decided_by_name: Option<String>,
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub version: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LimitRequestFilter {
    pub status: Option<LimitRequestStatus>,
    pub customer: Option<CustomerId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewLimitRequest {
    pub customer_id: CustomerId,
    pub requested_limit: Decimal,
    pub reason: String,
    pub import_run_id: Option<CustomerImportRunId>,
}

/// What happens to an open request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitDecision {
    /// Sets the customer's limit.
    Approve,
    Reject,
    /// By the requester.
    Withdraw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BalanceSource {
    Manual,
    Upload,
}

/// A customer's balance as recorded on a date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerBalance {
    pub id: CustomerBalanceId,
    pub customer_id: CustomerId,
    pub as_of: Date,
    pub balance: Decimal,
    pub ageing: Ageing,
    pub source: BalanceSource,
    pub upload_run_id: Option<BalanceUploadRunId>,
    pub note: Option<String>,
    pub recorded_by_name: String,
    pub recorded_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBalance {
    pub customer_id: CustomerId,
    pub as_of: Date,
    pub balance: Decimal,
    pub ageing: Ageing,
    pub note: Option<String>,
}

/// The latest balance of a customer, as the credit figures need it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatestBalance {
    pub as_of: Date,
    /// Debits less credits; negative when the customer is in credit.
    pub balance: Decimal,
    /// From posted entries (the customer has ledger history), not a recorded balance. The
    /// age bands then hold open invoices only; payments on account lower the balance alone.
    pub from_ledger: bool,
    pub ageing: Ageing,
}

/// The open limit request of a customer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingLimit {
    pub id: CreditLimitRequestId,
    pub code: String,
    pub requested_limit: Decimal,
}

/// What a customer's credit position is worked out from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreditFigures {
    pub credit_limit: Option<Decimal>,
    pub balance: Option<LatestBalance>,
    pub pending: Option<PendingLimit>,
    /// Confirmed and awaiting-approval sales orders not yet invoiced, at their frozen prices
    /// (sales orders rule 9; every order until invoices exist).
    pub open_orders: Decimal,
}

/// One row of credit control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreditControlRow {
    pub customer_id: CustomerId,
    pub code: String,
    pub name: String,
    pub home_branch_id: Option<BranchId>,
    pub home_branch_name: Option<String>,
    pub status: CustomerStatus,
    pub status_reason: Option<String>,
    pub figures: CreditFigures,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreditControlFilter {
    pub home_branch: Option<BranchId>,
    pub status: Option<CustomerStatus>,
    /// Latest balance (+ open orders) above the limit.
    pub over_limit: bool,
    /// Something more than 30 days past due.
    pub overdue_30_plus: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadRunStatus {
    Checked,
    Applied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UploadRowStatus {
    Ok,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadRowError {
    pub field: String,
    pub message: String,
}

/// One data row of a balance file. Amounts are kept as exact text with 2 decimal places.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BalanceUploadRow {
    pub row: u32,
    /// The values read, by field, as typed.
    pub values: BTreeMap<String, String>,
    pub status: UploadRowStatus,
    pub errors: Vec<UploadRowError>,
    pub customer_id: Option<CustomerId>,
    pub customer_code: Option<String>,
    pub customer_name: Option<String>,
    /// Checked figures (ok rows): balance, not_due, days_1_30 … days_90_plus, as_of.
    pub checked: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadColumn {
    pub file_column: String,
    pub field: Option<String>,
    pub sample: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadCounts {
    pub total: u32,
    pub ok: u32,
    pub error: u32,
    /// Once applied.
    pub applied: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalanceUploadRun {
    pub id: BalanceUploadRunId,
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub status: UploadRunStatus,
    pub columns: Vec<UploadColumn>,
    pub rows: Vec<BalanceUploadRow>,
    pub counts: UploadCounts,
    pub checked_by_name: String,
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    pub applied_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBalanceUpload {
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub columns: Vec<UploadColumn>,
    pub rows: Vec<BalanceUploadRow>,
}

/// A customer found by its code (CUS-00118) or legacy code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerRef {
    pub id: CustomerId,
    pub code: String,
    pub legacy_code: Option<String>,
    pub name: String,
    /// Has entries on a receivable account: its balance comes from the ledger.
    pub on_ledger: bool,
}

pub trait CreditStore: Send + Sync {
    /// Numbers and writes a request with the customer's limit in force, and audits it.
    /// `Duplicate` with `LIMIT_REQUEST_OPEN` when the customer already has an open one.
    fn request_limit(
        &self,
        meta: &CommandMeta,
        request: &NewLimitRequest,
    ) -> impl Future<Output = AppResult<CreditLimitRequest>> + Send;

    /// Decides an open request (`VersionConflict` when stale); approving sets the customer's
    /// limit in the same transaction.
    fn decide_limit(
        &self,
        meta: &CommandMeta,
        id: CreditLimitRequestId,
        expected_version: i32,
        decision: LimitDecision,
        comment: Option<&str>,
    ) -> impl Future<Output = AppResult<CreditLimitRequest>> + Send;

    fn get_limit_request(
        &self,
        organization: OrganizationId,
        id: CreditLimitRequestId,
    ) -> impl Future<Output = AppResult<Option<CreditLimitRequest>>> + Send;

    /// Newest first.
    fn list_limit_requests(
        &self,
        organization: OrganizationId,
        filter: &LimitRequestFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<CreditLimitRequest>>> + Send;

    fn record_balance(
        &self,
        meta: &CommandMeta,
        balance: &NewBalance,
    ) -> impl Future<Output = AppResult<CustomerBalance>> + Send;

    /// A customer's balances, the one in force first.
    fn list_balances(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<CustomerBalance>>> + Send;

    /// By customer name.
    fn credit_control(
        &self,
        organization: OrganizationId,
        filter: &CreditControlFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<CreditControlRow>>> + Send;

    /// The credit figures of each customer named (customers without any are left out).
    fn credit_figures(
        &self,
        organization: OrganizationId,
        customers: &[CustomerId],
    ) -> impl Future<Output = AppResult<BTreeMap<CustomerId, CreditFigures>>> + Send;

    /// Customers whose code or legacy code is one of `codes` (case ignored).
    fn customers_by_code(
        &self,
        organization: OrganizationId,
        codes: &[String],
    ) -> impl Future<Output = AppResult<Vec<CustomerRef>>> + Send;

    fn save_balance_upload(
        &self,
        meta: &CommandMeta,
        run: &NewBalanceUpload,
    ) -> impl Future<Output = AppResult<BalanceUploadRun>> + Send;

    fn get_balance_upload(
        &self,
        organization: OrganizationId,
        id: BalanceUploadRunId,
    ) -> impl Future<Output = AppResult<Option<BalanceUploadRun>>> + Send;

    /// Newest first, without rows.
    fn list_balance_uploads(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<BalanceUploadRun>>> + Send;

    /// Records `balances` from the run and marks it applied, in one transaction;
    /// `Duplicate` with `FILE_ALREADY_IMPORTED` when the same file was applied before. An
    /// applied run is returned unchanged.
    fn apply_balance_upload(
        &self,
        meta: &CommandMeta,
        id: BalanceUploadRunId,
        balances: &[NewBalance],
    ) -> impl Future<Output = AppResult<BalanceUploadRun>> + Send;
}
