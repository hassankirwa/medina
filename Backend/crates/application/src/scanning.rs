//! Products and scanning (warehouse plan Phase 3, sections 8, 10, 12 and 13).
//!
//! - A product's warehouse facts (controlled, look-alike group, slow mover, storage limits):
//!   read with `catalogue.read`; written with `warehouse.products.flag` (the pharmacist / QA
//!   and the head of branch; D22).
//! - A SKU's pack levels (which unit is its pack, case and pallet): written with
//!   `catalogue.draft`, like the rest of its packaging.
//! - The gaps report: `catalogue.read`.
//! - A scan: identifying needs any stock or label permission at the site; a move needs
//!   `warehouse.stock.move` there, and the site's `scanning` flag on (plan 15: each phase sits
//!   behind a flag per site).
//! - Every scan is recorded, accepted or refused. An expired pack is refused for every action.

use medina_domain::identity::Permission;
use medina_domain::inventory::{MAX_QUANTITY, StockBucket};
use medina_domain::scanning::{
    MAX_RAW_CHARS, ScanAction, ScanEntry, StorageRange, lookalike_group,
};
use medina_domain::shared::ids::{BranchId, LocationId, ProductId, SkuId};

use crate::context::IdempotencyKey;
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::scanning::{
    GAP_KINDS, GapReport, HandlingValues, PackLevelValues, ProductHandling, Refusal, ScanFacts,
    ScanRequest, ScanResult, ScanStore, SkuPackLevels,
};

/// Most scans shown in a site's recent list.
pub const MAX_RECENT: i64 = 200;

// ---------------------------------------------------------------------------------------
// Product handling and pack levels
// ---------------------------------------------------------------------------------------

/// A handling edit as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HandlingInput {
    pub is_controlled: Option<bool>,
    pub storage_min_tenths_c: Option<i16>,
    pub storage_max_tenths_c: Option<i16>,
    pub lookalike_group: Option<String>,
    pub slow_mover: bool,
}

/// Every field that is wrong, or the values to write.
pub fn handling_values(input: &HandlingInput) -> AppResult<HandlingValues> {
    let mut errors = Vec::new();
    match (input.storage_min_tenths_c, input.storage_max_tenths_c) {
        (None, None) => {}
        (Some(min), Some(max)) => {
            if let Err(message) = StorageRange::new(min, max) {
                errors.push(FieldError {
                    field: "storage_min_tenths_c".into(),
                    message: message.into(),
                });
            }
        }
        _ => errors.push(FieldError {
            field: "storage_max_tenths_c".into(),
            message: "give both the lowest and the highest temperature, or neither".into(),
        }),
    }
    let group = match input.lookalike_group.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) => match lookalike_group(text) {
            Ok(g) => Some(g),
            Err(message) => {
                errors.push(FieldError {
                    field: "lookalike_group".into(),
                    message: message.into(),
                });
                None
            }
        },
    };
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    Ok(HandlingValues {
        is_controlled: input.is_controlled,
        storage_min_tenths_c: input.storage_min_tenths_c,
        storage_max_tenths_c: input.storage_max_tenths_c,
        lookalike_group: group,
        slow_mover: input.slow_mover,
    })
}

fn version_field(expected_version: i32) -> AppResult<()> {
    if expected_version < 0 {
        return Err(AppError::field(
            "expected_version",
            "is the `version` you last read (0 before the first write)",
        ));
    }
    Ok(())
}

pub async fn get_handling<S: ScanStore>(
    store: &S,
    principal: &Principal,
    product: ProductId,
) -> AppResult<ProductHandling> {
    principal.require(Permission::CatalogueRead)?;
    store
        .handling(principal.organization_id(), product)
        .await?
        .ok_or(AppError::NotFound("product"))
}

