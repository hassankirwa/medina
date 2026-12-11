//! Collections and credit profile shapes (plan `finance` 8.5, 8.6; designs F11, F11p, F10b).
//! Amounts are exact decimal strings; dates YYYY-MM-DD.

use medina_application::ports::collections::{
    CollectionNote, LastPayment, OldestOverdue, PaymentBehaviour, Promise, StatusChange,
    StoredRuleState, WorklistRow,
};
use medina_application::ports::names::Names;
use medina_application::receivables::CreditProfile;
use medina_domain::finance::collections::{OverdueBand, PromiseStatus};
use medina_domain::finance::credit_control::{Finding, Suggestion};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::dto::credit::CreditSummaryDto;

/// Where a promise to pay stands: open until its date; kept when the amount was paid (even
/// early); partly kept or broken when the date passed short; superseded when a newer promise
/// replaced it while open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PromiseStatusDto {
    Open,
    Kept,
    PartlyKept,
    Broken,
    Superseded,
}

impl From<PromiseStatus> for PromiseStatusDto {
    fn from(s: PromiseStatus) -> Self {
        match s {
            PromiseStatus::Open => Self::Open,
            PromiseStatus::Kept => Self::Kept,
            PromiseStatus::PartlyKept => Self::PartlyKept,
            PromiseStatus::Broken => Self::Broken,
            PromiseStatus::Superseded => Self::Superseded,
        }
    }
}

/// The oldest overdue invoice's age: 1-30, 31-60, 61-90 or over 90 days past due.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
pub enum OverdueBandDto {
    #[serde(rename = "1_30")]
    Days1To30,
    #[serde(rename = "31_60")]
    Days31To60,
    #[serde(rename = "61_90")]
    Days61To90,
    #[serde(rename = "over_90")]
    Over90,
}

impl From<OverdueBandDto> for OverdueBand {
    fn from(b: OverdueBandDto) -> Self {
        match b {
            OverdueBandDto::Days1To30 => Self::Days1To30,
            OverdueBandDto::Days31To60 => Self::Days31To60,
            OverdueBandDto::Days61To90 => Self::Days61To90,
            OverdueBandDto::Over90 => Self::Over90,
        }
    }
}

