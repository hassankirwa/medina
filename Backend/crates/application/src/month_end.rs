//! Month-end close, the journal export and manual adjustments (plan `finance` phase 9; designs
//! A1, A2, J3, X1f).
//!
//! - A1: a month closes in order, once it has ended and its checks pass: debits equal
//!   credits, no bill, payment run or adjustment dated in it left unposted, every statement
//!   line dated in it matched or set aside, every delivery in it on an issued invoice and no
//!   credit note raised in it left unposted (phase 7.6). Finance (`finance.manage`) asks; the director
//!   (`finance.approve`) closes it, never whoever asked, or sends it back with a comment. A
//!   closed month takes no posting; the director re-opens the latest closed month with a
//!   reason. Transfers in transit are listed, never blocking; stock valuation comes from
//!   stock records (BD-53) and is listed only.
//! - A2: a month's posted entries totalled per journal and account, each account with its
//!   package code from the approved mapping (A3); CSV or Excel; every export is kept.
//! - J3: finance sends balanced lines on Medina's accounts for approval; the director approves
//!   (never the maker) or sends back with a reason; finance posts the approved adjustment in
//!   the Adjustments journal (never whoever approved it). Cancelling is finance's while it is
//!   not posted.
//! - Reads need `finance.read` (or manage, or approve).

use std::collections::{BTreeMap, BTreeSet};

use medina_domain::finance::entry::Side;
use medina_domain::finance::money::Money;
use medina_domain::identity::Permission;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{
    BranchId, CustomerId, FinanceAccountId, FinanceExportId, ManualAdjustmentId, StatementLineId,
    SupplierId,
};
use rust_xlsxwriter::{Format, Workbook};
use sha2::{Digest, Sha256};
use time::{Date, Month};

use crate::context::{IdempotencyKey, Page, Paged};
use crate::credit::parse_date;
use crate::error::{AppError, AppResult, FieldError};
use crate::finance_settings::effective_accounts;
use crate::identity::Principal;
use crate::opening_invoices::today;
use crate::ports::month_end::{
    Adjustment, AdjustmentLineIn, AdjustmentStatus, AdjustmentStep, FinanceExport, MonthEndStore,
    MonthFigures, NewAdjustment, NewExport, Period, PeriodStatus, PeriodStep, SummaryRow,
};
use crate::ports::settings::SettingsStore;
use crate::supplier_bills::require_reader;

const MAX_LINES: usize = 200;

fn precondition(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::Precondition {
        code,
        message: message.into(),
    }
}

fn field(errors: &mut Vec<FieldError>, field: impl Into<String>, message: impl Into<String>) {
    errors.push(FieldError {
        field: field.into(),
        message: message.into(),
    });
}

/// `2026-11` or `2026-11-01` (any day) → the first of the month.
pub fn month_of(raw: &str) -> AppResult<Date> {
    let t = raw.trim();
    let date = if t.len() == 7 {
        parse_date(&format!("{t}-01"))
    } else {
        parse_date(t)
    };
    date.and_then(|d| d.replace_day(1).ok())
        .ok_or_else(|| AppError::field("month", "must be a month such as 2026-11"))
}

fn month_end(month: Date) -> Date {
    let next = if month.month() == Month::December {
        Date::from_calendar_date(month.year() + 1, Month::January, 1)
    } else {
        Date::from_calendar_date(month.year(), month.month().next(), 1)
    };
    next.ok().and_then(Date::previous_day).unwrap_or(month)
}

fn previous_month(month: Date) -> Date {
    month
        .previous_day()
        .and_then(|d| d.replace_day(1).ok())
        .unwrap_or(month)
}

pub fn month_label(month: Date) -> String {
    format!("{} {}", month.month(), month.year())
}

// ---- A1: the checklist ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckItem {
    /// `month_ended`, `earlier_closed`, `balanced`, `no_drafts`, `statement_lines`,
    /// `deliveries_invoiced`, `credit_notes_posted`, `write_offs_decided`, `vat_relief_decided`,
    /// `branch_days_closed`, `items_explained`, `statement_balances`, `refunds_settled`
    /// (blocking);
    /// `transfers_in_transit`, `written_off`, `stock_counts`, `stock_valuation`.
    pub key: &'static str,
    pub label: String,
    pub ok: bool,
    /// A failing blocking item stops the close; the others are listed.
    pub blocking: bool,
    pub detail: Option<String>,
}

