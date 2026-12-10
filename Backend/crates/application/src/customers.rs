//! Customer use cases (plan `sales-customers`, phase 1).
//!
//! `customers.read` at any granted branch reads every customer of the organization, because
//! telesales at the main warehouse serve branch customers. Creating and editing need
//! `customers.manage` at the customer's home branch (and at the new one when it moves); a
//! walk-in account, which has no home branch, needs it at any branch. Holding and releasing
//! need `customers.hold` at the home branch; blocking and unblocking `customers.block`.
//!
//! A new or edited customer sharing a phone, a KRA PIN or a name (legal words dropped) with
//! another is refused with `POSSIBLE_DUPLICATE` and the candidates, until the caller confirms
//! it is a different customer.

use medina_domain::identity::Permission;
use medina_domain::pricing::PriceLevel;
use medina_domain::sales::customers::{
    self, AddressLines, Contact, ContactPurpose, CustomerError, CustomerStatus, CustomerType,
    MAX_ADDRESSES, MAX_CONTACTS, PaymentTerms, Weekday,
};
use medina_domain::shared::ids::{BranchId, CustomerId, DeliveryRouteId};
use serde_json::json;

use crate::catalogue::list_text;
use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::customers::{
    CreateOutcome, Customer, CustomerFields, CustomerFilter, CustomerStore, CustomerSummary,
    DeliveryRoute, DuplicateCandidate, DuplicateProbe, NewAddress,
};
use crate::ports::store::{AuditEvent, AuditFilter, AuditStore};

/// A contact as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactInput {
    pub name: String,
    pub purpose: ContactPurpose,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub is_primary: bool,
}

/// A delivery address as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressInput {
    pub label: String,
    pub address: String,
    pub town: Option<String>,
    pub route_id: Option<DeliveryRouteId>,
    pub delivery_days: Vec<Weekday>,
    pub is_default: bool,
}

/// A customer as typed, for creating or editing one (an edit replaces every field).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerInput {
    pub name: String,
    pub customer_type: CustomerType,
    pub kra_pin: Option<String>,
    pub ppb_licence: Option<String>,
    pub home_branch_id: Option<BranchId>,
    pub price_level: PriceLevel,
    pub payment_terms: PaymentTerms,
    pub notes: Option<String>,
    pub legacy_code: Option<String>,
    pub contacts: Vec<ContactInput>,
    pub addresses: Vec<AddressInput>,
    /// The caller saw the possible duplicates and says this is a different customer.
    pub confirm_not_duplicate: bool,
}

fn push(errors: &mut Vec<FieldError>, prefix: &str, e: CustomerError) {
    errors.push(FieldError {
        field: format!("{prefix}{}", e.field),
        message: e.message.into(),
    });
}

