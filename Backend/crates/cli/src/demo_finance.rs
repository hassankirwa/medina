//! The finance half of `medina dev demo-seed` (see `demo_seed.rs`).
//!
//! Customer side: invoices drafted from the delivered orders, issued by finance (one left a
//! draft), then paid in full by bank transfer, part-paid by M-Pesa, paid by cheque and paid
//! in cash at the counter; one credit note posted and one waiting for the director. A
//! customer with old invoices brought in as opening invoices gives the ageing, collections,
//! statement-run and write-off screens something overdue.
//!
//! Supplier side: three bills from the receipts of `dev seed` (one approved, posted and paid
//! through a payment run, one posted and unpaid, one waiting for the director), an M-Pesa
//! statement with a matched, a suggested and an unmatched line, and a manual adjustment
//! waiting for approval.
//!
//! No month is closed: a closed month would refuse the next run's postings.
//!
//! Several of these use cases check their input against the ledger before they look for an
//! earlier answer to the same key (a receipt already billed, a reference already used), so
//! each step here first looks for what an earlier run left and only then acts.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::Context;
use medina_application::collections::{self, NoteInput, PromiseInput};
use medina_application::context::Page;
use medina_application::credit_notes::{self, CreditAction, CreditLineInput, CreditNoteInput};
use medina_application::credit_rules;
use medina_application::customer_payments::{self, PaymentInput};
use medina_application::customers;
use medina_application::finance;
use medina_application::identity::Principal;
use medina_application::invoicing;
use medina_application::month_end::{self, AdjustmentInput, AdjustmentLineInput};
use medina_application::opening_invoices;
use medina_application::payment_runs::{self, NewRunInput};
use medina_application::ports::invoicing::{InvoiceFilter, SalesInvoice};
use medina_application::ports::opening_invoices::{ImportStatus, ImportStep};
use medina_application::ports::procurement::{Supplier, SupplierFilter};
use medina_application::ports::supplier_bills::{Bill, BillFilter};
use medina_application::ports::write_offs::WriteOffFilter;
use medina_application::procurement;
use medina_application::statement_matching;
use medina_application::statement_runs;
use medina_application::supplier_bills::{self, BillEdit, HeaderInput, LineEdit, NewBillInput};
use medina_application::write_offs::{self, WriteOffInput, WriteOffLineInput};
use medina_domain::finance::bill::BillStatus;
use medina_domain::finance::credit_note::{CreditNoteStatus, CreditReason};
use medina_domain::finance::invoice::InvoiceStatus;
use medina_domain::finance::payment_run::RunStatus;
use medina_domain::sales::customers::CustomerStatus;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{CustomerId, SalesOrderId};
use time::{Date, Duration};

use crate::demo_seed::World;

/// The M-Pesa receipt of the part payment; the demo statement carries the same line, so it
/// comes in already matched.
const MPESA_RECEIPT: &str = "QDEMO10001";
const BANK_REFERENCE: &str = "FT-DEMO-0001";
const CHEQUE_NUMBER: &str = "000451";

const OPENING_FILE: &str = "demo-opening-invoices.csv";
const STATEMENT_FILE: &str = "mpesa-demo.csv";
const ADJUSTMENT: &str = "M-Pesa charges missing from the statement (demo)";

/// The start of a PDF, which is all the store checks of a write-off's evidence.
const LETTER: &[u8] = b"%PDF-1.4\n% DEMO demand letter\n";

/// What the finance half left, for the operator.
#[derive(Debug, Default)]
pub struct Report {
    pub issued: usize,
    pub draft: usize,
    pub payments: usize,
    pub credit_notes: usize,
    pub opening_invoices: u32,
    pub bills: BTreeMap<String, usize>,
    pub payment_run: Option<String>,
    pub statement_lines: usize,
    pub held: usize,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "invoices: {} issued, {} draft, one delivery waiting to be invoiced",
            self.issued, self.draft
        )?;
        writeln!(
            f,
            "customer payments: {} (bank, M-Pesa, cheque, counter cash); credit notes: {}",
            self.payments, self.credit_notes
        )?;
        writeln!(
            f,
            "old debt: {} opening invoices for Ngong Road Pharmacy, with a promise, a note, a statement run and a write-off request; customers put on hold by the credit rules: {}",
            self.opening_invoices, self.held
        )?;
        let bills: Vec<String> = self
            .bills
            .iter()
            .map(|(status, n)| format!("{status} {n}"))
            .collect();
        writeln!(
            f,
            "supplier bills: {}; payment run: {}",
            bills.join(", "),
            self.payment_run.as_deref().unwrap_or("none")
        )?;
        write!(
            f,
            "M-Pesa statement: {} lines; one manual adjustment waiting for approval",
            self.statement_lines
        )
    }
}

