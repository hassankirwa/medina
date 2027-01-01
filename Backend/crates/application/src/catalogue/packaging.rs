//! Packaging rules: units, conversions, barcodes and aliases (increment 2b, ADR 0010).
//!
//! The store reads what needs the database (the SKU's status and base unit, other rows with
//! the same barcode) under lock and calls these rules, so API, worker and import share them.

use std::str::FromStr;

use medina_domain::catalogue::lifecycle::{CatalogueEntity, CatalogueStatus};
use medina_domain::catalogue::packaging::{
    Conversion, DiscreteQuantity, QuantityError, UnitCode, UnitRules, UnitUse,
};
use medina_domain::identity::Permission;
use medina_domain::shared::ids::SkuId;
use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::catalogue::{ApprovedUnit, CatalogueStore};

/// Maps a quantity error to its API meaning: a fraction of a discrete unit is
/// `QUANTITY_PRECISION`; a unit not allowed for the use, or off its ordering multiple, is
/// `INVALID_UOM` (break-pack is disabled, BD-03); the rest are malformed fields.
pub fn quantity_error(error: QuantityError) -> AppError {
    let message = error.to_string();
    match error {
        QuantityError::Precision { field } => AppError::InvalidValue {
            code: "QUANTITY_PRECISION",
            field: field.into(),
            message,
        },
        QuantityError::UnitNotAllowed { .. } => invalid_uom("unit", message),
        QuantityError::NotMultiple { .. } => invalid_uom("quantity", message),
        QuantityError::Malformed { field }
        | QuantityError::NotPositive { field }
        | QuantityError::Overflow { field } => AppError::field(field, message),
    }
}

/// A unit that does not exist or cannot be used where it was given.
pub fn invalid_uom(field: &str, message: impl Into<String>) -> AppError {
    AppError::InvalidValue {
        code: "INVALID_UOM",
        field: field.into(),
        message: message.into(),
    }
}

pub fn duplicate_barcode() -> AppError {
    AppError::Duplicate {
        code: "DUPLICATE_BARCODE",
        message: "this barcode is already approved or awaiting review in the organization".into(),
    }
}

/// The base unit is frozen once the SKU leaves draft (ADR 0010): units, barcodes and, from
/// increment 3, stock postings count in it. Checked before the general draft-only rule so the
/// caller learns why.
pub fn decide_base_unit_change(
    status: CatalogueStatus,
    before: &str,
    after: &str,
) -> AppResult<()> {
    if before == after || status == CatalogueStatus::Draft {
        return Ok(());
    }
    Err(AppError::Precondition {
        code: "BASE_UNIT_LOCKED",
        message: format!(
            "the base unit cannot change once the SKU is {status}; draft a new SKU instead"
        ),
    })
}

/// A draft SKU an import made already has its units, which count in its base unit.
pub fn base_unit_change_with_units() -> AppError {
    AppError::Precondition {
        code: "BASE_UNIT_LOCKED",
        message: "the base unit cannot change while the SKU has units that count in it; draft a \
                  new SKU instead"
            .into(),
    }
}

/// Units are added to an approved SKU only. A SKU in draft or review may still change its
/// base unit, which would silently change what every unit converts to. An import drafts a
/// new SKU together with its unit; that SKU's base unit is then fixed
/// ([`base_unit_change_with_units`]).
pub fn ensure_sku_takes_units(status: CatalogueStatus) -> AppResult<()> {
    if status == CatalogueStatus::Approved {
        return Ok(());
    }
    Err(AppError::Precondition {
        code: "INCOMPLETE_RECORD",
        message: format!("units are added to an approved SKU; this SKU is {status}"),
    })
}

/// The base unit's own row (which carries its sale rules) is exactly one base unit.
pub fn check_unit_factor(is_base_unit: bool, conversion: Conversion) -> AppResult<()> {
    if is_base_unit && conversion != Conversion::BASE {
        return Err(invalid_uom(
            "numerator",
            "the SKU's base unit converts to exactly 1 base unit",
        ));
    }
    Ok(())
}

/// A new version is drafted for the same SKU and unit; moving it would leave the old
/// version's history under the wrong unit.
pub fn ensure_same_unit(before: (SkuId, &str), after: (SkuId, &UnitCode)) -> AppResult<()> {
    if before.0 != after.0 {
        return Err(AppError::field(
            "sku_id",
            "cannot change; draft a unit on the other SKU",
        ));
    }
    if before.1 != after.1.as_str() {
        return Err(AppError::field(
            "unit_code",
            "cannot change; draft the other unit instead",
        ));
    }
    Ok(())
}

/// A scan must find one SKU. The database allows one approved row per key; drafts do not
/// reserve one there, so a code that is approved or pending elsewhere is refused here.
/// `others` are the statuses of other barcodes with the same lookup key.
pub fn ensure_barcode_free(others: &[CatalogueStatus]) -> AppResult<()> {
    if others.iter().any(|s| *s != CatalogueStatus::Inactive) {
        return Err(duplicate_barcode());
    }
    Ok(())
}

