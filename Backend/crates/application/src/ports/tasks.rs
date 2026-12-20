//! My Tasks store (plan `sales-customers`, phase 4): the documents waiting for a decision, and
//! the decisions a person took, read from each module's own tables. The store reads them all;
//! the application keeps only what the caller may decide, where they may decide it.

use medina_domain::shared::ids::{BranchId, OrganizationId, UserId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::AppResult;

/// What kind of document a task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    /// A price change request for the organization list or a branch's own list.
    PriceChange,
    /// A price change request for a customer price agreement (a new agreement or an amendment).
    PriceAgreement,
    CreditLimit,
    Transfer,
    PurchaseOrder,
    /// A catalogue record (product, SKU, formulation …) waiting for review.
    Catalogue,
    /// Stock in quarantine from a posted goods receipt line, waiting for release or hold.
    QualityRelease,
    /// One exception of a sales order awaiting approval (a price, the credit limit, an expired
    /// licence): `line_no` is the exception's number in the order, `collection` its kind.
    SalesOrder,
    /// A notice (G2): an order line picked short in the last days, for the selling site's
    /// sales supervisors and head of branch. `document_id` is the sales order, `line_no` its
    /// line, `collection` the short reason. Nothing to decide; it leaves the list by age.
    ShortPick,
    /// A delivery run dispatched over a day ago with stops still without an outcome (G13),
    /// for the head of the run's site. `document_id` is the run.
    DeliveryRun,
    /// A supplier bill whose accepted differences wait for approval (plan `finance` 4.4).
    SupplierBill,
    /// A supplier payment run waiting for approval (plan `finance` 4.4).
    PaymentRun,
    /// A manual adjustment waiting for approval (plan `finance` phase 9, X1f).
    ManualAdjustment,
    /// A credit note waiting for the director's approval (plan `finance` 7.6).
    CreditNote,
    /// A notice for finance (plan `finance` 7.6): a sales order with deliveries over a day
    /// old not yet on an issued invoice. `document_id` is the order; nothing to decide, it
    /// leaves the list once invoiced.
    DeliveriesToInvoice,
    /// A customer held by the credit rules (plan `finance` 8.6), for finance and the head of
    /// the customer's home branch. `document_id` is the customer; it leaves the list once
    /// released. Done: a person released it.
    CreditHold,
    /// A notice (plan `finance` 8.6): the customer's current promise to pay was broken (or
    /// partly kept) and something is still overdue, for the customer's collections assignee
    /// and finance. `document_id` is the customer; it leaves the list with a new promise or
    /// once nothing is overdue.
    BrokenPromise,
    /// A write-off waiting for the director's approval (plan `finance` 8.4, 8.6).
    WriteOff,
    /// A VAT bad-debt relief claim waiting for the director (finance gaps G4). `document_id`
    /// is the write-off the claim is on (its page decides the claim).
    VatRelief,
    /// A stock count submitted for review (plan `stock-take`), for a holder of
    /// `inventory.count.approve` at its site who neither counted nor submitted it.
    StockCount,
    /// Work, not a decision: an approved transfer waiting to leave its supplying site, for
    /// whoever dispatches there. It leaves the list once dispatched.
    TransferDispatch,
    /// Work: a confirmed sales order with stock to pick, or a pick list not finished, for the
    /// pickers of its site. `document_id` is the order.
    OrderPick,
    /// Work: a sales order picked and waiting for the packing check, for the site's warehouse
    /// and its head of branch; not listed to a picker who picked it (G4).
    OrderPack,
    /// Work: a packed sales order still at the site, for whoever dispatches there.
    OrderDispatch,
    /// Work: a purchase order sent to its supplier and due today or earlier, or with no date,
    /// for whoever receives at its site. It leaves the list once received, or given a later
    /// date.
    DeliveryExpected,
}

impl TaskType {
    pub const ALL: [TaskType; 25] = [
        TaskType::PriceChange,
        TaskType::PriceAgreement,
        TaskType::CreditLimit,
        TaskType::Transfer,
        TaskType::PurchaseOrder,
        TaskType::Catalogue,
        TaskType::QualityRelease,
        TaskType::SalesOrder,
        TaskType::ShortPick,
        TaskType::DeliveryRun,
        TaskType::SupplierBill,
        TaskType::PaymentRun,
        TaskType::ManualAdjustment,
        TaskType::CreditNote,
        TaskType::DeliveriesToInvoice,
        TaskType::CreditHold,
        TaskType::BrokenPromise,
        TaskType::WriteOff,
        TaskType::VatRelief,
        TaskType::StockCount,
        TaskType::TransferDispatch,
        TaskType::OrderPick,
        TaskType::OrderPack,
        TaskType::OrderDispatch,
        TaskType::DeliveryExpected,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::PriceChange => "price_change",
            Self::PriceAgreement => "price_agreement",
            Self::CreditLimit => "credit_limit",
            Self::Transfer => "transfer",
            Self::PurchaseOrder => "purchase_order",
            Self::Catalogue => "catalogue",
            Self::QualityRelease => "quality_release",
            Self::SalesOrder => "sales_order",
            Self::ShortPick => "short_pick",
            Self::DeliveryRun => "delivery_run",
            Self::SupplierBill => "supplier_bill",
            Self::PaymentRun => "payment_run",
            Self::ManualAdjustment => "manual_adjustment",
            Self::CreditNote => "credit_note",
            Self::DeliveriesToInvoice => "deliveries_to_invoice",
            Self::CreditHold => "credit_hold",
            Self::BrokenPromise => "broken_promise",
            Self::WriteOff => "write_off",
            Self::VatRelief => "vat_relief",
            Self::StockCount => "stock_count",
            Self::TransferDispatch => "transfer_dispatch",
            Self::OrderPick => "order_pick",
            Self::OrderPack => "order_pack",
            Self::OrderDispatch => "order_dispatch",
            Self::DeliveryExpected => "delivery_expected",
        }
    }
}

