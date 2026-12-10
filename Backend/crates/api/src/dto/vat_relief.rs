//! VAT bad-debt relief DTOs (finance gaps G4).

use medina_application::ports::vat_relief::{VatRelief, VatReliefLine};
use medina_domain::finance::vat_relief::{ReliefGround, VatReliefStatus};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// Where a claim stands: requested (waiting for the director), claimed (relief posted),
/// rejected, withdrawn, refunded (KRA paid it) or refused (KRA said no; the relief is reversed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VatReliefStatusDto {
    Requested,
    Claimed,
    Rejected,
    Withdrawn,
    Refunded,
    Refused,
}

impl From<VatReliefStatus> for VatReliefStatusDto {
    fn from(s: VatReliefStatus) -> Self {
        match s {
            VatReliefStatus::Requested => Self::Requested,
            VatReliefStatus::Claimed => Self::Claimed,
            VatReliefStatus::Rejected => Self::Rejected,
            VatReliefStatus::Withdrawn => Self::Withdrawn,
            VatReliefStatus::Refunded => Self::Refunded,
            VatReliefStatus::Refused => Self::Refused,
        }
    }
}

/// Why the VAT is relieved: the invoices are older than the setting's `relief_years`, or the
/// customer is insolvent (with evidence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReliefGroundDto {
    Age,
    Insolvency,
}

impl From<ReliefGround> for ReliefGroundDto {
    fn from(g: ReliefGround) -> Self {
        match g {
            ReliefGround::Age => Self::Age,
            ReliefGround::Insolvency => Self::Insolvency,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VatReliefLineDto {
    pub document: String,
    pub invoice_date: String,
    pub invoice_gross: String,
    /// 0.00 for opening invoices (no VAT breakdown).
    pub invoice_vat: String,
    pub written_off: String,
    /// The invoice's VAT times the written-off share of its gross, in cents.
    pub vat: String,
}

impl From<VatReliefLine> for VatReliefLineDto {
    fn from(l: VatReliefLine) -> Self {
        Self {
            document: l.basis.document,
            invoice_date: l.basis.invoice_date.to_string(),
            invoice_gross: l.basis.invoice_gross.to_string(),
            invoice_vat: l.basis.invoice_vat.to_string(),
            written_off: l.basis.written_off.to_string(),
            vat: l.vat.to_string(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct VatReliefDto {
    pub id: Uuid,
    pub write_off_id: Uuid,
    /// VR-2026-00001, once claimed.
    pub code: Option<String>,
    pub ground: ReliefGroundDto,
    /// What the evidence is (required for insolvency).
    pub note: Option<String>,
    /// The VAT relieved: Dr 2215 VAT bad-debt relief, Cr 6100 Bad debts.
    pub amount: String,
    pub status: VatReliefStatusDto,
    pub requested_by: Uuid,
    pub requested_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub entry_id: Option<Uuid>,
    pub outcome_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub outcome_at: Option<OffsetDateTime>,
    pub outcome_note: Option<String>,
    /// The refund entry, or the relief's reversal.
    pub outcome_entry_id: Option<Uuid>,
    pub lines: Vec<VatReliefLineDto>,
    pub version: i32,
}

impl From<VatRelief> for VatReliefDto {
    fn from(r: VatRelief) -> Self {
        Self {
            id: r.id,
            write_off_id: r.write_off_id,
            code: r.code,
            ground: r.ground.into(),
            note: r.note,
            amount: r.amount.to_string(),
            status: r.status.into(),
            requested_by: r.requested_by.as_uuid(),
            requested_by_name: r.requested_by_name,
            requested_at: r.requested_at,
            decided_by_name: r.decided_by_name,
            decided_at: r.decided_at,
            decision_comment: r.decision_comment,
            entry_id: r.entry_id.map(|e| e.as_uuid()),
            outcome_by_name: r.outcome_by_name,
            outcome_at: r.outcome_at,
            outcome_note: r.outcome_note,
            outcome_entry_id: r.outcome_entry_id.map(|e| e.as_uuid()),
            lines: r.lines.into_iter().map(Into::into).collect(),
            version: r.version,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VatReliefRequest {
    /// `age` or `insolvency`.
    pub ground: String,
    /// Required for insolvency: what the evidence is (a gazette notice, a liquidator's letter).
    pub note: Option<String>,
}

/// A step on a claim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum VatReliefStepDto {
    Approve,
    Reject,
    Withdraw,
    Refunded,
    Refused,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct VatReliefStepRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    /// Required to reject (why) and when KRA refused (what KRA said); optional otherwise.
    pub comment: Option<String>,
    /// When KRA refunded or refused (2026-12-10); today when absent.
    #[schema(example = "2026-12-10")]
    pub date: Option<String>,
    /// The bank or M-Pesa journal the refund came into; the first bank journal when absent.
    pub journal_id: Option<Uuid>,
}
