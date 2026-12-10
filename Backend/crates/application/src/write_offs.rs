//! Writing off bad debts (plan `finance` phase 8.4, rule 5; gate Q2, Q3).
//!
//! - Finance (`finance.manage`) requests a write-off of open invoices of one customer, each up
//!   to what is still due, with a reason; evidence (PDF, JPEG or PNG, up to 10 MiB, at most 5)
//!   is added while it waits. Collections staff suggest one by a note; they never request.
//! - The director (`finance.approve`) approves or rejects it with a comment, never the
//!   requester (`SELF_APPROVAL`; the database holds the rule too); the requester (or finance)
//!   withdraws it while it waits.
//! - Approval posts WO-YYYY-NNNNN in the Adjustments journal on the day: Dr 6100 Bad debts with
//!   the gross (Q2), Cr 1100 Receivables per invoice, each matched to its invoice; each amount is
//!   checked again against what is due under the open items' lock (`WRITE_OFF_EXCEEDS_DUE`); a
//!   closed month refuses it (`PERIOD_CLOSED`). The credit rules look at the customer again.
//! - A posted write-off never changes: finance reverses it with a reason, which re-opens the
//!   invoices (and runs the credit rules again).
//! - Finance readers (`finance.read`) see every write-off and its evidence.

use std::collections::BTreeMap;

use medina_domain::finance::credit_control::WriteOffVat;
use medina_domain::finance::entry::{EntryDraft, Source};
use medina_domain::finance::money::Money;
use medina_domain::finance::write_off::{
    self, Ask, MAX_EVIDENCE, WriteOffError, WriteOffStatus, check_lines,
};
use medina_domain::identity::Permission;
use medina_domain::sales::customers::{document_content_type, document_file_name};
use medina_domain::shared::ids::{CustomerId, FinanceLineId};
use time::Date;
use uuid::Uuid;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::finance_settings::effective_credit_control;
use crate::identity::Principal;
use crate::opening_invoices::{ADJUSTMENTS_JOURNAL, RECEIVABLES_ACCOUNT, today};
use crate::ports::customer_payments::CustomerPaymentStore;
use crate::ports::finance::FinanceStore;
use crate::ports::settings::SettingsStore;
use crate::ports::write_offs::{
    Evidence, NewEvidence, NewWriteOff, NewWriteOffLine, WriteOff, WriteOffFilter, WriteOffStep,
    WriteOffStore,
};

pub const BAD_DEBTS_ACCOUNT: &str = "6100";

fn errors(e: Vec<WriteOffError>) -> AppError {
    AppError::Validation(
        e.into_iter()
            .map(|e| FieldError {
                field: e.field,
                message: e.message,
            })
            .collect(),
    )
}

fn require_reader(p: &Principal) -> AppResult<()> {
    p.require(Permission::FinanceRead)
        .or_else(|_| p.require(Permission::FinanceManage))
        .or_else(|_| p.require(Permission::FinanceApprove))
}

/// One invoice asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOffLineInput {
    pub line_id: FinanceLineId,
    /// As typed ("1250.00").
    pub amount: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteOffInput {
    pub customer: CustomerId,
    pub reason: String,
    pub lines: Vec<WriteOffLineInput>,
}

/// What a write-off step asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteOffAction {
    Approve,
    Reject,
    Withdraw,
}

