//! Procurement use cases (increment 7, ADR 0013): suppliers and what they sell.
//!
//! `procurement.supplier.manage` writes; it or `procurement.po.read` reads. Every change is
//! versioned and audited by the store.

use medina_domain::catalogue::packaging::UnitCode;
use medina_domain::identity::Permission;
use medina_domain::organization::{Code, display_name};
use medina_domain::procurement::{
    Contact, MAX_CONTACTS, ProcurementError, block_reason, payment_terms, supplier_item_code,
};
use medina_domain::shared::ids::{SkuId, SupplierId, SupplierItemId};

use crate::catalogue::list_text;
use crate::catalogue::search::search_query;
use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::procurement::{
    NewSupplier, NewSupplierItem, ProcurementStore, Supplier, SupplierChanges, SupplierFilter,
    SupplierItem, SupplierItemChanges, SupplierOffer,
};

/// Offers per search when the caller does not say, and the most.
const DEFAULT_OFFERS: u32 = 10;
const MAX_OFFERS: u32 = 50;

/// A contact as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContactInput {
    pub name: String,
    pub role: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
}

/// A supplier as typed, for creating one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SupplierInput {
    pub code: String,
    pub name: String,
    pub payment_terms_days: Option<i32>,
    pub synthetic: bool,
    pub contacts: Vec<ContactInput>,
}

/// Changes as typed; `None` leaves a field as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SupplierEdit {
    pub name: Option<String>,
    pub payment_terms_days: Option<i32>,
    pub blocked: Option<bool>,
    pub blocked_reason: Option<String>,
    pub active: Option<bool>,
    pub contacts: Option<Vec<ContactInput>>,
}

fn field(e: ProcurementError) -> FieldError {
    FieldError {
        field: e.field.into(),
        message: e.message.into(),
    }
}

fn contacts(input: &[ContactInput], errors: &mut Vec<FieldError>) -> Vec<Contact> {
    if input.len() > MAX_CONTACTS {
        errors.push(FieldError {
            field: "contacts".into(),
            message: format!("a supplier has at most {MAX_CONTACTS} contacts"),
        });
    }
    input
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            Contact::parse(
                &c.name,
                c.role.as_deref(),
                c.phone.as_deref(),
                c.email.as_deref(),
            )
            .map_err(|e| {
                errors.push(FieldError {
                    field: format!("contacts[{i}].{}", e.field),
                    message: e.message.into(),
                })
            })
            .ok()
        })
        .collect()
}

fn checked<T>(value: T, errors: Vec<FieldError>) -> AppResult<T> {
    if errors.is_empty() {
        Ok(value)
    } else {
        Err(AppError::Validation(errors))
    }
}

/// Every field of a new supplier that is wrong, or the supplier to create.
pub fn new_supplier(input: &SupplierInput) -> AppResult<NewSupplier> {
    let mut errors = Vec::new();
    let code = Code::parse("code", &input.code)
        .map_err(|e| {
            errors.push(FieldError {
                field: "code".into(),
                message: e.to_string(),
            })
        })
        .ok();
    let name = display_name("name", &input.name)
        .map_err(|e| {
            errors.push(FieldError {
                field: "name".into(),
                message: e.to_string(),
            })
        })
        .ok();
    let terms = payment_terms(input.payment_terms_days)
        .map_err(|e| errors.push(field(e)))
        .ok()
        .flatten();
    let contacts = contacts(&input.contacts, &mut errors);
    match (code, name) {
        (Some(code), Some(name)) if errors.is_empty() => Ok(NewSupplier {
            code,
            name,
            payment_terms_days: terms,
            synthetic: input.synthetic,
            contacts,
        }),
        _ => Err(AppError::Validation(errors)),
    }
}

