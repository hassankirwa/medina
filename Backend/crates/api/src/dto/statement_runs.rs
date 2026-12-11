//! Statement run shapes (finance gaps G2; design F9r).

use medina_application::ports::statement_runs::{RunCustomer, SentVia, StatementRun};
use medina_domain::shared::amount::Decimal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

fn money(d: Decimal) -> String {
    format!("{d:.2}")
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SentViaDto {
    Email,
    Whatsapp,
    Print,
    Other,
}

impl From<SentVia> for SentViaDto {
    fn from(v: SentVia) -> Self {
        match v {
            SentVia::Email => Self::Email,
            SentVia::Whatsapp => Self::Whatsapp,
            SentVia::Print => Self::Print,
            SentVia::Other => Self::Other,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementRunCustomerDto {
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    /// The accounts contact (else the primary): where the statement goes.
    pub contact_name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    /// What they owed when the run was made (invoices less unmatched payments).
    pub balance: String,
    /// What of it was past due.
    pub overdue: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub sent_at: Option<OffsetDateTime>,
    pub sent_by_name: Option<String>,
    pub sent_via: Option<SentViaDto>,
}

impl From<RunCustomer> for StatementRunCustomerDto {
    fn from(c: RunCustomer) -> Self {
        Self {
            customer_id: c.customer_id.as_uuid(),
            customer_code: c.customer_code,
            customer_name: c.customer_name,
            contact_name: c.contact_name,
            phone: c.phone,
            email: c.email,
            balance: money(c.balance),
            overdue: money(c.overdue),
            sent_at: c.sent_at,
            sent_by_name: c.sent_by_name,
            sent_via: c.sent_via.map(Into::into),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementRunDto {
    pub id: Uuid,
    /// SR-00001.
    pub code: String,
    pub branch_id: Option<Uuid>,
    pub branch_name: Option<String>,
    pub overdue_only: bool,
    /// The statements cover `period_from` to `as_of`.
    pub period_from: String,
    pub as_of: String,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub customer_count: u32,
    pub sent_count: u32,
    /// The balances added up.
    pub total: String,
    /// Empty in lists.
    pub customers: Vec<StatementRunCustomerDto>,
}

impl From<StatementRun> for StatementRunDto {
    fn from(r: StatementRun) -> Self {
        Self {
            id: r.id.as_uuid(),
            code: r.code,
            branch_id: r.branch_id.map(|b| b.as_uuid()),
            branch_name: r.branch_name,
            overdue_only: r.overdue_only,
            period_from: r.period_from.to_string(),
            as_of: r.as_of.to_string(),
            created_by_name: r.created_by_name,
            created_at: r.created_at,
            customer_count: r.customer_count,
            sent_count: r.sent_count,
            total: money(r.total),
            customers: r.customers.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct StatementRunList {
    pub items: Vec<StatementRunDto>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StatementRunRequest {
    /// Only customers whose home branch this is; blank: every branch.
    pub branch_id: Option<Uuid>,
    /// Only customers with something past due.
    #[serde(default)]
    pub overdue_only: bool,
    /// `YYYY-MM-DD`; blank: the first day of the as-of month.
    pub period_from: Option<String>,
    /// `YYYY-MM-DD`; blank: today.
    pub as_of: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StatementSentRequest {
    /// `email`, `whatsapp`, `print` or `other`.
    pub via: String,
}

/// One page of a run's statements, in the run's order.
#[derive(Debug, Serialize, ToSchema)]
pub struct StatementRunStatementsDto {
    pub items: Vec<crate::dto::receivables::CustomerStatementDto>,
    /// 0-based.
    pub page: u32,
    pub page_size: u32,
    /// Customers in the run.
    pub total: u32,
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StatementRunStatementsQuery {
    /// 0-based page of 50 customers; the first when left out.
    pub page: Option<u32>,
}
