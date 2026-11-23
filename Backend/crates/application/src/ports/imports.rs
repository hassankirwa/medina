//! Persistence contract for staged import files (increment 2d.R2, ADR 0011).
//!
//! A staged run keeps the file's raw rows exactly as read. Nothing here touches the
//! catalogue or stock: parsing (2d.R3) and drafting (2d.R4) build on these rows.

use std::fmt;

use medina_domain::shared::ids::{ImportRunId, OrganizationId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

/// What a file is expected to hold. Each kind has its own parser and review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportKind {
    /// The client's product list: names, generics, strengths, dosage forms (ADR 0011).
    CatalogueList,
}

impl ImportKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportKind::CatalogueList => "catalogue_list",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "catalogue_list" => Some(ImportKind::CatalogueList),
            _ => None,
        }
    }
}

impl fmt::Display for ImportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Where a run is. It only moves forward (the database refuses going back).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportRunStatus {
    /// Raw rows kept; nothing parsed yet.
    Staged,
    /// Every row has a parsed candidate or a review reason (2d.R3).
    Parsed,
    /// Clean rows became catalogue drafts (2d.R4).
    Drafted,
}

impl ImportRunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ImportRunStatus::Staged => "staged",
            ImportRunStatus::Parsed => "parsed",
            ImportRunStatus::Drafted => "drafted",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "staged" => Some(ImportRunStatus::Staged),
            "parsed" => Some(ImportRunStatus::Parsed),
            "drafted" => Some(ImportRunStatus::Drafted),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRun {
    pub id: ImportRunId,
    pub kind: ImportKind,
    pub file_name: String,
    /// SHA-256 of the file as uploaded (hex). One run per file, kind and organization.
    pub sha256: String,
    pub size_bytes: i64,
    pub header: Vec<String>,
    pub row_count: i32,
    pub status: ImportRunStatus,
    pub version: i32,
    pub created_by: UserId,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// One record of the file after the header, as read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRow {
    /// 1 is the first record after the header.
    pub row_number: i32,
    /// File line the record starts on.
    pub line: i32,
    pub cells: Vec<String>,
}

/// A file read and checked by `imports::read_csv`, ready to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewImportRun {
    pub kind: ImportKind,
    pub file_name: String,
    pub sha256: String,
    pub size_bytes: i64,
    pub header: Vec<String>,
    pub rows: Vec<ImportRow>,
}

/// The run for a file, and whether this call staged it (`false`: the same file was staged
/// before, and nothing was written).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staged {
    pub run: ImportRun,
    pub created: bool,
}

/// Rows of one run in file order, after `after` (a row number).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowPage {
    pub limit: u32,
    pub after: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportRows {
    pub items: Vec<ImportRow>,
    /// Row number to pass as `after` for the next page; absent on the last page.
    pub next_after: Option<i32>,
}

pub trait ImportStore: Send + Sync {
    /// In one transaction: keeps the run and all its rows, with audit event
    /// `imports.run.staged`. If the organization already staged a file of this kind with
    /// the same SHA-256, returns that run with `created: false` and writes nothing (two
    /// callers racing on one file get one run). `meta.actor` must be a user.
    fn stage(
        &self,
        meta: &CommandMeta,
        run: &NewImportRun,
    ) -> impl Future<Output = AppResult<Staged>> + Send;

    fn get_run(
        &self,
        organization: OrganizationId,
        run: ImportRunId,
    ) -> impl Future<Output = AppResult<Option<ImportRun>>> + Send;

    /// Runs newest first.
    fn list_runs(
        &self,
        organization: OrganizationId,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<ImportRun>>> + Send;

    /// `None` when the run is not in the organization.
    fn list_rows(
        &self,
        organization: OrganizationId,
        run: ImportRunId,
        page: RowPage,
    ) -> impl Future<Output = AppResult<Option<ImportRows>>> + Send;
}
