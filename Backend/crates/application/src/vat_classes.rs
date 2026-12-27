//! Product VAT classes (plan `finance-revision` 10B, F4; ADR 0021).
//!
//! - Finance (`finance.manage`) proposes a class per product, one at a time or many at once,
//!   with the reason and, when known, the HS code and KRA item code.
//! - A second person with `finance.approve` approves or rejects it; the database refuses an
//!   approval by the proposer. The proposer may withdraw it while it waits.
//! - An approved class decides the tax code of every invoice line of the product from its
//!   `valid_from` date. With `vat.classes_required` on, a product without one is neither
//!   confirmed on an order nor invoiced.

use medina_domain::finance::vat_class::{VatClass, VatClassStatus, hs_code};
use medina_domain::identity::Permission;
use medina_domain::settings::comment;
use time::Date;
use uuid::Uuid;

use crate::context::IdempotencyKey;
use crate::credit::parse_date;
use crate::credit_rules::today_in_nairobi;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::vat_classes::{
    NewVatClass, UnclassifiedProduct, VatClassFilter, VatClassRecord, VatClassSales, VatClassStore,
};

/// A reason or decision note has at most this many characters.
const MAX_NOTE: usize = 500;

/// At most this many proposals in one request.
pub const MAX_PROPOSALS: usize = 500;

fn reads(principal: &Principal) -> AppResult<()> {
    if [
        Permission::FinanceRead,
        Permission::FinanceManage,
        Permission::FinanceApprove,
    ]
    .into_iter()
    .any(|p| principal.access.has(p))
    {
        Ok(())
    } else {
        principal.require(Permission::FinanceRead)
    }
}

/// A proposal as typed.
#[derive(Debug, Clone, Default)]
pub struct VatClassInput {
    pub product_id: Uuid,
    pub vat_class: String,
    pub hs_code: Option<String>,
    pub kra_item_code: Option<String>,
    pub reason: Option<String>,
    /// Default today (Nairobi).
    pub valid_from: Option<String>,
}

