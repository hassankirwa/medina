//! Statement runs (finance gaps G2; design F9r): customers picked to receive their statements,
//! each with what they owed when the run was made and whether it was sent.

use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, CustomerId, OrganizationId, StatementRunId, UserId};
use time::{Date, OffsetDateTime};

use crate::context::CommandMeta;
use crate::error::AppResult;

/// How a statement went out, as the person marking it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentVia {
    Email,
    Whatsapp,
    Print,
    Other,
}

impl SentVia {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Whatsapp => "whatsapp",
            Self::Print => "print",
            Self::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "email" => Some(Self::Email),
            "whatsapp" => Some(Self::Whatsapp),
            "print" => Some(Self::Print),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

/// A customer picked for the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRunCustomer {
    pub customer: CustomerId,
    pub balance: Decimal,
    pub overdue: Decimal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewStatementRun {
    pub id: StatementRunId,
    pub branch: Option<BranchId>,
    pub overdue_only: bool,
    pub period_from: Date,
    pub as_of: Date,
    /// In the order they are listed (by name).
    pub customers: Vec<NewRunCustomer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunCustomer {
    pub customer_id: CustomerId,
    pub customer_code: String,
    pub customer_name: String,
    /// The accounts contact (else the primary, else the first): where statements go.
    pub contact_name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub balance: Decimal,
    pub overdue: Decimal,
    pub sent_at: Option<OffsetDateTime>,
    pub sent_by_name: Option<String>,
    pub sent_via: Option<SentVia>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatementRun {
    pub id: StatementRunId,
    /// SR-00001.
    pub code: String,
    pub branch_id: Option<BranchId>,
    pub branch_name: Option<String>,
    pub overdue_only: bool,
    pub period_from: Date,
    pub as_of: Date,
    pub created_by: UserId,
    pub created_by_name: String,
    pub created_at: OffsetDateTime,
    pub customer_count: u32,
    pub sent_count: u32,
    pub total: Decimal,
    /// Empty in lists.
    pub customers: Vec<RunCustomer>,
}

pub trait StatementRunStore: Send + Sync {
    /// The run a retry of this command's idempotency key already saved, if any (a different
    /// request under the key is a conflict).
    fn replayed_run(
        &self,
        meta: &CommandMeta,
    ) -> impl Future<Output = AppResult<Option<StatementRun>>> + Send;

    /// Saves the run and its rows under the command's idempotency key; a retry returns the
    /// run as first saved.
    fn create_run(
        &self,
        meta: &CommandMeta,
        run: &NewStatementRun,
    ) -> impl Future<Output = AppResult<StatementRun>> + Send;

    fn get_run(
        &self,
        organization: OrganizationId,
        id: StatementRunId,
    ) -> impl Future<Output = AppResult<Option<StatementRun>>> + Send;

    /// Newest first.
    fn list_runs(
        &self,
        organization: OrganizationId,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<StatementRun>>> + Send;

    /// Marks the customer's statement sent, audited; already sent: unchanged (`false`).
    fn mark_sent(
        &self,
        meta: &CommandMeta,
        run: StatementRunId,
        customer: CustomerId,
        via: SentVia,
    ) -> impl Future<Output = AppResult<bool>> + Send;
}
