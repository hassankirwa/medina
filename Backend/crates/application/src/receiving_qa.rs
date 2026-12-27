//! Receiving, quarantine and QA (warehouse plan Phase 4, sections 8, 11.1 steps 1-3, 11.6, 13):
//!
//! - Scanning a delivery against a draft receipt: an SSCC opens a pallet; a case or pack adds
//!   to its order line and lot. Unknown products, products the order lacks and too many are
//!   reported for buying; expired goods are refused.
//! - A controlled delivery is counted by two people.
//! - At a site with the `receiving_qa` flag, a release or rejection is signed with the QA
//!   checklist and confirmed by a second person; neither drafted nor posted the receipt.
//! - Receiving exceptions, decided by buying (or QA for damage and temperature).

use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::identity::{BranchScope, Permission};
use medina_domain::inventory::StockBucket;
use medina_domain::procurement::quality::QualityOutcome;
use medina_domain::procurement::receiving_qa::{
    Checklist, ExceptionKind, ExceptionResolution, HandlingUnitKind, LoggerResult, ReviewStatus,
};
use medina_domain::scanning::{MAX_RAW_CHARS, ScanEntry};
use medina_domain::shared::ids::{
    BranchId, GoodsReceiptId, HandlingUnitId, LocationId, QualityReviewId, ReceivingExceptionId,
};

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::receiving::GoodsReceiptStore;
use crate::ports::receiving_qa::{
    ExceptionFilter, HandlingUnit, NewQualityReview, NewReceivingException, QualityReview,
    QueueLine, ReceiptWitness, ReceiveScan, ReceiveScanResult, ReceivingException,
    ReceivingQaStore, ReceivingState, ReviewClose, ReviewFilter,
};

fn push(errors: &mut Vec<FieldError>, field: impl Into<String>, message: impl Into<String>) {
    errors.push(FieldError {
        field: field.into(),
        message: message.into(),
    });
}

fn optional_text(
    errors: &mut Vec<FieldError>,
    field: &str,
    raw: Option<&str>,
    max: usize,
) -> Option<String> {
    match raw.map(str::trim) {
        None | Some("") => None,
        Some(t) if t.chars().count() > max => {
            push(errors, field, format!("must be at most {max} characters"));
            None
        }
        Some(t) => Some(t.to_owned()),
    }
}

/// The sites the principal sees, `None` for all.
fn reach(principal: &Principal) -> Option<Vec<BranchId>> {
    match principal.access.branch_scope() {
        BranchScope::All => None,
        BranchScope::Only(set) => Some(set.iter().copied().collect()),
    }
}

/// Holds one of `permissions` at `branch`.
fn require_any_at(
    principal: &Principal,
    permissions: &[Permission],
    branch: BranchId,
) -> AppResult<()> {
    let mut last = None;
    for p in permissions {
        match principal.require_at(*p, branch) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| AppError::Forbidden("no permission".into())))
}

async fn receipt_site<S: GoodsReceiptStore>(
    store: &S,
    principal: &Principal,
    id: GoodsReceiptId,
) -> AppResult<(BranchId, crate::ports::receiving::GoodsReceipt)> {
    let receipt = store
        .get_receipt(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("goods receipt"))?;
    Ok((receipt.branch_id, receipt))
}

// ---- Scanning a delivery -------------------------------------------------------------

/// A receiving scan as sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiveScanInput {
    pub raw: String,
    pub entry: ScanEntry,
    pub device: Option<String>,
    pub handling_unit: Option<HandlingUnitId>,
    pub count: Option<i64>,
    /// `pallet` or `case`, for a bare SSCC.
    pub unit_kind: Option<String>,
}