fn page() -> anyhow::Result<Page> {
    Ok(Page::new(Some(Page::MAX_LIMIT), None)?)
}

/// Drafts invoices for what wave 1 delivered, issues them, takes the payments and raises
/// the credit notes.
pub(crate) async fn receivables(
    w: &World<'_>,
    orders: &BTreeMap<&'static str, SalesOrderId>,
    report: &mut Report,
) -> anyhow::Result<()> {
    let f = &w.finance;
    invoicing::generate_drafts(w.store, f, w.request(), w.key("invoices.generate"))
        .await
        .context("draft invoices")?;
    let all = invoicing::list_invoices(w.store, f, &InvoiceFilter::default(), page()?)
        .await?
        .items;
    let mut invoices: BTreeMap<&'static str, SalesInvoice> = BTreeMap::new();
    for (key, order) in orders {
        let Some(summary) = all.iter().find(|i| {
            i.order_id == *order && matches!(i.status, InvoiceStatus::Draft | InvoiceStatus::Issued)
        }) else {
            continue;
        };
        let mut invoice = invoicing::get_invoice(w.store, f, summary.id).await?;
        if invoice.status == InvoiceStatus::Draft && *key != "e-draft-invoice" {
            invoice = invoicing::issue_invoice(
                w.store,
                f,
                w.request(),
                w.key(&format!("invoice.{key}.issue")),
                invoice.id,
                invoice.version,
            )
            .await
            .with_context(|| format!("issue the invoice of {key}"))?;
        }
        match invoice.status {
            InvoiceStatus::Issued => report.issued += 1,
            InvoiceStatus::Draft => report.draft += 1,
            _ => {}
        }
        invoices.insert(key, invoice);
    }
    let invoice = |key: &str| -> anyhow::Result<&SalesInvoice> {
        invoices
            .get(key)
            .with_context(|| format!("no invoice for {key}: was it delivered?"))
    };

    // Paid in full by bank transfer.
    let paid = invoice("w-paid")?;
    report.payments += pay(
        w,
        f,
        paid,
        PaymentInput {
            method: Some("bank_transfer".into()),
            reference: Some(BANK_REFERENCE.into()),
            amount: Some(paid.gross.to_string()),
            ..PaymentInput::default()
        },
    )
    .await?;
    // Half paid by M-Pesa: the rest stays due.
    let part = invoice("e-part")?;
    let half = (part.gross.as_decimal() / Decimal::from(2)).round_dp(0);
    report.payments += pay(
        w,
        f,
        part,
        PaymentInput {
            method: Some("mpesa".into()),
            reference: Some(MPESA_RECEIPT.into()),
            amount: Some(half.to_string()),
            paid_by: Some("DEMO PAYER A".into()),
            ..PaymentInput::default()
        },
    )
    .await?;
    // Paid by cheque: it shows in the cheque register, not yet banked.
    let cheque = invoice("w-cheque")?;
    report.payments += pay(
        w,
        f,
        cheque,
        PaymentInput {
            method: Some("cheque".into()),
            reference: Some(CHEQUE_NUMBER.into()),
            amount: Some(cheque.gross.to_string()),
            cheque_bank: Some("Demo Bank (demo)".into()),
            cheque_date: Some(w.today.to_string()),
            ..PaymentInput::default()
        },
    )
    .await?;
    // Cash at the counter for the collected order, taken by the head of the main warehouse.
    // A counter receipt has no reference to look for, so the invoice's balance is the guard.
    let counter = invoice("c-counter")?;
    if counter.balance_due.is_some_and(|due| !due.is_zero()) {
        customer_payments::record_payment(
            w.store,
            &w.head_main,
            w.request(),
            w.key("payment.counter"),
            PaymentInput {
                customer: Some(counter.customer_id),
                branch: Some(w.main),
                method: Some("cash".into()),
                amount: Some(counter.gross.to_string()),
                paid_by: Some("Walk-in customer (demo)".into()),
                at_counter: true,
                ..PaymentInput::default()
            },
        )
        .await
        .context("counter receipt")?;
    }
    report.payments += 1;

    // A short delivery credited by finance and approved by the director: posted.
    credit_note(
        w,
        f,
        invoice("k-credit")?,
        "k-credit",
        CreditReason::ShortDelivery,
        "One unit short in the carton, confirmed by the driver (demo)",
        true,
    )
    .await?;
    // Damage raised by the sales supervisor: waiting for the director.
    credit_note(
        w,
        &w.supervisor,
        part,
        "e-part",
        CreditReason::Damage,
        "One unit arrived crushed; photo on file (demo)",
        false,
    )
    .await?;
    report.credit_notes += 2;
    Ok(())
}

