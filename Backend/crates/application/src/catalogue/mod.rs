//! Catalogue use cases: drafts, review and reads (increment 2a, ADR 0009).
//!
//! Permissions: `catalogue.read` to read, `catalogue.draft` to create, edit and submit,
//! `catalogue.approve` to approve, reject, deactivate and resolve duplicate flags. Holding
//! both draft and approve is not enough to approve your own work: the store re-checks the
//! makers inside the transaction through [`decide_review`].

mod input;

pub use input::*;

use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, MAX_COMMENT_CHARS, ReviewAction,
    ReviewOutcome, review,
};
use medina_domain::catalogue::naming::catalogue_text;
use medina_domain::identity::{Access, Permission};
use medina_domain::shared::ids::DuplicateFlagId;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::catalogue::{
    CatalogueRecord, CatalogueStore, DuplicateFlag, RecordRef, ReviewContext, ReviewRequest,
};

/// Operational users see approved records only; people who draft or review see every
/// status, since they work on records before they are approved.
pub fn visible_statuses(access: &Access) -> &'static [CatalogueStatus] {
    if access.has(Permission::CatalogueDraft) || access.has(Permission::CatalogueApprove) {
        CatalogueStatus::ALL
    } else {
        &[CatalogueStatus::Approved]
    }
}

/// Submitting is the maker's step; every other step is the checker's.
pub fn review_permission(action: ReviewAction) -> Permission {
    match action {
        ReviewAction::Submit => Permission::CatalogueDraft,
        ReviewAction::Approve | ReviewAction::Reject | ReviewAction::Deactivate => {
            Permission::CatalogueApprove
        }
    }
}

/// Edits replace a draft only. Approved identity is never rewritten (a new record is drafted
/// instead), and records under review are frozen until approved or sent back.
pub fn ensure_draft(status: CatalogueStatus) -> AppResult<()> {
    if status == CatalogueStatus::Draft {
        Ok(())
    } else {
        Err(AppError::InvalidState(format!(
            "only a draft can be edited; this record is {status}"
        )))
    }
}

/// Decides a review step from state the store read under lock. Order: lifecycle and
/// four-eyes first (domain), then what approval additionally needs.
pub fn decide_review(context: &ReviewContext, request: &ReviewRequest) -> AppResult<ReviewOutcome> {
    let outcome = review(
        context.status,
        request.action,
        request.actor,
        &context.makers,
        request.comment.as_deref(),
    )?;
    if request.action != ReviewAction::Approve {
        return Ok(outcome);
    }
    let incomplete = |message: String| AppError::Precondition {
        code: "INCOMPLETE_RECORD",
        message,
    };
    if let Some(part) = context.missing.first() {
        return Err(incomplete(format!("{part} is missing")));
    }
    if let Some(parent) = context.unapproved_parents.first() {
        return Err(incomplete(format!("the {parent} must be approved first")));
    }
    if context.blocking_duplicate_flags > 0 {
        return Err(AppError::Precondition {
            code: "DUPLICATE_UNRESOLVED",
            message: format!(
                "{} possible duplicate flag(s) must be resolved as not a duplicate first",
                context.blocking_duplicate_flags
            ),
        });
    }
    Ok(outcome)
}

pub async fn create_draft<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &CatalogueInput,
) -> AppResult<CatalogueRecord> {
    principal.require(Permission::CatalogueDraft)?;
    let draft = input.validate()?;
    store
        .create_draft(&principal.command(request_id, Some(idempotency)), &draft)
        .await
}

pub async fn update_draft<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    target: RecordRef,
    expected_version: i32,
    input: &CatalogueInput,
) -> AppResult<CatalogueRecord> {
    principal.require(Permission::CatalogueDraft)?;
    if input.entity() != target.entity() {
        // Caller bug: the route and the body disagree about the kind of record.
        return Err(AppError::internal(format!(
            "{} input sent to a {}",
            input.entity(),
            target.entity()
        )));
    }
    let draft = input.validate()?;
    store
        .update_draft(
            &principal.command(request_id, None),
            target,
            expected_version,
            &draft,
        )
        .await
}

