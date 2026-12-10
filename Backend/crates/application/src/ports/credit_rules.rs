//! Credit rules store (plan `finance` phase 8.3): the facts the rules read, their state per
//! customer and the durable job that runs them.

use std::collections::BTreeSet;

use medina_domain::finance::credit_control::{Facts, Finding};
use medina_domain::sales::customers::{CustomerStatus, StatusSource};
use medina_domain::shared::ids::{CustomerId, OrganizationId};
use time::{Date, OffsetDateTime};

use crate::error::AppResult;

/// One customer as the rules see it on the day of the run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerFacts {
    pub facts: Facts,
    pub status: CustomerStatus,
    pub source: StatusSource,
    /// The day (Nairobi) a person last released a hold the rules had placed, when that is the
    /// customer's latest status change.
    pub person_released_on: Option<Date>,
    /// The facts behind the rules' latest hold.
    pub hold_keys: BTreeSet<String>,
    /// The customer's latest status change when the facts were read (`None`: never changed).
    /// The rules change the status only if it is still the latest (finding 6 of the review).
    pub last_change: Option<uuid::Uuid>,
}

/// What the rules found for one customer on `as_of`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleState {
    pub customer: CustomerId,
    pub as_of: Date,
    pub exempt: bool,
    pub holds: Vec<Finding>,
    pub warnings: Vec<Finding>,
    pub waived: Vec<Finding>,
    pub hold_keys: BTreeSet<String>,
}

/// A run of the credit rules: the whole organization each day, or one customer after an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesRun {
    pub organization: OrganizationId,
    pub as_of: Date,
    pub customer: Option<CustomerId>,
    /// Not before.
    pub run_after: Option<OffsetDateTime>,
    /// Once per key, ever (`credit_rules:{org}:{date}` for the daily run).
    pub dedupe_key: String,
}

pub trait CreditRulesStore: Send + Sync {
    /// Every organization, for the worker's start-up.
    fn organizations(&self) -> impl Future<Output = AppResult<Vec<OrganizationId>>> + Send;

    /// The facts of every customer that is not blocked (or of one), on `as_of`.
    fn customer_facts(
        &self,
        organization: OrganizationId,
        as_of: Date,
        customer: Option<CustomerId>,
    ) -> impl Future<Output = AppResult<Vec<CustomerFacts>>> + Send;

    /// Keeps what the rules found; the same findings again change nothing.
    /// Stamps `broken_at` once on current promises to pay whose date passed before `as_of`
    /// short of the amount (plan `finance` 8.5); the number stamped.
    fn mark_broken_promises(
        &self,
        organization: OrganizationId,
        as_of: Date,
        customer: Option<CustomerId>,
    ) -> impl Future<Output = AppResult<u64>> + Send;

    fn save_rule_state(
        &self,
        organization: OrganizationId,
        state: &RuleState,
    ) -> impl Future<Output = AppResult<()>> + Send;

    /// Queues a run (once per dedupe key).
    fn schedule_rules(&self, run: &RulesRun) -> impl Future<Output = AppResult<()>> + Send;
}
