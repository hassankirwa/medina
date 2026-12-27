//! Customer payments (plan `finance` phase 5.2; designs F5, F5s, F5c, F6; ADR 0017).
//!
//! - Finance records a payment (`finance.manage`): customer, method, amount, date, reference
//!   (M-Pesa code, bank reference or cheque number; cash has none), a withholding VAT
//!   certificate if one came with it, and the allocation: the invoices it settles, oldest first
//!   unless finance says otherwise. What is not allocated stays on account.
//! - Counter staff record one at their branch (`finance.counter`): today, no certificate,
//!   always oldest first.
//! - The same reference recorded before is refused (`DUPLICATE_REFERENCE`) unless the caller
//!   confirms it is a different payment.
//! - One entry per payment: the journal's money account debited, VAT withheld (1150) debited
//!   for the certificate, Receivables (1100) credited for the customer with both; the
//!   allocation is matches. Re-allocating undoes the matches and matches again; reversing undoes
//!   them and posts the mirror entry with a reason, which re-opens the invoices.

use std::collections::BTreeSet;

use medina_domain::finance::entry::{EntryDraft, LineDraft, Partner, Side, Source};
use medina_domain::finance::money::Money;
use medina_domain::identity::{BranchScope, Permission};
use medina_domain::shared::ids::{
    BranchId, CustomerId, CustomerPaymentId, FinanceJournalId, FinanceLineId,
};
use time::Date;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::credit::parse_date;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::opening_invoices::today;
use crate::payment_accounts;
use crate::ports::customer_payments::{
    Allocation, CustomerOpen, CustomerPayment, CustomerPaymentStore, NewPayment, OpenInvoice,
    PaymentFilter, PaymentMethod, PaymentStatus, ReversalKind, Withholding,
};
use crate::ports::finance::FinanceStore;
use crate::ports::payment_accounts::PaymentAccountStore;
use crate::ports::payment_runs::PaymentJournal;
use crate::ports::store::OrganizationStore;
use crate::supplier_bills::{fe, text};

pub const RECEIVABLES_ACCOUNT: &str = "1100";
pub const VAT_WITHHELD_ACCOUNT: &str = "1150";

/// A payment as typed.
#[derive(Debug, Clone, Default)]
pub struct PaymentInput {
    pub customer: Option<CustomerId>,
    /// Blank: the customer's home branch (finance); required at the counter.
    pub branch: Option<BranchId>,
    /// Blank: the branch's journal for the method (its cash till, M-Pesa till or Gulf
    /// account). A branch's journal makes the payment that branch's.
    pub journal: Option<FinanceJournalId>,
    pub method: Option<String>,
    /// Blank: today. Never at the counter.
    pub date: Option<String>,
    pub amount: Option<String>,
    pub reference: Option<String>,
    pub paid_by: Option<String>,
    pub cheque_bank: Option<String>,
    pub cheque_date: Option<String>,
    pub withholding_number: Option<String>,
    pub withholding_date: Option<String>,
    pub withholding_amount: Option<String>,
    pub note: Option<String>,
    /// Blank: oldest first. Never at the counter.
    pub allocations: Option<Vec<(FinanceLineId, String)>>,
    pub at_counter: bool,
    /// The caller has seen the earlier payment with this reference: it is a different one.
    pub confirm_duplicate: bool,
    /// Recorded from an imported statement line (phase 6).
    pub statement_line: Option<crate::ports::customer_payments::StatementLink>,
    /// Recorded from a payment receipt a seller matched to the customer's code (finance
    /// revision F2): checked against `customers.payment.confirm`, at the branch the money
    /// arrived at; oldest first, no certificate.
    pub by_code: bool,
    /// Taken for one order (Take payment, `finance-revision` F4): left unallocated so the
    /// order's balance holds set it aside for its invoice.
    pub for_order: bool,
}

/// Matches `total` to the invoices in order (oldest first), each up to its balance.
pub fn oldest_first(total: Money, invoices: &[OpenInvoice]) -> Vec<Allocation> {
    let mut left = total;
    let mut out = Vec::new();
    for i in invoices {
        if left.is_zero() {
            break;
        }
        let amount = if i.balance_due <= left {
            i.balance_due
        } else {
            left
        };
        if amount.is_zero() {
            continue;
        }
        left = left.checked_sub(amount).unwrap_or(Money::ZERO);
        out.push(Allocation {
            line: i.line_id,
            amount,
        });
    }
    out
}