/// Kinds whose list can be narrowed to one parent: SKUs by product, units and barcodes by
/// SKU, aliases by owner.
pub fn accepts_parent_filter(entity: CatalogueEntity) -> bool {
    matches!(
        entity,
        CatalogueEntity::Sku
            | CatalogueEntity::SkuUom
            | CatalogueEntity::Barcode
            | CatalogueEntity::Alias
    )
}

/// A quantity in an entered unit, converted exactly to the base unit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConvertedQuantity {
    pub sku_id: SkuId,
    pub unit_code: String,
    pub unit_use: UnitUse,
    pub quantity: u64,
    /// The unit version used; increment 3 snapshots it on stock documents.
    pub conversion_version: i32,
    pub numerator: u32,
    pub denominator: u32,
    pub base_unit: String,
    pub base_quantity: u64,
}

/// Converts with an approved unit: the use must be allowed, the quantity a whole multiple of
/// the ordering multiple, and the result exact. Nothing is rounded.
pub fn convert(
    unit: &ApprovedUnit,
    unit_use: UnitUse,
    quantity: DiscreteQuantity,
) -> AppResult<ConvertedQuantity> {
    let uom = &unit.uom;
    let stored = |e: medina_domain::catalogue::CatalogueError| {
        AppError::internal(format!("stored unit {} is invalid: {e}", uom.id))
    };
    let rules = UnitRules::new(
        uom.can_sell,
        uom.can_purchase,
        u64::from(uom.order_multiple),
    )
    .map_err(stored)?;
    rules.check(unit_use, quantity).map_err(quantity_error)?;
    let conversion =
        Conversion::new(u64::from(uom.numerator), u64::from(uom.denominator)).map_err(stored)?;
    let base = conversion.to_base(quantity).map_err(quantity_error)?;
    Ok(ConvertedQuantity {
        sku_id: uom.sku_id,
        unit_code: uom.unit_code.clone(),
        unit_use,
        quantity: quantity.get(),
        conversion_version: uom.conversion_version,
        numerator: conversion.numerator(),
        denominator: conversion.denominator(),
        base_unit: unit.base_unit.clone(),
        base_quantity: base.get(),
    })
}

/// How many base units `quantity` of `unit` is, with the unit's approved version. Requires
/// `catalogue.read`. A SKU or unit that is not approved (or not in the organization) is
/// `INVALID_UOM`: operational users only ever trade in approved units.
pub async fn convert_quantity<S: CatalogueStore>(
    store: &S,
    principal: &Principal,
    sku: SkuId,
    unit: &str,
    quantity: &str,
    unit_use: &str,
) -> AppResult<ConvertedQuantity> {
    principal.require(Permission::CatalogueRead)?;
    let unit = UnitCode::parse("unit", unit)?;
    let unit_use = UnitUse::from_str(unit_use)?;
    let quantity = DiscreteQuantity::parse("quantity", quantity).map_err(quantity_error)?;
    let approved = store
        .approved_unit(principal.organization_id(), sku, &unit)
        .await?
        .ok_or_else(|| invalid_uom("unit", format!("the SKU has no approved unit `{unit}`")))?;
    convert(&approved, unit_use, quantity)
}

#[cfg(test)]
mod tests {
    use medina_domain::shared::ids::{SkuUomId, UserId};
    use time::OffsetDateTime;

    use super::*;
    use crate::ports::catalogue::{RecordState, SkuUom};

    fn code(error: AppError) -> (&'static str, String) {
        match error {
            AppError::InvalidValue { code, field, .. } => (code, field),
            AppError::Precondition { code, .. } | AppError::Duplicate { code, .. } => {
                (code, String::new())
            }
            AppError::Validation(fields) => ("VALIDATION_FAILED", fields[0].field.clone()),
            other => panic!("unexpected error {other:?}"),
        }
    }

    fn pack(can_sell: bool, order_multiple: u32) -> ApprovedUnit {
        let now = OffsetDateTime::now_utc();
        let user = UserId::new();
        ApprovedUnit {
            base_unit: "capsule".into(),
            uom: SkuUom {
                id: SkuUomId::new(),
                sku_id: SkuId::new(),
                unit_code: "pack".into(),
                conversion_version: 2,
                numerator: 100,
                denominator: 1,
                can_sell,
                can_purchase: true,
                order_multiple,
                description: None,
                state: RecordState {
                    status: CatalogueStatus::Approved,
                    version: 3,
                    created_by: user,
                    created_at: now,
                    updated_by: user,
                    updated_at: now,
                    submitted_by: Some(user),
                    submitted_at: Some(now),
                    approved_by: Some(UserId::new()),
                    approved_at: Some(now),
                },
            },
        }
    }

    fn qty(raw: &str) -> DiscreteQuantity {
        DiscreteQuantity::parse("quantity", raw).unwrap()
    }