/// Records a payment against one invoice unless its reference is already on a payment.
/// Returns how many payments carry the reference afterwards (one).
async fn pay(
    w: &World<'_>,
    by: &Principal,
    invoice: &SalesInvoice,
    input: PaymentInput,
) -> anyhow::Result<usize> {
    let reference = input.reference.clone().context("a reference")?;
    let found = customer_payments::with_reference(w.store, by, &reference).await?;
    if !found.is_empty() {
        return Ok(1);
    }
    let open = customer_payments::customer_open(w.store, by, invoice.customer_id).await?;
    let line = open
        .invoices
        .iter()
        .find(|i| Some(i.entry_id) == invoice.entry_id)
        .with_context(|| format!("invoice of SO-{:05} is not open", invoice.order_number))?;
    let amount = input.amount.clone().context("an amount")?;
    customer_payments::record_payment(
        w.store,
        by,
        w.request(),
        w.key(&format!("payment.{reference}")),
        PaymentInput {
            customer: Some(invoice.customer_id),
            // Money arrives at a selling branch's own till or Gulf account (F1); the main
            // warehouse has none, so the demo's payments come in at Branch A.
            branch: input.branch.or(Some(w.branch_a)),
            allocations: Some(vec![(line.line_id, amount)]),
            ..input
        },
    )
    .await
    .with_context(|| format!("payment {reference}"))?;
    Ok(1)
}

/// One unit of the invoice's first line credited by `maker`; with `approve`, the director
/// approves it, which posts it.
async fn credit_note(
    w: &World<'_>,
    maker: &Principal,
    invoice: &SalesInvoice,
    key: &str,
    reason: CreditReason,
    note: &str,
    approve: bool,
) -> anyhow::Result<()> {
    let line = invoice.lines.first().context("an invoice line")?;
    let raised = credit_notes::raise(
        w.store,
        maker,
        w.request(),
        w.key(&format!("credit-note.{key}.raise")),
        invoice.id,
        &CreditNoteInput {
            reason,
            note: note.into(),
            lines: vec![CreditLineInput {
                invoice_line_no: line.line_no,
                quantity: Some(1),
                net: None,
            }],
        },
    )
    .await
    .with_context(|| format!("credit note on {key}"))?;
    let mut note = credit_notes::get(w.store, &w.finance, raised.id).await?;
    if note.status == CreditNoteStatus::Draft {
        note = credit_notes::step(
            w.store,
            maker,
            w.request(),
            w.key(&format!("credit-note.{key}.submit")),
            note.id,
            note.version,
            CreditAction::Submit,
            None,
        )
        .await
        .with_context(|| format!("submit the credit note on {key}"))?;
    }
    if approve && note.status == CreditNoteStatus::AwaitingApproval {
        credit_notes::step(
            w.store,
            &w.director,
            w.request(),
            w.key(&format!("credit-note.{key}.approve")),
            note.id,
            note.version,
            CreditAction::Approve,
            None,
        )
        .await
        .with_context(|| format!("approve the credit note on {key}"))?;
    }
    Ok(())
}

/// Old debt and collections, supplier bills and a payment run, the statement and the
/// adjustment.
pub(crate) async fn rest(
    w: &World<'_>,
    customers: &BTreeMap<&'static str, CustomerId>,
    report: &mut Report,
) -> anyhow::Result<()> {
    let ngong = *customers.get("ngong").context("customer ngong missing")?;
    old_debt(w, ngong, report).await.context("old debt")?;
    payables(w, report).await.context("supplier bills")?;
    statement(w, report).await.context("statement")?;
    adjustment(w).await.context("adjustment")?;
    // Last, so no order above meets a customer the rules have just put on hold.
    if let Some(done) = credit_rules::run(w.store, w.org.id, w.today, Some(ngong)).await? {
        report.held = done.held;
    }
    let status = customers::get_customer(w.store, &w.finance, ngong)
        .await?
        .status;
    if status == CustomerStatus::OnHold {
        report.held = report.held.max(1);
    }
    Ok(())
}

