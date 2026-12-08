//! Supplier payment runs (plan `finance` phase 4.3; designs P3, P3p; ADR 0015).
//!
//! - Finance (`finance.manage`) proposes a run: posted bills still owed, due by a date (all of
//!   them, or the ones picked), each for its whole balance due, paid from one bank or M-Pesa
//!   journal on a pay date. The run is numbered PR-<year>-<number>.
//! - The director (`finance.approve`) approves it or sends it back with a reason; never the
//!   proposer. Finance can cancel a run until it is paid; its bills are free again.
//! - Marking it paid (`finance.manage`, never the approver) posts one payment entry per
//!   supplier on the pay date: Payables debited for the supplier, the journal's money account
//!   credited. Each bill is matched to the payment for what the run pays. A bill that no
//!   longer owes that amount stops the run (`RUN_BALANCE_CHANGED`): send it back and propose
//!   again.
//! - Once paid, each supplier's remittance advice can be printed or downloaded as a PDF.
//! - Finance, the director and the auditor read runs.

use medina_domain::finance::entry::{EntryDraft, Source};
use medina_domain::finance::payment_run::{self, RunError, RunStatus};
use medina_domain::identity::Permission;
use medina_domain::shared::ids::{FinanceJournalId, PaymentRunId, SupplierBillId, SupplierId};
use time::Date;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::finance::FinanceStore;
use crate::ports::payment_runs::{
    NewRun, PayableBill, PaymentRun, PaymentRunStore, RunStep, RunSummary, RunSupplier,
    SupplierPayment,
};
use crate::supplier_bills::{PAYABLES_ACCOUNT, fe, require_reader, text};

const MAX_BILLS: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRunInput {
    pub journal: FinanceJournalId,
    pub pay_date: Date,
    pub due_by: Date,
    /// The bills to pay; every bill due by `due_by` when `None`.
    pub bills: Option<Vec<SupplierBillId>>,
    pub note: Option<String>,
}

/// Bills a run could pay now, oldest due first. Requires `finance.manage`.
pub async fn payable_bills<S: PaymentRunStore>(
    store: &S,
    principal: &Principal,
    due_by: Option<Date>,
) -> AppResult<Vec<PayableBill>> {
    principal.require(Permission::FinanceManage)?;
    store
        .payable_bills(principal.organization_id(), due_by, None)
        .await
}