fn money(errors: &mut Vec<FieldError>, field: &'static str, raw: Option<&str>) -> Option<Money> {
    match raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => {
            errors.push(fe(field, "is required"));
            None
        }
        Some(t) => match Money::parse(field, t) {
            Ok(m) if m.is_zero() => {
                errors.push(fe(field, "must be more than zero"));
                None
            }
            Ok(m) => Some(m),
            Err(e) => {
                errors.push(fe(field, e.to_string()));
                None
            }
        },
    }
}

fn past_date(
    errors: &mut Vec<FieldError>,
    field: &str,
    raw: Option<&str>,
    today: Date,
) -> Option<Date> {
    let raw = raw.map(str::trim).filter(|t| !t.is_empty())?;
    match parse_date(raw) {
        None => {
            errors.push(fe(field, "must be a date, YYYY-MM-DD"));
            None
        }
        Some(d) if d > today => {
            errors.push(fe(field, "is after today"));
            None
        }
        Some(d) => Some(d),
    }
}

/// Checks an allocation typed by finance against what each invoice still owes (`room`: the
/// balance due, plus what this payment matches there now when re-allocating).
fn checked_allocation(
    lines: &[(FinanceLineId, String)],
    room: impl Fn(FinanceLineId) -> Option<Money>,
    total: Money,
) -> AppResult<Vec<Allocation>> {
    let mut errors = Vec::new();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut sum = Money::ZERO;
    for (i, (line, raw)) in lines.iter().enumerate() {
        let field = format!("allocations[{i}].amount");
        let Some(open) = room(*line) else {
            errors.push(fe(
                format!("allocations[{i}].line_id"),
                "is not an open invoice of this customer",
            ));
            continue;
        };
        if !seen.insert(*line) {
            errors.push(fe(
                format!("allocations[{i}].line_id"),
                "is allocated twice",
            ));
            continue;
        }
        match Money::parse("amount", raw.trim()) {
            Ok(m) if m.is_zero() => {}
            Ok(m) if m > open => errors.push(fe(field, format!("is more than the {open} owed"))),
            Ok(m) => {
                sum = sum.checked_add(m).unwrap_or(sum);
                out.push(Allocation {
                    line: *line,
                    amount: m,
                });
            }
            Err(e) => errors.push(fe(field, e.to_string())),
        }
    }
    if errors.is_empty() && sum > total {
        errors.push(fe(
            "allocations",
            format!("add up to {sum}, more than the {total} paid"),
        ));
    }
    if errors.is_empty() {
        Ok(out)
    } else {
        Err(AppError::Validation(errors))
    }
}

fn require_manage(principal: &Principal) -> AppResult<()> {
    principal.require(Permission::FinanceManage)
}

/// Finance reads every payment; counter staff those of their branches (`None`: every branch).
fn reach(principal: &Principal) -> AppResult<Option<Vec<BranchId>>> {
    if principal
        .require(Permission::FinanceRead)
        .or_else(|_| principal.require(Permission::FinanceManage))
        .or_else(|_| principal.require(Permission::FinanceApprove))
        .is_ok()
    {
        return Ok(None);
    }
    principal.require_somewhere(Permission::FinanceCounter)?;
    Ok(match principal.access.branch_scope() {
        BranchScope::All => None,
        BranchScope::Only(branches) => Some(branches.iter().copied().collect()),
    })
}

