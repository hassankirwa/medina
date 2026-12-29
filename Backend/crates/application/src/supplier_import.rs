//! Supplier list import (plan `four_imports_plan`, section 4), working as the customer import
//! does: a file is checked first and the check kept as a run; applying the run creates the ok
//! rows, and the possible duplicates the person confirmed, in one transaction.
//!
//! A row is already in Medina when its code is a supplier's (changes are not imported), and a
//! possible duplicate when its name is. A row without a code is given the next free
//! `SUP-0001`. Imported suppliers are real ones, never marked `synthetic`.
//!
//! Checking needs `imports.stage` and `procurement.supplier.manage`; applying needs
//! `imports.approve`.

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::identity::Permission;
use medina_domain::sales::customers::name_key;
use medina_domain::shared::ids::ListImportRunId;
use sha2::{Digest, Sha256};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::list_file::{EXAMPLE_ROW, ListShape, Values, is_example, phones, read_list};
use crate::ports::customer_import::{ImportRowStatus, ImportRunStatus, RowError};
use crate::ports::supplier_import::{
    ImportedSupplier, KnownSupplier, NewSupplierImport, SupplierApplyAction, SupplierImportRow,
    SupplierImportRun, SupplierImportStore, SupplierImportSummary,
};
use crate::price_import::squash;
use crate::procurement::{ContactInput, SupplierInput, new_supplier};

/// The columns an import reads, in template order, and their heading in the template.
const COLUMNS: [(&str, &str); 8] = [
    ("code", "Supplier code"),
    ("name", "Supplier name"),
    ("contact_name", "Contact person"),
    ("contact_role", "Contact's job"),
    ("phone", "Phone"),
    ("email", "Email"),
    ("payment_terms_days", "Days to pay"),
    ("active", "Still buying from them?"),
];

const LIST: ListShape = ListShape {
    fields: &[
        "code",
        "name",
        "contact_name",
        "contact_role",
        "phone",
        "email",
        "payment_terms_days",
        "active",
    ],
    aliases,
    subject: "supplier",
};

/// Other names a column is recognised by (squashed: lower case, letters and digits only).
fn aliases(field: &str) -> &'static [&'static str] {
    match field {
        "code" => &["suppliercode", "legacycode", "oldcode", "accountcode"],
        "name" => &["suppliername", "supplier", "companyname", "company"],
        "contact_name" => &["contactperson", "contact"],
        "contact_role" => &["contactsjob", "contactjob", "jobtitle", "job", "role"],
        "phone" => &["phones", "telephone", "mobile", "tel", "phonenumber"],
        "email" => &["emailaddress"],
        "payment_terms_days" => &[
            "daystopay",
            "paymentterms",
            "paymentdays",
            "terms",
            "creditdays",
        ],
        "active" => &["stillbuyingfromthem", "stillbuying"],
        _ => &[],
    }
}

/// A template file: the columns an import reads and one example row, which it refuses.
fn template() -> AppResult<Vec<u8>> {
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(COLUMNS.map(|(_, heading)| heading))
        .map_err(AppError::internal)?;
    w.write_record([
        "EXAMPLE",
        "Example Supplier Ltd",
        "John Example",
        "Sales representative",
        "0700 000 003",
        "orders@example.test",
        "90",
        "Yes",
    ])
    .map_err(AppError::internal)?;
    w.into_inner().map_err(AppError::internal)
}

fn require_stage(principal: &Principal) -> AppResult<()> {
    principal.require(Permission::ImportStage)?;
    principal.require(Permission::SupplierManage)
}

/// Reading runs: those who check or apply them.
fn require_runs(principal: &Principal) -> AppResult<()> {
    principal
        .require(Permission::ImportApprove)
        .or_else(|_| require_stage(principal))
}

