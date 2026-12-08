//! Finance sub-ledger use cases (plan `finance`, phase 1): post, reverse, match, unmatch.
//!
//! Every write needs `finance.manage`; reading an entry needs `finance.read`. Entries are
//! checked here first (balanced, two lines, whole cents) for a clear message, and again by the
//! database at commit for any writer.

use medina_domain::finance::entry::{EntryDraft, EntryError};
use medina_domain::identity::Permission;
use medina_domain::shared::ids::{FinanceEntryId, FinanceMatchId};
use time::Date;

use crate::context::IdempotencyKey;
use crate::context::{Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::finance::{
    AccountRow, EntryFilter, EntrySummary, FinanceStore, JournalRow, MatchRecord, NewMatch,
    PostedEntry,
};

const MAX_REASON: usize = 500;

fn entry_error(e: &EntryError) -> AppError {
    AppError::Precondition {
        code: "ENTRY_RULES",
        message: e.to_string(),
    }
}

fn reason(text: &str) -> AppResult<&str> {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > MAX_REASON {
        return Err(AppError::field(
            "reason",
            "is required, at most 500 characters",
        ));
    }
    Ok(t)
}

/// Posts an entry. Requires `finance.manage`. The poster cannot also be its approver.
pub async fn post_entry<S: FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    entry: &EntryDraft,
) -> AppResult<PostedEntry> {
    principal.require(Permission::FinanceManage)?;
    entry.validate().map_err(|e| entry_error(&e))?;
    if entry.approved_by == Some(principal.user_id) {
        return Err(AppError::SelfApproval);
    }
    store
        .post_entry(&principal.command(request_id, Some(idempotency)), entry)
        .await
}

/// Reverses a posted entry with a reason. Requires `finance.manage`.
pub async fn reverse_entry<S: FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    entry: FinanceEntryId,
    date: Date,
    why: &str,
) -> AppResult<PostedEntry> {
    principal.require(Permission::FinanceManage)?;
    let why = reason(why)?;
    store
        .reverse_entry(
            &principal.command(request_id, Some(idempotency)),
            entry,
            date,
            why,
        )
        .await
}

/// Matches a debit line with a credit line. Requires `finance.manage`.
pub async fn match_lines<S: FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    new: &NewMatch,
) -> AppResult<MatchRecord> {
    principal.require(Permission::FinanceManage)?;
    if new.amount.is_zero() {
        return Err(AppError::field("amount", "must be greater than zero"));
    }
    store
        .match_lines(&principal.command(request_id, Some(idempotency)), new)
        .await
}

/// Undoes a match with a reason. Requires `finance.manage`.
pub async fn unmatch<S: FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: FinanceMatchId,
    why: &str,
) -> AppResult<MatchRecord> {
    principal.require(Permission::FinanceManage)?;
    let why = reason(why)?;
    store
        .unmatch(&principal.command(request_id, Some(idempotency)), id, why)
        .await
}

fn require_reader(principal: &Principal) -> AppResult<()> {
    principal
        .require(Permission::FinanceRead)
        .or_else(|_| principal.require(Permission::FinanceManage))
}

/// The chart of accounts, by code. Requires `finance.read` (or `finance.manage`).
pub async fn list_accounts<S: FinanceStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<AccountRow>> {
    require_reader(principal)?;
    store.list_accounts(principal.organization_id()).await
}

/// The journals, by code. Requires `finance.read` (or `finance.manage`).
pub async fn list_journals<S: FinanceStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<JournalRow>> {
    require_reader(principal)?;
    store.list_journals(principal.organization_id()).await
}

/// Journal entries, newest first. Requires `finance.read` (or `finance.manage`).
pub async fn list_entries<S: FinanceStore>(
    store: &S,
    principal: &Principal,
    filter: &EntryFilter,
    page: Page,
) -> AppResult<Paged<EntrySummary>> {
    require_reader(principal)?;
    if let Some(q) = &filter.search
        && q.chars().count() > 100
    {
        return Err(AppError::field("q", "is at most 100 characters"));
    }
    store
        .list_entries(principal.organization_id(), filter, page)
        .await
}

/// One posted entry. Requires `finance.read` (or `finance.manage`).
pub async fn get_entry<S: FinanceStore>(
    store: &S,
    principal: &Principal,
    id: FinanceEntryId,
) -> AppResult<PostedEntry> {
    require_reader(principal)?;
    store
        .get_entry(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("journal entry"))
}
