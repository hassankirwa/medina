//! M-Pesa and bank statement matching and the cheque register (plan `finance` phase 6;
//! designs F7, F8; file layouts in `docs/statement_files.md`).
//!
//! - Finance imports a statement file into the M-Pesa journal or a bank journal. Each line is
//!   kept once; a line already imported on the journal is skipped.
//! - On import a line whose reference a recorded payment already carries is linked to it; one
//!   whose account reference (M-Pesa) or details (bank) name a customer's code becomes that
//!   customer's payment at once, oldest invoice first, in the statement's journal. A payer's
//!   phone that is a customer contact, or a customer's name in the bank details, is suggested;
//!   money out naming a cheque the customer paid with is suggested as a bounce.
//! - Finance confirms a suggestion, matches a line to a customer by hand (choosing invoices if
//!   they like), confirms a bounce (the cheque payment is reversed), or sets a line aside
//!   with a reason when it is no customer's money.
//! - A line of money in may be split across several customers (G3): one payment each, oldest
//!   invoice first, all recorded with the line in one transaction. A payment reversed as
//!   entered in error puts its line back to unmatched; the rest of a split stays as parts and
//!   only the open amount is matched again.
//! - Cheques move received → banked → cleared; a bounced cheque is a reversed payment.
//! - Reads need `finance.read`; everything else `finance.manage`.

use std::collections::BTreeMap;

use medina_domain::identity::Permission;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    CustomerId, CustomerPaymentId, FinanceJournalId, FinanceLineId, StatementImportId,
    StatementLineId,
};
use sha2::{Digest, Sha256};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::credit::parse_date;
use crate::customer_payments::{self, PaymentInput};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::opening_invoices::today;
use crate::ports::customer_payments::{CustomerPaymentStore, StatementLink};
use crate::ports::finance::FinanceStore;
use crate::ports::payment_accounts::PaymentAccountStore;
use crate::ports::statement_matching::{
    CandidateCustomer, Candidates, Cheque, ChequeStep, LineFilter, LineStatus, MatchReason,
    NewStatementImport, NewStatementLine, StatementImport, StatementLine, StatementStore,
};
use crate::ports::store::OrganizationStore;
use crate::price_import::{MAX_IMPORT_BYTES, format_of, read_cells};
use crate::statement_files::{
    StatementLineIn, StatementSource, code_key, number_after, read_statement,
};
use crate::supplier_bills::require_reader;

fn require_manage(principal: &Principal) -> AppResult<()> {
    principal.require(Permission::FinanceManage)
}

fn precondition(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::Precondition {
        code,
        message: message.into(),
    }
}

/// A file just imported and every line it kept, as matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportResult {
    pub import: StatementImport,
    pub lines: Vec<StatementLine>,
}

/// What the import found for a line before it is kept.
fn classify(
    source: StatementSource,
    index: usize,
    line: &StatementLineIn,
    c: &Candidates,
) -> (
    LineStatus,
    Option<CandidateCustomer>,
    Option<MatchReason>,
    Option<CustomerPaymentId>,
) {
    let reference = line.reference.trim().to_uppercase();
    if line.amount > Decimal::ZERO {
        if let Some(p) = c.payments.iter().find(|p| {
            p.reference.trim().to_uppercase() == reference && !p.reversed && p.amount == line.amount
        }) {
            return (
                LineStatus::Matched,
                Some(p.customer.clone()),
                Some(MatchReason::Reference),
                Some(p.id),
            );
        }
        let by_code = |key: &str| {
            let found: Vec<_> = c.by_code.iter().filter(|(k, _)| k == key).collect();
            (found.len() == 1).then(|| found[0].1.clone())
        };
        if let Some(customer) = line
            .account_ref
            .as_deref()
            .and_then(|a| by_code(&code_key(a)))
        {
            return (
                LineStatus::Suggested,
                Some(customer),
                Some(MatchReason::AccountRef),
                None,
            );
        }
        if source == StatementSource::Bank
            && let Some(customer) = line
                .details
                .as_deref()
                .and_then(|d| number_after(d, "CUS"))
                .and_then(|n| by_code(&format!("CUS{n}")))
        {
            return (
                LineStatus::Suggested,
                Some(customer),
                Some(MatchReason::CodeInDetails),
                None,
            );
        }
        if let Some(phone) = &line.phone {
            let found: Vec<_> = c.by_phone.iter().filter(|(p, _)| p == phone).collect();
            if found.len() == 1
                || found.len() > 1 && found.iter().all(|(_, x)| x.id == found[0].1.id)
            {
                return (
                    LineStatus::Suggested,
                    Some(found[0].1.clone()),
                    Some(MatchReason::Phone),
                    None,
                );
            }
        }
        if source == StatementSource::Bank {
            let found: Vec<_> = c.by_name.iter().filter(|(i, _)| *i == index).collect();
            if found.len() == 1 {
                return (
                    LineStatus::Suggested,
                    Some(found[0].1.clone()),
                    Some(MatchReason::Name),
                    None,
                );
            }
        }
    } else if source == StatementSource::Bank
        && let Some(number) = line.details.as_deref().and_then(|d| number_after(d, "CHQ"))
        && let Some(p) = c.payments.iter().find(|p| {
            p.cheque
                && !p.reversed
                && p.amount == -line.amount
                && digits_equal(&p.reference, &number)
        })
    {
        return (
            LineStatus::Suggested,
            Some(p.customer.clone()),
            Some(MatchReason::Bounce),
            Some(p.id),
        );
    }
    (LineStatus::Unmatched, None, None, None)
}

