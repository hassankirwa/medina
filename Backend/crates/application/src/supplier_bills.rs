//! Supplier bills (plan `finance` phase 4.1; designs P1, P2; ADR 0017).
//!
//! - Finance (`finance.manage`) enters a bill from posted receipts of one supplier at one site:
//!   each receipt line becomes a bill line prefilled with what was received at the received
//!   price, under one tax code, then corrected to the supplier's invoice.
//! - A difference from the receipt is an exception that needs a decision. A bill with nothing
//!   to approve posts straight away; accepting the supplier's figures needs `finance.approve`
//!   from someone who did not make the bill; a hold or a dispute stops it posting.
//! - Posting writes the Purchases entry (see `medina_domain::finance::bill`) on the bill date
//!   with the tax rates in force then, and numbers the bill BILL-<year>-<number>.
//! - Finance, the director and the auditor read bills (`finance.read`).

use std::str::FromStr;

use medina_domain::finance::bill::{
    self, BillAccounts, BillError, BillParty, BillStatus, LineDecision, MatchLine, MatchStatus,
};
use medina_domain::finance::entry::{EntryDraft, Source};
use medina_domain::finance::settings::TaxSettings;
use medina_domain::identity::Permission;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{SupplierBillId, SupplierId};
use time::{Date, Duration};
use uuid::Uuid;

use crate::context::{IdempotencyKey, Page, Paged};
use crate::error::{AppError, AppResult, FieldError};
use crate::finance_settings::effective_tax;
use crate::identity::Principal;
use crate::ports::finance::{AccountRow, FinanceStore};
use crate::ports::procurement::ProcurementStore;
use crate::ports::settings::SettingsStore;
use crate::ports::supplier_bills::{
    Bill, BillChanges, BillFilter, BillHeader, BillLine, BillLineInput, BillStep, BillSummary,
    NewBill, ReceiptLineFacts, SupplierBillStore, Worked,
};

/// The chart accounts a bill posts to (the seeded chart; mapped to the package in A3).
pub const PURCHASES_ACCOUNT: &str = "5000";
pub const VARIANCE_ACCOUNT: &str = "5100";
pub const PAYABLES_ACCOUNT: &str = "2100";
pub const PURCHASES_JOURNAL: &str = "PUR";
const MAX_QUANTITY: i64 = 1_000_000_000;
const MAX_TEXT: usize = 500;

/// The header as entered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderInput {
    pub supplier_invoice: String,
    pub bill_date: Date,
    /// From the supplier's terms when left out.
    pub due_date: Option<Date>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewBillInput {
    pub supplier: SupplierId,
    pub receipts: Vec<Uuid>,
    /// Every line starts with this tax code.
    pub tax_code: String,
    pub header: HeaderInput,
}

/// One line's new figures, by line number; lines left out keep theirs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEdit {
    pub line_no: i16,
    pub quantity: i64,
    pub unit_price: String,
    pub tax_code: String,
    pub decision: Option<String>,
    pub decision_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BillEdit {
    pub header: Option<HeaderInput>,
    pub lines: Vec<LineEdit>,
}

pub(crate) fn fe(field: impl Into<String>, message: impl Into<String>) -> FieldError {
    FieldError {
        field: field.into(),
        message: message.into(),
    }
}

pub(crate) fn require_reader(principal: &Principal) -> AppResult<()> {
    principal
        .require(Permission::FinanceRead)
        .or_else(|_| principal.require(Permission::FinanceManage))
        .or_else(|_| principal.require(Permission::FinanceApprove))
}

pub(crate) fn text(
    errors: &mut Vec<FieldError>,
    field: &str,
    raw: Option<&str>,
    max: usize,
    required: bool,
) -> Option<String> {
    let t = raw.map(str::trim).filter(|t| !t.is_empty());
    match t {
        None if required => errors.push(fe(field, "is required")),
        Some(t) if t.chars().count() > max => {
            errors.push(fe(field, format!("is at most {max} characters")))
        }
        _ => {}
    }
    t.map(str::to_owned)
}

