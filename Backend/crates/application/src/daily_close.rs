//! Daily closing and reconciliation (plan `finance-revision` section 7, F5; ADR 0023).
//!
//! - The branch counts its cash without being shown what Medina expects (`finance.counter` or
//!   `finance.till.close` at the branch). Only then is it compared. Every count is kept; a
//!   second one needs a reason.
//! - A difference needs a reason and is approved by closing: the head of branch
//!   (`finance.till.close`), or the director (`finance.approve`), and never whoever counted.
//!   It is posted to Cash differences.
//! - The till is compared with its imported statement or, before that is in, with the total
//!   the till's own phone shows; a difference, or nothing to compare with, needs an
//!   explanation. Gulf is compared once its statement is in: until then finance's morning page
//!   carries it.
//! - Days close in order. A closed day takes no cash entry (database rule, any route) until it
//!   is reopened with a reason; only the latest closed day reopens.
//! - Finance's morning page (`finance.read`) shows every branch, and what needs a person.
//!   Finance (`finance.manage`) explains an item once, with a reason; money in with no
//!   customer is matched or set aside instead.

use medina_domain::finance::daily_close::{AccountState, CashDay, overdue_since};
use medina_domain::finance::money::Money;
use medina_domain::identity::{BranchScope, Permission};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, FinanceJournalId, UserId};
use time::{Date, Duration};
use uuid::Uuid;

use crate::context::IdempotencyKey;
use crate::credit::parse_date;
use crate::credit_rules::today_in_nairobi;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::month_end::month_of;
use crate::ports::daily_close::{
    BranchDay, BranchReconciliation, DailyCloseStore, DayFacts, DayNotes, OpenItem, Overdue,
    StatementBalance,
};
use crate::supplier_bills::require_reader;

/// The kinds finance may explain; `no_customer` is matched or set aside.
pub const EXPLAINED_KINDS: [&str; 8] = [
    "amount_differs",
    "not_on_statement",
    "code_used_twice",
    "transfer_late",
    "refund_late",
    "released_unpaid",
    "not_invoiced",
    "cash_with_driver",
];

fn precondition(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::Precondition {
        code,
        message: message.into(),
    }
}

pub(crate) fn reason_text(raw: Option<&str>, missing: &str) -> AppResult<String> {
    optional_text("reason", raw)?.ok_or_else(|| AppError::field("reason", missing))
}

pub(crate) fn optional_text(field: &'static str, raw: Option<&str>) -> AppResult<Option<String>> {
    match raw.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) if t.chars().count() > 500 => {
            Err(AppError::field(field, "is at most 500 characters"))
        }
        t => Ok(t.map(str::to_owned)),
    }
}

/// A day given by the caller, never in the future.
pub(crate) fn day_of(field: &'static str, raw: Option<&str>, default: Date) -> AppResult<Date> {
    let day = match raw.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => {
            parse_date(t).ok_or_else(|| AppError::field(field, "must be a date (YYYY-MM-DD)"))?
        }
        None => default,
    };
    if day > today_in_nairobi() {
        return Err(AppError::field(field, "is in the future"));
    }
    Ok(day)
}

fn may_count(principal: &Principal, branch: BranchId) -> AppResult<()> {
    principal
        .require_at(Permission::FinanceCounter, branch)
        .or_else(|_| principal.require_at(Permission::FinanceTillClose, branch))
}

fn may_close(principal: &Principal, branch: BranchId) -> AppResult<()> {
    principal
        .require_at(Permission::FinanceTillClose, branch)
        .or_else(|_| principal.require(Permission::FinanceApprove))
}

fn may_see(principal: &Principal, branch: BranchId) -> AppResult<()> {
    may_count(principal, branch).or_else(|_| require_reader(principal))
}

/// The branches whose money the user sees: `None` is every branch (finance).
pub(crate) fn branches_seen(principal: &Principal) -> AppResult<Option<Vec<BranchId>>> {
    if require_reader(principal).is_ok() {
        return Ok(None);
    }
    principal
        .require_somewhere(Permission::FinanceCounter)
        .or_else(|_| principal.require_somewhere(Permission::FinanceTillClose))?;
    Ok(match principal.access.branch_scope() {
        BranchScope::All => None,
        BranchScope::Only(set) => Some(
            set.iter()
                .copied()
                .filter(|b| may_count(principal, *b).is_ok())
                .collect(),
        ),
    })
}