/// Every field of an edit that is wrong, or the changes to make.
pub fn supplier_changes(edit: &SupplierEdit) -> AppResult<SupplierChanges> {
    let mut errors = Vec::new();
    let name = edit.name.as_deref().and_then(|n| {
        display_name("name", n)
            .map_err(|e| {
                errors.push(FieldError {
                    field: "name".into(),
                    message: e.to_string(),
                })
            })
            .ok()
    });
    let payment_terms_days = payment_terms(edit.payment_terms_days)
        .map_err(|e| errors.push(field(e)))
        .ok()
        .flatten();
    let block = match (edit.blocked, edit.blocked_reason.as_deref()) {
        (None, None) => None,
        (None, Some(_)) => {
            errors.push(FieldError {
                field: "blocked_reason".into(),
                message: "is given with `blocked: true`".into(),
            });
            None
        }
        (Some(blocked), reason) => block_reason(blocked, reason)
            .map_err(|e| errors.push(field(e)))
            .ok()
            .map(|r| (blocked, r)),
    };
    let contacts = edit.contacts.as_deref().map(|c| contacts(c, &mut errors));
    let changes = SupplierChanges {
        name,
        payment_terms_days,
        block,
        active: edit.active,
        contacts,
    };
    if errors.is_empty() && changes.is_empty() {
        errors.push(FieldError {
            field: "body".into(),
            message: "no changes supplied".into(),
        });
    }
    checked(changes, errors)
}

/// Who may read suppliers: those who keep them, and those who read purchase orders.
fn require_read(principal: &Principal) -> AppResult<()> {
    principal
        .require(Permission::SupplierManage)
        .or_else(|_| principal.require(Permission::PurchaseOrderRead))
}

pub async fn create_supplier<S: ProcurementStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &SupplierInput,
) -> AppResult<Supplier> {
    principal.require(Permission::SupplierManage)?;
    let new = new_supplier(input)?;
    store
        .create_supplier(&principal.command(request_id, Some(idempotency)), &new)
        .await
}

pub async fn update_supplier<S: ProcurementStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SupplierId,
    expected_version: i32,
    edit: &SupplierEdit,
) -> AppResult<Supplier> {
    principal.require(Permission::SupplierManage)?;
    let changes = supplier_changes(edit)?;
    store
        .update_supplier(
            &principal.command(request_id, None),
            id,
            expected_version,
            &changes,
        )
        .await
}

pub async fn get_supplier<S: ProcurementStore>(
    store: &S,
    principal: &Principal,
    id: SupplierId,
) -> AppResult<Supplier> {
    require_read(principal)?;
    store
        .get_supplier(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("supplier"))
}

pub async fn list_suppliers<S: ProcurementStore>(
    store: &S,
    principal: &Principal,
    filter: &SupplierFilter,
    page: Page,
) -> AppResult<Paged<Supplier>> {
    require_read(principal)?;
    let filter = SupplierFilter {
        text: list_text(filter.text.as_deref())?.map(str::to_owned),
        ..filter.clone()
    };
    store
        .list_suppliers(principal.organization_id(), &filter, page)
        .await
}

/// An item as typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ItemInput {
    pub sku_id: SkuId,
    pub unit_code: String,
    pub supplier_item_code: Option<String>,
    pub preferred: bool,
}

pub async fn create_item<S: ProcurementStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    supplier: SupplierId,
    input: &ItemInput,
) -> AppResult<SupplierItem> {
    principal.require(Permission::SupplierManage)?;
    let mut errors = Vec::new();
    let unit = UnitCode::parse("unit_code", &input.unit_code)
        .map_err(|e| {
            errors.push(FieldError {
                field: "unit_code".into(),
                message: e.to_string(),
            })
        })
        .ok();
    let code = supplier_item_code(input.supplier_item_code.as_deref())
        .map_err(|e| errors.push(field(e)))
        .ok()
        .flatten();
    let Some(unit) = unit.filter(|_| errors.is_empty()) else {
        return Err(AppError::Validation(errors));
    };
    let new = NewSupplierItem {
        supplier,
        sku: input.sku_id,
        unit,
        supplier_item_code: code,
        preferred: input.preferred,
    };
    store
        .create_item(&principal.command(request_id, Some(idempotency)), &new)
        .await
}

#[allow(clippy::too_many_arguments)]
pub async fn update_item<S: ProcurementStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    supplier: SupplierId,
    item: SupplierItemId,
    expected_version: i32,
    supplier_item_code_input: Option<&str>,
    preferred: Option<bool>,
    active: Option<bool>,
) -> AppResult<SupplierItem> {
    principal.require(Permission::SupplierManage)?;
    let changes = SupplierItemChanges {
        supplier_item_code: supplier_item_code(supplier_item_code_input)
            .map_err(|e| AppError::Validation(vec![field(e)]))?,
        preferred,
        active,
    };
    if changes.is_empty() {
        return Err(AppError::field("body", "no changes supplied"));
    }
    store
        .update_item(
            &principal.command(request_id, None),
            supplier,
            item,
            expected_version,
            &changes,
        )
        .await
}

