//! Write-off store (plan `finance` phase 8.4).

use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::money::Money;
use medina_domain::finance::write_off::WriteOffStatus;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, FinanceLineId, OrganizationId, UserId,
};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOffLine {
    pub line_no: i16,
    /// The invoice's receivable line.
    pub debit_line_id: FinanceLineId,
    pub document: String,
    pub amount: Money,
    /// What is still due on the invoice now.
    pub balance_due: Option<Money>,
}

/// A piece of evidence, without its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub id: Uuid,
    pub file_name: String,
    pub content_type: String,
    pub size_bytes: i32,
    pub uploaded_by: UserId,
    pub uploaded_by_name: String,
    pub uploaded_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOff {
    pub id: Uuid,
    /// WO-2026-00001, once posted.
    pub code: Option<String>,
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub branch_id: BranchId,
    pub reason: String,
    pub amount: Money,
    pub status: WriteOffStatus,
    pub requested_by: UserId,
    pub requested_by_name: String,
    pub requested_at: OffsetDateTime,
    pub decided_by: Option<UserId>,
    pub decided_by_name: Option<String>,
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub write_off_date: Option<Date>,
    pub entry_id: Option<FinanceEntryId>,
    pub reversed_by: Option<UserId>,
    pub reversed_at: Option<OffsetDateTime>,
    pub reverse_reason: Option<String>,
    pub reversal_entry_id: Option<FinanceEntryId>,
    pub lines: Vec<WriteOffLine>,
    pub evidence: Vec<Evidence>,
    /// VAT relief claims on it, newest first (finance gaps G4).
    pub relief: Vec<super::vat_relief::VatRelief>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWriteOffLine {
    pub debit_line_id: FinanceLineId,
    pub document: String,
    pub amount: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWriteOff {
    pub id: Uuid,
    pub customer: CustomerId,
    pub branch: BranchId,
    pub reason: String,
    pub amount: Money,
    pub lines: Vec<NewWriteOffLine>,
}

/// A decision on a requested write-off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOffStep<'a> {
    /// Posts the entry (built by the application) and matches each invoice; `None` only on a
    /// replay.
    Approve {
        entry: Option<&'a EntryDraft>,
        comment: Option<&'a str>,
    },
    Reject {
        comment: &'a str,
    },
    Withdraw {
        comment: Option<&'a str>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WriteOffFilter {
    pub customer: Option<CustomerId>,
    pub status: Option<WriteOffStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvidence {
    pub file_name: String,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

pub trait WriteOffStore: Send + Sync {
    /// The write-off a replayed `Idempotency-Key` made, if any.
    fn replayed_write_off(
        &self,
        meta: &CommandMeta,
    ) -> impl Future<Output = AppResult<Option<WriteOff>>> + Send;

    fn create_write_off(
        &self,
        meta: &CommandMeta,
        new: &NewWriteOff,
    ) -> impl Future<Output = AppResult<WriteOff>> + Send;

    /// Approves (posts: WO-YYYY-NNNNN, each amount checked again against what is due under the
    /// open items' lock, `WRITE_OFF_EXCEEDS_DUE`; a closed month `PERIOD_CLOSED`), rejects or
    /// withdraws; four eyes in the database (`SELF_APPROVAL`).
    fn step_write_off(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: WriteOffStep<'_>,
    ) -> impl Future<Output = AppResult<WriteOff>> + Send;

    /// Undoes each match and reverses the entry on `date`: the invoices are open again.
    fn reverse_write_off(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        date: Date,
        reason: &str,
    ) -> impl Future<Output = AppResult<WriteOff>> + Send;

    /// Keeps a file with a requested or posted write-off (at most 5: `EVIDENCE_LIMIT`).
    fn add_evidence(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        evidence: &NewEvidence,
    ) -> impl Future<Output = AppResult<WriteOff>> + Send;

    fn evidence_content(
        &self,
        organization: OrganizationId,
        id: Uuid,
        evidence: Uuid,
    ) -> impl Future<Output = AppResult<Option<(Evidence, Vec<u8>)>>> + Send;

    fn get_write_off(
        &self,
        organization: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<WriteOff>>> + Send;

    /// Newest first.
    fn list_write_offs(
        &self,
        organization: OrganizationId,
        filter: &WriteOffFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<WriteOff>>> + Send;
}