/// A billed unit price: VAT-exclusive, zero or more, at most 4 places.
fn unit_price(errors: &mut Vec<FieldError>, field: &str, raw: &str) -> Decimal {
    let t = raw.trim();
    let ok = !t.is_empty()
        && t.len() <= 20
        && t.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && t.matches('.').count() <= 1
        && !t.starts_with('.')
        && !t.ends_with('.');
    match Decimal::from_str_exact(t) {
        Ok(d) if ok && d.normalize().scale() <= 4 && d < Decimal::from(1_000_000_000_000_i64) => d,
        _ => {
            errors.push(fe(
                field,
                "must be a price such as 250 or 262.5, at most 4 places",
            ));
            Decimal::ZERO
        }
    }
}

fn header(
    errors: &mut Vec<FieldError>,
    input: &HeaderInput,
    terms_days: Option<i32>,
) -> BillHeader {
    let supplier_invoice = text(
        errors,
        "supplier_invoice",
        Some(&input.supplier_invoice),
        100,
        true,
    )
    .unwrap_or_default();
    let notes = text(errors, "notes", input.notes.as_deref(), 1000, false);
    let due_date = input
        .due_date
        .unwrap_or_else(|| input.bill_date + Duration::days(i64::from(terms_days.unwrap_or(0))));
    if due_date < input.bill_date {
        errors.push(fe("due_date", "cannot be before the bill date"));
    }
    BillHeader {
        supplier_invoice,
        bill_date: input.bill_date,
        due_date,
        notes,
    }
}

fn match_line(l: &BillLineInput) -> MatchLine {
    MatchLine {
        ordered: l.facts.ordered,
        received: l.facts.received,
        order_price: l.facts.order_price,
        receipt_price: l.facts.receipt_price,
        quantity: l.quantity,
        unit_price: l.unit_price,
        tax_code: l.tax_code.clone(),
        decision: l.decision,
    }
}

fn bill_line(l: &BillLine) -> BillLineInput {
    BillLineInput {
        facts: l.facts.clone(),
        quantity: l.quantity,
        unit_price: l.unit_price,
        tax_code: l.tax_code.clone(),
        decision: l.decision,
        decision_note: l.decision_note.clone(),
    }
}

/// A tax problem as the field it is about, or the bill's.
fn tax_problem(e: &BillError, lines: &[BillLineInput]) -> AppError {
    let at = |code: &str| {
        lines
            .iter()
            .position(|l| l.tax_code == code)
            .map(|i| format!("lines[{i}].tax_code"))
            .unwrap_or_else(|| "tax_code".into())
    };
    match e {
        BillError::UnknownTaxCode(c) | BillError::WithholdingCode(c) => {
            AppError::field(at(c), e.to_string())
        }
        BillError::NoRate { code, .. } => AppError::field(at(code), e.to_string()),
        BillError::NoInputAccount(_) | BillError::MissingAccount(_) => AppError::Precondition {
            code: "BILL_ACCOUNTS",
            message: e.to_string(),
        },
        BillError::TooLarge => AppError::field("lines", e.to_string()),
        BillError::Zero => AppError::Precondition {
            code: "BILL_ZERO",
            message: e.to_string(),
        },
    }
}

/// Clears a decision left on a line that no longer differs; checks the rest.
fn settle_decisions(lines: &mut [BillLineInput], errors: &mut Vec<FieldError>) {
    for (i, l) in lines.iter_mut().enumerate() {
        if !match_line(l).is_exception() {
            l.decision = None;
            l.decision_note = None;
            continue;
        }
        if matches!(l.decision, Some(LineDecision::Hold | LineDecision::Dispute))
            && l.decision_note.is_none()
        {
            errors.push(fe(
                format!("lines[{i}].decision_note"),
                "say why the line is held or disputed",
            ));
        }
    }
}