fn pick_journal(
    journals: &[PaymentJournal],
    method: PaymentMethod,
    branch: BranchId,
    chosen: Option<FinanceJournalId>,
) -> AppResult<(
    FinanceJournalId,
    medina_domain::shared::ids::FinanceAccountId,
)> {
    let kind = method.journal_kind();
    // Every kind is the branch's own (plan `finance-revision` 5.4): the company-wide M-Pesa
    // and bank journals take no customer payments, and another branch's never does.
    let fits = |j: &&PaymentJournal| {
        j.active && j.kind == kind && j.account_id.is_some() && j.branch_id == Some(branch)
    };
    let journal = match chosen {
        Some(id) => journals
            .iter()
            .filter(fits)
            .find(|j| j.id == id)
            .ok_or_else(|| {
                AppError::field(
                    "journal_id",
                    match journals.iter().find(|j| j.id == id) {
                        Some(j) if j.branch_id.is_none() && j.kind == kind => format!(
                            "{} is the company-wide account, closed to customer payments: use \
                             the branch's own",
                            j.name
                        ),
                        _ => format!(
                            "is not an active {} journal of the branch",
                            kind.replace("mpesa", "M-Pesa")
                        ),
                    },
                )
            })?,
        None => journals
            .iter()
            .find(fits)
            .ok_or_else(|| AppError::Precondition {
                code: "PAYMENT_ACCOUNTS",
                message: format!(
                    "there is no active {} journal for this branch to receive the money",
                    kind.replace("mpesa", "M-Pesa"),
                ),
            })?,
    };
    let account = journal
        .account_id
        .ok_or_else(|| AppError::internal("journal without account"))?;
    Ok((journal.id, account))
}

/// Records a payment. Requires `finance.manage`, or at the counter `finance.counter` at the
/// branch.
pub async fn record_payment<
    S: CustomerPaymentStore + FinanceStore + PaymentAccountStore + OrganizationStore,
>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: PaymentInput,
) -> AppResult<CustomerPayment> {
    let payment = prepare_payment(store, principal, input).await?;
    let meta = principal.command(request_id, Some(idempotency));
    store.record_payment(&meta, &payment).await
}

/// Checks a payment and drafts its entry and allocations, recording nothing: the payment as
/// [`record_payment`] would record it. Statement splits record several at once (G3).
pub(crate) async fn prepare_payment<
    S: CustomerPaymentStore + FinanceStore + PaymentAccountStore + OrganizationStore,
