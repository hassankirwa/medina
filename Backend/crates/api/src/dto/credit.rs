//! Customer credit shapes (plan `sales-customers`, phase 2; BD-48, BD-51): the credit summary
//! on customers, limit requests, balances and balance files. Amounts are exact decimal strings
//! with 2 places.

use std::collections::BTreeMap;

use medina_application::credit::ImportLimits;
use medina_application::ports::credit::{
    BalanceSource, BalanceUploadRow, BalanceUploadRun, CreditControlRow, CreditFigures,
    CreditLimitRequest, CustomerBalance, LimitRequestStatus, UploadColumn, UploadRowStatus,
    UploadRunStatus,
};
use medina_domain::sales::credit::{self, Ageing};
use medina_domain::shared::amount::Decimal;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::dto::customers::CustomerStatusDto;

fn money(d: Decimal) -> String {
    format!("{d:.2}")
}

/// A balance split by age, as finance recorded it.
#[derive(Debug, Serialize, ToSchema)]
pub struct AgeingDto {
    /// Not yet due; negative when the customer is in credit.
    #[schema(example = "82400.00")]
    pub not_due: String,
    pub days_1_30: String,
    pub days_31_60: String,
    pub days_61_90: String,
    pub days_90_plus: String,
}

impl From<Ageing> for AgeingDto {
    fn from(a: Ageing) -> Self {
        Self {
            not_due: money(a.not_due),
            days_1_30: money(a.days_1_30),
            days_31_60: money(a.days_31_60),
            days_61_90: money(a.days_61_90),
            days_90_plus: money(a.days_90_plus),
        }
    }
}

/// The open limit request of a customer.
#[derive(Debug, Serialize, ToSchema)]
pub struct PendingLimitDto {
    pub id: Uuid,
    #[schema(example = "CLR-00001")]
    pub code: String,
    #[schema(example = "130000.00")]
    pub requested_limit: String,
}

/// A customer's credit position. Used = latest balance + open orders (confirmed and awaiting-
/// approval sales orders at their frozen prices); available = limit − used. Without a limit the customer buys for cash
/// only: `credit_limit`, `available` and `used_percent` are null.
#[derive(Debug, Serialize, ToSchema)]
pub struct CreditSummaryDto {
    #[schema(example = "100000.00")]
    pub credit_limit: Option<String>,
    /// The latest balance recorded; null when none was.
    #[schema(example = "94800.00")]
    pub balance: Option<String>,
    /// Its date (YYYY-MM-DD).
    pub balance_as_of: Option<String>,
    /// The balance comes from posted entries (the customer has ledger history); recorded
    /// balances and balance files no longer apply to it.
    pub balance_from_ledger: bool,
    /// Orders not yet invoiced, with VAT: what is not delivered, and what is delivered but not
    /// on an issued invoice.
    #[schema(example = "0.00")]
    pub open_orders: String,
    #[schema(example = "94800.00")]
    pub used: String,
    /// Negative when over the limit.
    #[schema(example = "5200.00")]
    pub available: Option<String>,
    /// Everything past due in the latest balance.
    #[schema(example = "12400.00")]
    pub overdue: String,
    pub over_limit: bool,
    /// Used ÷ limit in percent, 1 decimal place; null without a limit or with a zero one.
    #[schema(example = "94.8")]
    pub used_percent: Option<String>,
    pub pending_limit_request: Option<PendingLimitDto>,
    /// The latest balance's age bands: only for `customers.credit.manage` or
    /// `customers.credit.approve` holders, null otherwise.
    pub ageing: Option<AgeingDto>,
}

