//! Statement runs (finance gaps G2; design F9r).
//!
//! - Finance (`finance.manage`) picks customers: every customer with a balance on Receivables
//!   on the as-of date, only those with something past due when asked, only one home branch
//!   when given. The run keeps each with what they owed then, by name.
//! - Each statement covers the period's start to the as-of date (at most a year): opened,
//!   printed (one A4 page per customer for the pack), or sent by the email or WhatsApp links to
//!   the accounts contact; finance marks each sent (audited). No email service exists: real
//!   sending waits for a provider.
//! - Finance readers read runs.

use medina_domain::identity::Permission;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, CustomerId, StatementRunId};
use time::Date;

use crate::context::IdempotencyKey;
use crate::credit_rules::today_in_nairobi;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::receivables::ReceivablesStore;
use crate::ports::statement_runs::{
    NewRunCustomer, NewStatementRun, SentVia, StatementRun, StatementRunStore,
};
use crate::receivables::MAX_PERIOD_DAYS;
use crate::supplier_bills::require_reader;

/// The most customers in one run.
pub const MAX_RUN_CUSTOMERS: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunInput {
    pub branch: Option<BranchId>,
    pub overdue_only: bool,
    /// Blank: the first day of the as-of month.
    pub period_from: Option<Date>,
    /// Blank: today (Nairobi).
    pub as_of: Option<Date>,
}

/// Picks the customers and saves the run. Requires `finance.manage`.
pub async fn create_run<S: StatementRunStore + ReceivablesStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: RunInput,
) -> AppResult<StatementRun> {
    principal.require(Permission::FinanceManage)?;
    // A retry replays the run first saved, before the customers are picked again (balances
    // may have moved since).
    let meta = principal.command(request_id, Some(idempotency));
    if let Some(run) = store.replayed_run(&meta).await? {
        return Ok(run);
    }
    let today = today_in_nairobi();
    let as_of = input.as_of.unwrap_or(today);
    if as_of > today {
        return Err(AppError::field("as_of", "can't be after today"));
    }
    let from = input
        .period_from
        .unwrap_or_else(|| as_of.replace_day(1).unwrap_or(as_of));
    if from > as_of {
        return Err(AppError::field("period_from", "must be on or before as_of"));
    }
    if (as_of - from).whole_days() > MAX_PERIOD_DAYS {
        return Err(AppError::field(
            "period_from",
            "a statement covers at most a year",
        ));
    }
    let rows = store
        .receivables_ageing(principal.organization_id(), as_of, input.branch)
        .await?;
    let customers: Vec<NewRunCustomer> = rows
        .into_iter()
        .filter_map(|r| {
            let overdue = r.days_1_30.as_decimal()
                + r.days_31_60.as_decimal()
                + r.days_61_90.as_decimal()
                + r.over_90.as_decimal();
            let picked =
                r.balance > Decimal::ZERO && (!input.overdue_only || overdue > Decimal::ZERO);
            picked.then_some(NewRunCustomer {
                customer: r.customer_id,
                balance: r.balance,
                overdue,
            })
        })
        .collect();
    if customers.is_empty() {
        return Err(AppError::Precondition {
            code: "NO_STATEMENTS_DUE",
            message: "no customer matches: nobody owes anything on that date".into(),
        });
    }
    if customers.len() > MAX_RUN_CUSTOMERS {
        return Err(AppError::Precondition {
            code: "RUN_TOO_LARGE",
            message: format!(
                "{} customers match; narrow it to a branch or overdue only (at most {MAX_RUN_CUSTOMERS})",
                customers.len()
            ),
        });
    }
    store
        .create_run(
            &meta,
            &NewStatementRun {
                id: StatementRunId::new(),
                branch: input.branch,
                overdue_only: input.overdue_only,
                period_from: from,
                as_of,
                customers,
            },
        )
        .await
}

pub async fn get_run<S: StatementRunStore>(
    store: &S,
    principal: &Principal,
    id: StatementRunId,
) -> AppResult<StatementRun> {
    require_reader(principal)?;
    store
        .get_run(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("statement run"))
}

/// Customers per page of a run's statements.
pub const STATEMENTS_PAGE: usize = 50;

/// One page of a run's statements (`STATEMENTS_PAGE` customers, in the run's order), each
/// for the run's period, and how many customers the run has. Requires a finance reader.
pub async fn run_statements<S: StatementRunStore + ReceivablesStore>(
    store: &S,
    principal: &Principal,
    id: StatementRunId,
    page: usize,
) -> AppResult<(Vec<crate::receivables::Statement>, usize)> {
    let run = get_run(store, principal, id).await?;
    let total = run.customers.len();
    let mut out = Vec::new();
    for c in run
        .customers
        .iter()
        .skip(page.saturating_mul(STATEMENTS_PAGE))
        .take(STATEMENTS_PAGE)
    {
        out.push(
            crate::receivables::statement(
                store,
                principal,
                c.customer_id,
                run.period_from,
                run.as_of,
            )
            .await?,
        );
    }
    Ok((out, total))
}

pub async fn list_runs<S: StatementRunStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<StatementRun>> {
    require_reader(principal)?;
    store.list_runs(principal.organization_id(), 100).await
}

/// Marks a customer's statement in the run sent. Requires `finance.manage`; marking twice
/// changes nothing.
pub async fn mark_sent<S: StatementRunStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    run: StatementRunId,
    customer: CustomerId,
    via: Option<&str>,
) -> AppResult<StatementRun> {
    principal.require(Permission::FinanceManage)?;
    let via = via
        .map(str::trim)
        .and_then(SentVia::parse)
        .ok_or_else(|| AppError::field("via", "is email, whatsapp, print or other"))?;
    store
        .mark_sent(&principal.command(request_id, None), run, customer, via)
        .await?;
    get_run(store, principal, run).await
}
