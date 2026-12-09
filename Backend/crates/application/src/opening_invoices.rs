//! Opening invoices (plan `finance` phase 5.1; BD-55; design F9a, F10): the invoices still
//! open in the old system, brought in from a file so statements and ageing are right from the
//! first day.
//!
//! - Finance checks a file (`finance.manage`): every row is read and checked, and the check is
//!   kept. A row names the customer (Medina code or the old system's), the invoice number, its
//!   date, its due date (blank: the customer's payment terms) and what is still owed; the
//!   branch is the customer's home branch unless the row gives one.
//! - The director approves it or sends it back (`finance.approve`), never whoever checked it.
//! - Finance applies it, never whoever approved it: one entry per ok row, dated the invoice's
//!   date in the Adjustments journal, Receivables debited for the customer with the due date,
//!   Opening balances credited. A file is applied once; an old invoice number once.

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::finance::entry::{EntryDraft, LineDraft, Partner, Side, Source};
use medina_domain::finance::money::Money;
use medina_domain::identity::Permission;
use medina_domain::shared::ids::{OpeningImportId, OpeningInvoiceId};
use sha2::{Digest, Sha256};
use time::{Date, Duration, OffsetDateTime, UtcOffset};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::credit::parse_date;
use crate::error::{AppError, AppResult};
use crate::identity::Principal;
use crate::ports::credit::{UploadColumn, UploadRowError, UploadRowStatus};
use crate::ports::finance::FinanceStore;
use crate::ports::opening_invoices::{
    CheckedInvoice, ImportStatus, ImportStep, NewImport, NewOpeningInvoice, OpeningImport,
    OpeningInvoiceStore, OpeningRow,
};
use crate::price_import::{MAX_IMPORT_BYTES, format_of, read_cells, squash};
use crate::supplier_bills::require_reader;

pub const RECEIVABLES_ACCOUNT: &str = "1100";
pub const OPENING_BALANCES_ACCOUNT: &str = "3900";
pub const ADJUSTMENTS_JOURNAL: &str = "ADJ";
/// Rows a file may hold.
pub const MAX_ROWS: usize = 5000;

/// The template's columns, in order.
pub const FIELDS: [&str; 6] = [
    "customer_code",
    "invoice_number",
    "invoice_date",
    "due_date",
    "amount_owed",
    "branch_code",
];

fn aliases(field: &str) -> &'static [&'static str] {
    match field {
        "customer_code" => &[
            "customer",
            "customerno",
            "customernumber",
            "account",
            "accountcode",
            "accountno",
            "code",
        ],
        "invoice_number" => &[
            "invoice",
            "invoiceno",
            "invno",
            "document",
            "documentno",
            "docno",
            "reference",
            "number",
        ],
        "invoice_date" => &["date", "invdate", "invoicedate", "documentdate", "docdate"],
        "due_date" => &["due", "duedate", "dueon"],
        "amount_owed" => &[
            "owed",
            "balance",
            "balancedue",
            "outstanding",
            "openamount",
            "amountdue",
            "amount",
        ],
        "branch_code" => &["branch", "site", "sitecode"],
        _ => &[],
    }
}

fn require_manage(principal: &Principal) -> AppResult<()> {
    principal.require(Permission::FinanceManage)
}

/// Today in Kenya (UTC+3), for "not after today".
pub(crate) fn today() -> Date {
    let eat = UtcOffset::from_hms(3, 0, 0).unwrap_or(UtcOffset::UTC);
    OffsetDateTime::now_utc().to_offset(eat).date()
}

/// The template: the columns and one synthetic example row.
pub fn template(principal: &Principal) -> AppResult<Vec<u8>> {
    require_manage(principal)?;
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(FIELDS).map_err(AppError::internal)?;
    w.write_record([
        "CUS-00001",
        "OLD-INV-10231",
        "2026-11-14",
        "2026-12-14",
        "18400.00",
        "",
    ])
    .map_err(AppError::internal)?;
    w.into_inner().map_err(AppError::internal)
}

type Read = (
    Option<String>,
    Vec<UploadColumn>,
    Vec<(u32, BTreeMap<String, String>)>,
);