pub async fn write_handling<S: ScanStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    product: ProductId,
    expected_version: i32,
    input: &HandlingInput,
) -> AppResult<ProductHandling> {
    principal.require(Permission::WarehouseProductsFlag)?;
    let values = handling_values(input)?;
    version_field(expected_version)?;
    store
        .write_handling(
            &principal.command(request_id, Some(idempotency)),
            product,
            expected_version,
            &values,
        )
        .await
}

fn unit_code(field: &str, raw: &str) -> AppResult<String> {
    let text = raw.trim();
    if text.is_empty() || text.len() > 30 {
        return Err(AppError::field(
            field,
            "choose one of the SKU's approved units",
        ));
    }
    Ok(text.to_owned())
}

/// A pack-level edit as typed: the pack is required, case and pallet optional, all different.
pub fn pack_level_values(
    pack: &str,
    case: Option<&str>,
    pallet: Option<&str>,
) -> AppResult<PackLevelValues> {
    let pack_unit = unit_code("pack_unit", pack)?;
    let optional = |field: &str, v: Option<&str>| -> AppResult<Option<String>> {
        match v.map(str::trim) {
            None | Some("") => Ok(None),
            Some(t) => unit_code(field, t).map(Some),
        }
    };
    let case_unit = optional("case_unit", case)?;
    let pallet_unit = optional("pallet_unit", pallet)?;
    if case_unit.as_deref() == Some(pack_unit.as_str()) {
        return Err(AppError::field("case_unit", "must differ from the pack"));
    }
    if pallet_unit.is_some()
        && (pallet_unit.as_deref() == Some(pack_unit.as_str()) || pallet_unit == case_unit)
    {
        return Err(AppError::field(
            "pallet_unit",
            "must differ from the pack and the case",
        ));
    }
    Ok(PackLevelValues {
        pack_unit,
        case_unit,
        pallet_unit,
    })
}

pub async fn get_pack_levels<S: ScanStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
) -> AppResult<SkuPackLevels> {
    principal.require(Permission::CatalogueRead)?;
    store
        .pack_levels(principal.organization_id(), sku)
        .await?
        .ok_or(AppError::NotFound("sku"))
}

#[allow(clippy::too_many_arguments)]
pub async fn write_pack_levels<S: ScanStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    sku: SkuId,
    expected_version: i32,
    values: &PackLevelValues,
) -> AppResult<SkuPackLevels> {
    principal.require(Permission::CatalogueDraft)?;
    version_field(expected_version)?;
    store
        .write_pack_levels(
            &principal.command(request_id, Some(idempotency)),
            sku,
            expected_version,
            values,
        )
        .await
}

pub async fn gaps<S: ScanStore>(
    store: &S,
    principal: &Principal,
    missing: Option<&str>,
) -> AppResult<GapReport> {
    principal.require(Permission::CatalogueRead)?;
    if let Some(kind) = missing
        && !GAP_KINDS.contains(&kind)
    {
        return Err(AppError::field(
            "missing",
            format!("is one of {}", GAP_KINDS.join(", ")),
        ));
    }
    store.gaps(principal.organization_id(), missing).await
}

// ---------------------------------------------------------------------------------------
// Scans
// ---------------------------------------------------------------------------------------

fn refuse(code: &str, message: &str) -> Option<Refusal> {
    Some(Refusal {
        code: code.into(),
        message: message.into(),
    })
}