pub async fn list_items<S: ProcurementStore>(
    store: &S,
    principal: &Principal,
    supplier: SupplierId,
    sku: Option<SkuId>,
    page: Page,
) -> AppResult<Paged<SupplierItem>> {
    require_read(principal)?;
    if store
        .get_supplier(principal.organization_id(), supplier)
        .await?
        .is_none()
    {
        return Err(AppError::NotFound("supplier"));
    }
    store
        .list_items(principal.organization_id(), supplier, sku, page)
        .await
}

/// Who sells what is typed: items of every supplier that can be ordered from, by name, stock
/// code, the supplier's own code or unit.
pub async fn search_offers<S: ProcurementStore>(
    store: &S,
    principal: &Principal,
    query: Option<&str>,
    limit: Option<u32>,
) -> AppResult<Vec<SupplierOffer>> {
    require_read(principal)?;
    let words: Vec<String> = search_query(query)?
        .to_lowercase()
        .split_whitespace()
        .map(str::to_owned)
        .collect();
    let limit = limit.unwrap_or(DEFAULT_OFFERS);
    if !(1..=MAX_OFFERS).contains(&limit) {
        return Err(AppError::field(
            "limit",
            format!("must be between 1 and {MAX_OFFERS}"),
        ));
    }
    store
        .search_offers(principal.organization_id(), &words, limit)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(result: AppResult<impl std::fmt::Debug>) -> Vec<String> {
        match result {
            Err(AppError::Validation(fields)) => fields.into_iter().map(|f| f.field).collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_new_supplier_is_checked_field_by_field() {
        let good = SupplierInput {
            code: " syn-sup-1 ".into(),
            name: " Synthetic Supplies ".into(),
            payment_terms_days: Some(30),
            synthetic: true,
            contacts: vec![ContactInput {
                name: "Desk".into(),
                phone: Some("+254 700 000 000".into()),
                ..Default::default()
            }],
        };
        let new = new_supplier(&good).expect("supplier");
        assert_eq!(
            (new.code.as_str(), new.name.as_str(), new.contacts.len()),
            ("SYN-SUP-1", "Synthetic Supplies", 1)
        );
        let bad = SupplierInput {
            code: "-x".into(),
            name: " ".into(),
            payment_terms_days: Some(400),
            synthetic: true,
            contacts: vec![
                ContactInput {
                    name: "Ok".into(),
                    ..Default::default()
                },
                ContactInput {
                    name: "Desk".into(),
                    email: Some("nope".into()),
                    ..Default::default()
                },
            ],
        };
        assert_eq!(
            fields(new_supplier(&bad)),
            ["code", "name", "payment_terms_days", "contacts[1].email"]
        );
        let many = SupplierInput {
            contacts: vec![
                ContactInput {
                    name: "D".into(),
                    ..Default::default()
                };
                MAX_CONTACTS + 1
            ],
            ..good
        };
        assert_eq!(fields(new_supplier(&many)), ["contacts"]);
    }

    #[test]
    fn an_edit_changes_something_and_blocks_with_a_reason() {
        assert_eq!(fields(supplier_changes(&SupplierEdit::default())), ["body"]);
        let block = supplier_changes(&SupplierEdit {
            blocked: Some(true),
            blocked_reason: Some(" Late deliveries ".into()),
            ..Default::default()
        })
        .expect("block");
        assert_eq!(block.block, Some((true, Some("Late deliveries".into()))));
        let unblock = supplier_changes(&SupplierEdit {
            blocked: Some(false),
            ..Default::default()
        })
        .expect("unblock");
        assert_eq!(unblock.block, Some((false, None)));
        assert_eq!(
            fields(supplier_changes(&SupplierEdit {
                blocked: Some(true),
                ..Default::default()
            })),
            ["blocked_reason"]
        );
        assert_eq!(
            fields(supplier_changes(&SupplierEdit {
                blocked_reason: Some("why".into()),
                ..Default::default()
            })),
            ["blocked_reason"]
        );
        let cleared = supplier_changes(&SupplierEdit {
            contacts: Some(vec![]),
            ..Default::default()
        })
        .expect("clear contacts");
        assert_eq!(cleared.contacts, Some(vec![]));
    }
}