fn read_file(file_name: &str, bytes: &[u8]) -> AppResult<Read> {
    let format = format_of(file_name)?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(AppError::field("file", "is over 10 MiB"));
    }
    let (sheet, mut cells) = read_cells(format, bytes)?;
    if cells.is_empty() {
        return Err(AppError::field("file", "is empty"));
    }
    let (_, header) = cells.remove(0);
    if cells.len() > MAX_ROWS {
        return Err(AppError::field(
            "file",
            format!("has {} rows; a file holds up to {MAX_ROWS}", cells.len()),
        ));
    }
    let mut at: BTreeMap<&'static str, usize> = BTreeMap::new();
    for field in FIELDS {
        let free = |i: &usize| !at.values().any(|j| j == i);
        let found = header
            .iter()
            .enumerate()
            .filter(|(i, _)| free(i))
            .find(|(_, h)| squash(h) == squash(field))
            .or_else(|| {
                header
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| free(i))
                    .find(|(_, h)| aliases(field).contains(&squash(h).as_str()))
            })
            .map(|(i, _)| i);
        if let Some(i) = found {
            at.insert(field, i);
        }
    }
    for required in [
        "customer_code",
        "invoice_number",
        "invoice_date",
        "amount_owed",
    ] {
        if !at.contains_key(required) {
            return Err(AppError::field(
                format!("columns.{required}"),
                format!("no column of the file is \"{required}\": use the template's column names"),
            ));
        }
    }
    let columns = header
        .iter()
        .enumerate()
        .map(|(i, h)| UploadColumn {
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

/// The key an invoice number is unique by: trimmed, upper case.
pub fn number_key(number: &str) -> String {
    number.trim().to_uppercase()
}

/// An amount as typed: `18,400.00`, at most 2 places, above zero.
fn owed(raw: &str) -> Result<Money, String> {
    let cleaned: String = raw.chars().filter(|c| *c != ',' && *c != ' ').collect();
    let m = Money::parse("amount_owed", &cleaned)
        .map_err(|_| format!("\"{raw}\" is not an amount such as 18400.00 (at most 2 places)"))?;
    if m.is_zero() {
        return Err("must be above zero: leave paid invoices out".into());
    }
    Ok(m)
}

fn err(errors: &mut Vec<UploadRowError>, field: &str, message: impl Into<String>) {
    errors.push(UploadRowError {
        field: field.into(),
        message: message.into(),
    });
}

/// Reads an opening invoice file and checks every row; the check is kept to approve and apply.
/// Requires `finance.manage`.
pub async fn check_import<S: OpeningInvoiceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<OpeningImport> {
    require_manage(principal)?;
    let org = principal.organization_id();
    let (sheet, columns, values) = read_file(file_name, bytes)?;
    let today = today();
    let codes: Vec<String> = values
        .iter()
        .filter_map(|(_, v)| v.get("customer_code").map(|c| c.trim().to_string()))
        .collect();
    let customers = store.opening_customers(org, &codes).await?;
    let lookup = |code: &str| {
        let lower = code.trim().to_lowercase();
        customers.iter().find(|c| {
            c.code.to_lowercase() == lower
                || c.legacy_code
                    .as_deref()
                    .is_some_and(|l| l.to_lowercase() == lower)
        })
    };
    let branches = store.branches_by_code(org).await?;
    let numbers: Vec<String> = values
        .iter()
        .filter_map(|(_, v)| v.get("invoice_number").map(|n| number_key(n)))
        .collect();
    let imported = store.imported_numbers(org, &numbers).await?;
    let mut seen: BTreeMap<String, u32> = BTreeMap::new();
    let mut total = Money::ZERO;
    let mut rows = Vec::with_capacity(values.len());
    for (row, v) in values {
        let mut errors = Vec::new();
        let customer = match v.get("customer_code") {
            None => {
                err(&mut errors, "customer_code", "is empty");
                None
            }
            Some(code) => {
                let found = lookup(code);
                if found.is_none() {
                    err(
                        &mut errors,
                        "customer_code",
                        format!("no customer has the code {}", code.trim()),
                    );
                }
                found
            }
        };
        let number = match v.get("invoice_number").map(|n| n.trim()) {
            None => {
                err(&mut errors, "invoice_number", "is empty");
                None
            }
            Some(n) if n.chars().count() > 50 => {
                err(&mut errors, "invoice_number", "is at most 50 characters");
                None
            }
            Some(n) => {
                let key = number_key(n);
                if imported.contains(&key) {
                    err(
                        &mut errors,
                        "invoice_number",
                        format!("{n} was brought in already"),
                    );
                } else if let Some(first) = seen.get(&key) {
                    err(
                        &mut errors,
                        "invoice_number",
                        format!("{n} is already in row {first}"),
                    );
                } else {
                    seen.insert(key, row);
                }
                Some(n.to_string())
            }
        };
        let invoice_date = match v.get("invoice_date") {
            None => {
                err(&mut errors, "invoice_date", "is empty");
                None
            }
            Some(raw) => match parse_date(raw) {
                None => {
                    err(
                        &mut errors,
                        "invoice_date",
                        format!("\"{raw}\" is not a date such as 2026-11-14"),
                    );
                    None
                }
                Some(d) if d > today => {
                    err(&mut errors, "invoice_date", "is after today");
                    None
                }
                Some(d) => Some(d),
            },
        };
        let due_date = match (v.get("due_date"), invoice_date) {
            (Some(raw), _) => match parse_date(raw) {
                None => {
                    err(
                        &mut errors,
                        "due_date",
                        format!("\"{raw}\" is not a date such as 2026-12-14"),
                    );
                    None
                }
                Some(d) if invoice_date.is_some_and(|i| d < i) => {
                    err(&mut errors, "due_date", "is before the invoice date");
                    None
                }
                Some(d) => Some(d),
            },
            // Blank: the customer's payment terms from the invoice date.
            (None, Some(i)) => customer.map(|c| i + Duration::days(c.terms_days)),
            (None, None) => None,
        };
        let amount = match v.get("amount_owed") {
            None => {
                err(&mut errors, "amount_owed", "is empty");
                None
            }
            Some(raw) => match owed(raw) {
                Ok(m) => Some(m),
                Err(message) => {
                    err(&mut errors, "amount_owed", message);
                    None
                }
            },
        };
        let branch = match v.get("branch_code") {
            Some(code) => {
                let found = branches.get(&code.trim().to_uppercase()).cloned();
                if found.is_none() {
                    err(
                        &mut errors,
                        "branch_code",
                        format!("no branch has the code {}", code.trim()),
                    );
                }
                found
            }
            None => match customer {
                Some(c) if c.home_branch.is_none() => {
                    err(
                        &mut errors,
                        "branch_code",
                        "the customer has no home branch: give the branch",
                    );
                    None
                }
                Some(c) => c.home_branch.clone(),
                None => None,
            },
        };
        let checked = match (number, invoice_date, due_date, amount, branch) {
            (Some(number), Some(invoice_date), Some(due_date), Some(amount), Some(branch))
                if errors.is_empty() =>
            {
                total = total
                    .checked_add(amount)
                    .ok_or_else(|| AppError::field("file", "the amounts add up to too much"))?;
                Some(CheckedInvoice {
                    invoice_number: number,
                    invoice_date,
                    due_date,
                    amount: amount.to_string(),
                    branch_id: branch.0,
                    branch_name: branch.1,
                })
            }
            _ => None,
        };
        rows.push(OpeningRow {
            row,
            status: if checked.is_some() {
                UploadRowStatus::Ok
            } else {
                UploadRowStatus::Error
            },
            errors,
            customer_id: customer.map(|c| c.id),
            customer_code: customer.map(|c| c.code.clone()),
            customer_name: customer.map(|c| c.name.clone()),
            checked,
            values: v,
        });
    }
    store
        .save_import(
            &principal.command(request_id, None),
            &NewImport {
                file_name: file_name.trim().to_string(),
                file_sha256: hex::encode(Sha256::digest(bytes)),
                sheet,
                columns,
                rows,
                total,
            },
        )
        .await
}

async fn load<S: OpeningInvoiceStore>(
    store: &S,
    principal: &Principal,
    id: OpeningImportId,
) -> AppResult<OpeningImport> {
    store
        .get_import(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("opening invoice file"))
}

fn wrong_status(status: ImportStatus, step: &str) -> AppError {
    AppError::InvalidState(format!(
        "the file is {} and can't be {step}",
        match status {
            ImportStatus::Checked => "waiting for approval",
            ImportStatus::Approved => "approved",
            ImportStatus::Applied => "applied",
            ImportStatus::Rejected => "sent back",
        }
    ))
}

/// Approves or sends back a checked file. Requires `finance.approve`; never whoever checked it.
pub async fn decide_import<S: OpeningInvoiceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: OpeningImportId,
    expected_version: i32,
    step: ImportStep<'_>,
) -> AppResult<OpeningImport> {
    principal.require(Permission::FinanceApprove)?;
    let file = load(store, principal, id).await?;
    let tidy = |c: &str| -> AppResult<Option<String>> {
        let c = c.trim();
        if c.chars().count() > 1000 {
            return Err(AppError::field("comment", "is at most 1000 characters"));
        }
        Ok((!c.is_empty()).then(|| c.to_owned()))
    };
    let (approve, comment) = match step {
        ImportStep::Approve { comment } => (true, comment.map(tidy).transpose()?.flatten()),
        ImportStep::Reject { comment } => (
            false,
            Some(
                tidy(comment)?
                    .ok_or_else(|| AppError::field("comment", "say why the file is sent back"))?,
            ),
        ),
    };
    let meta = principal.command(request_id, Some(idempotency));
    let step = match (approve, comment.as_deref()) {
        (true, comment) => ImportStep::Approve { comment },
        (false, comment) => ImportStep::Reject {
            comment: comment.unwrap_or_default(),
        },
    };
    // A replay answers what was decided, whatever the file's status now.
    if file.status == ImportStatus::Checked {
        if file.checked_by == principal.user_id {
            return Err(AppError::SelfApproval);
        }
        if approve && file.ok_rows == 0 {
            return Err(AppError::Precondition {
                code: "NOTHING_TO_APPLY",
                message: "no row of the file can be brought in".into(),
            });
        }
    }
    store.step_import(&meta, id, expected_version, step).await
}

/// Posts every ok row of an approved file. Requires `finance.manage`; never whoever approved
/// it.
pub async fn apply_import<S: OpeningInvoiceStore + FinanceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: OpeningImportId,
    expected_version: i32,
) -> AppResult<OpeningImport> {
    require_manage(principal)?;
    let org = principal.organization_id();
    let file = load(store, principal, id).await?;
    let meta = principal.command(request_id, Some(idempotency));
    if file.status == ImportStatus::Applied {
        return store.apply_import(&meta, id, expected_version, None).await;
    }
    if file.status != ImportStatus::Approved {
        return Err(if file.status == ImportStatus::Checked {
            AppError::Precondition {
                code: "IMPORT_NEEDS_APPROVAL",
                message: "the director approves the file before it is applied".into(),
            }
        } else {
            wrong_status(file.status, "applied")
        });
    }
    if file.approved_by == Some(principal.user_id) {
        return Err(AppError::SelfApproval);
    }
    let missing = |what: &str| AppError::Precondition {
        code: "OPENING_ACCOUNTS",
        message: format!("{what} is missing from the chart"),
    };
    let accounts = store.list_accounts(org).await?;
    let account = |code: &str, what: &str| {
        accounts
            .iter()
            .find(|a| a.code == code && a.active)
            .map(|a| a.id)
            .ok_or_else(|| missing(what))
    };
    let receivables = account(RECEIVABLES_ACCOUNT, "the receivables account")?;
    let opening = account(OPENING_BALANCES_ACCOUNT, "the opening balances account")?;
    let journal = store
        .list_journals(org)
        .await?
        .into_iter()
        .find(|j| j.code == ADJUSTMENTS_JOURNAL && j.active)
        .map(|j| j.id)
        .ok_or_else(|| missing("the adjustments journal"))?;
    let mut invoices = Vec::new();
    for r in file.rows.iter().filter(|r| r.status == UploadRowStatus::Ok) {
        let (Some(customer), Some(c)) = (r.customer_id, &r.checked) else {
            return Err(AppError::internal("ok row without customer or figures"));
        };
        let amount = Money::parse("amount", &c.amount).map_err(AppError::internal)?;
        let invoice = OpeningInvoiceId::new();
        let text = format!("Opening invoice {}", c.invoice_number);
        let entry = EntryDraft {
            branch: c.branch_id,
            journal,
            date: c.invoice_date,
            source: Source {
                kind: "opening_invoice".into(),
                id: invoice.as_uuid(),
            },
            description: Some(text.clone()),
            approved_by: file.approved_by,
            lines: vec![
                LineDraft {
                    account: receivables,
                    partner: Partner::Customer(customer),
                    description: Some(text.clone()),
                    tax_code: None,
                    due_date: Some(c.due_date),
                    side: Side::Debit,
                    amount,
                },
                LineDraft {
                    account: opening,
                    partner: Partner::None,
                    description: Some(text),
                    tax_code: None,
                    due_date: None,
                    side: Side::Credit,
                    amount,
                },
            ],
        };
        entry.validate().map_err(|e| AppError::Precondition {
            code: "ENTRY_RULES",
            message: e.to_string(),
        })?;
        invoices.push(NewOpeningInvoice {
            id: invoice,
            row: r.row,
            customer,
            branch: c.branch_id,
            invoice_number: c.invoice_number.clone(),
            invoice_date: c.invoice_date,
            due_date: c.due_date,
            amount,
            entry,
        });
    }
    // Brought in by another file since this one was checked?
    let keys: Vec<String> = invoices
        .iter()
        .map(|i| number_key(&i.invoice_number))
        .collect();
    let taken: BTreeSet<String> = store.imported_numbers(org, &keys).await?;
    if let Some(first) = invoices
        .iter()
        .find(|i| taken.contains(&number_key(&i.invoice_number)))
    {
        return Err(AppError::Duplicate {
            code: "INVOICE_ALREADY_IMPORTED",
            message: format!(
                "invoice {} (row {}) was brought in by another file: check the file again",
                first.invoice_number, first.row
            ),
        });
    }
    store
        .apply_import(&meta, id, expected_version, Some(&invoices))
        .await
}