/// Why a scan is refused, if it is. Expiry comes first: an expired pack is refused whatever
/// was asked (plan 15, Phase 3).
pub fn refusal(action: ScanAction, f: &ScanFacts) -> Option<Refusal> {
    if f.code_kind == "unknown" {
        return refuse(
            "UNKNOWN_CODE",
            "Medina does not know this code: not a product, pallet or location",
        );
    }
    if f.other_site {
        return refuse("OTHER_SITE", "this location belongs to another site");
    }
    if f.has_gtin && !f.sku_found {
        return refuse(
            "UNKNOWN_GTIN",
            "no approved product carries this GTIN; add it to the product's packaging first",
        );
    }
    if f.expired {
        return refuse(
            "PACK_EXPIRED",
            "this pack has expired: do not use or move it as stock",
        );
    }
    if f.expiry_mismatch {
        return refuse(
            "EXPIRY_MISMATCH",
            "the expiry on the pack differs from the expiry recorded for this lot: set it aside and report it",
        );
    }
    if action == ScanAction::Identify {
        return None;
    }
    if !f.scanning_enabled {
        return refuse(
            "SCANNING_OFF",
            "scanned moves are not switched on at this site yet",
        );
    }
    if f.sscc_only {
        return refuse(
            "PALLET_MOVES_LATER",
            "pallets and boxes are moved by SSCC once receiving by pallet is built; scan a pack",
        );
    }
    if !f.sku_found {
        return refuse("NOT_A_PACK", "scan a pack's barcode to move it");
    }
    if !f.has_lot {
        return refuse(
            "LOT_NEEDED",
            "this code carries no lot: scan the pack's DataMatrix, which has the lot and expiry",
        );
    }
    if !f.batch_found {
        return refuse(
            "UNKNOWN_LOT",
            "this lot has not been received at Medina; receive it first",
        );
    }
    None
}

/// A scan as sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanInput {
    pub branch: BranchId,
    pub raw: String,
    pub entry: ScanEntry,
    pub action: ScanAction,
    pub device: Option<String>,
    pub from_location: Option<LocationId>,
    pub to_location: Option<LocationId>,
    pub quantity: Option<i64>,
    pub bucket: Option<StockBucket>,
}

/// The request's own checks: what must be present for the action asked.
pub fn scan_request(input: &ScanInput) -> AppResult<ScanRequest> {
    let mut errors = Vec::new();
    let mut push = |field: &str, message: &str| {
        errors.push(FieldError {
            field: field.into(),
            message: message.into(),
        })
    };
    let raw = input
        .raw
        .trim_matches(|c: char| c == '\r' || c == '\n' || c == ' ');
    if raw.is_empty() {
        push("raw", "scan or type a code");
    } else if raw.chars().count() > MAX_RAW_CHARS
        || raw.chars().any(|c| c.is_control() && c != '\u{1d}')
    {
        push("raw", "is not a code Medina can read");
    }
    let device = match input.device.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(d) if d.chars().count() > 100 => {
            push("device", "must be at most 100 characters");
            None
        }
        Some(d) => Some(d.to_owned()),
    };
    if input.action == ScanAction::Move {
        if input.from_location.is_none() {
            push(
                "from_location_id",
                "scan the location the stock is taken from",
            );
        }
        if input.to_location.is_none() {
            push("to_location_id", "scan the location the stock goes to");
        }
        if input.from_location.is_some() && input.from_location == input.to_location {
            push(
                "to_location_id",
                "must differ from the location it is taken from",
            );
        }
        match input.quantity {
            Some(q) if q > 0 && q <= MAX_QUANTITY => {}
            _ => push(
                "quantity",
                "how many of the scanned unit: a whole number above 0",
            ),
        }
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    Ok(ScanRequest {
        branch: input.branch,
        raw: raw.to_owned(),
        entry: input.entry,
        action: input.action,
        device,
        from_location: input.from_location,
        to_location: input.to_location,
        quantity: input.quantity,
        bucket: input.bucket.unwrap_or(StockBucket::Available),
    })
}

fn require_reader(p: &Principal, branch: BranchId) -> AppResult<()> {
    for permission in [
        Permission::WarehouseStockMove,
        Permission::WarehouseLabelsPrint,
        Permission::WarehouseBinsManage,
    ] {
        if p.require_at(permission, branch).is_ok() {
            return Ok(());
        }
    }
    p.require_at(Permission::StockRead, branch)
}

/// Records a scan: identify, or move the scanned lot between two locations of the site.
pub async fn scan<S: ScanStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &ScanInput,
) -> AppResult<ScanResult> {
    require_reader(principal, input.branch)?;
    if input.action == ScanAction::Move {
        principal.require_at(Permission::WarehouseStockMove, input.branch)?;
    }
    let request = scan_request(input)?;
    store
        .scan(&principal.command(request_id, Some(idempotency)), &request)
        .await
}