fn worked(lines: &[BillLineInput], tax: &TaxSettings, date: Date) -> AppResult<Worked> {
    let matched: Vec<MatchLine> = lines.iter().map(match_line).collect();
    let totals = bill::totals(&matched, tax, date).map_err(|e| tax_problem(&e, lines))?;
    Ok(Worked {
        match_status: bill::match_status(&matched),
        exception_count: matched.iter().filter(|l| l.is_exception()).count() as i16,
        totals,
    })
}

/// Lists the supplier's posted receipts with lines not yet billed. Requires `finance.manage`.
pub async fn unbilled_lines<S: SupplierBillStore>(
    store: &S,
    principal: &Principal,
    supplier: SupplierId,
) -> AppResult<Vec<ReceiptLineFacts>> {
    principal.require(Permission::FinanceManage)?;
    store
        .unbilled_lines(principal.organization_id(), supplier, None)
        .await
}

/// Enters a bill from posted receipts. Requires `finance.manage` and approved tax codes.
pub async fn create_bill<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &NewBillInput,
) -> AppResult<Bill>
where
    S: SupplierBillStore + ProcurementStore + SettingsStore,
{
    principal.require(Permission::FinanceManage)?;
    let org = principal.organization_id();
    let supplier = store
        .get_supplier(org, input.supplier)
        .await?
        .ok_or(AppError::NotFound("supplier"))?;
    let mut errors = Vec::new();
    let header = header(&mut errors, &input.header, supplier.payment_terms_days);
    if input.receipts.is_empty() || input.receipts.len() > 50 {
        errors.push(fe("receipt_ids", "name 1 to 50 posted receipts"));
    }
    let tax_code = input.tax_code.trim().to_owned();
    let facts = store
        .unbilled_lines(org, input.supplier, Some(&input.receipts))
        .await?;
    for (i, r) in input.receipts.iter().enumerate() {
        if !facts.iter().any(|f| f.goods_receipt_id == *r) {
            errors.push(fe(
                format!("receipt_ids[{i}]"),
                "is not a posted receipt of this supplier with lines left to bill",
            ));
        }
    }
    let branch = facts.first().map(|f| f.branch_id);
    if facts.iter().any(|f| Some(f.branch_id) != branch) {
        errors.push(fe(
            "receipt_ids",
            "the receipts are at more than one site: enter one bill per site",
        ));
    }
    if facts.len() > 500 {
        errors.push(fe("receipt_ids", "a bill has at most 500 lines"));
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let lines: Vec<BillLineInput> = facts
        .into_iter()
        .map(|f| BillLineInput {
            quantity: f.received,
            unit_price: f.receipt_price.unwrap_or(Decimal::ZERO),
            tax_code: tax_code.clone(),
            decision: None,
            decision_note: None,
            facts: f,
        })
        .collect();
    let (_, tax) = effective_tax(store, org).await?;
    let worked = worked(&lines, &tax, header.bill_date).map_err(|e| match e {
        AppError::Validation(_) => AppError::field("tax_code", "is not an approved VAT code"),
        other => other,
    })?;
    store
        .create_bill(
            &principal.command(request_id, Some(idempotency)),
            &NewBill {
                supplier: input.supplier,
                branch: branch.ok_or(AppError::NotFound("receipt"))?,
                header,
                lines,
                worked,
            },
        )
        .await
}

async fn load<S: SupplierBillStore>(
    store: &S,
    principal: &Principal,
    id: SupplierBillId,
) -> AppResult<Bill> {
    store
        .get_bill(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("supplier bill"))
}

/// Edits a draft: the header and any lines' figures and decisions. Requires `finance.manage`.
pub async fn update_bill<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    id: SupplierBillId,
    expected_version: i32,
    edit: &BillEdit,
) -> AppResult<Bill>
where
    S: SupplierBillStore + ProcurementStore + SettingsStore,
{
    principal.require(Permission::FinanceManage)?;
    let org = principal.organization_id();
    let current = load(store, principal, id).await?;
    if current.status != BillStatus::Draft {
        return Err(AppError::InvalidState("only a draft bill is edited".into()));
    }
    let mut errors = Vec::new();
    let header = match &edit.header {
        Some(h) => {
            let terms = store
                .get_supplier(org, current.supplier_id)
                .await?
                .and_then(|s| s.payment_terms_days);
            self::header(&mut errors, h, terms)
        }
        None => current.header.clone(),
    };
    let mut lines: Vec<BillLineInput> = current.lines.iter().map(bill_line).collect();
    for (i, e) in edit.lines.iter().enumerate() {
        let at = |f: &str| format!("lines[{i}].{f}");
        let Some(pos) = current.lines.iter().position(|l| l.line_no == e.line_no) else {
            errors.push(fe(at("line_no"), "is not a line of this bill"));
            continue;
        };
        if !(0..=MAX_QUANTITY).contains(&e.quantity) {
            errors.push(fe(at("quantity"), "must be 0 or more"));
        }
        let price = unit_price(&mut errors, &at("unit_price"), &e.unit_price);
        let decision = match e
            .decision
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            None => None,
            Some(d) => match LineDecision::from_str(d) {
                Ok(d) => Some(d),
                Err(_) => {
                    errors.push(fe(
                        at("decision"),
                        "must be accept, pay_received, hold or dispute",
                    ));
                    None
                }
            },
        };
        let note = text(
            &mut errors,
            &at("decision_note"),
            e.decision_note.as_deref(),
            MAX_TEXT,
            false,
        );
        let l = &mut lines[pos];
        l.quantity = e.quantity;
        l.unit_price = price;
        l.tax_code = e.tax_code.trim().to_owned();
        l.decision = decision;
        l.decision_note = note;
    }
    settle_decisions(&mut lines, &mut errors);
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let (_, tax) = effective_tax(store, org).await?;
    let worked = worked(&lines, &tax, header.bill_date)?;
    store
        .update_bill(
            &principal.command(request_id, None),
            id,
            expected_version,
            &BillChanges {
                header,
                lines,
                worked,
            },
        )
        .await
}