impl CreditSummaryDto {
    /// `detail`: the caller may see the age bands.
    pub fn new(f: &CreditFigures, detail: bool) -> Self {
        let open_orders = f.open_orders;
        let p = credit::position(f.credit_limit, f.balance.map(|b| b.balance), open_orders);
        let mut overdue = f.balance.map(|b| b.ageing.overdue()).unwrap_or_default();
        overdue.rescale(2);
        Self {
            credit_limit: f.credit_limit.map(money),
            balance: f.balance.map(|b| money(b.balance)),
            balance_as_of: f.balance.map(|b| b.as_of.to_string()),
            balance_from_ledger: f.balance.is_some_and(|b| b.from_ledger),
            open_orders: money(open_orders),
            used: money(p.used),
            available: p.available.map(money),
            overdue: money(overdue),
            over_limit: p.over_limit,
            used_percent: p.used_percent.map(|u| format!("{u:.1}")),
            pending_limit_request: f.pending.as_ref().map(|p| PendingLimitDto {
                id: p.id.as_uuid(),
                code: p.code.clone(),
                requested_limit: money(p.requested_limit),
            }),
            ageing: if detail {
                f.balance.map(|b| b.ageing.into())
            } else {
                None
            },
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LimitRequestStatusDto {
    /// Waiting for a director.
    Submitted,
    /// The customer's limit was set to the requested one.
    Approved,
    Rejected,
    /// By the requester.
    Withdrawn,
}

impl From<LimitRequestStatus> for LimitRequestStatusDto {
    fn from(s: LimitRequestStatus) -> Self {
        match s {
            LimitRequestStatus::Submitted => Self::Submitted,
            LimitRequestStatus::Approved => Self::Approved,
            LimitRequestStatus::Rejected => Self::Rejected,
            LimitRequestStatus::Withdrawn => Self::Withdrawn,
        }
    }
}

impl From<LimitRequestStatusDto> for LimitRequestStatus {
    fn from(s: LimitRequestStatusDto) -> Self {
        match s {
            LimitRequestStatusDto::Submitted => Self::Submitted,
            LimitRequestStatusDto::Approved => Self::Approved,
            LimitRequestStatusDto::Rejected => Self::Rejected,
            LimitRequestStatusDto::Withdrawn => Self::Withdrawn,
        }
    }
}

/// Ask for a customer's credit limit to change.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreditLimitRequestCreate {
    /// KES, zero or more ("0.00": no credit), at most 2 decimal places.
    #[schema(example = "130000.00")]
    pub requested_limit: String,
    /// Why: 1-1000 characters.
    #[schema(example = "Opening a second outlet; pays within terms")]
    pub reason: String,
}

/// Approve, reject or withdraw an open request.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreditLimitDecisionRequest {
    /// The request's `version` as read.
    pub expected_version: i32,
    /// Required to reject; 1-1000 characters.
    pub comment: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditLimitRequestDto {
    pub id: Uuid,
    #[schema(example = "CLR-00001")]
    pub code: String,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub home_branch_name: Option<String>,
    /// In force when requested; null: cash only.
    #[schema(example = "100000.00")]
    pub current_limit: Option<String>,
    #[schema(example = "130000.00")]
    pub requested_limit: String,
    /// Requested − current (current null counts as zero).
    #[schema(example = "30000.00")]
    pub change: String,
    pub reason: String,
    pub status: LimitRequestStatusDto,
    /// The customer import whose file gave this opening limit.
    pub import_run_id: Option<Uuid>,
    /// Never the approver.
    pub requested_by_id: Uuid,
    pub requested_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub requested_at: OffsetDateTime,
    pub decided_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub decided_at: Option<OffsetDateTime>,
    pub decision_comment: Option<String>,
    /// Send back as `expected_version` to decide.
    pub version: i32,
}

impl From<CreditLimitRequest> for CreditLimitRequestDto {
    fn from(r: CreditLimitRequest) -> Self {
        let mut change = r.requested_limit - r.current_limit.unwrap_or_default();
        change.rescale(2);
        Self {
            id: r.id.as_uuid(),
            code: r.code,
            customer_id: r.customer_id.as_uuid(),
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            home_branch_name: r.home_branch_name,
            current_limit: r.current_limit.map(money),
            requested_limit: money(r.requested_limit),
            change: money(change),
            reason: r.reason,
            status: r.status.into(),
            import_run_id: r.import_run_id.map(|i| i.as_uuid()),
            requested_by_id: r.requested_by.as_uuid(),
            requested_by_name: r.requested_by_name,
            requested_at: r.requested_at,
            decided_by_name: r.decided_by_name,
            decided_at: r.decided_at,
            decision_comment: r.decision_comment,
            version: r.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditLimitRequestPage {
    /// Newest first.
    pub items: Vec<CreditLimitRequestDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CreditLimitRequestQuery {
    pub status: Option<LimitRequestStatusDto>,
    pub customer_id: Option<Uuid>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
    pub after: Option<Uuid>,
}

/// A customer's balance as finance knows it. Blank bands count as zero; a blank `not_due` is
/// what the other bands leave; with every band blank the whole balance is not yet due. The
/// bands must add up to the balance.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CustomerBalanceRequest {
    /// The balance's date, today or earlier: 2026-12-01 or 01/12/2026.
    #[schema(example = "2026-12-01")]
    pub as_of: String,
    /// KES; negative when the customer is in credit.
    #[schema(example = "94800.00")]
    pub balance: String,
    pub not_due: Option<String>,
    pub days_1_30: Option<String>,
    pub days_31_60: Option<String>,
    pub days_61_90: Option<String>,
    pub days_90_plus: Option<String>,
    /// At most 500 characters.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BalanceSourceDto {
    /// Typed by finance.
    Manual,
    /// From a balance file.
    Upload,
}

impl From<BalanceSource> for BalanceSourceDto {
    fn from(s: BalanceSource) -> Self {
        match s {
            BalanceSource::Manual => Self::Manual,
            BalanceSource::Upload => Self::Upload,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerBalanceDto {
    pub id: Uuid,
    pub customer_id: Uuid,
    /// YYYY-MM-DD.
    pub as_of: String,
    pub balance: String,
    pub ageing: AgeingDto,
    pub overdue: String,
    pub source: BalanceSourceDto,
    pub upload_run_id: Option<Uuid>,
    pub note: Option<String>,
    pub recorded_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub recorded_at: OffsetDateTime,
}

impl From<CustomerBalance> for CustomerBalanceDto {
    fn from(b: CustomerBalance) -> Self {
        let mut overdue = b.ageing.overdue();
        overdue.rescale(2);
        Self {
            id: b.id.as_uuid(),
            customer_id: b.customer_id.as_uuid(),
            as_of: b.as_of.to_string(),
            balance: money(b.balance),
            ageing: b.ageing.into(),
            overdue: money(overdue),
            source: b.source.into(),
            upload_run_id: b.upload_run_id.map(|u| u.as_uuid()),
            note: b.note,
            recorded_by_name: b.recorded_by_name,
            recorded_at: b.recorded_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CustomerBalancePage {
    /// The one in force first: latest `as_of`, then latest recorded.
    pub items: Vec<CustomerBalanceDto>,
    pub next_cursor: Option<Uuid>,
}

/// One customer in credit control.
#[derive(Debug, Serialize, ToSchema)]
pub struct CreditControlRowDto {
    pub customer_id: Uuid,
    pub code: String,
    pub name: String,
    pub home_branch_id: Option<Uuid>,
    pub home_branch_name: Option<String>,
    pub status: CustomerStatusDto,
    pub status_reason: Option<String>,
    /// With the age bands.
    pub credit: CreditSummaryDto,
}

impl From<CreditControlRow> for CreditControlRowDto {
    fn from(r: CreditControlRow) -> Self {
        Self {
            customer_id: r.customer_id.as_uuid(),
            code: r.code,
            name: r.name,
            home_branch_id: r.home_branch_id.map(|b| b.as_uuid()),
            home_branch_name: r.home_branch_name,
            status: r.status.into(),
            status_reason: r.status_reason,
            credit: CreditSummaryDto::new(&r.figures, true),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CreditControlPage {
    /// By name.
    pub items: Vec<CreditControlRowDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BalanceUploadStatusDto {
    /// Checked, not applied yet.
    Checked,
    Applied,
}

impl From<UploadRunStatus> for BalanceUploadStatusDto {
    fn from(s: UploadRunStatus) -> Self {
        match s {
            UploadRunStatus::Checked => Self::Checked,
            UploadRunStatus::Applied => Self::Applied,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BalanceUploadRowStatusDto {
    /// Recorded when applied.
    Ok,
    /// Fix the file: left out.
    Error,
}

impl From<UploadRowStatus> for BalanceUploadRowStatusDto {
    fn from(s: UploadRowStatus) -> Self {
        match s {
            UploadRowStatus::Ok => Self::Ok,
            UploadRowStatus::Error => Self::Error,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BalanceUploadColumnDto {
    pub file_column: String,
    /// The field it was read as; null when ignored.
    pub field: Option<String>,
    pub sample: String,
}

impl From<UploadColumn> for BalanceUploadColumnDto {
    fn from(c: UploadColumn) -> Self {
        Self {
            file_column: c.file_column,
            field: c.field,
            sample: c.sample,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BalanceUploadRowErrorDto {
    /// The column (`customer_code`, `balance`, `days_31_60`, …).
    pub field: String,
    pub message: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BalanceUploadRowDto {
    /// The file's row number (the header is row 1).
    pub row: u32,
    /// The values read, by field, as typed.
    pub values: BTreeMap<String, String>,
    pub status: BalanceUploadRowStatusDto,
    pub errors: Vec<BalanceUploadRowErrorDto>,
    pub customer_id: Option<Uuid>,
    pub customer_code: Option<String>,
    pub customer_name: Option<String>,
    /// Ok rows: the checked figures (`as_of`, `balance`, `not_due`, `days_1_30` …
    /// `days_90_plus`), as recorded when applied.
    pub checked: Option<BTreeMap<String, String>>,
}

impl From<BalanceUploadRow> for BalanceUploadRowDto {
    fn from(r: BalanceUploadRow) -> Self {
        Self {
            row: r.row,
            values: r.values,
            status: r.status.into(),
            errors: r
                .errors
                .into_iter()
                .map(|e| BalanceUploadRowErrorDto {
                    field: e.field,
                    message: e.message,
                })
                .collect(),
            customer_id: r.customer_id.map(|c| c.as_uuid()),
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            checked: r.checked,
        }
    }
}

/// A checked balance file, with every row.
#[derive(Debug, Serialize, ToSchema)]
pub struct BalanceUploadDto {
    pub id: Uuid,
    pub file_name: String,
    pub file_sha256: String,
    /// The sheet read, for a workbook.
    pub sheet: Option<String>,
    pub status: BalanceUploadStatusDto,
    /// Empty in the list.
    pub columns: Vec<BalanceUploadColumnDto>,
    /// Empty in the list.
    pub rows: Vec<BalanceUploadRowDto>,
    pub total_rows: u32,
    pub ok_rows: u32,
    pub error_rows: u32,
    /// Balances recorded, once applied.
    pub applied_rows: Option<u32>,
    pub checked_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    pub applied_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub applied_at: Option<OffsetDateTime>,
}

impl From<BalanceUploadRun> for BalanceUploadDto {
    fn from(r: BalanceUploadRun) -> Self {
        Self {
            id: r.id.as_uuid(),
            file_name: r.file_name,
            file_sha256: r.file_sha256,
            sheet: r.sheet,
            status: r.status.into(),
            columns: r.columns.into_iter().map(Into::into).collect(),
            rows: r.rows.into_iter().map(Into::into).collect(),
            total_rows: r.counts.total,
            ok_rows: r.counts.ok,
            error_rows: r.counts.error,
            applied_rows: r.counts.applied,
            checked_by_name: r.checked_by_name,
            checked_at: r.checked_at,
            applied_by_name: r.applied_by_name,
            applied_at: r.applied_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BalanceUploadPage {
    /// Newest first, without columns and rows.
    pub items: Vec<BalanceUploadDto>,
    pub next_cursor: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ImportLimitSkippedDto {
    pub customer_code: String,
    pub reason: String,
}

/// What raising an import's credit limits did.
#[derive(Debug, Serialize, ToSchema)]
pub struct ImportLimitsDto {
    /// The requests raised, waiting for a director.
    pub raised: Vec<CreditLimitRequestDto>,
    /// Customers with a limit in the file that got no request, and why.
    pub skipped: Vec<ImportLimitSkippedDto>,
}

impl From<ImportLimits> for ImportLimitsDto {
    fn from(l: ImportLimits) -> Self {
        Self {
            raised: l.raised.into_iter().map(Into::into).collect(),
            skipped: l
                .skipped
                .into_iter()
                .map(|(customer_code, reason)| ImportLimitSkippedDto {
                    customer_code,
                    reason,
                })
                .collect(),
        }
    }
}
