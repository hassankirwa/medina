//! Balance holds (finance revision F3, 4.2 to 4.6): a customer's confirmed money set aside for
//! one order, applied when the order's invoice is issued.

use medina_domain::finance::money::Money;
use medina_domain::shared::ids::{
    BranchId, CustomerBalanceHoldId, CustomerId, FinanceLineId, OrganizationId, SalesInvoiceId,
    SalesOrderId, UserId,
};
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::AppResult;
use crate::ports::payment_checker::CustomerMoney;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldStatus {
    /// Money from another branch, or a customer with an overdue invoice: waiting for a second
    /// person. The money is already set aside.
    AwaitingApproval,
    Held,
    /// Finished: some or all of it went onto the order's invoices.
    Applied,
    /// Finished: given back, nothing used.
    Released,
}

impl HoldStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AwaitingApproval => "awaiting_approval",
            Self::Held => "held",
            Self::Applied => "applied",
            Self::Released => "released",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "awaiting_approval" => Some(Self::AwaitingApproval),
            "held" => Some(Self::Held),
            "applied" => Some(Self::Applied),
            "released" => Some(Self::Released),
            _ => None,
        }
    }

    pub fn is_live(self) -> bool {
        matches!(self, Self::AwaitingApproval | Self::Held)
    }
}

/// One use of a hold on an issued invoice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldUse {
    pub invoice_id: SalesInvoiceId,
    pub invoice_code: String,
    pub amount: Money,
    pub used_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BalanceHold {
    pub id: CustomerBalanceHoldId,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub source_line_id: FinanceLineId,
    /// The receipt (RCP-...) or entry the money comes from.
    pub source_document: String,
    pub source_date: Date,
    pub amount: Money,
    pub applied: Money,
    pub released: Money,
    /// Still set aside: amount less applied and released.
    pub remaining: Money,
    pub status: HoldStatus,
    pub receiving_branch_id: Option<BranchId>,
    pub receiving_branch_name: Option<String>,
    pub selling_branch_id: BranchId,
    pub selling_branch_name: String,
    pub cross_branch: bool,
    pub overdue: bool,
    pub request_reason: Option<String>,
    pub agreed_by: String,
    pub requested_by: UserId,
    pub requested_by_name: String,
    pub requested_at: OffsetDateTime,
    pub approved_by: Option<UserId>,
    pub approved_by_name: Option<String>,
    pub approved_at: Option<OffsetDateTime>,
    pub self_approved: Option<bool>,
    pub released_by_name: Option<String>,
    pub released_at: Option<OffsetDateTime>,
    pub release_reason: Option<String>,
    pub uses: Vec<HoldUse>,
    pub version: i32,
}

/// An unpaid invoice of the customer past its due date (4.2.9).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverdueItem {
    pub line_id: FinanceLineId,
    pub invoice_id: Option<SalesInvoiceId>,
    pub document: String,
    pub due_date: Date,
    pub balance_due: Money,
}

/// What the order screen needs to use a balance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderContext {
    pub order_id: SalesOrderId,
    pub order_number: i32,
    pub customer_id: CustomerId,
    pub site_id: BranchId,
    /// The order's status (`sales_order_status`).
    pub status: String,
    /// Awaiting approval and its stock hold ran out.
    pub hold_over: bool,
    /// Still to be invoiced, VAT included.
    pub uninvoiced: Money,
    /// Live holds on the order.
    pub held: Money,
    pub overdue: Vec<OverdueItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderBalance {
    pub order: OrderContext,
    /// Uninvoiced less held: what the customer still pays.
    pub still_to_pay: Money,
    pub money: CustomerMoney,
    pub holds: Vec<BalanceHold>,
}

#[derive(Debug, Clone)]
pub struct NewHold {
    pub id: CustomerBalanceHoldId,
    pub customer: CustomerId,
    pub order: SalesOrderId,
    pub source_line: FinanceLineId,
    pub amount: Money,
    pub receiving_branch: Option<BranchId>,
    pub selling_branch: BranchId,
    pub cross_branch: bool,
    pub overdue: bool,
    pub reason: Option<String>,
    pub agreed_by: String,
}

impl NewHold {
    /// Money from another branch, or a customer with an overdue invoice, waits for a second
    /// person.
    pub fn needs_approval(&self) -> bool {
        self.cross_branch || self.overdue
    }
}

