//! A sales invoice as a PDF (plan `finance` phase 7.4; designs F3, F3p; BD-58 part 3), on the
//! shared layout (`pdf_layout`). Two styles, frozen on the invoice from the customer:
//!
//! - Branded: the shared branded header (`pdf_layout::branded_header`, plan
//!   purchase-order-documents E.2): the band in the brand colour with the logo when the
//!   document details have one, the name, address and contacts; the title, table header and
//!   total in the brand colour, striped rows, the issuing site, and the faint logo watermark
//!   when it is on.
//! - Plain: no band, colours, organization name or contact block. The seller's registered name
//!   and KRA PIN stay in small print on every invoice, and the eTIMS block when eTIMS is on:
//!   the law asks for them, so they are not switchable.
//!
//! Amounts come in as the ledger's strings; no arithmetic happens here.

use medina_application::invoicing::InvoiceDocument;
use medina_application::ports::invoicing::SalesInvoiceLine;
use medina_domain::finance::invoice::InvoiceStatus;
use medina_domain::finance::settings::TaxKind;
use medina_domain::sales::customers::DocumentStyle;

use crate::pdf_image::Image;
use crate::pdf_layout::{
    BOLD, Brand, HEIGHT, LEFT, Page, REGULAR, RIGHT, assemble_with, branded_header, demo_mark, fit,
    grouped, number_pages,
};

const ROWS_FIRST: usize = 22;
const ROWS_MORE: usize = 34;
const ROW: i16 = 18;
const GREY: [f32; 3] = [0.35, 0.35, 0.35];

/// Item, then right edges: quantity, unit price; tax code left; net, VAT, total right.
const ITEM: i16 = LEFT;
const QTY: i16 = 300;
const PRICE: i16 = 360;
const TAX: i16 = 368;
const NET: i16 = 445;
const VAT: i16 = 495;

/// The header row: on a band of the brand colour when branded, over a rule when plain.
fn table_head(p: &mut Page, brand: Option<&Brand>, y: i16) {
    if let Some(b) = brand {
        b.row_band(p, LEFT, y, ROW + 2);
    }
    p.text(BOLD, 9, ITEM, y, "Item");
    p.right(BOLD, 9, QTY, y, "Qty");
    p.right(BOLD, 9, PRICE, y, "Unit price");
    p.text(BOLD, 9, TAX, y, "Tax");
    p.right(BOLD, 9, NET, y, "Net");
    p.right(BOLD, 9, VAT, y, "VAT");
    // "Total (KES)" ran into "VAT"; the totals below say KES.
    p.right(BOLD, 9, RIGHT, y, "Total");
    match brand {
        Some(_) => p.ink_black(),
        None => p.rule(y - 6, 0.5),
    }
}

fn row(p: &mut Page, brand: Option<&Brand>, y: i16, l: &SalesInvoiceLine) {
    // Every other row on a light tint, from the second (branded only).
    if let Some(b) = brand.filter(|_| l.line_no % 2 == 0) {
        b.stripe_row(p, y, ROW);
    }
    p.text(
        REGULAR,
        9,
        ITEM,
        y,
        &fit(&l.product_name, 9, QTY - ITEM - 40),
    );
    p.right(
        REGULAR,
        9,
        QTY,
        y,
        &format!("{} {}", l.quantity, l.unit_code),
    );
    p.right(
        REGULAR,
        9,
        PRICE,
        y,
        &grouped(&format!("{:.2}", l.unit_price)),
    );
    p.text(REGULAR, 9, TAX, y, &l.tax_code);
    p.right(REGULAR, 9, NET, y, &grouped(&l.net.to_string()));
    // An exempt line says so, never "0.00" (plan `finance-revision` 10B rule 4).
    if l.tax_kind == TaxKind::VatExempt {
        p.right(REGULAR, 9, VAT, y, "Exempt");
    } else {
        p.right(REGULAR, 9, VAT, y, &grouped(&l.vat.to_string()));
    }
    p.right(REGULAR, 9, RIGHT, y, &grouped(&l.gross.to_string()));
}

/// The invoice in the customer's style.
pub fn render(doc: &InvoiceDocument) -> Vec<u8> {
    render_marked(doc, None)
}