/// Submit, approve, reject or deactivate. Reject and deactivate need a comment.
#[allow(clippy::too_many_arguments)]
pub async fn review_record<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    target: RecordRef,
    action: ReviewAction,
    comment: Option<&str>,
) -> AppResult<CatalogueRecord> {
    principal.require(review_permission(action))?;
    let request = ReviewRequest {
        actor: principal.user_id,
        action,
        comment: comment.map(str::to_owned),
    };
    store
        .review(
            &principal.command(request_id, Some(idempotency)),
            target,
            &request,
        )
        .await
}

/// Records the caller may not see are reported as not found.
pub async fn get_record<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    target: RecordRef,
) -> AppResult<CatalogueRecord> {
    principal.require(Permission::CatalogueRead)?;
    let visible = visible_statuses(&principal.access);
    match store.get(principal.organization_id(), target).await? {
        Some(record) if visible.contains(&record.state().status) => Ok(record),
        _ => Err(AppError::NotFound(target.entity().as_str())),
    }
}

/// One page of records, optionally of one status. Asking for a status the caller cannot
/// see returns an empty page, as if no such records existed.
pub async fn list_records<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    entity: CatalogueEntity,
    status: Option<CatalogueStatus>,
    page: Page,
) -> AppResult<Paged<CatalogueRecord>> {
    principal.require(Permission::CatalogueRead)?;
    let visible = visible_statuses(&principal.access);
    let statuses: Vec<CatalogueStatus> = match status {
        Some(s) if visible.contains(&s) => vec![s],
        Some(_) => {
            return Ok(Paged {
                items: Vec::new(),
                next_cursor: None,
            });
        }
        None => visible.to_vec(),
    };
    store
        .list(principal.organization_id(), entity, &statuses, page)
        .await
}

/// Duplicate flags are review work, so only people who draft or review see them.
pub async fn list_duplicate_flags<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    target: RecordRef,
) -> AppResult<Vec<DuplicateFlag>> {
    let record = get_record(store, principal, target).await?;
    if visible_statuses(&principal.access).len() == 1 {
        return Err(AppError::Forbidden(
            "duplicate flags are visible to catalogue drafters and reviewers".into(),
        ));
    }
    store
        .list_duplicate_flags(principal.organization_id(), record.record_ref())
        .await
}

pub async fn resolve_duplicate_flag<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    flag: DuplicateFlagId,
    expected_version: i32,
    resolution: DuplicateResolution,
    note: Option<&str>,
) -> AppResult<DuplicateFlag> {
    principal.require(Permission::CatalogueApprove)?;
    let note = validate_resolution(resolution, note)?;
    store
        .resolve_duplicate_flag(
            &principal.command(request_id, None),
            flag,
            expected_version,
            resolution,
            note.as_deref(),
        )
        .await
}