fn counted(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The close checklist of a month, in the order it is shown.
pub fn checklist(month: Date, today: Date, f: &MonthFigures) -> Vec<CheckItem> {
    let item = |key, label: &str, ok, blocking, detail: Option<String>| CheckItem {
        key,
        label: label.to_owned(),
        ok,
        blocking,
        detail,
    };
    let drafts = f.bills_not_posted + f.runs_not_paid + f.adjustments_not_posted;
    let mut drafts_detail = Vec::new();
    for (n, one, many) in [
        (
            f.bills_not_posted,
            "supplier bill not posted",
            "supplier bills not posted",
        ),
        (
            f.runs_not_paid,
            "payment run not paid",
            "payment runs not paid",
        ),
        (
            f.adjustments_not_posted,
            "manual adjustment not posted",
            "manual adjustments not posted",
        ),
    ] {
        if n > 0 {
            drafts_detail.push(format!("{n} {}", if n == 1 { one } else { many }));
        }
    }
    vec![
        item(
            "month_ended",
            "The month has ended",
            month_end(month) < today,
            true,
            None,
        ),
        item(
            "earlier_closed",
            "Earlier months are closed",
            f.earlier_open.is_none(),
            true,
            f.earlier_open
                .map(|m| format!("{} is not closed", month_label(m))),
        ),
        item(
            "balanced",
            "Debits equal credits for the month",
            f.debits == f.credits,
            true,
            Some(format!(
                "{} entries · debits KES {:.2} · credits KES {:.2}",
                f.entries, f.debits, f.credits
            )),
        ),
        item(
            "no_drafts",
            "No draft entries dated in this month",
            drafts == 0,
            true,
            (!drafts_detail.is_empty()).then(|| drafts_detail.join(", ")),
        ),
        item(
            "statement_lines",
            "All statement lines matched or explained",
            f.statement_lines_open == 0,
            true,
            (f.statement_lines_open > 0).then(|| {
                format!(
                    "{} M-Pesa or bank {} to match or set aside",
                    f.statement_lines_open,
                    if f.statement_lines_open == 1 {
                        "line"
                    } else {
                        "lines"
                    }
                )
            }),
        ),
        item(
            "branch_days_closed",
            "Every branch closed every day it traded",
            f.branch_days_open == 0,
            true,
            (f.branch_days_open > 0).then(|| {
                counted(
                    f.branch_days_open,
                    "branch day to close",
                    "branch days to close",
                )
            }),
        ),
        item(
            "items_explained",
            "Every reconciliation item settled or explained",
            f.items_unexplained == 0,
            true,
            (f.items_unexplained > 0).then(|| {
                counted(
                    f.items_unexplained,
                    "item on Daily reconciliation to settle or explain",
                    "items on Daily reconciliation to settle or explain",
                )
            }),
        ),
        item(
            "statement_balances",
            "Each till and Gulf account agrees with its statement",
            f.statement_balances_open == 0,
            true,
            (f.statement_balances_open > 0).then(|| {
                counted(
                    f.statement_balances_open,
                    "account's closing balance to enter or explain",
                    "accounts' closing balances to enter or explain",
                )
            }),
        ),
        item(
            "refunds_settled",
            "Every refund asked for is sent or stopped",
            f.refunds_open == 0,
            true,
            (f.refunds_open > 0).then(|| {
                counted(
                    f.refunds_open,
                    "refund to send or stop",
                    "refunds to send or stop",
                )
            }),
        ),
        item(
            "transfers_in_transit",
            "Transfers in transit listed",
            true,
            false,
            Some(if f.transfers_in_transit == 0 {
                "None in transit".into()
            } else {
                format!("{} dispatched, not yet received", f.transfers_in_transit)
            }),
        ),
        item(
            "deliveries_invoiced",
            "All deliveries invoiced",
            f.deliveries_not_invoiced == 0,
            true,
            deliveries_detail(f),
        ),
        item(
            "credit_notes_posted",
            "No credit note left unposted",
            f.credit_notes_not_posted == 0,
            true,
            (f.credit_notes_not_posted > 0).then(|| {
                format!(
                    "{} credit {} raised in the month to approve, post or cancel",
                    f.credit_notes_not_posted,
                    if f.credit_notes_not_posted == 1 {
                        "note"
                    } else {
                        "notes"
                    }
                )
            }),
        ),
        item(
            "write_offs_decided",
            "No write-off left undecided",
            f.write_offs_waiting == 0,
            true,
            (f.write_offs_waiting > 0).then(|| {
                format!(
                    "{} {} for the director to approve or reject",
                    f.write_offs_waiting,
                    if f.write_offs_waiting == 1 {
                        "write-off waits"
                    } else {
                        "write-offs wait"
                    }
                )
            }),
        ),
        item(
            "vat_relief_decided",
            "No VAT relief claim left undecided",
            f.vat_relief_waiting == 0,
            true,
            (f.vat_relief_waiting > 0).then(|| {
                format!(
                    "{} VAT relief {} for the director to approve or reject",
                    f.vat_relief_waiting,
                    if f.vat_relief_waiting == 1 {
                        "claim waits"
                    } else {
                        "claims wait"
                    }
                )
            }),
        ),
        item(
            "written_off",
            "Written off this month",
            true,
            false,
            Some(if f.written_off_count == 0 {
                "Nothing written off".into()
            } else {
                format!(
                    "{} {} · KES {:.2} to bad debts",
                    f.written_off_count,
                    if f.written_off_count == 1 {
                        "write-off"
                    } else {
                        "write-offs"
                    },
                    f.written_off
                )
            }),
        ),
        item(
            "stock_counts",
            "Stock counts listed",
            true,
            false,
            Some(stock_counts_detail(f)),
        ),
        item(
            "stock_valuation",
            "Stock valuation reviewed",
            true,
            false,
            Some("Totalled from stock records, outside the ledger".into()),
        ),
    ]
}

/// Counts approved in the month with their net differences at cost, and those still open.
fn stock_counts_detail(f: &MonthFigures) -> String {
    let posted = match f.stock_counts_posted {
        0 => "No count approved".to_owned(),
        n => format!(
            "{n} {} approved · KES {:.2} net {}",
            if n == 1 { "count" } else { "counts" },
            f.stock_count_differences.abs(),
            if f.stock_count_differences < Decimal::ZERO {
                "gain"
            } else {
                "loss"
            }
        ),
    };
    match f.stock_counts_open {
        0 => posted,
        n => format!("{posted}; {n} still open"),
    }
}

fn deliveries(n: i64) -> &'static str {
    if n == 1 { "delivery" } else { "deliveries" }
}

