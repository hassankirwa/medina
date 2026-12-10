//! Customer list import (plan `sales-customers`, phase 1b).
//!
//! A file (CSV or a workbook) is checked first and the check is kept as a run: every row
//! comes back ok, a possible duplicate (of a customer already in Medina or of an earlier row
//! of the file), already imported (its legacy code is a customer's: updates are not
//! imported) or an error. Applying the run creates the ok rows, and the duplicate rows the
//! person confirmed as different customers, in one transaction; each row is checked again
//! then. A file is applied once.
//!
//! Checking needs `imports.stage` and `customers.manage` at one branch at least; applying
//! needs `imports.approve` (a head of branch or the super administrator), which creates
//! customers of any home branch. Nobody else needs to approve the run first: like a customer
//! typed in, an imported one is a record, not a decision, and every customer it creates is
//! audited with the run.
//!
//! A credit limit in the file is kept on the row only: limits are set through a limit request
//! once credit control exists (plan phase 2).

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::identity::Permission;
use medina_domain::pricing::PriceLevel;
use medina_domain::sales::customers::{
    ContactPurpose, CustomerType, DocumentStyle, PaymentTerms, Weekday,
};
use medina_domain::shared::amount::PositiveAmount;
use medina_domain::shared::ids::CustomerImportRunId;
use sha2::{Digest, Sha256};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::customers::{AddressInput, ContactInput, CustomerInput, customer_fields, probe_of};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::customer_import::{
    ApplyAction, CustomerImportRow, CustomerImportRun, CustomerImportStore, ImportColumn,
    ImportRowStatus, ImportRunSummary, NewImportRun, RowError,
};
use crate::ports::customers::{CustomerFields, CustomerStore, DeliveryRoute};
use crate::ports::store::{Branch, OrganizationStore};
use crate::price_import::{MAX_IMPORT_BYTES, format_of, read_cells, squash};

/// Most data rows a file may have.
pub const MAX_IMPORT_ROWS: usize = 5000;

/// The fields an import reads, in template order. Only `name` must have a column.
pub const IMPORT_FIELDS: [&str; 18] = [
    "legacy_code",
    "name",
    "customer_type",
    "home_branch_code",
    "price_level",
    "payment_terms",
    "kra_pin",
    "ppb_licence",
    "contact_name",
    "phone",
    "email",
    "address",
    "town",
    "route_code",
    "delivery_days",
    "credit_limit",
    "notes",
    "document_style",
];

/// Other names a column is recognised by (squashed: lower case, letters and digits only).
fn aliases(field: &str) -> &'static [&'static str] {
    match field {
        "legacy_code" => &[
            "legacycode",
            "oldcode",
            "customercode",
            "accountcode",
            "code",
            "custcode",
        ],
        "name" => &[
            "name",
            "customername",
            "customer",
            "businessname",
            "accountname",
        ],
        "customer_type" => &["customertype", "type", "category"],
        "home_branch_code" => &["homebranchcode", "homebranch", "branch", "branchcode"],
        "price_level" => &["pricelevel", "level", "pricelist"],
        "payment_terms" => &["paymentterms", "terms", "creditdays", "creditterms"],
        "kra_pin" => &["krapin", "pin", "taxpin"],
        "ppb_licence" => &["ppblicence", "ppblicense", "ppb", "licence", "license"],
        "contact_name" => &["contactname", "contact", "contactperson"],
        "phone" => &[
            "phone",
            "phones",
            "telephone",
            "mobile",
            "tel",
            "phonenumber",
        ],
        "email" => &["email", "emailaddress"],
        "address" => &["address", "physicaladdress", "street"],
        "town" => &["town", "city", "location"],
        "route_code" => &["routecode", "route"],
        "delivery_days" => &["deliverydays", "days"],
        "credit_limit" => &["creditlimit", "limit"],
        "notes" => &["notes", "remarks", "comment", "comments"],
        "document_style" => &["documentstyle", "documents", "branding"],
        _ => &[],
    }
}

