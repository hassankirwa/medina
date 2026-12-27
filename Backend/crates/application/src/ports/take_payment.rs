//! Storage for Take payment (plan `finance-revision` section 6, F4; migration
//! `20261226000014_take_payment`).

use std::future::Future;

use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, OrganizationId, PaymentReceiptId, SalesOrderId, UserId,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;
use crate::ports::customer_payments::NewPayment;

/// One M-Pesa payment confirmed by its code in the step.
#[derive(Debug, Clone)]
pub struct TakeMpesa {
    pub receipt: PaymentReceiptId,
    pub code: String,
    pub payment: NewPayment,
    pub held: Money,
}

/// The cash handed over.
#[derive(Debug, Clone)]
pub struct TakeCash {
    pub payment: NewPayment,
    pub tendered: Money,
    pub held: Money,
}

/// One step, checked: every line, what it holds for the order, and what was due when read.
#[derive(Debug, Clone)]
pub struct TakePlan {
    pub id: Uuid,
    pub order: SalesOrderId,
    pub customer: CustomerId,
    pub branch: BranchId,
    /// What the order still had to pay when the step was checked; refused if it moved.
    pub due: Money,
    pub balance: Money,
    pub mpesa: Vec<TakeMpesa>,
    pub cash: Option<TakeCash>,
    pub change_given: Money,
    pub on_account: Money,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakingLine {
    pub line_no: i16,
    /// `balance`, `mpesa` or `cash`.
    pub method: String,
    pub amount: Money,
    pub held: Money,
    pub tendered: Option<Money>,
    pub payment_id: Option<CustomerPaymentId>,
    /// The payment's document code (PAY-…).
    pub payment_code: Option<String>,
    /// The M-Pesa code.
    pub reference: Option<String>,
}

/// One receipt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentTaking {
    pub id: Uuid,
    /// PT-<branch code>-000001.
    pub reference: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub due: Money,
    pub change_given: Money,
    pub on_account: Money,
    /// `taken` or `undone`.
    pub status: String,
    pub taken_by: UserId,
    pub taken_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub taken_at: OffsetDateTime,
    pub undone_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub undone_at: Option<OffsetDateTime>,
    pub undo_reason: Option<String>,
    pub version: i32,
    pub lines: Vec<TakingLine>,
}

pub trait TakePaymentStore: Send + Sync {
    /// The receipt an earlier request with this Idempotency-Key made, if any: a retry replays
    /// it before anything is checked again.
    fn replayed_taking(
        &self,
        meta: &CommandMeta,
    ) -> impl Future<Output = AppResult<Option<PaymentTaking>>> + Send;

    /// Records every payment, confirms every M-Pesa receipt, makes the holds and the receipt,
    /// in one transaction: all or nothing. `ORDER_CHANGED` when what is due moved since the
    /// step was checked; `CODE_USED` when a receipt was confirmed meanwhile.
    fn take_payment(
        &self,
        meta: &CommandMeta,
        plan: &TakePlan,
    ) -> impl Future<Output = AppResult<PaymentTaking>> + Send;

    fn get_taking(
        &self,
        org: OrganizationId,
        id: Uuid,
    ) -> impl Future<Output = AppResult<Option<PaymentTaking>>> + Send;

    /// Newest first.
    fn takings_for_order(
        &self,
        org: OrganizationId,
        order: SalesOrderId,
    ) -> impl Future<Output = AppResult<Vec<PaymentTaking>>> + Send;

    /// Releases the receipt's live holds (the money stays on the customer's account) and
    /// marks it undone. `HANDED_OVER` once any of the order's goods left.
    fn undo_taking(
        &self,
        meta: &CommandMeta,
        id: Uuid,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<PaymentTaking>> + Send;
}
