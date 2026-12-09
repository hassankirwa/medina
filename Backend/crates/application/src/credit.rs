//! Customer credit (plan `sales-customers`, phase 2; BD-48, BD-51).
//!
//! - A credit limit changes only through a request: finance (`customers.credit.manage`) asks
//!   for a new limit with a reason; the director or super administrator
//!   (`customers.credit.approve`) approves or rejects it, never the requester
//!   (`SELF_APPROVAL`); the requester may withdraw it. One request per customer is open at a
//!   time. Approving sets the limit.
//! - Finance records a customer's balance, split by age, by hand or from a balance file of the
//!   current system; the latest one is in force (`docs/finance_later.md`).
//! - Whoever reads customers sees each one's limit, credit used, available credit and total
//!   overdue (sales need them on a call); the age bands, balance history, limit requests,
//!   credit control and balance files need `customers.credit.manage` or
//!   `customers.credit.approve` (BD-51).
//!
//! Credit used = latest balance + confirmed orders not yet invoiced, which are none until
//! sales orders exist.

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::identity::Permission;
use medina_domain::sales::credit::{self, Ageing, CreditError};
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BalanceUploadRunId, CreditLimitRequestId, CustomerId, CustomerImportRunId,
};
use sha2::{Digest, Sha256};
use time::Date;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::identity::Principal;
use crate::ports::credit::{
    BalanceUploadRow, BalanceUploadRun, CreditControlFilter, CreditControlRow, CreditFigures,
    CreditLimitRequest, CreditStore, CustomerBalance, LimitDecision, LimitRequestFilter,
    LimitRequestStatus, NewBalance, NewBalanceUpload, NewLimitRequest, UploadColumn,
    UploadRowError, UploadRowStatus, UploadRunStatus,
};
use crate::ports::customer_import::{CustomerImportStore, ImportRunStatus, RowOutcome};
use crate::ports::customers::CustomerStore;
use crate::ports::pricing::PriceStore;
use crate::price_import::{MAX_IMPORT_BYTES, format_of, read_cells, squash};

/// Confirmed orders not yet invoiced: none until sales orders exist.
pub fn open_orders() -> Decimal {
    let mut zero = Decimal::ZERO;
    zero.rescale(2);
    zero
}

fn credit_error(e: CreditError) -> AppError {
    AppError::field(e.field, e.message)
}

/// Requests limits, records balances, uploads balance files.
fn require_manage(principal: &Principal) -> AppResult<()> {
    principal.require(Permission::CustomersCreditManage)
}

/// Reads credit detail: finance or an approver.
fn require_detail(principal: &Principal) -> AppResult<()> {
    principal
        .require(Permission::CustomersCreditApprove)
        .or_else(|_| require_manage(principal))
}

/// Whether the caller sees age bands, balance history and limit requests.
pub fn reads_detail(principal: &Principal) -> bool {
    require_detail(principal).is_ok()
}

/// The credit figures of customers the caller has already read.
pub async fn figures<S: CreditStore>(
    store: &S,
    principal: &Principal,
    customers: &[CustomerId],
) -> AppResult<BTreeMap<CustomerId, CreditFigures>> {
    principal.require_somewhere(Permission::CustomersRead)?;
    store
        .credit_figures(principal.organization_id(), customers)
        .await
}

/// Asks for a new credit limit for a customer (zero: no credit), with a reason. Requires
/// `customers.credit.manage` and an `Idempotency-Key`.
#[allow(clippy::too_many_arguments)]
pub async fn request_limit<S: CreditStore + CustomerStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: Option<IdempotencyKey>,
    customer: CustomerId,
    requested_limit: &str,
    reason: &str,
    import_run: Option<CustomerImportRunId>,
) -> AppResult<CreditLimitRequest> {
    require_manage(principal)?;
    let org = principal.organization_id();
    store
        .get_customer(org, customer)
        .await?
        .ok_or(AppError::NotFound("customer"))?;
    let mut errors = Vec::new();
    let limit = credit::limit(requested_limit)
        .map_err(|e| {
            errors.push(FieldError {
                field: e.field.into(),
                message: e.message.into(),
            })
        })
        .ok();
    let reason = credit::text("reason", reason, 1000)
        .map_err(|e| {
            errors.push(FieldError {
                field: e.field.into(),
                message: e.message.into(),
            })
        })
        .ok();
    let (Some(limit), Some(reason)) = (limit, reason) else {
        return Err(AppError::Validation(errors));
    };
    store
        .request_limit(
            &principal.command(request_id, idempotency),
            &NewLimitRequest {
                customer_id: customer,
                requested_limit: limit,
                reason,
                import_run_id: import_run,
            },
        )
        .await
}

