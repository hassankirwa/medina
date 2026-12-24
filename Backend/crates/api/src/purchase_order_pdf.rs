//! A purchase order as a PDF for the supplier (plan purchase-order-documents B.1, E.2), on the
//! shared branded layout (`pdf_layout`): the band in the brand colour with the logo (when the
//! document details have one), name, address and contacts; the registered name and KRA PIN;
//! the title, number and dates; the supplier and where to deliver; the lines with the table
//! header repeated on every page and striped rows; the total of the priced lines excluding VAT
//! on a band; notes; who approved it; page numbers; the faint logo watermark when it is on.
//!
//! Amounts are formatted from exact decimals; no arithmetic happens here.

use medina_application::purchase_order_documents::{DocumentLine, PurchaseOrderDocument};
use medina_domain::shared::amount::Decimal;

use crate::pdf_image::Image;
use crate::pdf_layout::{
    BOLD, Brand, HEIGHT, LEFT, Page, REGULAR, RIGHT, assemble_with, branded_header, demo_mark, fit,
    grouped, number_pages, wrap,
};

const ROWS_FIRST: usize = 26;
const ROWS_MORE: usize = 40;
const ROW: i16 = 16;
const GREY: [f32; 3] = [0.35, 0.35, 0.35];
/// No agreed price.
const NO_PRICE: &str = "\u{2014}";

/// Columns: line number and item left; supplier code and unit left; quantity, unit price and
/// line total right-aligned on these edges.
const NO: i16 = LEFT;
const ITEM: i16 = LEFT + 22;
const CODE: i16 = 262;
const UNIT: i16 = 338;
const QTY: i16 = 412;
const PRICE: i16 = 474;

fn money(v: Decimal) -> String {
    grouped(&format!("{v:.2}"))
}

/// The header row on a band of the brand colour.
fn table_head(p: &mut Page, brand: &Brand, y: i16) {
    brand.row_band(p, LEFT, y, ROW + 2);
    p.text(BOLD, 9, NO, y, "#");
    p.text(BOLD, 9, ITEM, y, "Item");
    p.text(BOLD, 9, CODE, y, "Supplier code");
    p.text(BOLD, 9, UNIT, y, "Unit");
    p.right(BOLD, 9, QTY, y, "Qty");
    p.right(BOLD, 9, PRICE, y, "Unit price");
    p.right(BOLD, 9, RIGHT, y, "Line total");
    p.ink_black();
}

/// A long item name goes onto a second line, 10 points under the first.
const ITEM_LINE: i16 = 10;

/// The item's name in the Item column: one line, or two when it is long (the second cut
/// with "…" if it still does not fit).
fn item_lines(l: &DocumentLine) -> Vec<String> {
    wrap(&l.sku_label, 9, CODE - ITEM - 8, 2)
        .into_iter()
        .map(|line| fit(&line, 9, CODE - ITEM - 8))
        .collect()
}

/// Draws the line with its baseline at `y`; returns the row's height.
fn row(p: &mut Page, brand: &Brand, y: i16, l: &DocumentLine) -> i16 {
    let item = item_lines(l);
    let extra = if item.len() > 1 { ITEM_LINE } else { 0 };
    // Every other row on a light tint, from the second.
    if l.line_no % 2 == 0 {
        brand.stripe_row(p, y - extra, ROW + extra);
    }
    p.text(REGULAR, 9, NO, y, &l.line_no.to_string());
    let mut item_y = y;
    for line in &item {
        p.text(REGULAR, 9, ITEM, item_y, line);
        item_y -= ITEM_LINE;
    }
    if let Some(code) = &l.supplier_item_code {
        p.text(REGULAR, 9, CODE, y, &fit(code, 9, UNIT - CODE - 8));
    }
    p.text(REGULAR, 9, UNIT, y, &fit(&l.unit_code, 9, QTY - UNIT - 30));
    p.right(REGULAR, 9, QTY, y, &l.quantity.to_string());
    let price = l.unit_price.map_or_else(|| NO_PRICE.to_owned(), money);
    p.right(REGULAR, 9, PRICE, y, &price);
    let total = l.line_total.map_or_else(|| NO_PRICE.to_owned(), money);
    p.right(REGULAR, 9, RIGHT, y, &total);
    ROW + extra
}

/// Up to `lines` in a block at `x`, the first bold; returns the y below it.
fn block(p: &mut Page, x: i16, mut y: i16, max: i16, title: &str, lines: &[String]) -> i16 {
    p.colored(BOLD, 8, x, y, title, GREY);
    y -= 13;
    for (i, l) in lines.iter().enumerate() {
        let font = if i == 0 { BOLD } else { REGULAR };
        p.text(font, 9, x, y, &fit(l, 9, max));
        y -= 12;
    }
    y
}

