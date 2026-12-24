//! Each branch's own M-Pesa till and Gulf account (plan `finance-revision` F1).

use medina_application::ports::payment_accounts::{AccountHistoryEntry, BranchAccountRecord};
use medina_domain::finance::payment_accounts::PaymentAccount;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

fn day(d: Date) -> String {
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

/// A branch's account as counter staff see it.
#[derive(Debug, Serialize, ToSchema)]
pub struct BranchPaymentAccountDto {
    /// `mpesa_till` or `gulf_bank`.
    #[schema(example = "gulf_bank")]
    pub kind: String,
    pub label: String,
    pub number: String,
    pub paybill: Option<String>,
    pub active: bool,
    #[schema(example = "2026-12-24")]
    pub start_date: String,
    /// A dummy (`DEMO-…`) number: it cannot receive money.
    pub demo: bool,
    /// What the customer enters.
    #[schema(example = "Paybill 985050, account 0900364801")]
    pub instructions: String,
}

impl From<&PaymentAccount> for BranchPaymentAccountDto {
    fn from(a: &PaymentAccount) -> Self {
        Self {
            kind: a.kind.as_str().to_owned(),
            label: a.label.clone(),
            number: a.number.clone(),
            paybill: a.paybill.clone(),
            active: a.active,
            start_date: day(a.start_date),
            demo: a.is_demo(),
            instructions: a.instructions(),
        }
    }
}

/// A branch's account in Settings, with what the caller may do.
#[derive(Debug, Serialize, ToSchema)]
pub struct BranchPaymentAccountSettingDto {
    pub branch_id: Uuid,
    pub branch_code: String,
    pub branch_name: String,
    #[serde(flatten)]
    pub account: BranchPaymentAccountDto,
    /// Send it back as `expected_version`.
    pub version: i32,
    /// The caller is this branch's head or manager and may change it.
    pub editable: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

impl BranchPaymentAccountSettingDto {
    pub fn of(r: &BranchAccountRecord, editable: bool) -> Self {
        Self {
            branch_id: r.account.branch_id,
            branch_code: r.branch_code.clone(),
            branch_name: r.branch_name.clone(),
            account: (&r.account).into(),
            version: r.version,
            editable,
            updated_at: r.updated_at,
        }
    }
}

/// A change by the branch's head or manager; leave out what stays.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateBranchPaymentAccountRequest {
    /// The `version` you last read.
    pub expected_version: i32,
    #[schema(example = "Nakuru till")]
    pub label: Option<String>,
    /// A 5-7 digit till number, a 6-20 digit bank account number, or a `DEMO-…` value.
    #[schema(example = "5123456")]
    pub number: Option<String>,
    /// `false` closes it: payments of that kind at the branch are then refused.
    pub active: Option<bool>,
    #[schema(example = "2027-01-02")]
    pub start_date: Option<String>,
    /// Why, 1-500 characters (required).
    #[schema(example = "Till number from Safaricom's letter")]
    pub reason: String,
}

/// One change, newest first.
#[derive(Debug, Serialize, ToSchema)]
pub struct BranchPaymentAccountChangeDto {
    pub branch_id: Uuid,
    pub branch_name: String,
    pub kind: String,
    /// `label`, `number`, `active` or `start_date`.
    pub field: String,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
    pub reason: String,
    pub changed_by: Uuid,
    pub changed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
}

impl From<AccountHistoryEntry> for BranchPaymentAccountChangeDto {
    fn from(h: AccountHistoryEntry) -> Self {
        Self {
            branch_id: h.branch_id.as_uuid(),
            branch_name: h.branch_name,
            kind: h.kind.as_str().to_owned(),
            field: h.field,
            old_value: h.old_value,
            new_value: h.new_value,
            reason: h.reason,
            changed_by: h.changed_by.as_uuid(),
            changed_by_name: h.changed_by_name,
            changed_at: h.changed_at,
        }
    }
}
