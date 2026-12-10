//! The credit rules job (plan `finance` phase 8.3, rules 1-4; gate Q1, Q4).
//!
//! - Job kind `credit_rules`, payload `{organization_id, as_of, customer_id?}`. The daily run
//!   (no customer) is queued once per organization and day (`credit_rules:{org}:{date}`) at the
//!   setting's `run_at` in Nairobi (06:00 in the sample). Each daily run queues the next day's
//!   before it runs, so a day that fails for good does not stop the days after it; the worker
//!   queues today's for every organization when it starts, so a missed day catches up and two
//!   workers never run a day twice.
//! - Single-customer runs are queued in the same transaction as the event that may change the
//!   answer: a payment recorded or reversed (a bounced cheque), a credit note posted, a
//!   write-off approved or reversed.
//! - Each customer: the facts are evaluated (pure, [`credit_control::evaluate`]); a hold or a
//!   release goes through the Customers command (BD-56), which checks again under the row lock
//!   (and skips a customer whose status changed after the facts were read),
//!   so concurrent runs change a customer once; the findings are kept for the credit profile.
//!   A rerun on the same day finds the same and changes nothing.
//! - Current promises to pay whose date passed short are stamped broken once (plan 8.5); the
//!   broken-promise rule reads them while the customer still has something overdue.
//! - Nothing else runs until the director approves a credit control value.

use std::collections::BTreeSet;
use std::sync::Arc;

use medina_domain::finance::credit_control::{self, CreditControl, Decision, Grace};
use medina_domain::sales::customers::{CustomerStatus, StatusSource};
use medina_domain::shared::ids::{CustomerId, OrganizationId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use time::{Date, Duration, OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};
use uuid::Uuid;

use crate::customers::apply_credit_rule_status;
use crate::error::{AppError, AppResult};
use crate::finance_settings::effective_credit_control;
use crate::jobs::{HandlerFuture, JobFailure, JobHandler};
use crate::ports::credit_rules::{CreditRulesStore, CustomerFacts, RuleState, RulesRun};
use crate::ports::customers::CustomerStore;
use crate::ports::jobs::ClaimedJob;
use crate::ports::settings::SettingsStore;

pub const CREDIT_RULES_JOB: &str = "credit_rules";

/// Nairobi: UTC+3, no daylight saving.
pub fn nairobi() -> UtcOffset {
    UtcOffset::from_hms(3, 0, 0).unwrap_or(UtcOffset::UTC)
}

pub fn today_in_nairobi() -> Date {
    OffsetDateTime::now_utc().to_offset(nairobi()).date()
}

/// The moment of `day`'s run at `run_at` (hour, minute) in Nairobi.
pub fn run_time(day: Date, run_at: (u8, u8)) -> OffsetDateTime {
    let time = Time::from_hms(run_at.0, run_at.1, 0).unwrap_or(Time::MIDNIGHT);
    PrimitiveDateTime::new(day, time).assume_offset(nairobi())
}

/// The job's payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesPayload {
    pub organization_id: Uuid,
    /// "2026-12-10".
    pub as_of: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub customer_id: Option<Uuid>,
}

impl RulesRun {
    /// The daily run of `as_of`, at `run_at` Nairobi.
    pub fn daily(organization: OrganizationId, as_of: Date, run_at: (u8, u8)) -> Self {
        Self {
            organization,
            as_of,
            customer: None,
            run_after: Some(run_time(as_of, run_at)),
            dedupe_key: format!("credit_rules:{organization}:{as_of}"),
        }
    }

    pub fn payload(&self) -> serde_json::Value {
        json!(RulesPayload {
            organization_id: self.organization.as_uuid(),
            as_of: self.as_of.to_string(),
            customer_id: self.customer.map(|c| c.as_uuid()),
        })
    }
}

/// What one run did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunSummary {
    pub evaluated: usize,
    pub held: usize,
    pub released: usize,
    pub warned: usize,
}