fn optional(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn checked(i: usize, input: &VatClassInput, errors: &mut Vec<FieldError>) -> Option<NewVatClass> {
    let at = |f: &str| format!("proposals[{i}].{f}");
    let before = errors.len();
    let class = input
        .vat_class
        .trim()
        .parse::<VatClass>()
        .map_err(|_| {
            errors.push(FieldError {
                field: at("vat_class"),
                message: "must be exempt, zero_rated or standard".into(),
            })
        })
        .ok();
    // The class is read from the HS code (plan 10B rule 3): it is always given.
    let hs = hs_code(input.hs_code.as_deref().unwrap_or(""))
        .map_err(|m| {
            errors.push(FieldError {
                field: at("hs_code"),
                message: m.into(),
            })
        })
        .ok();
    let kra = optional(input.kra_item_code.as_deref()).map(str::to_owned);
    if kra.as_ref().is_some_and(|k| k.chars().count() > 40) {
        errors.push(FieldError {
            field: at("kra_item_code"),
            message: "has at most 40 characters".into(),
        });
    }
    let reason = comment("reason", input.reason.as_deref())
        .map_err(|e| e.message)
        .and_then(|r| {
            if r.chars().count() > MAX_NOTE {
                Err(format!("has at most {MAX_NOTE} characters"))
            } else {
                Ok(r)
            }
        })
        .map_err(|message| {
            errors.push(FieldError {
                field: at("reason"),
                message,
            })
        })
        .ok();
    let valid_from = match optional(input.valid_from.as_deref()) {
        None => Some(today_in_nairobi()),
        Some(raw) => parse_date(raw).or_else(|| {
            errors.push(FieldError {
                field: at("valid_from"),
                message: "must be a date such as 2027-01-01".into(),
            });
            None
        }),
    };
    if errors.len() > before {
        return None;
    }
    Some(NewVatClass {
        product_id: input.product_id,
        vat_class: class?,
        hs_code: hs?,
        kra_item_code: kra,
        reason: reason?,
        valid_from: valid_from?,
    })
}

/// Proposes classes, all or none. Requires `finance.manage`.
pub async fn propose<S: VatClassStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &[VatClassInput],
) -> AppResult<Vec<VatClassRecord>> {
    principal.require(Permission::FinanceManage)?;
    let mut errors = Vec::new();
    if input.is_empty() {
        return Err(AppError::field("proposals", "propose at least one class"));
    }
    if input.len() > MAX_PROPOSALS {
        return Err(AppError::field(
            "proposals",
            format!("at most {MAX_PROPOSALS} at a time"),
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(input.len());
    for (i, p) in input.iter().enumerate() {
        if !seen.insert(p.product_id) {
            errors.push(FieldError {
                field: format!("proposals[{i}].product_id"),
                message: "this product is proposed twice".into(),
            });
            continue;
        }
        if let Some(c) = checked(i, p, &mut errors) {
            out.push(c);
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    store
        .propose_vat_classes(&principal.command(request_id, Some(idempotency)), &out)
        .await
}

/// Approves (`approve`), rejects (`reject`, a note required) or withdraws (`withdraw`, the
/// proposer only) a proposal. Approve and reject require `finance.approve` and a person other
/// than the proposer.
#[allow(clippy::too_many_arguments)]
pub async fn decide<S: VatClassStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: Uuid,
    expected_version: i32,
    action: &str,
    note: Option<&str>,
) -> AppResult<VatClassRecord> {
    let found = store
        .get_vat_class(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("VAT class"))?;
    let decision = match action {
        "approve" => VatClassStatus::Approved,
        "reject" => VatClassStatus::Rejected,
        "withdraw" => VatClassStatus::Withdrawn,
        _ => {
            return Err(AppError::field(
                "action",
                "must be approve, reject or withdraw",
            ));
        }
    };
    if decision == VatClassStatus::Withdrawn {
        if found.proposed_by != principal.user_id {
            return Err(AppError::Forbidden(
                "only the person who proposed a VAT class withdraws it".into(),
            ));
        }
    } else {
        principal.require(Permission::FinanceApprove)?;
        if found.proposed_by == principal.user_id {
            return Err(AppError::Precondition {
                code: "SELF_APPROVAL",
                message: "a second person decides a VAT class: not the one who proposed it".into(),
            });
        }
    }
    let note = optional(note);
    if note.is_some_and(|n| n.chars().count() > MAX_NOTE) {
        return Err(AppError::field(
            "note",
            format!("has at most {MAX_NOTE} characters"),
        ));
    }
    if decision == VatClassStatus::Rejected && note.is_none() {
        return Err(AppError::field("note", "say why it is rejected"));
    }
    if found.status != VatClassStatus::Proposed {
        return Err(AppError::Precondition {
            code: "VAT_CLASS_DECIDED",
            message: format!("this class is already {}", found.status.as_str()),
        });
    }
    store
        .decide_vat_class(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            decision,
            note,
        )
        .await
}

/// Classes newest first. Requires `finance.read`, `.manage` or `.approve`.
pub async fn list<S: VatClassStore>(
    store: &S,
    principal: &Principal,
    status: Option<&str>,
    product_id: Option<Uuid>,
    limit: Option<i64>,
) -> AppResult<Vec<VatClassRecord>> {
    reads(principal)?;
    let status = status
        .map(|s| {
            s.parse::<VatClassStatus>().map_err(|_| {
                AppError::field(
                    "status",
                    "must be proposed, approved, rejected or withdrawn",
                )
            })
        })
        .transpose()?;
    store
        .list_vat_classes(
            principal.organization_id(),
            &VatClassFilter {
                status,
                product_id,
                limit: limit.unwrap_or(200).clamp(1, 1000),
            },
        )
        .await
}

/// Approved products with no approved class today: what still blocks going live.
pub async fn unclassified<S: VatClassStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<UnclassifiedProduct>> {
    reads(principal)?;
    store
        .unclassified_products(principal.organization_id(), today_in_nairobi())
        .await
}

/// Issued sales of one month (`YYYY-MM`) by VAT treatment, for the VAT return.
pub async fn sales_by_class<S: VatClassStore>(
    store: &S,
    principal: &Principal,
    month: &str,
) -> AppResult<(Date, Date, Vec<VatClassSales>)> {
    reads(principal)?;
    let first = parse_date(&format!("{}-01", month.trim()))
        .ok_or_else(|| AppError::field("month", "must be a month such as 2027-01"))?;
    let last = first
        .replace_day(first.month().length(first.year()))
        .map_err(AppError::internal)?;
    let rows = store
        .sales_by_vat_class(principal.organization_id(), first, last)
        .await?;
    Ok((first, last, rows))
}
