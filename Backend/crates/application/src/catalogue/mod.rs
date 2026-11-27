//! Catalogue use cases: drafts, review and reads (increment 2a, ADR 0009), and packaging
//! units, barcodes and aliases as records of the same kind (increment 2b, ADR 0010).
//!
//! Permissions: `catalogue.read` to read, `catalogue.draft` to create, edit and submit,
//! `catalogue.approve` to approve, reject, deactivate and resolve duplicate flags. Holding
//! both draft and approve is not enough to approve your own work: the store re-checks the
//! makers inside the transaction through [`decide_review`].

mod input;
mod packaging;
pub mod search;

pub use input::*;
pub use packaging::*;

use medina_domain::catalogue::lifecycle::{
    CatalogueEntity, CatalogueStatus, DuplicateResolution, MAX_COMMENT_CHARS, ReviewAction,
    ReviewOutcome, review,
};
use medina_domain::catalogue::naming::catalogue_text;
use medina_domain::identity::{Access, Permission};
use medina_domain::shared::ids::{DuplicateFlagId, UserId};
use uuid::Uuid;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::catalogue::{
    CatalogueRecord, CatalogueStore, DuplicateFlag, FlagResolution, RecordRef, ReviewContext,
    ReviewRequest,
};

/// People who draft or review work on records before they are approved.
pub fn works_on_drafts(access: &Access) -> bool {
    access.has(Permission::CatalogueDraft) || access.has(Permission::CatalogueApprove)
}

