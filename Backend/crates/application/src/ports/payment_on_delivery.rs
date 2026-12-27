//! Storage for payment on delivery (plan `finance-revision` section 6, F4; migration
//! `20261226000015_payment_on_delivery`).

use std::future::Future;

use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerId, DeliveryRunId, OrganizationId, PaymentReceiptId, SalesOrderId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// What the driver collected at a stop.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Collected {
    /// `cash` or `mpesa`.
    pub method: String,
    pub amount: Money,
    /// The M-Pesa code, for `mpesa`.
    pub code: Option<String>,
}

/// `hand_over_early` or `deliver_on_credit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseKind {
    HandOverEarly,
    DeliverOnCredit,
}

impl ReleaseKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::HandOverEarly => "hand_over_early",
            Self::DeliverOnCredit => "deliver_on_credit",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "hand_over_early" => Some(Self::HandOverEarly),
            "deliver_on_credit" => Some(Self::DeliverOnCredit),
            _ => None,
        }
    }
}

/// One order's payment, as the counter and the driver's page need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrderPayment {
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub site_id: BranchId,
    pub status: String,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub customer_code: String,
    /// The customer pays before goods are handed over (`payment_terms = cash`).
    pub cash_terms: bool,
    /// Still to pay, VAT included, less what is held for it.
    pub due: Money,
    pub releases: Vec<ReleaseKind>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentRelease {
    pub id: Uuid,
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub customer_name: String,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub kind: ReleaseKind,
    pub reason: String,
    pub released_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub released_at: OffsetDateTime,
}

/// An order a waiting payment may be for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub customer_name: String,
    pub due: Money,
    /// The payment is exactly what the order still has to pay.
    pub exact: bool,
}

/// A payment that arrived and waits for its order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingPayment {
    pub receipt_id: PaymentReceiptId,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub amount: Money,
    pub payer_name: Option<String>,
    pub received_at: OffsetDateTime,
    pub minutes_waiting: i64,
    /// `new`, `repeat` (alert again) or `escalated` (the head of branch is told).
    pub alert: &'static str,
    pub candidates: Vec<Candidate>,
}

/// One stop as the driver's page shows it: no phones, balances or costs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriverStop {
    pub stop_no: i32,
    pub customer_name: String,
    pub address: Option<String>,
    pub order_number: Option<i32>,
    /// `pending`, `delivered`, `partly_delivered` or `failed`.
    pub status: String,
    /// `paid`, `collect` (collect `to_collect`), `on_credit` or `account` (a credit customer).
    pub payment: &'static str,
    pub to_collect: Option<Money>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriverRun {
    pub run_code: String,
    pub run_date: Date,
    pub branch_name: String,
    pub vehicle: Option<String>,
    pub driver: Option<String>,
    pub status: String,
    pub stops: Vec<DriverStop>,
}

/// A run's money: what its cash customers had to pay at the stops, what the driver collected,
/// and the difference (negative: short).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCash {
    pub run_id: DeliveryRunId,
    pub run_code: String,
    pub run_date: Date,
    pub branch_name: String,
    pub driver: Option<String>,
    pub status: String,
    pub expected: Money,
    pub collected_cash: Money,
    pub collected_mpesa: Money,
    /// Collected (cash and M-Pesa) less expected.
    pub difference: medina_domain::shared::amount::Decimal,
    pub stops: Vec<StopCash>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopCash {
    pub stop_no: i32,
    pub order_number: i32,
    pub customer_name: String,
    pub method: String,
    pub expected: Money,
    pub amount: Money,
    pub code: Option<String>,
}

/// An order delivered today, paid, with something still to invoice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToInvoice {
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub branch_name: String,
    pub customer_name: String,
    pub uninvoiced: Money,
    pub delivered_on: Date,
}

pub trait PaymentOnDeliveryStore: Send + Sync {
    fn order_payment(
        &self,
        org: OrganizationId,
        order: SalesOrderId,
    ) -> impl Future<Output = AppResult<Option<OrderPayment>>> + Send;

    /// Whether the order is on a run that has left.
    fn on_dispatched_run(
        &self,
        org: OrganizationId,
        order: SalesOrderId,
    ) -> impl Future<Output = AppResult<bool>> + Send;

    /// `RELEASED` when the order already has a release of this kind.
    fn release(
        &self,
        meta: &CommandMeta,
        order: SalesOrderId,
        kind: ReleaseKind,
        reason: &str,
    ) -> impl Future<Output = AppResult<PaymentRelease>> + Send;

    /// Releases given on `day` (Nairobi), at `branches` (all when `None`).
    fn releases_on(
        &self,
        org: OrganizationId,
        day: Date,
        branches: Option<Vec<BranchId>>,
    ) -> impl Future<Output = AppResult<Vec<PaymentRelease>>> + Send;

    /// Waiting receipts at `branches`, oldest first, with the open cash orders of their
    /// branch that they may pay.
    fn waiting_payments(
        &self,
        org: OrganizationId,
        branches: Option<Vec<BranchId>>,
    ) -> impl Future<Output = AppResult<Vec<WaitingPayment>>> + Send;

    /// Makes a new link for the run (cancelling any live one) and keeps its hash.
    fn create_driver_link(
        &self,
        meta: &CommandMeta,
        run: DeliveryRunId,
        token_hash: &str,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// `NOT_FOUND` when the run has no live link.
    fn cancel_driver_link(
        &self,
        meta: &CommandMeta,
        run: DeliveryRunId,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// The run behind a live link, while the run is planned or on the road.
    fn driver_run(
        &self,
        token_hash: &str,
    ) -> impl Future<Output = AppResult<Option<DriverRun>>> + Send;

    fn run_cash(
        &self,
        org: OrganizationId,
        run: DeliveryRunId,
    ) -> impl Future<Output = AppResult<Option<RunCash>>> + Send;

    /// Runs dispatched on `day` at `branches`.
    fn runs_cash_on(
        &self,
        org: OrganizationId,
        day: Date,
        branches: Option<Vec<BranchId>>,
    ) -> impl Future<Output = AppResult<Vec<RunCash>>> + Send;

    /// Orders delivered on `day`, paid in full, not yet fully invoiced.
    fn to_invoice_on(
        &self,
        org: OrganizationId,
        day: Date,
    ) -> impl Future<Output = AppResult<Vec<ToInvoice>>> + Send;
}