/// Every field of a customer that is wrong, or the fields to write.
pub fn customer_fields(input: &CustomerInput) -> AppResult<CustomerFields> {
    let mut errors = Vec::new();
    let name = medina_domain::organization::display_name("name", &input.name)
        .map_err(|e| {
            errors.push(FieldError {
                field: "name".into(),
                message: e.to_string(),
            })
        })
        .ok();
    let mut opt = |r: Result<Option<String>, CustomerError>| {
        r.map_err(|e| push(&mut errors, "", e)).ok().flatten()
    };
    let kra_pin = opt(customers::kra_pin(input.kra_pin.as_deref()));
    let ppb_licence = opt(customers::ppb_licence(input.ppb_licence.as_deref()));
    let notes = opt(customers::notes(input.notes.as_deref()));
    let legacy_code = opt(customers::legacy_code(input.legacy_code.as_deref()));
    if let Err(e) =
        customers::home_branch_required(input.customer_type, input.home_branch_id.is_some())
    {
        push(&mut errors, "", e);
    }

    if input.contacts.len() > MAX_CONTACTS {
        errors.push(FieldError {
            field: "contacts".into(),
            message: format!("a customer has at most {MAX_CONTACTS} contacts"),
        });
    }
    let contacts: Vec<Contact> = input
        .contacts
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            Contact::parse(
                &c.name,
                c.purpose,
                c.phone.as_deref(),
                c.email.as_deref(),
                c.is_primary,
            )
            .map_err(|e| push(&mut errors, &format!("contacts[{i}]."), e))
            .ok()
        })
        .collect();
    if let Some(i) = customers::second_primary(&contacts) {
        errors.push(FieldError {
            field: format!("contacts[{i}].is_primary"),
            message: "another contact is already primary for this purpose".into(),
        });
    }

    if input.addresses.len() > MAX_ADDRESSES {
        errors.push(FieldError {
            field: "addresses".into(),
            message: format!("a customer has at most {MAX_ADDRESSES} addresses"),
        });
    }
    let flagged: Vec<usize> = input
        .addresses
        .iter()
        .enumerate()
        .filter(|(_, a)| a.is_default)
        .map(|(i, _)| i)
        .collect();
    let default = customers::default_address(input.addresses.len(), &flagged)
        .map_err(|e| push(&mut errors, "addresses.", e))
        .ok()
        .flatten();
    let addresses: Vec<NewAddress> = input
        .addresses
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            AddressLines::parse(&a.label, &a.address, a.town.as_deref(), &a.delivery_days)
                .map_err(|e| push(&mut errors, &format!("addresses[{i}]."), e))
                .ok()
                .map(|lines| NewAddress {
                    lines,
                    route_id: a.route_id,
                    is_default: default == Some(i),
                })
        })
        .collect();

    match name {
        Some(name) if errors.is_empty() => Ok(CustomerFields {
            name_key: customers::name_key(&name),
            name,
            customer_type: input.customer_type,
            kra_pin,
            ppb_licence,
            home_branch_id: input.home_branch_id,
            price_level: input.price_level,
            payment_terms: input.payment_terms,
            notes,
            legacy_code,
            contacts,
            addresses,
        }),
        _ => Err(AppError::Validation(errors)),
    }
}

pub(crate) fn probe_of(fields: &CustomerFields, exclude: Option<CustomerId>) -> DuplicateProbe {
    let mut phones: Vec<String> = fields
        .contacts
        .iter()
        .filter_map(|c| c.phone_normalized.clone())
        .collect();
    phones.sort();
    phones.dedup();
    DuplicateProbe {
        name_key: fields.name_key.clone(),
        kra_pin: fields.kra_pin.clone(),
        phones,
        exclude,
    }
}

/// `POSSIBLE_DUPLICATE` with the candidates.
fn possible_duplicates(candidates: Vec<DuplicateCandidate>) -> AppError {
    AppError::NeedsConfirmation {
        code: "POSSIBLE_DUPLICATE",
        message: format!(
            "{} other customer(s) may be the same business; check them, or confirm this is a \
             different customer",
            candidates.len()
        ),
        details: json!({ "candidates": candidates }),
    }
}

/// Reads every customer: `customers.read` at one granted branch at least.
fn require_read(principal: &Principal) -> AppResult<()> {
    principal.require_somewhere(Permission::CustomersRead)
}

/// `permission` at the customer's home branch, or anywhere for a walk-in account.
fn require_for(
    principal: &Principal,
    permission: Permission,
    home: Option<BranchId>,
) -> AppResult<()> {
    match home {
        Some(branch) => principal.require_at(permission, branch),
        None => principal.require_somewhere(permission),
    }
}

pub async fn create_customer<S: CustomerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &CustomerInput,
    synthetic: bool,
) -> AppResult<Customer> {
    principal.require_somewhere(Permission::CustomersManage)?;
    let fields = customer_fields(input)?;
    require_for(
        principal,
        Permission::CustomersManage,
        fields.home_branch_id,
    )?;
    let probe = (!input.confirm_not_duplicate).then(|| probe_of(&fields, None));
    match store
        .create_customer(
            &principal.command(request_id, Some(idempotency)),
            &fields,
            synthetic,
            probe.as_ref(),
        )
        .await?
    {
        CreateOutcome::Created(customer) => Ok(*customer),
        CreateOutcome::PossibleDuplicates(candidates) => Err(possible_duplicates(candidates)),
    }
}

