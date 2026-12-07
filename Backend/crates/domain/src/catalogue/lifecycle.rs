//! Review lifecycle shared by every catalogue record (ADR 0009 §1–3).
//!
//! `draft → in_review → approved → inactive`; a reject sends `in_review` back to `draft`.
//! Every allowed move is listed in [`CatalogueStatus::apply`]; anything else is refused.

use crate::shared::ids::UserId;

use super::{CatalogueError, catalogue_enum};

catalogue_enum!(
    /// Where a catalogue record is in review. Only `approved` records are operational.
    CatalogueStatus, "status" {
        Draft => "draft",
        InReview => "in_review",
        Approved => "approved",
        Inactive => "inactive",
    }
);

catalogue_enum!(
    /// A review step taken on a record.
    ReviewAction, "action" {
        Submit => "submit",
        Approve => "approve",
        Reject => "reject",
        Deactivate => "deactivate",
    }
);

catalogue_enum!(
    /// Which kind of catalogue record a review row, duplicate flag or audit event is about.
    CatalogueEntity, "entity" {
        Ingredient => "ingredient",
        Manufacturer => "manufacturer",
        Brand => "brand",
        Formulation => "formulation",
        Product => "product",
        Sku => "sku",
        SkuUom => "sku_uom",
        Barcode => "barcode",
        Alias => "alias",
    }
);

catalogue_enum!(
    /// A person's answer to a possible-duplicate flag. Records are never merged (ADR 0009 §5).
    DuplicateResolution, "resolution" {
        Open => "open",
        NotDuplicate => "not_duplicate",
        Duplicate => "duplicate",
    }
);

/// Kind of field being edited: identity fields freeze at approval, descriptive ones do not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// Strength, form, route, release type, manufacturer, brand, base unit…
    Identity,
    /// Display label, notes.
    Descriptive,
}

/// Longest review comment kept, in characters.
pub const MAX_COMMENT_CHARS: usize = 2000;

impl CatalogueStatus {
    /// The status after `action`, or `InvalidTransition`.
    pub fn apply(self, action: ReviewAction) -> Result<Self, CatalogueError> {
        use CatalogueStatus::*;
        use ReviewAction::*;
        match (self, action) {
            (Draft, Submit) => Ok(InReview),
            (InReview, Approve) => Ok(Approved),
            (InReview, Reject) => Ok(Draft),
            (Approved, Deactivate) => Ok(Inactive),
            (status, action) => Err(CatalogueError::InvalidTransition { status, action }),
        }
    }

    /// Search, stock, sales and planning use approved records only.
    pub fn is_operational(self) -> bool {
        self == CatalogueStatus::Approved
    }

    /// Drafts are freely editable; approved records keep their identity (new SKU or version
    /// instead); records under review or inactive are not edited at all.
    pub fn allows_edit(self, kind: FieldKind) -> bool {
        match self {
            CatalogueStatus::Draft => true,
            CatalogueStatus::Approved => kind == FieldKind::Descriptive,
            CatalogueStatus::InReview | CatalogueStatus::Inactive => false,
        }
    }

    /// Refuses an edit the status does not allow, naming the field.
    pub fn ensure_editable(
        self,
        field: &'static str,
        kind: FieldKind,
    ) -> Result<(), CatalogueError> {
        if self.allows_edit(kind) {
            Ok(())
        } else {
            Err(CatalogueError::Locked {
                field,
                status: self,
            })
        }
    }
}

/// Validated outcome of a review step: the new status and the comment to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewOutcome {
    pub status: CatalogueStatus,
    pub comment: Option<String>,
}

/// Decides a review step.
///
/// `makers` are everyone who drafted, edited or submitted the record. The approver must not
/// be one of them: a head of branch or super admin holds both draft and approve, so the permission model
/// alone cannot enforce four-eyes review (ADR 0009 §2).
pub fn review(
    status: CatalogueStatus,
    action: ReviewAction,
    actor: UserId,
    makers: &[UserId],
    comment: Option<&str>,
) -> Result<ReviewOutcome, CatalogueError> {
    let next = status.apply(action)?;
    let comment = review_comment(comment)?;

    match action {
        // An in-review record always has a submitter; an empty list means the caller forgot.
        ReviewAction::Approve if makers.is_empty() => {
            return Err(CatalogueError::MakersUnknown);
        }
        ReviewAction::Approve if makers.contains(&actor) => {
            return Err(CatalogueError::SelfApproval);
        }
        // Sending work back or retiring an approved record needs a reason on record.
        ReviewAction::Reject | ReviewAction::Deactivate if comment.is_none() => {
            return Err(CatalogueError::Invalid {
                field: "comment",
                message: "a reason is required",
            });
        }
        _ => {}
    }

    Ok(ReviewOutcome {
        status: next,
        comment,
    })
}