>(
    store: &S,
    principal: &Principal,
    input: PaymentInput,
) -> AppResult<NewPayment> {
    let org = principal.organization_id();
    if input.by_code {
        principal.require_somewhere(Permission::CustomersPaymentConfirm)?;
    } else if input.at_counter {
        principal.require_somewhere(Permission::FinanceCounter)?;
    } else {
        require_manage(principal)?;
    }
    let today = today();
    let mut errors = Vec::new();
    let method = match input.method.as_deref().map(str::trim) {
        None | Some("") => {
            errors.push(fe("method", "is required"));
            None
        }
        Some(m) => {
            let parsed = PaymentMethod::parse(m);
            if parsed.is_none() {
                errors.push(fe("method", "is mpesa, bank_transfer, cash or cheque"));
            }
            parsed
        }
    };
    if input.customer.is_none() {
        errors.push(fe("customer_id", "is required"));
    }
    let amount = money(&mut errors, "amount", input.amount.as_deref());
    let date = if input.at_counter {
        if input.date.as_deref().is_some_and(|d| !d.trim().is_empty()) {
            errors.push(fe("date", "is today at the counter"));
        }
        Some(today)
    } else {
        match input
            .date
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            None => Some(today),
            some => past_date(&mut errors, "date", some, today),
        }
    };
    let reference = text(
        &mut errors,
        "reference",
        input.reference.as_deref(),
        100,
        false,
    );
    if method.is_some_and(|m| m != PaymentMethod::Cash) && reference.is_none() {
        errors.push(fe(
            "reference",
            match method {
                Some(PaymentMethod::Mpesa) => "the M-Pesa code is required",
                Some(PaymentMethod::Cheque) => "the cheque number is required",
                _ => "the bank's reference is required",
            },
        ));
    }
    if method == Some(PaymentMethod::Cash) && reference.is_some() {
        errors.push(fe("reference", "cash has no reference"));
    }
    let paid_by = text(&mut errors, "paid_by", input.paid_by.as_deref(), 200, false);
    let is_cheque = method == Some(PaymentMethod::Cheque);
    let cheque_bank = text(
        &mut errors,
        "cheque_bank",
        input.cheque_bank.as_deref(),
        100,
        is_cheque,
    );
    let cheque_date = input
        .cheque_date
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .and_then(|raw| {
            let d = parse_date(raw);
            if d.is_none() {
                errors.push(fe("cheque_date", "must be a date, YYYY-MM-DD"));
            }
            d
        });
    if !is_cheque && (cheque_bank.is_some() || cheque_date.is_some()) {
        errors.push(fe("cheque_bank", "is for cheques only"));
    }
    let wants_withholding = [
        &input.withholding_number,
        &input.withholding_date,
        &input.withholding_amount,
    ]
    .iter()
    .any(|f| f.as_deref().is_some_and(|t| !t.trim().is_empty()));
    let withholding = if !wants_withholding {
        None
    } else if input.at_counter || input.by_code {
        errors.push(fe(
            "withholding_number",
            "withholding certificates are recorded by finance",
        ));
        None
    } else {
        let number = text(
            &mut errors,
            "withholding_number",
            input.withholding_number.as_deref(),
            50,
            true,
        );
        let wdate = match input
            .withholding_date
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            None => {
                errors.push(fe("withholding_date", "is required"));
                None
            }
            some => past_date(&mut errors, "withholding_date", some, today),
        };
        let wamount = money(
            &mut errors,
            "withholding_amount",
            input.withholding_amount.as_deref(),
        );
        match (number, wdate, wamount) {
            (Some(number), Some(date), Some(amount)) => Some(Withholding {
                number,
                date,
                amount,
            }),
            _ => None,
        }
    };
    let note = text(&mut errors, "note", input.note.as_deref(), 500, false);
    if (input.at_counter || input.by_code) && input.allocations.is_some() {
        errors.push(fe("allocations", "the counter allocates oldest first"));
    }
    if input.at_counter && input.branch.is_none() {
        errors.push(fe("branch_id", "is required at the counter"));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (Some(customer_id), Some(method), Some(amount), Some(date)) =
        (input.customer, method, amount, date)
    else {
        return Err(AppError::internal("checked payment missing a field"));
    };
    let customer = store
        .paying_customer(org, customer_id)
        .await?
        .ok_or_else(|| AppError::field("customer_id", "no such customer"))?;
    let journals = store.money_journals(org).await?;
    // Money that arrived in a branch's own account is that branch's, even when the customer
    // paid the wrong branch's till (plan `finance-revision` 5.4 items 5 and 6).
    let arrived_at = input
        .journal
        .and_then(|id| journals.iter().find(|j| j.id == id))
        .and_then(|j| j.branch_id);
    if let (Some(given), Some(arrived)) = (input.branch, arrived_at)
        && given != arrived
    {
        return Err(AppError::field(
            "journal_id",
            "is another branch's account: the payment belongs where the money arrived",
        ));
    }
    let branch = input
        .branch
        .or(arrived_at)
        .or(customer.home_branch)
        .ok_or_else(|| AppError::field("branch_id", "the customer has no home branch: give one"))?;
    if input.at_counter {
        principal.require_at(Permission::FinanceCounter, branch)?;
    }
    let total = match &withholding {
        Some(w) => amount
            .checked_add(w.amount)
            .ok_or_else(|| AppError::field("amount", "is too large"))?,
        None => amount,
    };
    let place = store
        .get_branch(org, branch)
        .await?
        .ok_or_else(|| AppError::field("branch_id", "no such branch"))?;
    let accounts = payment_accounts::effective_payment_accounts(store, org).await?;
    payment_accounts::account_for(&accounts, branch, &place.name, method.journal_kind(), date)?;
    let (journal, money_account) = pick_journal(&journals, method, branch, input.journal)?;
    if let Some(r) = &reference
        && !input.confirm_duplicate
    {
        let earlier = store.with_reference(org, r).await?;
        if let Some(e) = earlier.iter().find(|p| p.status != PaymentStatus::Reversed) {
            return Err(AppError::Duplicate {
                code: "DUPLICATE_REFERENCE",
                message: format!(
                    "{r} is already recorded on {} as {} ({}, KES {}): confirm if this is a \
                     different payment",
                    e.date, e.code, e.customer_name, e.amount
                ),
            });
        }
    }
    let open = store.customer_open(org, customer_id).await?;
    let allocations = match &input.allocations {
        None if input.for_order => Vec::new(),
        None => oldest_first(total, &open.invoices),
        Some(lines) => checked_allocation(
            lines,
            |line| {
                open.invoices
                    .iter()
                    .find(|i| i.line_id == line)
                    .map(|i| i.balance_due)
            },
            total,
        )?,
    };
    let accounts = store.list_accounts(org).await?;
    let account = |code: &str, what: &str| {
        accounts
            .iter()
            .find(|a| a.code == code && a.active)
            .map(|a| a.id)
            .ok_or_else(|| AppError::Precondition {
                code: "PAYMENT_ACCOUNTS",
                message: format!("{what} is missing from the chart"),
            })
    };
    let receivables = account(RECEIVABLES_ACCOUNT, "the receivables account")?;
    let id = CustomerPaymentId::new();
    let text = format!("Payment from {}", customer.name);
    let mut lines = vec![LineDraft {
        account: money_account,
        partner: Partner::None,
        description: Some(match &reference {
            Some(r) => format!("{text}, {r}"),
            None => text.clone(),
        }),
        tax_code: None,
        due_date: None,
        side: Side::Debit,
        amount,
    }];
    if let Some(w) = &withholding {
        lines.push(LineDraft {
            account: account(VAT_WITHHELD_ACCOUNT, "the VAT withheld account")?,
            partner: Partner::None,
            description: Some(format!(
                "Withholding certificate {} from {}",
                w.number, customer.name
            )),
            tax_code: None,
            due_date: None,
            side: Side::Debit,
            amount: w.amount,
        });
    }
    lines.push(LineDraft {
        account: receivables,
        partner: Partner::Customer(customer_id),
        description: Some(text.clone()),
        tax_code: None,
        due_date: None,
        side: Side::Credit,
        amount: total,
    });
    let entry = EntryDraft {
        branch,
        journal,
        date,
        source: Source {
            kind: "customer_payment".into(),
            id: id.as_uuid(),
        },
        description: Some(text),
        approved_by: None,
        lines,
    };
    entry.validate().map_err(|e| AppError::Precondition {
        code: "ENTRY_RULES",
        message: e.to_string(),
    })?;
    Ok(NewPayment {
        id,
        customer: customer_id,
        branch,
        journal,
        method,
        date,
        amount,
        reference,
        paid_by,
        cheque_bank,
        cheque_date,
        withholding,
        note,
        at_counter: input.at_counter,
        entry,
        allocations,
        statement_line: input.statement_line,
    })
}

