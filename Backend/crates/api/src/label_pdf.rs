//! Printed labels and signs (warehouse plan section 7, "Labels Medina prints"; Phase 2):
//!
//! - bin labels: Code 128 of the bin code with the code in large text and the site's town, 14
//!   to an A4 sheet of 99 × 38 mm stickers;
//! - aisle signs: one A4 page per aisle, the aisle letter very large, its bays below (no
//!   barcode: an aisle is not a place stock can be);
//! - zone signs: one A4 page, GS1 DataMatrix of `(414)GLN(254)zone`;
//! - ship-to and SSCC labels: GS1-128 with the town in large letters.
//!
//! In demo mode every label and sign carries the demo mark (plan 9.5).

use medina_application::ports::bins::{Bin, BinSite};
use medina_domain::bins::{BinCode, ZoneType, aisles};

use crate::barcode::{QUIET, code128_widths, gs1_datamatrix};
use crate::pdf_layout::{BOLD, HEIGHT, Page, REGULAR, WIDTH, assemble, demo_mark, width};

const COLS: i16 = 2;
const ROWS: i16 = 7;
const LABEL_W: i16 = 281;
const LABEL_H: i16 = 108;
const PAD: i16 = 10;
const RED: [f32; 3] = [0.75, 0.1, 0.1];

/// The town printed in large letters: the site's, else the branch's name.
fn town(site: &BinSite) -> String {
    site.town
        .clone()
        .unwrap_or_else(|| site.branch_name.clone())
        .to_uppercase()
}

fn centered(p: &mut Page, font: &[u8], size: i16, y: i16, text: &str) {
    p.text(font, size, (WIDTH - width(text, size)) / 2, y, text);
}

/// Bars for `widths` (modules) inside a box `x`, `y`, `w`, `h` in points, centred, with the
/// widest module that fits up to `max_module` tenths. Refuses a box too narrow to scan.
fn bars(
    widths: &[u8],
    x: i16,
    y: i16,
    w: i16,
    h: i16,
    max_module: i16,
) -> Result<Vec<[i16; 4]>, String> {
    let modules: i16 = widths.iter().map(|m| i16::from(*m)).sum::<i16>() + 2 * QUIET as i16;
    let module = (w * 10 / modules).min(max_module);
    // Below 0.6 pt most handheld scanners cannot tell the bars apart.
    if module < 6 {
        return Err("too long to print as a barcode at this size".into());
    }
    let mut at = x * 10 + (w * 10 - modules * module) / 2 + QUIET as i16 * module;
    let mut out = Vec::new();
    for (i, m) in widths.iter().enumerate() {
        let span = i16::from(*m) * module;
        if i % 2 == 0 {
            out.push([at, y * 10, span, h * 10]);
        }
        at += span;
    }
    Ok(out)
}

/// Bin labels, 14 to an A4 sheet, in the order given.
pub fn bin_labels(site: &BinSite, bins: &[Bin], mark: Option<&str>) -> Result<Vec<u8>, String> {
    let town = town(site);
    let mut pages = Vec::new();
    for sheet in bins.chunks((COLS * ROWS) as usize) {
        let mut p = Page::new();
        let left = (WIDTH - COLS * LABEL_W) / 2;
        let top = HEIGHT - (HEIGHT - ROWS * LABEL_H) / 2;
        for (i, b) in sheet.iter().enumerate() {
            let i = i as i16;
            let x = left + (i % COLS) * LABEL_W;
            let y = top - (i / COLS + 1) * LABEL_H;
            p.text(BOLD, 18, x + PAD, y + LABEL_H - 26, &b.code);
            p.text(BOLD, 11, x + PAD, y + LABEL_H - 42, &town);
            let what = b.zone_type.label();
            p.text(
                REGULAR,
                8,
                x + LABEL_W - PAD - width(what, 8),
                y + LABEL_H - 42,
                what,
            );
            let widths = code128_widths(&b.code, false)?;
            p.boxes_tenths(&bars(&widths, x + PAD, y + 16, LABEL_W - 2 * PAD, 38, 15)?);
            if let Some(m) = mark {
                p.colored(BOLD, 7, x + PAD, y + 6, m, RED);
            }
        }
        pages.push(p);
    }
    demo_mark(&mut pages, mark);
    Ok(assemble(pages))
}

