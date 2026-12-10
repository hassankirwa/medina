//! Supplier payment runs store (plan `finance` phase 4.3; designs P3, P3p). The service picks
//! the bills and builds each supplier's payment entry; the store numbers and keeps the run,
//! re-checks in its transaction what may have changed (the version, a bill on another run, a
//! balance paid meanwhile), posts and matches through the ledger, and audits every write.

use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::money::Money;
use medina_domain::finance::payment_run::RunStatus;
use medina_domain::shared::ids::{
    BranchId, FinanceAccountId, FinanceEntryId, FinanceJournalId, FinanceLineId, OrganizationId,
    PaymentRunId, SupplierBillId, SupplierId, UserId,
};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

/// A posted bill still owed: what a run can pay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayableBill {
    pub bill_id: SupplierBillId,
    pub code: String,
    pub supplier_id: SupplierId,
    pub supplier_code: String,
    pub supplier_name: String,
    pub supplier_invoice: String,
    pub branch_id: BranchId,
    pub bill_date: Date,
    pub due_date: Date,
    /// The bill's payables line, the open item a payment settles.
    pub line_id: FinanceLineId,
    pub balance_due: Money,
}

/// A bank or M-Pesa journal a run pays from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentJournal {
    pub id: FinanceJournalId,
    pub code: String,
    pub name: String,
    pub kind: String,
    pub branch_id: Option<BranchId>,
    /// The money account it pays out of.
    pub account_id: Option<FinanceAccountId>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRun {
    pub journal: FinanceJournalId,
    pub pay_date: Date,
    pub due_by: Date,
    pub note: Option<String>,
    pub total: Money,
    /// Each bill for its balance due now.
    pub bills: Vec<PayableBill>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunStep<'a> {
    Approve { comment: Option<&'a str> },
    Reject { comment: &'a str },
    Cancel { reason: &'a str },
}

/// One supplier's payment as the service built it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplierPayment {
    pub supplier_row: Uuid,
    /// The bank's or M-Pesa's reference for the transfer, if typed.
    pub reference: Option<String>,
    /// Line 1 debits Payables for the supplier; it is matched to each bill.
    pub entry: EntryDraft,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunBill {
    pub bill_id: SupplierBillId,
    pub bill_code: String,
    pub supplier_invoice: String,
    pub bill_date: Date,
    pub due_date: Date,
    pub branch_id: BranchId,
    pub line_id: FinanceLineId,
    pub amount: Money,
    /// What the bill still owes now.
    pub balance_due: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSupplier {
    /// The source of this supplier's payment entry.
    pub id: Uuid,
    pub supplier_id: SupplierId,
    pub supplier_code: String,
    pub supplier_name: String,
    pub amount: Money,
    pub entry_id: Option<FinanceEntryId>,
    pub entry_code: Option<String>,
    /// The transfer's reference, typed when the run was paid.
    pub reference: Option<String>,
    pub bills: Vec<RunBill>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaymentRun {
    pub id: PaymentRunId,
    /// PR-2026-00003.
    pub code: String,
    pub status: RunStatus,
    pub journal: PaymentJournal,
    pub pay_date: Date,
    pub due_by: Date,
    pub note: Option<String>,
    pub total: Money,
    pub organization_name: String,
    pub proposed_by: UserId,
    pub proposed_by_name: String,
    pub proposed_at: OffsetDateTime,
    pub approved_by: Option<UserId>,
    pub approved_by_name: Option<String>,
    pub approved_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub paid_by_name: Option<String>,
    pub paid_at: Option<OffsetDateTime>,
    pub cancelled_by_name: Option<String>,
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub suppliers: Vec<RunSupplier>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunSummary {
    pub id: PaymentRunId,
    pub code: String,
    pub status: RunStatus,
    pub journal_name: String,
    pub pay_date: Date,
    pub due_by: Date,
    pub total: Money,
    pub supplier_count: i64,
    pub bill_count: i64,
    pub proposed_by_name: String,
    pub proposed_at: OffsetDateTime,
}

pub trait PaymentRunStore: Send + Sync {
    /// Posted bills still owed and on no open run, due on or before `due_by` (any date when
    /// `None`), oldest due first; only `bills` when given.
    fn payable_bills(
        &self,
        organization: OrganizationId,
        due_by: Option<Date>,
        bills: Option<&[SupplierBillId]>,
    ) -> impl Future<Output = AppResult<Vec<PayableBill>>> + Send;

    fn payment_journal(
        &self,
        organization: OrganizationId,
        id: FinanceJournalId,
    ) -> impl Future<Output = AppResult<Option<PaymentJournal>>> + Send;

    /// Numbers the run PR-<year of the pay date>-<n> and holds its bills
    /// (`ON_ANOTHER_RUN` when one went on another run meanwhile).
    fn create_run(
        &self,
        meta: &CommandMeta,
        run: &NewRun,
    ) -> impl Future<Output = AppResult<PaymentRun>> + Send;

    fn step_run(
        &self,
        meta: &CommandMeta,
        id: PaymentRunId,
        expected_version: i32,
        step: RunStep<'_>,
    ) -> impl Future<Output = AppResult<PaymentRun>> + Send;

    /// Posts each supplier's payment, matches it to the bills, marks the run paid
    /// (`RUN_BALANCE_CHANGED` when a bill no longer owes what the run pays). `None` only
    /// answers a replay of a run already paid.
    fn pay_run(
        &self,
        meta: &CommandMeta,
        id: PaymentRunId,
        expected_version: i32,
        payments: Option<&[SupplierPayment]>,
    ) -> impl Future<Output = AppResult<PaymentRun>> + Send;

    fn get_run(
        &self,
        organization: OrganizationId,
        id: PaymentRunId,
    ) -> impl Future<Output = AppResult<Option<PaymentRun>>> + Send;

    /// Runs newest first, optionally of one status.
    fn list_runs(
        &self,
        organization: OrganizationId,
        status: Option<RunStatus>,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<RunSummary>>> + Send;
}
