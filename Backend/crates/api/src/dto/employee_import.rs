//! Employee list import shapes. The parts every list import has are the customer import's.

use std::collections::BTreeMap;

use medina_application::ports::employee_import::{
    EmployeeImportRow, EmployeeImportRun, EmployeeRowOutcome,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::customer_import::{
    CustomerImportColumnDto, CustomerImportCountsDto, CustomerImportOutcomeKindDto,
    CustomerImportRowErrorDto, CustomerImportRowStatusDto, CustomerImportStatusDto,
};
use crate::dto::supplier_import::SupplierImportSummaryDto;

/// What applying did with the row.
#[derive(Debug, Serialize, ToSchema)]
pub struct EmployeeImportOutcomeDto {
    /// `created`: invited.
    pub kind: CustomerImportOutcomeKindDto,
    pub user_id: Option<Uuid>,
    /// Why the row was left out.
    pub reason: Option<String>,
}

impl From<EmployeeRowOutcome> for EmployeeImportOutcomeDto {
    fn from(o: EmployeeRowOutcome) -> Self {
        match o {
            EmployeeRowOutcome::Created { user_id } => Self {
                kind: CustomerImportOutcomeKindDto::Created,
                user_id: Some(user_id.as_uuid()),
                reason: None,
            },
            EmployeeRowOutcome::Skipped { reason } => Self {
                kind: CustomerImportOutcomeKindDto::Skipped,
                user_id: None,
                reason: Some(reason),
            },
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct EmployeeImportRowDto {
    /// The row's number in the file (the header is row 1).
    pub row: u32,
    /// The values read, by field, as typed.
    pub values: BTreeMap<String, String>,
    /// `duplicate`: invited only when confirmed (see `confirm`). `existing`: left out (see
    /// `left_out`).
    pub status: CustomerImportRowStatusDto,
    pub errors: Vec<CustomerImportRowErrorDto>,
    pub notes: Vec<String>,
    /// Why the row must be confirmed: wide access, or a name already used.
    pub confirm: Vec<String>,
    /// Why the row is left out: the person has access, or does not use the system.
    pub left_out: Option<String>,
    /// Once applied.
    pub outcome: Option<EmployeeImportOutcomeDto>,
}

impl From<EmployeeImportRow> for EmployeeImportRowDto {
    fn from(r: EmployeeImportRow) -> Self {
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
            confirm: r.confirm,
            left_out: r.left_out,
            outcome: r.outcome.map(Into::into),
        }
    }
}

/// An employee list file as checked, with every row; applied or not.
#[derive(Debug, Serialize, ToSchema)]
pub struct EmployeeImportDto {
    pub id: Uuid,
    pub file_name: String,
    pub sheet: Option<String>,
    pub status: CustomerImportStatusDto,
    pub columns: Vec<CustomerImportColumnDto>,
    pub rows: Vec<EmployeeImportRowDto>,
    pub counts: CustomerImportCountsDto,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
}

impl From<EmployeeImportRun> for EmployeeImportDto {
    fn from(r: EmployeeImportRun) -> Self {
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
pub struct EmployeeImportPage {
    pub items: Vec<SupplierImportSummaryDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ApplyEmployeeImportRequest {
    /// Row numbers of the `duplicate` rows the person confirmed.
    #[serde(default)]
    pub confirm_rows: Vec<u32>,
}