/// Three opening invoices for Ngong Road Pharmacy (100, 55 and 20 days old), checked and
/// applied by finance and approved by the director; then a collector, a promise, a note, a
/// statement run and a write-off request for the oldest.
async fn old_debt(w: &World<'_>, ngong: CustomerId, report: &mut Report) -> anyhow::Result<()> {
    let f = &w.finance;
    let existing = opening_invoices::list_imports(w.store, f, page()?)
        .await?
        .items
        .into_iter()
        .find(|i| i.file_name == OPENING_FILE && i.status != ImportStatus::Rejected);
    let mut import = match existing {
        Some(found) => found,
        None => {
            let code = customers::get_customer(w.store, f, ngong).await?.code;
            let day = |ago: i64| (w.today - Duration::days(ago)).to_string();
            let csv = format!(
                "customer_code,invoice_number,invoice_date,due_date,amount_owed,branch_code\n\
                 {code},DEMO-OI-001,{},{},18500.00,MAIN\n\
                 {code},DEMO-OI-002,{},{},42300.00,MAIN\n\
                 {code},DEMO-OI-003,{},{},12750.00,MAIN\n",
                day(100),
                day(70),
                day(55),
                day(25),
                day(20),
                (w.today + Duration::days(10)),
            );
            let checked = opening_invoices::check_import(
                w.store,
                f,
                w.request(),
                OPENING_FILE,
                csv.as_bytes(),
            )
            .await
            .context("check the opening invoices")?;
            if checked.error_rows > 0 {
                anyhow::bail!(
                    "{} of the demo's opening invoices did not pass the check",
                    checked.error_rows
                );
            }
            checked
        }
    };
    if import.status == ImportStatus::Checked {
        import = opening_invoices::decide_import(
            w.store,
            &w.director,
            w.request(),
            w.key("opening.approve"),
            import.id,
            import.version,
            ImportStep::Approve {
                comment: Some("Agreed with the customer's statement (demo)"),
            },
        )
        .await
        .context("approve the opening invoices")?;
    }
    if import.status == ImportStatus::Approved {
        import = opening_invoices::apply_import(
            w.store,
            f,
            w.request(),
            w.key("opening.apply"),
            import.id,
            import.version,
        )
        .await
        .context("apply the opening invoices")?;
    }
    report.opening_invoices = import.ok_rows;

    // Collections: the supervisor chases it; a promise and a note are on file. Assigning
    // takes no key, so it is done only before the promise exists: a later run leaves a
    // collector someone changed since alone.
    if collections::promises(w.store, f, ngong).await?.is_empty() {
        collections::assign(
            w.store,
            f,
            &f.command(w.request(), None),
            ngong,
            Some(w.supervisor.user_id),
        )
        .await
        .context("assign the collector")?;
    }
    collections::record_promise(
        w.store,
        &w.supervisor,
        &w.meta(&w.supervisor, "collections.ngong.promise"),
        &PromiseInput {
            customer: ngong,
            amount: "20000.00".into(),
            due_on: w.today + Duration::days(7),
            call: None,
            note: Some("Owner promised a first instalment next week (demo)".into()),
        },
    )
    .await
    .context("promise")?;
    collections::add_note(
        w.store,
        &w.supervisor,
        &w.meta(&w.supervisor, "collections.ngong.note"),
        &NoteInput {
            customer: ngong,
            body: "Shop changed hands; the new owner disputes the oldest invoice (demo)".into(),
            suggests_write_off: true,
            call: None,
        },
    )
    .await
    .context("collection note")?;

    // A statement run over every customer who owes; Ngong Road's is marked sent.
    let run = statement_runs::create_run(
        w.store,
        f,
        w.request(),
        w.key("statements.run"),
        statement_runs::RunInput {
            branch: None,
            overdue_only: false,
            period_from: None,
            as_of: None,
        },
    )
    .await
    .context("statement run")?;
    statement_runs::mark_sent(w.store, f, w.request(), run.id, ngong, Some("email"))
        .await
        .context("mark the statement sent")?;

    // The oldest invoice asked to be written off, with a letter attached: the director's.
    let asked = write_offs::list(
        w.store,
        f,
        &WriteOffFilter {
            customer: Some(ngong),
            status: None,
        },
        page()?,
    )
    .await?
    .items;
    let write_off = match asked.into_iter().next() {
        Some(found) => found.id,
        None => {
            let open = customer_payments::customer_open(w.store, f, ngong).await?;
            let oldest = open
                .invoices
                .iter()
                .min_by_key(|i| i.date)
                .context("Ngong Road Pharmacy owes nothing")?;
            write_offs::request(
                w.store,
                f,
                w.request(),
                w.key("write-off.ngong.request"),
                &WriteOffInput {
                    customer: ngong,
                    reason: "Disputed by the new owner; the old owner cannot be traced (demo)"
                        .into(),
                    lines: vec![WriteOffLineInput {
                        line_id: oldest.line_id,
                        amount: oldest.balance_due.to_string(),
                    }],
                },
            )
            .await
            .context("write-off request")?
            .id
        }
    };
    let current = write_offs::get(w.store, f, write_off).await?;
    if current.evidence.is_empty() {
        write_offs::add_evidence(
            w.store,
            f,
            w.request(),
            write_off,
            "demand-letter-demo.pdf",
            LETTER,
        )
        .await
        .context("write-off evidence")?;
    }
    Ok(())
}