/// Proposes a run. Requires `finance.manage`.
pub async fn propose_run<S: PaymentRunStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &NewRunInput,
) -> AppResult<PaymentRun> {
    principal.require(Permission::FinanceManage)?;
    let org = principal.organization_id();
    let mut errors = Vec::new();
    let note = text(&mut errors, "note", input.note.as_deref(), 1000, false);
    match store.payment_journal(org, input.journal).await? {
        Some(j) if j.active && matches!(j.kind.as_str(), "bank" | "mpesa") => {
            if j.account_id.is_none() {
                errors.push(fe("journal_id", "has no money account to pay from"));
            }
        }
        _ => errors.push(fe("journal_id", "must be an active bank or M-Pesa journal")),
    }
    let picked = input.bills.as_deref();
    if picked.is_some_and(|b| b.is_empty() || b.len() > MAX_BILLS) {
        errors.push(fe("bill_ids", format!("name 1 to {MAX_BILLS} bills")));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let bills = store.payable_bills(org, Some(input.due_by), picked).await?;
    if let Some(ids) = picked {
        let mut unique = ids.to_vec();
        unique.sort();
        unique.dedup();
        if bills.len() != unique.len() {
            return Err(AppError::field(
                "bill_ids",
                "a bill is not posted, owes nothing, is due later or is on another run",
            ));
        }
    }
    if bills.is_empty() {
        return Err(AppError::Precondition {
            code: "NOTHING_DUE",
            message: "no posted bill is owed and due by then".into(),
        });
    }
    if bills.len() > MAX_BILLS {
        return Err(AppError::field(
            "bill_ids",
            format!("a run pays at most {MAX_BILLS} bills: pick some"),
        ));
    }
    let totals = payment_run::supplier_totals(bills.iter().map(|b| (b.supplier_id, b.balance_due)))
        .map_err(run_problem)?;
    let total = totals
        .values()
        .try_fold(medina_domain::finance::money::Money::ZERO, |t, m| {
            t.checked_add(*m)
        })
        .ok_or_else(|| run_problem(RunError::TooLarge))?;
    store
        .create_run(
            &principal.command(request_id, Some(idempotency)),
            &NewRun {
                journal: input.journal,
                pay_date: input.pay_date,
                due_by: input.due_by,
                note,
                total,
                bills,
            },
        )
        .await
}

fn run_problem(e: RunError) -> AppError {
    AppError::Precondition {
        code: "RUN_TOO_LARGE",
        message: e.to_string(),
    }
}

async fn load<S: PaymentRunStore>(
    store: &S,
    principal: &Principal,
    id: PaymentRunId,
) -> AppResult<PaymentRun> {
    store
        .get_run(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("payment run"))
}

/// Approves a run or sends it back (with a reason). Requires `finance.approve`; never the
/// proposer.
#[allow(clippy::too_many_arguments)]
pub async fn decide_run<S: PaymentRunStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: PaymentRunId,
    expected_version: i32,
    approve: bool,
    comment: Option<&str>,
) -> AppResult<PaymentRun> {
    principal.require(Permission::FinanceApprove)?;
    let mut errors = Vec::new();
    let comment = text(&mut errors, "comment", comment, 1000, !approve);
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let run = load(store, principal, id).await?;
    if run.proposed_by == principal.user_id {
        return Err(AppError::SelfApproval);
    }
    let step = if approve {
        RunStep::Approve {
            comment: comment.as_deref(),
        }
    } else {
        RunStep::Reject {
            comment: comment.as_deref().unwrap_or_default(),
        }
    };
    store
        .step_run(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            step,
        )
        .await
}

/// Cancels a run that is not paid, with a reason. Requires `finance.manage`.
pub async fn cancel_run<S: PaymentRunStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: PaymentRunId,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<PaymentRun> {
    principal.require(Permission::FinanceManage)?;
    let mut errors = Vec::new();
    let reason = text(&mut errors, "reason", reason, 500, true);
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    store
        .step_run(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            RunStep::Cancel {
                reason: reason.as_deref().unwrap_or_default(),
            },
        )
        .await
}