/// One part of "what's at stake", kept structured so the screen words and formats it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StakePart {
    /// How many lines (prices, products …) the document has.
    Lines { count: i64 },
    /// Lines priced under their minimum (price changes and agreements; approvers see cost).
    BelowMinimum { count: i64 },
    /// A credit limit change: `from` is null when the customer has none yet.
    LimitChange { from: Option<String>, to: String },
    /// A total in KES (a purchase order).
    Total { amount: String },
    /// A party: the supplier of an order, the customer of an agreement.
    Party { name: String },
    /// Sites: from → to (a transfer).
    Route { from: String, to: String },
    /// A quantity in a unit (stock waiting in quarantine).
    Quantity { quantity: i64, unit: String },
    /// A batch (lot) number.
    Batch { lot: String },
    /// A catalogue record: its kind (product, SKU …).
    Record { record_type: String },
    /// Why a sales order waits: `price`, `credit` or `licence`, with the maker's reason.
    OrderException {
        exception_kind: String,
        reason: String,
    },
    /// Why: a credit hold's reason, a broken promise's terms.
    Reason { text: String },
    /// When a delivery is due, as `2026-12-31`; null when the order has no date.
    Expected { on: Option<String> },
    /// How far the warehouse is with an order.
    Progress { stage: WorkStage },
}

/// How far the warehouse is with an order's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkStage {
    /// On a pick list that is not finished.
    PickingStarted,
    /// The last packing check sent it back to the picker.
    SentBack,
    /// Packed and on a delivery run that has not left.
    OnRun,
    /// Packed; the customer collects it.
    Collect,
}

/// How a decision went (the Done view).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskDecision {
    Approved,
    Rejected,
    Released,
    Held,
}

/// One task as the store reads it, before access is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRow {
    pub task_type: TaskType,
    /// The document to open: price change, credit limit request, transfer, purchase order,
    /// catalogue record or goods receipt.
    pub document_id: Uuid,
    /// The receipt line, for quality release (one task per line).
    pub line_no: Option<i32>,
    /// The document's number: PCR, CLR, TR, PO, GRN numbers; the agreement number for a price
    /// agreement; `None` for catalogue records.
    pub number: Option<i64>,
    /// What it is about: the customer and agreement, the list, the record's name …
    pub title: String,
    /// The catalogue collection (`products`, `skus`, `uoms` …), for the link; for a sales
    /// order, the exception's kind (`price`, `credit`, `licence`).
    pub collection: Option<String>,
    /// The agreement a price agreement request belongs to, for the link.
    pub agreement_id: Option<Uuid>,
    /// Whether this request creates the agreement (`false`: an amendment).
    pub agreement_new: bool,
    pub requested_by: Option<UserId>,
    pub requested_by_name: Option<String>,
    pub requested_at: OffsetDateTime,
    /// Where the decision is taken (and scoped): the supplying site of a transfer, the
    /// receipt's site, a branch list's branch, an agreement's site; `None` for
    /// organization-wide documents.
    pub branch_id: Option<BranchId>,
    pub branch_name: Option<String>,
    /// Everyone who drafted, edited or submitted it: none of them may decide it.
    pub makers: Vec<UserId>,
    pub stake: Vec<StakePart>,
    /// The Done view: how it was decided, and when.
    pub decision: Option<TaskDecision>,
    pub decided_at: Option<OffsetDateTime>,
}

/// Which sales order exceptions the caller may decide, so a waiting queue is narrowed before
/// its bound: `at_sites` kinds (`price`, `credit`, `licence`) at the caller's sites, and credit
/// exceptions anywhere when `credit_everywhere` (the director).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderExceptionReach {
    pub at_sites: Vec<String>,
    pub credit_everywhere: bool,
    /// Payment confirmations of pay-first orders, at every site (finance).
    pub payment_everywhere: bool,
}

/// Which credit control tasks the caller sees (plan `finance` 8.6), so the queues are narrowed
/// in the query before their bound.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CreditTaskReach {
    /// Credit holds of every customer (finance).
    pub holds_everywhere: bool,
    /// Credit holds of customers whose home branch is one of these (a head of branch).
    pub hold_sites: Vec<BranchId>,
    /// Broken promises of every customer (finance).
    pub promises_everywhere: bool,
    /// Broken promises of customers assigned to this person.
    pub assignee: Option<UserId>,
}

pub trait TaskStore: Send + Sync {
    /// Every document of these types waiting for a decision in the organization, oldest
    /// first within each type. Bounded per type (the inbox is a work queue, not an archive).
    /// Documents decided at a site (transfers, quality releases) are limited to `sites`
    /// before the bound (`None`: every site), so a branch approver's queue is not crowded
    /// out by other sites' documents; sales order exceptions also to `orders`.
    fn waiting_tasks(
        &self,
        organization: OrganizationId,
        types: &[TaskType],
        sites: Option<&[BranchId]>,
        orders: &OrderExceptionReach,
        credit: &CreditTaskReach,
    ) -> impl Future<Output = AppResult<Vec<TaskRow>>> + Send;

    /// The decisions `user` took since `since`, of these types.
    fn decided_tasks(
        &self,
        organization: OrganizationId,
        user: UserId,
        types: &[TaskType],
        since: OffsetDateTime,
    ) -> impl Future<Output = AppResult<Vec<TaskRow>>> + Send;
}