/// One sign per aisle of `bins`: the aisle letter, its code, zone and bays.
pub fn aisle_signs(site: &BinSite, bins: &[Bin], mark: Option<&str>) -> Vec<u8> {
    let town = town(site);
    let codes: Vec<BinCode> = bins
        .iter()
        .filter_map(|b| BinCode::parse(&b.code).ok())
        .collect();
    let zone_type = |aisle_code: &str| {
        bins.iter()
            .find(|b| b.code.starts_with(aisle_code))
            .map_or(ZoneType::Unsorted, |b| b.zone_type)
    };
    let mut pages = Vec::new();
    for (aisle_code, first, last) in aisles(&codes) {
        let mut p = Page::new();
        let letter = aisle_code.rsplit('-').next().unwrap_or("").to_owned();
        centered(&mut p, BOLD, 36, 760, zone_type(&aisle_code).label());
        centered(&mut p, BOLD, 320, 430, &letter);
        centered(&mut p, BOLD, 40, 330, &aisle_code);
        centered(
            &mut p,
            REGULAR,
            28,
            280,
            &format!("Bays {first:02} to {last:02}"),
        );
        centered(&mut p, BOLD, 24, 220, &town);
        p.text(
            REGULAR,
            11,
            50,
            120,
            "Odd bays on the left, even on the right, from the main walkway.",
        );
        if let Some(m) = mark {
            centered(&mut p, BOLD, 18, 80, m);
        }
        pages.push(p);
    }
    demo_mark(&mut pages, mark);
    assemble(pages)
}

/// A zone sign: the zone's name and code, the town, and a GS1 DataMatrix of the element
/// string as issued (`raw` with group separators, `human` with brackets).
pub fn zone_sign(
    site: &BinSite,
    zone: &str,
    zone_type: Option<ZoneType>,
    raw: &str,
    human: &str,
    mark: Option<&str>,
) -> Result<Vec<u8>, String> {
    let (cells, w, h) = gs1_datamatrix(raw)?;
    let mut p = Page::new();
    if let Some(t) = zone_type {
        centered(&mut p, BOLD, 40, 760, &t.label().to_uppercase());
    }
    centered(&mut p, BOLD, 64, 680, zone);
    centered(&mut p, BOLD, 28, 630, &town(site));
    // The largest square cells that fit 280 pt, in tenths, with a quiet zone of one cell.
    let side = i16::try_from(w.max(h)).map_err(|_| "symbol too large".to_owned())? + 2;
    let cell = (2800 / side).min(140);
    let left = (WIDTH * 10 - side * cell) / 2 + cell;
    let top = 5900 - cell;
    let boxes: Vec<[i16; 4]> = cells
        .into_iter()
        .filter_map(|(x, y)| Some((i16::try_from(x).ok()?, i16::try_from(y).ok()?)))
        .map(|(x, y)| [left + x * cell, top - (y + 1) * cell, cell, cell])
        .collect();
    p.boxes_tenths(&boxes);
    let below = (top - side * cell) / 10 - 30;
    centered(&mut p, REGULAR, 14, below, human);
    if let Some(m) = mark {
        centered(&mut p, BOLD, 18, 80, m);
    }
    let mut pages = vec![p];
    demo_mark(&mut pages, mark);
    Ok(assemble(pages))
}