/// Cheque numbers compare on their digits, leading zeros ignored.
fn digits_equal(a: &str, b: &str) -> bool {
    let d = |s: &str| {
        s.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
            .trim_start_matches('0')
            .to_owned()
    };
    !d(a).is_empty() && d(a) == d(b)
}

/// Imports a statement file into an M-Pesa or bank journal, keeps its new lines and matches
/// what it can. Requires `finance.manage`.
pub async fn import_statement<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    journal: FinanceJournalId,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<ImportResult>
where
    S: StatementStore
        + CustomerPaymentStore
        + FinanceStore
        + PaymentAccountStore
        + OrganizationStore,
{
    require_manage(principal)?;
    let org = principal.organization_id();
    let j = store
        .money_journals(org)
        .await?
        .into_iter()
        .find(|j| j.id == journal && j.active)
        .ok_or_else(|| AppError::field("journal_id", "is not an active M-Pesa or bank journal"))?;
    let source = match j.kind.as_str() {
        "mpesa" => StatementSource::Mpesa,
        "bank" => StatementSource::Bank,
        _ => {
            return Err(AppError::field(
                "journal_id",
                "is a cash till: statements are for M-Pesa and bank journals",
            ));
        }
    };
    let file_name = file_name.trim();
    if file_name.is_empty() || file_name.chars().count() > 255 {
        return Err(AppError::field("file_name", "is 1 to 255 characters"));
    }
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(AppError::field("file", "is over 10 MiB"));
    }
    let (_, rows) = read_cells(format_of(file_name)?, bytes)?;
    let read = read_statement(rows)?;

    let code_keys: Vec<String> = read
        .lines
        .iter()
        .filter(|l| l.amount > Decimal::ZERO)
        .flat_map(|l| {
            let mut keys = Vec::new();
            if let Some(a) = &l.account_ref {
                keys.push(code_key(a));
            }
            if source == StatementSource::Bank
                && let Some(n) = l.details.as_deref().and_then(|d| number_after(d, "CUS"))
            {
                keys.push(format!("CUS{n}"));
            }
            keys
        })
        .collect();
    let phones: Vec<String> = read.lines.iter().filter_map(|l| l.phone.clone()).collect();
    let details: Vec<String> = if source == StatementSource::Bank {
        read.lines
            .iter()
            .map(|l| {
                if l.amount > Decimal::ZERO {
                    l.details.clone().unwrap_or_default()
                } else {
                    String::new()
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut references: Vec<String> = read
        .lines
        .iter()
        .map(|l| l.reference.trim().to_uppercase())
        .collect();
    if source == StatementSource::Bank {
        references.extend(
            read.lines
                .iter()
                .filter(|l| l.amount < Decimal::ZERO)
                .filter_map(|l| l.details.as_deref().and_then(|d| number_after(d, "CHQ"))),
        );
    }
    let candidates = store
        .candidates(org, &code_keys, &phones, &details, &references)
        .await?;

    let mut used = std::collections::HashSet::new();
    let lines = read
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let (mut status, mut customer, mut reason, mut payment) =
                classify(source, i, l, &candidates);
            // One line per payment: a second line naming the same one is left for finance.
            if let Some(p) = payment
                && !used.insert(p)
            {
                (status, customer, reason, payment) = (LineStatus::Unmatched, None, None, None);
            }
            NewStatementLine {
                id: StatementLineId::new(),
                row: l.row,
                date: l.date,
                time: l.time,
                reference: l.reference.trim().to_owned(),
                details: l.details.clone(),
                payer_phone: l.phone.clone(),
                payer_name: l.payer_name.clone(),
                account_ref: l.account_ref.clone(),
                amount: l.amount,
                status,
                customer_id: customer.map(|c| c.id),
                reason,
                payment_id: payment,
            }
        })
        .collect();
    let (import, kept) = store
        .save_import(
            &principal.command(request_id.clone(), None),
            &NewStatementImport {
                id: StatementImportId::new(),
                source,
                journal_id: journal,
                file_name: file_name.to_owned(),
                file_sha256: hex::encode(Sha256::digest(bytes)),
                unreadable: read.skipped,
                lines,
            },
        )
        .await?;

    // A customer's code on the line is sure enough to record the payment at once.
    for line in kept.iter().filter(|l| {
        l.status == LineStatus::Suggested
            && matches!(
                l.reason,
                Some(MatchReason::AccountRef | MatchReason::CodeInDetails)
            )
    }) {
        let Some(customer) = line.customer_id else {
            continue;
        };
        if let Err(e) = record_from_line(
            store,
            principal,
            request_id.clone(),
            line,
            customer,
            line.reason.unwrap_or(MatchReason::ByHand),
            None,
            line_key(line, customer),
            false,
        )
        .await
        {
            // The line stays suggested; finance sees it in the queue.
            tracing::warn!(line = %line.id.as_uuid(), error = %e, "statement line not matched on import");
        }
    }
    let lines = all_lines(store, principal, import.id).await?;
    Ok(ImportResult { import, lines })
}

async fn all_lines<S: StatementStore>(
    store: &S,
    principal: &Principal,
    import: StatementImportId,
) -> AppResult<Vec<StatementLine>> {
    let filter = LineFilter {
        import: Some(import),
        ..LineFilter::default()
    };
    let mut out = Vec::new();
    let mut after = None;
    loop {
        let page = store
            .list_lines(
                principal.organization_id(),
                &filter,
                Page { after, limit: 500 },
            )
            .await?;
        out.extend(page.items);
        match page.next_cursor {
            Some(c) => after = Some(c),
            None => break,
        }
    }
    out.sort_by_key(|l| l.row);
    Ok(out)
}

/// The key a payment recorded on import replays under: one per line and version.
fn line_key(line: &StatementLine, customer: CustomerId) -> IdempotencyKey {
    let key = format!("statement-line-{}-v{}", line.id.as_uuid(), line.version);
    IdempotencyKey {
        request_hash: hex::encode(Sha256::digest(format!("{key}:{}", customer.as_uuid()))),
        key,
    }
}

#[allow(clippy::too_many_arguments)]
async fn record_from_line<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    line: &StatementLine,
    customer: CustomerId,
    reason: MatchReason,
    allocations: Option<Vec<(FinanceLineId, String)>>,
    idempotency: IdempotencyKey,
    confirm_duplicate: bool,
) -> AppResult<()>
where
    S: StatementStore
        + CustomerPaymentStore
        + FinanceStore
        + PaymentAccountStore
        + OrganizationStore,
{
    let paid_by = match (&line.payer_name, &line.payer_phone) {
        (Some(n), Some(p)) => Some(format!("{n} {p}")),
        (Some(n), None) => Some(n.clone()),
        (None, Some(p)) => Some(p.clone()),
        (None, None) => None,
    };
    customer_payments::record_payment(
        store,
        principal,
        request_id,
        idempotency,
        PaymentInput {
            customer: Some(customer),
            journal: Some(line.journal_id),
            method: Some(
                match line.source {
                    StatementSource::Mpesa => "mpesa",
                    StatementSource::Bank => "bank_transfer",
                }
                .to_owned(),
            ),
            date: Some(line.date.to_string()),
            amount: Some(format!("{:.2}", line.amount)),
            reference: Some(line.reference.clone()),
            paid_by: paid_by.map(|p| p.chars().take(200).collect()),
            allocations,
            confirm_duplicate,
            statement_line: Some(StatementLink {
                id: line.id,
                expected_version: line.version,
                reason,
            }),
            ..PaymentInput::default()
        },
    )
    .await?;
    Ok(())
}