async fn load<S: CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    id: CustomerPaymentId,
) -> AppResult<CustomerPayment> {
    let within = reach(principal)?;
    let payment = store
        .get_payment(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("payment"))?;
    if within.is_some_and(|b| !b.contains(&payment.branch_id)) {
        return Err(AppError::NotFound("payment"));
    }
    Ok(payment)
}

/// Undoes a payment's allocation and allocates it again. Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn reallocate<S: CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: CustomerPaymentId,
    expected_version: i32,
    allocations: Option<Vec<(FinanceLineId, String)>>,
    reason: Option<&str>,
) -> AppResult<CustomerPayment> {
    require_manage(principal)?;
    let payment = load(store, principal, id).await?;
    let mut errors = Vec::new();
    let reason = text(&mut errors, "reason", reason, 500, false)
        .unwrap_or_else(|| "Re-allocated".to_owned());
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let meta = principal.command(request_id, Some(idempotency));
    if payment.status == PaymentStatus::Reversed {
        // A replay of an earlier step answers it; anything else is refused by the store.
        return store
            .reallocate(&meta, id, expected_version, &[], &reason)
            .await;
    }
    let open = store
        .customer_open(principal.organization_id(), payment.customer_id)
        .await?;
    let total = payment
        .allocated
        .checked_add(payment.on_account)
        .ok_or_else(|| AppError::internal("payment total out of range"))?;
    let room = |line: FinanceLineId| {
        let mine = payment
            .matches
            .iter()
            .filter(|m| m.invoice_line == line)
            .fold(Money::ZERO, |s, m| s.checked_add(m.amount).unwrap_or(s));
        let open_now = open
            .invoices
            .iter()
            .find(|i| i.line_id == line)
            .map(|i| i.balance_due);
        match (open_now, mine.is_zero()) {
            (Some(b), _) => b.checked_add(mine),
            (None, false) => Some(mine),
            (None, true) => None,
        }
    };
    let allocations = match allocations {
        Some(lines) => checked_allocation(&lines, room, total)?,
        None => {
            // Oldest first over what is open once this payment's matches are undone.
            let mut freed: Vec<OpenInvoice> = open.invoices.clone();
            for m in &payment.matches {
                match freed.iter_mut().find(|i| i.line_id == m.invoice_line) {
                    Some(i) => {
                        i.balance_due = i.balance_due.checked_add(m.amount).unwrap_or(i.balance_due)
                    }
                    None => freed.push(OpenInvoice {
                        line_id: m.invoice_line,
                        entry_id: payment.entry_id,
                        document: m.document.clone(),
                        date: m.invoice_date,
                        due_date: None,
                        amount: m.amount,
                        balance_due: m.amount,
                    }),
                }
            }
            freed.sort_by_key(|i| (i.due_date.unwrap_or(i.date), i.date));
            oldest_first(total, &freed)
        }
    };
    store
        .reallocate(&meta, id, expected_version, &allocations, &reason)
        .await
}