/// A GS1-128 label (ship-to or SSCC) at the top of an A4 page.
pub fn gs1_128_label(
    title: &str,
    town: &str,
    raw: &str,
    human: &str,
    mark: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut p = Page::new();
    p.text(BOLD, 14, 50, 780, title);
    p.text(BOLD, 40, 50, 730, &town.to_uppercase());
    // GS1-128 X-dimension: at least 0.495 mm (1.4 pt); use up to 2 pt.
    let widths = code128_widths(raw, true)?;
    p.boxes_tenths(&bars(&widths, 50, 600, WIDTH - 100, 90, 20)?);
    centered(&mut p, REGULAR, 14, 575, human);
    if let Some(m) = mark {
        p.colored(BOLD, 14, 50, 540, m, RED);
    }
    let mut pages = vec![p];
    demo_mark(&mut pages, mark);
    Ok(assemble(pages))
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::organization::BranchKind;
    use medina_domain::shared::ids::{BranchId, LocationId};

    fn site() -> BinSite {
        BinSite {
            branch_id: BranchId::new(),
            branch_code: "MAIN".into(),
            branch_name: "Nairobi HQ".into(),
            kind: BranchKind::MainWarehouse,
            site_code: Some("HQ".into()),
            town: Some("Nairobi".into()),
            gln: Some("9521234000013".into()),
        }
    }

    fn bin(code: &str) -> Bin {
        let c = BinCode::parse(code).expect("a bin code");
        Bin {
            id: LocationId::new(),
            branch_id: BranchId::new(),
            code: code.into(),
            name: code.into(),
            location_type: "bin".into(),
            zone_type: ZoneType::Pick,
            hall: c.hall().map(i16::from),
            zone_code: Some(c.zone.clone()),
            aisle: Some(c.aisle.to_string()),
            bay: Some(i16::from(c.bay)),
            level: Some(i16::from(c.level)),
            position: Some(c.position.to_string()),
            pick_sequence: Some(1),
            max_units: None,
            single_sku: true,
            active: true,
            version: 1,
            has_stock: false,
            aliases: Vec::new(),
        }
    }

    fn text(pdf: &[u8]) -> String {
        String::from_utf8_lossy(pdf).into_owned()
    }

    #[test]
    fn fifteen_bin_labels_fill_two_sheets_with_codes_and_the_mark() {
        let bins: Vec<Bin> = (1..=15)
            .map(|b| bin(&format!("H3-PICK-A{b:02}-1A")))
            .collect();
        let pdf = bin_labels(&site(), &bins, Some("DEMO")).unwrap();
        let t = text(&pdf);
        assert!(t.starts_with("%PDF"));
        assert_eq!(
            t.matches("/Type /Page").count() - t.matches("/Type /Pages").count(),
            2
        );
        assert!(t.contains("(H3-PICK-A01-1A)"));
        assert!(t.contains("(H3-PICK-A15-1A)"));
        assert!(t.contains("(NAIROBI)"));
        assert!(t.contains("(DEMO)"));
        // Bars are drawn under the tenths transform.
        assert!(t.contains("0.1 0 0 0.1 0 0 cm"));
    }

    #[test]
    fn no_mark_outside_demo_mode() {
        let pdf = bin_labels(&site(), &[bin("H2-BULK-A03-2B")], None).unwrap();
        assert!(!text(&pdf).contains("DEMO"));
    }

    #[test]
    fn aisle_signs_one_page_per_aisle() {
        let bins = vec![
            bin("H3-PICK-A01-1A"),
            bin("H3-PICK-A12-5C"),
            bin("H3-PICK-B01-1A"),
        ];
        let t = text(&aisle_signs(&site(), &bins, None));
        assert!(t.contains("(H3-PICK-A)") && t.contains("(H3-PICK-B)"));
        assert!(t.contains("(Bays 01 to 12)"));
    }

    #[test]
    fn a_zone_sign_prints_the_element_string() {
        let raw = "4149521234000013254H1-QUAR";
        let t = text(
            &zone_sign(
                &site(),
                "H1-QUAR",
                Some(ZoneType::Quarantine),
                raw,
                "(414)9521234000013(254)H1-QUAR",
                Some("DEMO"),
            )
            .unwrap(),
        );
        assert!(t.contains("(414)9521234000013(254)H1-QUAR"));
        assert!(t.contains("(QUARANTINE)"));
    }

    #[test]
    fn a_too_narrow_box_is_refused() {
        let widths = code128_widths("H2-BULK-A03-2B", false).unwrap();
        assert!(bars(&widths, 0, 0, 100, 30, 15).is_err());
        assert!(bars(&widths, 0, 0, 261, 30, 15).is_ok());
    }
}