/// What is left to invoice, and (never blocking) what waits for its order to complete.
fn deliveries_detail(f: &MonthFigures) -> Option<String> {
    let late = (f.deliveries_not_invoiced > 0).then(|| {
        format!(
            "{} {} in the month not on an issued invoice",
            f.deliveries_not_invoiced,
            deliveries(f.deliveries_not_invoiced)
        )
    });
    let waiting = (f.deliveries_waiting_for_order > 0).then(|| {
        format!(
            "{} {} waiting for the order to complete (invoiced then)",
            f.deliveries_waiting_for_order,
            deliveries(f.deliveries_waiting_for_order)
        )
    });
    match (late, waiting) {
        (Some(l), Some(w)) => Some(format!("{l}; {w}")),
        (l, w) => l.or(w),
    }
}

/// The blocking items that fail: the reasons a month can't close.
pub fn failing(items: &[CheckItem]) -> Vec<&CheckItem> {
    items.iter().filter(|i| i.blocking && !i.ok).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeriodView {
    pub period: Period,
    pub figures: MonthFigures,
    pub checks: Vec<CheckItem>,
}

/// The months from the first with an entry (or this month) to this month, newest first.
pub async fn list_periods<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
) -> AppResult<Vec<Period>> {
    require_reader(principal)?;
    let org = principal.organization_id();
    let this = today().replace_day(1).map_err(AppError::internal)?;
    let first = store
        .first_entry_month(org)
        .await?
        .unwrap_or(this)
        .min(this);
    // At most three years back on one screen.
    let from = Date::from_calendar_date(this.year() - 3, this.month(), 1)
        .map_err(AppError::internal)?
        .max(first);
    let kept: BTreeMap<Date, Period> = store
        .periods(org, from, this)
        .await?
        .into_iter()
        .map(|p| (p.month, p))
        .collect();
    let mut out = Vec::new();
    let mut m = this;
    loop {
        out.push(
            kept.get(&m)
                .cloned()
                .unwrap_or_else(|| Period::untouched(m)),
        );
        if m <= from {
            break;
        }
        m = previous_month(m);
    }
    Ok(out)
}

pub async fn get_period<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
    month: &str,
) -> AppResult<PeriodView> {
    require_reader(principal)?;
    let month = month_of(month)?;
    view(store, principal, month).await
}