/// `90`, `90 days`, `net 30`, `cash`; blank is not known.
fn parse_days(raw: &str) -> Result<Option<i32>, ()> {
    let s = squash(raw);
    if s.is_empty() && raw.trim().is_empty() {
        return Ok(None);
    }
    if matches!(s.as_str(), "cash" | "cod" | "cashondelivery") {
        return Ok(Some(0));
    }
    // A sign or a decimal point must not disappear with the punctuation.
    if raw.contains(['-', '.', ',']) {
        return Err(());
    }
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    let words: String = s.chars().filter(|c| !c.is_ascii_digit()).collect();
    if !matches!(words.as_str(), "" | "days" | "day" | "net" | "netdays") {
        return Err(());
    }
    digits.parse().map(Some).map_err(|_| ())
}

fn parse_active(raw: &str) -> Option<bool> {
    match squash(raw).as_str() {
        "" | "yes" | "y" | "true" | "active" => Some(true),
        "no" | "n" | "false" | "inactive" => Some(false),
        _ => None,
    }
}

/// The column a field error of a typed supplier belongs to.
fn column_of(field: &str) -> &str {
    match field.rsplit('.').next().unwrap_or(field) {
        "name" if field.starts_with("contacts") => "contact_name",
        "role" => "contact_role",
        last => last,
    }
}

struct ReadRow {
    supplier: Option<ImportedSupplier>,
    errors: Vec<RowError>,
    notes: Vec<String>,
}

fn read_row(values: &Values) -> ReadRow {
    let get = |f: &str| values.get(f).map(|v| v.trim()).unwrap_or_default();
    let mut errors: Vec<RowError> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut err = |field: &str, message: &str| {
        errors.push(RowError {
            field: field.into(),
            message: message.into(),
        });
    };
    let code = get("code");
    if is_example(code) {
        err("code", EXAMPLE_ROW);
        return ReadRow {
            supplier: None,
            errors,
            notes,
        };
    }
    let days = parse_days(get("payment_terms_days")).unwrap_or_else(|()| {
        err(
            "payment_terms_days",
            "must be a number of days, such as 90, or 0 to pay at once",
        );
        None
    });
    let active = parse_active(get("active")).unwrap_or_else(|| {
        err("active", "must be Yes or No");
        true
    });
    if !active {
        notes.push("not bought from any more: loaded as inactive".into());
    }
    if code.is_empty() {
        notes.push("no code: one is given when the file is loaded".into());
    }

    // One contact per phone, the first with the email; without a person, the supplier itself.
    let (person, email) = (get("contact_name"), get("email"));
    let role = Some(get("contact_role")).filter(|r| !r.is_empty());
    let contact = |phone: Option<&str>, email: &str| ContactInput {
        name: if person.is_empty() {
            get("name")
        } else {
            person
        }
        .to_string(),
        role: role.map(str::to_string),
        phone: phone.map(str::to_string),
        email: Some(email.to_string()).filter(|e| !e.is_empty()),
    };
    let numbers = phones(get("phone"));
    let contacts = if !numbers.is_empty() {
        numbers
            .iter()
            .enumerate()
            .map(|(i, p)| contact(Some(p), if i == 0 { email } else { "" }))
            .collect()
    } else if !email.is_empty() || !person.is_empty() {
        vec![contact(None, email)]
    } else {
        Vec::new()
    };

    let typed = new_supplier(&SupplierInput {
        // A stand-in, so the other fields are checked too; never kept.
        code: if code.is_empty() { "SUP" } else { code }.to_string(),
        name: get("name").to_string(),
        payment_terms_days: days,
        synthetic: false,
        contacts,
    });
    let supplier = match typed {
        Ok(new) => Some(ImportedSupplier {
            code: (!code.is_empty()).then_some(new.code),
            name: new.name,
            payment_terms_days: new.payment_terms_days,
            contacts: new.contacts,
            active,
        }),
        Err(AppError::Validation(found)) => {
            for e in found {
                let error = RowError {
                    field: column_of(&e.field).into(),
                    message: e.message,
                };
                // Contacts without a person repeat the supplier's name and its error.
                let repeats = error.field == "contact_name" && person.is_empty();
                if !repeats && !errors.contains(&error) {
                    errors.push(error);
                }
            }
            None
        }
        Err(e) => {
            errors.push(RowError {
                field: "name".into(),
                message: e.to_string(),
            });
            None
        }
    };
    ReadRow {
        supplier: supplier.filter(|_| errors.is_empty()),
        errors,
        notes,
    }
}

