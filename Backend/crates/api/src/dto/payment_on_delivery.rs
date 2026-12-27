//! Payment on delivery (plan `finance-revision` section 6, F4).

use medina_application::payment_on_delivery::{Confirmed, FinanceDay};
use medina_application::ports::payment_on_delivery::{
    Candidate, DriverRun, DriverStop, OrderPayment, PaymentRelease, RunCash, StopCash, ToInvoice,
    WaitingPayment,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::take_payment::PaymentTakingDto;

fn day(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PaymentReleaseRequest {
    /// `hand_over_early` or `deliver_on_credit` (before the driver leaves).
    #[schema(example = "deliver_on_credit")]
    pub kind: String,
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentReleaseDto {
    pub id: Uuid,
    pub order_id: Uuid,
    pub order_number: i32,
    pub customer_name: String,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub kind: String,
    pub reason: String,
    pub released_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub released_at: OffsetDateTime,
}

impl From<PaymentRelease> for PaymentReleaseDto {
    fn from(r: PaymentRelease) -> Self {
        Self {
            id: r.id,
            order_id: r.order_id.as_uuid(),
            order_number: r.order_number,
            customer_name: r.customer_name,
            branch_id: r.branch_id.as_uuid(),
            branch_name: r.branch_name,
            kind: r.kind.as_str().to_owned(),
            reason: r.reason,
            released_by_name: r.released_by_name,
            released_at: r.released_at,
        }
    }
}

/// An order's payment at the counter.
#[derive(Debug, Serialize, ToSchema)]
pub struct OrderPaymentDto {
    pub order_id: Uuid,
    pub order_number: i32,
    pub customer_id: Uuid,
    pub customer_name: String,
    /// The customer pays before goods are handed over.
    pub cash_terms: bool,
    /// Still to pay, VAT included, less what is set aside for it.
    pub due: String,
    pub paid: bool,
    /// `hand_over_early`, `deliver_on_credit`.
    pub releases: Vec<String>,
}

impl From<OrderPayment> for OrderPaymentDto {
    fn from(p: OrderPayment) -> Self {
        Self {
            order_id: p.order_id.as_uuid(),
            order_number: p.order_number,
            customer_id: p.customer_id.as_uuid(),
            customer_name: p.customer_name,
            cash_terms: p.cash_terms,
            paid: p.due.is_zero(),
            due: p.due.to_string(),
            releases: p.releases.iter().map(|k| k.as_str().to_owned()).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CandidateDto {
    pub order_id: Uuid,
    pub order_number: i32,
    pub customer_name: String,
    pub due: String,
    /// The payment is exactly what the order still has to pay.
    pub exact: bool,
}

impl From<Candidate> for CandidateDto {
    fn from(c: Candidate) -> Self {
        Self {
            order_id: c.order_id.as_uuid(),
            order_number: c.order_number,
            customer_name: c.customer_name,
            due: c.due.to_string(),
            exact: c.exact,
        }
    }
}

/// A payment that arrived and waits for its order.
#[derive(Debug, Serialize, ToSchema)]
pub struct WaitingPaymentDto {
    pub receipt_id: Uuid,
    pub branch_id: Uuid,
    pub branch_name: String,
    pub amount: String,
    pub payer_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub received_at: OffsetDateTime,
    pub minutes_waiting: i64,
    /// `new`, `repeat` (alert again) or `escalated` (the head of branch is told).
    pub alert: String,
    /// Exact matches first.
    pub candidates: Vec<CandidateDto>,
    /// One exact match: confirm it with one click.
    pub one_click: Option<Uuid>,
    /// Several orders of this amount: the last 4 characters of the customer's code decide.
    pub needs_customer_code: bool,
}

impl From<WaitingPayment> for WaitingPaymentDto {
    fn from(w: WaitingPayment) -> Self {
        let exact: Vec<&Candidate> = w.candidates.iter().filter(|c| c.exact).collect();
        Self {
            receipt_id: w.receipt_id.as_uuid(),
            branch_id: w.branch_id.as_uuid(),
            branch_name: w.branch_name,
            amount: w.amount.to_string(),
            payer_name: w.payer_name,
            received_at: w.received_at,
            minutes_waiting: w.minutes_waiting,
            alert: w.alert.to_owned(),
            one_click: (exact.len() == 1).then(|| exact[0].order_id.as_uuid()),
            needs_customer_code: exact.len() > 1,
            candidates: w.candidates.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ConfirmWaitingRequest {
    pub order_id: Uuid,
    /// The last 4 characters of the customer's code, when several orders wait for the amount.
    pub customer_code_end: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ConfirmWaitingDto {
    /// `paid`, `short` or `extra`.
    pub result: String,
    /// "Paid", "KES 500 still to pay" or the extra left on account.
    pub message: String,
    pub taking: PaymentTakingDto,
}

impl From<Confirmed> for ConfirmWaitingDto {
    fn from(c: Confirmed) -> Self {
        Self {
            result: c.result.to_owned(),
            message: c.message,
            taking: c.taking.into(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DriverLinkDto {
    /// Shown once: the page is `/driver/{token}`.
    pub token: String,
    pub path: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DriverStopDto {
    pub stop_no: i32,
    pub customer_name: String,
    pub address: Option<String>,
    pub order_number: Option<i32>,
    pub status: String,
    /// `paid`, `collect`, `on_credit` or `account`.
    pub payment: String,
    pub to_collect: Option<String>,
}

impl From<DriverStop> for DriverStopDto {
    fn from(s: DriverStop) -> Self {
        Self {
            stop_no: s.stop_no,
            customer_name: s.customer_name,
            address: s.address,
            order_number: s.order_number,
            status: s.status,
            payment: s.payment.to_owned(),
            to_collect: s.to_collect.map(|m| m.to_string()),
        }
    }
}

/// The driver's page: read-only, no phones, balances or costs.
#[derive(Debug, Serialize, ToSchema)]
pub struct DriverRunDto {
    pub run_code: String,
    pub run_date: String,
    pub branch_name: String,
    pub vehicle: Option<String>,
    pub driver: Option<String>,
    pub status: String,
    pub stops: Vec<DriverStopDto>,
}

impl From<DriverRun> for DriverRunDto {
    fn from(r: DriverRun) -> Self {
        Self {
            run_code: r.run_code,
            run_date: day(r.run_date),
            branch_name: r.branch_name,
            vehicle: r.vehicle,
            driver: r.driver,
            status: r.status,
            stops: r.stops.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StopCashDto {
    pub stop_no: i32,
    pub order_number: i32,
    pub customer_name: String,
    pub method: String,
    pub expected: String,
    pub amount: String,
    pub code: Option<String>,
}

impl From<StopCash> for StopCashDto {
    fn from(s: StopCash) -> Self {
        Self {
            stop_no: s.stop_no,
            order_number: s.order_number,
            customer_name: s.customer_name,
            method: s.method,
            expected: s.expected.to_string(),
            amount: s.amount.to_string(),
            code: s.code,
        }
    }
}

/// A run's expected / collected / difference (negative: short).
#[derive(Debug, Serialize, ToSchema)]
pub struct RunCashDto {
    pub run_id: Uuid,
    pub run_code: String,
    pub run_date: String,
    pub branch_name: String,
    pub driver: Option<String>,
    pub status: String,
    pub expected: String,
    pub collected_cash: String,
    pub collected_mpesa: String,
    pub difference: String,
    pub short: bool,
    pub stops: Vec<StopCashDto>,
}

impl From<RunCash> for RunCashDto {
    fn from(r: RunCash) -> Self {
        Self {
            run_id: r.run_id.as_uuid(),
            run_code: r.run_code,
            run_date: day(r.run_date),
            branch_name: r.branch_name,
            driver: r.driver,
            status: r.status,
            expected: r.expected.to_string(),
            collected_cash: r.collected_cash.to_string(),
            collected_mpesa: r.collected_mpesa.to_string(),
            short: r.difference.is_sign_negative() && !r.difference.is_zero(),
            difference: format!("{:.2}", r.difference),
            stops: r.stops.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ToInvoiceDto {
    pub order_id: Uuid,
    pub order_number: i32,
    pub branch_name: String,
    pub customer_name: String,
    pub uninvoiced: String,
    pub delivered_on: String,
}

impl From<ToInvoice> for ToInvoiceDto {
    fn from(t: ToInvoice) -> Self {
        Self {
            order_id: t.order_id.as_uuid(),
            order_number: t.order_number,
            branch_name: t.branch_name,
            customer_name: t.customer_name,
            uninvoiced: t.uninvoiced.to_string(),
            delivered_on: day(t.delivered_on),
        }
    }
}

/// Finance's same-day list.
#[derive(Debug, Serialize, ToSchema)]
pub struct FinanceDayDto {
    pub day: String,
    /// Delivered and paid, not yet invoiced.
    pub to_invoice: Vec<ToInvoiceDto>,
    /// Runs dispatched that day, with any driver shortage.
    pub runs: Vec<RunCashDto>,
    /// Orders let go before payment (the day's exceptions).
    pub releases: Vec<PaymentReleaseDto>,
}

impl From<FinanceDay> for FinanceDayDto {
    fn from(d: FinanceDay) -> Self {
        Self {
            day: day(d.day),
            to_invoice: d.to_invoice.into_iter().map(Into::into).collect(),
            runs: d.runs.into_iter().map(Into::into).collect(),
            releases: d.releases.into_iter().map(Into::into).collect(),
        }
    }
}