#[derive(Debug, Clone, Default)]
pub struct HoldFilter {
    pub customer: Option<CustomerId>,
    pub order: Option<SalesOrderId>,
    pub status: Option<HoldStatus>,
    /// Selling or receiving branch within these (None: any).
    pub branches: Option<Vec<BranchId>>,
    pub selling_branch: Option<BranchId>,
    pub receiving_branch: Option<BranchId>,
    pub cross_branch: Option<bool>,
    pub self_approved: Option<bool>,
    /// Requested on or after, and before (Nairobi dates).
    pub from: Option<Date>,
    pub to: Option<Date>,
}

/// One line of the monthly "Balances used at another branch" report (4.4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CrossBranchUse {
    pub hold_id: CustomerBalanceHoldId,
    pub used_on: Date,
    pub customer_id: CustomerId,
    pub customer_name: String,
    pub receiving_branch_id: Option<BranchId>,
    pub receiving_branch_name: Option<String>,
    pub selling_branch_id: BranchId,
    pub selling_branch_name: String,
    pub source_document: String,
    pub order_number: i32,
    pub invoice_id: SalesInvoiceId,
    pub invoice_code: String,
    pub amount: Money,
}

/// Using a balance on an unpaid invoice that already exists (4.3): a normal match, no hold.
#[derive(Debug, Clone)]
pub struct InvoiceUse {
    pub invoice: SalesInvoiceId,
    pub source_line: FinanceLineId,
    pub amount: Money,
    pub agreed_by: String,
    pub cross_branch: bool,
}

/// An issued invoice's customer, branch and what it still owes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceDue {
    pub invoice: SalesInvoiceId,
    pub code: String,
    pub customer: CustomerId,
    pub branch: BranchId,
    pub balance_due: Money,
}

pub trait BalanceHoldStore: Send + Sync {
    fn order_context(
        &self,
        org: OrganizationId,
        order: SalesOrderId,
    ) -> impl Future<Output = AppResult<Option<OrderContext>>> + Send;

    /// Debit items of a customer overdue on `today` (Nairobi); every unpaid one with `None`.
    fn overdue_items(
        &self,
        org: OrganizationId,
        customer: CustomerId,
        today: Option<Date>,
    ) -> impl Future<Output = AppResult<Vec<OverdueItem>>> + Send;

    /// Inserts the holds in one transaction. The database refuses money already held
    /// (`BALANCE_TAKEN`) and more than the order still has to invoice (`HOLD_TOO_LARGE`).
    fn create_holds(
        &self,
        meta: &CommandMeta,
        holds: &[NewHold],
    ) -> impl Future<Output = AppResult<Vec<BalanceHold>>> + Send;

    /// A waiting hold confirmed: held.
    fn approve_hold(
        &self,
        meta: &CommandMeta,
        id: CustomerBalanceHoldId,
        expected_version: i32,
    ) -> impl Future<Output = AppResult<BalanceHold>> + Send;

    /// What is left of a live hold given back (a waiting one refused).
    fn release_hold(
        &self,
        meta: &CommandMeta,
        id: CustomerBalanceHoldId,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<BalanceHold>> + Send;

    fn get_hold(
        &self,
        org: OrganizationId,
        id: CustomerBalanceHoldId,
    ) -> impl Future<Output = AppResult<Option<BalanceHold>>> + Send;

    fn list_holds(
        &self,
        org: OrganizationId,
        filter: &HoldFilter,
    ) -> impl Future<Output = AppResult<Vec<BalanceHold>>> + Send;

    /// Uses of holds whose money was received at another branch, on invoices issued in
    /// `[from, to)`.
    fn cross_branch_uses(
        &self,
        org: OrganizationId,
        from: Date,
        to: Date,
    ) -> impl Future<Output = AppResult<Vec<CrossBranchUse>>> + Send;

    fn invoice_due(
        &self,
        org: OrganizationId,
        invoice: SalesInvoiceId,
    ) -> impl Future<Output = AppResult<Option<InvoiceDue>>> + Send;

    /// Matches the money to the invoice now (4.3), in one transaction.
    fn use_on_invoice(
        &self,
        meta: &CommandMeta,
        uses: &[InvoiceUse],
    ) -> impl Future<Output = AppResult<()>> + Send;
}