/// Reads and checks every row against the suppliers in Medina and the rows before it.
fn check_rows(
    known: &[KnownSupplier],
    values: Vec<(u32, Values)>,
) -> Vec<(SupplierImportRow, Option<ImportedSupplier>)> {
    let by_code: BTreeMap<String, &KnownSupplier> =
        known.iter().map(|k| (k.code.to_uppercase(), k)).collect();
    let mut by_name: BTreeMap<String, Vec<&KnownSupplier>> = BTreeMap::new();
    for k in known {
        by_name.entry(name_key(&k.name)).or_default().push(k);
    }
    let mut seen_codes: BTreeMap<String, u32> = BTreeMap::new();
    let mut seen_names: BTreeMap<String, u32> = BTreeMap::new();
    values
        .into_iter()
        .map(|(row, values)| {
            let read = read_row(&values);
            let mut checked = SupplierImportRow {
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
            let mut supplier = read.supplier;
            if let Some(code) = supplier.as_ref().and_then(|s| s.code.as_ref()) {
                if let Some(first) = seen_codes.get(code.as_str()) {
                    checked.errors.push(RowError {
                        field: "code".into(),
                        message: format!("row {first} has the same code"),
                    });
                } else {
                    seen_codes.insert(code.as_str().to_string(), row);
                }
                checked.existing = by_code.get(code.as_str()).map(|k| (*k).clone());
            }
            if !checked.errors.is_empty() {
                checked.status = ImportRowStatus::Error;
                supplier = None;
            } else if checked.existing.is_some() {
                checked.status = ImportRowStatus::Existing;
                supplier = None;
            } else if let Some(s) = &supplier {
                // A name of legal words only ("Company Ltd") has no key to compare.
                let key = name_key(&s.name);
                if !key.is_empty() {
                    checked.same_as_row = seen_names.get(&key).copied();
                    checked.candidates = by_name
                        .get(&key)
                        .into_iter()
                        .flatten()
                        .map(|k| (*k).clone())
                        .collect();
                    seen_names.entry(key).or_insert(row);
                }
                if checked.same_as_row.is_some() || !checked.candidates.is_empty() {
                    checked.status = ImportRowStatus::Duplicate;
                }
            }
            (checked, supplier)
        })
        .collect()
}

/// Reads a supplier list file and checks every row; the check is kept as a run to apply.
pub async fn check_import<S: SupplierImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<SupplierImportRun> {
    require_stage(principal)?;
    let file = read_list(&LIST, file_name, bytes)?;
    let known = store.known_suppliers(principal.organization_id()).await?;
    let rows = check_rows(&known, file.rows)
        .into_iter()
        .map(|(r, _)| r)
        .collect();
    store
        .save_supplier_import(
            &principal.command(request_id, None),
            &NewSupplierImport {
                file_name: file_name.trim().to_string(),
                file_sha256: hex::encode(Sha256::digest(bytes)),
                sheet: file.sheet,
                columns: file.columns,
                rows,
            },
        )
        .await
}

/// Applies a checked run: each row is checked again, then the ok rows and the duplicate rows
/// named in `confirmed` (row numbers) become suppliers, in one transaction.
pub async fn apply_import<S: SupplierImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: ListImportRunId,
    confirmed: &[u32],
) -> AppResult<SupplierImportRun> {
    principal.require(Permission::ImportApprove)?;
    let org = principal.organization_id();
    let run = store
        .get_supplier_import(org, id)
        .await?
        .ok_or(AppError::NotFound("supplier import"))?;
    let meta = principal.command(request_id, Some(idempotency));
    if run.status == ImportRunStatus::Applied {
        return store.apply_supplier_import(&meta, id, &[], &[]).await;
    }
    let confirmed: BTreeSet<u32> = confirmed.iter().copied().collect();
    let unknown: Vec<String> = confirmed
        .iter()
        .filter(|n| {
            !run.rows
                .iter()
                .any(|r| r.row == **n && r.status == ImportRowStatus::Duplicate)
        })
        .map(u32::to_string)
        .collect();
    if !unknown.is_empty() {
        return Err(AppError::field(
            "confirm_rows",
            format!(
                "rows {} are not possible duplicates of this run",
                unknown.join(", ")
            ),
        ));
    }
    let skip = |reason: String| SupplierApplyAction::Skip { reason };
    let known = store.known_suppliers(org).await?;
    let values = run.rows.iter().map(|r| (r.row, r.values.clone())).collect();
    let actions: Vec<SupplierApplyAction> = check_rows(&known, values)
        .into_iter()
        .map(|(row, supplier)| match (row.status, supplier) {
            (ImportRowStatus::Ok, Some(s)) => SupplierApplyAction::Create(Box::new(s)),
            (ImportRowStatus::Duplicate, Some(s)) if confirmed.contains(&row.row) => {
                SupplierApplyAction::Create(Box::new(s))
            }
            (ImportRowStatus::Duplicate, _) => {
                skip("possible duplicate, not confirmed as a different supplier".into())
            }
            (ImportRowStatus::Existing, _) => skip(match &row.existing {
                Some(e) => format!("already in Medina as {}; changes are not imported", e.code),
                None => "already in Medina".into(),
            }),
            _ => skip("has errors: fix the file and import it again".into()),
        })
        .collect();
    store
        .apply_supplier_import(&meta, id, &known, &actions)
        .await
}

