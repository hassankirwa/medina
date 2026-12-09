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
    /// A supplier bill whose accepted differences wait for approval (plan `finance` 4.4).
    SupplierBill,
    /// A supplier payment run waiting for approval (plan `finance` 4.4).
    PaymentRun,
    /// A manual adjustment waiting for approval (plan `finance` phase 9, X1f).
    ManualAdjustment,
}

impl TaskType {
    pub const ALL: [TaskType; 10] = [
        TaskType::PriceChange,
        TaskType::PriceAgreement,
        TaskType::CreditLimit,
        TaskType::Transfer,
        TaskType::PurchaseOrder,
        TaskType::Catalogue,
        TaskType::QualityRelease,
        TaskType::SupplierBill,
        TaskType::PaymentRun,
        TaskType::ManualAdjustment,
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
            Self::SupplierBill => "supplier_bill",
            Self::PaymentRun => "payment_run",
            Self::ManualAdjustment => "manual_adjustment",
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
    /// The catalogue collection (`products`, `skus`, `uoms` …), for the link.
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

pub trait TaskStore: Send + Sync {
    /// Every document of these types waiting for a decision in the organization, oldest
    /// first within each type. Bounded per type (the inbox is a work queue, not an archive).
    /// Documents decided at a site (transfers, quality releases) are limited to `sites`
    /// before the bound (`None`: every site), so a branch approver's queue is not crowded
    /// out by other sites' documents.
    fn waiting_tasks(
        &self,
        organization: OrganizationId,
        types: &[TaskType],
        sites: Option<&[BranchId]>,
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