pub async fn get_import<S: OpeningInvoiceStore>(
    store: &S,
    principal: &Principal,
    id: OpeningImportId,
) -> AppResult<OpeningImport> {
    require_reader(principal)?;
    load(store, principal, id).await
}

pub async fn list_imports<S: OpeningInvoiceStore>(
    store: &S,
    principal: &Principal,
    page: Page,
) -> AppResult<Paged<OpeningImport>> {
    require_reader(principal)?;
    store.list_imports(principal.organization_id(), page).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_read_as_typed_and_never_rounded() {
        assert_eq!(
            owed("18,400.00").map(|m| m.to_string()),
            Ok("18400.00".into())
        );
        assert_eq!(owed(" 950 ").map(|m| m.to_string()), Ok("950.00".into()));
        assert!(
            owed("12.345").is_err(),
            "a third place is refused, not rounded"
        );
        assert!(owed("0").is_err());
        assert!(owed("-5").is_err());
    }

    #[test]
    fn invoice_numbers_are_unique_by_trimmed_upper_case() {
        assert_eq!(number_key(" old-inv-7 "), "OLD-INV-7");
    }

    #[test]
    fn the_template_reads_back() {
        let bytes = {
            let mut w = csv::Writer::from_writer(Vec::new());
            w.write_record(FIELDS).expect("header");
            w.into_inner().expect("bytes")
        };
        let (_, columns, rows) = read_file("t.csv", &bytes).expect("reads");
        assert_eq!(columns.len(), FIELDS.len());
        assert!(rows.is_empty());
    }
}