/// A template file: the columns an import reads and one example row (synthetic).
pub fn template() -> AppResult<Vec<u8>> {
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(IMPORT_FIELDS).map_err(AppError::internal)?;
    w.write_record([
        "C0001",
        "Example Pharmacy",
        "Pharmacy",
        "BR-A",
        "Wholesale",
        "30 days",
        "P051234567X",
        "",
        "Jane Example",
        "0700 000 001; 0700 000 002",
        "orders@example.test",
        "Links Road, Nyali",
        "Mombasa",
        "M2",
        "Tue, Fri",
        "100000.00",
        "",
        "Branded",
    ])
    .map_err(AppError::internal)?;
    w.into_inner().map_err(AppError::internal)
}

fn require_stage(principal: &Principal) -> AppResult<()> {
    principal.require(Permission::ImportStage)?;
    principal.require_somewhere(Permission::CustomersManage)
}

/// Reading runs: those who check or apply them.
fn require_runs(principal: &Principal) -> AppResult<()> {
    principal
        .require(Permission::ImportApprove)
        .or_else(|_| require_stage(principal))
}

fn parse_type(raw: &str) -> Option<CustomerType> {
    match squash(raw).as_str() {
        "pharmacy" | "chemist" | "retailpharmacy" => Some(CustomerType::Pharmacy),
        "clinic" | "dispensary" | "medicalcentre" | "medicalcenter" | "healthcentre" => {
            Some(CustomerType::Clinic)
        }
        "hospital" => Some(CustomerType::Hospital),
        "walkin" | "cash" | "cashcustomer" | "counter" => Some(CustomerType::WalkIn),
        "retailoutlet" | "outlet" | "shop" | "retailshop" | "generaldealer" | "supermarket" => {
            Some(CustomerType::RetailOutlet)
        }
        _ => None,
    }
}

fn parse_level(raw: &str) -> Option<PriceLevel> {
    match squash(raw).as_str() {
        "wholesale" | "ws" => Some(PriceLevel::Wholesale),
        "retail" | "rt" => Some(PriceLevel::Retail),
        _ => None,
    }
}

/// `cash`, `COD`, `0`, `30`, `30 days`, `net 30`, `days30`.
fn parse_terms(raw: &str) -> Option<PaymentTerms> {
    let s = squash(raw);
    if matches!(
        s.as_str(),
        "cash" | "cod" | "0" | "0days" | "cashondelivery"
    ) {
        return Some(PaymentTerms::Cash);
    }
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    let rest: String = s.chars().filter(|c| !c.is_ascii_digit()).collect();
    if !matches!(rest.as_str(), "" | "days" | "day" | "net" | "netdays" | "d") {
        return None;
    }
    match digits.as_str() {
        "7" => Some(PaymentTerms::Days7),
        "14" => Some(PaymentTerms::Days14),
        "30" => Some(PaymentTerms::Days30),
        "60" => Some(PaymentTerms::Days60),
        _ => None,
    }
}

fn parse_days(raw: &str) -> Option<Vec<Weekday>> {
    raw.split([',', ';', '/', ' '])
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(|d| {
            let d = d.to_lowercase();
            let key = d.get(..3)?;
            key.parse::<Weekday>().ok()
        })
        .collect()
}

/// A credit limit as text with two places, or why it is not one. Blank or zero: none.
fn parse_limit(raw: &str) -> Result<Option<String>, String> {
    let cleaned: String = raw
        .trim()
        .trim_start_matches("KES")
        .chars()
        .filter(|c| *c != ',' && !c.is_whitespace())
        .collect();
    if cleaned.is_empty() || cleaned.chars().all(|c| c == '0' || c == '.') {
        return Ok(None);
    }
    let amount = PositiveAmount::parse("credit_limit", &cleaned)
        .map_err(|_| "must be an amount such as 100000.00".to_string())?;
    let value = amount.value();
    if value.scale() > 2 && value.normalize().scale() > 2 {
        return Err("has more than two decimal places".into());
    }
    Ok(Some(format!("{:.2}", value.round_dp(2))))
}

