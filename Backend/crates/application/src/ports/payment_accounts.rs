//! Storage for each branch's own M-Pesa till and Gulf account (plan `finance-revision` F1;
//! owner, 24 Dec 2026: the branch's head or manager sets them).

use std::future::Future;

use medina_domain::finance::payment_accounts::{
    PaymentAccount, PaymentAccountKind, PaymentAccounts,
};
use medina_domain::shared::ids::{BranchId, OrganizationId, UserId};
use time::OffsetDateTime;

use crate::context::CommandMeta;
use crate::error::AppResult;

/// One branch's account as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchAccountRecord {
    pub branch_code: String,
    pub branch_name: String,
    pub account: PaymentAccount,
    pub version: i32,
    pub updated_by: Option<UserId>,
    pub updated_at: OffsetDateTime,
}

/// One field that changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountChange {
    /// `label`, `number`, `active` or `start_date`.
    pub field: &'static str,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
}

/// One change as kept in the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountHistoryEntry {
    pub branch_id: BranchId,
    pub branch_name: String,
    pub kind: PaymentAccountKind,
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub reason: String,
    pub changed_by: UserId,
    pub changed_by_name: Option<String>,
    pub changed_at: OffsetDateTime,
}

pub trait PaymentAccountStore: Send + Sync {
    /// Every branch's accounts, as payments use them.
    fn payment_accounts(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<PaymentAccounts>> + Send;

    /// Every branch's accounts with their versions, by branch code then kind.
    fn branch_account_records(
        &self,
        organization: OrganizationId,
    ) -> impl Future<Output = AppResult<Vec<BranchAccountRecord>>> + Send;

    /// Saves `account` if the row is still at `expected_version`, with a history row per
    /// change and an audit event, in one transaction. `DUPLICATE_ACCOUNT_NUMBER` when another
    /// branch has the number.
    fn update_branch_account(
        &self,
        meta: &CommandMeta,
        account: &PaymentAccount,
        expected_version: i32,
        changes: &[AccountChange],
        reason: &str,
    ) -> impl Future<Output = AppResult<BranchAccountRecord>> + Send;

    /// Changes newest first; one branch's when `branch` is given.
    fn branch_account_history(
        &self,
        organization: OrganizationId,
        branch: Option<BranchId>,
        limit: i64,
    ) -> impl Future<Output = AppResult<Vec<AccountHistoryEntry>>> + Send;
}