    #[test]
    fn quantity_errors_keep_their_codes() {
        let precision = DiscreteQuantity::parse("quantity", "2.5").unwrap_err();
        assert_eq!(
            code(quantity_error(precision)),
            ("QUANTITY_PRECISION", "quantity".into())
        );
        let malformed = DiscreteQuantity::parse("quantity", "1e3").unwrap_err();
        assert_eq!(
            code(quantity_error(malformed)),
            ("VALIDATION_FAILED", "quantity".into())
        );
        assert_eq!(
            code(quantity_error(QuantityError::UnitNotAllowed {
                unit_use: UnitUse::Sale
            })),
            ("INVALID_UOM", "unit".into())
        );
        assert_eq!(
            code(quantity_error(QuantityError::NotMultiple { multiple: 5 })),
            ("INVALID_UOM", "quantity".into())
        );
    }

    #[test]
    fn ten_packs_are_a_thousand_capsules_with_the_version_used() {
        let out = convert(&pack(true, 1), UnitUse::Sale, qty("10")).unwrap();
        assert_eq!(out.base_quantity, 1_000);
        assert_eq!(out.base_unit, "capsule");
        assert_eq!(out.conversion_version, 2);
        assert_eq!((out.numerator, out.denominator), (100, 1));
    }

    #[test]
    fn break_pack_rules_are_enforced() {
        assert_eq!(
            code(convert(&pack(false, 1), UnitUse::Sale, qty("1")).unwrap_err()),
            ("INVALID_UOM", "unit".into())
        );
        assert!(convert(&pack(false, 1), UnitUse::Purchase, qty("1")).is_ok());
        assert_eq!(
            code(convert(&pack(true, 5), UnitUse::Purchase, qty("12")).unwrap_err()),
            ("INVALID_UOM", "quantity".into())
        );
        assert!(convert(&pack(true, 5), UnitUse::Purchase, qty("15")).is_ok());
    }

    #[test]
    fn the_base_unit_freezes_when_the_sku_leaves_draft() {
        assert!(decide_base_unit_change(CatalogueStatus::Draft, "tablet", "capsule").is_ok());
        for status in [
            CatalogueStatus::InReview,
            CatalogueStatus::Approved,
            CatalogueStatus::Inactive,
        ] {
            assert_eq!(
                code(decide_base_unit_change(status, "tablet", "capsule").unwrap_err()).0,
                "BASE_UNIT_LOCKED"
            );
            assert!(decide_base_unit_change(status, "tablet", "tablet").is_ok());
        }
    }

    #[test]
    fn units_go_on_approved_skus_and_the_base_unit_is_one() {
        assert!(ensure_sku_takes_units(CatalogueStatus::Approved).is_ok());
        for status in [
            CatalogueStatus::Draft,
            CatalogueStatus::InReview,
            CatalogueStatus::Inactive,
        ] {
            assert_eq!(
                code(ensure_sku_takes_units(status).unwrap_err()).0,
                "INCOMPLETE_RECORD"
            );
        }
        let hundred = Conversion::for_discrete_base(100, 1).unwrap();
        assert_eq!(
            code(check_unit_factor(true, hundred).unwrap_err()),
            ("INVALID_UOM", "numerator".into())
        );
        assert!(check_unit_factor(true, Conversion::BASE).is_ok());
        assert!(check_unit_factor(false, hundred).is_ok());
        assert!(check_unit_factor(false, Conversion::BASE).is_ok());
    }

    #[test]
    fn a_unit_version_keeps_its_sku_and_unit() {
        let sku = SkuId::new();
        let pack = UnitCode::parse("unit_code", "pack").unwrap();
        let carton = UnitCode::parse("unit_code", "carton").unwrap();
        assert!(ensure_same_unit((sku, "pack"), (sku, &pack)).is_ok());
        assert_eq!(
            code(ensure_same_unit((sku, "pack"), (sku, &carton)).unwrap_err()).1,
            "unit_code"
        );
        assert_eq!(
            code(ensure_same_unit((sku, "pack"), (SkuId::new(), &pack)).unwrap_err()).1,
            "sku_id"
        );
    }

    #[test]
    fn a_barcode_is_free_only_when_every_other_use_is_retired() {
        assert!(ensure_barcode_free(&[]).is_ok());
        assert!(ensure_barcode_free(&[CatalogueStatus::Inactive]).is_ok());
        for taken in [
            CatalogueStatus::Draft,
            CatalogueStatus::InReview,
            CatalogueStatus::Approved,
        ] {
            assert_eq!(
                code(ensure_barcode_free(&[CatalogueStatus::Inactive, taken]).unwrap_err()).0,
                "DUPLICATE_BARCODE"
            );
        }
    }

    #[test]
    fn only_child_lists_filter_by_parent() {
        for entity in CatalogueEntity::ALL {
            assert_eq!(
                accepts_parent_filter(*entity),
                matches!(
                    entity,
                    CatalogueEntity::Sku
                        | CatalogueEntity::SkuUom
                        | CatalogueEntity::Barcode
                        | CatalogueEntity::Alias
                ),
                "{entity}"
            );
        }
    }
}