/// [`render`], with the demo mark on every page when `mark` is set.
pub fn render_marked(doc: &InvoiceDocument, mark: Option<&str>) -> Vec<u8> {
    let i = &doc.invoice;
    let branded = i.document_style == DocumentStyle::Branded;
    let number = match (&i.code, i.status) {
        (Some(code), _) => code.clone(),
        (None, InvoiceStatus::Draft) => "DRAFT (not issued)".into(),
        (None, _) => "Not issued".into(),
    };
    let mut pages = vec![Page::new()];
    let p = pages.last_mut().expect("a first page");
    let mut y = HEIGHT - 60;
    // Plain invoices never carry the logo, colour or watermark.
    let brand = branded.then(|| Brand::of(doc.documents.as_ref()));
    let logo = branded
        .then_some(doc.documents.as_ref())
        .flatten()
        .and_then(|d| d.logo.as_ref())
        .and_then(|l| l.decoded())
        .and_then(|bytes| Image::from_bytes(&bytes));
    if let Some(b) = &brand {
        // The band: logo, name, address and contacts.
        let details = doc.documents.as_ref();
        let band_lines: Vec<String> = [
            details.and_then(|d| d.registered_address.clone()),
            details.and_then(|d| d.contact_line()),
        ]
        .into_iter()
        .flatten()
        .collect();
        y = branded_header(p, b, logo.as_ref(), &doc.organization_name, &band_lines) - 30;
        p.ink(b.title());
        p.right(BOLD, 18, RIGHT, y, "TAX INVOICE");
        p.ink_black();
        p.text(REGULAR, 9, LEFT, y, &format!("Issued from {}", i.site_name));
        y -= 34;
    } else {
        p.text(BOLD, 18, LEFT, y, "Tax invoice");
        y -= 34;
    }
    let facts: [(&str, String); 6] = [
        ("Invoice", number.clone()),
        ("Invoice date", i.invoice_date.to_string()),
        ("Due date", i.due_date.to_string()),
        ("Order", format!("SO-{:05}", i.order_number)),
        (
            "Bill to",
            format!("{} ({})", i.customer_name, i.customer_code),
        ),
        (
            "Customer KRA PIN",
            i.customer_kra_pin.clone().unwrap_or_else(|| "-".into()),
        ),
    ];
    for (label, value) in &facts {
        p.text(BOLD, 10, LEFT, y, label);
        p.text(
            REGULAR,
            10,
            LEFT + 110,
            y,
            &fit(value, 10, RIGHT - LEFT - 110),
        );
        y -= 16;
    }
    y -= 14;
    table_head(p, brand.as_ref(), y);
    y -= ROW + 2;
    let mut left_on_page = ROWS_FIRST;
    for l in &i.lines {
        if left_on_page == 0 {
            pages.push(Page::new());
            y = HEIGHT - 60;
            let p = pages.last_mut().expect("a new page");
            p.text(REGULAR, 9, LEFT, y, &format!("{number} (continued)"));
            y -= 26;
            table_head(p, brand.as_ref(), y);
            y -= ROW + 2;
            left_on_page = ROWS_MORE;
        }
        row(pages.last_mut().expect("a page"), brand.as_ref(), y, l);
        y -= ROW;
        left_on_page -= 1;
    }
    // Totals, the seller's details and eTIMS need about 150 points above the footer.
    if y < 200 {
        pages.push(Page::new());
        y = HEIGHT - 60;
    }
    let p = pages.last_mut().expect("a page");
    p.rule(y + ROW - 6, 0.8);
    y -= 4;
    for (label, amount, font) in [
        ("Net", i.net, REGULAR),
        ("VAT", i.vat, REGULAR),
        ("Total", i.gross, BOLD),
    ] {
        // The total on a band of the brand colour.
        if let Some(b) = brand.as_ref().filter(|_| label == "Total") {
            y -= 3;
            b.row_band(p, NET - 60, y, 17);
        }
        p.text(font, 10, NET - 60, y, label);
        p.right(
            font,
            10,
            RIGHT,
            y,
            &format!("KES {}", grouped(&amount.to_string())),
        );
        p.ink_black();
        y -= 15;
    }
    if let Some(balance) = i.balance_due.filter(|b| *b != i.gross) {
        p.text(REGULAR, 10, NET - 60, y, "Balance due");
        p.right(
            REGULAR,
            10,
            RIGHT,
            y,
            &format!("KES {}", grouped(&balance.to_string())),
        );
        y -= 15;
    }
    y -= 16;
    // Small print, on every style (BD-58 part 3).
    let seller = doc
        .seller_name
        .clone()
        .unwrap_or_else(|| doc.organization_name.clone());
    p.colored(REGULAR, 7, LEFT, y, &format!("Seller: {seller}"), GREY);
    y -= 10;
    // Issuing requires it (SELLER_DETAILS_MISSING); only a draft may lack it.
    if let Some(pin) = doc.seller_kra_pin.as_deref() {
        p.colored(REGULAR, 7, LEFT, y, &format!("Seller KRA PIN: {pin}"), GREY);
        y -= 10;
    }
    if doc.etims_enabled {
        let e = &i.etims;
        let signed = e
            .signed_at
            .map_or_else(|| "awaiting signature".to_owned(), |t| t.date().to_string());
        for line in [
            format!(
                "eTIMS invoice: {}",
                e.invoice_no.as_deref().unwrap_or("pending")
            ),
            format!("CU serial: {}", e.cu_serial.as_deref().unwrap_or("pending")),
            format!("Signed: {signed}"),
        ] {
            p.colored(REGULAR, 7, LEFT, y, &line, GREY);
            y -= 10;
        }
    }
    let footer = if branded {
        format!("{} \u{2013} {number}", doc.organization_name)
    } else {
        number
    };
    number_pages(&mut pages, &footer);
    demo_mark(&mut pages, mark);
    assemble_with(pages, logo.as_ref(), brand.is_some_and(|b| b.watermark))
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_application::ports::invoicing::{Etims, SalesInvoice};
    use medina_domain::finance::invoice::Rounding;
    use medina_domain::finance::money::Money;
    use medina_domain::organization::documents::{DocumentDetails, DocumentDetailsInput};
    use medina_domain::shared::amount::Decimal;
    use medina_domain::shared::ids::*;

    fn sample(style: DocumentStyle, lines: usize, etims: bool) -> InvoiceDocument {
        let date = time::macros::date!(2026 - 12 - 10);
        let m = |s: &str| Money::parse("amount", s).unwrap();
        InvoiceDocument {
            invoice: SalesInvoice {
                id: SalesInvoiceId::new(),
                status: InvoiceStatus::Issued,
                code: Some("INV-2026-00007".into()),
                order_id: SalesOrderId::new(),
                order_number: 42,
                stop_id: None,
                customer_id: CustomerId::new(),
                customer_code: "C-0001".into(),
                customer_name: "Example Pharmacy".into(),
                customer_kra_pin: Some("P051234567X".into()),
                document_style: style,
                site_id: BranchId::new(),
                site_name: "Main warehouse".into(),
                invoice_date: date,
                due_date: date,
                rounding: Rounding::PerLine,
                net: m("320.00"),
                vat: m("51.20"),
                gross: m("371.20"),
                entry_id: None,
                entry_code: None,
                balance_due: Some(m("371.20")),
                etims: Etims::default(),
                created_by: UserId::new(),
                created_at: time::OffsetDateTime::UNIX_EPOCH,
                issued_at: None,
                cancel_reason: None,
                version: 2,
                lines: (0..lines)
                    .map(|n| SalesInvoiceLine {
                        line_no: i16::try_from(n + 1).unwrap(),
                        delivery_id: uuid::Uuid::nil(),
                        order_line_no: 1,
                        sku_id: uuid::Uuid::nil(),
                        product_id: uuid::Uuid::nil(),
                        product_name: "Synthinv 500 mg tablets, a long product name".into(),
                        unit_code: "box".into(),
                        quantity: 1,
                        unit_price: Decimal::from(320),
                        tax_code: "S16".into(),
                        tax_kind: TaxKind::VatStandard,
                        tax_rate: Some(Decimal::from(16)),
                        net: m("320.00"),
                        vat: m("51.20"),
                        gross: m("371.20"),
                        released_at: None,
                    })
                    .collect(),
            },
            organization_name: "Medina Remedies".into(),
            seller_name: Some("Medina Remedies Limited".into()),
            seller_kra_pin: Some("P000111222Z".into()),
            etims_enabled: etims,
            documents: Some(
                DocumentDetails::parse(
                    "",
                    &DocumentDetailsInput {
                        registered_address: "P.O. Box 1, Nairobi".into(),
                        phone: "+254 700 000 000".into(),
                        email: "info@medina.example".into(),
                        ..Default::default()
                    },
                )
                .unwrap(),
            ),
            recipient: None,
            email_link: None,
            whatsapp_link: None,
        }
    }

    #[test]
    fn plain_keeps_the_seller_in_small_print_only() {
        let pdf = render(&sample(DocumentStyle::Plain, 2, true));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("Seller KRA PIN: P000111222Z"));
        assert!(text.contains("Seller: Medina Remedies Limited"));
        assert!(text.contains("eTIMS invoice: pending"));
        assert!(!text.contains("Issued from"), "no contact block");
        assert!(!text.contains("(Medina Remedies)"), "no organization name");
        assert!(!text.contains("Nairobi"), "no address on a plain invoice");
        assert!(
            !text.contains("info@medina.example"),
            "no contacts on a plain invoice"
        );
    }

    const PNG_LOGO: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

    fn with_logo(style: DocumentStyle) -> InvoiceDocument {
        let mut doc = sample(style, 2, false);
        doc.documents = Some(
            DocumentDetails::parse(
                "",
                &DocumentDetailsInput {
                    registered_address: "P.O. Box 1, Nairobi".into(),
                    logo: Some(PNG_LOGO.into()),
                    ..Default::default()
                },
            )
            .unwrap(),
        );
        doc
    }

    #[test]
    fn only_branded_draws_the_logo() {
        let branded = render(&with_logo(DocumentStyle::Branded));
        let text = String::from_utf8_lossy(&branded);
        assert!(text.contains("/Subtype /Image"), "an image XObject");
        assert!(text.contains("/Im1 Do"), "drawn on the page");
        let plain = render(&with_logo(DocumentStyle::Plain));
        let text = String::from_utf8_lossy(&plain);
        assert!(
            !text.contains("/Subtype /Image"),
            "never on a plain invoice"
        );
        assert!(!text.contains("/Im1"));
        let none = render(&sample(DocumentStyle::Branded, 2, false));
        assert!(!String::from_utf8_lossy(&none).contains("/Subtype /Image"));
    }

    fn rg(c: [u8; 3]) -> String {
        let [r, g, b] = crate::pdf_layout::rgb(c);
        let mut content = pdf_writer::Content::new();
        content.set_fill_rgb(r, g, b);
        String::from_utf8_lossy(&content.finish()).trim().to_owned()
    }

    #[test]
    fn demo_mode_marks_every_page() {
        let doc = with_logo(DocumentStyle::Plain);
        let mark = medina_domain::compliance::DEMO_WATERMARK;
        // The en dash is outside ASCII, so the writer stores the string as hex.
        let hex: String = crate::pdf_layout::win_ansi(mark)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        let has = |pdf: &[u8]| String::from_utf8_lossy(pdf).to_uppercase().contains(&hex);
        assert!(has(&render_marked(&doc, Some(mark))), "the mark is drawn");
        assert!(!has(&render(&doc)), "no mark when live");
    }

    #[test]
    fn only_branded_is_coloured_and_watermarked() {
        let mut doc = with_logo(DocumentStyle::Branded);
        let mut details = doc.documents.take().unwrap().to_input();
        details.brand_color = "#3957a6".into();
        doc.documents = Some(DocumentDetails::parse("", &details).unwrap());
        let branded = String::from_utf8_lossy(&render(&doc)).into_owned();
        let brand = rg([0x39, 0x57, 0xa6]);
        assert!(
            branded.matches(&brand).count() >= 3,
            "band, table header, total"
        );
        assert!(branded.contains(&rg(crate::pdf_layout::tint([0x39, 0x57, 0xa6], 9))));
        assert!(branded.contains("/ca 0.06"), "watermark on by default");
        assert_eq!(
            branded.matches("/Im1 Do").count(),
            2,
            "header and watermark"
        );
        assert!(branded.contains("(TAX INVOICE)"));
        doc.invoice.document_style = DocumentStyle::Plain;
        let plain = String::from_utf8_lossy(&render(&doc)).into_owned();
        assert!(
            !plain.contains(&brand),
            "no brand colour on a plain invoice"
        );
        assert!(
            !plain.contains("/ExtGState"),
            "no watermark on a plain invoice"
        );
        assert!(!plain.contains("/ca "));
        assert!(!plain.contains("/Im1"));
    }

    #[test]
    fn a_branded_invoice_without_details_uses_the_default_colour() {
        let mut doc = sample(DocumentStyle::Branded, 2, false);
        doc.documents = None;
        let t = String::from_utf8_lossy(&render(&doc)).into_owned();
        assert!(t.contains(&rg([0x0b, 0x4f, 0xd1])));
        assert!(!t.contains("/ExtGState"), "no logo, no watermark");
    }

    #[test]
    fn branded_has_the_contact_block_and_pages() {
        let pdf = render(&sample(DocumentStyle::Branded, 40, false));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("Issued from Main warehouse"));
        assert!(text.contains("P.O. Box 1, Nairobi"));
        assert!(text.contains("info@medina.example"));
        assert!(text.contains("Seller KRA PIN: P000111222Z"));
        assert!(!text.contains("eTIMS"));
        assert!(text.contains("Page 2 of 2"));
        if let Ok(path) = std::env::var("INVOICE_PDF_OUT") {
            std::fs::write(path, &pdf).expect("write the sample");
        }
    }
}