/// Runs the rules for an organization (or one customer) on `as_of`. `None` when no credit
/// control value is in force.
pub async fn run<S: CreditRulesStore + CustomerStore + SettingsStore>(
    store: &S,
    organization: OrganizationId,
    as_of: Date,
    customer: Option<CustomerId>,
) -> AppResult<Option<RunSummary>> {
    // Promises broken by today are stamped whether or not the rules are in force: the
    // worklist and My Tasks show them.
    store
        .mark_broken_promises(organization, as_of, customer)
        .await?;
    let Some(settings) = effective_credit_control(store, organization).await? else {
        return Ok(None);
    };
    let mut summary = RunSummary::default();
    for c in store.customer_facts(organization, as_of, customer).await? {
        summary.evaluated += 1;
        let grace = c
            .person_released_on
            .map(|on| Grace::new(on, settings.release_grace_days, c.hold_keys.clone()))
            .filter(|g| as_of <= g.until);
        let evaluation = credit_control::evaluate(&c.facts, &settings, as_of, grace.as_ref());
        let decision = credit_control::decide(c.status, c.source, &evaluation, &settings);
        let id = c.facts.customer;
        let mut status = c.status;
        match &decision {
            Decision::Hold { reason } => {
                let facts = json!({"as_of": as_of, "holds": evaluation.holds,
                                   "warnings": evaluation.warnings});
                if apply_credit_rule_status(
                    store,
                    organization,
                    id,
                    CustomerStatus::OnHold,
                    reason,
                    &facts,
                    c.last_change,
                )
                .await?
                .is_some()
                {
                    summary.held += 1;
                    status = CustomerStatus::OnHold;
                }
            }
            Decision::Release { reason } => {
                let facts = json!({"as_of": as_of, "exempt": evaluation.exempt,
                                   "warnings": evaluation.warnings});
                if apply_credit_rule_status(
                    store,
                    organization,
                    id,
                    CustomerStatus::Active,
                    reason,
                    &facts,
                    c.last_change,
                )
                .await?
                .is_some()
                {
                    summary.released += 1;
                }
            }
            Decision::Leave => {}
        }
        if !evaluation.warnings.is_empty() {
            summary.warned += 1;
        }
        let hold_keys = hold_keys_after(&c, &decision, status, &evaluation, grace.as_ref());
        store
            .save_rule_state(
                organization,
                &RuleState {
                    customer: id,
                    as_of,
                    exempt: evaluation.exempt,
                    holds: evaluation.holds,
                    warnings: evaluation.warnings,
                    waived: evaluation.waived,
                    hold_keys,
                },
            )
            .await?;
    }
    Ok(Some(summary))
}

/// The keys behind the rules' hold, kept through a person's release for the grace (Q1).
///
/// While the rules hold the customer, every fact that would hold is kept: those that hold now,
/// those the grace waives, and those the grace knew. A person who releases a second hold then
/// gets a grace over all of them, not only the newest fact.
fn hold_keys_after(
    c: &CustomerFacts,
    decision: &Decision,
    status: CustomerStatus,
    evaluation: &credit_control::Evaluation,
    grace: Option<&Grace>,
) -> BTreeSet<String> {
    let held_by_rules = matches!(decision, Decision::Hold { .. })
        || (status == CustomerStatus::OnHold && c.source == StatusSource::CreditRule);
    if !held_by_rules || evaluation.holds.is_empty() {
        return c.hold_keys.clone();
    }
    let mut keys: BTreeSet<String> = evaluation
        .holds
        .iter()
        .chain(&evaluation.waived)
        .map(|h| h.key.clone())
        .collect();
    if let Some(g) = grace {
        keys.extend(g.known.iter().cloned());
    }
    keys
}

/// Queues today's daily run for every organization (the worker's start-up). Safe to repeat.
pub async fn schedule_today<S: CreditRulesStore + SettingsStore>(store: &S) -> AppResult<()> {
    let today = today_in_nairobi();
    for org in store.organizations().await? {
        let run_at = run_at(store, org).await?;
        store
            .schedule_rules(&RulesRun::daily(org, today, run_at))
            .await?;
    }
    Ok(())
}

async fn run_at<S: SettingsStore>(store: &S, org: OrganizationId) -> AppResult<(u8, u8)> {
    Ok(effective_credit_control(store, org)
        .await?
        .map_or_else(sample_run_at, |s| s.run_at))
}

fn sample_run_at() -> (u8, u8) {
    CreditControl::parse("", &CreditControl::sample()).map_or((6, 0), |s| s.run_at)
}

/// Runs queued credit rules. Idempotent: a run finds what it found before and changes nothing.
pub struct CreditRulesHandler<S> {
    store: S,
}

impl<S> CreditRulesHandler<S> {
    pub fn new(store: S) -> Arc<Self> {
        Arc::new(Self { store })
    }
}

impl<S: CreditRulesStore + CustomerStore + SettingsStore + 'static> CreditRulesHandler<S> {
    async fn work(&self, job: &ClaimedJob) -> AppResult<()> {
        let payload: RulesPayload = serde_json::from_value(job.payload.clone())
            .map_err(|e| AppError::field("payload", e.to_string()))?;
        let org = OrganizationId::from_uuid(payload.organization_id);
        let customer = payload.customer_id.map(CustomerId::from_uuid);
        let as_of = crate::credit::parse_date(&payload.as_of)
            .ok_or_else(|| AppError::field("payload.as_of", "is not a date"))?;
        if customer.is_none() {
            // The next day's run, once, queued before this one runs: a day that fails for good
            // does not stop the days after it. A setting that cannot be read runs at the
            // sample's time.
            let next = as_of + Duration::days(1);
            let run_at = run_at(&self.store, org)
                .await
                .unwrap_or_else(|_| sample_run_at());
            self.store
                .schedule_rules(&RulesRun::daily(org, next, run_at))
                .await?;
        }
        let summary = run(&self.store, org, as_of, customer).await?;
        tracing::info!(
            organization = %org, as_of = %as_of, customer = ?payload.customer_id,
            summary = ?summary, "credit rules ran"
        );
        Ok(())
    }
}