pub fn receive_scan_request(
    receipt: GoodsReceiptId,
    input: &ReceiveScanInput,
) -> AppResult<ReceiveScan> {
    let mut errors = Vec::new();
    let raw = input
        .raw
        .trim_matches(|c: char| c == '\r' || c == '\n' || c == ' ');
    if raw.is_empty() {
        push(&mut errors, "raw", "scan or type a code");
    } else if raw.chars().count() > MAX_RAW_CHARS
        || raw.chars().any(|c| c.is_control() && c != '\u{1d}')
    {
        push(&mut errors, "raw", "is not a code Medina can read");
    }
    let device = optional_text(&mut errors, "device", input.device.as_deref(), 100);
    if let Some(c) = input.count
        && !(1..=100_000).contains(&c)
    {
        push(&mut errors, "count", "must be 1-100000");
    }
    let unit_kind = match input.unit_kind.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(k) => match k.parse::<HandlingUnitKind>() {
            Ok(k) => Some(k),
            Err(_) => {
                push(&mut errors, "unit_kind", "must be pallet or case");
                None
            }
        },
    };
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    Ok(ReceiveScan {
        receipt,
        raw: raw.to_owned(),
        entry: input.entry,
        device,
        handling_unit: input.handling_unit,
        count: input.count,
        unit_kind,
    })
}

/// Scans a delivery against a draft receipt. Needs `inventory.receive.post` at its site.
pub async fn receive_scan<S: GoodsReceiptStore + ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    receipt: GoodsReceiptId,
    input: &ReceiveScanInput,
) -> AppResult<ReceiveScanResult> {
    let (site, _) = receipt_site(store, principal, receipt).await?;
    principal.require_at(Permission::ReceivePost, site)?;
    let scan = receive_scan_request(receipt, input)?;
    // Each phase sits behind its flag per site (plan 15); the receipt is typed by hand there.
    if !store
        .receiving_flag(principal.organization_id(), site)
        .await?
    {
        return Err(AppError::Precondition {
            code: "RECEIVING_QA_OFF",
            message: "this site does not scan deliveries yet; enter the receipt lines by hand"
                .into(),
        });
    }
    store
        .receive_scan(&principal.command(request_id, Some(idempotency)), &scan)
        .await
}

/// A receipt's pallets and cases. Needs `procurement.po.read`.
pub async fn handling_units<S: GoodsReceiptStore + ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    receipt: GoodsReceiptId,
) -> AppResult<Vec<HandlingUnit>> {
    principal.require(Permission::PurchaseOrderRead)?;
    let (site, _) = receipt_site(store, principal, receipt).await?;
    if !principal.access.can_access_branch(site) {
        return Err(AppError::NotFound("goods receipt"));
    }
    store
        .handling_units(principal.organization_id(), receipt)
        .await
}

/// Everything the receipt page shows of Phase 4: the flag, each line's cold and controlled
/// flags, the second count, pallets, exceptions and reviews. Needs `procurement.po.read`.
pub async fn receiving_state<S: GoodsReceiptStore + ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    receipt: GoodsReceiptId,
) -> AppResult<ReceivingState> {
    principal.require(Permission::PurchaseOrderRead)?;
    let (site, _) = receipt_site(store, principal, receipt).await?;
    if !principal.access.can_access_branch(site) {
        return Err(AppError::NotFound("goods receipt"));
    }
    let org = principal.organization_id();
    Ok(ReceivingState {
        receiving_qa: store.receiving_flag(org, site).await?,
        lines: store.line_products(org, receipt).await?,
        witness: store.get_witness(org, receipt).await?,
        handling_units: store.handling_units(org, receipt).await?,
        exceptions: store
            .exceptions(
                org,
                &ExceptionFilter {
                    receipt: Some(receipt),
                    ..ExceptionFilter::default()
                },
            )
            .await?,
        reviews: store
            .reviews(
                org,
                &ReviewFilter {
                    receipt: Some(receipt),
                    ..ReviewFilter::default()
                },
            )
            .await?,
    })
}

// ---- Controlled deliveries ------------------------------------------------------------