/// Approves, rejects (comment required) or withdraws an open request. Approving and rejecting
/// need `customers.credit.approve` and never the requester; withdrawing is the requester's.
pub async fn decide_limit<S: CreditStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: CreditLimitRequestId,
    expected_version: i32,
    decision: LimitDecision,
    comment: Option<&str>,
) -> AppResult<CreditLimitRequest> {
    match decision {
        LimitDecision::Approve | LimitDecision::Reject => {
            principal.require(Permission::CustomersCreditApprove)?
        }
        LimitDecision::Withdraw => require_manage(principal)?,
    }
    let request = store
        .get_limit_request(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("credit limit request"))?;
    if request.status != LimitRequestStatus::Submitted {
        return Err(AppError::InvalidState(format!(
            "{} is already {}",
            request.code,
            request.status.as_str()
        )));
    }
    let mine = request.requested_by == principal.user_id;
    match decision {
        LimitDecision::Approve | LimitDecision::Reject if mine => {
            return Err(AppError::SelfApproval);
        }
        LimitDecision::Withdraw if !mine => {
            return Err(AppError::Forbidden(
                "only the person who asked for a limit change withdraws it".into(),
            ));
        }
        _ => {}
    }
    let comment = comment.map(str::trim).filter(|c| !c.is_empty());
    if let Some(c) = comment {
        credit::text("comment", c, 1000).map_err(credit_error)?;
    }
    if decision == LimitDecision::Reject && comment.is_none() {
        return Err(AppError::field(
            "comment",
            "say why the limit change is rejected",
        ));
    }
    store
        .decide_limit(
            &principal.command(request_id, None),
            id,
            expected_version,
            decision,
            comment,
        )
        .await
}

pub async fn get_limit_request<S: CreditStore>(
    store: &S,
    principal: &Principal,
    id: CreditLimitRequestId,
) -> AppResult<CreditLimitRequest> {
    require_detail(principal)?;
    store
        .get_limit_request(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("credit limit request"))
}

pub async fn list_limit_requests<S: CreditStore>(
    store: &S,
    principal: &Principal,
    filter: &LimitRequestFilter,
    page: Page,
) -> AppResult<Paged<CreditLimitRequest>> {
    require_detail(principal)?;
    store
        .list_limit_requests(principal.organization_id(), filter, page)
        .await
}

/// A balance as typed: amounts in KES (blank bands: zero; blank not-due: what the others
/// leave), dated today or earlier.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BalanceInput {
    pub as_of: Option<Date>,
    pub balance: String,
    pub not_due: Option<String>,
    pub days_1_30: Option<String>,
    pub days_31_60: Option<String>,
    pub days_61_90: Option<String>,
    pub days_90_plus: Option<String>,
    pub note: Option<String>,
}

/// The checked balance, or every wrong field.
fn checked_balance(
    input: &BalanceInput,
    today: Date,
) -> Result<(Date, Decimal, Ageing), Vec<FieldError>> {
    let mut errors: Vec<FieldError> = Vec::new();
    let mut amount = |field: &'static str, raw: Option<&str>, negative: bool| -> Option<Decimal> {
        let text = raw.map(str::trim).filter(|t| !t.is_empty())?;
        credit::money(field, text, negative)
            .map_err(|e| {
                errors.push(FieldError {
                    field: e.field.into(),
                    message: e.message.into(),
                })
            })
            .ok()
    };
    let balance = amount(
        "balance",
        Some(input.balance.as_str())
            .filter(|b| !b.trim().is_empty())
            .or(Some("?")),
        true,
    );
    let not_due = amount("not_due", input.not_due.as_deref(), true);
    let overdue = [
        amount("days_1_30", input.days_1_30.as_deref(), false),
        amount("days_31_60", input.days_31_60.as_deref(), false),
        amount("days_61_90", input.days_61_90.as_deref(), false),
        amount("days_90_plus", input.days_90_plus.as_deref(), false),
    ];
    let as_of = match input.as_of {
        Some(d) => credit::as_of(d, today)
            .map_err(|e| {
                errors.push(FieldError {
                    field: e.field.into(),
                    message: e.message.into(),
                })
            })
            .ok(),
        None => {
            errors.push(FieldError {
                field: "as_of".into(),
                message: "give the date of the balance".into(),
            });
            None
        }
    };
    match (balance, as_of) {
        (Some(balance), Some(as_of)) if errors.is_empty() => {
            credit::ageing(balance, not_due, overdue)
                .map(|a| (as_of, balance, a))
                .map_err(|e| {
                    vec![FieldError {
                        field: e.field.into(),
                        message: e.message.into(),
                    }]
                })
        }
        _ => Err(errors),
    }
}