/// One thing standing between a counted day and closing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocker {
    pub code: &'static str,
    pub message: String,
}

/// Why the day can't close yet, in the order to deal with them. Empty: it can.
/// `closer`: who would close it, to refuse the counter approving their own difference.
pub fn closing_blockers(f: &DayFacts, closer: Option<UserId>) -> Vec<Blocker> {
    let mut out = Vec::new();
    let mut add = |code, message: String| out.push(Blocker { code, message });
    if let Some(d) = f.earlier_open {
        add("EARLIER_DAY_OPEN", format!("{d} is not closed yet"));
    }
    let Some(r) = f.record.as_ref().filter(|r| r.status != "reopened") else {
        add("NOT_COUNTED", "count the cash first".into());
        return out;
    };
    if f.cash.expected() != r.cash.expected() {
        add(
            "CASH_MOVED",
            "cash was taken or banked after the count: count again".into(),
        );
    }
    let difference = r.cash.difference(r.counted);
    if !difference.is_zero() {
        if r.difference_reason.is_none() {
            add(
                "DIFFERENCE_REASON",
                format!(
                    "the cash is KES {:.2} {}: say why",
                    difference.abs(),
                    if difference < Decimal::ZERO {
                        "short"
                    } else {
                        "over"
                    }
                ),
            );
        }
        if closer == Some(r.counted_by) {
            add(
                "SAME_PERSON",
                "whoever counted the cash can't approve its difference".into(),
            );
        }
    }
    if r.till_explanation.is_none() {
        match f.till.state(r.till_stated) {
            AccountState::Agrees => {}
            AccountState::Differs => add(
                "TILL_DIFFERS",
                "M-Pesa recorded today is not what the till shows: explain it".into(),
            ),
            AccountState::NoStatement => add(
                "TILL_NOT_COMPARED",
                "enter what the till's phone shows for the day, or explain why you can't".into(),
            ),
        }
    }
    if r.gulf_explanation.is_none() && f.gulf.state(None) == AccountState::Differs {
        add(
            "GULF_DIFFERS",
            "Gulf payments recorded today are not what the statement shows: explain it".into(),
        );
    }
    out
}

/// A branch's day as the person at the branch sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayView {
    pub facts: DayFacts,
    /// `None` until the cash is counted: the count is blind.
    pub cash: Option<CashDay>,
    pub blockers: Vec<Blocker>,
    pub can_count: bool,
    pub can_close: bool,
}

/// Requires `finance.counter` or `finance.till.close` at the branch, or `finance.read`.
pub async fn view_day<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    branch: BranchId,
    day: Option<&str>,
) -> AppResult<DayView> {
    may_see(principal, branch)?;
    let day = day_of("day", day, today_in_nairobi())?;
    let facts = store
        .day_facts(principal.organization_id(), branch, day)
        .await?
        .ok_or(AppError::NotFound("branch"))?;
    let record = facts.record.as_ref();
    let closed = record.is_some_and(|r| r.status == "closed");
    let counted = record.filter(|r| r.status != "reopened");
    Ok(DayView {
        cash: counted.map(|r| r.cash),
        blockers: if closed {
            Vec::new()
        } else {
            closing_blockers(&facts, Some(principal.user_id))
        },
        can_count: !closed && may_count(principal, branch).is_ok(),
        can_close: may_close(principal, branch).is_ok(),
        facts,
    })
}

/// The branches' counted and closed days, newest first.
pub async fn recent_days<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<Vec<BranchDay>> {
    let branches = match branch {
        Some(b) => {
            may_see(principal, b)?;
            Some(vec![b])
        }
        None => branches_seen(principal)?,
    };
    store
        .recent_days(principal.organization_id(), branches, 60)
        .await
}

/// Keeps what was counted, then compares it. A second count of the day needs a reason.
#[allow(clippy::too_many_arguments)]
pub async fn count_cash<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    branch: BranchId,
    day: Option<&str>,
    counted: &str,
    reason: Option<&str>,
) -> AppResult<BranchDay> {
    may_count(principal, branch)?;
    let day = day_of("day", day, today_in_nairobi())?;
    let counted =
        Money::parse("counted", counted).map_err(|e| AppError::field("counted", e.to_string()))?;
    let reason = optional_text("reason", reason)?;
    store
        .count_cash(
            &principal.command(request_id, Some(key)),
            branch,
            day,
            counted,
            reason.as_deref(),
        )
        .await
}