/// Marks an approved run paid: one payment entry per supplier, matched to its bills, with
/// the transfer's reference where finance typed one (`references`: supplier and text, 1-100).
/// Requires `finance.manage`; the approver cannot also pay it.
#[allow(clippy::too_many_arguments)]
pub async fn pay_run<S: PaymentRunStore + FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: PaymentRunId,
    expected_version: i32,
    references: &[(SupplierId, String)],
) -> AppResult<PaymentRun> {
    principal.require(Permission::FinanceManage)?;
    let org = principal.organization_id();
    let run = load(store, principal, id).await?;
    let mut errors = Vec::new();
    let mut typed = std::collections::BTreeMap::new();
    for (i, (supplier, raw)) in references.iter().enumerate() {
        let field = format!("references[{i}].reference");
        if !run.suppliers.iter().any(|s| s.supplier_id == *supplier) {
            errors.push(fe(
                format!("references[{i}].supplier_id"),
                "is not paid by this run",
            ));
        } else if typed.contains_key(supplier) {
            errors.push(fe(
                format!("references[{i}].supplier_id"),
                "has a reference already",
            ));
        }
        if let Some(r) = text(&mut errors, &field, Some(raw), 100, false) {
            typed.insert(*supplier, r);
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let meta = principal.command(request_id, Some(idempotency));
    match run.status {
        // A replay of this request returns the paid run; any other is refused there.
        RunStatus::Paid => return store.pay_run(&meta, id, expected_version, None).await,
        RunStatus::Approved => {}
        RunStatus::AwaitingApproval => {
            return Err(AppError::Precondition {
                code: "RUN_NEEDS_APPROVAL",
                message: "the director approves the run before it is paid".into(),
            });
        }
        s => {
            return Err(AppError::InvalidState(format!(
                "a {} run can't be paid",
                s.as_str().replace('_', " ")
            )));
        }
    }
    if run.approved_by == Some(principal.user_id) {
        return Err(AppError::SelfApproval);
    }
    if run
        .suppliers
        .iter()
        .flat_map(|s| &s.bills)
        .any(|b| b.balance_due != b.amount)
    {
        return Err(balance_changed());
    }
    let payments = payments(store, org, &run, &typed).await?;
    store
        .pay_run(&meta, id, expected_version, Some(&payments))
        .await
}

pub(crate) fn balance_changed() -> AppError {
    AppError::Precondition {
        code: "RUN_BALANCE_CHANGED",
        message: "a bill on the run no longer owes what the run pays: send the run back and \
                  propose it again"
            .into(),
    }
}

async fn payments<S: FinanceStore>(
    store: &S,
    org: medina_domain::shared::ids::OrganizationId,
    run: &PaymentRun,
    references: &std::collections::BTreeMap<SupplierId, String>,
) -> AppResult<Vec<SupplierPayment>> {
    let missing = |what: &str| AppError::Precondition {
        code: "RUN_ACCOUNTS",
        message: format!("{what} is missing from the chart"),
    };
    let payables = store
        .list_accounts(org)
        .await?
        .into_iter()
        .find(|a| a.code == PAYABLES_ACCOUNT && a.active)
        .map(|a| a.id)
        .ok_or_else(|| missing("the payables account"))?;
    let money = run
        .journal
        .account_id
        .ok_or_else(|| missing("the journal's money account"))?;
    run.suppliers
        .iter()
        .map(|s| {
            let branch = run
                .journal
                .branch_id
                .or_else(|| s.bills.first().map(|b| b.branch_id))
                .ok_or_else(|| AppError::internal("a run supplier without bills"))?;
            let reference = references.get(&s.supplier_id).cloned();
            let description = match &reference {
                Some(r) => format!("{} {}, ref {r}", run.code, s.supplier_name),
                None => format!("{} {}", run.code, s.supplier_name),
            };
            let entry = EntryDraft {
                branch,
                journal: run.journal.id,
                date: run.pay_date,
                source: Source {
                    kind: "supplier_payment".into(),
                    id: s.id,
                },
                description: Some(format!("Payment run {}: {}", run.code, s.supplier_name)),
                approved_by: run.approved_by,
                lines: payment_run::payment_lines(
                    s.supplier_id,
                    s.amount,
                    payables,
                    money,
                    &description,
                ),
            };
            entry.validate().map_err(|e| AppError::Precondition {
                code: "ENTRY_RULES",
                message: e.to_string(),
            })?;
            Ok(SupplierPayment {
                supplier_row: s.id,
                reference,
                entry,
            })
        })
        .collect()
}

pub async fn get_run<S: PaymentRunStore>(
    store: &S,
    principal: &Principal,
    id: PaymentRunId,
) -> AppResult<PaymentRun> {
    require_reader(principal)?;
    load(store, principal, id).await
}

/// Runs newest first. Requires `finance.read`.
pub async fn list_runs<S: PaymentRunStore>(
    store: &S,
    principal: &Principal,
    status: Option<RunStatus>,
    page: Page,
) -> AppResult<Paged<RunSummary>> {
    require_reader(principal)?;
    store
        .list_runs(principal.organization_id(), status, page)
        .await
}

/// A paid run and one of its suppliers, for that supplier's remittance advice. Requires
/// `finance.read`.
pub async fn remittance<S: PaymentRunStore>(
    store: &S,
    principal: &Principal,
    id: PaymentRunId,
    supplier: SupplierId,
) -> AppResult<(PaymentRun, RunSupplier)> {
    require_reader(principal)?;
    let run = load(store, principal, id).await?;
    if run.status != RunStatus::Paid {
        return Err(AppError::Precondition {
            code: "RUN_NOT_PAID",
            message: "a remittance advice is ready once the run is paid".into(),
        });
    }
    let s = run
        .suppliers
        .iter()
        .find(|s| s.supplier_id == supplier)
        .cloned()
        .ok_or(AppError::NotFound("supplier on this run"))?;
    Ok((run, s))
}