async fn load_line<S: StatementStore>(
    store: &S,
    principal: &Principal,
    id: StatementLineId,
) -> AppResult<StatementLine> {
    store
        .get_line(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("statement line"))
}

/// `Ok(true)`: the line is open at the version given. `Ok(false)`: this very decision was made
/// already (a retry), so the line is returned as it stands.
fn open(line: &StatementLine, expected_version: i32, done: LineStatus) -> AppResult<bool> {
    if line.status == done && line.version == expected_version + 1 {
        return Ok(false);
    }
    if line.version != expected_version {
        return Err(AppError::VersionConflict);
    }
    if !matches!(line.status, LineStatus::Unmatched | LineStatus::Suggested) {
        return Err(precondition(
            "INVALID_STATE",
            format!(
                "this line is already {}",
                line.status.as_str().replace('_', " ")
            ),
        ));
    }
    Ok(true)
}

/// Matches a line of money in to a customer: the suggested one when none is given. A payment
/// already recorded with the line's reference, amount and customer is linked; otherwise one is
/// recorded in the statement's journal, allocated oldest first unless `allocations` are given.
/// Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn match_line<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StatementLineId,
    expected_version: i32,
    customer: Option<CustomerId>,
    allocations: Option<Vec<(FinanceLineId, String)>>,
) -> AppResult<StatementLine>
where
    S: StatementStore
        + CustomerPaymentStore
        + FinanceStore
        + PaymentAccountStore
        + OrganizationStore,
{
    require_manage(principal)?;
    let line = load_line(store, principal, id).await?;
    if !open(&line, expected_version, LineStatus::Matched)? {
        return Ok(line);
    }
    if line.amount <= Decimal::ZERO {
        return Err(precondition(
            "NOT_MONEY_IN",
            "money out is not a customer payment: set it aside, or confirm the bounce",
        ));
    }
    if line.reason == Some(MatchReason::Bounce) {
        return Err(precondition("NOT_MONEY_IN", "this line returns a cheque"));
    }
    if line.partly_matched() {
        return Err(precondition(
            "LINE_PARTLY_MATCHED",
            "part of this line stands as other customers' payments: split what is open",
        ));
    }
    let customer = customer
        .or(line.customer_id)
        .ok_or_else(|| AppError::field("customer_id", "is required"))?;
    let reason = if Some(customer) == line.customer_id {
        line.reason.unwrap_or(MatchReason::ByHand)
    } else {
        MatchReason::ByHand
    };
    let live: Vec<_> = store
        .with_reference(principal.organization_id(), &line.reference)
        .await?
        .into_iter()
        .filter(|p| p.reversed_at.is_none())
        .collect();
    // A payment another line already stands for (matched, or a part of a split) is never
    // linked again: this line's money is recorded as a payment of its own.
    let taken = if live.is_empty() {
        Vec::new()
    } else {
        let ids: Vec<_> = live.iter().map(|p| p.id).collect();
        store
            .payments_on_lines(principal.organization_id(), &ids)
            .await?
    };
    // Every earlier payment with the reference stands for a statement line of its own: this
    // line is the bank's evidence of a different payment (a reused reference), so recording
    // it is not a duplicate. Otherwise the duplicate check still asks.
    let reference_reused = !live.is_empty() && live.iter().all(|p| taken.contains(&p.id));
    let earlier = live.into_iter().find(|p| {
        p.customer_id == customer && p.amount.as_decimal() == line.amount && !taken.contains(&p.id)
    });
    if let Some(p) = earlier {
        let meta = principal.command(request_id, None);
        return store
            .link_line(
                &meta,
                id,
                expected_version,
                p.id,
                customer,
                MatchReason::Reference,
            )
            .await;
    }
    record_from_line(
        store,
        principal,
        request_id,
        &line,
        customer,
        reason,
        allocations,
        idempotency,
        reference_reused,
    )
    .await?;
    load_line(store, principal, id).await
}

