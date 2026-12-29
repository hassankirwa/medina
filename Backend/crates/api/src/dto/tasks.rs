//! My Tasks shapes (plan `sales-customers`, phase 4; design X1).

use medina_application::ports::tasks::{StakePart, TaskDecision, TaskType, WorkStage};
use medina_application::tasks::{Task, TaskView};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskTypeDto {
    /// A price change request for the organization list or a branch's own list (PCR number).
    PriceChange,
    /// A price change request for a customer price agreement (AG number): a new agreement
    /// or an amendment.
    PriceAgreement,
    /// A credit limit change request (CLR number).
    CreditLimit,
    /// A stock transfer (TR number), decided at the supplying site.
    Transfer,
    /// A purchase order (PO number).
    PurchaseOrder,
    /// A catalogue record waiting for review; `collection` names its kind.
    Catalogue,
    /// Stock in quarantine from a goods receipt line (GRN number), released or held at the
    /// receipt's site.
    QualityRelease,
    /// One exception of a sales order awaiting approval (SO number); `line_no` is the
    /// exception's number in the order and `collection` its kind (`price`, `credit`,
    /// `licence`), decided at the selling site.
    SalesOrder,
    /// A notice: a sales order line (SO number, `line_no`) picked short in the last three
    /// days; `collection` is the short reason. For the selling site's sales supervisors and
    /// head of branch; nothing to decide.
    ShortPick,
    /// A delivery run (DR number) dispatched over 24 hours ago with stops still without an
    /// outcome, for the head of the run's site.
    DeliveryRun,
    /// A supplier bill with accepted differences waiting for finance approval (no number until
    /// it posts).
    SupplierBill,
    /// A supplier payment run (PR number) waiting for finance approval.
    PaymentRun,
    ManualAdjustment,
    /// A credit note (CN number once posted) waiting for the director, never its maker.
    CreditNote,
    /// A notice for finance: a sales order (SO number) with deliveries over a day old not on an
    /// issued invoice; nothing to decide.
    DeliveriesToInvoice,
    /// A customer held by the credit rules (the id is the customer's), for finance and the
    /// head of its home branch; leaves the list once released.
    CreditHold,
    /// A notice: the customer's current promise to pay was broken or partly kept and something
    /// is still overdue (the id is the customer's), for its collections assignee and finance.
    BrokenPromise,
    /// A write-off waiting for the director, never its requester.
    WriteOff,
    /// A VAT bad-debt relief claim waiting for the director, never its requester (the id is
    /// the write-off's: its page decides the claim).
    VatRelief,
    /// A stock count (SC-<branch>-NNNNNN) submitted for review, for a holder of
    /// `inventory.count.approve` at its site who neither counted nor submitted it.
    StockCount,
    /// Work: an approved transfer (TR number) waiting to leave its supplying site.
    TransferDispatch,
    /// Work: a sales order (SO number) with stock to pick or a pick list not finished.
    OrderPick,
    /// Work: a picked sales order (SO number) waiting for the packing check; not listed to
    /// the one who picked it, unless a head of branch.
    OrderPack,
    /// Work: a packed sales order (SO number) still at its site.
    OrderDispatch,
    /// Work: a purchase order (PO number) sent to its supplier, due today or earlier or with
    /// no date, for whoever receives at its site.
    DeliveryExpected,
}

impl From<TaskType> for TaskTypeDto {
    fn from(t: TaskType) -> Self {
        match t {
            TaskType::PriceChange => Self::PriceChange,
            TaskType::PriceAgreement => Self::PriceAgreement,
            TaskType::CreditLimit => Self::CreditLimit,
            TaskType::Transfer => Self::Transfer,
            TaskType::PurchaseOrder => Self::PurchaseOrder,
            TaskType::Catalogue => Self::Catalogue,
            TaskType::QualityRelease => Self::QualityRelease,
            TaskType::SalesOrder => Self::SalesOrder,
            TaskType::ShortPick => Self::ShortPick,
            TaskType::DeliveryRun => Self::DeliveryRun,
            TaskType::SupplierBill => Self::SupplierBill,
            TaskType::PaymentRun => Self::PaymentRun,
            TaskType::ManualAdjustment => Self::ManualAdjustment,
            TaskType::CreditNote => Self::CreditNote,
            TaskType::DeliveriesToInvoice => Self::DeliveriesToInvoice,
            TaskType::CreditHold => Self::CreditHold,
            TaskType::BrokenPromise => Self::BrokenPromise,
            TaskType::WriteOff => Self::WriteOff,
            TaskType::VatRelief => Self::VatRelief,
            TaskType::StockCount => Self::StockCount,
            TaskType::TransferDispatch => Self::TransferDispatch,
            TaskType::OrderPick => Self::OrderPick,
            TaskType::OrderPack => Self::OrderPack,
            TaskType::OrderDispatch => Self::OrderDispatch,
            TaskType::DeliveryExpected => Self::DeliveryExpected,
        }
    }
}