/// The second count of a controlled delivery: someone at the site who receives or releases
/// stock, and did not draft it.
pub async fn witness_receipt<S: GoodsReceiptStore + ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    receipt: GoodsReceiptId,
    expected_version: i32,
) -> AppResult<ReceiptWitness> {
    let (site, r) = receipt_site(store, principal, receipt).await?;
    require_any_at(
        principal,
        &[Permission::ReceivePost, Permission::QualityRelease],
        site,
    )?;
    if r.created_by == principal.user_id {
        return Err(AppError::SelfApproval);
    }
    store
        .witness_receipt(
            &principal.command(request_id, Some(idempotency)),
            receipt,
            expected_version,
        )
        .await
}

pub async fn get_witness<S: GoodsReceiptStore + ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    receipt: GoodsReceiptId,
) -> AppResult<Option<ReceiptWitness>> {
    principal.require(Permission::PurchaseOrderRead)?;
    let (site, _) = receipt_site(store, principal, receipt).await?;
    if !principal.access.can_access_branch(site) {
        return Err(AppError::NotFound("goods receipt"));
    }
    store
        .get_witness(principal.organization_id(), receipt)
        .await
}

// ---- QA reviews ------------------------------------------------------------------------

/// A review as sent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReviewInput {
    pub line_no: i16,
    /// `release` or `reject`.
    pub outcome: String,
    /// `quarantine` (the default) or `on_hold`.
    pub from_bucket: Option<String>,
    pub quantity: u64,
    pub unit_code: Option<String>,
    pub reason: Option<String>,
    pub damage_ok: bool,
    pub paperwork_ok: bool,
    pub supplier_licence_ok: bool,
    pub recall_checked: bool,
    /// `pass` or `fail`.
    pub cold_logger: Option<String>,
    pub cold_reading: Option<String>,
}

pub fn new_review(
    receipt: GoodsReceiptId,
    line_unit: &str,
    input: &ReviewInput,
) -> AppResult<NewQualityReview> {
    let mut errors = Vec::new();
    let outcome = match input.outcome.trim() {
        "release" => Some(QualityOutcome::Release),
        "reject" => Some(QualityOutcome::Reject),
        _ => {
            push(&mut errors, "outcome", "must be release or reject");
            None
        }
    };
    let from_bucket = match input.from_bucket.as_deref().map(str::trim) {
        None | Some("quarantine") => Some(StockBucket::Quarantine),
        Some("on_hold") => Some(StockBucket::OnHold),
        Some(_) => {
            push(&mut errors, "from_bucket", "must be quarantine or on_hold");
            None
        }
    };
    let quantity = match i64::try_from(input.quantity) {
        Ok(q) if q > 0 => Some(q),
        Ok(_) => {
            push(&mut errors, "quantity", "must be at least 1");
            None
        }
        Err(_) => {
            push(&mut errors, "quantity", "is too large");
            None
        }
    };
    let unit = UnitCode::parse("unit_code", input.unit_code.as_deref().unwrap_or(line_unit))
        .map_err(|e| push(&mut errors, "unit_code", AppError::from(e).to_string()))
        .ok();
    let reason = optional_text(&mut errors, "reason", input.reason.as_deref(), 500);
    if outcome == Some(QualityOutcome::Reject) && reason.is_none() {
        push(&mut errors, "reason", "say why the stock is rejected");
    }
    let cold_logger = match input.cold_logger.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => match raw.parse::<LoggerResult>() {
            Ok(l) => Some(l),
            Err(_) => {
                push(&mut errors, "cold_logger", "must be pass or fail");
                None
            }
        },
    };
    let cold_reading = optional_text(
        &mut errors,
        "cold_reading",
        input.cold_reading.as_deref(),
        200,
    );
    match (outcome, from_bucket, quantity, unit) {
        (Some(outcome), Some(from_bucket), Some(quantity), Some(unit)) if errors.is_empty() => {
            Ok(NewQualityReview {
                receipt,
                line_no: input.line_no,
                outcome,
                from_bucket,
                quantity,
                unit,
                reason,
                checklist: Checklist {
                    damage_ok: input.damage_ok,
                    paperwork_ok: input.paperwork_ok,
                    supplier_licence_ok: input.supplier_licence_ok,
                    recall_checked: input.recall_checked,
                    cold_logger,
                },
                cold_reading,
            })
        }
        _ => Err(AppError::Validation(errors)),
    }
}

