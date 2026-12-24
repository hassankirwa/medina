//! A supplier's remittance advice as a PDF (plan `finance` phase 4.3): which bills a paid run
//! settled, for how much, from which account. A4, the PDF's built-in Helvetica (no font files),
//! as many pages as the bills need; the layout is shared (`pdf_layout`).

use crate::pdf_layout::{
    BOLD, HEIGHT, LEFT, Page, REGULAR, RIGHT, assemble, demo_mark, fit, grouped, number_pages,
};
use medina_application::ports::payment_runs::{PaymentRun, RunSupplier};

const ROWS_FIRST: usize = 24;
const ROWS_MORE: usize = 36;
const ROW: i16 = 18;

/// Column left edges: bill, the supplier's invoice, invoice date, due; the amount is
/// right-aligned at `RIGHT`.
const COLUMNS: [i16; 4] = [LEFT, 160, 300, 380];

fn table_head(p: &mut Page, y: i16) {
    for (x, h) in COLUMNS
        .iter()
        .zip(["Our bill", "Your invoice", "Invoice date", "Due"])
    {
        p.text(BOLD, 9, *x, y, h);
    }
    p.right(BOLD, 9, RIGHT, y, "Amount paid (KES)");
    p.rule(y - 6, 0.5);
}

/// The remittance advice for one supplier of a paid run.
pub fn render(run: &PaymentRun, supplier: &RunSupplier) -> Vec<u8> {
    render_marked(run, supplier, None)
}

/// [`render`], with the demo mark on every page when `mark` is set.
pub fn render_marked(run: &PaymentRun, supplier: &RunSupplier, mark: Option<&str>) -> Vec<u8> {
    let mut pages = vec![Page::new()];
    let p = pages.last_mut().expect("a first page");
    let mut y = HEIGHT - 60;
    p.text(BOLD, 18, LEFT, y, "Remittance advice");
    p.right(BOLD, 11, RIGHT, y, &run.organization_name);
    y -= 32;
    let facts: [(&str, String); 6] = [
        (
            "To",
            format!("{} ({})", supplier.supplier_name, supplier.supplier_code),
        ),
        ("Payment run", run.code.clone()),
        ("Paid on", run.pay_date.to_string()),
        (
            "Paid from",
            format!("{} ({})", run.journal.name, run.journal.code),
        ),
        (
            "Payment reference",
            supplier.reference.clone().unwrap_or_else(|| "-".into()),
        ),
        (
            "Our reference",
            supplier.entry_code.clone().unwrap_or_else(|| "-".into()),
        ),
    ];
    for (label, value) in &facts {
        p.text(BOLD, 10, LEFT, y, label);
        p.text(
            REGULAR,
            10,
            LEFT + 100,
            y,
            &fit(value, 10, RIGHT - LEFT - 100),
        );
        y -= 16;
    }
    y -= 8;
    p.text(
        REGULAR,
        10,
        LEFT,
        y,
        "We have paid the invoices below. Please allocate the payment to them.",
    );
    y -= 28;
    table_head(p, y);
    y -= ROW + 2;
    let mut left_on_page = ROWS_FIRST;
    for b in &supplier.bills {
        if left_on_page == 0 {
            pages.push(Page::new());
            y = HEIGHT - 60;
            let p = pages.last_mut().expect("a new page");
            p.text(
                REGULAR,
                9,
                LEFT,
                y,
                &format!("{}, {} (continued)", run.code, supplier.supplier_name),
            );
            y -= 26;
            table_head(p, y);
            y -= ROW + 2;
            left_on_page = ROWS_MORE;
        }
        let p = pages.last_mut().expect("a page");
        p.text(REGULAR, 9, COLUMNS[0], y, &b.bill_code);
        p.text(
            REGULAR,
            9,
            COLUMNS[1],
            y,
            &fit(&b.supplier_invoice, 9, COLUMNS[2] - COLUMNS[1] - 8),
        );
        p.text(REGULAR, 9, COLUMNS[2], y, &b.bill_date.to_string());
        p.text(REGULAR, 9, COLUMNS[3], y, &b.due_date.to_string());
        p.right(REGULAR, 9, RIGHT, y, &grouped(&b.amount.to_string()));
        y -= ROW;
        left_on_page -= 1;
    }
    let p = pages.last_mut().expect("a page");
    p.rule(y + ROW - 6, 0.8);
    y -= 4;
    p.text(BOLD, 10, LEFT, y, "Total paid");
    p.right(
        BOLD,
        10,
        RIGHT,
        y,
        &format!("KES {}", grouped(&supplier.amount.to_string())),
    );
    number_pages(
        &mut pages,
        &format!(
            "{} \u{2013} remittance advice from Medina",
            run.organization_name
        ),
    );
    demo_mark(&mut pages, mark);
    assemble(pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(bills: usize) -> (PaymentRun, RunSupplier) {
        use medina_application::ports::payment_runs::{PaymentJournal, RunBill};
        use medina_domain::finance::money::Money;
        use medina_domain::finance::payment_run::RunStatus;
        use medina_domain::shared::ids::*;
        let date = time::macros::date!(2026 - 12 - 10);
        let m = |s: &str| Money::parse("amount", s).unwrap();
        let supplier = RunSupplier {
            id: uuid::Uuid::nil(),
            supplier_id: SupplierId::new(),
            supplier_code: "SYN-01".into(),
            supplier_name: "Synthetic Supplies Ltd – Café Branch".into(),
            amount: m("1234567.89"),
            entry_id: None,
            entry_code: Some("JE-2026-00042".into()),
            reference: Some("FT2634412XYZ".into()),
            bills: (0..bills)
                .map(|i| RunBill {
                    bill_id: SupplierBillId::new(),
                    bill_code: format!("BILL-2026-{:05}", i + 1),
                    supplier_invoice: format!("SS-INV-{i:04}-WITH-A-VERY-LONG-REFERENCE"),
                    bill_date: date,
                    due_date: date,
                    branch_id: BranchId::new(),
                    line_id: FinanceLineId::new(),
                    amount: m("41152.26"),
                    balance_due: m("0"),
                })
                .collect(),
        };
        let run = PaymentRun {
            id: PaymentRunId::new(),
            code: "PR-2026-00001".into(),
            status: RunStatus::Paid,
            journal: PaymentJournal {
                id: FinanceJournalId::new(),
                code: "BANK".into(),
                name: "Bank: KCB".into(),
                kind: "bank".into(),
                branch_id: None,
                account_id: None,
                active: true,
            },
            pay_date: date,
            due_by: date,
            note: None,
            total: m("1234567.89"),
            organization_name: "Medina Remedies Limited".into(),
            proposed_by: UserId::new(),
            proposed_by_name: "Joyce".into(),
            proposed_at: time::OffsetDateTime::UNIX_EPOCH,
            approved_by: None,
            approved_by_name: None,
            approved_at: None,
            decision_comment: None,
            paid_by_name: None,
            paid_at: None,
            cancelled_by_name: None,
            cancelled_at: None,
            cancel_reason: None,
            version: 3,
            suppliers: vec![],
        };
        (run, supplier)
    }

    #[test]
    fn long_runs_take_more_pages() {
        let (run, supplier) = sample(30);
        let pdf = render(&run, &supplier);
        assert!(pdf.starts_with(b"%PDF-"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("/Count 2"), "two pages");
        assert!(text.contains("Page 2 of 2"));
        if let Ok(path) = std::env::var("REMITTANCE_PDF_OUT") {
            std::fs::write(path, &pdf).expect("write the sample");
        }
    }
}