async fn view<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
    month: Date,
) -> AppResult<PeriodView> {
    let org = principal.organization_id();
    let period = store.period(org, month).await?;
    let figures = store.figures(org, month).await?;
    let checks = checklist(month, today(), &figures);
    Ok(PeriodView {
        period,
        figures,
        checks,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodAction {
    RequestClose,
    Close,
    SendBack,
    Reopen,
}

/// Moves a month on: finance asks to close; the director closes, sends back (comment) or
/// re-opens (reason).
#[allow(clippy::too_many_arguments)]
pub async fn step_period<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    month: &str,
    expected_version: i32,
    action: PeriodAction,
    comment: Option<&str>,
) -> AppResult<PeriodView> {
    match action {
        PeriodAction::RequestClose => principal.require(Permission::FinanceManage)?,
        _ => principal.require(Permission::FinanceApprove)?,
    }
    let month = month_of(month)?;
    let comment = comment.map(str::trim).filter(|c| !c.is_empty());
    if matches!(action, PeriodAction::SendBack | PeriodAction::Reopen) {
        match comment {
            None => return Err(AppError::field("comment", "is required")),
            Some(c) if c.chars().count() > 500 => {
                return Err(AppError::field("comment", "is at most 500 characters"));
            }
            _ => {}
        }
    }
    let period = store.period(principal.organization_id(), month).await?;
    if action == PeriodAction::Close && period.requested_by == Some(principal.user_id) {
        return Err(AppError::SelfApproval);
    }
    let step = match action {
        PeriodAction::RequestClose => PeriodStep::RequestClose,
        PeriodAction::Close => PeriodStep::Close,
        PeriodAction::SendBack => PeriodStep::SendBack {
            comment: comment.unwrap_or_default(),
        },
        PeriodAction::Reopen => PeriodStep::Reopen {
            reason: comment.unwrap_or_default(),
        },
    };
    store
        .step_period(
            &principal.command(request_id, Some(idempotency)),
            month,
            expected_version,
            step,
        )
        .await?;
    view(store, principal, month).await
}

/// Why a step can't be taken on a month in this state: shared by the store, under its lock.
pub fn step_refusal(
    month: Date,
    status: PeriodStatus,
    step: &PeriodStep<'_>,
    figures: &MonthFigures,
) -> Option<AppError> {
    let wrong = |what: &str| {
        Some(AppError::InvalidState(format!(
            "{} is {}: it can't be {what}",
            month_label(month),
            status.as_str()
        )))
    };
    match step {
        PeriodStep::RequestClose | PeriodStep::Close => {
            let expected = if matches!(step, PeriodStep::RequestClose) {
                PeriodStatus::Open
            } else {
                PeriodStatus::Closing
            };
            if status != expected {
                return wrong(if expected == PeriodStatus::Open {
                    "sent for closing"
                } else {
                    "closed before finance asks"
                });
            }
            let checks = checklist(month, today(), figures);
            let bad = failing(&checks);
            if !bad.is_empty() {
                return Some(precondition(
                    "CLOSE_CHECKS",
                    format!(
                        "{} can't close yet: {}",
                        month_label(month),
                        bad.iter()
                            .map(|i| i.detail.clone().unwrap_or_else(|| i.label.to_lowercase()))
                            .collect::<Vec<_>>()
                            .join("; ")
                    ),
                ));
            }
            None
        }
        PeriodStep::SendBack { .. } => (status != PeriodStatus::Closing).then(|| {
            AppError::InvalidState(format!("{} is not waiting to close", month_label(month)))
        }),
        PeriodStep::Reopen { .. } => {
            if status != PeriodStatus::Closed {
                return wrong("re-opened");
            }
            figures.later_closed.map(|later| {
                precondition(
                    "LATER_MONTH_CLOSED",
                    format!(
                        "{} is closed after it: re-open the latest closed month first",
                        month_label(later)
                    ),
                )
            })
        }
    }
}

// ---- A2: the journal export ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryLine {
    pub row: SummaryRow,
    /// The accounting package's code (A3), when mapped.
    pub package_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalSummary {
    pub month: Date,
    pub period_status: PeriodStatus,
    pub lines: Vec<SummaryLine>,
    pub debits: Decimal,
    pub credits: Decimal,
    /// Account codes used this month with no package code yet.
    pub unmapped: Vec<String>,
    /// Whether an account mapping is approved at all.
    pub mapping_approved: bool,
}

pub async fn journal_summary<S: MonthEndStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    month: &str,
) -> AppResult<JournalSummary> {
    require_reader(principal)?;
    let month = month_of(month)?;
    summary_of(store, principal, month).await
}

async fn summary_of<S: MonthEndStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    month: Date,
) -> AppResult<JournalSummary> {
    let org = principal.organization_id();
    let period = store.period(org, month).await?;
    let rows = store.summary(org, month).await?;
    let mapping = effective_accounts(store, org).await?;
    let codes: BTreeMap<String, String> = mapping
        .as_ref()
        .map(|(_, m)| {
            m.accounts
                .iter()
                .map(|a| (a.account_code.clone(), a.package_code.clone()))
                .collect()
        })
        .unwrap_or_default();
    let mut unmapped = BTreeSet::new();
    let mut debits = Decimal::ZERO;
    let mut credits = Decimal::ZERO;
    let lines = rows
        .into_iter()
        .map(|row| {
            debits += row.debit;
            credits += row.credit;
            let package_code = codes.get(&row.account_code).cloned();
            if package_code.is_none() {
                unmapped.insert(row.account_code.clone());
            }
            SummaryLine { row, package_code }
        })
        .collect();
    Ok(JournalSummary {
        month,
        period_status: period.status,
        lines,
        debits,
        credits,
        unmapped: unmapped.into_iter().collect(),
        mapping_approved: mapping.is_some(),
    })
}

