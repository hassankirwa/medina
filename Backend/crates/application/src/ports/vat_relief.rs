//! VAT bad-debt relief store (finance gaps G4).

use medina_domain::finance::entry::EntryDraft;
use medina_domain::finance::money::Money;
use medina_domain::finance::vat_relief::{ReliefGround, VatReliefStatus};
use medina_domain::shared::ids::{FinanceEntryId, OrganizationId, UserId};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// What a written-off invoice carried, for working out its VAT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReliefBasis {
    pub line_no: i16,
    pub document: String,
    pub invoice_date: Date,
    pub invoice_gross: Money,
    /// Zero for opening invoices (no VAT breakdown).
    pub invoice_vat: Money,
    pub written_off: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VatReliefLine {
    pub basis: ReliefBasis,
    pub vat: Money,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VatRelief {
    pub id: Uuid,
    pub write_off_id: Uuid,
    /// VR-2026-00001, once claimed.
    pub code: Option<String>,
    pub ground: ReliefGround,
    pub note: Option<String>,
    pub amount: Money,
    pub status: VatReliefStatus,
    pub requested_by: UserId,
    pub requested_by_name: String,
    pub requested_at: OffsetDateTime,
    pub decided_by_name: Option<String>,
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    pub entry_id: Option<FinanceEntryId>,
    pub outcome_by_name: Option<String>,
    pub outcome_at: Option<OffsetDateTime>,
    pub outcome_note: Option<String>,
    pub outcome_entry_id: Option<FinanceEntryId>,
    pub lines: Vec<VatReliefLine>,
    pub version: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVatRelief {
    pub id: Uuid,
    pub write_off_id: Uuid,
    pub ground: ReliefGround,
    pub note: Option<String>,
    pub amount: Money,
    pub lines: Vec<VatReliefLine>,
}

/// A step on a claim. Entries are built by the application; `None` only on a replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VatReliefStep<'a> {
    /// The director approves: posts the relief entry (VR-YYYY-NNNNN).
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
    /// KRA refunded it: posts the refund entry.
    Refund {
        entry: Option<&'a EntryDraft>,
        note: Option<&'a str>,
    },
    /// KRA refused it: the relief entry is reversed on `date`.
    Refuse {
        date: Date,
        note: &'a str,
    },
}

pub trait VatReliefStore: Send + Sync {
    /// The write-off's invoices with their gross, VAT and date.
    fn relief_basis(
        &self,
        organization: OrganizationId,
        write_off: Uuid,
    ) -> impl Future<Output = AppResult<Vec<ReliefBasis>>> + Send;

    fn replayed_relief(
        &self,
        meta: &CommandMeta,
    ) -> impl Future<Output = AppResult<Option<VatRelief>>> + Send;

    /// Asks for relief under the write-off's lock: it must be posted with no live claim
    /// (`VAT_RELIEF_LIVE`).
    fn create_relief(
        &self,
        meta: &CommandMeta,
        new: &NewVatRelief,
    ) -> impl Future<Output = AppResult<VatRelief>> + Send;

    fn step_relief(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        step: VatReliefStep<'_>,
    ) -> impl Future<Output = AppResult<VatRelief>> + Send;

    fn get_relief(
        &self,
        organization: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<VatRelief>>> + Send;
}
