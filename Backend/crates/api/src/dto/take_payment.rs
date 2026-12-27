//! Take payment (plan `finance-revision` section 6, F4).

use medina_application::ports::take_payment::{PaymentTaking, TakingLine};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

/// One step that pays the order: any of balance, M-Pesa codes and cash.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TakePaymentRequest {
    /// From the customer's confirmed balance at this branch, KES.
    #[schema(example = "1000.00")]
    pub balance: Option<String>,
    /// The codes (or whole messages) the customer reads out; at most 5.
    #[serde(default)]
    pub mpesa_codes: Vec<String>,
    /// Cash handed over, KES.
    #[schema(example = "2000.00")]
    pub cash: Option<String>,
    /// Leave the change on the customer's account instead of giving it back.
    #[serde(default)]
    pub keep_change: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UndoPaymentRequest {
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentTakingLineDto {
    pub line_no: i16,
    /// `balance`, `mpesa` or `cash`.
    pub method: String,
    /// Recorded (M-Pesa: what arrived; cash: handed over less change given back) or, for the
    /// balance, used.
    pub amount: String,
    /// Of it, set aside for the order.
    pub held: String,
    pub tendered: Option<String>,
    pub payment_id: Option<Uuid>,
    pub payment_code: Option<String>,
    pub reference: Option<String>,
}

impl From<TakingLine> for PaymentTakingLineDto {
    fn from(l: TakingLine) -> Self {
        Self {
            line_no: l.line_no,
            method: l.method,
            amount: l.amount.to_string(),
            held: l.held.to_string(),
            tendered: l.tendered.map(|t| t.to_string()),
            payment_id: l.payment_id.map(|p| p.as_uuid()),
            payment_code: l.payment_code,
            reference: l.reference,
        }
    }
}

/// One receipt.
#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentTakingDto {
    pub id: Uuid,
    #[schema(example = "PT-MAIN-000001")]
    pub reference: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub order_id: Uuid,
    pub order_number: i32,
    pub customer_id: Uuid,
    pub customer_name: String,
    /// What the order still had to pay, VAT included.
    pub due: String,
    pub change_given: String,
    pub on_account: String,
    /// `taken` or `undone`.
    pub status: String,
    pub taken_by: Uuid,
    pub taken_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub taken_at: OffsetDateTime,
    pub undone_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub undone_at: Option<OffsetDateTime>,
    pub undo_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<PaymentTakingLineDto>,
}

impl From<PaymentTaking> for PaymentTakingDto {
    fn from(t: PaymentTaking) -> Self {
        Self {
            id: t.id,
            reference: t.reference,
            branch_id: t.branch_id.as_uuid(),
            branch_name: t.branch_name,
            order_id: t.order_id.as_uuid(),
            order_number: t.order_number,
            customer_id: t.customer_id.as_uuid(),
            customer_name: t.customer_name,
            due: t.due.to_string(),
            change_given: t.change_given.to_string(),
            on_account: t.on_account.to_string(),
            status: t.status,
            taken_by: t.taken_by.as_uuid(),
            taken_by_name: t.taken_by_name,
            taken_at: t.taken_at,
            undone_by_name: t.undone_by_name,
            undone_at: t.undone_at,
            undo_reason: t.undo_reason,
            version: t.version,
            lines: t.lines.into_iter().map(Into::into).collect(),
        }
    }
}
