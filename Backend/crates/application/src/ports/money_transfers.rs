//! Storage for money moved between Medina's own accounts (plan `finance-revision` 7.1.3 and
//! 7.3, F5; migration `20261226000018_daily_closing`).

use std::future::Future;

use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, FinanceJournalId, OrganizationId, StatementLineId};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// Which side of a transfer a statement line shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferSide {
    Out,
    In,
}

impl TransferSide {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Out => "out",
            Self::In => "in",
        }
    }
}

/// A statement line matched to a transfer, or one that may be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferLine {
    pub side: TransferSide,
    pub line_id: StatementLineId,
    pub line_version: i32,
    pub date: Date,
    pub reference: String,
    pub details: Option<String>,
    pub amount: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoneyTransfer {
    pub id: Uuid,
    /// TRF-2026-00001.
    pub code: String,
    /// `banking` (cash taken to the bank) or `transfer`.
    pub kind: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub from_journal_id: FinanceJournalId,
    pub from_name: String,
    /// Cash has no statement: only its arrival is matched.
    pub from_cash: bool,
    pub to_journal_id: FinanceJournalId,
    pub to_name: String,
    pub amount: Decimal,
    pub charge: Decimal,
    pub sent_on: Date,
    pub reference: Option<String>,
    pub note: Option<String>,
    /// `in_transit`, `arrived` or `cancelled`.
    pub status: String,
    pub arrived_on: Option<Date>,
    pub recorded_by_name: String,
    pub recorded_at: OffsetDateTime,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<TransferLine>,
    /// Open statement lines of exactly its amount on its accounts, near its date.
    pub suggestions: Vec<TransferLine>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTransfer {
    pub id: Uuid,
    pub kind: &'static str,
    pub branch: BranchId,
    pub from_journal: FinanceJournalId,
    pub to_journal: FinanceJournalId,
    pub amount: Money,
    pub charge: Money,
    pub sent_on: Date,
    pub reference: Option<String>,
    pub note: Option<String>,
}

pub trait MoneyTransferStore: Send + Sync {
    /// Posts it out into money in transit, and matches statement lines carrying its reference.
    fn record_transfer(
        &self,
        meta: &CommandMeta,
        transfer: &NewTransfer,
    ) -> impl Future<Output = AppResult<MoneyTransfer>> + Send;

    fn get_transfer(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<MoneyTransfer>>> + Send;

    /// Newest first, at `branches` (all when `None`); `open`: still in transit or with a
    /// statement line to match.
    fn list_transfers(
        &self,
        org: OrganizationId,
        branches: Option<Vec<BranchId>>,
        open: bool,
        limit: i64,
    ) -> impl Future<Output = AppResult<Vec<MoneyTransfer>>> + Send;

    /// Matches one of its sides to a statement line; the arrival is posted on the line's date.
    fn match_transfer_line(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        line: StatementLineId,
        line_version: i32,
    ) -> impl Future<Output = AppResult<MoneyTransfer>> + Send;

    /// Undoes a wrong match: the line is open again, and an arrival is reversed.
    fn unmatch_transfer_line(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        line: StatementLineId,
        reason: &str,
    ) -> impl Future<Output = AppResult<MoneyTransfer>> + Send;

    fn cancel_transfer(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<MoneyTransfer>> + Send;
}
