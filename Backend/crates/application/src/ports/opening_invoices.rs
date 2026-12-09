//! Opening invoices store (plan `finance` phase 5.1; BD-55). The service reads and checks the
//! file and builds each invoice's entry; the store keeps the checked file, takes the steps
//! under a row lock, posts the entries through the ledger and audits every write.

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, OpeningImportId, OpeningInvoiceId, OrganizationId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;
use crate::ports::credit::{UploadColumn, UploadRowError, UploadRowStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStatus {
    Checked,
    Approved,
    Applied,
    Rejected,
}

impl ImportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Checked => "checked",
            Self::Approved => "approved",
            Self::Applied => "applied",
            Self::Rejected => "rejected",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "checked" => Self::Checked,
            "approved" => Self::Approved,
            "applied" => Self::Applied,
            "rejected" => Self::Rejected,
            _ => return None,
        })
    }
}

/// A customer a row can name: by its code or the old system's code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningCustomer {
    pub id: CustomerId,
    pub code: String,
    pub legacy_code: Option<String>,
    pub name: String,
    pub home_branch: Option<(BranchId, String)>,
    /// Days to pay from the invoice date (cash 0).
    pub terms_days: i64,
}

/// What an ok row brings in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckedInvoice {
    pub invoice_number: String,
    pub invoice_date: Date,
    pub due_date: Date,
    /// Whole cents, as text.
    pub amount: String,
    pub branch_id: BranchId,
    pub branch_name: String,
}

/// One data row of an opening invoice file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpeningRow {
    pub row: u32,
    /// The values read, by field, as typed.
    pub values: BTreeMap<String, String>,
    pub status: UploadRowStatus,
    pub errors: Vec<UploadRowError>,
    pub customer_id: Option<CustomerId>,
    pub customer_code: Option<String>,
    pub customer_name: Option<String>,
    pub checked: Option<CheckedInvoice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImport {
    pub file_name: String,
    pub file_sha256: String,
    pub sheet: Option<String>,
    pub columns: Vec<UploadColumn>,
    pub rows: Vec<OpeningRow>,
    pub total: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningImport {
    pub id: OpeningImportId,
    pub file_name: String,
    pub sheet: Option<String>,
    pub status: ImportStatus,
    pub columns: Vec<UploadColumn>,
    /// Empty in lists.
    pub rows: Vec<OpeningRow>,
    pub total_rows: u32,
    pub ok_rows: u32,
    pub error_rows: u32,
    pub applied_rows: Option<u32>,
    pub total: Money,
    pub checked_by: UserId,
    pub checked_by_name: String,
    pub checked_at: OffsetDateTime,
    pub approved_by: Option<UserId>,
    pub approved_by_name: Option<String>,
    pub approved_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub rejected_by_name: Option<String>,
    pub rejected_at: Option<OffsetDateTime>,
    pub applied_by_name: Option<String>,
    pub applied_at: Option<OffsetDateTime>,
    pub version: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportStep<'a> {
    Approve { comment: Option<&'a str> },
    Reject { comment: &'a str },
}

/// One invoice to post when the file is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOpeningInvoice {
    pub id: OpeningInvoiceId,
    pub row: u32,
    pub customer: CustomerId,
    pub branch: BranchId,
    pub invoice_number: String,
    pub invoice_date: Date,
    pub due_date: Date,
    pub amount: Money,
    pub entry: EntryDraft,
}

/// An invoice brought in, as a customer's account shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningInvoice {
    pub id: OpeningInvoiceId,
    pub invoice_number: String,
    pub invoice_date: Date,
    pub due_date: Date,
    pub amount: Money,
    pub entry_id: FinanceEntryId,
}

pub trait OpeningInvoiceStore: Send + Sync {
    /// Customers by code or old-system code (case ignored).
    fn opening_customers(
        &self,
        organization: OrganizationId,
        codes: &[String],
    ) -> impl Future<Output = AppResult<Vec<OpeningCustomer>>> + Send;

    /// Active branches by code (upper case) with their names.
    fn branches_by_code(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<BTreeMap<String, (BranchId, String)>>> + Send;

    /// Of these invoice numbers (upper case, trimmed), those already brought in.
    fn imported_numbers(
        &self,
        organization: OrganizationId,
        numbers: &[String],
    ) -> impl Future<Output = AppResult<BTreeSet<String>>> + Send;

    fn save_import(
        &self,
        meta: &CommandMeta,
        import: &NewImport,
    ) -> impl Future<Output = AppResult<OpeningImport>> + Send;

    fn step_import(
        &self,
        meta: &CommandMeta,
        id: OpeningImportId,
        expected_version: i32,
        step: ImportStep<'_>,
    ) -> impl Future<Output = AppResult<OpeningImport>> + Send;

    /// Posts each invoice and marks the file applied (`FILE_ALREADY_IMPORTED`,
    /// `INVOICE_ALREADY_IMPORTED`). `None` only answers a replay.
    fn apply_import(
        &self,
        meta: &CommandMeta,
        id: OpeningImportId,
        expected_version: i32,
        invoices: Option<&[NewOpeningInvoice]>,
    ) -> impl Future<Output = AppResult<OpeningImport>> + Send;

    fn get_import(
        &self,
        organization: OrganizationId,
        id: OpeningImportId,
    ) -> impl Future<Output = AppResult<Option<OpeningImport>>> + Send;

    /// Newest first, without rows.
    fn list_imports(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<OpeningImport>>> + Send;
}