/// How far a supplier bill is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BillPlan {
    /// Matches its receipt: posted by finance with nothing to approve.
    Post,
    /// Ten shillings a box over the receipt, accepted by finance, so it needs the director;
    /// `approve` has the director approve it and finance post it.
    Difference { approve: bool },
}

/// Bills for the three receipts of `dev seed`, and a payment run that pays the first.
async fn payables(w: &World<'_>, report: &mut Report) -> anyhow::Result<()> {
    let f = &w.finance;
    let suppliers = procurement::list_suppliers(
        w.store,
        &w.buyer,
        &SupplierFilter {
            text: Some("SYN-SUP".into()),
            ..SupplierFilter::default()
        },
        page()?,
    )
    .await?
    .items;
    let supplier = |code: &str| -> anyhow::Result<&Supplier> {
        suppliers
            .iter()
            .find(|s| s.code == code)
            .with_context(|| format!("supplier {code} missing: run `dev seed` first"))
    };
    let first = supplier("SYN-SUP-01")?;
    let second = supplier("SYN-SUP-02")?;

    let paid = bill(
        w,
        first,
        "SYN-INV-0001",
        Some(w.today),
        BillPlan::Difference { approve: true },
    )
    .await?;
    let unpaid = bill(w, first, "SYN-INV-0002", None, BillPlan::Post).await?;
    let waiting = bill(
        w,
        second,
        "TW-DN-0001",
        None,
        BillPlan::Difference { approve: false },
    )
    .await?;

    if let Some(paid) = &paid {
        report.payment_run = payment_run(w, paid).await?;
    }
    for b in [paid, unpaid, waiting].into_iter().flatten() {
        let now = supplier_bills::get_bill(w.store, f, b.id).await?;
        let label = if now.status == BillStatus::Posted
            && now.balance_due.is_some_and(|due| due.is_zero())
        {
            "paid".to_owned()
        } else {
            now.status.as_str().to_owned()
        };
        *report.bills.entry(label).or_default() += 1;
    }
    Ok(())
}