pub const EXPORT_COLUMNS: [&str; 9] = [
    "month",
    "journal_code",
    "journal_name",
    "account_code",
    "account_name",
    "package_code",
    "debit",
    "credit",
    "entries",
];

fn export_table(s: &JournalSummary) -> Vec<Vec<String>> {
    let month = format!("{}-{:02}", s.month.year(), u8::from(s.month.month()));
    let mut out = vec![EXPORT_COLUMNS.iter().map(|c| (*c).to_owned()).collect()];
    for l in &s.lines {
        out.push(vec![
            month.clone(),
            l.row.journal_code.clone(),
            l.row.journal_name.clone(),
            l.row.account_code.clone(),
            l.row.account_name.clone(),
            l.package_code.clone().unwrap_or_default(),
            format!("{:.2}", l.row.debit),
            format!("{:.2}", l.row.credit),
            l.row.entries.to_string(),
        ]);
    }
    out
}

fn write_csv(table: &[Vec<String>]) -> AppResult<Vec<u8>> {
    let mut w = csv::Writer::from_writer(Vec::new());
    for row in table {
        w.write_record(row).map_err(AppError::internal)?;
    }
    w.into_inner().map_err(AppError::internal)
}

fn write_xlsx(table: &[Vec<String>], s: &JournalSummary) -> AppResult<Vec<u8>> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name("Journals").map_err(AppError::internal)?;
    let bold = Format::new().set_bold();
    let right = Format::new().set_align(rust_xlsxwriter::FormatAlign::Right);
    let at = |r: usize, c: usize| -> AppResult<(u32, u16)> {
        Ok((
            u32::try_from(r).map_err(AppError::internal)?,
            u16::try_from(c).map_err(AppError::internal)?,
        ))
    };
    for (r, row) in table.iter().enumerate() {
        for (c, value) in row.iter().enumerate() {
            let (rr, cc) = at(r, c)?;
            // Amounts stay text: exact to the cent, never a float.
            if r == 0 {
                sheet.write_string_with_format(rr, cc, value, &bold)
            } else if c >= 6 {
                sheet.write_string_with_format(rr, cc, value, &right)
            } else {
                sheet.write_string(rr, cc, value)
            }
            .map_err(AppError::internal)?;
        }
    }
    let (rr, _) = at(table.len(), 0)?;
    sheet
        .write_string_with_format(rr, 0, "Total", &bold)
        .map_err(AppError::internal)?;
    sheet
        .write_string_with_format(rr, 6, format!("{:.2}", s.debits), &bold)
        .map_err(AppError::internal)?;
    sheet
        .write_string_with_format(rr, 7, format!("{:.2}", s.credits), &bold)
        .map_err(AppError::internal)?;
    sheet.set_freeze_panes(1, 0).map_err(AppError::internal)?;
    sheet.autofit();
    book.save_to_buffer().map_err(AppError::internal)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Csv,
    Xlsx,
}

pub struct ExportFile {
    pub file_name: String,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

/// The month's summary journals as a file, kept in the export history. A month that is not
/// closed may be exported (a preview for the accountant); the history says so.
pub async fn export_journals<S: MonthEndStore + SettingsStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    month: &str,
    format: ExportFormat,
) -> AppResult<ExportFile> {
    require_reader(principal)?;
    let month = month_of(month)?;
    let s = summary_of(store, principal, month).await?;
    let table = export_table(&s);
    let (bytes, ext, content_type) = match format {
        ExportFormat::Csv => (write_csv(&table)?, "csv", "text/csv; charset=utf-8"),
        ExportFormat::Xlsx => (
            write_xlsx(&table, &s)?,
            "xlsx",
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        ),
    };
    store
        .record_export(
            &principal.command(request_id, None),
            &NewExport {
                id: FinanceExportId::new(),
                month,
                format: ext,
                period_status: s.period_status,
                rows: i32::try_from(s.lines.len()).map_err(AppError::internal)?,
                debits: s.debits,
                credits: s.credits,
                file_sha256: hex::encode(Sha256::digest(&bytes)),
            },
        )
        .await?;
    Ok(ExportFile {
        file_name: format!(
            "journals-{}-{:02}.{ext}",
            month.year(),
            u8::from(month.month())
        ),
        content_type,
        bytes,
    })
}