/// Operational users see approved records only; drafters and reviewers see every status.
pub fn visible_statuses(access: &Access) -> &'static [CatalogueStatus] {
    if works_on_drafts(access) {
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

/// Clearing a flag as `not_duplicate` is a checker's call on the flagged record, so its
/// makers cannot do it (else a steward could draft a copy and silence the flag). Confirming
/// a duplicate only blocks the record, so anyone with the permission may do that.
///
/// An answer is final: flipping `duplicate` to `not_duplicate` would unblock a confirmed copy
/// on one person's say. A wrong `duplicate` is undone by drafting the record again, which
/// raises a fresh flag for a checker to answer.
pub fn decide_resolution(
    current: DuplicateResolution,
    makers: &[UserId],
    resolution: &FlagResolution,
) -> AppResult<()> {
    if current != DuplicateResolution::Open {
        return Err(AppError::InvalidState(format!(
            "this duplicate flag was already answered `{current}`"
        )));
    }
    match resolution.resolution {
        DuplicateResolution::NotDuplicate if makers.is_empty() => Err(AppError::internal(
            "duplicate flag resolution needs the flagged record's makers",
        )),
        DuplicateResolution::NotDuplicate if makers.contains(&resolution.actor) => {
            Err(AppError::SelfApproval)
        }
        _ => Ok(()),
    }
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

/// One page of records, optionally of one status, one parent (see
/// [`accepts_parent_filter`]) and matching typed text (see [`list_text`]). Asking for a
/// status the caller cannot see returns an empty page, as if no such records existed.
pub async fn list_records<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    entity: CatalogueEntity,
    status: Option<CatalogueStatus>,
    parent: Option<Uuid>,
    text: Option<&str>,
    page: Page,
) -> AppResult<Paged<CatalogueRecord>> {
    principal.require(Permission::CatalogueRead)?;
    let text = list_text(text)?;
    if parent.is_some() && !accepts_parent_filter(entity) {
        return Err(AppError::field(
            "parent_id",
            "filters SKUs by product, units and barcodes by SKU, and aliases by owner",
        ));
    }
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
        .list(
            principal.organization_id(),
            entity,
            &statuses,
            parent,
            text,
            page,
        )
        .await
}

/// The text filter of a list, as typed into a record picker. Blank means no filter. The
/// store matches it word by word from the start of a word of the record's name, after
/// both are put in search form (lower case, punctuation as spaces), so it needs at least
/// one letter or digit.
pub fn list_text(text: Option<&str>) -> AppResult<Option<&str>> {
    let Some(text) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > 100 {
        return Err(AppError::field("q", "at most 100 characters"));
    }
    if !text.chars().any(char::is_alphanumeric) {
        return Err(AppError::field("q", "type at least one letter or digit"));
    }
    Ok(Some(text))
}

/// Duplicate flags are review work, so only people who draft or review see them.
pub async fn list_duplicate_flags<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    target: RecordRef,
) -> AppResult<Vec<DuplicateFlag>> {
    if !works_on_drafts(&principal.access) {
        return Err(AppError::Forbidden(
            "duplicate flags are visible to catalogue drafters and reviewers".into(),
        ));
    }
    let record = get_record(store, principal, target).await?;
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
    let resolution = FlagResolution {
        actor: principal.user_id,
        resolution,
        note: validate_resolution(resolution, note)?,
    };
    store
        .resolve_duplicate_flag(
            &principal.command(request_id, None),
            flag,
            expected_version,
            &resolution,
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
    fn makers_cannot_clear_their_own_duplicate_flag() {
        let (maker, open) = (UserId::new(), DuplicateResolution::Open);
        let answer = |actor, resolution| FlagResolution {
            actor,
            resolution,
            note: None,
        };
        assert_eq!(
            decide_resolution(
                open,
                &[maker],
                &answer(maker, DuplicateResolution::NotDuplicate)
            ),
            Err(AppError::SelfApproval)
        );
        // Admitting it is a duplicate only blocks the maker's own record.
        assert!(
            decide_resolution(
                open,
                &[maker],
                &answer(maker, DuplicateResolution::Duplicate)
            )
            .is_ok()
        );
        let checker = UserId::new();
        assert!(
            decide_resolution(
                open,
                &[maker],
                &answer(checker, DuplicateResolution::NotDuplicate)
            )
            .is_ok()
        );
        assert!(matches!(
            decide_resolution(
                open,
                &[],
                &answer(checker, DuplicateResolution::NotDuplicate)
            ),
            Err(AppError::Internal(_))
        ));
    }

    #[test]
    fn an_answered_flag_cannot_be_answered_again() {
        let answer = FlagResolution {
            actor: UserId::new(),
            resolution: DuplicateResolution::NotDuplicate,
            note: None,
        };
        for answered in [
            DuplicateResolution::Duplicate,
            DuplicateResolution::NotDuplicate,
        ] {
            assert!(matches!(
                decide_resolution(answered, &[UserId::new()], &answer),
                Err(AppError::InvalidState(_))
            ));
        }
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

    // Use cases against a fake store: permission and visibility checks only. Transactions,
    // locks and constraints are tested against real Postgres in 2a.6 and 2a.8.
    mod use_cases {
        use std::sync::Mutex;

        use medina_domain::catalogue::packaging::UnitCode;
        use medina_domain::shared::ids::{BrandId, IngredientId, OrganizationId, SkuId};
        use time::OffsetDateTime;

        use super::*;
        use crate::context::CommandMeta;
        use crate::ports::catalogue::{ApprovedUnit, CatalogueDraft, Ingredient, RecordState};

        /// Holds one record and remembers the statuses `list` was asked for.
        struct FakeStore {
            record: Option<CatalogueRecord>,
            listed: Mutex<Option<Vec<CatalogueStatus>>>,
        }

        fn unused<T>() -> AppResult<T> {
            Err(AppError::internal("store reached"))
        }

        impl CatalogueStore for FakeStore {
            async fn create_draft(
                &self,
                _: &CommandMeta,
                _: &CatalogueDraft,
            ) -> AppResult<CatalogueRecord> {
                unused()
            }
            async fn update_draft(
                &self,
                _: &CommandMeta,
                _: RecordRef,
                _: i32,
                _: &CatalogueDraft,
            ) -> AppResult<CatalogueRecord> {
                unused()
            }
            async fn review(
                &self,
                _: &CommandMeta,
                _: RecordRef,
                _: &ReviewRequest,
            ) -> AppResult<CatalogueRecord> {
                unused()
            }
            async fn get(
                &self,
                _: OrganizationId,
                _: RecordRef,
            ) -> AppResult<Option<CatalogueRecord>> {
                Ok(self.record.clone())
            }
            async fn list(
                &self,
                _: OrganizationId,
                _: CatalogueEntity,
                statuses: &[CatalogueStatus],
                _: Option<Uuid>,
                _: Option<&str>,
                _: Page,
            ) -> AppResult<Paged<CatalogueRecord>> {
                *self.listed.lock().expect("lock") = Some(statuses.to_vec());
                Ok(Paged {
                    items: Vec::new(),
                    next_cursor: None,
                })
            }
            async fn approved_unit(
                &self,
                _: OrganizationId,
                _: SkuId,
                _: &UnitCode,
            ) -> AppResult<Option<ApprovedUnit>> {
                Ok(None)
            }
            async fn list_duplicate_flags(
                &self,
                _: OrganizationId,
                _: RecordRef,
            ) -> AppResult<Vec<DuplicateFlag>> {
                Ok(Vec::new())
            }
            async fn resolve_duplicate_flag(
                &self,
                _: &CommandMeta,
                _: DuplicateFlagId,
                _: i32,
                _: &FlagResolution,
            ) -> AppResult<DuplicateFlag> {
                unused()
            }
        }

        fn store_with(status: CatalogueStatus) -> (FakeStore, RecordRef) {
            let id = IngredientId::new();
            let user = UserId::new();
            let record = CatalogueRecord::Ingredient(Ingredient {
                id,
                name: "Amoxicillin".into(),
                state: RecordState {
                    status,
                    version: 1,
                    created_by: user,
                    created_at: OffsetDateTime::UNIX_EPOCH,
                    updated_by: user,
                    updated_at: OffsetDateTime::UNIX_EPOCH,
                    submitted_by: None,
                    submitted_at: None,
                    approved_by: None,
                    approved_at: None,
                },
            });
            let store = FakeStore {
                record: Some(record),
                listed: Mutex::new(None),
            };
            (store, RecordRef::Ingredient(id))
        }

        fn reader() -> Principal {
            Principal::for_tests(access(&[Permission::CatalogueRead]))
        }

        fn steward() -> Principal {
            Principal::for_tests(access(&[
                Permission::CatalogueRead,
                Permission::CatalogueDraft,
                Permission::CatalogueApprove,
            ]))
        }

        fn key() -> IdempotencyKey {
            IdempotencyKey {
                key: "k".into(),
                request_hash: "h".into(),
            }
        }

        fn ingredient() -> CatalogueInput {
            CatalogueInput::Ingredient(IngredientInput {
                name: "Amoxicillin".into(),
            })
        }

        fn denied(result: AppResult<CatalogueRecord>) -> bool {
            matches!(result, Err(AppError::Forbidden(_)))
        }

        #[tokio::test]
        async fn operational_users_cannot_draft_or_review() {
            let (store, target) = store_with(CatalogueStatus::Draft);
            let input = ingredient();
            assert!(denied(
                create_draft(&store, &reader(), None, key(), &input).await
            ));
            assert!(denied(
                update_draft(&store, &reader(), None, target, 1, &input).await
            ));
            for action in ReviewAction::ALL {
                let result =
                    review_record(&store, &reader(), None, key(), target, *action, None).await;
                assert!(denied(result), "{action}");
            }
        }

        #[tokio::test]
        async fn unapproved_records_are_hidden_from_operational_users() {
            let (store, target) = store_with(CatalogueStatus::Draft);
            assert_eq!(
                get_record(&store, &reader(), target).await,
                Err(AppError::NotFound("ingredient"))
            );
            assert!(get_record(&store, &steward(), target).await.is_ok());

            let (approved, target) = store_with(CatalogueStatus::Approved);
            assert!(get_record(&approved, &reader(), target).await.is_ok());
        }

        #[tokio::test]
        async fn listing_never_asks_for_hidden_statuses() {
            let page = Page::new(None, None).expect("default page");
            let (store, _) = store_with(CatalogueStatus::Approved);
            list_records(
                &store,
                &reader(),
                CatalogueEntity::Sku,
                None,
                None,
                None,
                page,
            )
            .await
            .expect("list");
            assert_eq!(
                store.listed.lock().expect("lock").take(),
                Some(vec![CatalogueStatus::Approved])
            );

            let drafts = list_records(
                &store,
                &reader(),
                CatalogueEntity::Sku,
                Some(CatalogueStatus::Draft),
                None,
                None,
                page,
            )
            .await
            .expect("list");
            assert!(drafts.items.is_empty());
            assert_eq!(store.listed.lock().expect("lock").take(), None);
        }

        #[tokio::test]
        async fn only_packaging_lists_take_a_parent() {
            let page = Page::new(None, None).expect("default page");
            let (store, _) = store_with(CatalogueStatus::Approved);
            let parent = Some(Uuid::now_v7());
            let refused = list_records(
                &store,
                &reader(),
                CatalogueEntity::Formulation,
                None,
                parent,
                None,
                page,
            )
            .await
            .expect_err("formulations have no parent filter");
            assert!(
                matches!(&refused, AppError::Validation(f) if f[0].field == "parent_id"),
                "{refused:?}"
            );
            assert_eq!(store.listed.lock().expect("lock").take(), None);
            list_records(
                &store,
                &reader(),
                CatalogueEntity::Barcode,
                None,
                parent,
                None,
                page,
            )
            .await
            .expect("barcodes filter by SKU");
            assert!(store.listed.lock().expect("lock").take().is_some());
            list_records(
                &store,
                &reader(),
                CatalogueEntity::Sku,
                None,
                parent,
                None,
                page,
            )
            .await
            .expect("SKUs filter by product");
            assert!(store.listed.lock().expect("lock").take().is_some());
        }

        #[test]
        fn list_text_is_trimmed_and_needs_a_letter_or_digit() {
            assert_eq!(list_text(None).expect("none"), None);
            assert_eq!(list_text(Some("   ")).expect("blank"), None);
            assert_eq!(list_text(Some("  amox ")).expect("text"), Some("amox"));
            assert_eq!(list_text(Some("5")).expect("digit"), Some("5"));
            for bad in ["-- / --", &"a".repeat(101)] {
                let err = list_text(Some(bad)).expect_err(bad);
                assert!(
                    matches!(&err, AppError::Validation(f) if f[0].field == "q"),
                    "{err:?}"
                );
            }
            assert!(
                list_text(Some(&"é".repeat(100))).is_ok(),
                "counts characters, not bytes"
            );
        }

        #[tokio::test]
        async fn conversions_need_read_access_and_an_approved_unit() {
            let (store, _) = store_with(CatalogueStatus::Approved);
            let nobody = Principal::for_tests(access(&[]));
            let sku = SkuId::new();
            assert!(matches!(
                convert_quantity(&store, &nobody, sku, "pack", "1", "sale").await,
                Err(AppError::Forbidden(_))
            ));
            assert!(matches!(
                convert_quantity(&store, &reader(), sku, "pack", "1", "sale").await,
                Err(AppError::InvalidValue {
                    code: "INVALID_UOM",
                    ..
                })
            ));
            // Input is checked before the store is asked.
            assert!(matches!(
                convert_quantity(&store, &reader(), sku, "pack", "2.5", "sale").await,
                Err(AppError::InvalidValue {
                    code: "QUANTITY_PRECISION",
                    ..
                })
            ));
            assert!(matches!(
                convert_quantity(&store, &reader(), sku, "pack", "1", "gift").await,
                Err(AppError::Validation(_))
            ));
        }

        #[tokio::test]
        async fn duplicate_flags_are_for_drafters_and_reviewers() {
            let (store, target) = store_with(CatalogueStatus::Approved);
            assert!(matches!(
                list_duplicate_flags(&store, &reader(), target).await,
                Err(AppError::Forbidden(_))
            ));
            assert!(
                list_duplicate_flags(&store, &steward(), target)
                    .await
                    .is_ok()
            );
        }

        #[tokio::test]
        async fn edits_must_match_the_record_kind() {
            let (store, _) = store_with(CatalogueStatus::Draft);
            let brand = RecordRef::Brand(BrandId::new());
            assert!(matches!(
                update_draft(&store, &steward(), None, brand, 1, &ingredient()).await,
                Err(AppError::Internal(_))
            ));
        }
    }
}