pub async fn update_customer<S: CustomerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: CustomerId,
    expected_version: i32,
    input: &CustomerInput,
) -> AppResult<Customer> {
    principal.require_somewhere(Permission::CustomersManage)?;
    let before = get_customer(store, principal, id).await?;
    require_for(
        principal,
        Permission::CustomersManage,
        before.home_branch_id,
    )?;
    let fields = customer_fields(input)?;
    if fields.home_branch_id != before.home_branch_id {
        require_for(
            principal,
            Permission::CustomersManage,
            fields.home_branch_id,
        )?;
    }
    if before.version != expected_version {
        return Err(AppError::VersionConflict);
    }
    if !input.confirm_not_duplicate {
        let candidates = store
            .find_duplicates(principal.organization_id(), &probe_of(&fields, Some(id)))
            .await?;
        if !candidates.is_empty() {
            return Err(possible_duplicates(candidates));
        }
    }
    store
        .update_customer(
            &principal.command(request_id, None),
            id,
            expected_version,
            &fields,
        )
        .await
}

/// Holds, releases, blocks or unblocks a customer, with a reason.
pub async fn set_status<S: CustomerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: CustomerId,
    expected_version: i32,
    status: CustomerStatus,
    reason: &str,
) -> AppResult<Customer> {
    let before = get_customer(store, principal, id).await?;
    let (reason, permission) = customers::status_change(before.status, status, reason)
        .map_err(|e| AppError::field(e.field, e.message))?;
    require_for(principal, permission, before.home_branch_id)?;
    store
        .set_status(
            &principal.command(request_id, None),
            id,
            expected_version,
            status,
            &reason,
        )
        .await
}

pub async fn get_customer<S: CustomerStore>(
    store: &S,
    principal: &Principal,
    id: CustomerId,
) -> AppResult<Customer> {
    require_read(principal)?;
    store
        .get_customer(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("customer"))
}

pub async fn list_customers<S: CustomerStore>(
    store: &S,
    principal: &Principal,
    filter: &CustomerFilter,
    page: Page,
) -> AppResult<Paged<CustomerSummary>> {
    require_read(principal)?;
    let text = list_text(filter.text.as_deref())?;
    let filter = CustomerFilter {
        phone_digits: text.and_then(customers::phone_search),
        text: text.map(str::to_owned),
        ..filter.clone()
    };
    store
        .list_customers(principal.organization_id(), &filter, page)
        .await
}

/// Possible duplicates of a customer being typed, for the form's warning before saving.
/// Values that are not yet a valid KRA PIN or phone number are left out, not refused.
pub async fn find_duplicates<S: CustomerStore>(
    store: &S,
    principal: &Principal,
    name: Option<&str>,
    kra_pin: Option<&str>,
    phones: &[String],
    exclude: Option<CustomerId>,
) -> AppResult<Vec<DuplicateCandidate>> {
    require_read(principal)?;
    let mut phones: Vec<String> = phones
        .iter()
        .filter_map(|p| customers::normalize_phone(p).ok())
        .collect();
    phones.sort();
    phones.dedup();
    let probe = DuplicateProbe {
        name_key: name.map(customers::name_key).unwrap_or_default(),
        kra_pin: customers::kra_pin(kra_pin).ok().flatten(),
        phones,
        exclude,
    };
    if probe.name_key.is_empty() && probe.kra_pin.is_none() && probe.phones.is_empty() {
        return Ok(Vec::new());
    }
    store
        .find_duplicates(principal.organization_id(), &probe)
        .await
}