/// Signs a release or rejection for a second person. Needs `inventory.quality.release` at the
/// receipt's site; whoever drafted or posted the receipt is refused.
pub async fn review<S: GoodsReceiptStore + ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    receipt: GoodsReceiptId,
    input: &ReviewInput,
) -> AppResult<QualityReview> {
    let (site, r) = receipt_site(store, principal, receipt).await?;
    principal.require_at(Permission::QualityRelease, site)?;
    if r.created_by == principal.user_id || r.posted_by == Some(principal.user_id) {
        return Err(AppError::SelfApproval);
    }
    let line = r
        .lines
        .iter()
        .find(|l| l.line_no == input.line_no)
        .ok_or(AppError::NotFound("goods receipt line"))?;
    let new = new_review(receipt, &line.unit_code, input)?;
    store
        .review(&principal.command(request_id, Some(idempotency)), &new)
        .await
}

/// Confirms or refuses someone else's review (`inventory.quality.confirm`), or withdraws
/// one's own.
#[allow(clippy::too_many_arguments)]
pub async fn close_review<S: ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: QualityReviewId,
    expected_version: i32,
    action: &str,
    note: Option<&str>,
) -> AppResult<QualityReview> {
    let found = store
        .get_review(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("quality review"))?;
    let close = match action {
        "confirm" | "refuse" => {
            principal.require_at(Permission::QualityConfirm, found.branch_id)?;
            if found.reviewed_by == principal.user_id {
                return Err(AppError::SelfApproval);
            }
            if action == "confirm" {
                ReviewClose::Confirm
            } else {
                let mut errors = Vec::new();
                match optional_text(&mut errors, "note", note, 500) {
                    Some(n) if errors.is_empty() => ReviewClose::Refuse(n),
                    _ if !errors.is_empty() => return Err(AppError::Validation(errors)),
                    _ => return Err(AppError::field("note", "say why you do not agree")),
                }
            }
        }
        "withdraw" => {
            if found.reviewed_by != principal.user_id {
                return Err(AppError::Forbidden(
                    "only the person who signed a review withdraws it".into(),
                ));
            }
            ReviewClose::Withdraw
        }
        _ => {
            return Err(AppError::field(
                "action",
                "must be confirm, refuse or withdraw",
            ));
        }
    };
    store
        .close_review(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            &close,
        )
        .await
}

fn may_see_quality(principal: &Principal, site: BranchId) -> AppResult<()> {
    require_any_at(
        principal,
        &[
            Permission::QualityRelease,
            Permission::QualityConfirm,
            Permission::ReceivePost,
        ],
        site,
    )
    .or_else(|_| {
        principal.require(Permission::PurchaseOrderRead)?;
        if principal.access.can_access_branch(site) {
            Ok(())
        } else {
            Err(AppError::NotFound("quality review"))
        }
    })
}

pub async fn get_review<S: ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    id: QualityReviewId,
) -> AppResult<QualityReview> {
    let found = store
        .get_review(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("quality review"))?;
    may_see_quality(principal, found.branch_id)?;
    Ok(found)
}

/// Reviews of a receipt, or waiting at the principal's sites.
pub async fn reviews<S: ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    receipt: Option<GoodsReceiptId>,
    status: Option<&str>,
) -> AppResult<Vec<QualityReview>> {
    let status = status
        .map(|s| {
            s.parse::<ReviewStatus>().map_err(|_| {
                AppError::field("status", "must be pending, confirmed, refused or withdrawn")
            })
        })
        .transpose()?;
    if [
        Permission::QualityRelease,
        Permission::QualityConfirm,
        Permission::ReceivePost,
        Permission::PurchaseOrderRead,
    ]
    .iter()
    .all(|p| principal.require_somewhere(*p).is_err())
    {
        return Err(AppError::Forbidden(
            "missing permission inventory.quality.release".into(),
        ));
    }
    store
        .reviews(
            principal.organization_id(),
            &ReviewFilter {
                receipt,
                branches: reach(principal),
                status,
            },
        )
        .await
}

