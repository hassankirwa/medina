//! Write-off DTOs (plan `finance` phase 8.4).

use medina_application::ports::write_offs::{Evidence, WriteOff, WriteOffLine};
use medina_application::write_offs::{WriteOffAction, WriteOffInput, WriteOffLineInput};
use medina_domain::finance::write_off::WriteOffStatus;
use medina_domain::shared::ids::{CustomerId, FinanceLineId};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// Where a write-off stands: requested (waiting for the director), posted, rejected,
/// withdrawn, or reversed (the invoices are open again).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WriteOffStatusDto {
    Requested,
    Posted,
    Rejected,
    Withdrawn,
    Reversed,
}

impl From<WriteOffStatus> for WriteOffStatusDto {
    fn from(s: WriteOffStatus) -> Self {
        match s {
            WriteOffStatus::Requested => Self::Requested,
            WriteOffStatus::Posted => Self::Posted,
            WriteOffStatus::Rejected => Self::Rejected,
            WriteOffStatus::Withdrawn => Self::Withdrawn,
            WriteOffStatus::Reversed => Self::Reversed,
        }
    }
}

impl From<WriteOffStatusDto> for WriteOffStatus {
    fn from(s: WriteOffStatusDto) -> Self {
        match s {
            WriteOffStatusDto::Requested => Self::Requested,
            WriteOffStatusDto::Posted => Self::Posted,
            WriteOffStatusDto::Rejected => Self::Rejected,
            WriteOffStatusDto::Withdrawn => Self::Withdrawn,
            WriteOffStatusDto::Reversed => Self::Reversed,
        }
    }
}

/// A step on a write-off: the director approves (posts) or rejects; the requester or finance
/// withdraws; finance reverses a posted one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WriteOffStepDto {
    Approve,
    Reject,
    Withdraw,
    Reverse,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WriteOffQuery {
    pub status: Option<WriteOffStatusDto>,
    pub customer_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteOffLineRequest {
    /// The invoice's receivable line, as the customer's open invoices list it.
    pub line_id: Uuid,
    /// At most what is still due.
    #[schema(example = "1856.00")]
    pub amount: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateWriteOffRequest {
    pub customer_id: Uuid,
    /// Why the debt is lost, 1-1000 characters.
    #[schema(example = "Pharmacy closed in March; owner cannot be traced")]
    pub reason: String,
    pub lines: Vec<WriteOffLineRequest>,
}

impl From<&CreateWriteOffRequest> for WriteOffInput {
    fn from(r: &CreateWriteOffRequest) -> Self {
        Self {
            customer: CustomerId::from_uuid(r.customer_id),
            reason: r.reason.clone(),
            lines: r
                .lines
                .iter()
                .map(|l| WriteOffLineInput {
                    line_id: FinanceLineId::from_uuid(l.line_id),
                    amount: l.amount.clone(),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteOffStepRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    /// Required to reject (why) and to reverse (the reason); optional otherwise.
    pub comment: Option<String>,
    /// A reversal's date (2026-12-10); today when absent.
    #[schema(example = "2026-12-10")]
    pub date: Option<String>,
}

impl WriteOffStepDto {
    pub fn action(self) -> Option<WriteOffAction> {
        match self {
            Self::Approve => Some(WriteOffAction::Approve),
            Self::Reject => Some(WriteOffAction::Reject),
            Self::Withdraw => Some(WriteOffAction::Withdraw),
            Self::Reverse => None,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WriteOffLineDto {
    pub line_no: i16,
    pub line_id: Uuid,
    /// INV-2026-00141, an opening invoice's number or the entry's code.
    pub document: String,
    pub amount: String,
    /// Still due on the invoice now.
    pub balance_due: Option<String>,
}

impl From<WriteOffLine> for WriteOffLineDto {
    fn from(l: WriteOffLine) -> Self {
        Self {
            line_no: l.line_no,
            line_id: l.debit_line_id.as_uuid(),
            document: l.document,
            amount: l.amount.to_string(),
            balance_due: l.balance_due.map(|m| m.to_string()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WriteOffEvidenceDto {
    pub id: Uuid,
    pub file_name: String,
    /// `application/pdf`, `image/jpeg` or `image/png`.
    pub content_type: String,
    pub size_bytes: i32,
    pub uploaded_by: Uuid,
    pub uploaded_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub uploaded_at: OffsetDateTime,
}

impl From<Evidence> for WriteOffEvidenceDto {
    fn from(e: Evidence) -> Self {
        Self {
            id: e.id,
            file_name: e.file_name,
            content_type: e.content_type,
            size_bytes: e.size_bytes,
            uploaded_by: e.uploaded_by.as_uuid(),
            uploaded_by_name: e.uploaded_by_name,
            uploaded_at: e.uploaded_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WriteOffDto {
    pub id: Uuid,
    /// WO-2026-00001, once posted.
    pub code: Option<String>,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub branch_id: Uuid,
    pub reason: String,
    /// The total written off: Dr 6100 Bad debts, Cr 1100 Receivables.
    pub amount: String,
    pub status: WriteOffStatusDto,
    pub requested_by: Uuid,
    pub requested_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub write_off_date: Option<String>,
    pub entry_id: Option<Uuid>,
    pub reversed_by: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub reversed_at: Option<OffsetDateTime>,
    pub reverse_reason: Option<String>,
    pub reversal_entry_id: Option<Uuid>,
    pub lines: Vec<WriteOffLineDto>,
    pub evidence: Vec<WriteOffEvidenceDto>,
    /// VAT relief claims on it, newest first.
    pub relief: Vec<crate::dto::vat_relief::VatReliefDto>,
    pub version: i32,
}

impl From<WriteOff> for WriteOffDto {
    fn from(w: WriteOff) -> Self {
        Self {
            id: w.id,
            code: w.code,
            customer_id: w.customer_id.as_uuid(),
            customer_code: w.customer_code,
            customer_name: w.customer_name,
            branch_id: w.branch_id.as_uuid(),
            reason: w.reason,
            amount: w.amount.to_string(),
            status: w.status.into(),
            requested_by: w.requested_by.as_uuid(),
            requested_by_name: w.requested_by_name,
            requested_at: w.requested_at,
            decided_by: w.decided_by.map(|u| u.as_uuid()),
            decided_by_name: w.decided_by_name,
            decided_at: w.decided_at,
            decision_comment: w.decision_comment,
            write_off_date: w.write_off_date.map(|d| d.to_string()),
            entry_id: w.entry_id.map(|e| e.as_uuid()),
            reversed_by: w.reversed_by.map(|u| u.as_uuid()),
            reversed_at: w.reversed_at,
            reverse_reason: w.reverse_reason,
            reversal_entry_id: w.reversal_entry_id.map(|e| e.as_uuid()),
            lines: w.lines.into_iter().map(Into::into).collect(),
            evidence: w.evidence.into_iter().map(Into::into).collect(),
            relief: w.relief.into_iter().map(Into::into).collect(),
            version: w.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WriteOffPage {
    /// Newest first.
    pub items: Vec<WriteOffDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct EvidenceUploadQuery {
    /// The file's name, as the person's computer had it.
    pub file_name: String,
}