/// What the branch wrote about its day.
#[derive(Debug, Clone, Default)]
pub struct NotesInput {
    pub difference_reason: Option<String>,
    pub till_stated: Option<String>,
    pub till_explanation: Option<String>,
    pub gulf_explanation: Option<String>,
}

async fn load<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    id: Uuid,
) -> AppResult<BranchDay> {
    let day = store
        .branch_day(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("branch day"))?;
    // Another branch's day is not shown to exist.
    may_see(principal, day.branch_id).map_err(|_| AppError::NotFound("branch day"))?;
    Ok(day)
}

/// Gives the reason for a difference, the till's own total, and explanations.
pub async fn note_day<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    input: &NotesInput,
) -> AppResult<BranchDay> {
    let day = load(store, principal, id).await?;
    may_count(principal, day.branch_id).or_else(|_| may_close(principal, day.branch_id))?;
    let till_stated = match input
        .till_stated
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        Some(t) => Some(
            Money::parse("till_stated", t)
                .map_err(|e| AppError::field("till_stated", e.to_string()))?
                .as_decimal(),
        ),
        None => None,
    };
    let notes = DayNotes {
        difference_reason: optional_text("difference_reason", input.difference_reason.as_deref())?,
        till_stated,
        till_explanation: optional_text("till_explanation", input.till_explanation.as_deref())?,
        gulf_explanation: optional_text("gulf_explanation", input.gulf_explanation.as_deref())?,
    };
    if notes == DayNotes::default() {
        return Err(AppError::field("difference_reason", "nothing to save"));
    }
    store
        .note_day(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &notes,
        )
        .await
}

/// Closes the day, approving its cash difference.
pub async fn close_day<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
) -> AppResult<BranchDay> {
    let day = load(store, principal, id).await?;
    may_close(principal, day.branch_id)?;
    store
        .close_day(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
        )
        .await
}

pub async fn reopen_day<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<BranchDay> {
    let day = load(store, principal, id).await?;
    may_close(principal, day.branch_id)?;
    let reason = reason_text(reason, "say why the day is reopened")?;
    store
        .reopen_day(
            &principal.command(request_id, Some(key)),
            id,
            expected_version,
            &reason,
        )
        .await
}

/// Finance's morning page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciliation {
    pub day: Date,
    pub branches: Vec<BranchReconciliation>,
    pub items: Vec<OpenItem>,
}

/// What counts as overdue now: a payment missing from the statement after one working day,
/// money in transit after two.
pub fn overdue_now() -> Overdue {
    let today = today_in_nairobi();
    Overdue {
        payments: overdue_since(today, 1),
        transfers: overdue_since(today, 2),
    }
}

/// Every branch on one page, for `day` (yesterday when not given), with what is still open up
/// to it. Requires `finance.read`, `.manage` or `.approve`.
pub async fn reconciliation<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    day: Option<&str>,
) -> AppResult<Reconciliation> {
    require_reader(principal)?;
    let day = day_of("day", day, today_in_nairobi() - Duration::days(1))?;
    let (branches, items) = store
        .reconciliation(principal.organization_id(), day, overdue_now())
        .await?;
    Ok(Reconciliation {
        day,
        branches,
        items,
    })
}

/// Explains an open item, once. Requires `finance.manage`.
pub async fn explain<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    kind: &str,
    object: Uuid,
    reason: Option<&str>,
) -> AppResult<()> {
    principal.require(Permission::FinanceManage)?;
    if kind == "no_customer" {
        return Err(precondition(
            "MATCH_INSTEAD",
            "match the line to its customer, or set it aside with a reason",
        ));
    }
    if !EXPLAINED_KINDS.contains(&kind) {
        return Err(AppError::field("kind", "is not a kind of open item"));
    }
    let reason = reason_text(reason, "say what happened")?;
    store
        .explain(
            &principal.command(request_id, Some(key)),
            kind,
            object,
            &reason,
            today_in_nairobi(),
            overdue_now(),
        )
        .await
}

/// Each branch account's balance at the end of a month, by the ledger and its statement.
pub async fn statement_balances<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    month: &str,
) -> AppResult<Vec<StatementBalance>> {
    require_reader(principal)?;
    store
        .statement_balances(principal.organization_id(), month_of(month)?)
        .await
}

