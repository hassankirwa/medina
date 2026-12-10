//! Telesales shapes (plan `sales-orders`, phase 4): call records, callbacks and the call desk.

use medina_application::ports::names::Names;
use medina_application::ports::telesales::{Call, Callback};
use medina_application::telesales::Desk;
use medina_domain::sales::calls::{
    CallDirection, CallOutcome, CallPurpose, CallStatus, CallbackStatus, call_code,
};
use medina_domain::sales::orders::order_code;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

/// Mirrors a domain enum as an API enum (same snake_case words).
macro_rules! mirror {
    ($(#[$meta:meta])* $dto:ident <=> $domain:ident { $($variant:ident),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
        #[serde(rename_all = "snake_case")]
        pub enum $dto { $($variant),+ }

        impl From<$domain> for $dto {
            fn from(v: $domain) -> Self {
                match v { $($domain::$variant => Self::$variant),+ }
            }
        }

        impl From<$dto> for $domain {
            fn from(v: $dto) -> Self {
                match v { $($dto::$variant => Self::$variant),+ }
            }
        }
    };
}

mirror!(
    /// Who rang whom.
    CallDirectionDto <=> CallDirection { Inbound, Outbound }
);
mirror!(
    /// What a call or callback is for: selling, or collecting what is owed (logged by
    /// `finance.collections` holders at the customer's home branch; never takes an order).
    CallPurposeDto <=> CallPurpose { Sales, Collections }
);
mirror!(
    /// In progress while the agent is on the phone.
    CallStatusDto <=> CallStatus { InProgress, Ended }
);
mirror!(
    /// How a call ended.
    CallOutcomeDto <=> CallOutcome {
        OrderTaken, CallbackScheduled, Information, NoAnswer, NotInterested, Complaint, Other
    }
);
mirror!(
    /// open → in progress → completed, or cancelled.
    CallbackStatusDto <=> CallbackStatus { Open, InProgress, Completed, Cancelled }
);

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StartCallRequest {
    pub site_id: Uuid,
    pub customer_id: Uuid,
    /// `sales` when absent.
    pub purpose: Option<CallPurposeDto>,
    pub direction: CallDirectionDto,
    /// The number rung or ringing.
    pub phone: Option<String>,
    /// For a call already made (at most 7 days ago); now when absent.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub started_at: Option<OffsetDateTime>,
    /// The callback this call works on.
    pub callback_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EndCallRequest {
    pub expected_version: i32,
    pub outcome: CallOutcomeDto,
    pub notes: Option<String>,
    /// Required with `order_taken`; an order of the same customer.
    pub order_id: Option<Uuid>,
    /// From start to now when absent; 0 to 14400.
    pub duration_seconds: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CallbackRequest {
    pub site_id: Uuid,
    pub customer_id: Uuid,
    /// `sales` when absent.
    pub purpose: Option<CallPurposeDto>,
    /// The caller when absent; must take callbacks at the site.
    pub assignee_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub due_at: OffsetDateTime,
    pub reason: String,
    /// The call it was promised in.
    pub call_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ChangeCallbackRequest {
    pub expected_version: i32,
    /// Unchanged when absent.
    pub assignee_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub due_at: OffsetDateTime,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NextCallbackRequest {
    pub assignee_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub due_at: OffsetDateTime,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CompleteCallbackRequest {
    pub expected_version: i32,
    pub outcome: String,
    /// The call that completed it.
    pub call_id: Option<Uuid>,
    /// Schedules the next callback with the same customer.
    pub next: Option<NextCallbackRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CancelCallbackRequest {
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CallbackVersionRequest {
    pub expected_version: i32,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CallDto {
    pub id: Uuid,
    /// CALL-00001.
    pub reference: String,
    pub site_id: Uuid,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub purpose: CallPurposeDto,
    pub direction: CallDirectionDto,
    pub phone: Option<String>,
    pub agent_id: Uuid,
    pub agent_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
    pub duration_seconds: Option<i32>,
    pub status: CallStatusDto,
    pub outcome: Option<CallOutcomeDto>,
    pub notes: Option<String>,
    pub order_id: Option<Uuid>,
    /// SO-00001 of the linked order.
    pub order_reference: Option<String>,
    pub callback_id: Option<Uuid>,
    pub version: i32,
}

impl CallDto {
    pub fn named(c: Call, names: &Names) -> Self {
        Self {
            id: c.id.as_uuid(),
            reference: call_code(c.number),
            site_id: c.site_id.as_uuid(),
            customer_id: c.customer_id.as_uuid(),
            customer_code: c.customer_code,
            customer_name: c.customer_name,
            purpose: c.purpose.into(),
            direction: c.direction.into(),
            phone: c.phone,
            agent_id: c.agent_id.as_uuid(),
            agent_name: names.user(c.agent_id),
            started_at: c.started_at,
            ended_at: c.ended_at,
            duration_seconds: c.duration_seconds,
            status: c.status.into(),
            outcome: c.outcome.map(Into::into),
            notes: c.notes,
            order_id: c.order_id.map(|o| o.as_uuid()),
            order_reference: c.order_number.map(order_code),
            callback_id: c.callback_id.map(|b| b.as_uuid()),
            version: c.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CallbackDto {
    pub id: Uuid,
    pub site_id: Uuid,
    pub customer_id: Uuid,
    pub customer_code: String,
    pub customer_name: String,
    pub purpose: CallPurposeDto,
    pub assignee_id: Uuid,
    pub assignee_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub due_at: OffsetDateTime,
    pub reason: String,
    pub status: CallbackStatusDto,
    /// What came of it (completed), or why it was cancelled.
    pub outcome: Option<String>,
    pub source_call_id: Option<Uuid>,
    pub completed_call_id: Option<Uuid>,
    pub next_callback_id: Option<Uuid>,
    pub created_by_name: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub closed_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub closed_at: Option<OffsetDateTime>,
    pub version: i32,
}

impl CallbackDto {
    pub fn named(c: Callback, names: &Names) -> Self {
        Self {
            id: c.id.as_uuid(),
            site_id: c.site_id.as_uuid(),
            customer_id: c.customer_id.as_uuid(),
            customer_code: c.customer_code,
            customer_name: c.customer_name,
            purpose: c.purpose.into(),
            assignee_id: c.assignee_id.as_uuid(),
            assignee_name: names.user(c.assignee_id),
            due_at: c.due_at,
            reason: c.reason,
            status: c.status.into(),
            outcome: c.outcome,
            source_call_id: c.source_call_id.map(|x| x.as_uuid()),
            completed_call_id: c.completed_call_id.map(|x| x.as_uuid()),
            next_callback_id: c.next_callback_id.map(|x| x.as_uuid()),
            created_by_name: names.user(c.created_by),
            created_at: c.created_at,
            closed_by_name: names.user_opt(c.closed_by),
            closed_at: c.closed_at,
            version: c.version,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CallPage {
    pub items: Vec<CallDto>,
    /// Pass as `before` for the next page; null on the last.
    pub next_before: Option<i32>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct CallbackList {
    pub items: Vec<CallbackDto>,
}

/// The agent's call desk (T1). Open orders come from `GET /sales-orders?mine=true`.
#[derive(Debug, Serialize, ToSchema)]
pub struct DeskDto {
    pub site_id: Uuid,
    #[serde(with = "time::serde::rfc3339")]
    pub now: OffsetDateTime,
    /// More than 15 minutes late.
    pub overdue: Vec<CallbackDto>,
    /// Due within 15 minutes either side of now.
    pub due_now: Vec<CallbackDto>,
    pub later_today: Vec<CallbackDto>,
    /// The next 20 open callbacks after today.
    pub upcoming: Vec<CallbackDto>,
    /// The caller's call in progress.
    pub open_call: Option<CallDto>,
    /// The caller's last 10 calls.
    pub recent_calls: Vec<CallDto>,
}

impl DeskDto {
    pub fn named(d: Desk, names: &Names) -> Self {
        let cbs = |v: Vec<Callback>| {
            v.into_iter()
                .map(|c| CallbackDto::named(c, names))
                .collect()
        };
        Self {
            site_id: d.site.as_uuid(),
            now: d.now,
            overdue: cbs(d.overdue),
            due_now: cbs(d.due_now),
            later_today: cbs(d.later_today),
            upcoming: cbs(d.upcoming),
            open_call: d.open_call.map(|c| CallDto::named(c, names)),
            recent_calls: d
                .recent_calls
                .into_iter()
                .map(|c| CallDto::named(c, names))
                .collect(),
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CallQuery {
    pub customer_id: Option<Uuid>,
    pub site_id: Option<Uuid>,
    pub purpose: Option<CallPurposeDto>,
    /// `true`: only the caller's calls.
    pub mine: Option<bool>,
    pub before: Option<i32>,
    /// 1-200, default 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct CallbackQuery {
    pub customer_id: Option<Uuid>,
    pub site_id: Option<Uuid>,
    pub purpose: Option<CallPurposeDto>,
    /// `true`: only callbacks assigned to the caller.
    pub mine: Option<bool>,
    /// `open` (open and in progress) or `closed` (completed and cancelled); all when absent.
    pub state: Option<CallbackStateDto>,
    /// 1-500, default 100.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CallbackStateDto {
    Open,
    Closed,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DeskQuery {
    /// The first site the caller works at when absent.
    pub site_id: Option<Uuid>,
}