pub async fn get_import<S: SupplierImportStore>(
    store: &S,
    principal: &Principal,
    id: ListImportRunId,
) -> AppResult<SupplierImportRun> {
    require_runs(principal)?;
    store
        .get_supplier_import(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("supplier import"))
}

pub async fn list_imports<S: SupplierImportStore>(
    store: &S,
    principal: &Principal,
    page: Page,
) -> AppResult<Paged<SupplierImportSummary>> {
    require_runs(principal)?;
    store
        .list_supplier_imports(principal.organization_id(), page)
        .await
}

/// The template, for those who check files.
pub fn template_for(principal: &Principal) -> AppResult<Vec<u8>> {
    require_stage(principal)?;
    template()
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::shared::ids::SupplierId;

    fn rows(csv: &str) -> Vec<(u32, Values)> {
        read_list(&LIST, "suppliers.csv", csv.as_bytes())
            .expect("read")
            .rows
    }

    fn known(code: &str, name: &str) -> KnownSupplier {
        KnownSupplier {
            id: SupplierId::new(),
            code: code.into(),
            name: name.into(),
        }
    }

    const HEADER: &str = "Supplier code,Supplier name,Contact person,Contact's job,Phone,Email,Days to pay,Still buying from them?\n";

    #[test]
    fn the_template_is_read_whole_and_its_example_refused() {
        let file = read_list(&LIST, "t.csv", &template().expect("template")).expect("read");
        let fields: Vec<_> = file.columns.iter().map(|c| c.field.as_deref()).collect();
        assert_eq!(fields, COLUMNS.map(|(f, _)| Some(f)));
        assert_eq!(LIST.fields, COLUMNS.map(|(f, _)| f));
        let read = read_row(&file.rows[0].1);
        assert!(read.supplier.is_none());
        assert_eq!(read.errors.len(), 1);
        assert_eq!(read.errors[0].message, EXAMPLE_ROW);
    }

    #[test]
    fn a_row_becomes_a_supplier() {
        let r = rows(&format!(
            "{HEADER}syn-1,Synthetic Pharma Ltd,A Person,Rep,0700 000 001; 0700 000 002,a@example.test,90 days,No\n\
             ,Synthetic Medics,,,0700 000 003,,,\n\
             SYN-3,Synthetic Imports,,,,,cash,yes\n"
        ));
        let full = read_row(&r[0].1);
        assert!(full.errors.is_empty(), "{:?}", full.errors);
        let s = full.supplier.expect("supplier");
        assert_eq!(s.code.expect("code").as_str(), "SYN-1");
        assert_eq!(s.payment_terms_days, Some(90));
        assert!(!s.active);
        assert_eq!(s.contacts.len(), 2);
        assert_eq!(s.contacts[0].email.as_deref(), Some("a@example.test"));
        assert_eq!(s.contacts[1].email, None);

        let bare = read_row(&r[1].1).supplier.expect("supplier");
        assert_eq!(bare.code, None);
        assert_eq!(bare.payment_terms_days, None);
        assert!(bare.active);
        // Nobody is named, so the contact is the supplier.
        assert_eq!(bare.contacts[0].name, "Synthetic Medics");

        let third = read_row(&r[2].1).supplier.expect("supplier");
        assert_eq!(third.payment_terms_days, Some(0));
        assert!(third.contacts.is_empty());
    }

    #[test]
    fn what_is_wrong_is_named_by_its_column() {
        let r = rows(&format!(
            "{HEADER}has space,Synthetic A,,,12,not-an-email,soon,maybe\n\
             SYN-2,,,,0700 000 001,,400,Yes\n"
        ));
        let fields = |v: &Values| -> Vec<String> {
            let read = read_row(v);
            assert!(read.supplier.is_none());
            read.errors.into_iter().map(|e| e.field).collect()
        };
        assert_eq!(
            fields(&r[0].1),
            ["payment_terms_days", "active", "code", "phone"]
        );
        // The missing name is said once, not again for the contact named after it.
        assert_eq!(fields(&r[1].1), ["name", "payment_terms_days"]);
    }

    #[test]
    fn days_are_read_or_refused_never_guessed() {
        for (raw, days) in [
            ("90", 90),
            ("30 days", 30),
            ("Net 7", 7),
            ("0", 0),
            ("COD", 0),
        ] {
            assert_eq!(parse_days(raw), Ok(Some(days)), "{raw}");
        }
        assert_eq!(parse_days(" "), Ok(None));
        for raw in ["-30", "30.5", "30-60", "soon", "days", "99999999999", "?"] {
            assert!(parse_days(raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn rows_are_compared_with_medina_and_with_each_other() {
        let known = [
            known("SYN-1", "Synthetic One"),
            known("SYN-9", "Synthetic Nine Ltd"),
        ];
        let checked = check_rows(
            &known,
            rows(&format!(
                "{HEADER}syn-1,Another Name,,,,,,\n\
                 SYN-2,Synthetic Nine,,,,,,\n\
                 SYN-3,Synthetic Three,,,,,,\n\
                 SYN-3,Synthetic Four,,,,,,\n\
                 ,Synthetic Three Limited,,,,,,\n"
            )),
        );
        let status: Vec<_> = checked.iter().map(|(r, _)| r.status).collect();
        assert_eq!(
            status,
            [
                ImportRowStatus::Existing,
                ImportRowStatus::Duplicate,
                ImportRowStatus::Ok,
                ImportRowStatus::Error,
                ImportRowStatus::Duplicate,
            ]
        );
        assert_eq!(checked[1].0.candidates[0].code, "SYN-9");
        assert_eq!(checked[4].0.same_as_row, Some(4));
        // Only rows that may be created carry a supplier.
        let kept: Vec<bool> = checked.iter().map(|(_, s)| s.is_some()).collect();
        assert_eq!(kept, [false, true, true, false, true]);
    }
}
