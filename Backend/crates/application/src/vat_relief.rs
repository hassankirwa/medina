//! VAT bad-debt relief on posted write-offs (finance gaps G4; VAT Act 2013 s.31).
//!
//! - With the credit control setting `write_off_vat = claim_relief`, finance (`finance.manage`)
//!   asks for relief of the VAT in what a posted write-off wrote off, on one ground: every
//!   invoice is older than `relief_years` (`RELIEF_NOT_DUE` otherwise), or the customer is
//!   insolvent (a note, and evidence on the write-off: `RELIEF_EVIDENCE_REQUIRED`). The two
//!   grounds are alternatives (accountant to confirm). One live claim per write-off.
//! - The director (`finance.approve`, never the requester: `SELF_APPROVAL`) approves, posting
//!   Dr 2215 VAT bad-debt relief / Cr 6100 Bad debts in the Adjustments journal; or rejects
//!   with a comment. The requester (or finance) withdraws it while it waits.
//! - Finance records KRA's answer: refunded (Dr the money journal's account / Cr 2215, in that
//!   journal) or refused (the relief entry is reversed, with a reason).
//! - A write-off with a live claim is never reversed (`VAT_RELIEF_LIVE`).

use std::collections::BTreeMap;

use medina_domain::finance::credit_control::WriteOffVat;
use medina_domain::finance::entry::{EntryDraft, Source};
use medina_domain::finance::money::Money;
use medina_domain::finance::vat_relief::{
    self, ReliefGround, VatReliefStatus, age_cutoff, vat_share,
};
use medina_domain::finance::write_off::WriteOffStatus;
use medina_domain::identity::Permission;
use medina_domain::shared::ids::{FinanceJournalId, OrganizationId};
use time::Date;
use uuid::Uuid;

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult};
use crate::finance_settings::effective_credit_control;
use crate::identity::Principal;
use crate::opening_invoices::{ADJUSTMENTS_JOURNAL, today};
use crate::ports::customer_payments::CustomerPaymentStore;
use crate::ports::finance::FinanceStore;
use crate::ports::settings::SettingsStore;
use crate::ports::vat_relief::{
    NewVatRelief, VatRelief, VatReliefLine, VatReliefStep, VatReliefStore,
};
use crate::ports::write_offs::{WriteOff, WriteOffStore};
use crate::write_offs::BAD_DEBTS_ACCOUNT;

pub const VAT_RELIEF_ACCOUNT: &str = "2215";

/// What finance asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReliefInput {
    pub ground: String,
    pub note: Option<String>,
}

/// What a step asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReliefAction {
    Approve,
    Reject,
    Withdraw,
    Refund {
        journal: Option<FinanceJournalId>,
        date: Option<Date>,
    },
    Refuse {
        date: Option<Date>,
    },
}

pub fn live_claim() -> AppError {
    AppError::Precondition {
        code: "VAT_RELIEF_LIVE",
        message: "the write-off has a live VAT relief claim: finish it first".into(),
    }
}

/// Refuses a write-off's reversal while a claim on it is live.
pub fn check_reversible(w: &WriteOff) -> AppResult<()> {
    if w.relief.iter().any(|r| r.status.is_live()) {
        return Err(live_claim());
    }
    Ok(())
}

async fn write_off<S: WriteOffStore>(store: &S, p: &Principal, id: Uuid) -> AppResult<WriteOff> {
    store
        .get_write_off(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("write-off"))
}

