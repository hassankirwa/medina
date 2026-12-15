//! A purchase order as a PDF for the supplier (plan purchase-order-documents B.1), on the
//! shared layout (`pdf_layout`): the organization's logo (when its document details have one),
//! name, address, contacts and KRA PIN; the title, number and dates; the supplier and where to
//! deliver; the lines with the table header repeated on every page; the total of the priced
//! lines excluding VAT; notes; who approved it; page numbers.
//!
//! Amounts are formatted from exact decimals; no arithmetic happens here.

use medina_application::purchase_order_documents::{DocumentLine, PurchaseOrderDocument};
use medina_domain::shared::amount::Decimal;

use crate::pdf_image::Image;
use crate::pdf_layout::{
    BOLD, HEIGHT, LEFT, Page, REGULAR, RIGHT, assemble_with, fit, grouped, number_pages, width,
};

/// The logo's box, in points.
const LOGO_BOX: i16 = 56;
const ROWS_FIRST: usize = 28;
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

fn table_head(p: &mut Page, y: i16) {
    p.text(BOLD, 9, NO, y, "#");
    p.text(BOLD, 9, ITEM, y, "Item");
    p.text(BOLD, 9, CODE, y, "Supplier code");
    p.text(BOLD, 9, UNIT, y, "Unit");
    p.right(BOLD, 9, QTY, y, "Qty");
    p.right(BOLD, 9, PRICE, y, "Unit price");
    p.right(BOLD, 9, RIGHT, y, "Line total");
    p.rule(y - 6, 0.5);
}

fn row(p: &mut Page, y: i16, l: &DocumentLine) {
    p.text(REGULAR, 9, NO, y, &l.line_no.to_string());
    p.text(REGULAR, 9, ITEM, y, &fit(&l.sku_label, 9, CODE - ITEM - 8));
    if let Some(code) = &l.supplier_item_code {
        p.text(REGULAR, 9, CODE, y, &fit(code, 9, UNIT - CODE - 8));
    }
    p.text(REGULAR, 9, UNIT, y, &fit(&l.unit_code, 9, QTY - UNIT - 30));
    p.right(REGULAR, 9, QTY, y, &l.quantity.to_string());
    let price = l.unit_price.map_or_else(|| NO_PRICE.to_owned(), money);
    p.right(REGULAR, 9, PRICE, y, &price);
    let total = l.line_total.map_or_else(|| NO_PRICE.to_owned(), money);
    p.right(REGULAR, 9, RIGHT, y, &total);
}

/// Splits `text` into lines of at most `max` points, at spaces and line breaks; at most
/// `limit` lines, the last ending in "…" when cut.
fn wrap(text: &str, size: i16, max: i16, limit: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for para in text.lines() {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let next = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if width(&next, size) > max && !line.is_empty() {
                lines.push(std::mem::replace(&mut line, word.to_owned()));
            } else {
                line = next;
            }
        }
        lines.push(line);
    }
    if lines.len() > limit {
        lines.truncate(limit);
        if let Some(last) = lines.last_mut() {
            *last = fit(&format!("{last} \u{2026}"), size, max);
        }
    }
    lines.into_iter().map(|l| fit(&l, size, max)).collect()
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
    let o = &doc.order;
    let details = doc.documents.as_ref();
    let logo = details
        .and_then(|d| d.logo.as_ref())
        .and_then(|l| l.decoded())
        .and_then(|bytes| Image::from_bytes(&bytes));
    let mut pages = vec![Page::new()];
    let p = pages.last_mut().expect("a first page");
    let top = HEIGHT - 60;

    // The organization, beside its logo.
    let mut org_x = LEFT;
    if let Some(img) = &logo {
        let (w, h) = img.fit(LOGO_BOX, LOGO_BOX);
        p.image(LEFT, top + 12 - h, w, h);
        org_x = LEFT + LOGO_BOX + 12;
    }
    let org_max = 300 - org_x;
    let mut y = top;
    p.text(
        BOLD,
        14,
        org_x,
        y,
        &fit(&doc.organization_name, 14, org_max),
    );
    y -= 15;
    let mut org_lines: Vec<String> = Vec::new();
    if let Some(name) = doc
        .registered_name
        .as_ref()
        .filter(|n| **n != doc.organization_name)
    {
        org_lines.push(name.clone());
    }
    if let Some(address) = details.and_then(|d| d.registered_address.clone()) {
        org_lines.push(address);
    }
    if let Some(phone) = details.and_then(|d| d.phone.clone()) {
        org_lines.push(format!("Tel {phone}"));
    }
    if let Some(email) = details.and_then(|d| d.email.clone()) {
        org_lines.push(email);
    }
    if let Some(site) = details.and_then(|d| d.website.clone()) {
        org_lines.push(site);
    }
    if let Some(pin) = &doc.kra_pin {
        org_lines.push(format!("KRA PIN {pin}"));
    }
    for l in &org_lines {
        p.text(REGULAR, 9, org_x, y, &fit(l, 9, org_max));
        y -= 11;
    }
    let org_bottom = y.min(top - LOGO_BOX);

    // The title and the facts, on the right.
    p.right(BOLD, 18, RIGHT, top, "PURCHASE ORDER");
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
    y = org_bottom.min(top - 60) - 8;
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
    let mut deliver = vec![doc.deliver_to.clone(), doc.organization_name.clone()];
    deliver.extend(details.and_then(|d| d.registered_address.clone()));
    deliver.extend(
        details
            .and_then(|d| d.phone.as_ref())
            .map(|p| format!("Tel {p}")),
    );
    let half = (RIGHT - LEFT) / 2;
    let below_supplier = block(p, LEFT, y, half - 12, "SUPPLIER", &supplier);
    let below_deliver = block(p, LEFT + half, y, half, "DELIVER TO", &deliver);
    y = below_supplier.min(below_deliver) - 14;

    table_head(p, y);
    y -= ROW + 2;
    let mut left_on_page = ROWS_FIRST;
    for l in &doc.lines {
        if left_on_page == 0 {
            pages.push(Page::new());
            y = top;
            let p = pages.last_mut().expect("a new page");
            p.text(REGULAR, 9, LEFT, y, &format!("{} (continued)", doc.number));
            y -= 26;
            table_head(p, y);
            y -= ROW + 2;
            left_on_page = ROWS_MORE;
        }
        row(pages.last_mut().expect("a page"), y, l);
        y -= ROW;
        left_on_page -= 1;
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
        y = top;
    }
    let p = pages.last_mut().expect("a page");
    p.rule(y + ROW - 6, 0.8);
    y -= 4;
    let total = doc
        .total
        .map_or_else(|| NO_PRICE.to_owned(), |t| format!("KES {}", money(t)));
    p.text(BOLD, 10, PRICE - 110, y, "Total (excl. VAT)");
    p.right(BOLD, 10, RIGHT, y, &total);
    y -= 14;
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
    assemble_with(pages, logo.as_ref())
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
            "(info@medina.example)",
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

    #[test]
    fn two_hundred_lines_span_pages_with_the_header_repeated() {
        let pdf = render(&sample(200, true));
        if let Ok(path) = std::env::var("PO_PDF_OUT") {
            std::fs::write(path, &pdf).expect("write the sample");
        }
        let t = text(&pdf);
        // 28 on the first page, 40 on each next one: 6 pages.
        assert!(t.contains("(Page 6 of 6)"));
        assert!(!t.contains("Page 7 of"));
        assert_eq!(t.matches("(Supplier code) Tj").count(), 6);
        assert_eq!(t.matches("(PO-00012 (continued))").count(), 5);
        assert!(t.contains("(200) Tj"));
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