fn review_comment(raw: Option<&str>) -> Result<Option<String>, CatalogueError> {
    let Some(text) = raw.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    if text.chars().count() > MAX_COMMENT_CHARS {
        return Err(CatalogueError::InvalidText {
            field: "comment",
            max: MAX_COMMENT_CHARS,
        });
    }
    Ok(Some(text.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use CatalogueStatus::*;
    use ReviewAction::*;

    #[test]
    fn only_the_listed_transitions_are_allowed() {
        let allowed = [
            (Draft, Submit, InReview),
            (InReview, Approve, Approved),
            (InReview, Reject, Draft),
            (Approved, Deactivate, Inactive),
        ];
        for &status in CatalogueStatus::ALL {
            for &action in ReviewAction::ALL {
                let expected = allowed
                    .iter()
                    .find(|(s, a, _)| *s == status && *a == action)
                    .map(|(_, _, to)| *to);
                match expected {
                    Some(to) => assert_eq!(status.apply(action), Ok(to)),
                    None => assert_eq!(
                        status.apply(action),
                        Err(CatalogueError::InvalidTransition { status, action }),
                        "{status} + {action}"
                    ),
                }
            }
        }
    }

    #[test]
    fn approver_must_not_be_a_maker() {
        let (drafter, editor, approver) = (UserId::new(), UserId::new(), UserId::new());
        let makers = [drafter, editor];
        for maker in makers {
            assert_eq!(
                review(InReview, Approve, maker, &makers, None),
                Err(CatalogueError::SelfApproval)
            );
        }
        let ok = review(InReview, Approve, approver, &makers, Some(" looks right ")).unwrap();
        assert_eq!(ok.status, Approved);
        assert_eq!(ok.comment.as_deref(), Some("looks right"));
    }

    #[test]
    fn approval_without_makers_fails_closed() {
        assert_eq!(
            review(InReview, Approve, UserId::new(), &[], None),
            Err(CatalogueError::MakersUnknown)
        );
    }

    #[test]
    fn reject_and_deactivate_need_a_reason() {
        let actor = UserId::new();
        for (status, action) in [(InReview, Reject), (Approved, Deactivate)] {
            for missing in [None, Some(""), Some("   ")] {
                assert_eq!(
                    review(status, action, actor, &[], missing),
                    Err(CatalogueError::Invalid {
                        field: "comment",
                        message: "a reason is required"
                    })
                );
            }
            assert!(review(status, action, actor, &[], Some("wrong strength")).is_ok());
        }
    }

    #[test]
    fn invalid_transition_is_reported_before_other_checks() {
        let actor = UserId::new();
        assert_eq!(
            review(Draft, Approve, actor, &[actor], None),
            Err(CatalogueError::InvalidTransition {
                status: Draft,
                action: Approve
            })
        );
    }

    #[test]
    fn comments_are_bounded() {
        let long = "x".repeat(MAX_COMMENT_CHARS + 1);
        assert!(matches!(
            review(Draft, Submit, UserId::new(), &[], Some(&long)),
            Err(CatalogueError::InvalidText {
                field: "comment",
                ..
            })
        ));
    }

    #[test]
    fn identity_freezes_at_approval() {
        assert!(Draft.allows_edit(FieldKind::Identity));
        assert!(Draft.allows_edit(FieldKind::Descriptive));
        assert!(!Approved.allows_edit(FieldKind::Identity));
        assert!(Approved.allows_edit(FieldKind::Descriptive));
        for status in [InReview, Inactive] {
            assert!(!status.allows_edit(FieldKind::Identity));
            assert!(!status.allows_edit(FieldKind::Descriptive));
        }
        assert_eq!(
            Approved.ensure_editable("strength", FieldKind::Identity),
            Err(CatalogueError::Locked {
                field: "strength",
                status: Approved
            })
        );
    }

    #[test]
    fn only_approved_is_operational() {
        for &status in CatalogueStatus::ALL {
            assert_eq!(status.is_operational(), status == Approved);
        }
    }
}