fn note(raw: Option<&str>) -> AppResult<Option<String>> {
    match raw.map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(None),
        Some(t) if t.chars().count() <= 500 => Ok(Some(t.to_owned())),
        Some(_) => Err(AppError::field("note", "is at most 500 characters")),
    }
}

/// What a recorded balance hits once the customer has ledger history.
const ON_LEDGER: &str = "the balance comes from posted entries; record a payment or an invoice";

fn ledger_balance() -> AppError {
    AppError::Precondition {
        code: "BALANCE_ON_LEDGER",
        message: format!("This customer is on the ledger: {ON_LEDGER}."),
    }
}

/// Whether the customer has ledger history, so recorded balances no longer count.
async fn on_ledger<S: CreditStore>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
) -> AppResult<bool> {
    Ok(store
        .credit_figures(principal.organization_id(), &[customer])
        .await?
        .get(&customer)
        .and_then(|f| f.balance)
        .is_some_and(|b| b.from_ledger))
}

/// Records a customer's balance by hand; refused (`BALANCE_ON_LEDGER`) once the customer
/// has ledger history. Requires `customers.credit.manage`.
pub async fn record_balance<S: CreditStore + CustomerStore + PriceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    customer: CustomerId,
    input: &BalanceInput,
) -> AppResult<CustomerBalance> {
    require_manage(principal)?;
    let org = principal.organization_id();
    store
        .get_customer(org, customer)
        .await?
        .ok_or(AppError::NotFound("customer"))?;
    if on_ledger(store, principal, customer).await? {
        return Err(ledger_balance());
    }
    let today = store.latest_local_date(org).await?;
    let (as_of, balance, ageing) = checked_balance(input, today).map_err(AppError::Validation)?;
    let note = note(input.note.as_deref())?;
    store
        .record_balance(
            &principal.command(request_id, Some(idempotency)),
            &NewBalance {
                customer_id: customer,
                as_of,
                balance,
                ageing,
                note,
            },
        )
        .await
}

/// A customer's recorded balances, the one in force first.
pub async fn list_balances<S: CreditStore>(
    store: &S,
    principal: &Principal,
    customer: CustomerId,
    page: Page,
) -> AppResult<Paged<CustomerBalance>> {
    require_detail(principal)?;
    store
        .list_balances(principal.organization_id(), customer, page)
        .await
}

/// Credit control: every customer with their limit, balance and age bands.
pub async fn credit_control<S: CreditStore>(
    store: &S,
    principal: &Principal,
    filter: &CreditControlFilter,
    page: Page,
) -> AppResult<Paged<CreditControlRow>> {
    require_detail(principal)?;
    store
        .credit_control(principal.organization_id(), filter, page)
        .await
}

/// What raising the opening limits of an import's customers came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportLimits {
    pub raised: Vec<CreditLimitRequest>,
    /// (customer code, why no request was raised)
    pub skipped: Vec<(String, String)>,
}

