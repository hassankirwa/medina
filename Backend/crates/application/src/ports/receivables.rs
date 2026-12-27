//! Receivables reads (plan `finance` phase 5.4; designs F9, F9a, F10): a customer's statement
//! from posted entries, their open items, and what each customer owes by age. Sums are worked
//! in the database's `numeric` and come back as money.

use medina_domain::finance::money::Money;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceEntryId, FinanceLineId, OrganizationId,
};
use time::Date;

use crate::error::AppResult;

/// The customer a statement is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementCustomer {
    pub id: CustomerId,
    pub code: String,
    pub name: String,
    /// The accounts contact (else the first one), where statements go.
    pub contact_name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
}

/// What a line on the customer's account is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// An invoice, or an opening invoice brought in from the old system.
    Invoice,
    Payment,
    /// Money given back to the customer (F6).
    Refund,
    /// The mirror of an entry that was reversed (a bounced cheque, a mistaken payment).
    Reversal,
    /// Any other posting on the account (a credit note, an adjustment).
    Other,
}

impl LineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Invoice => "invoice",
            Self::Payment => "payment",
            Self::Refund => "refund",
            Self::Reversal => "reversal",
            Self::Other => "other",
        }
    }
}

/// One posted line on the customer's receivable account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLine {
    pub line_id: FinanceLineId,
    pub entry_id: FinanceEntryId,
    pub entry_code: String,
    pub date: Date,
    pub due_date: Option<Date>,
    pub kind: LineKind,
    /// The number the customer knows: the invoice's (old) number, the receipt's, else the
    /// entry's code.
    pub document: String,
    /// How it was paid and the reference, or the entry's description.
    pub detail: Option<String>,
    pub debit: Money,
    pub credit: Money,
    /// Still open: an invoice's balance due, or a payment not yet matched.
    pub balance_due: Money,
}

/// A customer's statement lines for a period and what they owed before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementData {
    pub customer: StatementCustomer,
    /// Debits less credits posted before the period; negative when in credit.
    pub opening: Decimal,
    /// Oldest first.
    pub lines: Vec<AccountLine>,
    /// Every line still open today, whatever its date, oldest due first.
    pub open: Vec<AccountLine>,
}

/// What one customer owes by how long past due on `as_of`. Payments not yet matched lower
/// the balance (`unallocated`), not a band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceivablesAgeingRow {
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    pub home_branch_id: Option<BranchId>,
    pub home_branch_name: Option<String>,
    pub status: String,
    pub credit_limit: Option<Decimal>,
    pub not_due: Money,
    pub days_1_30: Money,
    pub days_31_60: Money,
    pub days_61_90: Money,
    pub over_90: Money,
    pub unallocated: Money,
    /// Invoices less unallocated payments; negative when the customer is in credit.
    pub balance: Decimal,
    /// Days from invoice to the payment matched to it, weighted by the amount matched.
    pub average_days_to_pay: Option<i32>,
    pub last_payment_date: Option<Date>,
    pub last_payment_amount: Option<Money>,
}

pub trait ReceivablesStore: Send + Sync {
    /// Every customer with something open on Receivables, by name; only those whose home
    /// branch is `branch` when given.
    fn receivables_ageing(
        &self,
        organization: OrganizationId,
        as_of: Date,
        branch: Option<BranchId>,
    ) -> impl Future<Output = AppResult<Vec<ReceivablesAgeingRow>>> + Send;

    /// The customer's lines dated `from` to `to`, what they owed before `from`, and every
    /// line open today; `None` when the customer isn't the organization's.
    fn statement(
        &self,
        organization: OrganizationId,
        customer: CustomerId,
        from: Date,
        to: Date,
    ) -> impl Future<Output = AppResult<Option<StatementData>>> + Send;
}