/// The column a field error of a typed customer belongs to.
fn column_of(field: &str) -> String {
    let last = field.rsplit('.').next().unwrap_or(field);
    let column = if field.starts_with("contacts") {
        match last {
            "name" => "contact_name",
            "phone" => "phone",
            "email" => "email",
            _ => "phone",
        }
    } else if field.starts_with("addresses") {
        match last {
            "town" => "town",
            "route_id" => "route_code",
            "delivery_days" => "delivery_days",
            _ => "address",
        }
    } else {
        match field {
            "home_branch_id" => "home_branch_code",
            other => other,
        }
    };
    column.to_string()
}

/// Everything a row is checked against, read once.
struct Lookups<'a> {
    branches: &'a [Branch],
    routes: &'a [DeliveryRoute],
}

/// What one row reads as: the customer to create, or why it cannot be.
struct ReadRow {
    fields: Option<CustomerFields>,
    errors: Vec<RowError>,
    notes: Vec<String>,
}

fn read_row(values: &BTreeMap<String, String>, lookups: &Lookups<'_>) -> ReadRow {
    let get = |f: &str| values.get(f).map(|v| v.trim()).unwrap_or_default();
    let mut errors: Vec<RowError> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut err = |field: &str, message: &str| {
        errors.push(RowError {
            field: field.into(),
            message: message.into(),
        });
    };

    let customer_type = match get("customer_type") {
        "" => {
            err(
                "customer_type",
                "choose pharmacy, clinic, hospital or walk-in",
            );
            None
        }
        raw => parse_type(raw).or_else(|| {
            err(
                "customer_type",
                "must be pharmacy, clinic, hospital, retail outlet or walk-in",
            );
            None
        }),
    };

    let home = match get("home_branch_code") {
        "" => None,
        raw => {
            let found = lookups
                .branches
                .iter()
                .find(|b| b.code.eq_ignore_ascii_case(raw) || b.name.eq_ignore_ascii_case(raw));
            if found.is_none() {
                err("home_branch_code", "no branch has this code");
            }
            found
        }
    };

    let price_level = match get("price_level") {
        "" => {
            notes.push("no price level: wholesale".into());
            Some(PriceLevel::Wholesale)
        }
        raw => parse_level(raw).or_else(|| {
            err("price_level", "must be wholesale or retail");
            None
        }),
    };
    let document_style = match squash(get("document_style")).as_str() {
        "" | "branded" | "brand" => Some(DocumentStyle::Branded),
        "plain" | "unbranded" => Some(DocumentStyle::Plain),
        _ => {
            err("document_style", "must be branded or plain");
            None
        }
    };
    let payment_terms = match get("payment_terms") {
        "" => {
            notes.push("no payment terms: cash".into());
            Some(PaymentTerms::Cash)
        }
        raw => parse_terms(raw).or_else(|| {
            err("payment_terms", "must be cash, 7, 14, 30 or 60 days");
            None
        }),
    };

    let route = match get("route_code") {
        "" => None,
        raw => {
            let found = lookups
                .routes
                .iter()
                .find(|r| r.code.eq_ignore_ascii_case(raw));
            match (found, home) {
                (None, _) => {
                    err("route_code", "no route has this code");
                    None
                }
                (Some(r), Some(h)) if r.branch_id != h.id => {
                    err("route_code", "is a route of another branch");
                    None
                }
                (Some(r), _) => Some(r.id),
            }
        }
    };
    let delivery_days = match get("delivery_days") {
        "" => Vec::new(),
        raw => parse_days(raw).unwrap_or_else(|| {
            err("delivery_days", "must be days such as Tue, Fri");
            Vec::new()
        }),
    };

    match parse_limit(get("credit_limit")) {
        Ok(Some(limit)) => notes.push(format!(
            "credit limit {limit} kept for a limit request once credit control exists"
        )),
        Ok(None) => {}
        Err(message) => err("credit_limit", &message),
    }

    // Contacts: one per phone, the first the primary orders contact; else one for the email.
    let contact_name = match get("contact_name") {
        "" => get("name").to_string(),
        name => name.to_string(),
    };
    let email = Some(get("email")).filter(|e| !e.is_empty());
    let phones: Vec<&str> = get("phone")
        .split([';', '/', '|'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let mut contacts: Vec<ContactInput> = phones
        .iter()
        .enumerate()
        .map(|(i, p)| ContactInput {
            name: contact_name.clone(),
            purpose: ContactPurpose::Orders,
            phone: Some((*p).to_string()),
            email: if i == 0 {
                email.map(str::to_string)
            } else {
                None
            },
            is_primary: i == 0,
            id: None,
            receives_statements: false,
            receives_invoices: false,
        })
        .collect();
    if contacts.is_empty() && email.is_some() {
        contacts.push(ContactInput {
            name: contact_name,
            purpose: ContactPurpose::Orders,
            phone: None,
            email: email.map(str::to_string),
            is_primary: true,
            id: None,
            receives_statements: false,
            receives_invoices: false,
        });
    }

    // One delivery address when the row has an address or a town.
    let (address, town) = (get("address"), get("town"));
    let addresses = if address.is_empty() && town.is_empty() {
        if route.is_some() {
            err("address", "a route needs an address or a town");
        }
        Vec::new()
    } else {
        vec![AddressInput {
            label: "Main".into(),
            address: if address.is_empty() { town } else { address }.to_string(),
            town: Some(town.to_string()).filter(|t| !t.is_empty()),
            route_id: route,
            delivery_days,
            is_default: true,
        }]
    };

    let (Some(customer_type), Some(price_level), Some(payment_terms), Some(document_style)) =
        (customer_type, price_level, payment_terms, document_style)
    else {
        return ReadRow {
            fields: None,
            errors,
            notes,
        };
    };
    let input = CustomerInput {
        name: get("name").to_string(),
        customer_type,
        kra_pin: Some(get("kra_pin").to_string()),
        ppb_licence: Some(get("ppb_licence").to_string()),
        ppb_licence_expires_on: None,
        home_branch_id: if customer_type == CustomerType::WalkIn {
            None
        } else {
            home.map(|b| b.id)
        },
        price_level,
        payment_terms,
        document_style: Some(document_style),
        notes: Some(get("notes").to_string()),
        legacy_code: Some(get("legacy_code").to_string()),
        contacts,
        addresses,
        confirm_not_duplicate: false,
    };
    let had_errors = !errors.is_empty();
    let fields = match customer_fields(&input) {
        Ok(fields) => Some(fields),
        Err(AppError::Validation(found)) => {
            for e in found {
                // A walk-in's missing branch is not an error; a wrong branch was named above.
                if e.field == "home_branch_id" && get("home_branch_code").is_empty() {
                    errors.push(RowError {
                        field: "home_branch_code".into(),
                        message: "choose the customer's home branch".into(),
                    });
                } else if e.field != "home_branch_id" {
                    errors.push(RowError {
                        field: column_of(&e.field),
                        message: e.message,
                    });
                }
            }
            None
        }
        Err(_) => None,
    };
    ReadRow {
        fields: if had_errors { None } else { fields },
        errors,
        notes,
    }
}

/// The keys a row is compared on against earlier rows of the file.
fn row_keys(fields: &CustomerFields) -> Vec<String> {
    let mut keys = vec![format!("name:{}", fields.name_key)];
    keys.extend(
        fields
            .contacts
            .iter()
            .filter_map(|c| c.phone_normalized.as_ref().map(|p| format!("phone:{p}"))),
    );
    if let Some(pin) = &fields.kra_pin {
        keys.push(format!("pin:{pin}"));
    }
    keys
}

/// Reads and checks every row of the rows read from a file. Lookups and the store answer
/// legacy codes and duplicates already in Medina.
async fn check_rows<S>(
    store: &S,
    principal: &Principal,
    values: Vec<(u32, BTreeMap<String, String>)>,
) -> AppResult<Vec<(CustomerImportRow, Option<CustomerFields>)>>
where
    S: CustomerStore + CustomerImportStore + OrganizationStore,
{
    let org = principal.organization_id();
    let branches = store.list_branches(org).await?;
    let routes = store.list_routes(org, None).await?;
    let lookups = Lookups {
        branches: &branches,
        routes: &routes,
    };
    let codes: Vec<String> = values
        .iter()
        .filter_map(|(_, v)| v.get("legacy_code").map(|c| c.trim().to_string()))
        .filter(|c| !c.is_empty())
        .collect();
    let existing = store.customers_by_legacy_code(org, &codes).await?;

    let mut seen_codes: BTreeMap<String, u32> = BTreeMap::new();
    let mut seen_keys: BTreeMap<String, u32> = BTreeMap::new();
    let mut out = Vec::with_capacity(values.len());
    for (row, values) in values {
        let read = read_row(&values, &lookups);
        let mut checked = CustomerImportRow {
            row,
            values,
            status: ImportRowStatus::Ok,
            errors: read.errors,
            notes: read.notes,
            candidates: Vec::new(),
            same_as_row: None,
            existing: None,
            outcome: None,
        };
        let code = checked
            .values
            .get("legacy_code")
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty());
        if let Some(code) = &code {
            if let Some(first) = seen_codes.get(&code.to_lowercase()) {
                checked.errors.push(RowError {
                    field: "legacy_code".into(),
                    message: format!("row {first} has the same legacy code"),
                });
            } else {
                seen_codes.insert(code.to_lowercase(), row);
            }
            checked.existing = existing
                .iter()
                .find(|e| e.legacy_code.eq_ignore_ascii_case(code))
                .cloned();
        }
        let mut fields = read.fields;
        if !checked.errors.is_empty() {
            checked.status = ImportRowStatus::Error;
            fields = None;
        } else if checked.existing.is_some() {
            checked.status = ImportRowStatus::Existing;
            fields = None;
        } else if let Some(f) = &fields {
            let keys = row_keys(f);
            checked.same_as_row = keys.iter().find_map(|k| seen_keys.get(k).copied());
            for k in keys {
                seen_keys.entry(k).or_insert(row);
            }
            checked.candidates = store.find_duplicates(org, &probe_of(f, None)).await?;
            if checked.same_as_row.is_some() || !checked.candidates.is_empty() {
                checked.status = ImportRowStatus::Duplicate;
            }
        }
        out.push((checked, fields));
    }
    Ok(out)
}

/// Reads the file into rows of values by field, and the columns as matched.
type ReadFile = (
    Option<String>,
    Vec<ImportColumn>,
    Vec<(u32, BTreeMap<String, String>)>,
);

fn read_file(file_name: &str, bytes: &[u8]) -> AppResult<ReadFile> {
    let format = format_of(file_name)?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(AppError::field("file", "is over 10 MiB"));
    }
    let (sheet, mut cells) = read_cells(format, bytes)?;
    if cells.is_empty() {
        return Err(AppError::field("file", "is empty"));
    }
    let (_, header) = cells.remove(0);
    if cells.len() > MAX_IMPORT_ROWS {
        return Err(AppError::field(
            "file",
            format!(
                "has {} rows; an import reads up to {MAX_IMPORT_ROWS}",
                cells.len()
            ),
        ));
    }
    let mut at: BTreeMap<&'static str, usize> = BTreeMap::new();
    for field in IMPORT_FIELDS {
        let found = header
            .iter()
            .enumerate()
            .filter(|(i, _)| !at.values().any(|j| j == i))
            .find(|(_, h)| squash(h) == squash(field))
            .or_else(|| {
                header
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !at.values().any(|j| j == i))
                    .find(|(_, h)| aliases(field).contains(&squash(h).as_str()))
            })
            .map(|(i, _)| i);
        if let Some(i) = found {
            at.insert(field, i);
        }
    }
    if !at.contains_key("name") {
        let names: Vec<String> = header
            .iter()
            .filter(|h| !h.trim().is_empty())
            .take(30)
            .map(|h| format!("\"{}\"", h.trim()))
            .collect();
        return Err(AppError::field(
            "columns.name",
            if names.is_empty() {
                "no column of the file is the customer's name: the first row has no column names"
                    .to_string()
            } else {
                format!(
                    "no column of the file is the customer's name; name one \"name\" ({} found)",
                    names.join(", ")
                )
            },
        ));
    }
    let columns = header
        .iter()
        .enumerate()
        .map(|(i, h)| ImportColumn {
            file_column: h.clone(),
            field: at
                .iter()
                .find(|(_, j)| **j == i)
                .map(|(f, _)| (*f).to_string()),
            sample: cells
                .first()
                .and_then(|(_, r)| r.get(i))
                .cloned()
                .unwrap_or_default(),
        })
        .collect();
    let rows = cells
        .into_iter()
        .map(|(n, r)| {
            let values = at
                .iter()
                .map(|(f, &i)| ((*f).to_string(), r.get(i).cloned().unwrap_or_default()))
                .filter(|(_, v)| !v.trim().is_empty())
                .collect();
            (u32::try_from(n).unwrap_or(u32::MAX), values)
        })
        .collect();
    Ok((sheet, columns, rows))
}