fn needs_approval(bill: &Bill) -> bool {
    bill.lines
        .iter()
        .map(|l| match_line(&bill_line(l)))
        .any(|l| l.needs_approval())
}

fn ready(bill: &Bill) -> AppResult<()> {
    match bill.match_status {
        MatchStatus::Matched | MatchStatus::Resolved => Ok(()),
        MatchStatus::Undecided => Err(AppError::Precondition {
            code: "BILL_EXCEPTIONS",
            message: "decide every line that differs from the receipt first".into(),
        }),
        MatchStatus::Held | MatchStatus::Disputed => Err(AppError::Precondition {
            code: "BILL_ON_HOLD",
            message: "a line is held or disputed: change its decision when it is settled".into(),
        }),
    }
}

/// Sends a bill with accepted differences for approval. Requires `finance.manage`.
pub async fn submit_bill<S: SupplierBillStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: SupplierBillId,
    expected_version: i32,
) -> AppResult<Bill> {
    principal.require(Permission::FinanceManage)?;
    let bill = load(store, principal, id).await?;
    if bill.status == BillStatus::Draft {
        ready(&bill)?;
        if !needs_approval(&bill) {
            return Err(AppError::Precondition {
                code: "NO_APPROVAL_NEEDED",
                message: "nothing on this bill needs approval: post it".into(),
            });
        }
    }
    store
        .step_bill(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            BillStep::Submit,
        )
        .await
}