/// The site's recent scans, newest first.
pub async fn recent<S: ScanStore>(
    store: &S,
    principal: &Principal,
    branch: BranchId,
    limit: Option<i64>,
) -> AppResult<Vec<ScanResult>> {
    require_reader(principal, branch)?;
    let limit = limit.unwrap_or(50).clamp(1, MAX_RECENT);
    store
        .recent_scans(principal.organization_id(), branch, limit)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack() -> ScanFacts {
        ScanFacts {
            code_kind: "gs1",
            has_gtin: true,
            sku_found: true,
            has_lot: true,
            batch_found: true,
            scanning_enabled: true,
            ..ScanFacts::default()
        }
    }

    #[test]
    fn an_expired_pack_is_refused_for_every_action() {
        let facts = ScanFacts {
            expired: true,
            ..pack()
        };
        for action in [ScanAction::Identify, ScanAction::Move] {
            assert_eq!(
                refusal(action, &facts).map(|r| r.code).as_deref(),
                Some("PACK_EXPIRED")
            );
        }
    }

    #[test]
    fn a_move_needs_the_flag_a_lot_and_a_received_batch() {
        assert_eq!(refusal(ScanAction::Move, &pack()), None);
        let code = |f: ScanFacts| refusal(ScanAction::Move, &f).map(|r| r.code);
        assert_eq!(
            code(ScanFacts {
                scanning_enabled: false,
                ..pack()
            })
            .as_deref(),
            Some("SCANNING_OFF")
        );
        assert_eq!(
            code(ScanFacts {
                has_lot: false,
                batch_found: false,
                ..pack()
            })
            .as_deref(),
            Some("LOT_NEEDED")
        );
        assert_eq!(
            code(ScanFacts {
                batch_found: false,
                ..pack()
            })
            .as_deref(),
            Some("UNKNOWN_LOT")
        );
        // Identifying an unreceived lot is fine.
        assert_eq!(
            refusal(
                ScanAction::Identify,
                &ScanFacts {
                    batch_found: false,
                    ..pack()
                }
            ),
            None
        );
    }

    #[test]
    fn unknown_codes_and_gtins() {
        let unknown = ScanFacts {
            code_kind: "unknown",
            ..ScanFacts::default()
        };
        assert_eq!(
            refusal(ScanAction::Identify, &unknown)
                .map(|r| r.code)
                .as_deref(),
            Some("UNKNOWN_CODE")
        );
        let gtin = ScanFacts {
            sku_found: false,
            ..pack()
        };
        assert_eq!(
            refusal(ScanAction::Identify, &gtin)
                .map(|r| r.code)
                .as_deref(),
            Some("UNKNOWN_GTIN")
        );
    }

    #[test]
    fn request_checks() {
        let base = ScanInput {
            branch: BranchId::new(),
            raw: "H2-PICK-A01-1A\r\n".into(),
            entry: ScanEntry::Scanned,
            action: ScanAction::Identify,
            device: None,
            from_location: None,
            to_location: None,
            quantity: None,
            bucket: None,
        };
        assert_eq!(
            scan_request(&base).map(|r| r.raw).ok().as_deref(),
            Some("H2-PICK-A01-1A")
        );
        let mv = ScanInput {
            action: ScanAction::Move,
            ..base.clone()
        };
        let Err(AppError::Validation(errors)) = scan_request(&mv) else {
            panic!("a move without locations was accepted");
        };
        assert_eq!(errors.len(), 3);
        assert!(
            handling_values(&HandlingInput {
                storage_min_tenths_c: Some(20),
                ..HandlingInput::default()
            })
            .is_err()
        );
        assert!(pack_level_values("pack", Some("pack"), None).is_err());
        assert!(pack_level_values("pack", Some("case"), Some("pallet")).is_ok());
    }
}