/// Reverses a payment: its matches are undone (the invoices owe again) and the mirror entry is
/// posted on `date` (blank: today), with a reason and why: `bounced` (a cheque returned unpaid)
/// or `entered_in_error`. A cheque must say which, since only a bounce counts for the
/// bounced-cheque credit rule; anything else is entered in error. Money of the payment held for
/// orders (finance F3, 4.2.8) is released only when `release_holds` confirms it, else
/// `PAYMENT_HAS_HOLDS` names the orders. Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn reverse_payment<S: CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: CustomerPaymentId,
    expected_version: i32,
    date_raw: Option<&str>,
    reason: Option<&str>,
    kind_raw: Option<&str>,
    release_holds: bool,
) -> AppResult<CustomerPayment> {
    require_manage(principal)?;
    let payment = load(store, principal, id).await?;
    let today = today();
    let mut errors = Vec::new();
    let reason = text(&mut errors, "reason", reason, 500, true);
    let kind = reversal_kind(&mut errors, payment.method, kind_raw);
    let on = match date_raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => Some(today),
        some => past_date(&mut errors, "date", some, today),
    };
    if on.is_some_and(|d| d < payment.date) {
        errors.push(fe("date", "is before the payment"));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (Some(reason), Some(on), Some(kind)) = (reason, on, kind) else {
        return Err(AppError::internal("checked reversal missing a field"));
    };
    let meta = principal.command(request_id, Some(idempotency));
    store
        .reverse_payment(
            &meta,
            id,
            expected_version,
            on,
            &reason,
            kind,
            release_holds,
        )
        .await
}

/// Why a payment is reversed: a cheque must say; anything else is entered in error.
fn reversal_kind(
    errors: &mut Vec<FieldError>,
    method: PaymentMethod,
    raw: Option<&str>,
) -> Option<ReversalKind> {
    let parsed = match raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => None,
        Some(r) => {
            let Some(kind) = ReversalKind::parse(r) else {
                errors.push(fe("kind", "is bounced or entered_in_error"));
                return None;
            };
            Some(kind)
        }
    };
    match (method, parsed) {
        (PaymentMethod::Cheque, Some(kind)) => Some(kind),
        (PaymentMethod::Cheque, None) => {
            errors.push(fe(
                "kind",
                "is required for a cheque: bounced or entered_in_error",
            ));
            None
        }
        (_, Some(ReversalKind::Bounced)) => {
            errors.push(fe("kind", "only a cheque bounces"));
            None
        }
        _ => Some(ReversalKind::EnteredInError),
    }
}

/// What a customer owes, oldest first, and has on account. Requires `finance.read` or
/// `finance.counter`.
pub async fn customer_open<S: CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
) -> AppResult<CustomerOpen> {
    reach(principal)?;
    let org = principal.organization_id();
    store
        .paying_customer(org, customer)
        .await?
        .ok_or(AppError::NotFound("customer"))?;
    store.customer_open(org, customer).await
}