/// Approves or sends back a bill awaiting approval. Requires `finance.approve`; never a maker.
#[allow(clippy::too_many_arguments)]
pub async fn decide_bill<S: SupplierBillStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: SupplierBillId,
    expected_version: i32,
    approve: bool,
    comment: Option<&str>,
) -> AppResult<Bill> {
    principal.require(Permission::FinanceApprove)?;
    let mut errors = Vec::new();
    let comment = text(&mut errors, "comment", comment, 1000, !approve);
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let bill = load(store, principal, id).await?;
    if bill.is_maker(principal.user_id) {
        return Err(AppError::SelfApproval);
    }
    let step = match (&comment, approve) {
        (c, true) => BillStep::Approve {
            comment: c.as_deref(),
        },
        (c, false) => BillStep::Reject {
            comment: c.as_deref().unwrap_or_default(),
        },
    };
    store
        .step_bill(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            step,
        )
        .await
}

/// Cancels a bill that has not posted, with a reason. Requires `finance.manage`.
pub async fn cancel_bill<S: SupplierBillStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: SupplierBillId,
    expected_version: i32,
    reason: Option<&str>,
) -> AppResult<Bill> {
    principal.require(Permission::FinanceManage)?;
    let mut errors = Vec::new();
    let reason = text(&mut errors, "reason", reason, MAX_TEXT, true);
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    store
        .step_bill(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            BillStep::Cancel {
                reason: reason.as_deref().unwrap_or_default(),
            },
        )
        .await
}

/// Posts a bill: a draft with nothing to approve, or an approved one. Requires
/// `finance.manage`; the approver cannot also post it.
pub async fn post_bill<S>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: SupplierBillId,
    expected_version: i32,
) -> AppResult<Bill>
where
    S: SupplierBillStore + FinanceStore + SettingsStore,
{
    principal.require(Permission::FinanceManage)?;
    let org = principal.organization_id();
    let bill = load(store, principal, id).await?;
    let meta = principal.command(request_id, Some(idempotency));
    if bill.status == BillStatus::Posted {
        // A replay of this request returns the posted bill; any other is refused there.
        return store.post_bill(&meta, id, expected_version, None).await;
    }
    match bill.status {
        BillStatus::Draft if needs_approval(&bill) => {
            return Err(AppError::Precondition {
                code: "BILL_NEEDS_APPROVAL",
                message: "an accepted difference needs approval: submit the bill".into(),
            });
        }
        BillStatus::Draft | BillStatus::Approved => {}
        _ => {
            return Err(AppError::InvalidState(format!(
                "a {} bill can't be posted",
                bill.status.as_str().replace('_', " ")
            )));
        }
    }
    ready(&bill)?;
    if bill.approved_by == Some(principal.user_id) {
        return Err(AppError::SelfApproval);
    }
    let lines: Vec<BillLineInput> = bill.lines.iter().map(bill_line).collect();
    if let Some(i) = lines
        .iter()
        .position(|l| l.quantity > 0 && l.unit_price.is_zero())
    {
        return Err(AppError::Precondition {
            code: "BILL_LINE_UNPRICED",
            message: format!("line {} has no price: enter the supplier's price", i + 1),
        });
    }
    let (entry, worked, _) = draft_entry(store, org, &bill).await?;
    entry.validate().map_err(|e| AppError::Precondition {
        code: "ENTRY_RULES",
        message: e.to_string(),
    })?;
    store
        .post_bill(&meta, id, expected_version, Some((&entry, &worked)))
        .await
}