/// The bill for the receipt that came with `document`, taken as far as `plan` says. Nothing
/// when the receipt is neither billed nor waiting to be.
async fn bill(
    w: &World<'_>,
    supplier: &Supplier,
    document: &str,
    due: Option<Date>,
    plan: BillPlan,
) -> anyhow::Result<Option<Bill>> {
    let f = &w.finance;
    let key = |step: &str| w.key(&format!("bill.{document}.{step}"));
    let existing = supplier_bills::list_bills(
        w.store,
        f,
        &BillFilter {
            supplier: Some(supplier.id),
            search: Some(document.into()),
            ..BillFilter::default()
        },
        page()?,
    )
    .await?
    .items
    .into_iter()
    .find(|b| b.supplier_invoice == document && b.status != BillStatus::Cancelled);
    let mut bill = match existing {
        Some(found) => supplier_bills::get_bill(w.store, f, found.id).await?,
        None => {
            let unbilled = supplier_bills::unbilled_lines(w.store, f, supplier.id).await?;
            let Some(receipt) = unbilled
                .iter()
                .find(|l| l.supplier_document == document)
                .map(|l| l.goods_receipt_id)
            else {
                return Ok(None);
            };
            supplier_bills::create_bill(
                w.store,
                f,
                w.request(),
                key("create"),
                &NewBillInput {
                    supplier: supplier.id,
                    receipts: vec![receipt],
                    tax_code: "S16".into(),
                    header: HeaderInput {
                        supplier_invoice: document.into(),
                        bill_date: w.today,
                        due_date: due,
                        notes: Some("Demo bill for a receipt of the dev seed".into()),
                    },
                },
            )
            .await
            .with_context(|| format!("bill {document}"))?
        }
    };
    let BillPlan::Difference { approve } = plan else {
        if bill.status == BillStatus::Draft {
            bill = supplier_bills::post_bill(
                w.store,
                f,
                w.request(),
                key("post"),
                bill.id,
                bill.version,
            )
            .await
            .with_context(|| format!("post bill {document}"))?;
        }
        return Ok(Some(bill));
    };
    if bill.status == BillStatus::Draft && bill.exception_count == 0 {
        let line = bill.lines.first().context("a bill line")?;
        bill = supplier_bills::update_bill(
            w.store,
            f,
            w.request(),
            bill.id,
            bill.version,
            &BillEdit {
                header: None,
                lines: vec![LineEdit {
                    line_no: line.line_no,
                    quantity: line.quantity,
                    unit_price: (line.unit_price + Decimal::from(10)).to_string(),
                    tax_code: line.tax_code.clone(),
                    decision: Some("accept".into()),
                    decision_note: Some("The supplier's new price list (demo)".into()),
                }],
            },
        )
        .await
        .with_context(|| format!("price difference on bill {document}"))?;
    }
    if bill.status == BillStatus::Draft {
        bill = supplier_bills::submit_bill(
            w.store,
            f,
            w.request(),
            key("submit"),
            bill.id,
            bill.version,
        )
        .await
        .with_context(|| format!("submit bill {document}"))?;
    }
    if approve && bill.status == BillStatus::AwaitingApproval {
        bill = supplier_bills::decide_bill(
            w.store,
            &w.director,
            w.request(),
            key("approve"),
            bill.id,
            bill.version,
            true,
            None,
        )
        .await
        .with_context(|| format!("approve bill {document}"))?;
    }
    if approve && bill.status == BillStatus::Approved {
        bill =
            supplier_bills::post_bill(w.store, f, w.request(), key("post"), bill.id, bill.version)
                .await
                .with_context(|| format!("post bill {document}"))?;
    }
    Ok(Some(bill))
}

/// Pays `bill` from the bank through a payment run: proposed by finance, approved by the
/// director, paid by finance. Returns the run's code.
async fn payment_run(w: &World<'_>, bill: &Bill) -> anyhow::Result<Option<String>> {
    let f = &w.finance;
    let bill = supplier_bills::get_bill(w.store, f, bill.id).await?;
    if bill.status != BillStatus::Posted {
        return Ok(None);
    }
    let runs = payment_runs::list_runs(w.store, f, None, page()?)
        .await?
        .items;
    let mut run = None;
    for summary in runs {
        if matches!(summary.status, RunStatus::Rejected | RunStatus::Cancelled) {
            continue;
        }
        let full = payment_runs::get_run(w.store, f, summary.id).await?;
        if full
            .suppliers
            .iter()
            .any(|s| s.bills.iter().any(|b| b.bill_id == bill.id))
        {
            run = Some(full);
            break;
        }
    }
    let mut run = match run {
        Some(found) => found,
        None => {
            if bill.balance_due.is_none_or(|due| due.is_zero()) {
                return Ok(None);
            }
            let bank = finance::list_journals(w.store, f)
                .await?
                .into_iter()
                .find(|j| j.code == "BANK")
                .context("the BANK journal is missing")?;
            payment_runs::propose_run(
                w.store,
                f,
                w.request(),
                w.key("payment-run.propose"),
                &NewRunInput {
                    journal: bank.id,
                    pay_date: w.today,
                    due_by: bill.header.due_date.max(w.today),
                    bills: Some(vec![bill.id]),
                    note: Some("Demo payment run".into()),
                },
            )
            .await
            .context("propose the payment run")?
        }
    };
    if run.status == RunStatus::AwaitingApproval {
        run = payment_runs::decide_run(
            w.store,
            &w.director,
            w.request(),
            w.key("payment-run.approve"),
            run.id,
            run.version,
            true,
            None,
        )
        .await
        .context("approve the payment run")?;
    }
    if run.status == RunStatus::Approved {
        run = payment_runs::pay_run(
            w.store,
            f,
            w.request(),
            w.key("payment-run.pay"),
            run.id,
            run.version,
            &[(bill.supplier_id, "FT-DEMO-PAY-0001".into())],
        )
        .await
        .context("pay the payment run")?;
    }
    Ok(Some(run.code))
}

