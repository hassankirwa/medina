//! Supplier bills store (plan `finance` phase 4.1; design P1, P2). The service works out the
//! match, the totals and the Purchases entry; the store keeps the bill, re-checks in its
//! transaction what may have changed since (the version, a receipt line billed elsewhere, a
//! receipt reversed), posts through the ledger, and audits every write.

use medina_domain::finance::bill::{BillStatus, BillTotals, LineDecision, MatchStatus};
use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, FinanceEntryId, OrganizationId, SupplierBillId, SupplierId, UserId,
};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

/// A posted receipt line of the supplier not yet on a live bill, with what it was matched on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptLineFacts {
    pub goods_receipt_id: Uuid,
    pub receipt_number: i64,
    pub receipt_line_no: i16,
    pub received_on: Date,
    pub supplier_document: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub purchase_order_id: Uuid,
    pub order_number: i64,
    pub order_line_no: i16,
    pub sku_id: Uuid,
    pub sku_name: String,
    pub unit_code: String,
    pub ordered: i64,
    pub received: i64,
    pub bonus: i64,
    pub order_price: Option<Decimal>,
    /// The receipt's price, else the order's.
    pub receipt_price: Option<Decimal>,
}

/// One line as entered: the receipt line it bills and the supplier's figures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillLineInput {
    pub facts: ReceiptLineFacts,
    pub quantity: i64,
    pub unit_price: Decimal,
    pub tax_code: String,
    pub decision: Option<LineDecision>,
    pub decision_note: Option<String>,
}

/// What the service worked out from the lines, stored for the list and its filters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Worked {
    pub match_status: MatchStatus,
    pub exception_count: i16,
    pub totals: BillTotals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillHeader {
    pub supplier_invoice: String,
    pub bill_date: Date,
    pub due_date: Date,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBill {
    pub supplier: SupplierId,
    pub branch: BranchId,
    pub header: BillHeader,
    pub lines: Vec<BillLineInput>,
    pub worked: Worked,
}

/// A draft's new header and lines, replacing the old ones as a set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillChanges {
    pub header: BillHeader,
    pub lines: Vec<BillLineInput>,
    pub worked: Worked,
}

/// A move from one status to the next, with its comment or reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillStep<'a> {
    /// Draft → awaiting approval.
    Submit,
    /// Awaiting approval → approved.
    Approve { comment: Option<&'a str> },
    /// Awaiting approval → draft, with why.
    Reject { comment: &'a str },
    /// Any status but posted → cancelled, releasing its receipt lines.
    Cancel { reason: &'a str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillLine {
    pub line_no: i16,
    pub facts: ReceiptLineFacts,
    pub quantity: i64,
    pub unit_price: Decimal,
    pub tax_code: String,
    pub decision: Option<LineDecision>,
    pub decision_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bill {
    pub id: SupplierBillId,
    /// BILL-2026-00054 once posted.
    pub code: Option<String>,
    pub supplier_id: SupplierId,
    pub supplier_code: String,
    pub supplier_name: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub header: BillHeader,
    pub status: BillStatus,
    pub match_status: MatchStatus,
    pub exception_count: i16,
    pub goods_total: Money,
    pub tax_total: Money,
    pub total: Money,
    /// What is still owed on a posted bill; `None` before posting.
    pub balance_due: Option<Money>,
    pub entry_id: Option<FinanceEntryId>,
    /// JE-2026-01390 once posted.
    pub entry_code: Option<String>,
    pub created_by: UserId,
    pub created_by_name: String,
    pub created_at: OffsetDateTime,
    pub updated_by: UserId,
    pub updated_by_name: String,
    pub updated_at: OffsetDateTime,
    pub submitted_by: Option<UserId>,
    pub submitted_by_name: Option<String>,
    pub submitted_at: Option<OffsetDateTime>,
    pub approved_by: Option<UserId>,
    pub approved_by_name: Option<String>,
    pub approved_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub posted_by_name: Option<String>,
    pub posted_at: Option<OffsetDateTime>,
    pub cancelled_by_name: Option<String>,
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<BillLine>,
}

impl Bill {
    /// Whoever drafted, last edited or submitted it: never its approver.
    pub fn is_maker(&self, user: UserId) -> bool {
        self.created_by == user || self.updated_by == user || self.submitted_by == Some(user)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillSummary {
    pub id: SupplierBillId,
    pub code: Option<String>,
    pub supplier_id: SupplierId,
    pub supplier_name: String,
    pub supplier_invoice: String,
    pub branch_name: String,
    /// The receipts and orders billed, by number.
    pub receipt_numbers: Vec<i64>,
    pub order_numbers: Vec<i64>,
    pub bill_date: Date,
    pub due_date: Date,
    pub total: Money,
    pub balance_due: Option<Money>,
    pub status: BillStatus,
    pub match_status: MatchStatus,
    pub exception_count: i16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BillFilter {
    pub supplier: Option<SupplierId>,
    pub status: Option<BillStatus>,
    /// Posted bills with something still owed, due on or before this day (P1 "due this week").
    pub due_by: Option<Date>,
    /// Bills with an exception that is undecided, held or disputed.
    pub exceptions: bool,
    /// The supplier's invoice number, the BILL number or the supplier's name.
    pub search: Option<String>,
}

pub trait SupplierBillStore: Send + Sync {
    /// The supplier's posted, unreversed receipt lines not on a live bill; with `receipts`,
    /// only those receipts'.
    fn unbilled_lines(
        &self,
        organization: OrganizationId,
        supplier: SupplierId,
        receipts: Option<&[Uuid]>,
    ) -> impl Future<Output = AppResult<Vec<ReceiptLineFacts>>> + Send;

    /// Saves a draft (`BILLED_ALREADY` when a receipt line went on another bill meanwhile;
    /// `DUPLICATE_SUPPLIER_INVOICE` when the invoice is on a live bill).
    fn create_bill(
        &self,
        meta: &CommandMeta,
        bill: &NewBill,
    ) -> impl Future<Output = AppResult<Bill>> + Send;

    fn update_bill(
        &self,
        meta: &CommandMeta,
        id: SupplierBillId,
        expected_version: i32,
        changes: &BillChanges,
    ) -> impl Future<Output = AppResult<Bill>> + Send;

    /// Moves a bill on; the from-status is checked again under the row lock.
    fn step_bill(
        &self,
        meta: &CommandMeta,
        id: SupplierBillId,
        expected_version: i32,
        step: BillStep<'_>,
    ) -> impl Future<Output = AppResult<Bill>> + Send;

    /// Posts the entry and numbers the bill, in one transaction, with the totals worked out
    /// again on the tax codes in force now. Without them only a replay of this request is
    /// answered (the bill is already posted); anything else is refused.
    fn post_bill(
        &self,
        meta: &CommandMeta,
        id: SupplierBillId,
        expected_version: i32,
        entry: Option<(&EntryDraft, &Worked)>,
    ) -> impl Future<Output = AppResult<Bill>> + Send;

    fn get_bill(
        &self,
        organization: OrganizationId,
        id: SupplierBillId,
    ) -> impl Future<Output = AppResult<Option<Bill>>> + Send;

    /// Newest first.
    fn list_bills(
        &self,
        organization: OrganizationId,
        filter: &BillFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<BillSummary>>> + Send;
}