impl From<TaskTypeDto> for TaskType {
    fn from(t: TaskTypeDto) -> Self {
        match t {
            TaskTypeDto::PriceChange => Self::PriceChange,
            TaskTypeDto::PriceAgreement => Self::PriceAgreement,
            TaskTypeDto::CreditLimit => Self::CreditLimit,
            TaskTypeDto::Transfer => Self::Transfer,
            TaskTypeDto::PurchaseOrder => Self::PurchaseOrder,
            TaskTypeDto::Catalogue => Self::Catalogue,
            TaskTypeDto::QualityRelease => Self::QualityRelease,
            TaskTypeDto::SalesOrder => Self::SalesOrder,
            TaskTypeDto::ShortPick => Self::ShortPick,
            TaskTypeDto::DeliveryRun => Self::DeliveryRun,
            TaskTypeDto::SupplierBill => Self::SupplierBill,
            TaskTypeDto::PaymentRun => Self::PaymentRun,
            TaskTypeDto::ManualAdjustment => Self::ManualAdjustment,
            TaskTypeDto::CreditNote => Self::CreditNote,
            TaskTypeDto::DeliveriesToInvoice => Self::DeliveriesToInvoice,
            TaskTypeDto::CreditHold => Self::CreditHold,
            TaskTypeDto::BrokenPromise => Self::BrokenPromise,
            TaskTypeDto::WriteOff => Self::WriteOff,
            TaskTypeDto::VatRelief => Self::VatRelief,
            TaskTypeDto::StockCount => Self::StockCount,
            TaskTypeDto::TransferDispatch => Self::TransferDispatch,
            TaskTypeDto::OrderPick => Self::OrderPick,
            TaskTypeDto::OrderPack => Self::OrderPack,
            TaskTypeDto::OrderDispatch => Self::OrderDispatch,
            TaskTypeDto::DeliveryExpected => Self::DeliveryExpected,
        }
    }
}

/// One part of what is at stake; the screen words it. Amounts are exact decimal strings.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StakePartDto {
    /// Lines (prices, products) in the document.
    Lines { count: i64 },
    /// Lines priced under their minimum (price changes and agreements with at most 50 lines).
    BelowMinimum { count: i64 },
    /// A credit limit from → to; `from` is null when there is none yet.
    LimitChange {
        #[schema(example = "100000.00")]
        from: Option<String>,
        #[schema(example = "130000.00")]
        to: String,
    },
    /// A total in KES.
    Total {
        #[schema(example = "412600.00")]
        amount: String,
    },
    /// The supplier or customer.
    Party { name: String },
    /// From → to sites.
    Route { from: String, to: String },
    /// A quantity in a unit.
    Quantity { quantity: i64, unit: String },
    /// A batch (lot) number.
    Batch { lot: String },
    /// A catalogue record's kind: product, SKU, formulation …
    Record { record_type: String },
    /// Why a sales order waits (`price`, `credit`, `licence`) and the maker's reason.
    OrderException {
        exception_kind: String,
        reason: String,
    },
    /// Why: a credit hold's reason, a broken promise's terms.
    Reason { text: String },
    /// When a delivery is due; null when the order has no date.
    Expected {
        #[schema(example = "2026-12-31")]
        on: Option<String>,
    },
    /// How far the warehouse is with an order.
    Progress { stage: WorkStageDto },
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkStageDto {
    /// On a pick list that is not finished.
    PickingStarted,
    /// The last packing check sent it back to the picker.
    SentBack,
    /// Packed and on a delivery run that has not left.
    OnRun,
    /// Packed; the customer collects it.
    Collect,
}

impl From<WorkStage> for WorkStageDto {
    fn from(s: WorkStage) -> Self {
        match s {
            WorkStage::PickingStarted => Self::PickingStarted,
            WorkStage::SentBack => Self::SentBack,
            WorkStage::OnRun => Self::OnRun,
            WorkStage::Collect => Self::Collect,
        }
    }
}