/// Raises a limit request for each customer an applied import created whose row had a credit
/// limit, unless the customer has a limit or an open request by now (so running it again
/// raises nothing new). Requires `customers.credit.manage`.
pub async fn raise_import_limits<S: CreditStore + CustomerStore + CustomerImportStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    import: CustomerImportRunId,
) -> AppResult<ImportLimits> {
    require_manage(principal)?;
    let org = principal.organization_id();
    let run = store
        .get_import_run(org, import)
        .await?
        .ok_or(AppError::NotFound("customer import"))?;
    if run.status != ImportRunStatus::Applied {
        return Err(AppError::InvalidState(
            "apply the import first: its customers do not exist yet".into(),
        ));
    }
    let wanted: Vec<(CustomerId, String, String)> = run
        .rows
        .iter()
        .filter_map(|r| match (&r.outcome, r.values.get("credit_limit")) {
            (Some(RowOutcome::Created { customer_id, code }), Some(limit))
                if !limit.trim().is_empty() =>
            {
                Some((*customer_id, code.clone(), limit.clone()))
            }
            _ => None,
        })
        .collect();
    let ids: Vec<CustomerId> = wanted.iter().map(|(id, _, _)| *id).collect();
    let figures = store.credit_figures(org, &ids).await?;
    let mut out = ImportLimits {
        raised: Vec::new(),
        skipped: Vec::new(),
    };
    let reason = format!(
        "Opening credit limit from the customer import of {}",
        run.file_name
    );
    for (id, code, limit) in wanted {
        let f = figures.get(&id);
        if f.is_some_and(|f| f.credit_limit.is_some()) {
            out.skipped
                .push((code, "already has a credit limit".into()));
            continue;
        }
        if let Some(p) = f.and_then(|f| f.pending.as_ref()) {
            out.skipped
                .push((code, format!("{} is already open", p.code)));
            continue;
        }
        match request_limit(
            store,
            principal,
            request_id.clone(),
            None,
            id,
            &limit,
            &reason,
            Some(import),
        )
        .await
        {
            Ok(r) => out.raised.push(r),
            Err(AppError::Validation(fields)) => out.skipped.push((
                code,
                fields.first().map_or_else(
                    || "not a valid limit".into(),
                    |f| format!("{}: {}", f.field, f.message),
                ),
            )),
            // Each request commits on its own: a refusal for one customer (a request opened
            // meanwhile, a status change …) is reported with it and the rest go on (review
            // 2026-12-08: returning here hid the requests already raised).
            Err(
                AppError::Precondition { message, .. }
                | AppError::InvalidState(message)
                | AppError::Duplicate { message, .. },
            ) => out.skipped.push((code, message)),
            Err(AppError::VersionConflict) => out
                .skipped
                .push((code, "changed meanwhile; raise it from the customer".into())),
            Err(e) if out.raised.is_empty() => return Err(e),
            Err(_) => {
                out.skipped
                    .push((code, "not raised: the request failed; try again".into()));
                break;
            }
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------
// Balance files

/// Most data rows a balance file may have.
pub const MAX_UPLOAD_ROWS: usize = 5000;

/// The fields a balance file is read for, in template order.
pub const UPLOAD_FIELDS: [&str; 9] = [
    "customer_code",
    "balance",
    "not_due",
    "days_1_30",
    "days_31_60",
    "days_61_90",
    "days_90_plus",
    "as_of",
    "note",
];

/// Other names a column is recognised by (squashed: lower case, letters and digits only).
fn aliases(field: &str) -> &'static [&'static str] {
    match field {
        "customer_code" => &[
            "customercode",
            "code",
            "customer",
            "account",
            "accountcode",
            "accountno",
            "custcode",
            "legacycode",
        ],
        "balance" => &[
            "balance",
            "total",
            "totalbalance",
            "outstanding",
            "amount",
            "balancedue",
        ],
        "not_due" => &["notdue", "current", "notyetdue"],
        "days_1_30" => &["130", "130days", "days130", "1to30", "1to30days"],
        "days_31_60" => &["3160", "3160days", "days3160", "31to60", "31to60days"],
        "days_61_90" => &["6190", "6190days", "days6190", "61to90", "61to90days"],
        "days_90_plus" => &[
            "90",
            "90plus",
            "over90",
            "over90days",
            "90days",
            "91",
            "91plus",
            "days90plus",
        ],
        "as_of" => &["asof", "date", "balancedate", "asat", "asatdate"],
        "note" => &["note", "notes", "remarks", "comment"],
        _ => &[],
    }
}

/// A balance file template: the columns and one synthetic example row.
pub fn upload_template(principal: &Principal) -> AppResult<Vec<u8>> {
    require_manage(principal)?;
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record(UPLOAD_FIELDS).map_err(AppError::internal)?;
    w.write_record([
        "CUS-00001",
        "94800.00",
        "82400.00",
        "0.00",
        "12400.00",
        "0.00",
        "0.00",
        "2026-12-01",
        "",
    ])
    .map_err(AppError::internal)?;
    w.into_inner().map_err(AppError::internal)
}

/// A date as typed: 2026-12-01 or 01/12/2026 (day first, as in Kenya).
pub fn parse_date(raw: &str) -> Option<Date> {
    let t = raw.trim();
    let t = t.get(..10).unwrap_or(t);
    let (y, m, d) = if let Some((a, rest)) = t.split_once('-') {
        let (b, c) = rest.split_once('-')?;
        (a, b, c)
    } else {
        let (d, rest) = t.split_once('/')?;
        let (m, y) = rest.split_once('/')?;
        (y, m, d)
    };
    let month = time::Month::try_from(m.parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(y.parse().ok()?, month, d.parse().ok()?).ok()
}

type ReadUpload = (
    Option<String>,
    Vec<UploadColumn>,
    Vec<(u32, BTreeMap<String, String>)>,
);

fn read_upload(file_name: &str, bytes: &[u8]) -> AppResult<ReadUpload> {
    let format = format_of(file_name)?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(AppError::field("file", "is over 10 MiB"));
    }
    let (sheet, mut cells) = read_cells(format, bytes)?;
    if cells.is_empty() {
        return Err(AppError::field("file", "is empty"));
    }
    let (_, header) = cells.remove(0);
    if cells.len() > MAX_UPLOAD_ROWS {
        return Err(AppError::field(
            "file",
            format!(
                "has {} rows; an upload reads up to {MAX_UPLOAD_ROWS}",
                cells.len()
            ),
        ));
    }
    let mut at: BTreeMap<&'static str, usize> = BTreeMap::new();
    for field in UPLOAD_FIELDS {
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
    for required in ["customer_code", "balance"] {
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

fn money_text(d: Decimal) -> String {
    format!("{d:.2}")
}

/// Reads a balance file and checks every row; the check is kept as a run to apply. Requires
/// `customers.credit.manage`.
pub async fn check_upload<S: CreditStore + PriceStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    file_name: &str,
    bytes: &[u8],
) -> AppResult<BalanceUploadRun> {
    require_manage(principal)?;
    let org = principal.organization_id();
    let (sheet, columns, values) = read_upload(file_name, bytes)?;
    let today = store.latest_local_date(org).await?;
    let codes: Vec<String> = values
        .iter()
        .filter_map(|(_, v)| v.get("customer_code").map(|c| c.trim().to_string()))
        .collect();
    let found = store.customers_by_code(org, &codes).await?;
    let lookup = |code: &str| {
        let lower = code.trim().to_lowercase();
        found.iter().find(|c| {
            c.code.to_lowercase() == lower
                || c.legacy_code
                    .as_deref()
                    .is_some_and(|l| l.to_lowercase() == lower)
        })
    };
    let mut seen: BTreeMap<CustomerId, u32> = BTreeMap::new();
    let mut rows = Vec::with_capacity(values.len());
    for (row, v) in values {
        let mut errors: Vec<UploadRowError> = Vec::new();
        let customer = match v.get("customer_code") {
            None => {
                errors.push(UploadRowError {
                    field: "customer_code".into(),
                    message: "is empty".into(),
                });
                None
            }
            Some(code) => match lookup(code) {
                None => {
                    errors.push(UploadRowError {
                        field: "customer_code".into(),
                        message: format!("no customer has the code {code}"),
                    });
                    None
                }
                Some(c) => {
                    if c.on_ledger {
                        errors.push(UploadRowError {
                            field: "customer_code".into(),
                            message: format!("{} is on the ledger: {ON_LEDGER}", c.code),
                        });
                    }
                    if let Some(first) = seen.get(&c.id) {
                        errors.push(UploadRowError {
                            field: "customer_code".into(),
                            message: format!("{} is already in row {first}", c.code),
                        });
                    } else {
                        seen.insert(c.id, row);
                    }
                    Some(c)
                }
            },
        };
        // A blank date: the balance is today's.
        let as_of = match v.get("as_of").filter(|raw| !raw.trim().is_empty()) {
            None => Some(today),
            Some(raw) => match parse_date(raw) {
                Some(d) => Some(d),
                None => {
                    errors.push(UploadRowError {
                        field: "as_of".into(),
                        message: format!("\"{raw}\" is not a date such as 2026-12-01"),
                    });
                    None
                }
            },
        };
        let input = BalanceInput {
            as_of,
            balance: v.get("balance").cloned().unwrap_or_default(),
            not_due: v.get("not_due").cloned(),
            days_1_30: v.get("days_1_30").cloned(),
            days_31_60: v.get("days_31_60").cloned(),
            days_61_90: v.get("days_61_90").cloned(),
            days_90_plus: v.get("days_90_plus").cloned(),
            note: v.get("note").cloned(),
        };
        let checked = match checked_balance(&input, today) {
            Ok(c) => Some(c),
            Err(fields) => {
                for f in fields {
                    // A missing date already said why when it could not be read.
                    if f.field == "as_of" && v.contains_key("as_of") && as_of.is_none() {
                        continue;
                    }
                    errors.push(UploadRowError {
                        field: f.field,
                        message: f.message,
                    });
                }
                None
            }
        };
        if v.get("note")
            .is_some_and(|n| n.trim().chars().count() > 500)
        {
            errors.push(UploadRowError {
                field: "note".into(),
                message: "is at most 500 characters".into(),
            });
        }
        let ok = errors.is_empty();
        rows.push(BalanceUploadRow {
            row,
            status: if ok {
                UploadRowStatus::Ok
            } else {
                UploadRowStatus::Error
            },
            errors,
            customer_id: customer.map(|c| c.id),
            customer_code: customer.map(|c| c.code.clone()),
            customer_name: customer.map(|c| c.name.clone()),
            checked: checked.filter(|_| ok).map(|(as_of, balance, a)| {
                BTreeMap::from([
                    ("as_of".to_string(), as_of.to_string()),
                    ("balance".to_string(), money_text(balance)),
                    ("not_due".to_string(), money_text(a.not_due)),
                    ("days_1_30".to_string(), money_text(a.days_1_30)),
                    ("days_31_60".to_string(), money_text(a.days_31_60)),
                    ("days_61_90".to_string(), money_text(a.days_61_90)),
                    ("days_90_plus".to_string(), money_text(a.days_90_plus)),
                ])
            }),
            values: v,
        });
    }
    store
        .save_balance_upload(
            &principal.command(request_id, None),
            &NewBalanceUpload {
                file_name: file_name.trim().to_string(),
                file_sha256: hex::encode(Sha256::digest(bytes)),
                sheet,
                columns,
                rows,
            },
        )
        .await
}

fn stored_amount(checked: &BTreeMap<String, String>, field: &str) -> AppResult<Decimal> {
    let text = checked
        .get(field)
        .ok_or_else(|| AppError::internal(format!("checked row without {field}")))?;
    Decimal::from_str_exact(text).map_err(AppError::internal)
}

/// Records the ok rows of a checked balance file in one transaction. Rows with errors are
/// left out. A file is applied once. Requires `customers.credit.manage` and an
/// `Idempotency-Key`.
pub async fn apply_upload<S: CreditStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: BalanceUploadRunId,
) -> AppResult<BalanceUploadRun> {
    require_manage(principal)?;
    let run = store
        .get_balance_upload(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("balance upload"))?;
    let meta = principal.command(request_id, Some(idempotency));
    if run.status == UploadRunStatus::Applied {
        return store.apply_balance_upload(&meta, id, &[]).await;
    }
    // A customer that reached the ledger after the check keeps its ledger balance.
    let named: Vec<CustomerId> = run.rows.iter().filter_map(|r| r.customer_id).collect();
    let ledger: BTreeSet<CustomerId> = store
        .credit_figures(principal.organization_id(), &named)
        .await?
        .into_iter()
        .filter(|(_, f)| f.balance.is_some_and(|b| b.from_ledger))
        .map(|(id, _)| id)
        .collect();
    let mut customers = BTreeSet::new();
    let mut balances = Vec::new();
    for row in run.rows.iter().filter(|r| r.status == UploadRowStatus::Ok) {
        let (Some(customer), Some(checked)) = (row.customer_id, &row.checked) else {
            return Err(AppError::internal("ok row without customer or figures"));
        };
        if ledger.contains(&customer) || !customers.insert(customer) {
            continue;
        }
        let as_of = checked
            .get("as_of")
            .and_then(|d| parse_date(d))
            .ok_or_else(|| AppError::internal("checked row without a date"))?;
        balances.push(NewBalance {
            customer_id: customer,
            as_of,
            balance: stored_amount(checked, "balance")?,
            ageing: Ageing {
                not_due: stored_amount(checked, "not_due")?,
                days_1_30: stored_amount(checked, "days_1_30")?,
                days_31_60: stored_amount(checked, "days_31_60")?,
                days_61_90: stored_amount(checked, "days_61_90")?,
                days_90_plus: stored_amount(checked, "days_90_plus")?,
            },
            note: row
                .values
                .get("note")
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty()),
        });
    }
    store.apply_balance_upload(&meta, id, &balances).await
}

pub async fn get_upload<S: CreditStore>(
    store: &S,
    principal: &Principal,
    id: BalanceUploadRunId,
) -> AppResult<BalanceUploadRun> {
    require_detail(principal)?;
    store
        .get_balance_upload(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("balance upload"))
}

pub async fn list_uploads<S: CreditStore>(
    store: &S,
    principal: &Principal,
    page: Page,
) -> AppResult<Paged<BalanceUploadRun>> {
    require_detail(principal)?;
    store
        .list_balance_uploads(principal.organization_id(), page)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::CommandMeta;
    use crate::ports::credit::CustomerRef;
    use medina_domain::shared::ids::{OrganizationId, UserId};
    use time::Month;

    fn day(n: u8) -> Date {
        Date::from_calendar_date(2026, Month::December, n).unwrap()
    }

    fn input(balance: &str) -> BalanceInput {
        BalanceInput {
            as_of: Some(day(1)),
            balance: balance.into(),
            ..BalanceInput::default()
        }
    }

    #[test]
    fn a_balance_is_checked_with_its_bands() {
        let mut i = input("94,800.00");
        i.not_due = Some("82400".into());
        i.days_31_60 = Some("12400.00".into());
        let (as_of, balance, a) = checked_balance(&i, day(7)).unwrap();
        assert_eq!(as_of, day(1));
        assert_eq!(balance.to_string(), "94800.00");
        assert_eq!(a.days_31_60.to_string(), "12400.00");
        assert_eq!(a.days_1_30.to_string(), "0.00");

        i.not_due = Some("80000".into());
        let errors = checked_balance(&i, day(7)).unwrap_err();
        assert_eq!(errors[0].field, "balance");
    }

    #[test]
    fn every_wrong_balance_field_is_named() {
        let i = BalanceInput {
            as_of: Some(day(9)),
            balance: "abc".into(),
            days_1_30: Some("-5".into()),
            ..BalanceInput::default()
        };
        let fields: Vec<String> = checked_balance(&i, day(7))
            .unwrap_err()
            .into_iter()
            .map(|f| f.field)
            .collect();
        assert_eq!(fields, ["balance", "days_1_30", "as_of"]);
        let undated = BalanceInput {
            as_of: None,
            ..input("10")
        };
        assert_eq!(
            checked_balance(&undated, day(7)).unwrap_err()[0].field,
            "as_of"
        );
    }

    #[test]
    fn dates_are_read_year_first_or_day_first() {
        assert_eq!(parse_date("2026-12-01"), Some(day(1)));
        assert_eq!(parse_date("01/12/2026"), Some(day(1)));
        assert_eq!(parse_date("2026-12-01T00:00:00"), Some(day(1)));
        assert_eq!(parse_date("12/31/2026"), None);
        assert_eq!(parse_date("yesterday"), None);
    }

    #[test]
    fn balance_files_are_read_by_column_name() {
        let csv = "Account Code,Total Balance,Current,1-30,31-60,61-90,Over 90,As at\n\
                   CUS-00118,\"94,800.00\",82400,0,12400,0,0,01/12/2026\n";
        let (_, columns, rows) = read_upload("balances.csv", csv.as_bytes()).unwrap();
        let fields: Vec<Option<String>> = columns.iter().map(|c| c.field.clone()).collect();
        assert_eq!(
            fields,
            [
                Some("customer_code".into()),
                Some("balance".into()),
                Some("not_due".into()),
                Some("days_1_30".into()),
                Some("days_31_60".into()),
                Some("days_61_90".into()),
                Some("days_90_plus".into()),
                Some("as_of".into()),
            ]
        );
        assert_eq!(rows[0].1["balance"], "94,800.00");
        assert!(read_upload("x.csv", b"name,amount\nA,1\n").is_err());
    }

    /// Holds one request; records the decision it was asked for.
    struct OneRequest {
        request: CreditLimitRequest,
        decided: std::sync::Mutex<Option<LimitDecision>>,
    }

    impl OneRequest {
        fn by(requester: UserId) -> Self {
            Self {
                request: CreditLimitRequest {
                    id: CreditLimitRequestId::new(),
                    code: "CLR-00001".into(),
                    customer_id: CustomerId::new(),
                    customer_code: "CUS-00001".into(),
                    customer_name: "Example Pharmacy".into(),
                    home_branch_name: None,
                    current_limit: None,
                    requested_limit: Decimal::ONE_HUNDRED,
                    reason: "Pays within terms".into(),
                    status: LimitRequestStatus::Submitted,
                    import_run_id: None,
                    requested_by: requester,
                    requested_by_name: "Finance".into(),
                    requested_at: time::OffsetDateTime::UNIX_EPOCH,
                    decided_by_name: None,
                    decided_at: None,
                    decision_comment: None,
                    version: 1,
                },
                decided: std::sync::Mutex::new(None),
            }
        }
    }

    impl CreditStore for OneRequest {
        async fn request_limit(
            &self,
            _: &CommandMeta,
            _: &NewLimitRequest,
        ) -> AppResult<CreditLimitRequest> {
            unimplemented!()
        }
        async fn decide_limit(
            &self,
            _: &CommandMeta,
            _: CreditLimitRequestId,
            _: i32,
            decision: LimitDecision,
            _: Option<&str>,
        ) -> AppResult<CreditLimitRequest> {
            *self.decided.lock().expect("lock") = Some(decision);
            Ok(self.request.clone())
        }
        async fn get_limit_request(
            &self,
            _: OrganizationId,
            _: CreditLimitRequestId,
        ) -> AppResult<Option<CreditLimitRequest>> {
            Ok(Some(self.request.clone()))
        }
        async fn list_limit_requests(
            &self,
            _: OrganizationId,
            _: &LimitRequestFilter,
            _: Page,
        ) -> AppResult<Paged<CreditLimitRequest>> {
            unimplemented!()
        }
        async fn record_balance(
            &self,
            _: &CommandMeta,
            _: &NewBalance,
        ) -> AppResult<CustomerBalance> {
            unimplemented!()
        }
        async fn list_balances(
            &self,
            _: OrganizationId,
            _: CustomerId,
            _: Page,
        ) -> AppResult<Paged<CustomerBalance>> {
            unimplemented!()
        }
        async fn credit_control(
            &self,
            _: OrganizationId,
            _: &CreditControlFilter,
            _: Page,
        ) -> AppResult<Paged<CreditControlRow>> {
            unimplemented!()
        }
        async fn credit_figures(
            &self,
            _: OrganizationId,
            _: &[CustomerId],
        ) -> AppResult<BTreeMap<CustomerId, CreditFigures>> {
            unimplemented!()
        }
        async fn customers_by_code(
            &self,
            _: OrganizationId,
            _: &[String],
        ) -> AppResult<Vec<CustomerRef>> {
            unimplemented!()
        }
        async fn save_balance_upload(
            &self,
            _: &CommandMeta,
            _: &NewBalanceUpload,
        ) -> AppResult<BalanceUploadRun> {
            unimplemented!()
        }
        async fn get_balance_upload(
            &self,
            _: OrganizationId,
            _: BalanceUploadRunId,
        ) -> AppResult<Option<BalanceUploadRun>> {
            unimplemented!()
        }
        async fn list_balance_uploads(
            &self,
            _: OrganizationId,
            _: Page,
        ) -> AppResult<Paged<BalanceUploadRun>> {
            unimplemented!()
        }
        async fn apply_balance_upload(
            &self,
            _: &CommandMeta,
            _: BalanceUploadRunId,
            _: &[NewBalance],
        ) -> AppResult<BalanceUploadRun> {
            unimplemented!()
        }
    }

    fn with(permissions: &[Permission]) -> Principal {
        Principal::for_tests(medina_domain::identity::Access::new(
            permissions.iter().copied(),
            medina_domain::identity::BranchScope::Only(std::collections::BTreeSet::new()),
        ))
    }

    #[tokio::test]
    async fn nobody_decides_their_own_request() {
        let owner = with(&[
            Permission::CustomersCreditManage,
            Permission::CustomersCreditApprove,
        ]);
        let store = OneRequest::by(owner.user_id);
        let id = store.request.id;
        for decision in [LimitDecision::Approve, LimitDecision::Reject] {
            let refused = decide_limit(&store, &owner, None, id, 1, decision, Some("why")).await;
            assert!(
                matches!(refused, Err(AppError::SelfApproval)),
                "{decision:?}"
            );
        }
        // Withdrawing is the requester's alone.
        let director = with(&[
            Permission::CustomersCreditManage,
            Permission::CustomersCreditApprove,
        ]);
        let refused = decide_limit(
            &store,
            &director,
            None,
            id,
            1,
            LimitDecision::Withdraw,
            None,
        )
        .await;
        assert!(matches!(refused, Err(AppError::Forbidden(_))));
        decide_limit(&store, &owner, None, id, 1, LimitDecision::Withdraw, None)
            .await
            .expect("withdrawn");
        assert_eq!(
            *store.decided.lock().expect("lock"),
            Some(LimitDecision::Withdraw)
        );
    }

    #[tokio::test]
    async fn approving_needs_the_approve_permission_and_rejecting_a_comment() {
        let store = OneRequest::by(UserId::new());
        let id = store.request.id;
        let finance = with(&[Permission::CustomersCreditManage]);
        let refused =
            decide_limit(&store, &finance, None, id, 1, LimitDecision::Approve, None).await;
        assert!(matches!(refused, Err(AppError::Forbidden(_))));
        let director = with(&[Permission::CustomersCreditApprove]);
        for blank in [None, Some("  ")] {
            let refused =
                decide_limit(&store, &director, None, id, 1, LimitDecision::Reject, blank).await;
            assert!(matches!(&refused, Err(AppError::Validation(f)) if f[0].field == "comment"));
        }
        decide_limit(&store, &director, None, id, 1, LimitDecision::Approve, None)
            .await
            .expect("approved");
        assert_eq!(
            *store.decided.lock().expect("lock"),
            Some(LimitDecision::Approve)
        );
    }
}
