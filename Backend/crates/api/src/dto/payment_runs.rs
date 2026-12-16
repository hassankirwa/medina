//! Supplier payment run shapes (plan `finance` phase 4.3; designs P3, P3p). Money is a string
//! with two places; dates are `YYYY-MM-DD`.

use medina_application::ports::payment_runs::{
    PayableBill, PaymentRun, RunBill, RunSummary, RunSupplier,
};
use medina_domain::finance::payment_run::RunStatus;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunStatusDto {
    AwaitingApproval,
    Approved,
    Paid,
    Rejected,
    Cancelled,
}

impl From<RunStatus> for RunStatusDto {
    fn from(s: RunStatus) -> Self {
        match s {
            RunStatus::AwaitingApproval => Self::AwaitingApproval,
            RunStatus::Approved => Self::Approved,
            RunStatus::Paid => Self::Paid,
            RunStatus::Rejected => Self::Rejected,
            RunStatus::Cancelled => Self::Cancelled,
        }
    }
}

impl From<RunStatusDto> for RunStatus {
    fn from(s: RunStatusDto) -> Self {
        match s {
            RunStatusDto::AwaitingApproval => Self::AwaitingApproval,
            RunStatusDto::Approved => Self::Approved,
            RunStatusDto::Paid => Self::Paid,
            RunStatusDto::Rejected => Self::Rejected,
            RunStatusDto::Cancelled => Self::Cancelled,
        }
    }
}

/// A posted bill still owed that a run can pay.
#[derive(Debug, Serialize, ToSchema)]
pub struct PayableBillDto {
    pub bill_id: Uuid,
    #[schema(example = "BILL-2026-00054")]
    pub code: String,
    pub supplier_id: Uuid,
    pub supplier_code: String,
    pub supplier_name: String,
    pub supplier_invoice: String,
    pub bill_date: String,
    pub due_date: String,
    #[schema(example = "3161.00")]
    pub balance_due: String,
}

