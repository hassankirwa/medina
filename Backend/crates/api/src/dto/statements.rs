//! M-Pesa and bank statement shapes and the cheque register (plan `finance` phase 6; designs
//! F7, F8). Money is a string with two places, money out negative; dates are `YYYY-MM-DD`.

use medina_application::ports::statement_matching::{
    Cheque, LineStatus, MatchReason, StatementImport, StatementLine,
};
use medina_application::statement_files::StatementSource;
use medina_application::statement_matching::ImportResult;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::dto::customer_payments::{PaymentAllocationRequest, PaymentReversalKindDto};
use medina_application::ports::customer_payments::ReversalKind;

fn money(d: medina_domain::shared::amount::Decimal) -> String {
    format!("{d:.2}")
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatementSourceDto {
    Mpesa,
    Bank,
}

impl From<StatementSource> for StatementSourceDto {
    fn from(s: StatementSource) -> Self {
        match s {
            StatementSource::Mpesa => Self::Mpesa,
            StatementSource::Bank => Self::Bank,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatementLineStatusDto {
    /// Nothing found: finance matches it or sets it aside.
    Unmatched,
    /// A customer, or a returned cheque, is proposed: finance confirms it.
    Suggested,
    /// A customer payment stands for it.
    Matched,
    /// It returned a cheque: the cheque payment was reversed.
    Bounced,
    /// Not a customer's money, with a reason.
    SetAside,
    /// One side of a transfer between Medina's own accounts.
    Transfer,
    /// A refund to a customer leaving the account.
    Refund,
}

impl From<LineStatus> for StatementLineStatusDto {
    fn from(s: LineStatus) -> Self {
        match s {
            LineStatus::Unmatched => Self::Unmatched,
            LineStatus::Suggested => Self::Suggested,
            LineStatus::Matched => Self::Matched,
            LineStatus::Bounced => Self::Bounced,
            LineStatus::SetAside => Self::SetAside,
            LineStatus::Transfer => Self::Transfer,
            LineStatus::Refund => Self::Refund,
        }
    }
}

impl From<StatementLineStatusDto> for LineStatus {
    fn from(s: StatementLineStatusDto) -> Self {
        match s {
            StatementLineStatusDto::Unmatched => Self::Unmatched,
            StatementLineStatusDto::Suggested => Self::Suggested,
            StatementLineStatusDto::Matched => Self::Matched,
            StatementLineStatusDto::Bounced => Self::Bounced,
            StatementLineStatusDto::SetAside => Self::SetAside,
            StatementLineStatusDto::Transfer => Self::Transfer,
            StatementLineStatusDto::Refund => Self::Refund,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchReasonDto {
    /// A payment with the line's reference was recorded already.
    Reference,
    /// The M-Pesa account number is the customer's code.
    AccountRef,
    /// The bank details hold the customer's code.
    CodeInDetails,
    /// The payer's phone is a contact of the customer.
    Phone,
    /// The bank details hold the customer's name.
    Name,
    /// Money out naming a cheque the customer paid with.
    Bounce,
    /// Finance chose the customer.
    ByHand,
}

impl From<MatchReason> for MatchReasonDto {
    fn from(r: MatchReason) -> Self {
        match r {
            MatchReason::Reference => Self::Reference,
            MatchReason::AccountRef => Self::AccountRef,
            MatchReason::CodeInDetails => Self::CodeInDetails,
            MatchReason::Phone => Self::Phone,
            MatchReason::Name => Self::Name,
            MatchReason::Bounce => Self::Bounce,
            MatchReason::ByHand => Self::ByHand,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementFileLineDto {
    pub id: Uuid,
    pub import_id: Uuid,
    pub journal_id: Uuid,
    pub journal_name: String,
    pub source: StatementSourceDto,
    /// The file's row.
    pub row: u32,
    pub date: String,
    /// `HH:MM:SS` when the file gives it.
    pub time: Option<String>,
    /// The M-Pesa receipt or the bank's reference.
    pub reference: String,
    pub details: Option<String>,
    /// `+2547…`, when the file gives the whole number.
    pub payer_phone: Option<String>,
    pub payer_name: Option<String>,
    /// The M-Pesa account number the payer typed.
    pub account_ref: Option<String>,
    /// Money in above zero, money out below.
    #[schema(example = "30000.00")]
    pub amount: String,
    pub status: StatementLineStatusDto,
    pub customer_id: Option<Uuid>,
    pub customer_code: Option<String>,
    pub customer_name: Option<String>,
    pub reason: Option<MatchReasonDto>,
    /// How sure the suggestion or match is, in percent.
    pub confidence: Option<i16>,
    /// The payment that stands for it (matched), or the cheque it returns (bounce).
    pub payment_id: Option<Uuid>,
    pub payment_code: Option<String>,
    pub set_aside_reason: Option<String>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    /// What is still to match: the line less its live split parts while unmatched or
    /// suggested; 0.00 once decided.
    #[schema(example = "30000.00")]
    pub open_amount: String,
    /// The payments the line was split into, live and undone, oldest first.
    pub parts: Vec<StatementLinePartDto>,
    pub version: i32,
}

/// One customer's share of a split line.
#[derive(Debug, Serialize, ToSchema)]
pub struct StatementLinePartDto {
    pub payment_id: Uuid,
    pub payment_code: String,
    pub customer_id: Uuid,
    pub customer_name: String,
    pub amount: String,
    /// When its payment was reversed as entered in error.
    #[serde(with = "time::serde::rfc3339::option")]
    pub undone_at: Option<OffsetDateTime>,
}

/// A customer's share in a split.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StatementLinePartRequest {
    pub customer_id: Uuid,
    #[schema(example = "12000.00")]
    pub amount: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StatementLineSplitRequest {
    pub expected_version: i32,
    /// Each customer once, adding up to what is open on the line (at least two when nothing
    /// is matched yet).
    pub parts: Vec<StatementLinePartRequest>,
}

impl From<StatementLine> for StatementFileLineDto {
    fn from(l: StatementLine) -> Self {
        let open_amount = money(l.open_amount());
        Self {
            id: l.id.as_uuid(),
            import_id: l.import_id.as_uuid(),
            journal_id: l.journal_id.as_uuid(),
            journal_name: l.journal_name,
            source: l.source.into(),
            row: l.row,
            date: l.date.to_string(),
            time: l
                .time
                .map(|t| format!("{:02}:{:02}:{:02}", t.hour(), t.minute(), t.second())),
            reference: l.reference,
            details: l.details,
            payer_phone: l.payer_phone,
            payer_name: l.payer_name,
            account_ref: l.account_ref,
            amount: money(l.amount),
            status: l.status.into(),
            customer_id: l.customer_id.map(|c| c.as_uuid()),
            customer_code: l.customer_code,
            customer_name: l.customer_name,
            reason: l.reason.map(Into::into),
            confidence: l.confidence,
            payment_id: l.payment_id.map(|p| p.as_uuid()),
            payment_code: l.payment_code,
            set_aside_reason: l.set_aside_reason,
            decided_by_name: l.decided_by_name,
            decided_at: l.decided_at,
            open_amount,
            parts: l
                .parts
                .into_iter()
                .map(|p| StatementLinePartDto {
                    payment_id: p.payment_id.as_uuid(),
                    payment_code: p.payment_code,
                    customer_id: p.customer_id.as_uuid(),
                    customer_name: p.customer_name,
                    amount: money(p.amount),
                    undone_at: p.undone_at,
                })
                .collect(),
            version: l.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct UnreadableRowDto {
    pub row: u32,
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementImportDto {
    pub id: Uuid,
    pub source: StatementSourceDto,
    pub journal_id: Uuid,
    pub journal_name: String,
    pub file_name: String,
    /// Lines read from the file.
    pub lines_read: u32,
    /// New lines kept.
    pub lines_new: u32,
    /// Lines imported before (an overlapping statement), skipped.
    pub lines_skipped: u32,
    /// Rows not read: not completed, or unreadable.
    pub unreadable: Vec<UnreadableRowDto>,
    pub imported_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub imported_at: OffsetDateTime,
    /// The lines this file brought in, as matched. Empty in lists.
    pub lines: Vec<StatementFileLineDto>,
}

impl From<StatementImport> for StatementImportDto {
    fn from(i: StatementImport) -> Self {
        Self {
            id: i.id.as_uuid(),
            source: i.source.into(),
            journal_id: i.journal_id.as_uuid(),
            journal_name: i.journal_name,
            file_name: i.file_name,
            lines_read: i.lines_read,
            lines_new: i.lines_new,
            lines_skipped: i.lines_skipped,
            unreadable: i
                .unreadable
                .into_iter()
                .map(|u| UnreadableRowDto {
                    row: u.row,
                    reason: u.reason,
                })
                .collect(),
            imported_by_name: i.imported_by_name,
            imported_at: i.imported_at,
            lines: Vec::new(),
        }
    }
}

impl From<ImportResult> for StatementImportDto {
    fn from(r: ImportResult) -> Self {
        let mut dto = Self::from(r.import);
        dto.lines = r.lines.into_iter().map(Into::into).collect();
        dto
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementImportPage {
    pub items: Vec<StatementImportDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementLinePage {
    pub items: Vec<StatementFileLineDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatementImportQuery {
    /// The M-Pesa or bank journal the statement is for.
    pub journal_id: Uuid,
    /// `.csv`, `.xlsx` or `.xls` decides how it is read.
    #[param(example = "mpesa-statement-10-dec-2026.csv")]
    pub file_name: String,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatementImportPageQuery {
    pub journal_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatementLineQuery {
    pub journal_id: Option<Uuid>,
    pub import_id: Option<Uuid>,
    pub status: Option<StatementLineStatusDto>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StatementLineMatchRequest {
    pub expected_version: i32,
    /// Blank: the suggested customer.
    pub customer_id: Option<Uuid>,
    /// Blank: oldest invoice first.
    pub allocations: Option<Vec<PaymentAllocationRequest>>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StatementLineBounceRequest {
    pub expected_version: i32,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StatementLineSetAsideRequest {
    pub expected_version: i32,
    /// Why it is no customer's money (bank charges, a transfer between accounts). Up to 500.
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ChequeDto {
    pub payment_id: Uuid,
    pub payment_code: String,
    /// The cheque number.
    pub number: String,
    pub bank: Option<String>,
    pub customer_id: Uuid,
    pub customer_name: String,
    pub amount: String,
    pub received_on: String,
    pub banked_on: Option<String>,
    pub cleared_on: Option<String>,
    /// When the cheque payment was reversed because the cheque bounced (reversal kind
    /// `bounced` only).
    #[serde(with = "time::serde::rfc3339::option")]
    pub bounced_at: Option<OffsetDateTime>,
    /// When the payment was reversed, for either reason.
    #[serde(with = "time::serde::rfc3339::option")]
    pub reversed_at: Option<OffsetDateTime>,
    /// Why it was reversed; null while it stands.
    pub reversal_kind: Option<PaymentReversalKindDto>,
    pub version: i32,
}

impl From<Cheque> for ChequeDto {
    fn from(c: Cheque) -> Self {
        Self {
            payment_id: c.payment_id.as_uuid(),
            payment_code: c.payment_code,
            number: c.number,
            bank: c.bank,
            customer_id: c.customer_id.as_uuid(),
            customer_name: c.customer_name,
            amount: money(c.amount),
            received_on: c.received_on.to_string(),
            banked_on: c.banked_on.map(|d| d.to_string()),
            cleared_on: c.cleared_on.map(|d| d.to_string()),
            bounced_at: c
                .reversal_kind
                .filter(|k| *k == ReversalKind::Bounced)
                .and(c.reversed_at),
            reversed_at: c.reversed_at,
            reversal_kind: c.reversal_kind.map(Into::into),
            version: c.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ChequePage {
    pub items: Vec<ChequeDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ChequeQuery {
    /// Only cheques not yet cleared nor bounced.
    pub open: Option<bool>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChequeStepDto {
    Banked,
    Cleared,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChequeStepRequest {
    pub expected_version: i32,
    /// Blank: today. Never in the future.
    pub date: Option<String>,
}
