//! Supplier list import shapes. The parts every list import has (statuses, columns, errors,
//! counts) are the customer import's.

use std::collections::BTreeMap;

use medina_application::ports::supplier_import::{
    KnownSupplier, SupplierImportRow, SupplierImportRun, SupplierImportSummary, SupplierRowOutcome,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::customer_import::{
    CustomerImportColumnDto, CustomerImportCountsDto, CustomerImportOutcomeKindDto,
    CustomerImportRowErrorDto, CustomerImportRowStatusDto, CustomerImportStatusDto,
};

/// A supplier already in Medina.
#[derive(Debug, Serialize, ToSchema)]
pub struct KnownSupplierDto {
    pub id: Uuid,
    #[schema(example = "SUP-0001")]
    pub code: String,
    pub name: String,
}

impl From<KnownSupplier> for KnownSupplierDto {
    fn from(s: KnownSupplier) -> Self {
        Self {
            id: s.id.as_uuid(),
            code: s.code,
            name: s.name,
        }
    }
}

/// What applying did with the row.
#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierImportOutcomeDto {
    pub kind: CustomerImportOutcomeKindDto,
    pub supplier_id: Option<Uuid>,
    pub supplier_code: Option<String>,
    /// Why it was skipped.
    pub reason: Option<String>,
}

impl From<SupplierRowOutcome> for SupplierImportOutcomeDto {
    fn from(o: SupplierRowOutcome) -> Self {
        match o {
            SupplierRowOutcome::Created { supplier_id, code } => Self {
                kind: CustomerImportOutcomeKindDto::Created,
                supplier_id: Some(supplier_id.as_uuid()),
                supplier_code: Some(code),
                reason: None,
            },
            SupplierRowOutcome::Skipped { reason } => Self {
                kind: CustomerImportOutcomeKindDto::Skipped,
                supplier_id: None,
                supplier_code: None,
                reason: Some(reason),
            },
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierImportRowDto {
    /// The row's number in the file (the header is row 1).
    pub row: u32,
    /// The values read, by field, as typed.
    pub values: BTreeMap<String, String>,
    pub status: CustomerImportRowStatusDto,
    pub errors: Vec<CustomerImportRowErrorDto>,
    pub notes: Vec<String>,
    /// Suppliers already in Medina with the same name.
    pub candidates: Vec<KnownSupplierDto>,
    /// The earlier row of the file with the same name.
    pub same_as_row: Option<u32>,
    /// The supplier already holding the row's code.
    pub existing: Option<KnownSupplierDto>,
    /// Once applied.
    pub outcome: Option<SupplierImportOutcomeDto>,
}

impl From<SupplierImportRow> for SupplierImportRowDto {
    fn from(r: SupplierImportRow) -> Self {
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
            existing: r.existing.map(Into::into),
            outcome: r.outcome.map(Into::into),
        }
    }
}

/// A supplier list file as checked, with every row; applied or not.
#[derive(Debug, Serialize, ToSchema)]
pub struct SupplierImportDto {
    pub id: Uuid,
    pub file_name: String,
    pub sheet: Option<String>,
    pub status: CustomerImportStatusDto,
    pub columns: Vec<CustomerImportColumnDto>,
    pub rows: Vec<SupplierImportRowDto>,
    pub counts: CustomerImportCountsDto,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
}

impl From<SupplierImportRun> for SupplierImportDto {
    fn from(r: SupplierImportRun) -> Self {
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
pub struct SupplierImportSummaryDto {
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

impl From<SupplierImportSummary> for SupplierImportSummaryDto {
    fn from(r: SupplierImportSummary) -> Self {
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
pub struct SupplierImportPage {
    pub items: Vec<SupplierImportSummaryDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ApplySupplierImportRequest {
    /// Row numbers of possible duplicates the person confirmed as different suppliers.
    #[serde(default)]
    pub confirm_rows: Vec<u32>,
}
