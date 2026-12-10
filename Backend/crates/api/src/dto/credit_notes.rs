//! Credit note shapes (plan `finance` phase 7.5; design F4). Money is strings, VAT-exclusive
//! unless named gross; dates are `YYYY-MM-DD`.

use medina_application::credit_notes::{CreditAction, CreditLineInput, CreditNoteInput};
use medina_application::ports::credit_notes::{CreditNote, CreditNoteLine};
use medina_domain::finance::credit_note::{CreditNoteStatus, CreditReason};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

macro_rules! mirror {
    ($(#[$meta:meta])* $dto:ident <=> $domain:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $dto { $($variant),+ }

        impl From<$domain> for $dto {
            fn from(v: $domain) -> Self {
                match v { $($domain::$variant => Self::$variant),+ }
            }
        }

        impl From<$dto> for $domain {
            fn from(v: $dto) -> Self {
                match v { $($dto::$variant => Self::$variant),+ }
            }
        }
    };
}

mirror!(
    /// `price_correction` credits an amount (finance only); `damage` and `short_delivery` credit
    /// units at the invoice's price (finance or a sales supervisor).
    CreditReasonDto <=> CreditReason { PriceCorrection, Damage, ShortDelivery }
);
mirror!(
    /// `draft` → `awaiting_approval` → `posted`; `sent_back` (edit and submit again) or
    /// `cancelled` before posting; `reversed` once a posted note's entry is reversed (it no longer
    /// credits the invoice).
    CreditNoteStatusDto <=> CreditNoteStatus { Draft, AwaitingApproval, SentBack, Posted, Cancelled, Reversed }
);
mirror!(
    /// `submit` (the maker), `approve` and `send_back` (the director, never the maker; approval
    /// posts it), `cancel` (the maker or finance, before posting).
    CreditNoteStepDto <=> CreditAction { Submit, Approve, SendBack, Cancel }
);

#[derive(Debug, Clone, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CreditNoteQuery {
    pub status: Option<CreditNoteStatusDto>,
    pub customer_id: Option<Uuid>,
    pub invoice_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditNoteLineDto {
    pub line_no: i16,
    pub invoice_line_no: i16,
    pub product_name: String,
    pub unit_code: String,
    /// Units credited; 0 for a price correction.
    pub quantity: i64,
    pub net: String,
    pub vat: String,
    pub gross: String,
    /// The invoice line's code and rate.
    pub tax_code: String,
    pub tax_rate: Option<String>,
}

impl From<CreditNoteLine> for CreditNoteLineDto {
    fn from(l: CreditNoteLine) -> Self {
        Self {
            line_no: l.line_no,
            invoice_line_no: l.invoice_line_no,
            product_name: l.product_name,
            unit_code: l.unit_code,
            quantity: l.quantity,
            net: l.net.to_string(),
            vat: l.vat.to_string(),
            gross: l.gross.to_string(),
            tax_code: l.tax_code,
            tax_rate: l.tax_rate.map(|r| r.normalize().to_string()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditNoteDto {
    pub id: Uuid,
    pub status: CreditNoteStatusDto,
    /// CN-2026-00001, once posted.
    pub code: Option<String>,
    pub invoice_id: Uuid,
    pub invoice_code: Option<String>,
    pub customer_id: Uuid,
    pub customer_name: String,
    pub site_id: Uuid,
    pub site_name: String,
    pub reason: CreditReasonDto,
    pub note: String,
    pub net: String,
    pub vat: String,
    pub gross: String,
    pub created_by: Uuid,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub submitted_at: Option<OffsetDateTime>,
    pub decided_by: Option<Uuid>,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    /// The approver's comment, or why it was sent back.
    pub decision_comment: Option<String>,
    /// The posting date.
    pub credit_date: Option<String>,
    pub entry_id: Option<Uuid>,
    pub entry_code: Option<String>,
    /// Matched to the invoice when posted.
    pub applied: Option<String>,
    /// The rest of the gross, left on the customer's account.
    pub on_account: Option<String>,
    pub cancel_reason: Option<String>,
    pub version: i32,
    /// Empty in lists.
    pub lines: Vec<CreditNoteLineDto>,
}

impl From<CreditNote> for CreditNoteDto {
    fn from(n: CreditNote) -> Self {
        Self {
            id: n.id,
            status: n.status.into(),
            code: n.code,
            invoice_id: n.invoice_id.as_uuid(),
            invoice_code: n.invoice_code,
            customer_id: n.customer_id.as_uuid(),
            customer_name: n.customer_name,
            site_id: n.site_id.as_uuid(),
            site_name: n.site_name,
            reason: n.reason.into(),
            note: n.note,
            net: n.net.to_string(),
            vat: n.vat.to_string(),
            gross: n.gross.to_string(),
            created_by: n.created_by.as_uuid(),
            created_by_name: n.created_by_name,
            created_at: n.created_at,
            submitted_at: n.submitted_at,
            decided_by: n.decided_by.map(|u| u.as_uuid()),
            decided_by_name: n.decided_by_name,
            decided_at: n.decided_at,
            decision_comment: n.decision_comment,
            credit_date: n.credit_date.map(|d| d.to_string()),
            entry_id: n.entry_id.map(|e| e.as_uuid()),
            entry_code: n.entry_code,
            applied: n.applied.map(|a| a.to_string()),
            on_account: n
                .applied
                .and_then(|a| n.gross.checked_sub(a))
                .map(|m| m.to_string()),
            cancel_reason: n.cancel_reason,
            version: n.version,
            lines: n.lines.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditNotePage {
    /// Newest first.
    pub items: Vec<CreditNoteDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreditNoteLineRequest {
    /// The invoice line credited (`line_no` on the invoice), once per note.
    pub invoice_line_no: i16,
    /// Damage or short delivery: units, above 0.
    pub quantity: Option<i64>,
    /// Price correction: the VAT-exclusive amount, such as "150.00".
    pub net: Option<String>,
}

impl From<&CreditNoteLineRequest> for CreditLineInput {
    fn from(l: &CreditNoteLineRequest) -> Self {
        Self {
            invoice_line_no: l.invoice_line_no,
            quantity: l.quantity,
            net: l.net.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCreditNoteRequest {
    /// An issued invoice.
    pub invoice_id: Uuid,
    pub reason: CreditReasonDto,
    /// What happened, 1-1000 characters.
    pub note: String,
    /// 1-500 lines.
    pub lines: Vec<CreditNoteLineRequest>,
}

impl From<&CreateCreditNoteRequest> for CreditNoteInput {
    fn from(r: &CreateCreditNoteRequest) -> Self {
        Self {
            reason: r.reason.into(),
            note: r.note.clone(),
            lines: r.lines.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCreditNoteRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    pub reason: CreditReasonDto,
    pub note: String,
    pub lines: Vec<CreditNoteLineRequest>,
}

impl From<&UpdateCreditNoteRequest> for CreditNoteInput {
    fn from(r: &UpdateCreditNoteRequest) -> Self {
        Self {
            reason: r.reason.into(),
            note: r.note.clone(),
            lines: r.lines.iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreditNoteStepRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    /// Approving: optional. Sending back or cancelling: required, the reason.
    pub comment: Option<String>,
}