/// The order for the supplier.
pub fn render(doc: &PurchaseOrderDocument) -> Vec<u8> {
    render_marked(doc, None)
}

/// [`render`], with the demo mark on every page when `mark` is set.
pub fn render_marked(doc: &PurchaseOrderDocument, mark: Option<&str>) -> Vec<u8> {
    let o = &doc.order;
    let details = doc.documents.as_ref();
    let brand = Brand::of(details);
    let logo = details
        .and_then(|d| d.logo.as_ref())
        .and_then(|l| l.decoded())
        .and_then(|bytes| Image::from_bytes(&bytes));
    let mut pages = vec![Page::new()];
    let p = pages.last_mut().expect("a first page");

    // The band: logo, name, address and contacts.
    let band_lines: Vec<String> = [
        details.and_then(|d| d.registered_address.clone()),
        details.and_then(|d| d.contact_line()),
    ]
    .into_iter()
    .flatten()
    .collect();
    let below_band = branded_header(
        p,
        &brand,
        logo.as_ref(),
        &doc.organization_name,
        &band_lines,
    );
    let top = below_band - 30;
    let continued_top = HEIGHT - 60;

    // The registered name and KRA PIN on the left; the title and facts on the right.
    let mut y = top;
    let mut org_lines: Vec<String> = Vec::new();
    if let Some(name) = doc
        .registered_name
        .as_ref()
        .filter(|n| **n != doc.organization_name)
    {
        org_lines.push(name.clone());
    }
    if let Some(pin) = &doc.kra_pin {
        org_lines.push(format!("KRA PIN {pin}"));
    }
    for (i, l) in org_lines.iter().enumerate() {
        let font = if i == 0 { BOLD } else { REGULAR };
        p.text(font, 9, LEFT, y, &fit(l, 9, 260));
        y -= 12;
    }
    p.ink(brand.title());
    p.right(BOLD, 18, RIGHT, top, "PURCHASE ORDER");
    p.ink_black();
    p.right(BOLD, 12, RIGHT, top - 20, &doc.number);
    let approved = o
        .approved_at
        .map_or_else(|| "-".to_owned(), |t| t.date().to_string());
    let expected = o
        .expected_on
        .map_or_else(|| "as agreed".to_owned(), |d| d.to_string());
    p.right(
        REGULAR,
        9,
        RIGHT,
        top - 36,
        &format!("Date approved: {approved}"),
    );
    p.right(
        REGULAR,
        9,
        RIGHT,
        top - 48,
        &format!("Expected delivery: {expected}"),
    );
    y = y.min(top - 60) - 8;
    p.rule(y, 0.8);
    y -= 20;

    // The supplier and where to deliver.
    let mut supplier = vec![
        doc.supplier_name.clone(),
        format!("Supplier code {}", doc.supplier_code),
    ];
    supplier.extend(doc.supplier_address.clone());
    supplier.extend(doc.supplier_phone.as_ref().map(|p| format!("Tel {p}")));
    supplier.extend(doc.supplier_email.clone());
    let half = (RIGHT - LEFT) / 2;
    let mut deliver = vec![doc.deliver_to.clone(), doc.organization_name.clone()];
    if let Some(address) = details.and_then(|d| d.registered_address.as_deref()) {
        deliver.extend(wrap(address, 9, half, 2));
    }
    deliver.extend(
        details
            .and_then(|d| d.phone.as_ref())
            .map(|p| format!("Tel {p}")),
    );
    let below_supplier = block(p, LEFT, y, half - 12, "SUPPLIER", &supplier);
    let below_deliver = block(p, LEFT + half, y, half, "DELIVER TO", &deliver);
    y = below_supplier.min(below_deliver) - 14;

    table_head(p, &brand, y);
    y -= ROW + 2;
    // Room on the page, in points: a two-line row takes more of it than a one-line row.
    let rows = |n: usize| i16::try_from(n).unwrap_or(i16::MAX).saturating_mul(ROW);
    let mut left_on_page = rows(ROWS_FIRST);
    for l in &doc.lines {
        let needed = if item_lines(l).len() > 1 {
            ROW + ITEM_LINE
        } else {
            ROW
        };
        if left_on_page < needed {
            pages.push(Page::new());
            y = continued_top;
            let p = pages.last_mut().expect("a new page");
            p.text(REGULAR, 9, LEFT, y, &format!("{} (continued)", doc.number));
            y -= 26;
            table_head(p, &brand, y);
            y -= ROW + 2;
            left_on_page = rows(ROWS_MORE);
        }
        let height = row(pages.last_mut().expect("a page"), &brand, y, l);
        y -= height;
        left_on_page -= height;
    }

    // The total, notes and approval, together on one page.
    let notes = o
        .notes
        .as_deref()
        .map(|n| wrap(n, 9, RIGHT - LEFT, 14))
        .unwrap_or_default();
    let notes_height = if notes.is_empty() {
        0
    } else {
        i16::try_from(notes.len()).unwrap_or(14) * 11 + 24
    };
    if y - (70 + notes_height) < 60 {
        pages.push(Page::new());
        y = continued_top;
    }
    let p = pages.last_mut().expect("a page");
    y -= 6;
    let total = doc
        .total
        .map_or_else(|| NO_PRICE.to_owned(), |t| format!("KES {}", money(t)));
    brand.row_band(p, PRICE - 110, y, ROW + 2);
    p.text(BOLD, 10, PRICE - 110, y, "Total (excl. VAT)");
    p.right(BOLD, 10, RIGHT, y, &total);
    p.ink_black();
    y -= 18;
    if doc.unpriced_lines > 0 {
        let note = match doc.unpriced_lines {
            1 => "1 line has no agreed price and is not in the total".to_owned(),
            n => format!("{n} lines have no agreed price and are not in the total"),
        };
        p.colored(REGULAR, 8, PRICE - 110, y, &note, GREY);
        y -= 12;
    }
    y -= 14;
    if !notes.is_empty() {
        p.colored(BOLD, 8, LEFT, y, "NOTES", GREY);
        y -= 13;
        for l in &notes {
            p.text(REGULAR, 9, LEFT, y, l);
            y -= 11;
        }
        y -= 13;
    }
    let approved_by = match (&doc.approved_by_name, o.approved_at) {
        (Some(name), Some(at)) => format!("Approved by {name} on {}", at.date()),
        (Some(name), None) => format!("Approved by {name}"),
        _ => "Approved".to_owned(),
    };
    p.text(REGULAR, 9, LEFT, y, &approved_by);
    let footer = format!("{} \u{2013} {}", doc.organization_name, doc.number);
    number_pages(&mut pages, &footer);
    demo_mark(&mut pages, mark);
    assemble_with(pages, logo.as_ref(), brand.watermark)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use medina_application::ports::names::Names;
    use medina_application::ports::procurement::{
        OrderDocumentFacts, PurchaseOrder, PurchaseOrderLine, Supplier,
    };
    use medina_application::purchase_order_documents::assemble;
    use medina_domain::organization::documents::{DocumentDetails, DocumentDetailsInput};
    use medina_domain::procurement::Contact;
    use medina_domain::procurement::order::PurchaseOrderStatus;
    use medina_domain::shared::ids::*;

    use super::*;

    const PNG_LOGO: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

    fn sample(lines: usize, logo: bool) -> PurchaseOrderDocument {
        sample_with(lines, logo, true)
    }

    fn sample_with(lines: usize, logo: bool, watermark: bool) -> PurchaseOrderDocument {
        let now = time::macros::datetime!(2026-12-14 09:30 UTC);
        let approver = UserId::new();
        let order = PurchaseOrder {
            id: PurchaseOrderId::new(),
            number: 12,
            supplier_id: SupplierId::new(),
            branch_id: BranchId::new(),
            status: PurchaseOrderStatus::Approved,
            expected_on: Some(time::macros::date!(2026 - 12 - 31)),
            notes: Some("Deliver to the back door before noon.".into()),
            lines: (0..lines)
                .map(|n| PurchaseOrderLine {
                    line_no: i16::try_from(n + 1).unwrap(),
                    sku_id: SkuId::new(),
                    supplier_item_id: SupplierItemId::new(),
                    sku_uom_id: SkuUomId::new(),
                    unit_code: "box".into(),
                    conversion_version: 1,
                    numerator: 10,
                    denominator: 1,
                    quantity: 3,
                    base_quantity: 30,
                    // Every third line has no agreed price.
                    unit_price: (n % 3 != 2).then(|| Decimal::from(1250)),
                    received_quantity: 0,
                    bonus_quantity: 0,
                })
                .collect(),
            created_by: approver,
            created_at: now,
            updated_by: approver,
            updated_at: now,
            submitted_by: Some(approver),
            submitted_at: Some(now),
            approved_by: Some(approver),
            approved_at: Some(now),
            return_comment: None,
            issue_method: None,
            issue_reference: None,
            issued_by: None,
            issued_at: None,
            ended_by: None,
            ended_at: None,
            end_reason: None,
            version: 3,
        };
        let supplier = Supplier {
            id: order.supplier_id,
            code: "SYN-SUP-01".into(),
            name: "Synthetic Supplies Ltd".into(),
            payment_terms_days: Some(30),
            blocked: false,
            blocked_reason: None,
            synthetic: true,
            active: true,
            contacts: vec![Contact {
                name: "Orders Desk".into(),
                role: None,
                phone: Some("+254 700 000 001".into()),
                email: Some("orders@synthetic.example".into()),
            }],
            version: 1,
            created_at: now,
            updated_at: now,
        };
        let mut names = Names::default();
        names.users.insert(approver, "Head Main".into());
        for (n, l) in order.lines.iter().enumerate() {
            names.skus.insert(
                l.sku_id,
                medina_application::ports::names::SkuName {
                    stock_code: medina_domain::catalogue::naming::StockCode::from_sequence(
                        u64::try_from(n + 1).unwrap(),
                    )
                    .unwrap(),
                    display_label: format!("Synthamox 500 mg capsule {}", n + 1),
                },
            );
        }
        let codes = BTreeMap::from([(1, "AMX-500".into())]);
        let documents = DocumentDetails::parse(
            "",
            &DocumentDetailsInput {
                registered_address: "P.O. Box 1, Nairobi".into(),
                phone: "+254 700 000 000".into(),
                email: "info@medina.example".into(),
                logo: logo.then(|| PNG_LOGO.into()),
                brand_color: "#3957a6".into(),
                watermark,
                ..Default::default()
            },
        )
        .unwrap();
        let tax = medina_domain::finance::settings::TaxSettings {
            codes: vec![],
            kra_pin: Some("P000111222Z".into()),
            registered_name: Some("Medina Remedies Limited".into()),
        };
        assemble(
            order,
            &supplier,
            OrderDocumentFacts {
                organization_name: "Medina Remedies".into(),
                supplier_item_codes: codes,
            },
            &names,
            "Main warehouse".into(),
            Some(tax),
            Some(documents),
        )
    }

    fn text(pdf: &[u8]) -> String {
        String::from_utf8_lossy(pdf).into_owned()
    }

    #[test]
    fn has_the_order_supplier_and_totals() {
        let pdf = render(&sample(3, false));
        assert!(pdf.starts_with(b"%PDF"));
        let t = text(&pdf);
        for want in [
            "(PURCHASE ORDER)",
            "(PO-00012)",
            "(Date approved: 2026-12-14)",
            "(Expected delivery: 2026-12-31)",
            "(Medina Remedies)",
            "(P.O. Box 1, Nairobi)",
            "(Tel +254 700 000 000)",
            "(+254 700 000 000 | info@medina.example)",
            "(KRA PIN P000111222Z)",
            "(SUPPLIER)",
            "(Synthetic Supplies Ltd)",
            "(Supplier code SYN-SUP-01)",
            "(orders@synthetic.example)",
            "(DELIVER TO)",
            "(Main warehouse)",
            "(AMX-500)",
            "(1,250.00)",
            "(3,750.00)",
            "(Total (excl. VAT))",
            "(KES 7,500.00)",
            "(1 line has no agreed price and is not in the total)",
            "(Deliver to the back door before noon.)",
            "(Approved by Head Main on 2026-12-14)",
            "(Page 1 of 1)",
        ] {
            assert!(t.contains(want), "missing {want}");
        }
        // The dash for a line without a price, in WinAnsi (written as hex).
        assert!(t.contains("<97> Tj"));
        assert!(t.contains("(Synthamox 500 mg capsule 1)"));
    }

    #[test]
    fn draws_the_logo_only_when_there_is_one() {
        let with = text(&render(&sample(2, true)));
        assert!(with.contains("/Subtype /Image"), "an image XObject");
        assert!(with.contains("/Im1 Do"), "drawn on the page");
        let without = text(&render(&sample(2, false)));
        assert!(!without.contains("/Subtype /Image"));
        assert!(!without.contains("/Im1"));
    }

    /// The operator that sets `c` as the fill colour, as the writer prints it.
    fn rg(c: [u8; 3]) -> String {
        let [r, g, b] = crate::pdf_layout::rgb(c);
        let mut content = pdf_writer::Content::new();
        content.set_fill_rgb(r, g, b);
        String::from_utf8_lossy(&content.finish()).trim().to_owned()
    }

    #[test]
    fn is_drawn_in_the_brand_colour_with_tinted_stripes() {
        let t = text(&render(&sample(3, true)));
        let brand = rg([0x39, 0x57, 0xa6]);
        // The band, the table header and the total band.
        assert!(t.matches(&brand).count() >= 3, "{brand}");
        let stripe = rg(crate::pdf_layout::tint([0x39, 0x57, 0xa6], 9));
        assert_eq!(t.matches(&stripe).count(), 1, "line 2 of 3 is striped");
        // White text on the band.
        assert!(t.contains(&rg([255, 255, 255])));
    }

    #[test]
    fn watermarks_every_page_with_the_logo_at_six_per_cent() {
        let t = text(&render(&sample(60, true)));
        assert!(t.contains("/ExtGState"), "a graphics state resource");
        assert!(t.contains("/ca 0.06"), "fill opacity");
        assert!(t.contains("/CA 0.06"), "stroke opacity");
        // Two pages: the header logo once, the watermark on each page.
        assert!(t.contains("(Page 2 of 2)"));
        assert_eq!(t.matches("/GS1 gs").count(), 2);
        assert_eq!(t.matches("/Im1 Do").count(), 3);
        // One image object, used by both.
        assert_eq!(t.matches("/Subtype /Image").count(), 1);
        // Off: the logo only.
        let off = text(&render(&sample_with(3, true, false)));
        assert!(!off.contains("/ExtGState"));
        assert!(!off.contains("/ca "));
        assert_eq!(off.matches("/Im1 Do").count(), 1);
        // On but no logo: nothing to watermark with.
        let no_logo = text(&render(&sample_with(3, false, true)));
        assert!(!no_logo.contains("/ExtGState"));
        assert!(!no_logo.contains("/ca "));
    }

    #[test]
    fn two_hundred_lines_span_pages_with_the_header_repeated() {
        let pdf = render(&sample(200, true));
        if let Ok(path) = std::env::var("PO_PDF_OUT") {
            std::fs::write(path, &pdf).expect("write the sample");
        }
        let t = text(&pdf);
        // 26 on the first page, 40 on each next one: 6 pages.
        assert!(t.contains("(Page 6 of 6)"));
        assert!(!t.contains("Page 7 of"));
        assert_eq!(t.matches("(Supplier code) Tj").count(), 6);
        assert_eq!(t.matches("(PO-00012 (continued))").count(), 5);
        assert!(t.contains("(200) Tj"));
    }

    #[test]
    fn a_long_address_wraps_in_the_band_and_deliver_to() {
        let mut doc = sample(2, true);
        let mut input = doc.documents.take().unwrap().to_input();
        input.registered_address = "Medina Remedies Limited, Enterprise Road, Industrial Area, \
                                    P.O. Box 00000-00100, Nairobi, Kenya"
            .into();
        doc.documents = Some(DocumentDetails::parse("", &input).unwrap());
        let t = text(&render(&doc));
        // Cut at a space, never with an ellipsis: the band once, Deliver to once.
        assert_eq!(t.matches("Kenya) Tj").count(), 2, "{t}");
        assert!(!t.contains("<85> Tj"), "nothing cut short");
    }

    #[test]
    fn a_long_item_name_takes_a_second_line() {
        let mut doc = sample(60, true);
        let name = "Paracetamol 500 mg film-coated tablets, blister pack of one hundred (dev)";
        doc.lines[0].sku_label = name.into();
        let t = text(&render(&doc));
        // Whole, over two lines, cut at a space.
        assert!(!t.contains(&format!("({name}) Tj")));
        assert!(t.contains("(Paracetamol 500 mg film-coated"), "{t}");
        assert!(
            t.contains("hundred \\(dev\\)) Tj") || t.contains("hundred (dev)) Tj"),
            "{t}"
        );
        assert!(!t.contains("<85> Tj"), "nothing cut short");
        // The taller row still leaves the 60 lines on two pages.
        assert!(t.contains("(Page 2 of 2)"));

        // Twenty-six two-line rows no longer fit the first page.
        let mut doc = sample(26, true);
        for l in &mut doc.lines {
            l.sku_label = name.into();
        }
        assert!(text(&render(&doc)).contains("(Page 2 of 2)"));
    }

    #[test]
    fn wraps_notes_at_spaces() {
        let lines = wrap("one two three four five six", 9, 60, 10);
        assert!(lines.len() > 1);
        assert_eq!(lines.join(" "), "one two three four five six");
        let cut = wrap(&"word ".repeat(400), 9, 100, 3);
        assert_eq!(cut.len(), 3);
        assert!(cut[2].ends_with('\u{2026}'));
    }
}