pub async fn list_exports<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
    month: &str,
) -> AppResult<Vec<FinanceExport>> {
    require_reader(principal)?;
    let month = month_of(month)?;
    store.exports(principal.organization_id(), month).await
}

// ---- J3: manual adjustments ----

#[derive(Debug, Clone, Default)]
pub struct AdjustmentLineInput {
    pub account_id: Option<FinanceAccountId>,
    pub customer_id: Option<CustomerId>,
    pub supplier_id: Option<SupplierId>,
    pub description: Option<String>,
    pub debit: Option<String>,
    pub credit: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AdjustmentInput {
    pub branch_id: Option<BranchId>,
    /// Blank: today.
    pub date: Option<String>,
    pub description: Option<String>,
    pub statement_line_id: Option<StatementLineId>,
    pub lines: Vec<AdjustmentLineInput>,
}

fn money(errors: &mut Vec<FieldError>, name: String, raw: Option<&str>) -> Option<Money> {
    let raw = raw.map(str::trim).filter(|t| !t.is_empty())?;
    match Money::parse("amount", &raw.replace(',', "")) {
        Ok(m) if !m.is_zero() => Some(m),
        Ok(_) => None,
        Err(_) => {
            field(errors, name, "must be an amount such as 1250.50");
            None
        }
    }
}

/// Checks a manual adjustment: a branch, a date (not in the future), a description, 2 to 200
/// lines each with a debit or a credit (not both), and debits equal to credits.
pub fn check_adjustment(input: &AdjustmentInput, today: Date) -> AppResult<NewAdjustment> {
    let mut errors = Vec::new();
    if input.branch_id.is_none() {
        field(&mut errors, "branch_id", "is required");
    }
    let date = match input
        .date
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        None => Some(today),
        Some(raw) => match parse_date(raw) {
            Some(d) if d > today => {
                field(&mut errors, "date", "is in the future");
                None
            }
            Some(d) => Some(d),
            None => {
                field(&mut errors, "date", "must be a date, YYYY-MM-DD");
                None
            }
        },
    };
    let description = input
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    match description {
        None => field(&mut errors, "description", "is required"),
        Some(d) if d.chars().count() > 500 => {
            field(&mut errors, "description", "is at most 500 characters");
        }
        _ => {}
    }
    if input.lines.len() < 2 || input.lines.len() > MAX_LINES {
        field(&mut errors, "lines", "has 2 to 200 lines");
    }
    let mut lines = Vec::new();
    let (mut debits, mut credits) = (Decimal::ZERO, Decimal::ZERO);
    for (i, l) in input.lines.iter().enumerate() {
        let debit = money(&mut errors, format!("lines[{i}].debit"), l.debit.as_deref());
        let credit = money(
            &mut errors,
            format!("lines[{i}].credit"),
            l.credit.as_deref(),
        );
        if l.account_id.is_none() {
            field(&mut errors, format!("lines[{i}].account_id"), "is required");
        }
        if l.customer_id.is_some() && l.supplier_id.is_some() {
            field(
                &mut errors,
                format!("lines[{i}].customer_id"),
                "a line is for a customer or a supplier, not both",
            );
        }
        let description = l
            .description
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
            .map(str::to_owned);
        if description
            .as_ref()
            .is_some_and(|d| d.chars().count() > 500)
        {
            field(
                &mut errors,
                format!("lines[{i}].description"),
                "is at most 500 characters",
            );
        }
        let (side, amount) = match (debit, credit) {
            (Some(_), Some(_)) => {
                field(
                    &mut errors,
                    format!("lines[{i}].credit"),
                    "a line is a debit or a credit",
                );
                continue;
            }
            (Some(d), None) => (Side::Debit, d),
            (None, Some(c)) => (Side::Credit, c),
            (None, None) => {
                field(
                    &mut errors,
                    format!("lines[{i}].debit"),
                    "needs a debit or a credit",
                );
                continue;
            }
        };
        match side {
            Side::Debit => debits += amount.as_decimal(),
            Side::Credit => credits += amount.as_decimal(),
        }
        if let Some(account) = l.account_id {
            lines.push(AdjustmentLineIn {
                account,
                customer: l.customer_id,
                supplier: l.supplier_id,
                description,
                side,
                amount,
            });
        }
    }
    if errors.is_empty() && debits != credits {
        field(
            &mut errors,
            "lines",
            format!("not balanced: debits KES {debits:.2}, credits KES {credits:.2}"),
        );
    }
    if !errors.is_empty() {
        return Err(AppError::Validation(errors));
    }
    let total = Money::from_decimal("total", debits).map_err(AppError::internal)?;
    Ok(NewAdjustment {
        id: ManualAdjustmentId::new(),
        branch: input
            .branch_id
            .ok_or_else(|| AppError::internal("branch checked"))?,
        date: date.ok_or_else(|| AppError::internal("date checked"))?,
        description: description.unwrap_or_default().to_owned(),
        statement_line: input.statement_line_id,
        lines,
        total,
    })
}