/// Asks for relief on a posted write-off. Requires `finance.manage` and an `Idempotency-Key`.
pub async fn request<S: VatReliefStore + WriteOffStore + SettingsStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    write_off_id: Uuid,
    input: &ReliefInput,
) -> AppResult<VatRelief> {
    p.require(Permission::FinanceManage)?;
    let meta = p.command(request_id, Some(idempotency));
    if let Some(done) = store.replayed_relief(&meta).await? {
        return Ok(done);
    }
    let org = p.organization_id();
    let ground: ReliefGround = input
        .ground
        .trim()
        .parse()
        .map_err(|_| AppError::field("ground", "is age or insolvency"))?;
    let note =
        vat_relief::note(ground, input.note.as_deref()).map_err(|m| AppError::field("note", m))?;
    let settings = effective_credit_control(store, org).await?;
    if settings
        .as_ref()
        .is_none_or(|s| s.write_off_vat != WriteOffVat::ClaimRelief)
    {
        return Err(AppError::Precondition {
            code: "VAT_RELIEF_OFF",
            message: "the credit control setting does not claim VAT relief on write-offs".into(),
        });
    }
    let years = settings
        .map(|s| s.relief_years)
        .unwrap_or(vat_relief::DEFAULT_RELIEF_YEARS);
    let w = write_off(store, p, write_off_id).await?;
    if w.status != WriteOffStatus::Posted {
        return Err(AppError::InvalidState(format!(
            "a {} write-off has no VAT to relieve",
            w.status
        )));
    }
    if w.relief.iter().any(|r| r.status.is_live()) {
        return Err(live_claim());
    }
    let basis = store.relief_basis(org, write_off_id).await?;
    let lines: Vec<VatReliefLine> = basis
        .into_iter()
        .map(|b| VatReliefLine {
            vat: vat_share(b.invoice_gross, b.invoice_vat, b.written_off),
            basis: b,
        })
        .collect();
    let amount = lines
        .iter()
        .try_fold(Money::ZERO, |t, l| t.checked_add(l.vat))
        .ok_or_else(|| AppError::internal("relief total overflow"))?;
    if amount.is_zero() {
        return Err(AppError::Precondition {
            code: "NO_VAT_TO_RELIEVE",
            message: "the invoices written off carry no VAT".into(),
        });
    }
    match ground {
        ReliefGround::Age => {
            // Only lines that carry VAT need to be old enough: a recent opening balance written
            // off with an old invoice does not hold the old invoice's relief back.
            let cutoff = age_cutoff(today(), years);
            if let Some(b) = lines
                .iter()
                .filter(|l| !l.vat.is_zero())
                .map(|l| &l.basis)
                .find(|b| b.invoice_date > cutoff)
            {
                return Err(AppError::Precondition {
                    code: "RELIEF_NOT_DUE",
                    message: format!(
                        "{} is dated {}: relief on age needs invoices older than {years} years \
                         (on or before {cutoff})",
                        b.document, b.invoice_date
                    ),
                });
            }
        }
        ReliefGround::Insolvency => {
            if w.evidence.is_empty() {
                return Err(AppError::Precondition {
                    code: "RELIEF_EVIDENCE_REQUIRED",
                    message: "add the evidence of insolvency to the write-off first".into(),
                });
            }
        }
    }
    store
        .create_relief(
            &meta,
            &NewVatRelief {
                id: Uuid::now_v7(),
                write_off_id,
                ground,
                note,
                amount,
                lines,
            },
        )
        .await
}

async fn chart<S: FinanceStore>(
    store: &S,
    org: OrganizationId,
) -> AppResult<BTreeMap<String, medina_domain::shared::ids::FinanceAccountId>> {
    Ok(store
        .list_accounts(org)
        .await?
        .into_iter()
        .filter(|a| a.active)
        .map(|a| (a.code, a.id))
        .collect())
}

fn missing(what: &str) -> AppError {
    AppError::Precondition {
        code: "VAT_RELIEF_ACCOUNTS",
        message: format!("{what} is missing from the chart"),
    }
}

fn checked(entry: EntryDraft) -> AppResult<EntryDraft> {
    entry.validate().map_err(|e| AppError::Precondition {
        code: "ENTRY_RULES",
        message: e.to_string(),
    })?;
    Ok(entry)
}

/// The relief entry: Dr 2215 / Cr 6100 in the Adjustments journal, today.
async fn relief_entry<S: FinanceStore>(
    store: &S,
    org: OrganizationId,
    w: &WriteOff,
    r: &VatRelief,
) -> AppResult<EntryDraft> {
    let accounts = chart(store, org).await?;
    let account = |c: &str| accounts.get(c).copied().ok_or_else(|| missing(c));
    let journal = store
        .list_journals(org)
        .await?
        .into_iter()
        .find(|j| j.code == ADJUSTMENTS_JOURNAL && j.active)
        .map(|j| j.id)
        .ok_or_else(|| missing("the adjustments journal"))?;
    let text = format!(
        "VAT bad-debt relief on {}: {}",
        w.code.as_deref().unwrap_or("the write-off"),
        w.customer_name
    );
    checked(EntryDraft {
        branch: w.branch_id,
        journal,
        date: today(),
        source: Source {
            kind: "vat_relief".into(),
            id: r.id,
        },
        description: Some(text.clone()),
        approved_by: None,
        lines: vat_relief::relief_lines(
            account(VAT_RELIEF_ACCOUNT)?,
            account(BAD_DEBTS_ACCOUNT)?,
            r.amount,
            &text,
        ),
    })
}