/// Reads a customer list file and checks every row; the check is kept as a run to apply.
/// Requires `imports.stage` and `customers.manage` at one branch at least.
pub async fn check_import<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<CustomerImportRun>
where
    S: CustomerStore + CustomerImportStore + OrganizationStore,
{
    require_stage(principal)?;
    let (sheet, columns, values) = read_file(file_name, bytes)?;
    let rows = check_rows(store, principal, values)
        .await?
        .into_iter()
        .map(|(r, _)| r)
        .collect();
    store
        .save_import_run(
            &principal.command(request_id, None),
            &NewImportRun {
                file_name: file_name.trim().to_string(),
                file_sha256: hex::encode(Sha256::digest(bytes)),
                sheet,
                columns,
                rows,
            },
        )
        .await
}

/// Applies a checked run: each row is checked again, then the ok rows and the duplicate
/// rows named in `confirmed` (row numbers) become customers, in one transaction. Requires
/// `imports.approve` and an `Idempotency-Key`.
pub async fn apply_import<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: CustomerImportRunId,
    confirmed: &[u32],
) -> AppResult<CustomerImportRun>
where
    S: CustomerStore + CustomerImportStore + OrganizationStore,
{
    principal.require(Permission::ImportApprove)?;
    let org = principal.organization_id();
    let run = store
        .get_import_run(org, id)
        .await?
        .ok_or(AppError::NotFound("customer import"))?;
    let meta = principal.command(request_id, Some(idempotency));
    if run.status == crate::ports::customer_import::ImportRunStatus::Applied {
        return store.apply_import_run(&meta, id, &[]).await;
    }
    let confirmed: BTreeSet<u32> = confirmed.iter().copied().collect();
    let unknown: Vec<u32> = confirmed
        .iter()
        .copied()
        .filter(|n| {
            !run.rows
                .iter()
                .any(|r| r.row == *n && r.status == ImportRowStatus::Duplicate)
        })
        .collect();
    if !unknown.is_empty() {
        return Err(AppError::field(
            "confirm_rows",
            format!(
                "rows {} are not possible duplicates of this run",
                unknown
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
    // Checked again as the file was: branches, routes or legacy codes may have changed.
    let values = run.rows.iter().map(|r| (r.row, r.values.clone())).collect();
    let rechecked = check_rows(store, principal, values).await?;
    let actions = rechecked
        .into_iter()
        .map(|(row, fields)| match (row.status, fields) {
            (ImportRowStatus::Ok, Some(f)) => ApplyAction::Create {
                probe: Some(probe_of(&f, None)),
                fields: Box::new(f),
            },
            (ImportRowStatus::Duplicate, Some(f)) if confirmed.contains(&row.row) => {
                ApplyAction::Create {
                    fields: Box::new(f),
                    probe: None,
                }
            }
            (ImportRowStatus::Duplicate, _) => ApplyAction::Skip {
                reason: "possible duplicate, not confirmed as a different customer".into(),
            },
            (ImportRowStatus::Existing, _) => ApplyAction::Skip {
                reason: match &row.existing {
                    Some(e) => format!("already imported as {}; changes are not imported", e.code),
                    None => "already imported".into(),
                },
            },
            _ => ApplyAction::Skip {
                reason: "has errors: fix the file and import it again".into(),
            },
        })
        .collect::<Vec<_>>();
    store.apply_import_run(&meta, id, &actions).await
}

pub async fn get_import<S: CustomerImportStore>(
    store: &S,
    principal: &Principal,
    id: CustomerImportRunId,
) -> AppResult<CustomerImportRun> {
    require_runs(principal)?;
    store
        .get_import_run(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("customer import"))
}

pub async fn list_imports<S: CustomerImportStore>(
    store: &S,
    principal: &Principal,
    page: Page,
) -> AppResult<Paged<ImportRunSummary>> {
    require_runs(principal)?;
    store
        .list_import_runs(principal.organization_id(), page)
        .await
}

/// Who may download the template: those who check imports.
pub fn template_for(principal: &Principal) -> AppResult<Vec<u8>> {
    require_stage(principal)?;
    template()
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::organization::BranchKind;
    use medina_domain::shared::ids::{BranchId, DeliveryRouteId};
    use time::OffsetDateTime;

    fn branch(code: &str) -> Branch {
        Branch {
            id: BranchId::new(),
            code: code.into(),
            name: format!("{code} branch"),
            kind: BranchKind::Branch,
            timezone: "Africa/Nairobi".into(),
            active: true,
            version: 1,
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    fn values(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn friendly_spellings() {
        assert_eq!(parse_terms("30 days"), Some(PaymentTerms::Days30));
        assert_eq!(parse_terms("Net 7"), Some(PaymentTerms::Days7));
        assert_eq!(parse_terms("COD"), Some(PaymentTerms::Cash));
        assert_eq!(parse_terms("45 days"), None);
        assert_eq!(parse_level("Wholesale"), Some(PriceLevel::Wholesale));
        assert_eq!(parse_type("Walk-in"), Some(CustomerType::WalkIn));
        assert_eq!(parse_type("Dispensary"), Some(CustomerType::Clinic));
        assert_eq!(
            parse_days("Tue, Fri"),
            Some(vec![Weekday::Tue, Weekday::Fri])
        );
        assert_eq!(parse_limit("100,000.00"), Ok(Some("100000.00".into())));
        assert_eq!(parse_limit("0"), Ok(None));
        assert!(parse_limit("lots").is_err());
    }

    #[test]
    fn a_row_reads_into_a_customer_or_names_its_columns() {
        let a = branch("BR-A");
        let route = DeliveryRoute {
            id: DeliveryRouteId::new(),
            branch_id: a.id,
            code: "M2".into(),
            name: "Nyali".into(),
            active: true,
        };
        let branches = [a.clone()];
        let routes = [route.clone()];
        let lookups = Lookups {
            branches: &branches,
            routes: &routes,
        };
        let ok = read_row(
            &values(&[
                ("name", "Example Pharmacy"),
                ("customer_type", "Pharmacy"),
                ("home_branch_code", "br-a"),
                ("phone", "0700 000 001; 0700 000 002"),
                ("address", "Links Road"),
                ("town", "Mombasa"),
                ("route_code", "M2"),
                ("credit_limit", "50000"),
            ]),
            &lookups,
        );
        assert!(ok.errors.is_empty(), "{:?}", ok.errors);
        let fields = ok.fields.expect("fields");
        assert_eq!(fields.home_branch_id, Some(a.id));
        assert_eq!(fields.contacts.len(), 2);
        assert!(fields.contacts[0].is_primary && !fields.contacts[1].is_primary);
        assert_eq!(fields.addresses[0].route_id, Some(route.id));
        assert!(ok.notes.iter().any(|n| n.contains("50000.00")));

        let bad = read_row(
            &values(&[
                ("name", "Bad Pharmacy"),
                ("customer_type", "Pharmacy"),
                ("home_branch_code", "NOPE"),
                ("kra_pin", "P05"),
                ("phone", "12"),
            ]),
            &lookups,
        );
        let fields: Vec<&str> = bad.errors.iter().map(|e| e.field.as_str()).collect();
        assert!(bad.fields.is_none());
        assert!(fields.contains(&"home_branch_code"), "{fields:?}");
        assert!(fields.contains(&"kra_pin"), "{fields:?}");
        assert!(fields.contains(&"phone"), "{fields:?}");

        let walk_in = read_row(
            &values(&[("name", "Counter"), ("customer_type", "walk in")]),
            &lookups,
        );
        assert!(walk_in.errors.is_empty(), "{:?}", walk_in.errors);
        assert_eq!(walk_in.fields.expect("walk-in").home_branch_id, None);

        let no_branch = read_row(
            &values(&[("name", "Somewhere Clinic"), ("customer_type", "clinic")]),
            &lookups,
        );
        assert_eq!(no_branch.errors[0].field, "home_branch_code");
    }

    #[test]
    fn columns_are_matched_by_name_or_alias() {
        let csv = "Customer Code,Customer Name,Type,Branch,Terms,Mobile\n\
                   C1,Example Pharmacy,Pharmacy,BR-A,30 days,0700000001\n";
        let (_, columns, rows) = read_file("list.csv", csv.as_bytes()).expect("read");
        let fields: Vec<Option<&str>> = columns.iter().map(|c| c.field.as_deref()).collect();
        assert_eq!(
            fields,
            vec![
                Some("legacy_code"),
                Some("name"),
                Some("customer_type"),
                Some("home_branch_code"),
                Some("payment_terms"),
                Some("phone"),
            ]
        );
        assert_eq!(rows[0].0, 2);
        assert_eq!(rows[0].1["name"], "Example Pharmacy");
        let missing = read_file("list.csv", b"code,phone\nC1,0700000001\n");
        assert!(matches!(missing, Err(AppError::Validation(_))));
    }

    #[test]
    fn a_workbook_reads_like_a_csv() {
        let mut book = rust_xlsxwriter::Workbook::new();
        let sheet = book.add_worksheet();
        for (c, h) in ["name", "customer_type", "phone", "credit_limit"]
            .iter()
            .enumerate()
        {
            sheet
                .write_string(0, u16::try_from(c).expect("col"), *h)
                .expect("header");
        }
        sheet.write_string(1, 0, "Example Clinic").expect("name");
        sheet.write_string(1, 1, "Clinic").expect("type");
        sheet.write_string(1, 2, "0700000001").expect("phone");
        sheet.write_number(1, 3, 50000.5).expect("limit");
        let bytes = book.save_to_buffer().expect("xlsx");
        let (sheet, _, rows) = read_file("list.xlsx", &bytes).expect("read");
        assert!(sheet.is_some());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1["name"], "Example Clinic");
        assert_eq!(rows[0].1["credit_limit"], "50000.5");
        assert_eq!(
            parse_limit(&rows[0].1["credit_limit"]),
            Ok(Some("50000.50".into()))
        );
    }
}