/// The Purchases entry the bill would post today, with its totals and the chart it names.
async fn draft_entry<S: FinanceStore + SettingsStore>(
    store: &S,
    org: medina_domain::shared::ids::OrganizationId,
    bill: &Bill,
) -> AppResult<(EntryDraft, Worked, Vec<AccountRow>)> {
    let lines: Vec<BillLineInput> = bill.lines.iter().map(bill_line).collect();
    let (_, tax) = effective_tax(store, org).await?;
    let date = bill.header.bill_date;
    let worked = worked(&lines, &tax, date)?;
    let chart = store.list_accounts(org).await?;
    let account = |code: &str| {
        chart
            .iter()
            .find(|a| a.code == code && a.active)
            .map(|a| a.id)
            .ok_or_else(|| tax_problem(&BillError::MissingAccount(code.into()), &lines))
    };
    let accounts = BillAccounts {
        purchases: account(PURCHASES_ACCOUNT)?,
        variance: account(VARIANCE_ACCOUNT)?,
        payables: account(PAYABLES_ACCOUNT)?,
        by_code: chart
            .iter()
            .filter(|a| a.active)
            .map(|a| (a.code.clone(), a.id))
            .collect(),
    };
    let journal = store
        .list_journals(org)
        .await?
        .into_iter()
        .find(|j| j.code == PURCHASES_JOURNAL && j.active)
        .ok_or_else(|| AppError::Precondition {
            code: "BILL_ACCOUNTS",
            message: "the Purchases journal is missing".into(),
        })?;
    let matched: Vec<MatchLine> = lines.iter().map(match_line).collect();
    let entry_lines = bill::entry_lines(
        &matched,
        &tax,
        date,
        &accounts,
        &BillParty {
            supplier: bill.supplier_id,
            supplier_invoice: bill.header.supplier_invoice.clone(),
            due_date: bill.header.due_date,
        },
    )
    .map_err(|e| tax_problem(&e, &lines))?;
    let entry = EntryDraft {
        branch: bill.branch_id,
        journal: journal.id,
        date,
        source: Source {
            kind: "supplier_bill".into(),
            id: bill.id.as_uuid(),
        },
        description: Some(format!(
            "{}, invoice {}",
            bill.supplier_name, bill.header.supplier_invoice
        )),
        approved_by: bill.approved_by,
        lines: entry_lines,
    };
    Ok((entry, worked, chart))
}

/// One line of the entry a bill would post (design P2's Accounting panel).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewLine {
    pub account_code: String,
    pub account_name: String,
    pub side: medina_domain::finance::entry::Side,
    pub amount: medina_domain::finance::money::Money,
    pub tax_code: Option<String>,
}

/// What a bill that has not posted would post today; `None` when it can't be worked out yet
/// (no tax codes approved, nothing to post). Requires `finance.read`.
pub async fn preview<S: FinanceStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    bill: &Bill,
) -> AppResult<Option<Vec<PreviewLine>>> {
    require_reader(principal)?;
    if matches!(bill.status, BillStatus::Posted | BillStatus::Cancelled) {
        return Ok(None);
    }
    let Ok((entry, _, chart)) = draft_entry(store, principal.organization_id(), bill).await else {
        return Ok(None);
    };
    Ok(Some(
        entry
            .lines
            .into_iter()
            .filter_map(|l| {
                let a = chart.iter().find(|a| a.id == l.account)?;
                Some(PreviewLine {
                    account_code: a.code.clone(),
                    account_name: a.name.clone(),
                    side: l.side,
                    amount: l.amount,
                    tax_code: l.tax_code,
                })
            })
            .collect(),
    ))
}

/// One bill with its lines. Requires `finance.read`.
pub async fn get_bill<S: SupplierBillStore>(
    store: &S,
    principal: &Principal,
    id: SupplierBillId,
) -> AppResult<Bill> {
    require_reader(principal)?;
    load(store, principal, id).await
}

/// Bills newest first. Requires `finance.read`.
pub async fn list_bills<S: SupplierBillStore>(
    store: &S,
    principal: &Principal,
    filter: &BillFilter,
    page: Page,
) -> AppResult<Paged<BillSummary>> {
    require_reader(principal)?;
    if filter
        .search
        .as_deref()
        .is_some_and(|q| q.chars().count() > 100)
    {
        return Err(AppError::field("q", "is at most 100 characters"));
    }
    store
        .list_bills(principal.organization_id(), filter, page)
        .await
}