impl From<StakePart> for StakePartDto {
    fn from(s: StakePart) -> Self {
        match s {
            StakePart::Lines { count } => Self::Lines { count },
            StakePart::BelowMinimum { count } => Self::BelowMinimum { count },
            StakePart::LimitChange { from, to } => Self::LimitChange { from, to },
            StakePart::Total { amount } => Self::Total { amount },
            StakePart::Party { name } => Self::Party { name },
            StakePart::Route { from, to } => Self::Route { from, to },
            StakePart::Quantity { quantity, unit } => Self::Quantity { quantity, unit },
            StakePart::Batch { lot } => Self::Batch { lot },
            StakePart::Record { record_type } => Self::Record { record_type },
            StakePart::OrderException {
                exception_kind,
                reason,
            } => Self::OrderException {
                exception_kind,
                reason,
            },
            StakePart::Reason { text } => Self::Reason { text },
            StakePart::Expected { on } => Self::Expected { on },
            StakePart::Progress { stage } => Self::Progress {
                stage: stage.into(),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskDecisionDto {
    Approved,
    Rejected,
    Released,
    Held,
}

impl From<TaskDecision> for TaskDecisionDto {
    fn from(d: TaskDecision) -> Self {
        match d {
            TaskDecision::Approved => Self::Approved,
            TaskDecision::Rejected => Self::Rejected,
            TaskDecision::Released => Self::Released,
            TaskDecision::Held => Self::Held,
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TaskBranchDto {
    pub id: Uuid,
    pub name: String,
}

/// One document waiting for the caller's decision, or one they decided.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TaskDto {
    /// Unique in the list; also the paging cursor.
    #[schema(example = "credit_limit:0193c9a0-0000-7000-8000-000000000000")]
    pub key: String,
    #[serde(rename = "type")]
    pub task_type: TaskTypeDto,
    /// What the link opens: the price change, credit limit request, transfer, purchase
    /// order, catalogue record or goods receipt.
    pub document_id: Uuid,
    /// The document number (PCR, AG, CLR, TR, PO, GRN, formatted by the client); null for
    /// catalogue records.
    pub number: Option<i64>,
    /// What it is about: the list, the customer, the route, the supplier, the record's name,
    /// the product in quarantine.
    pub title: String,
    /// Catalogue records: the collection (`products`, `skus`, `uoms` …).
    pub collection: Option<String>,
    /// Price agreements: the agreement's id (the page to open).
    pub agreement_id: Option<Uuid>,
    /// Price agreements: `true` when the request creates the agreement, `false` for an
    /// amendment.
    pub agreement_new: bool,
    /// Quality release: the goods receipt line.
    pub line_no: Option<i32>,
    pub requested_by: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    /// Where it is decided; null for organization-wide documents.
    pub branch: Option<TaskBranchDto>,
    pub stake: Vec<StakePartDto>,
    /// The caller drafted, edited or submitted it: someone else must decide it.
    pub self_created: bool,
    /// Done view only.
    pub decision: Option<TaskDecisionDto>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
}

impl From<Task> for TaskDto {
    fn from(t: Task) -> Self {
        let key = t.key();
        let r = t.row;
        Self {
            key,
            task_type: r.task_type.into(),
            document_id: r.document_id,
            number: r.number,
            title: r.title,
            collection: r.collection,
            agreement_id: r.agreement_id,
            agreement_new: r.agreement_new,
            line_no: r.line_no,
            requested_by: r.requested_by_name,
            requested_at: r.requested_at,
            branch: r.branch_id.map(|id| TaskBranchDto {
                id: id.as_uuid(),
                name: r.branch_name.unwrap_or_default(),
            }),
            stake: r.stake.into_iter().map(Into::into).collect(),
            self_created: t.self_created,
            decision: r.decision.map(Into::into),
            decided_at: r.decided_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct TaskPageDto {
    pub items: Vec<TaskDto>,
    pub next_cursor: Option<String>,
    /// All tasks matching the filter, every page.
    pub total: usize,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TaskViewDto {
    #[default]
    Waiting,
    Done,
}

impl From<TaskViewDto> for TaskView {
    fn from(v: TaskViewDto) -> Self {
        match v {
            TaskViewDto::Waiting => Self::Waiting,
            TaskViewDto::Done => Self::Done,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TaskQuery {
    /// `waiting` (default): what waits for the caller's decision, oldest first. `done`: what
    /// they decided in the last 90 days, newest first.
    pub view: Option<TaskViewDto>,
    #[serde(rename = "type")]
    #[param(rename = "type")]
    pub task_type: Option<TaskTypeDto>,
    pub branch_id: Option<Uuid>,
    /// `next_cursor` from the previous page.
    pub after: Option<String>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
}