/// A flag is answered, not reopened; the note is optional and bounded like a comment.
fn validate_resolution(
    resolution: DuplicateResolution,
    note: Option<&str>,
) -> AppResult<Option<String>> {
    if resolution == DuplicateResolution::Open {
        return Err(AppError::field(
            "resolution",
            "must be not_duplicate or duplicate",
        ));
    }
    Ok(note
        .map(|n| catalogue_text("note", n, MAX_COMMENT_CHARS))
        .transpose()?)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use medina_domain::identity::BranchScope;
    use medina_domain::shared::ids::UserId;

    use super::*;

    fn access(permissions: &[Permission]) -> Access {
        Access::new(
            permissions.iter().copied(),
            BranchScope::Only(BTreeSet::new()),
        )
    }

    fn context(status: CatalogueStatus, makers: Vec<UserId>) -> ReviewContext {
        ReviewContext {
            status,
            makers,
            unapproved_parents: Vec::new(),
            blocking_duplicate_flags: 0,
            missing: Vec::new(),
        }
    }

    fn approve(actor: UserId) -> ReviewRequest {
        ReviewRequest {
            actor,
            action: ReviewAction::Approve,
            comment: None,
        }
    }

    fn code(result: AppResult<ReviewOutcome>) -> &'static str {
        match result {
            Err(AppError::Precondition { code, .. }) => code,
            other => panic!("expected a precondition error, got {other:?}"),
        }
    }

    #[test]
    fn operational_users_see_approved_records_only() {
        assert_eq!(
            visible_statuses(&access(&[Permission::CatalogueRead])),
            &[CatalogueStatus::Approved]
        );
        for maker_or_checker in [Permission::CatalogueDraft, Permission::CatalogueApprove] {
            assert_eq!(
                visible_statuses(&access(&[Permission::CatalogueRead, maker_or_checker])),
                CatalogueStatus::ALL
            );
        }
    }

    #[test]
    fn makers_submit_and_checkers_decide() {
        assert_eq!(
            review_permission(ReviewAction::Submit),
            Permission::CatalogueDraft
        );
        for action in [
            ReviewAction::Approve,
            ReviewAction::Reject,
            ReviewAction::Deactivate,
        ] {
            assert_eq!(review_permission(action), Permission::CatalogueApprove);
        }
    }

    #[test]
    fn only_drafts_are_edited() {
        assert!(ensure_draft(CatalogueStatus::Draft).is_ok());
        for status in [
            CatalogueStatus::InReview,
            CatalogueStatus::Approved,
            CatalogueStatus::Inactive,
        ] {
            assert!(matches!(
                ensure_draft(status),
                Err(AppError::InvalidState(_))
            ));
        }
    }

    #[test]
    fn approval_is_four_eyes() {
        let maker = UserId::new();
        let checker = UserId::new();
        let ctx = context(CatalogueStatus::InReview, vec![maker]);
        assert_eq!(
            decide_review(&ctx, &approve(maker)),
            Err(AppError::SelfApproval)
        );
        let outcome = decide_review(&ctx, &approve(checker)).unwrap();
        assert_eq!(outcome.status, CatalogueStatus::Approved);
        // Without makers the store would let anyone approve; that is a bug, not a pass.
        let unknown = context(CatalogueStatus::InReview, Vec::new());
        assert!(matches!(
            decide_review(&unknown, &approve(checker)),
            Err(AppError::Internal(_))
        ));
    }

    #[test]
    fn approval_needs_a_complete_record_with_approved_parents() {
        let checker = UserId::new();
        let mut ctx = context(CatalogueStatus::InReview, vec![UserId::new()]);
        ctx.missing = vec!["ingredients"];
        assert_eq!(
            code(decide_review(&ctx, &approve(checker))),
            "INCOMPLETE_RECORD"
        );

        ctx.missing.clear();
        ctx.unapproved_parents = vec![CatalogueEntity::Manufacturer];
        match decide_review(&ctx, &approve(checker)) {
            Err(AppError::Precondition { code, message }) => {
                assert_eq!(code, "INCOMPLETE_RECORD");
                assert_eq!(message, "the manufacturer must be approved first");
            }
            other => panic!("expected a precondition error, got {other:?}"),
        }

        ctx.unapproved_parents.clear();
        ctx.blocking_duplicate_flags = 2;
        assert_eq!(
            code(decide_review(&ctx, &approve(checker))),
            "DUPLICATE_UNRESOLVED"
        );
    }

    #[test]
    fn approval_checks_do_not_block_other_steps() {
        // An incomplete or flagged record can still be sent back to its maker.
        let mut ctx = context(CatalogueStatus::InReview, vec![UserId::new()]);
        ctx.missing = vec!["ingredients"];
        ctx.blocking_duplicate_flags = 1;
        let reject = ReviewRequest {
            actor: UserId::new(),
            action: ReviewAction::Reject,
            comment: Some("duplicate of SKU-000042".into()),
        };
        assert_eq!(
            decide_review(&ctx, &reject).unwrap().status,
            CatalogueStatus::Draft
        );
        let silent = ReviewRequest {
            comment: None,
            ..reject
        };
        assert!(matches!(
            decide_review(&ctx, &silent),
            Err(AppError::Validation(_))
        ));
    }

    #[test]
    fn transitions_are_checked_before_approval_rules() {
        let mut ctx = context(CatalogueStatus::Draft, vec![UserId::new()]);
        ctx.blocking_duplicate_flags = 1;
        assert!(matches!(
            decide_review(&ctx, &approve(UserId::new())),
            Err(AppError::InvalidState(_))
        ));
    }

    #[test]
    fn duplicate_flags_are_answered_not_reopened() {
        assert!(validate_resolution(DuplicateResolution::Open, None).is_err());
        assert_eq!(
            validate_resolution(DuplicateResolution::NotDuplicate, Some("  different pack ")),
            Ok(Some("different pack".into()))
        );
        assert!(validate_resolution(DuplicateResolution::Duplicate, Some(" ")).is_err());
    }
}