/// Sends a balanced adjustment for approval. Requires `finance.manage`.
pub async fn create_adjustment<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    input: &AdjustmentInput,
) -> AppResult<Adjustment> {
    principal.require(Permission::FinanceManage)?;
    let adjustment = check_adjustment(input, today())?;
    store
        .create_adjustment(
            &principal.command(request_id, Some(idempotency)),
            &adjustment,
        )
        .await
}

pub async fn get_adjustment<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
    id: ManualAdjustmentId,
) -> AppResult<Adjustment> {
    require_reader(principal)?;
    store
        .get_adjustment(principal.organization_id(), id)
        .await?
        .ok_or(AppError::NotFound("manual adjustment"))
}

pub async fn list_adjustments<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
    status: Option<AdjustmentStatus>,
    page: Page,
) -> AppResult<Paged<Adjustment>> {
    require_reader(principal)?;
    store
        .list_adjustments(principal.organization_id(), status, page)
        .await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdjustmentAction {
    Approve,
    Reject,
    Post,
    Cancel,
}

/// Approve or send back (the director, never the maker); post (finance, never the approver);
/// cancel (finance, until posted).
#[allow(clippy::too_many_arguments)]
pub async fn step_adjustment<S: MonthEndStore>(
    store: &S,
    principal: &Principal,
    request_id: Option<String>,
    idempotency: IdempotencyKey,
    id: ManualAdjustmentId,
    expected_version: i32,
    action: AdjustmentAction,
    comment: Option<&str>,
) -> AppResult<Adjustment> {
    match action {
        AdjustmentAction::Approve | AdjustmentAction::Reject => {
            principal.require(Permission::FinanceApprove)?;
        }
        AdjustmentAction::Post | AdjustmentAction::Cancel => {
            principal.require(Permission::FinanceManage)?;
        }
    }
    let comment = comment.map(str::trim).filter(|c| !c.is_empty());
    if comment.is_some_and(|c| c.chars().count() > 1000) {
        return Err(AppError::field("comment", "is at most 1000 characters"));
    }
    if action == AdjustmentAction::Reject && comment.is_none() {
        return Err(AppError::field("comment", "is required"));
    }
    let adjustment = get_adjustment(store, principal, id).await?;
    match action {
        AdjustmentAction::Approve | AdjustmentAction::Reject
            if adjustment.created_by == principal.user_id =>
        {
            return Err(AppError::SelfApproval);
        }
        AdjustmentAction::Post if adjustment.decided_by == Some(principal.user_id) => {
            return Err(AppError::SelfApproval);
        }
        _ => {}
    }
    let step = match action {
        AdjustmentAction::Approve => AdjustmentStep::Approve { comment },
        AdjustmentAction::Reject => AdjustmentStep::Reject {
            comment: comment.unwrap_or_default(),
        },
        AdjustmentAction::Post => AdjustmentStep::Post,
        AdjustmentAction::Cancel => AdjustmentStep::Cancel,
    };
    store
        .step_adjustment(
            &principal.command(request_id, Some(idempotency)),
            id,
            expected_version,
            step,
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    fn figures() -> MonthFigures {
        MonthFigures {
            entries: 4,
            debits: Decimal::new(1_240_000, 2),
            credits: Decimal::new(1_240_000, 2),
            ..MonthFigures::default()
        }
    }

    #[test]
    fn months_parse_to_their_first_day() {
        assert_eq!(month_of("2026-11").unwrap(), date!(2026 - 11 - 01));
        assert_eq!(month_of("2026-11-17").unwrap(), date!(2026 - 11 - 01));
        assert!(month_of("Nov").is_err());
        assert_eq!(month_end(date!(2026 - 12 - 01)), date!(2026 - 12 - 31));
        assert_eq!(month_end(date!(2028 - 02 - 01)), date!(2028 - 02 - 29));
        assert_eq!(previous_month(date!(2026 - 01 - 01)), date!(2025 - 12 - 01));
    }

    #[test]
    fn a_month_closes_only_when_ended_balanced_and_clean() {
        let nov = date!(2026 - 11 - 01);
        let ok = checklist(nov, date!(2026 - 12 - 09), &figures());
        assert!(failing(&ok).is_empty(), "{ok:?}");
        // Not ended yet.
        let early = checklist(nov, date!(2026 - 11 - 30), &figures());
        assert_eq!(failing(&early)[0].key, "month_ended");
        let mut f = figures();
        f.credits = Decimal::new(1_200_000, 2);
        f.bills_not_posted = 1;
        f.adjustments_not_posted = 2;
        f.statement_lines_open = 3;
        f.earlier_open = Some(date!(2026 - 10 - 01));
        f.transfers_in_transit = 5;
        f.deliveries_not_invoiced = 2;
        f.credit_notes_not_posted = 1;
        f.write_offs_waiting = 1;
        f.vat_relief_waiting = 2;
        let bad = checklist(nov, date!(2026 - 12 - 09), &f);
        let keys: Vec<_> = failing(&bad).iter().map(|i| i.key).collect();
        assert_eq!(
            keys,
            [
                "earlier_closed",
                "balanced",
                "no_drafts",
                "statement_lines",
                "deliveries_invoiced",
                "credit_notes_posted",
                "write_offs_decided",
                "vat_relief_decided"
            ]
        );
        let late = bad.iter().find(|i| i.key == "deliveries_invoiced").unwrap();
        assert_eq!(
            late.detail.as_deref(),
            Some("2 deliveries in the month not on an issued invoice")
        );
        // Deliveries waiting for their order (per_order_complete) are listed, never blocking.
        let mut f = figures();
        f.deliveries_waiting_for_order = 1;
        let waiting = checklist(nov, date!(2026 - 12 - 09), &f);
        assert!(failing(&waiting).is_empty(), "{waiting:?}");
        let item = waiting
            .iter()
            .find(|i| i.key == "deliveries_invoiced")
            .unwrap();
        assert_eq!(
            item.detail.as_deref(),
            Some("1 delivery waiting for the order to complete (invoiced then)")
        );
        let drafts = bad.iter().find(|i| i.key == "no_drafts").unwrap();
        assert_eq!(
            drafts.detail.as_deref(),
            Some("1 supplier bill not posted, 2 manual adjustments not posted")
        );
        // Transfers in transit are listed, never blocking.
        assert!(bad.iter().any(|i| i.key == "transfers_in_transit" && i.ok));
    }

    #[test]
    fn steps_follow_the_status_and_reopen_goes_latest_first() {
        let nov = date!(2026 - 11 - 01);
        let f = figures();
        assert!(step_refusal(nov, PeriodStatus::Open, &PeriodStep::RequestClose, &f).is_none());
        assert!(step_refusal(nov, PeriodStatus::Open, &PeriodStep::Close, &f).is_some());
        assert!(
            step_refusal(
                nov,
                PeriodStatus::Closing,
                &PeriodStep::SendBack { comment: "x" },
                &f
            )
            .is_none()
        );
        let mut later = f.clone();
        later.later_closed = Some(date!(2026 - 12 - 01));
        let refused = step_refusal(
            nov,
            PeriodStatus::Closed,
            &PeriodStep::Reopen { reason: "x" },
            &later,
        );
        assert!(matches!(
            refused,
            Some(AppError::Precondition {
                code: "LATER_MONTH_CLOSED",
                ..
            })
        ));
    }

    #[test]
    fn an_adjustment_balances_to_the_cent() {
        let account = Some(FinanceAccountId::new());
        let mut input = AdjustmentInput {
            branch_id: Some(BranchId::new()),
            date: Some("2026-12-02".into()),
            description: Some("M-Pesa charges, 2 Dec".into()),
            statement_line_id: None,
            lines: vec![
                AdjustmentLineInput {
                    account_id: account,
                    debit: Some("22.00".into()),
                    ..AdjustmentLineInput::default()
                },
                AdjustmentLineInput {
                    account_id: account,
                    credit: Some("21.99".into()),
                    ..AdjustmentLineInput::default()
                },
            ],
        };
        let today = date!(2026 - 12 - 09);
        let Err(AppError::Validation(e)) = check_adjustment(&input, today) else {
            panic!("an unbalanced adjustment passed");
        };
        assert_eq!(
            e[0].message,
            "not balanced: debits KES 22.00, credits KES 21.99"
        );
        input.lines[1].credit = Some("22".into());
        let ok = check_adjustment(&input, today).unwrap();
        assert_eq!(ok.total.as_decimal().to_string(), "22.00");
        assert_eq!(ok.lines[1].side, Side::Credit);
        input.lines[0].credit = Some("1".into());
        input.date = Some("2026-12-31".into());
        let Err(AppError::Validation(e)) = check_adjustment(&input, today) else {
            panic!("a line with a debit and a credit passed");
        };
        let fields: Vec<_> = e.iter().map(|f| f.field.as_str()).collect();
        assert_eq!(fields, ["date", "lines[0].credit"]);
    }
}