/// The QA queue: posted receipt lines with stock in quarantine or on hold, at one site or
/// at every site the principal releases or confirms at.
pub async fn queue<S: ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<Vec<QueueLine>> {
    let deciders = [Permission::QualityRelease, Permission::QualityConfirm];
    match branch {
        Some(site) => {
            require_any_at(principal, &deciders, site)?;
            store
                .queue(principal.organization_id(), Some(&[site]))
                .await
        }
        None => {
            if deciders
                .iter()
                .all(|p| principal.require_somewhere(*p).is_err())
            {
                return Err(AppError::Forbidden(
                    "missing permission inventory.quality.release".into(),
                ));
            }
            let sites = reach(principal);
            store
                .queue(principal.organization_id(), sites.as_deref())
                .await
        }
    }
}

// ---- Receiving exceptions --------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExceptionInput {
    pub line_no: Option<i16>,
    /// `damaged` or `temperature` by hand; the others come from scans and posting.
    pub kind: String,
    pub quantity: Option<i64>,
    pub note: Option<String>,
    pub photo_ref: Option<String>,
    pub location_id: Option<LocationId>,
}

/// Reports damage or a temperature problem on a receipt. Needs `inventory.receive.post` or
/// `inventory.quality.release` at its site.
pub async fn report_exception<S: GoodsReceiptStore + ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    receipt: GoodsReceiptId,
    input: &ExceptionInput,
) -> AppResult<ReceivingException> {
    let (site, _) = receipt_site(store, principal, receipt).await?;
    require_any_at(
        principal,
        &[Permission::ReceivePost, Permission::QualityRelease],
        site,
    )?;
    let mut errors = Vec::new();
    let kind = match input.kind.trim().parse::<ExceptionKind>() {
        Ok(k @ (ExceptionKind::Damaged | ExceptionKind::Temperature)) => Some(k),
        _ => {
            push(&mut errors, "kind", "must be damaged or temperature");
            None
        }
    };
    if kind == Some(ExceptionKind::Damaged) && input.line_no.is_none() {
        push(
            &mut errors,
            "line_no",
            "name the receipt line that arrived damaged",
        );
    }
    if let Some(q) = input.quantity
        && q <= 0
    {
        push(&mut errors, "quantity", "must be at least 1");
    }
    let note = optional_text(&mut errors, "note", input.note.as_deref(), 1000);
    let photo_ref = optional_text(&mut errors, "photo_ref", input.photo_ref.as_deref(), 500);
    if note.is_none() {
        push(&mut errors, "note", "say what is wrong");
    }
    let Some(kind) = kind.filter(|_| errors.is_empty()) else {
        return Err(AppError::Validation(errors));
    };
    store
        .report_exception(
            &principal.command(request_id, Some(idempotency)),
            &NewReceivingException {
                receipt,
                line_no: input.line_no,
                kind,
                quantity: input.quantity,
                note,
                photo_ref,
                location: input.location_id,
            },
        )
        .await
}