/// An M-Pesa statement of three receipts: the part payment (matched as it comes in, by its
/// receipt number and amount), one from Kilimani Chemist's phone (suggested), one from an
/// unknown phone (unmatched). The import has no idempotency key, so the file name is the
/// guard.
async fn statement(w: &World<'_>, report: &mut Report) -> anyhow::Result<()> {
    let f = &w.finance;
    // The statement of the till the part payment went into (each branch has its own).
    let part = customer_payments::with_reference(w.store, f, MPESA_RECEIPT)
        .await?
        .into_iter()
        .next()
        .context("the M-Pesa part payment is missing")?;
    let mpesa = finance::list_journals(w.store, f)
        .await?
        .into_iter()
        .find(|j| j.id == part.journal_id)
        .context("the part payment's till journal is missing")?;
    let imports = statement_matching::list_imports(w.store, f, Some(mpesa.id), page()?)
        .await?
        .items;
    if let Some(found) = imports.iter().find(|i| i.file_name == STATEMENT_FILE) {
        report.statement_lines = found.lines_new as usize;
        return Ok(());
    }
    let csv = format!(
        "Receipt No.,Completion Time,Details,Transaction Status,Paid In,Withdrawn,Other Party Info,A/C No.\n\
         {MPESA_RECEIPT},{day} 09:14:22,Pay Bill,Completed,{amount},,254700000502 - DEMO PAYER A,\n\
         QDEMO10002,{day} 10:02:51,Pay Bill,Completed,5000.00,,254700000503 - DEMO PAYER B,\n\
         QDEMO10003,{day} 11:40:07,Pay Bill,Completed,1200.00,,254799000903 - DEMO PAYER C,\n",
        day = part.date,
        amount = part.amount,
    );
    let done = statement_matching::import_statement(
        w.store,
        f,
        w.request(),
        mpesa.id,
        STATEMENT_FILE,
        csv.as_bytes(),
    )
    .await
    .context("import the statement")?;
    report.statement_lines = done.lines.len();
    Ok(())
}

/// M-Pesa charges moved to bank charges: created by finance, left for the director.
async fn adjustment(w: &World<'_>) -> anyhow::Result<()> {
    let f = &w.finance;
    let made = month_end::list_adjustments(w.store, f, None, page()?)
        .await?
        .items;
    if made.iter().any(|a| a.description == ADJUSTMENT) {
        return Ok(());
    }
    let accounts = finance::list_accounts(w.store, f).await?;
    let account = |code: &str| -> anyhow::Result<_> {
        accounts
            .iter()
            .find(|a| a.code == code)
            .map(|a| a.id)
            .with_context(|| format!("account {code} missing"))
    };
    month_end::create_adjustment(
        w.store,
        f,
        w.request(),
        w.key("adjustment.charges"),
        &AdjustmentInput {
            branch_id: Some(w.main),
            date: None,
            description: Some(ADJUSTMENT.into()),
            statement_line_id: None,
            lines: vec![
                AdjustmentLineInput {
                    account_id: Some(account("6200")?),
                    debit: Some("33.00".into()),
                    ..AdjustmentLineInput::default()
                },
                AdjustmentLineInput {
                    account_id: Some(account("1010")?),
                    credit: Some("33.00".into()),
                    ..AdjustmentLineInput::default()
                },
            ],
        },
    )
    .await
    .context("manual adjustment")?;
    Ok(())
}