/// Requests a write-off. Requires `finance.manage` and an `Idempotency-Key`.
pub async fn request<S: WriteOffStore + CustomerPaymentStore + FinanceStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &WriteOffInput,
) -> AppResult<WriteOff> {
    p.require(Permission::FinanceManage)?;
    let meta = p.command(request_id, Some(idempotency));
    if let Some(done) = store.replayed_write_off(&meta).await? {
        return Ok(done);
    }
    let org = p.organization_id();
    let mut problems = Vec::new();
    let reason = write_off::reason(&input.reason)
        .map_err(|e| problems.push(e))
        .ok();
    let open = store.customer_open(org, input.customer).await?;
    let by_line: BTreeMap<FinanceLineId, _> =
        open.invoices.iter().map(|i| (i.line_id, i)).collect();
    let mut asks = Vec::with_capacity(input.lines.len());
    for (i, l) in input.lines.iter().enumerate() {
        let amount = match Money::parse("amount", &l.amount) {
            Ok(a) => a,
            Err(e) => {
                problems.push(WriteOffError {
                    field: format!("lines[{i}].amount"),
                    message: e.to_string(),
                });
                Money::ZERO
            }
        };
        asks.push(Ask {
            line: l.line_id,
            due: by_line.get(&l.line_id).map(|o| o.balance_due),
            amount,
        });
    }
    let total = check_lines(&asks).map_err(|e| problems.extend(e)).ok();
    let (Some(reason), Some(total), true) = (reason, total, problems.is_empty()) else {
        return Err(errors(problems));
    };
    let first = by_line[&asks[0].line];
    let branch = store
        .get_entry(org, first.entry_id)
        .await?
        .ok_or(AppError::NotFound("journal entry"))?
        .branch_id;
    let lines = asks
        .iter()
        .map(|a| NewWriteOffLine {
            debit_line_id: a.line,
            document: by_line[&a.line].document.clone(),
            amount: a.amount,
        })
        .collect();
    store
        .create_write_off(
            &meta,
            &NewWriteOff {
                id: Uuid::now_v7(),
                customer: input.customer,
                branch,
                reason,
                amount: total,
                lines,
            },
        )
        .await
}

async fn load<S: WriteOffStore>(store: &S, p: &Principal, id: Uuid) -> AppResult<WriteOff> {
    store
        .get_write_off(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("write-off"))
}

/// The entry an approval posts.
async fn posting<S: FinanceStore + SettingsStore>(
    store: &S,
    p: &Principal,
    w: &WriteOff,
) -> AppResult<EntryDraft> {
    let org = p.organization_id();
    // Q2: the gross to bad debts now; claiming VAT relief is for later (BD-05).
    if let Some(s) = effective_credit_control(store, org).await?
        && s.write_off_vat == WriteOffVat::ClaimRelief
    {
        return Err(AppError::Precondition {
            code: "VAT_RELIEF_NOT_READY",
            message: "write-offs claiming VAT relief are not available yet: set write_off_vat \
                      to gross"
                .into(),
        });
    }
    let missing = |what: &str| AppError::Precondition {
        code: "WRITE_OFF_ACCOUNTS",
        message: format!("{what} is missing from the chart"),
    };
    let chart: BTreeMap<String, _> = store
        .list_accounts(org)
        .await?
        .into_iter()
        .filter(|a| a.active)
        .map(|a| (a.code, a.id))
        .collect();
    let account = |code: &str| chart.get(code).copied().ok_or_else(|| missing(code));
    let journal = store
        .list_journals(org)
        .await?
        .into_iter()
        .find(|j| j.code == ADJUSTMENTS_JOURNAL && j.active)
        .map(|j| j.id)
        .ok_or_else(|| missing("the adjustments journal"))?;
    let text = format!("Bad debt written off: {}", w.customer_name);
    let lines: Vec<(String, Money)> = w
        .lines
        .iter()
        .map(|l| (l.document.clone(), l.amount))
        .collect();
    let entry = EntryDraft {
        branch: w.branch_id,
        journal,
        date: today(),
        source: Source {
            kind: "write_off".into(),
            id: w.id,
        },
        description: Some(text.clone()),
        // The director posts what they approve; the write-off records the decision.
        approved_by: None,
        lines: write_off::entry_lines(
            account(BAD_DEBTS_ACCOUNT)?,
            account(RECEIVABLES_ACCOUNT)?,
            w.customer_id,
            &lines,
            &text,
        ),
    };
    entry.validate().map_err(|e| AppError::Precondition {
        code: "ENTRY_RULES",
        message: e.to_string(),
    })?;
    Ok(entry)
}

fn comment_of(comment: Option<&str>) -> AppResult<Option<&str>> {
    let c = comment.map(str::trim).filter(|c| !c.is_empty());
    if c.is_some_and(|c| c.chars().count() > 1000) {
        return Err(AppError::field("comment", "at most 1000 characters"));
    }
    Ok(c)
}