fn money(m: medina_domain::finance::money::Money) -> String {
    format!("{:.2}", m.as_decimal())
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PromiseDto {
    pub id: Uuid,
    pub customer_id: Uuid,
    #[schema(example = "20000.00")]
    pub amount: String,
    pub promised_on: String,
    pub due_on: String,
    /// Payments (not reversed) dated from the promise to its date, or to today before then.
    #[schema(example = "0.00")]
    pub paid: String,
    pub status: PromiseStatusDto,
    /// The collection call it was made in.
    pub call_id: Option<Uuid>,
    pub note: Option<String>,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// When the credit rules found it broken (or partly kept).
    #[serde(with = "time::serde::rfc3339::option")]
    pub broken_at: Option<OffsetDateTime>,
}

impl PromiseDto {
    pub fn named(p: Promise, names: &Names) -> Self {
        Self {
            id: p.id.as_uuid(),
            customer_id: p.customer_id.as_uuid(),
            amount: money(p.amount),
            promised_on: p.promised_on.to_string(),
            due_on: p.due_on.to_string(),
            paid: money(p.paid),
            status: p.status.into(),
            call_id: p.call_id.map(|c| c.as_uuid()),
            note: p.note,
            created_by_name: names.user(p.created_by),
            created_at: p.created_at,
            broken_at: p.broken_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CollectionNoteDto {
    pub id: Uuid,
    pub customer_id: Uuid,
    pub body: String,
    /// Suggests that finance request a write-off.
    pub suggests_write_off: bool,
    pub call_id: Option<Uuid>,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

impl CollectionNoteDto {
    pub fn named(n: CollectionNote, names: &Names) -> Self {
        Self {
            id: n.id.as_uuid(),
            customer_id: n.customer_id.as_uuid(),
            body: n.body,
            suggests_write_off: n.suggests_write_off,
            call_id: n.call_id.map(|c| c.as_uuid()),
            created_by_name: names.user(n.created_by),
            created_at: n.created_at,
        }
    }
}

/// One customer on the collections worklist.
#[derive(Debug, Serialize, ToSchema)]
pub struct WorklistRowDto {
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    /// `active`, `on_hold` or `blocked`.
    pub status: String,
    /// `person` or `credit_rule`.
    pub status_source: String,
    pub home_branch_id: Option<Uuid>,
    pub home_branch_name: Option<String>,
    /// Open invoices past due.
    #[schema(example = "43200.00")]
    pub overdue: String,
    /// Days past due of the oldest overdue invoice; null when nothing is overdue.
    pub oldest_days: Option<i32>,
    pub assignee_id: Option<Uuid>,
    pub assignee_name: Option<String>,
    /// The customer's current promise.
    pub promise: Option<PromiseDto>,
    /// A write-off waits for the director.
    pub write_off_requested: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_call_at: Option<OffsetDateTime>,
}

impl WorklistRowDto {
    pub fn named(r: WorklistRow, names: &Names) -> Self {
        Self {
            customer_id: r.customer_id.as_uuid(),
            customer_code: r.customer_code,
            customer_name: r.customer_name,
            status: r.status,
            status_source: r.status_source,
            home_branch_id: r.home_branch_id.map(|b| b.as_uuid()),
            home_branch_name: r.home_branch_name,
            overdue: money(r.overdue),
            oldest_days: r.oldest_days,
            assignee_id: r.assignee_id.map(|u| u.as_uuid()),
            assignee_name: names.user_opt(r.assignee_id),
            promise: r.promise.map(|p| PromiseDto::named(p, names)),
            write_off_requested: r.write_off_requested,
            last_call_at: r.last_call_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct WorklistPageDto {
    pub items: Vec<WorklistRowDto>,
    /// Every customer matching the filter.
    pub total: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct WorklistQuery {
    pub assignee_id: Option<Uuid>,
    /// The customers' home branch.
    pub branch_id: Option<Uuid>,
    /// Only customers whose current promise is broken or partly kept.
    pub broken_only: Option<bool>,
    /// The oldest overdue invoice's band: `1_30`, `31_60`, `61_90`, `over_90`.
    pub band: Option<OverdueBandDto>,
    /// 1-500, default 100.
    pub limit: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AssignRequest {
    /// Holds `finance.collections`; null to unassign.
    pub assignee_id: Option<Uuid>,
}

/// A person a customer's collections may be assigned to.
#[derive(Debug, Serialize, ToSchema)]
pub struct CollectorDto {
    pub user_id: Uuid,
    pub name: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CollectorList {
    pub items: Vec<CollectorDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AssignmentDto {
    pub customer_id: Uuid,
    pub assignee_id: Option<Uuid>,
    /// False when it was already so.
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PromiseRequest {
    #[schema(example = "20000.00")]
    pub amount: String,
    /// YYYY-MM-DD, today to 30 days ahead (Nairobi).
    pub due_on: String,
    /// A collection call with the customer.
    pub call_id: Option<Uuid>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NoteRequest {
    pub body: String,
    #[serde(default)]
    pub suggests_write_off: bool,
    pub call_id: Option<Uuid>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PromiseList {
    pub items: Vec<PromiseDto>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CollectionNoteList {
    pub items: Vec<CollectionNoteDto>,
}

// ---- credit profile (F10b) ----

/// What a credit rule found.
#[derive(Debug, Serialize, ToSchema)]
pub struct FindingDto {
    /// `overdue`, `over_limit`, `bounced_cheque`, `broken_promise`.
    pub rule: String,
    /// `off`, `warn` or `hold`.
    pub mode: String,
    /// Stable across runs: `overdue:<line>`, `over_limit`, `bounced:<id>`, `promise:<id>`.
    pub key: String,
    #[schema(example = "INV-2026-00141 66 days overdue (rule > 60)")]
    pub text: String,
}

impl From<Finding> for FindingDto {
    fn from(f: Finding) -> Self {
        Self {
            rule: f.rule.as_str().to_owned(),
            mode: f.mode.as_str().to_owned(),
            key: f.key,
            text: f.text,
        }
    }
}

/// The credit rules' last run of the customer.
#[derive(Debug, Serialize, ToSchema)]
pub struct RuleStateDto {
    pub as_of: String,
    #[serde(with = "time::serde::rfc3339")]
    pub evaluated_at: OffsetDateTime,
    /// The customer is exempt from the rules.
    pub exempt: bool,
    pub holds: Vec<FindingDto>,
    pub warnings: Vec<FindingDto>,
    /// Facts behind a hold a person released, not holding again within the grace.
    pub waived: Vec<FindingDto>,
}

impl From<StoredRuleState> for RuleStateDto {
    fn from(s: StoredRuleState) -> Self {
        let f = |v: Vec<Finding>| v.into_iter().map(Into::into).collect();
        Self {
            as_of: s.as_of.to_string(),
            evaluated_at: s.evaluated_at,
            exempt: s.exempt,
            holds: f(s.holds),
            warnings: f(s.warnings),
            waived: f(s.waived),
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct LastPaymentDto {
    pub id: Uuid,
    #[schema(example = "RCP-2026-00889")]
    pub document: String,
    pub date: String,
    pub amount: String,
    /// `cash`, `mpesa`, `bank`, `cheque`.
    pub method: String,
    /// When it bounced (was reversed); null otherwise.
    #[serde(with = "time::serde::rfc3339::option")]
    pub bounced_at: Option<OffsetDateTime>,
}

impl From<LastPayment> for LastPaymentDto {
    fn from(p: LastPayment) -> Self {
        Self {
            id: p.id,
            document: p.document,
            date: p.date.to_string(),
            amount: money(p.amount),
            method: p.method,
            bounced_at: p.bounced_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct OldestOverdueDto {
    pub document: String,
    pub due_date: String,
    pub days: i64,
    pub balance_due: String,
}

impl From<OldestOverdue> for OldestOverdueDto {
    fn from(o: OldestOverdue) -> Self {
        Self {
            document: o.document,
            due_date: o.due_date.to_string(),
            days: o.days,
            balance_due: money(o.balance_due),
        }
    }
}

/// How the customer pays, over the months the suggested limit looks at (its `months`
/// setting; 12 before credit control is approved).
#[derive(Debug, Serialize, ToSchema)]
pub struct PaymentBehaviourDto {
    /// Whole months since the first invoice, up to the months looked at.
    pub months_of_history: i64,
    /// Invoiced in the months looked at, with VAT.
    pub invoiced: String,
    /// Days from invoice to the payment matched to it, weighted by amount, 1 decimal place.
    #[schema(example = "58.0")]
    pub average_days_to_pay: Option<String>,
    /// The customer's terms in days; null for a cash customer.
    pub terms_days: Option<i64>,
    /// Invoices due in the months looked at.
    pub invoices_due: i64,
    /// Of those, settled after the due date or still open past it.
    pub paid_late: i64,
    pub last_payment: Option<LastPaymentDto>,
    pub oldest_overdue: Option<OldestOverdueDto>,
    /// The current promise to pay.
    pub promise: Option<PromiseDto>,
}

/// The suggested credit limit: `cash_customer` (none for cash terms), `not_enough_history`
/// (`months` of history, under the minimum) or `limit` (`amount`, one step lower when
/// `slow_payer`). A suggestion only: a limit changes through a request.
#[derive(Debug, Serialize, ToSchema)]
pub struct SuggestionDto {
    /// `cash_customer`, `not_enough_history` or `limit`.
    pub kind: String,
    pub months: Option<i64>,
    pub amount: Option<String>,
    pub slow_payer: Option<bool>,
}

impl From<Suggestion> for SuggestionDto {
    fn from(s: Suggestion) -> Self {
        match s {
            Suggestion::CashCustomer => Self {
                kind: "cash_customer".into(),
                months: None,
                amount: None,
                slow_payer: None,
            },
            Suggestion::NotEnoughHistory { months } => Self {
                kind: "not_enough_history".into(),
                months: Some(months),
                amount: None,
                slow_payer: None,
            },
            Suggestion::Limit { amount, slow_payer } => Self {
                kind: "limit".into(),
                months: None,
                amount: Some(money(amount)),
                slow_payer: Some(slow_payer),
            },
        }
    }
}

/// One change of the customer's status.
#[derive(Debug, Serialize, ToSchema)]
pub struct StatusChangeDto {
    pub from_status: String,
    pub to_status: String,
    /// `person` or `credit_rule`.
    pub source: String,
    pub reason: String,
    /// The person's name, or the service (`service:credit-rules`).
    pub by: String,
    #[serde(with = "time::serde::rfc3339")]
    pub changed_at: OffsetDateTime,
}

impl StatusChangeDto {
    fn named(c: StatusChange, names: &Names) -> Self {
        Self {
            by: c
                .actor_label
                .clone()
                .or_else(|| names.user_opt(c.changed_by))
                .unwrap_or_default(),
            from_status: c.from_status,
            to_status: c.to_status,
            source: c.source,
            reason: c.reason,
            changed_at: c.changed_at,
        }
    }
}

/// A customer's credit profile (F10b): exposure and ageing, payment behaviour, what the
/// credit rules found, the suggested limit and the hold history. Finance readers and credit
/// staff only (BD-51).
#[derive(Debug, Serialize, ToSchema)]
pub struct CreditProfileDto {
    pub as_of: String,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    /// `active`, `on_hold` or `blocked`.
    pub status: String,
    /// `person` or `credit_rule`.
    pub status_source: String,
    pub status_reason: Option<String>,
    pub home_branch_id: Option<Uuid>,
    pub home_branch_name: Option<String>,
    /// Limit, balance, open orders, used, available, overdue and the age bands.
    pub exposure: CreditSummaryDto,
    pub behaviour: PaymentBehaviourDto,
    /// Null before the rules first ran for the customer.
    pub rules: Option<RuleStateDto>,
    /// Null when no credit control value is in force.
    pub suggestion: Option<SuggestionDto>,
    /// Newest first, at most 20.
    pub history: Vec<StatusChangeDto>,
}

impl CreditProfileDto {
    pub fn named(p: CreditProfile, names: &Names) -> Self {
        let b: PaymentBehaviour = p.behaviour;
        Self {
            as_of: p.as_of.to_string(),
            customer_id: p.customer.id.as_uuid(),
            customer_code: p.customer.code,
            customer_name: p.customer.name,
            status: p.customer.status.as_str().to_owned(),
            status_source: p.customer.status_source.as_str().to_owned(),
            status_reason: p.customer.status_reason,
            home_branch_id: p.customer.home_branch_id.map(|b| b.as_uuid()),
            home_branch_name: p.customer.home_branch_name,
            exposure: CreditSummaryDto::new(&p.figures, true),
            behaviour: PaymentBehaviourDto {
                months_of_history: b.months_of_history,
                invoiced: money(b.invoiced),
                average_days_to_pay: b.average_days_to_pay.map(|d| format!("{d:.1}")),
                terms_days: p.terms_days,
                invoices_due: b.invoices_due,
                paid_late: b.paid_late,
                last_payment: b.last_payment.map(Into::into),
                oldest_overdue: b.oldest_overdue.map(Into::into),
                promise: p.promise.map(|x| PromiseDto::named(x, names)),
            },
            rules: p.rules.map(Into::into),
            suggestion: p.suggestion.map(Into::into),
            history: p
                .history
                .into_iter()
                .map(|c| StatusChangeDto::named(c, names))
                .collect(),
        }
    }
}