/// The refund entry: Dr the money journal's account / Cr 2215, in that journal.
async fn refund_entry<S: FinanceStore + CustomerPaymentStore>(
    store: &S,
    org: OrganizationId,
    w: &WriteOff,
    r: &VatRelief,
    journal: Option<FinanceJournalId>,
    date: Date,
) -> AppResult<EntryDraft> {
    let accounts = chart(store, org).await?;
    let relief = accounts
        .get(VAT_RELIEF_ACCOUNT)
        .copied()
        .ok_or_else(|| missing(VAT_RELIEF_ACCOUNT))?;
    let journals = store.money_journals(org).await?;
    let fits = |j: &&crate::ports::payment_runs::PaymentJournal| {
        j.active && j.account_id.is_some() && matches!(j.kind.as_str(), "bank" | "mpesa")
    };
    let j = match journal {
        Some(id) => journals
            .iter()
            .filter(fits)
            .find(|j| j.id == id)
            .ok_or_else(|| {
                AppError::field("journal_id", "is not an active bank or M-Pesa journal")
            })?,
        None => journals
            .iter()
            .filter(fits)
            .find(|j| j.kind == "bank")
            .ok_or_else(|| missing("an active bank journal"))?,
    };
    let text = format!(
        "KRA refund of VAT bad-debt relief{}: {}",
        r.code
            .as_deref()
            .map(|c| format!(" {c}"))
            .unwrap_or_default(),
        w.customer_name
    );
    checked(EntryDraft {
        branch: w.branch_id,
        journal: j.id,
        date,
        source: Source {
            kind: "vat_relief_refund".into(),
            id: r.id,
        },
        description: Some(text.clone()),
        approved_by: None,
        lines: vat_relief::refund_lines(
            j.account_id
                .ok_or_else(|| AppError::internal("journal without account"))?,
            relief,
            r.amount,
            &text,
        ),
    })
}

fn text_of<'a>(field: &str, raw: Option<&'a str>, max: usize) -> AppResult<Option<&'a str>> {
    let t = raw.map(str::trim).filter(|t| !t.is_empty());
    if t.is_some_and(|t| t.chars().count() > max) {
        return Err(AppError::field(field, format!("at most {max} characters")));
    }
    Ok(t)
}

fn not_after_today(date: Option<Date>) -> AppResult<Date> {
    let d = date.unwrap_or_else(today);
    if d > today() {
        return Err(AppError::field("date", "is in the future"));
    }
    Ok(d)
}

/// Moves a claim on: approve, reject, withdraw, refunded, refused.
#[allow(clippy::too_many_arguments)]
pub async fn step<S: VatReliefStore + WriteOffStore + FinanceStore + CustomerPaymentStore>(
    store: &S,
    p: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    action: ReliefAction,
    comment: Option<&str>,
) -> AppResult<VatRelief> {
    let org = p.organization_id();
    let r = get(store, p, id).await?;
    let meta = p.command(request_id, Some(idempotency));
    let step = match &action {
        ReliefAction::Approve | ReliefAction::Reject => {
            p.require(Permission::FinanceApprove)?;
            if p.user_id == r.requested_by {
                return Err(AppError::SelfApproval);
            }
            let comment = text_of("comment", comment, 1000)?;
            if action == ReliefAction::Reject {
                let comment =
                    comment.ok_or_else(|| AppError::field("comment", "is required: say why"))?;
                return store
                    .step_relief(
                        &meta,
                        id,
                        expected_version,
                        VatReliefStep::Reject { comment },
                    )
                    .await;
            }
            let entry = if r.status == VatReliefStatus::Requested {
                let w = write_off(store, p, r.write_off_id).await?;
                Some(relief_entry(store, org, &w, &r).await?)
            } else {
                None
            };
            return store
                .step_relief(
                    &meta,
                    id,
                    expected_version,
                    VatReliefStep::Approve {
                        entry: entry.as_ref(),
                        comment,
                    },
                )
                .await;
        }
        ReliefAction::Withdraw => {
            if p.user_id != r.requested_by {
                p.require(Permission::FinanceManage)?;
            }
            VatReliefStep::Withdraw {
                comment: text_of("comment", comment, 1000)?,
            }
        }
        ReliefAction::Refund { journal, date } => {
            p.require(Permission::FinanceManage)?;
            let date = not_after_today(*date)?;
            let entry = if r.status == VatReliefStatus::Claimed {
                let w = write_off(store, p, r.write_off_id).await?;
                Some(refund_entry(store, org, &w, &r, *journal, date).await?)
            } else {
                None
            };
            return store
                .step_relief(
                    &meta,
                    id,
                    expected_version,
                    VatReliefStep::Refund {
                        entry: entry.as_ref(),
                        note: text_of("comment", comment, 500)?,
                    },
                )
                .await;
        }
        ReliefAction::Refuse { date } => {
            p.require(Permission::FinanceManage)?;
            let note = text_of("comment", comment, 500)?
                .ok_or_else(|| AppError::field("comment", "is required: what KRA said"))?;
            return store
                .step_relief(
                    &meta,
                    id,
                    expected_version,
                    VatReliefStep::Refuse {
                        date: not_after_today(*date)?,
                        note,
                    },
                )
                .await;
        }
    };
    store.step_relief(&meta, id, expected_version, step).await
}

/// A claim. Requires a finance reader.
pub async fn get<S: VatReliefStore>(store: &S, p: &Principal, id: Uuid) -> AppResult<VatRelief> {
    p.require(Permission::FinanceRead)
        .or_else(|_| p.require(Permission::FinanceManage))
        .or_else(|_| p.require(Permission::FinanceApprove))?;
    store
        .get_relief(p.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("VAT relief claim"))
}