/// What happened to a customer, newest first: the audit events about it.
pub async fn history<S: CustomerStore + AuditStore>(
    store: &S,
    principal: &Principal,
    id: CustomerId,
    page: Page,
) -> AppResult<Paged<AuditEvent>> {
    get_customer(store, principal, id).await?;
    store
        .list_audit_events(
            principal.organization_id(),
            &AuditFilter {
                object_type: Some("customer".into()),
                object_id: Some(id.as_uuid()),
                actor_user_id: None,
            },
            page,
        )
        .await
}

pub async fn list_routes<S: CustomerStore>(
    store: &S,
    principal: &Principal,
    branch: Option<BranchId>,
) -> AppResult<Vec<DeliveryRoute>> {
    require_read(principal)?;
    store.list_routes(principal.organization_id(), branch).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> CustomerInput {
        CustomerInput {
            name: " Coast Care Pharmacy Ltd ".into(),
            customer_type: CustomerType::Pharmacy,
            kra_pin: Some("p051234567x".into()),
            ppb_licence: None,
            home_branch_id: Some(BranchId::new()),
            price_level: PriceLevel::Wholesale,
            payment_terms: PaymentTerms::Days30,
            notes: Some("  ".into()),
            legacy_code: None,
            contacts: vec![ContactInput {
                name: "Amina Hassan".into(),
                purpose: ContactPurpose::Orders,
                phone: Some("0712 345 678".into()),
                email: None,
                is_primary: true,
            }],
            addresses: vec![
                AddressInput {
                    label: "Main shop".into(),
                    address: "Links Road, Nyali".into(),
                    town: Some("Mombasa".into()),
                    route_id: None,
                    delivery_days: vec![Weekday::Fri, Weekday::Tue],
                    is_default: false,
                },
                AddressInput {
                    label: "Mtwapa outlet".into(),
                    address: "Malindi Road".into(),
                    town: None,
                    route_id: None,
                    delivery_days: vec![],
                    is_default: false,
                },
            ],
            confirm_not_duplicate: false,
        }
    }

    fn fields(result: AppResult<impl std::fmt::Debug>) -> Vec<String> {
        match result {
            Err(AppError::Validation(fields)) => fields.into_iter().map(|f| f.field).collect(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_customer_is_checked_and_put_in_stored_form() {
        let f = customer_fields(&input()).expect("fields");
        assert_eq!(f.name, "Coast Care Pharmacy Ltd");
        assert_eq!(f.name_key, "coast care pharmacy");
        assert_eq!(f.kra_pin.as_deref(), Some("P051234567X"));
        assert_eq!(f.notes, None);
        assert_eq!(
            f.contacts[0].phone_normalized.as_deref(),
            Some("+254712345678")
        );
        assert_eq!(
            f.addresses.iter().map(|a| a.is_default).collect::<Vec<_>>(),
            [true, false],
            "the first address is the default when none is chosen"
        );
        assert_eq!(probe_of(&f, None).phones, ["+254712345678"]);
    }

    #[test]
    fn every_wrong_field_is_named() {
        let mut bad = input();
        bad.name = " ".into();
        bad.customer_type = CustomerType::Clinic;
        bad.home_branch_id = None;
        bad.kra_pin = Some("123".into());
        bad.contacts.push(ContactInput {
            name: "Second".into(),
            purpose: ContactPurpose::Orders,
            phone: Some("12".into()),
            email: None,
            is_primary: true,
        });
        bad.addresses[0].is_default = true;
        bad.addresses[1].is_default = true;
        assert_eq!(
            fields(customer_fields(&bad)),
            [
                "name",
                "kra_pin",
                "home_branch_id",
                "contacts[1].phone",
                "addresses.is_default"
            ]
        );
        let mut twice = input();
        twice.contacts.push(twice.contacts[0].clone());
        assert_eq!(fields(customer_fields(&twice)), ["contacts[1].is_primary"]);
    }

    #[test]
    fn a_walk_in_account_needs_no_home_branch() {
        let mut walk_in = input();
        walk_in.customer_type = CustomerType::WalkIn;
        walk_in.home_branch_id = None;
        assert!(customer_fields(&walk_in).is_ok());
    }
}
