//! A supplier's remittance advice as a PDF (plan `finance` phase 4.3): which bills a paid run
//! settled, for how much, from which account. A4, the PDF's built-in Helvetica (no font files),
//! as many pages as the bills need. Amounts come in as the ledger's strings and are only
//! grouped by thousands; no arithmetic happens here. Coordinates are whole points in integers (the workspace denies
//! float arithmetic); they become `f32` only when handed to the writer.

use medina_application::ports::payment_runs::{PaymentRun, RunSupplier};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str};

const WIDTH: i16 = 595;
const HEIGHT: i16 = 842;
const LEFT: i16 = 50;
const RIGHT: i16 = WIDTH - 50;
const ROWS_FIRST: usize = 24;
const ROWS_MORE: usize = 36;
const ROW: i16 = 18;

/// Points as the writer takes them.
fn pt(v: i16) -> f32 {
    f32::from(v)
}

/// "88200.00" → "88,200.00".
pub fn grouped(amount: &str) -> String {
    let (int, frac) = amount.split_once('.').unwrap_or((amount, "00"));
    let (sign, digits) = int.strip_prefix('-').map_or(("", int), |d| ("-", d));
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{sign}{out}.{frac}")
}

/// Text in the font's WinAnsi encoding; a character it lacks prints as `?`.
fn win_ansi(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match c {
            ' '..='~' | '\u{A0}'..='\u{FF}' => c as u8,
            '\u{2013}' => 0x96,
            '\u{2014}' => 0x97,
            '\u{2018}' => 0x91,
            '\u{2019}' => 0x92,
            '\u{201C}' => 0x93,
            '\u{201D}' => 0x94,
            '\u{2026}' => 0x85,
            _ => b'?',
        })
        .collect()
}

/// Helvetica's advance width in thousandths of the size, near enough to right-align figures.
fn width(text: &str, size: i16) -> i16 {
    let units: i64 = text
        .chars()
        .map(|c| match c {
            '0'..='9' | '-' => 556,
            ',' | '.' | ' ' => 278,
            'A'..='Z' => 667,
            _ => 500,
        })
        .sum();
    i16::try_from(units * i64::from(size) / 1000).unwrap_or(i16::MAX)
}

/// Cuts a cell to fit `max` points, ending in "…".
fn fit(text: &str, size: i16, max: i16) -> String {
    if width(text, size) <= max {
        return text.to_owned();
    }
    let mut out = String::new();
    for c in text.chars() {
        if width(&format!("{out}{c}\u{2026}"), size) > max {
            break;
        }
        out.push(c);
    }
    format!("{out}\u{2026}")
}

struct Page {
    content: Content,
}

impl Page {
    fn new() -> Self {
        Self {
            content: Content::new(),
        }
    }

    fn text(&mut self, font: &[u8], size: i16, x: i16, y: i16, text: &str) {
        self.content
            .begin_text()
            .set_font(Name(font), pt(size))
            .set_text_matrix([1.0, 0.0, 0.0, 1.0, pt(x), pt(y)])
            .show(Str(&win_ansi(text)))
            .end_text();
    }

    fn right(&mut self, font: &[u8], size: i16, x: i16, y: i16, text: &str) {
        self.text(font, size, x - width(text, size), y, text);
    }

    fn rule(&mut self, y: i16, weight: f32) {
        self.content
            .set_line_width(weight)
            .move_to(pt(LEFT), pt(y))
            .line_to(pt(RIGHT), pt(y))
            .stroke();
    }
}

const REGULAR: &[u8] = b"F1";
const BOLD: &[u8] = b"F2";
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
    let count = pages.len();
    for (i, p) in pages.iter_mut().enumerate() {
        p.text(
            REGULAR,
            8,
            LEFT,
            36,
            &format!(
                "{} \u{2013} remittance advice from Medina",
                run.organization_name
            ),
        );
        p.right(REGULAR, 8, RIGHT, 36, &format!("Page {} of {count}", i + 1));
    }

    let mut pdf = Pdf::new();
    let catalog = Ref::new(1);
    let tree = Ref::new(2);
    let regular = Ref::new(3);
    let bold = Ref::new(4);
    let ids: Vec<(Ref, Ref)> = (0..count)
        .map(|i| {
            let n = 5 + 2 * i as i32;
            (Ref::new(n), Ref::new(n + 1))
        })
        .collect();
    pdf.catalog(catalog).pages(tree);
    pdf.pages(tree)
        .kids(ids.iter().map(|(page, _)| *page))
        .count(count as i32);
    pdf.type1_font(regular)
        .base_font(Name(b"Helvetica"))
        .encoding_predefined(Name(b"WinAnsiEncoding"));
    pdf.type1_font(bold)
        .base_font(Name(b"Helvetica-Bold"))
        .encoding_predefined(Name(b"WinAnsiEncoding"));
    for (p, (page_id, content_id)) in pages.into_iter().zip(&ids) {
        let mut page = pdf.page(*page_id);
        page.media_box(Rect::new(0.0, 0.0, pt(WIDTH), pt(HEIGHT)))
            .parent(tree)
            .contents(*content_id);
        page.resources()
            .fonts()
            .pair(Name(REGULAR), regular)
            .pair(Name(BOLD), bold);
        page.finish();
        pdf.stream(*content_id, &p.content.finish());
    }
    pdf.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_thousands() {
        assert_eq!(grouped("88200.00"), "88,200.00");
        assert_eq!(grouped("100.10"), "100.10");
        assert_eq!(grouped("1234567.89"), "1,234,567.89");
        assert_eq!(grouped("-5000.00"), "-5,000.00");
    }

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

    #[test]
    fn encodes_for_the_font() {
        assert_eq!(win_ansi("Café – ok"), b"Caf\xe9 \x96 ok".to_vec());
        assert_eq!(win_ansi("药"), b"?".to_vec());
    }
}