impl From<PayableBill> for PayableBillDto {
    fn from(b: PayableBill) -> Self {
        Self {
            bill_id: b.bill_id.as_uuid(),
            code: b.code,
            supplier_id: b.supplier_id.as_uuid(),
            supplier_code: b.supplier_code,
            supplier_name: b.supplier_name,
            supplier_invoice: b.supplier_invoice,
            bill_date: b.bill_date.to_string(),
            due_date: b.due_date.to_string(),
            balance_due: b.balance_due.to_string(),
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PayableQuery {
    /// Bills due on or before this day (`YYYY-MM-DD`); every bill owed when left out.
    pub due_by: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RunBillDto {
    pub bill_id: Uuid,
    pub bill_code: String,
    pub supplier_invoice: String,
    pub bill_date: String,
    pub due_date: String,
    /// What the run pays on the bill.
    pub amount: String,
    /// What the bill still owes now.
    pub balance_due: String,
}

impl From<RunBill> for RunBillDto {
    fn from(b: RunBill) -> Self {
        Self {
            bill_id: b.bill_id.as_uuid(),
            bill_code: b.bill_code,
            supplier_invoice: b.supplier_invoice,
            bill_date: b.bill_date.to_string(),
            due_date: b.due_date.to_string(),
            amount: b.amount.to_string(),
            balance_due: b.balance_due.to_string(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RunSupplierDto {
    pub supplier_id: Uuid,
    pub supplier_code: String,
    pub supplier_name: String,
    pub amount: String,
    /// The payment entry, once the run is paid.
    pub entry_id: Option<Uuid>,
    pub entry_code: Option<String>,
    /// The transfer's reference, typed when the run was paid.
    pub reference: Option<String>,
    pub bills: Vec<RunBillDto>,
}

impl From<RunSupplier> for RunSupplierDto {
    fn from(s: RunSupplier) -> Self {
        Self {
            supplier_id: s.supplier_id.as_uuid(),
            supplier_code: s.supplier_code,
            supplier_name: s.supplier_name,
            amount: s.amount.to_string(),
            entry_id: s.entry_id.map(|e| e.as_uuid()),
            entry_code: s.entry_code,
            reference: s.reference,
            bills: s.bills.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentRunDto {
    pub id: Uuid,
    #[schema(example = "PR-2026-00003")]
    pub code: String,
    pub status: RunStatusDto,
    pub journal_id: Uuid,
    pub journal_code: String,
    pub journal_name: String,
    pub pay_date: String,
    pub due_by: String,
    pub note: Option<String>,
    pub total: String,
    pub organization_name: String,
    pub proposed_by: Uuid,
    pub proposed_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub proposed_at: OffsetDateTime,
    pub approved_by: Option<Uuid>,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    /// The approver's comment, or why the run was sent back.
    pub decision_comment: Option<String>,
    pub paid_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paid_at: Option<OffsetDateTime>,
    pub cancelled_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub cancelled_at: Option<OffsetDateTime>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    pub suppliers: Vec<RunSupplierDto>,
}

impl From<PaymentRun> for PaymentRunDto {
    fn from(r: PaymentRun) -> Self {
        Self {
            id: r.id.as_uuid(),
            code: r.code,
            status: r.status.into(),
            journal_id: r.journal.id.as_uuid(),
            journal_code: r.journal.code,
            journal_name: r.journal.name,
            pay_date: r.pay_date.to_string(),
            due_by: r.due_by.to_string(),
            note: r.note,
            total: r.total.to_string(),
            organization_name: r.organization_name,
            proposed_by: r.proposed_by.as_uuid(),
            proposed_by_name: r.proposed_by_name,
            proposed_at: r.proposed_at,
            approved_by: r.approved_by.map(|u| u.as_uuid()),
            approved_by_name: r.approved_by_name,
            approved_at: r.approved_at,
            decision_comment: r.decision_comment,
            paid_by_name: r.paid_by_name,
            paid_at: r.paid_at,
            cancelled_by_name: r.cancelled_by_name,
            cancelled_at: r.cancelled_at,
            cancel_reason: r.cancel_reason,
            version: r.version,
            suppliers: r.suppliers.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RunSummaryDto {
    pub id: Uuid,
    pub code: String,
    pub status: RunStatusDto,
    pub journal_name: String,
    pub pay_date: String,
    pub due_by: String,
    pub total: String,
    pub supplier_count: i64,
    pub bill_count: i64,
    pub proposed_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub proposed_at: OffsetDateTime,
}

impl From<RunSummary> for RunSummaryDto {
    fn from(r: RunSummary) -> Self {
        Self {
            id: r.id.as_uuid(),
            code: r.code,
            status: r.status.into(),
            journal_name: r.journal_name,
            pay_date: r.pay_date.to_string(),
            due_by: r.due_by.to_string(),
            total: r.total.to_string(),
            supplier_count: r.supplier_count,
            bill_count: r.bill_count,
            proposed_by_name: r.proposed_by_name,
            proposed_at: r.proposed_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RunPage {
    pub items: Vec<RunSummaryDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RunQuery {
    pub status: Option<RunStatusDto>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateRunRequest {
    /// An active bank or M-Pesa journal; its money account pays.
    pub journal_id: Uuid,
    /// `YYYY-MM-DD`: the day the payments are dated.
    pub pay_date: String,
    /// `YYYY-MM-DD`: bills due on or before this day.
    pub due_by: String,
    /// The bills to pay, each for its whole balance due; every bill due by `due_by` when left
    /// out.
    pub bill_ids: Option<Vec<Uuid>>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RunStepRequest {
    pub expected_version: i32,
    /// Approving: optional. Sending back (`reject`) or cancelling: required, the reason.
    pub comment: Option<String>,
    /// Paying: the bank's or M-Pesa's reference per supplier, where there is one.
    pub references: Option<Vec<PaymentReferenceDto>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PaymentReferenceDto {
    pub supplier_id: Uuid,
    /// 1-100 characters, as the bank or M-Pesa gave it.
    pub reference: String,
}

/// A step on a payment run.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunStepDto {
    Approve,
    Reject,
    Cancel,
    Pay,
}
