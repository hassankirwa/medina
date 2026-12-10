//! Receivables shapes (plan `finance` phase 5.4; designs F9, F9a, F10). Money is a string with
//! two places; a balance may be negative (`-3500.00`) when the customer is in credit.

use medina_application::ports::receivables::{AccountLine, ReceivablesAgeingRow};
use medina_application::receivables::{OpenAgeing, Statement};
use medina_domain::shared::amount::Decimal;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

fn money(d: Decimal) -> String {
    format!("{d:.2}")
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReceivablesAgeingRowDto {
    pub customer_id: Uuid,
    #[schema(example = "CUS-00118")]
    pub customer_code: String,
    pub customer_name: String,
    pub home_branch_id: Option<Uuid>,
    pub home_branch_name: Option<String>,
    /// `active`, `on_hold` or `blocked`.
    pub status: String,
    /// Null: the customer buys for cash only.
    pub credit_limit: Option<String>,
    #[schema(example = "72700.60")]
    pub not_due: String,
    pub days_1_30: String,
    pub days_31_60: String,
    pub days_61_90: String,
    pub over_90: String,
    /// Payments not yet matched to an invoice.
    pub unallocated: String,
    /// Invoices open less unallocated payments.
    pub balance: String,
    /// Days from invoice to payment, weighted by the amount matched; null before any match.
    pub average_days_to_pay: Option<i32>,
    pub last_payment_date: Option<String>,
    pub last_payment_amount: Option<String>,
}

impl From<ReceivablesAgeingRow> for ReceivablesAgeingRowDto {
    fn from(r: ReceivablesAgeingRow) -> Self {
        Self {
            customer_id: r.customer_id.as_uuid(),
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            home_branch_id: r.home_branch_id.map(|b| b.as_uuid()),
            home_branch_name: r.home_branch_name,
            status: r.status,
            credit_limit: r.credit_limit.map(money),
            not_due: r.not_due.to_string(),
            days_1_30: r.days_1_30.to_string(),
            days_31_60: r.days_31_60.to_string(),
            days_61_90: r.days_61_90.to_string(),
            over_90: r.over_90.to_string(),
            unallocated: r.unallocated.to_string(),
            balance: money(r.balance),
            average_days_to_pay: r.average_days_to_pay,
            last_payment_date: r.last_payment_date.map(|d| d.to_string()),
            last_payment_amount: r.last_payment_amount.map(|a| a.to_string()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ReceivablesAgeingDto {
    pub as_of: String,
    pub rows: Vec<ReceivablesAgeingRowDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ReceivablesAgeingQuery {
    /// `YYYY-MM-DD`; today (Nairobi) when left out.
    pub as_of: Option<String>,
    /// Only customers whose home branch this is.
    pub branch_id: Option<Uuid>,
}

/// One posted line on the customer's account.
#[derive(Debug, Serialize, ToSchema)]
pub struct AccountLineDto {
    pub line_id: Uuid,
    pub entry_id: Uuid,
    #[schema(example = "JE-2026-00012")]
    pub entry_code: String,
    pub date: String,
    pub due_date: Option<String>,
    /// `invoice`, `payment`, `reversal` or `other`.
    pub kind: String,
    /// The invoice's or receipt's number, else the entry's code.
    #[schema(example = "RCP-2026-00001")]
    pub document: String,
    /// How it was paid and the reference, or the entry's description.
    pub detail: Option<String>,
    /// `0.00` on the other side.
    pub debit: String,
    pub credit: String,
    /// Still open: an invoice's balance due or a payment not yet matched.
    pub balance_due: String,
}

impl From<AccountLine> for AccountLineDto {
    fn from(l: AccountLine) -> Self {
        Self {
            line_id: l.line_id.as_uuid(),
            entry_id: l.entry_id.as_uuid(),
            entry_code: l.entry_code,
            date: l.date.to_string(),
            due_date: l.due_date.map(|d| d.to_string()),
            kind: l.kind.as_str().to_owned(),
            document: l.document,
            detail: l.detail,
            debit: l.debit.to_string(),
            credit: l.credit.to_string(),
            balance_due: l.balance_due.to_string(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementLineDto {
    #[serde(flatten)]
    pub line: AccountLineDto,
    /// The balance after this line.
    pub balance: String,
}

/// What is open, by days past due on the statement's last day.
#[derive(Debug, Serialize, ToSchema)]
pub struct StatementAgeingDto {
    pub not_due: String,
    pub days_1_30: String,
    pub days_31_60: String,
    pub days_61_90: String,
    pub over_90: String,
    /// Payments not yet matched; they lower the total due.
    pub unallocated: String,
    pub total_due: String,
}

impl From<OpenAgeing> for StatementAgeingDto {
    fn from(a: OpenAgeing) -> Self {
        Self {
            not_due: money(a.not_due),
            days_1_30: money(a.days_1_30),
            days_31_60: money(a.days_31_60),
            days_61_90: money(a.days_61_90),
            over_90: money(a.over_90),
            unallocated: money(a.unallocated),
            total_due: money(a.total()),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementCustomerDto {
    pub id: Uuid,
    pub code: String,
    pub name: String,
    /// The accounts contact, where the statement goes.
    pub contact_name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
}

/// A customer's statement from posted entries only.
#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerStatementDto {
    pub customer: StatementCustomerDto,
    pub from: String,
    pub to: String,
    /// Owed before `from`.
    pub opening_balance: String,
    /// Oldest first.
    pub lines: Vec<StatementLineDto>,
    pub closing_balance: String,
    pub ageing: StatementAgeingDto,
    /// Invoices still owed, oldest due first.
    pub open_invoices: Vec<AccountLineDto>,
    /// Payments and credits not yet matched to an invoice.
    pub unmatched: Vec<AccountLineDto>,
}

impl From<Statement> for CustomerStatementDto {
    fn from(s: Statement) -> Self {
        Self {
            customer: StatementCustomerDto {
                id: s.customer.id.as_uuid(),
                code: s.customer.code,
                name: s.customer.name,
                contact_name: s.customer.contact_name,
                phone: s.customer.phone,
                email: s.customer.email,
            },
            from: s.from.to_string(),
            to: s.to.to_string(),
            opening_balance: money(s.opening),
            lines: s
                .lines
                .into_iter()
                .map(|l| StatementLineDto {
                    line: l.line.into(),
                    balance: money(l.balance),
                })
                .collect(),
            closing_balance: money(s.closing),
            ageing: s.ageing.into(),
            open_invoices: s.open_invoices.into_iter().map(Into::into).collect(),
            unmatched: s.unmatched.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatementQuery {
    /// `YYYY-MM-DD`; the first of last month when left out.
    pub from: Option<String>,
    /// `YYYY-MM-DD`; today (Nairobi) when left out.
    pub to: Option<String>,
}
