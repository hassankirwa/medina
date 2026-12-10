//! Opening invoice file shapes (plan `finance` phase 5.1; BD-59; designs F9a, F10). Money is a
//! string with two places; dates are `YYYY-MM-DD`.

use std::collections::BTreeMap;

use medina_application::ports::opening_invoices::{
    CheckedInvoice, ImportStatus, OpeningImport, OpeningRow,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::credit::{
    BalanceUploadColumnDto, BalanceUploadRowErrorDto, BalanceUploadRowStatusDto,
};

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpeningImportStatusDto {
    /// Checked by finance: the director approves it or sends it back.
    Checked,
    /// Approved: finance applies it.
    Approved,
    /// Its invoices are posted.
    Applied,
    /// Sent back: check a corrected file again.
    Rejected,
}

impl From<ImportStatus> for OpeningImportStatusDto {
    fn from(s: ImportStatus) -> Self {
        match s {
            ImportStatus::Checked => Self::Checked,
            ImportStatus::Approved => Self::Approved,
            ImportStatus::Applied => Self::Applied,
            ImportStatus::Rejected => Self::Rejected,
        }
    }
}

/// What an ok row brings in.
#[derive(Debug, Serialize, ToSchema)]
pub struct OpeningInvoiceCheckedDto {
    pub invoice_number: String,
    pub invoice_date: String,
    /// The file's, or the invoice date plus the customer's payment terms.
    pub due_date: String,
    pub amount: String,
    pub branch_id: Uuid,
    pub branch_name: String,
}

impl From<CheckedInvoice> for OpeningInvoiceCheckedDto {
    fn from(c: CheckedInvoice) -> Self {
        Self {
            invoice_number: c.invoice_number,
            invoice_date: c.invoice_date.to_string(),
            due_date: c.due_date.to_string(),
            amount: c.amount,
            branch_id: c.branch_id.as_uuid(),
            branch_name: c.branch_name,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OpeningInvoiceRowDto {
    /// The file's row number (the header is row 1).
    pub row: u32,
    /// The values read, by field, as typed.
    pub values: BTreeMap<String, String>,
    pub status: BalanceUploadRowStatusDto,
    pub errors: Vec<BalanceUploadRowErrorDto>,
    pub customer_id: Option<Uuid>,
    pub customer_code: Option<String>,
    pub customer_name: Option<String>,
    /// Ok rows only.
    pub checked: Option<OpeningInvoiceCheckedDto>,
}

impl From<OpeningRow> for OpeningInvoiceRowDto {
    fn from(r: OpeningRow) -> Self {
        Self {
            row: r.row,
            values: r.values,
            status: r.status.into(),
            errors: r
                .errors
                .into_iter()
                .map(|e| BalanceUploadRowErrorDto {
                    field: e.field,
                    message: e.message,
                })
                .collect(),
            customer_id: r.customer_id.map(|c| c.as_uuid()),
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            checked: r.checked.map(Into::into),
        }
    }
}

/// A checked opening invoice file, with every row.
#[derive(Debug, Serialize, ToSchema)]
pub struct OpeningImportDto {
    pub id: Uuid,
    pub file_name: String,
    /// The sheet read, for a workbook.
    pub sheet: Option<String>,
    pub status: OpeningImportStatusDto,
    /// Empty in the list.
    pub columns: Vec<BalanceUploadColumnDto>,
    /// Empty in the list.
    pub rows: Vec<OpeningInvoiceRowDto>,
    pub total_rows: u32,
    pub ok_rows: u32,
    pub error_rows: u32,
    /// Invoices posted, once applied.
    pub applied_rows: Option<u32>,
    /// What the ok rows add up to.
    pub total: String,
    pub checked_by_id: Uuid,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub approved_by_id: Option<Uuid>,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    /// The approver's comment, or why the file was sent back.
    pub decision_comment: Option<String>,
    pub rejected_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub rejected_at: Option<OffsetDateTime>,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
    pub version: i32,
}

impl From<OpeningImport> for OpeningImportDto {
    fn from(r: OpeningImport) -> Self {
        Self {
            id: r.id.as_uuid(),
            file_name: r.file_name,
            sheet: r.sheet,
            status: r.status.into(),
            columns: r.columns.into_iter().map(Into::into).collect(),
            rows: r.rows.into_iter().map(Into::into).collect(),
            total_rows: r.total_rows,
            ok_rows: r.ok_rows,
            error_rows: r.error_rows,
            applied_rows: r.applied_rows,
            total: r.total.to_string(),
            checked_by_id: r.checked_by.as_uuid(),
            checked_by_name: r.checked_by_name,
            checked_at: r.checked_at,
            approved_by_id: r.approved_by.map(|u| u.as_uuid()),
            approved_by_name: r.approved_by_name,
            approved_at: r.approved_at,
            decision_comment: r.decision_comment,
            rejected_by_name: r.rejected_by_name,
            rejected_at: r.rejected_at,
            applied_by_name: r.applied_by_name,
            applied_at: r.applied_at,
            version: r.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OpeningImportPage {
    /// Newest first, without columns and rows.
    pub items: Vec<OpeningImportDto>,
    pub next_cursor: Option<Uuid>,
}

/// A step on an opening invoice file.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OpeningImportStepDto {
    Approve,
    Reject,
    Apply,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningImportStepRequest {
    pub expected_version: i32,
    /// Approving: optional. Sending back (`reject`): required, the reason.
    pub comment: Option<String>,
}