/// Payments recorded with a reference, for the duplicate warning. Requires `finance.read` or
/// `finance.counter`.
pub async fn with_reference<S: CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    reference: &str,
) -> AppResult<Vec<CustomerPayment>> {
    let within = reach(principal)?;
    let reference = reference.trim();
    if reference.is_empty() {
        return Ok(Vec::new());
    }
    let found = store
        .with_reference(principal.organization_id(), reference)
        .await?;
    Ok(match within {
        // Counter staff learn that a reference is taken, not by whom elsewhere.
        Some(branches) => found
            .into_iter()
            .filter(|p| branches.contains(&p.branch_id))
            .collect(),
        None => found,
    })
}

pub async fn get_payment<S: CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    id: CustomerPaymentId,
) -> AppResult<CustomerPayment> {
    load(store, principal, id).await
}

pub async fn list_payments<S: CustomerPaymentStore>(
    store: &S,
    principal: &Principal,
    mut filter: PaymentFilter,
    page: Page,
) -> AppResult<Paged<CustomerPayment>> {
    filter.within = reach(principal)?;
    store
        .list_payments(principal.organization_id(), &filter, page)
        .await
}

#[cfg(test)]
mod tests {
    use medina_domain::shared::ids::FinanceEntryId;

    use super::*;

    fn invoice(balance: &str) -> OpenInvoice {
        let m = Money::parse("amount", balance).expect("money");
        OpenInvoice {
            line_id: FinanceLineId::new(),
            entry_id: FinanceEntryId::new(),
            document: "OLD-1".into(),
            date: Date::MIN,
            due_date: None,
            amount: m,
            balance_due: m,
        }
    }

    fn m(raw: &str) -> Money {
        Money::parse("amount", raw).expect("money")
    }

    #[test]
    fn oldest_first_fills_each_invoice_in_turn_and_leaves_the_rest_on_account() {
        let invoices = [
            invoice("12400.00"),
            invoice("11400.00"),
            invoice("26000.00"),
        ];
        let got = oldest_first(m("30000"), &invoices);
        let amounts: Vec<String> = got.iter().map(|a| a.amount.to_string()).collect();
        assert_eq!(amounts, ["12400.00", "11400.00", "6200.00"]);
        let more = oldest_first(m("60000"), &invoices);
        let sum = more
            .iter()
            .fold(Money::ZERO, |s, a| s.checked_add(a.amount).unwrap());
        assert_eq!(sum, m("49800"), "the rest stays on account");
        assert!(oldest_first(m("5"), &[]).is_empty());
    }

    #[test]
    fn a_typed_allocation_is_checked_against_what_is_owed_and_paid() {
        let a = invoice("100.00");
        let b = invoice("50.00");
        let room = |line: FinanceLineId| {
            [&a, &b]
                .iter()
                .find(|i| i.line_id == line)
                .map(|i| i.balance_due)
        };
        let ok = checked_allocation(
            &[(a.line_id, "100".into()), (b.line_id, "20.50".into())],
            room,
            m("150"),
        )
        .expect("ok");
        assert_eq!(ok.len(), 2);
        let fields = |e: AppError| match e {
            AppError::Validation(f) => f.into_iter().map(|f| f.field).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        let too_much = checked_allocation(&[(a.line_id, "100.01".into())], room, m("500"));
        assert_eq!(fields(too_much.unwrap_err()), ["allocations[0].amount"]);
        let over_paid = checked_allocation(
            &[(a.line_id, "100".into()), (b.line_id, "50".into())],
            room,
            m("120"),
        );
        assert_eq!(fields(over_paid.unwrap_err()), ["allocations"]);
        let stranger = checked_allocation(&[(FinanceLineId::new(), "1".into())], room, m("5"));
        assert_eq!(fields(stranger.unwrap_err()), ["allocations[0].line_id"]);
        let twice = checked_allocation(
            &[(a.line_id, "1".into()), (a.line_id, "1".into())],
            room,
            m("5"),
        );
        assert_eq!(fields(twice.unwrap_err()), ["allocations[1].line_id"]);
    }
}