/// Buying decides (`procurement.po.draft`); QA may decide damage and temperature at its site.
/// A short-dated lot is accepted or returned by buying only.
#[allow(clippy::too_many_arguments)]
pub async fn resolve_exception<S: ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: ReceivingExceptionId,
    expected_version: i32,
    resolution: &str,
    note: Option<&str>,
) -> AppResult<ReceivingException> {
    let found = store
        .get_exception(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("receiving exception"))?;
    let buying = principal.require(Permission::PurchaseOrderDraft).is_ok()
        && principal.access.can_access_branch(found.branch_id);
    let qa = matches!(
        found.kind,
        ExceptionKind::Damaged | ExceptionKind::Temperature
    ) && principal
        .require_at(Permission::QualityRelease, found.branch_id)
        .is_ok();
    if !(buying || qa) {
        return Err(AppError::Forbidden(
            "missing permission procurement.po.draft".into(),
        ));
    }
    let mut errors = Vec::new();
    let resolution = resolution
        .trim()
        .parse::<ExceptionResolution>()
        .map_err(|_| {
            AppError::field(
                "resolution",
                "must be return_to_supplier, accept, order_amended or destroy",
            )
        })?;
    if found.kind == ExceptionKind::ShortExpiry
        && !matches!(
            resolution,
            ExceptionResolution::Accept | ExceptionResolution::ReturnToSupplier
        )
    {
        return Err(AppError::field(
            "resolution",
            "a short-dated lot is accepted or returned to the supplier",
        ));
    }
    let note = optional_text(&mut errors, "note", note, 1000);
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    store
        .resolve_exception(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            resolution,
            note,
        )
        .await
}

/// Exceptions at the principal's sites (`procurement.po.read`, or receiving or QA rights).
pub async fn exceptions<S: ReceivingQaStore>(
    store: &S,
    principal: &Principal,
    receipt: Option<GoodsReceiptId>,
    open: Option<bool>,
) -> AppResult<Vec<ReceivingException>> {
    if [
        Permission::PurchaseOrderRead,
        Permission::ReceivePost,
        Permission::QualityRelease,
    ]
    .iter()
    .all(|p| principal.require_somewhere(*p).is_err())
    {
        return Err(AppError::Forbidden(
            "missing permission procurement.po.read".into(),
        ));
    }
    store
        .exceptions(
            principal.organization_id(),
            &ExceptionFilter {
                branches: reach(principal),
                receipt,
                open,
            },
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> ReviewInput {
        ReviewInput {
            line_no: 1,
            outcome: "release".into(),
            quantity: 3,
            damage_ok: true,
            paperwork_ok: true,
            supplier_licence_ok: true,
            recall_checked: true,
            ..ReviewInput::default()
        }
    }

    #[test]
    fn a_review_reads_its_fields() {
        let id = GoodsReceiptId::new();
        let r = new_review(id, "box", &input()).expect("review");
        assert_eq!(r.outcome, QualityOutcome::Release);
        assert_eq!(r.from_bucket, StockBucket::Quarantine);
        assert_eq!(r.unit.as_str(), "box");
        assert_eq!(r.quantity, 3);
        let reject = ReviewInput {
            outcome: "reject".into(),
            ..input()
        };
        let fields = match new_review(id, "box", &reject) {
            Err(AppError::Validation(f)) => f,
            other => panic!("{other:?}"),
        };
        assert_eq!(fields[0].field, "reason");
        let bad = ReviewInput {
            outcome: "hold".into(),
            quantity: 0,
            cold_logger: Some("maybe".into()),
            ..input()
        };
        let fields = match new_review(id, "box", &bad) {
            Err(AppError::Validation(f)) => f.into_iter().map(|f| f.field).collect::<Vec<_>>(),
            other => panic!("{other:?}"),
        };
        assert_eq!(fields, ["outcome", "quantity", "cold_logger"]);
    }

    #[test]
    fn a_scan_is_one_readable_code() {
        let id = GoodsReceiptId::new();
        let ok = receive_scan_request(
            id,
            &ReceiveScanInput {
                raw: " 00395212340000010015\r\n".into(),
                entry: ScanEntry::Scanned,
                device: None,
                handling_unit: None,
                count: None,
                unit_kind: Some("case".into()),
            },
        )
        .expect("scan");
        assert_eq!(ok.raw, "00395212340000010015");
        assert_eq!(ok.unit_kind, Some(HandlingUnitKind::Case));
        assert!(
            receive_scan_request(
                id,
                &ReceiveScanInput {
                    raw: "  ".into(),
                    entry: ScanEntry::Typed,
                    device: None,
                    handling_unit: None,
                    count: Some(0),
                    unit_kind: None,
                },
            )
            .is_err()
        );
    }
}
