//! Balance holds (plan `finance-revision` F3). Money is decimal text; times are RFC 3339.

use medina_application::ports::balance_holds::{
    BalanceHold, CrossBranchUse, HoldStatus, HoldUse, OrderBalance, OverdueItem,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::dto::payment_checker::CustomerMoneyDto;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BalanceHoldStatusDto {
    /// Money from another branch, or a customer with overdue invoices: waiting for a second
    /// person. The money is already set aside.
    AwaitingApproval,
    Held,
    /// Finished: some or all of it went onto the order's invoices.
    Applied,
    /// Finished: given back, nothing used.
    Released,
}

impl From<HoldStatus> for BalanceHoldStatusDto {
    fn from(s: HoldStatus) -> Self {
        match s {
            HoldStatus::AwaitingApproval => Self::AwaitingApproval,
            HoldStatus::Held => Self::Held,
            HoldStatus::Applied => Self::Applied,
            HoldStatus::Released => Self::Released,
        }
    }
}

impl From<BalanceHoldStatusDto> for HoldStatus {
    fn from(s: BalanceHoldStatusDto) -> Self {
        match s {
            BalanceHoldStatusDto::AwaitingApproval => Self::AwaitingApproval,
            BalanceHoldStatusDto::Held => Self::Held,
            BalanceHoldStatusDto::Applied => Self::Applied,
            BalanceHoldStatusDto::Released => Self::Released,
        }
    }
}

/// One use of a hold on an issued invoice.
#[derive(Debug, Serialize, ToSchema)]
pub struct BalanceHoldUseDto {
    pub invoice_id: Uuid,
    #[schema(example = "INV-2026-00012")]
    pub invoice_code: String,
    pub amount: String,
    #[serde(with = "time::serde::rfc3339")]
    pub used_at: OffsetDateTime,
}

impl From<HoldUse> for BalanceHoldUseDto {
    fn from(u: HoldUse) -> Self {
        Self {
            invoice_id: u.invoice_id.as_uuid(),
            invoice_code: u.invoice_code,
            amount: u.amount.to_string(),
            used_at: u.used_at,
        }
    }
}

/// A customer's confirmed money set aside for one order.
#[derive(Debug, Serialize, ToSchema)]
pub struct BalanceHoldDto {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub customer_name: String,
    pub order_id: Uuid,
    #[schema(example = "SO-00042")]
    pub order_code: String,
    pub source_line_id: Uuid,
    /// The receipt or entry the money comes from.
    #[schema(example = "RCP-2026-00877")]
    pub source_document: String,
    #[schema(example = "2026-12-12")]
    pub source_date: String,
    pub amount: String,
    pub applied: String,
    pub released: String,
    /// Still set aside.
    pub remaining: String,
    pub status: BalanceHoldStatusDto,
    /// Where the money was received; null when not known.
    pub receiving_branch_id: Option<Uuid>,
    pub receiving_branch_name: Option<String>,
    pub selling_branch_id: Uuid,
    pub selling_branch_name: String,
    /// Received at another branch: confirmed by a Balance approver at the selling branch.
    pub cross_branch: bool,
    /// The customer had overdue invoices: confirmed by someone else with
    /// `customers.balance.override`.
    pub overdue: bool,
    pub request_reason: Option<String>,
    /// Who at the customer agreed.
    pub agreed_by: String,
    pub requested_by_id: Uuid,
    pub requested_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub approved_by_id: Option<Uuid>,
    pub approved_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub approved_at: Option<OffsetDateTime>,
    /// Confirmed by the person who asked (shown on the head of branch's list).
    pub self_approved: Option<bool>,
    pub released_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub released_at: Option<OffsetDateTime>,
    pub release_reason: Option<String>,
    pub uses: Vec<BalanceHoldUseDto>,
    pub version: i32,
}

impl From<BalanceHold> for BalanceHoldDto {
    fn from(h: BalanceHold) -> Self {
        Self {
            id: h.id.as_uuid(),
            customer_id: h.customer_id.as_uuid(),
            customer_name: h.customer_name,
            order_id: h.order_id.as_uuid(),
            order_code: medina_domain::sales::orders::order_code(h.order_number),
            source_line_id: h.source_line_id.as_uuid(),
            source_document: h.source_document,
            source_date: h.source_date.to_string(),
            amount: h.amount.to_string(),
            applied: h.applied.to_string(),
            released: h.released.to_string(),
            remaining: h.remaining.to_string(),
            status: h.status.into(),
            receiving_branch_id: h.receiving_branch_id.map(|b| b.as_uuid()),
            receiving_branch_name: h.receiving_branch_name,
            selling_branch_id: h.selling_branch_id.as_uuid(),
            selling_branch_name: h.selling_branch_name,
            cross_branch: h.cross_branch,
            overdue: h.overdue,
            request_reason: h.request_reason,
            agreed_by: h.agreed_by,
            requested_by_id: h.requested_by.as_uuid(),
            requested_by_name: h.requested_by_name,
            requested_at: h.requested_at,
            approved_by_id: h.approved_by.map(|u| u.as_uuid()),
            approved_by_name: h.approved_by_name,
            approved_at: h.approved_at,
            self_approved: h.self_approved,
            released_by_name: h.released_by_name,
            released_at: h.released_at,
            release_reason: h.release_reason,
            uses: h.uses.into_iter().map(Into::into).collect(),
            version: h.version,
        }
    }
}

/// An unpaid invoice of the customer past its due date.
#[derive(Debug, Serialize, ToSchema)]
pub struct OverdueItemDto {
    pub line_id: Uuid,
    pub invoice_id: Option<Uuid>,
    pub document: String,
    #[schema(example = "2026-11-30")]
    pub due_date: String,
    pub balance_due: String,
}

impl From<OverdueItem> for OverdueItemDto {
    fn from(o: OverdueItem) -> Self {
        Self {
            line_id: o.line_id.as_uuid(),
            invoice_id: o.invoice_id.map(|i| i.as_uuid()),
            document: o.document,
            due_date: o.due_date.to_string(),
            balance_due: o.balance_due.to_string(),
        }
    }
}

/// What an order needs to use the customer's balance.
#[derive(Debug, Serialize, ToSchema)]
pub struct OrderBalanceDto {
    pub order_id: Uuid,
    pub order_code: String,
    pub customer_id: Uuid,
    pub site_id: Uuid,
    /// The order's status.
    pub status: String,
    /// Awaiting approval and its 4-hour hold ran out: confirm it again first.
    pub hold_over: bool,
    /// Still to be invoiced, VAT included.
    pub uninvoiced: String,
    /// Live holds on the order.
    pub held: String,
    /// Uninvoiced less held: what the customer still pays.
    pub still_to_pay: String,
    /// Show these before using a balance on a new order.
    pub overdue: Vec<OverdueItemDto>,
    pub money: CustomerMoneyDto,
    pub holds: Vec<BalanceHoldDto>,
}

impl From<OrderBalance> for OrderBalanceDto {
    fn from(b: OrderBalance) -> Self {
        Self {
            order_id: b.order.order_id.as_uuid(),
            order_code: medina_domain::sales::orders::order_code(b.order.order_number),
            customer_id: b.order.customer_id.as_uuid(),
            site_id: b.order.site_id.as_uuid(),
            status: b.order.status,
            hold_over: b.order.hold_over,
            uninvoiced: b.order.uninvoiced.to_string(),
            held: b.order.held.to_string(),
            still_to_pay: b.still_to_pay.to_string(),
            overdue: b.order.overdue.into_iter().map(Into::into).collect(),
            money: b.money.into(),
            holds: b.holds.into_iter().map(Into::into).collect(),
        }
    }
}

/// Use the customer's balance on this order or invoice.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UseBalanceRequest {
    #[schema(example = "2000.00")]
    pub amount: Option<String>,
    /// Take it from this credit only; blank: the branch's own money first, oldest first.
    pub source_line_id: Option<Uuid>,
    /// Who at the customer agreed, 1-200 characters.
    #[schema(example = "Jane, the chemist's owner, by phone")]
    pub agreed_by: Option<String>,
    /// Required when the customer has overdue invoices: why the money goes here instead.
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ConfirmHoldRequest {
    pub expected_version: i32,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ReleaseHoldRequest {
    pub expected_version: i32,
    /// Why, 1-500 characters.
    pub reason: Option<String>,
}

/// One line of "Balances used at another branch".
#[derive(Debug, Serialize, ToSchema)]
pub struct CrossBranchUseDto {
    pub hold_id: Uuid,
    #[schema(example = "2026-12-20")]
    pub used_on: String,
    pub customer_id: Uuid,
    pub customer_name: String,
    pub receiving_branch_id: Option<Uuid>,
    pub receiving_branch_name: Option<String>,
    pub selling_branch_id: Uuid,
    pub selling_branch_name: String,
    pub source_document: String,
    pub order_code: String,
    pub invoice_id: Uuid,
    pub invoice_code: String,
    pub amount: String,
}

impl From<CrossBranchUse> for CrossBranchUseDto {
    fn from(u: CrossBranchUse) -> Self {
        Self {
            hold_id: u.hold_id.as_uuid(),
            used_on: u.used_on.to_string(),
            customer_id: u.customer_id.as_uuid(),
            customer_name: u.customer_name,
            receiving_branch_id: u.receiving_branch_id.map(|b| b.as_uuid()),
            receiving_branch_name: u.receiving_branch_name,
            selling_branch_id: u.selling_branch_id.as_uuid(),
            selling_branch_name: u.selling_branch_name,
            source_document: u.source_document,
            order_code: medina_domain::sales::orders::order_code(u.order_number),
            invoice_id: u.invoice_id.as_uuid(),
            invoice_code: u.invoice_code,
            amount: u.amount.to_string(),
        }
    }
}