/// Records what a statement says the account held at the month's end. A difference from the
/// ledger needs an explanation. Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn record_statement_balance<S: DailyCloseStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    key: IdempotencyKey,
    journal: FinanceJournalId,
    month: &str,
    closing: &str,
    explanation: Option<&str>,
) -> AppResult<StatementBalance> {
    principal.require(Permission::FinanceManage)?;
    let month = month_of(month)?;
    let closing = closing
        .trim()
        .parse::<Decimal>()
        .ok()
        .filter(|d| d.normalize().scale() <= 2 && d.abs() < Decimal::from(1_000_000_000_000_i64))
        .ok_or_else(|| {
            AppError::field(
                "closing_balance",
                "must be an amount with at most 2 decimals",
            )
        })?
        .normalize();
    let explanation = optional_text("explanation", explanation)?;
    store
        .record_statement_balance(
            &principal.command(request_id, Some(key)),
            journal,
            month,
            closing,
            explanation.as_deref(),
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::daily_close::AccountDay;
    use time::OffsetDateTime;
    use time::macros::date;

    fn quiet() -> AccountDay {
        AccountDay {
            recorded: Decimal::ZERO,
            statement: None,
        }
    }

    /// 1,000 expected, 500 counted, by `counter`.
    fn short_day(counter: UserId) -> DayFacts {
        let cash = CashDay {
            received: Decimal::from(1_000),
            ..CashDay::default()
        };
        let branch = BranchId::new();
        DayFacts {
            branch_id: branch,
            branch_name: "Nakuru".into(),
            day: date!(2026 - 12 - 14),
            record: Some(BranchDay {
                id: Uuid::nil(),
                branch_id: branch,
                branch_name: "Nakuru".into(),
                day: date!(2026 - 12 - 14),
                status: "counted".into(),
                cash,
                counted: Decimal::from(500),
                difference_reason: None,
                till_stated: None,
                till_explanation: None,
                gulf_explanation: None,
                counted_by: counter,
                counted_by_name: "Counter".into(),
                counted_at: OffsetDateTime::UNIX_EPOCH,
                closed_by_name: None,
                closed_at: None,
                reopened_by_name: None,
                reopened_at: None,
                reopen_reason: None,
                difference_entry_id: None,
                version: 1,
                counts: Vec::new(),
            }),
            cash,
            till: quiet(),
            gulf: quiet(),
            earlier_open: None,
            last_closed: None,
        }
    }

    fn codes(f: &DayFacts, closer: UserId) -> Vec<&'static str> {
        closing_blockers(f, Some(closer))
            .into_iter()
            .map(|b| b.code)
            .collect()
    }

    #[test]
    fn a_difference_needs_a_reason_and_a_second_person() {
        let (counter, head) = (UserId::new(), UserId::new());
        let mut f = short_day(counter);
        assert_eq!(codes(&f, head), ["DIFFERENCE_REASON"]);
        assert_eq!(codes(&f, counter), ["DIFFERENCE_REASON", "SAME_PERSON"]);
        f.record.as_mut().expect("record").difference_reason = Some("Wrong change".into());
        assert!(codes(&f, head).is_empty());
        f.cash.received += Decimal::ONE;
        assert_eq!(codes(&f, head), ["CASH_MOVED"]);
    }

    #[test]
    fn the_till_is_compared_or_explained_and_gulf_waits_for_its_statement() {
        let (counter, head) = (UserId::new(), UserId::new());
        let mut f = short_day(counter);
        let r = f.record.as_mut().expect("record");
        r.counted = Decimal::from(1_000);
        f.till.recorded = Decimal::from(300);
        f.gulf.recorded = Decimal::from(700);
        assert_eq!(codes(&f, counter), ["TILL_NOT_COMPARED"]);
        f.record.as_mut().expect("record").till_stated = Some(Decimal::from(250));
        assert_eq!(codes(&f, head), ["TILL_DIFFERS"]);
        // The imported statement is trusted over what was typed.
        f.till.statement = Some(Decimal::from(300));
        assert!(codes(&f, head).is_empty());
        f.gulf.statement = Some(Decimal::from(600));
        assert_eq!(codes(&f, head), ["GULF_DIFFERS"]);
        f.record.as_mut().expect("record").status = "reopened".into();
        assert_eq!(codes(&f, head), ["NOT_COUNTED"]);
    }
}