/// Splits a line of money in across customers (G3): `parts` are (customer, amount) whose
/// amounts add up to exactly what is open on the line. A line with nothing matched yet needs
/// at least two customers; each customer once. One payment per customer is recorded in the
/// statement's journal, oldest invoice first, and the line matched, in one transaction.
/// Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn split_line<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: StatementLineId,
    expected_version: i32,
    parts: Vec<(CustomerId, String)>,
) -> AppResult<StatementLine>
where
    S: StatementStore
        + CustomerPaymentStore
        + FinanceStore
        + PaymentAccountStore
        + OrganizationStore,
{
    require_manage(principal)?;
    let line = load_line(store, principal, id).await?;
    if !open(&line, expected_version, LineStatus::Matched)? {
        return Ok(line);
    }
    if line.amount <= Decimal::ZERO || line.reason == Some(MatchReason::Bounce) {
        return Err(precondition(
            "NOT_MONEY_IN",
            "only money in is split across customers",
        ));
    }
    let open_amount = line.open_amount();
    let min = if line.partly_matched() { 1 } else { 2 };
    if parts.len() < min || parts.len() > 20 {
        return Err(AppError::field(
            "parts",
            if min == 2 {
                "split between 2 and 20 customers"
            } else {
                "give at least one customer for what is open"
            },
        ));
    }
    let mut errors = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut amounts = Vec::with_capacity(parts.len());
    let mut total = Decimal::ZERO;
    for (n, (customer, raw)) in parts.iter().enumerate() {
        if !seen.insert(*customer) {
            errors.push(crate::error::FieldError {
                field: format!("parts[{n}].customer_id"),
                message: "is already in the split".into(),
            });
        }
        match raw.trim().parse::<Decimal>() {
            Ok(a) if a > Decimal::ZERO && a.scale() <= 2 => {
                total += a;
                amounts.push(a);
            }
            _ => errors.push(crate::error::FieldError {
                field: format!("parts[{n}].amount"),
                message: "must be an amount above 0.00 with at most 2 decimals".into(),
            }),
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    if total != open_amount {
        return Err(AppError::field(
            "parts",
            format!("must add up to {open_amount:.2}, what is open on the line (now {total:.2})"),
        ));
    }
    let paid_by = match (&line.payer_name, &line.payer_phone) {
        (Some(n), Some(p)) => Some(format!("{n} {p}")),
        (Some(n), None) => Some(n.clone()),
        (None, Some(p)) => Some(p.clone()),
        (None, None) => None,
    };
    let mut payments = Vec::with_capacity(parts.len());
    for ((customer, _), amount) in parts.iter().zip(amounts) {
        payments.push(
            customer_payments::prepare_payment(
                store,
                principal,
                PaymentInput {
                    customer: Some(*customer),
                    journal: Some(line.journal_id),
                    method: Some(
                        match line.source {
                            StatementSource::Mpesa => "mpesa",
                            StatementSource::Bank => "bank_transfer",
                        }
                        .to_owned(),
                    ),
                    date: Some(line.date.to_string()),
                    amount: Some(format!("{amount:.2}")),
                    reference: Some(line.reference.clone()),
                    paid_by: paid_by.as_ref().map(|p| p.chars().take(200).collect()),
                    // The parts share the line's reference by design.
                    confirm_duplicate: true,
                    ..PaymentInput::default()
                },
            )
            .await?,
        );
    }
    let meta = principal.command(request_id, Some(idempotency));
    store
        .split_line(&meta, id, expected_version, &payments)
        .await
}

/// Confirms that a line of money out returned the suggested cheque: the cheque payment is
/// reversed on the line's date and the line marked bounced. Requires `finance.manage`.
pub async fn bounce_line<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: StatementLineId,
    expected_version: i32,
) -> AppResult<StatementLine>
where
    S: StatementStore + CustomerPaymentStore,
{
    require_manage(principal)?;
    let line = load_line(store, principal, id).await?;
    if !open(&line, expected_version, LineStatus::Bounced)? {
        return Ok(line);
    }
    let (Some(MatchReason::Bounce), Some(payment), Some(customer)) =
        (line.reason, line.payment_id, line.customer_id)
    else {
        return Err(precondition(
            "NOT_A_BOUNCE",
            "no cheque was found for this line",
        ));
    };
    let p = customer_payments::get_payment(store, principal, payment).await?;
    if p.reversed_at.is_none() {
        let date = line.date.max(p.date).to_string();
        let reason: String = format!(
            "Cheque returned unpaid: {}",
            line.details.as_deref().unwrap_or(&line.reference)
        )
        .chars()
        .take(500)
        .collect();
        let key = format!("statement-bounce-{}", line.id.as_uuid());
        customer_payments::reverse_payment(
            store,
            principal,
            request_id.clone(),
            IdempotencyKey {
                request_hash: hex::encode(Sha256::digest(&key)),
                key,
            },
            payment,
            p.version,
            Some(&date),
            Some(&reason),
            Some("bounced"),
            // Finance marking the bounce confirms ending any balance holds on the cheque.
            true,
        )
        .await?;
    }
    store
        .bounce_line(
            &principal.command(request_id, None),
            id,
            expected_version,
            payment,
            customer,
        )
        .await
}

/// Sets a line aside: it is no customer's money (a charge, a transfer). Requires
/// `finance.manage` and a reason.
pub async fn set_aside<S: StatementStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: StatementLineId,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<StatementLine> {
    require_manage(principal)?;
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    let Some(reason) = reason else {
        return Err(AppError::field("reason", "is required"));
    };
    if reason.chars().count() > 500 {
        return Err(AppError::field("reason", "is at most 500 characters"));
    }
    let line = load_line(store, principal, id).await?;
    if !open(&line, expected_version, LineStatus::SetAside)? {
        return Ok(line);
    }
    if line.partly_matched() {
        return Err(precondition(
            "LINE_PARTLY_MATCHED",
            "part of this line stands as customers' payments: split what is open",
        ));
    }
    store
        .set_aside(
            &principal.command(request_id, None),
            id,
            expected_version,
            reason,
        )
        .await
}

pub async fn get_line<S: StatementStore>(
    store: &S,
    principal: &Principal,
    id: StatementLineId,
) -> AppResult<StatementLine> {
    require_reader(principal)?;
    load_line(store, principal, id).await
}

pub async fn list_lines<S: StatementStore>(
    store: &S,
    principal: &Principal,
    filter: &LineFilter,
    page: Page,
) -> AppResult<Paged<StatementLine>> {
    require_reader(principal)?;
    store
        .list_lines(principal.organization_id(), filter, page)
        .await
}

pub async fn get_import<S: StatementStore>(
    store: &S,
    principal: &Principal,
    id: StatementImportId,
) -> AppResult<ImportResult> {
    require_reader(principal)?;
    let import = store
        .get_import(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("statement import"))?;
    let lines = all_lines(store, principal, id).await?;
    Ok(ImportResult { import, lines })
}

pub async fn list_imports<S: StatementStore>(
    store: &S,
    principal: &Principal,
    journal: Option<FinanceJournalId>,
    page: Page,
) -> AppResult<Paged<StatementImport>> {
    require_reader(principal)?;
    store
        .list_imports(principal.organization_id(), journal, page)
        .await
}

/// Counts of a set of lines by status, for the queue's tabs.
pub fn counts(lines: &[StatementLine]) -> BTreeMap<&'static str, u32> {
    let mut out = BTreeMap::new();
    for l in lines {
        *out.entry(l.status.as_str()).or_insert(0) += 1;
    }
    out
}

pub async fn cheques<S: StatementStore>(
    store: &S,
    principal: &Principal,
    open: bool,
    page: Page,
) -> AppResult<Paged<Cheque>> {
    require_reader(principal)?;
    store.cheques(principal.organization_id(), open, page).await
}

/// A cheque was banked, or cleared, on a date (blank: today; never in the future). Requires
/// `finance.manage`.
pub async fn cheque_step<S: StatementStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    payment: CustomerPaymentId,
    expected_version: i32,
    step: ChequeStep,
    on: Option<&str>,
) -> AppResult<Cheque> {
    require_manage(principal)?;
    let today = today();
    let on = match on.map(str::trim).filter(|t| !t.is_empty()) {
        None => today,
        Some(raw) => {
            let d = parse_date(raw)
                .ok_or_else(|| AppError::field("date", "must be a date such as 2026-12-10"))?;
            if d > today {
                return Err(AppError::field("date", "is in the future"));
            }
            d
        }
    };
    store
        .cheque_step(
            &principal.command(request_id, None),
            payment,
            expected_version,
            step,
            on,
        )
        .await
}