impl<S: CreditRulesStore + CustomerStore + SettingsStore + 'static> JobHandler
    for CreditRulesHandler<S>
{
    fn kind(&self) -> &'static str {
        CREDIT_RULES_JOB
    }

    fn handle<'a>(&'a self, job: &'a ClaimedJob) -> HandlerFuture<'a> {
        Box::pin(async move {
            self.work(job).await.map_err(|e| match e {
                AppError::Validation(_) => JobFailure::permanent(e.to_string()),
                other => JobFailure::transient(other.to_string()),
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use medina_domain::finance::credit_control::{BouncedCheque, Facts, OpenInvoice};
    use medina_domain::finance::money::Money;
    use medina_domain::shared::amount::Decimal;
    use time::macros::{date, datetime};

    use super::*;

    fn customer(
        facts: &Facts,
        released_on: Option<Date>,
        hold_keys: &BTreeSet<String>,
    ) -> CustomerFacts {
        CustomerFacts {
            facts: facts.clone(),
            status: CustomerStatus::Active,
            source: StatusSource::Person,
            person_released_on: released_on,
            hold_keys: hold_keys.clone(),
            last_change: None,
        }
    }

    /// One run of the rules on `as_of`: the decision and the keys kept.
    fn step(c: &CustomerFacts, settings: &CreditControl, as_of: Date) -> (bool, BTreeSet<String>) {
        let grace = c
            .person_released_on
            .map(|on| Grace::new(on, settings.release_grace_days, c.hold_keys.clone()))
            .filter(|g| as_of <= g.until);
        let evaluation = credit_control::evaluate(&c.facts, settings, as_of, grace.as_ref());
        let decision = credit_control::decide(c.status, c.source, &evaluation, settings);
        let holds = matches!(decision, Decision::Hold { .. });
        let status = if holds {
            CustomerStatus::OnHold
        } else {
            c.status
        };
        (
            holds,
            hold_keys_after(c, &decision, status, &evaluation, grace.as_ref()),
        )
    }

    #[test]
    fn a_second_release_keeps_the_grace_over_the_first_holds_facts() {
        let settings =
            CreditControl::parse("", &CreditControl::sample()).expect("the sample is valid");
        let money = |s: &str| Money::parse("m", s).expect("money");
        let day1 = date!(2026 - 12 - 10);
        let mut facts = Facts {
            customer: CustomerId::from_uuid(Uuid::from_u128(1)),
            open_invoices: vec![OpenInvoice {
                id: Uuid::from_u128(10),
                document: "INV-2026-00010".into(),
                due_date: day1 - Duration::days(70),
                balance_due: money("50000"),
            }],
            credit_limit: None,
            credit_used: Decimal::ZERO,
            bounced_cheques: vec![],
            broken_promises: vec![],
        };
        // Day 1: INV-A overdue holds.
        let (held, keys) = step(&customer(&facts, None, &BTreeSet::new()), &settings, day1);
        assert!(held);
        // Day 2 a person releases; day 3 a cheque bounces and holds again, INV-A waived.
        facts.bounced_cheques.push(BouncedCheque {
            id: Uuid::from_u128(20),
            document: "RCP-2026-00020".into(),
            bounced_on: day1 + Duration::days(2),
            amount: money("10000"),
        });
        let day2 = day1 + Duration::days(1);
        let day3 = day1 + Duration::days(2);
        let (held, keys) = step(&customer(&facts, Some(day2), &keys), &settings, day3);
        assert!(held);
        assert_eq!(
            keys,
            BTreeSet::from([
                "bounced:".to_owned() + &Uuid::from_u128(20).to_string(),
                "overdue:".to_owned() + &Uuid::from_u128(10).to_string()
            ])
        );
        // Day 3 afternoon the person releases again; day 4 neither fact holds.
        let day4 = day1 + Duration::days(3);
        let (held, _) = step(&customer(&facts, Some(day3), &keys), &settings, day4);
        assert!(
            !held,
            "inside the grace neither the cheque nor INV-A holds again"
        );
    }

    #[test]
    fn the_daily_run_is_at_six_in_nairobi_once_per_day() {
        let org = OrganizationId::from_uuid(Uuid::from_u128(5));
        let run = RulesRun::daily(org, date!(2026 - 12 - 10), (6, 0));
        assert_eq!(run.run_after, Some(datetime!(2026-12-10 03:00 UTC)));
        assert_eq!(
            run.dedupe_key,
            format!("credit_rules:{}:2026-12-10", Uuid::from_u128(5))
        );
        assert_eq!(
            run.payload(),
            json!({"organization_id": Uuid::from_u128(5), "as_of": "2026-12-10"})
        );
    }
}