/// Approves (posts), rejects or withdraws a requested write-off.
#[allow(clippy::too_many_arguments)]
pub async fn step<S: WriteOffStore + FinanceStore + SettingsStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    action: WriteOffAction,
    comment: Option<&str>,
) -> AppResult<WriteOff> {
    let w = load(store, p, id).await?;
    let meta = p.command(request_id, Some(idempotency));
    let comment = comment_of(comment)?;
    match action {
        WriteOffAction::Approve | WriteOffAction::Reject => {
            p.require(Permission::FinanceApprove)?;
            if p.user_id == w.requested_by {
                return Err(AppError::SelfApproval);
            }
            if action == WriteOffAction::Reject {
                let comment =
                    comment.ok_or_else(|| AppError::field("comment", "is required: say why"))?;
                return store
                    .step_write_off(
                        &meta,
                        id,
                        expected_version,
                        WriteOffStep::Reject { comment },
                    )
                    .await;
            }
            // A replay answers from the first call; anything else is refused by the store.
            let entry = if w.status == WriteOffStatus::Requested {
                Some(posting(store, p, &w).await?)
            } else {
                None
            };
            store
                .step_write_off(
                    &meta,
                    id,
                    expected_version,
                    WriteOffStep::Approve {
                        entry: entry.as_ref(),
                        comment,
                    },
                )
                .await
        }
        WriteOffAction::Withdraw => {
            if p.user_id != w.requested_by {
                p.require(Permission::FinanceManage)?;
            }
            store
                .step_write_off(
                    &meta,
                    id,
                    expected_version,
                    WriteOffStep::Withdraw { comment },
                )
                .await
        }
    }
}

/// Reverses a posted write-off with a reason, dated `date` (today when absent): the invoices
/// are open again. Requires `finance.manage`.
#[allow(clippy::too_many_arguments)]
pub async fn reverse<S: WriteOffStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    date: Option<Date>,
    reason: &str,
) -> AppResult<WriteOff> {
    p.require(Permission::FinanceManage)?;
    load(store, p, id).await?;
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > 500 {
        return Err(AppError::field("reason", "say why, in 1-500 characters"));
    }
    store
        .reverse_write_off(
            &p.command(request_id, Some(idempotency)),
            id,
            expected_version,
            date.unwrap_or_else(today),
            reason,
        )
        .await
}

/// Keeps a file with a requested write-off: the body is the file (PDF, JPEG or PNG, read from
/// its bytes; up to 10 MiB); at most 5. Requires `finance.manage`.
pub async fn add_evidence<S: WriteOffStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    id: Uuid,
    file_name: &str,
    body: &[u8],
) -> AppResult<WriteOff> {
    p.require(Permission::FinanceManage)?;
    let w = load(store, p, id).await?;
    if w.status != WriteOffStatus::Requested {
        return Err(AppError::InvalidState(format!(
            "a {} write-off takes no more evidence",
            w.status
        )));
    }
    if w.evidence.len() >= MAX_EVIDENCE {
        return Err(evidence_limit());
    }
    let checked =
        |e: medina_domain::sales::customers::CustomerError| AppError::field(e.field, e.message);
    let file_name = document_file_name(file_name).map_err(checked)?;
    let content_type = document_content_type(body).map_err(checked)?;
    store
        .add_evidence(
            &p.command(request_id, None),
            id,
            &NewEvidence {
                file_name,
                content_type,
                body: body.to_vec(),
            },
        )
        .await
}

pub fn evidence_limit() -> AppError {
    AppError::Precondition {
        code: "EVIDENCE_LIMIT",
        message: format!("a write-off keeps at most {MAX_EVIDENCE} files"),
    }
}

/// A piece of evidence with its bytes. Requires a finance reader.
pub async fn evidence<S: WriteOffStore>(
    store: &S,
    p: &Principal,
    id: Uuid,
    evidence: Uuid,
) -> AppResult<(Evidence, Vec<u8>)> {
    require_reader(p)?;
    store
        .evidence_content(p.organization_id(), id, evidence)
        .await?
        .ok_or(AppError::NotFound("evidence"))
}

pub async fn get<S: WriteOffStore>(store: &S, p: &Principal, id: Uuid) -> AppResult<WriteOff> {
    require_reader(p)?;
    load(store, p, id).await
}

pub async fn list<S: WriteOffStore>(
    store: &S,
    p: &Principal,
    filter: &WriteOffFilter,
    page: Page,
) -> AppResult<Paged<WriteOff>> {
    require_reader(p)?;
    store
        .list_write_offs(p.organization_id(), filter, page)
        .await
}
