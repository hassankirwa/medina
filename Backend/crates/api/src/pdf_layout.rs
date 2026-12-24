//! The page layout every PDF Medina writes shares (remittance advice, sales invoices,
//! purchase orders): A4, the PDF's built-in Helvetica and Helvetica-Bold in WinAnsi (no font
//! files), uncompressed streams. Coordinates are whole points in integers (the workspace denies
//! float arithmetic); they become `f32` only when handed to the writer. Amounts come in as the
//! ledger's strings and are only grouped by thousands.
//!
//! Branded documents (plan purchase-order-documents E.2) share [`Brand`] and
//! [`branded_header`]: a band in the brand colour carrying the logo on a white rounded panel,
//! the organization's name and contact lines in a text colour picked for contrast; the title
//! and table header in the brand colour; rows striped in a light tint of it; the total on a
//! band of it; and, when the watermark is on and there is a logo, the logo at 6% opacity
//! centred on every page (an `ExtGState` with `/ca` and `/CA`), drawn over the fills and
//! under the text.

use medina_domain::organization::documents::{BrandColor, DocumentDetails};
use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str};

use crate::pdf_image::Image;

pub const WIDTH: i16 = 595;
pub const HEIGHT: i16 = 842;
pub const LEFT: i16 = 50;
pub const RIGHT: i16 = WIDTH - 50;

/// Points as the writer takes them.
pub fn pt(v: i16) -> f32 {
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
pub fn win_ansi(text: &str) -> Vec<u8> {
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
pub fn width(text: &str, size: i16) -> i16 {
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
pub fn fit(text: &str, size: i16, max: i16) -> String {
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

/// One page: `back` holds the filled boxes (bands, stripes, panels), drawn first; the
/// watermark, when there is one, goes between them and `content` (text, rules, images).
/// Splits `text` into lines of at most `max` points, at spaces and line breaks; at most
/// `limit` lines, the last ending in "…" when cut.
pub fn wrap(text: &str, size: i16, max: i16, limit: usize) -> Vec<String> {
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

pub struct Page {
    pub back: Content,
    pub content: Content,
}

impl Page {
    pub fn new() -> Self {
        Self {
            back: Content::new(),
            content: Content::new(),
        }
    }

    pub fn text(&mut self, font: &[u8], size: i16, x: i16, y: i16, text: &str) {
        self.content
            .begin_text()
            .set_font(Name(font), pt(size))
            .set_text_matrix([1.0, 0.0, 0.0, 1.0, pt(x), pt(y)])
            .show(Str(&win_ansi(text)))
            .end_text();
    }

    pub fn right(&mut self, font: &[u8], size: i16, x: i16, y: i16, text: &str) {
        self.text(font, size, x - width(text, size), y, text);
    }

    /// A filled box in an RGB colour (components 0–1), on the back layer: under the
    /// watermark and every text.
    pub fn fill(&mut self, x: i16, y: i16, w: i16, h: i16, [r, g, b]: [f32; 3]) {
        self.back
            .set_fill_rgb(r, g, b)
            .rect(pt(x), pt(y), pt(w), pt(h))
            .fill_nonzero()
            .set_fill_rgb(0.0, 0.0, 0.0);
    }

    /// A filled box with corners of radius `r`, on the back layer.
    pub fn rounded(&mut self, x: i16, y: i16, w: i16, h: i16, r: i16, [cr, cg, cb]: [f32; 3]) {
        // A quarter circle as one cubic: control points 0.55 of the radius from the corner.
        let k = r * 55 / 100;
        let (x1, y1) = (x + w, y + h);
        self.back
            .set_fill_rgb(cr, cg, cb)
            .move_to(pt(x + r), pt(y))
            .line_to(pt(x1 - r), pt(y))
            .cubic_to(
                pt(x1 - r + k),
                pt(y),
                pt(x1),
                pt(y + r - k),
                pt(x1),
                pt(y + r),
            )
            .line_to(pt(x1), pt(y1 - r))
            .cubic_to(
                pt(x1),
                pt(y1 - r + k),
                pt(x1 - r + k),
                pt(y1),
                pt(x1 - r),
                pt(y1),
            )
            .line_to(pt(x + r), pt(y1))
            .cubic_to(
                pt(x + r - k),
                pt(y1),
                pt(x),
                pt(y1 - r + k),
                pt(x),
                pt(y1 - r),
            )
            .line_to(pt(x), pt(y + r))
            .cubic_to(pt(x), pt(y + r - k), pt(x + r - k), pt(y), pt(x + r), pt(y))
            .close_path()
            .fill_nonzero()
            .set_fill_rgb(0.0, 0.0, 0.0);
    }

    /// The colour the next texts are drawn in, until [`Page::ink_black`].
    pub fn ink(&mut self, [r, g, b]: [f32; 3]) {
        self.content.set_fill_rgb(r, g, b);
    }

    pub fn ink_black(&mut self) {
        self.content.set_fill_rgb(0.0, 0.0, 0.0);
    }

    /// Text in an RGB colour, then back to black.
    pub fn colored(
        &mut self,
        font: &[u8],
        size: i16,
        x: i16,
        y: i16,
        text: &str,
        [r, g, b]: [f32; 3],
    ) {
        self.content.set_fill_rgb(r, g, b);
        self.text(font, size, x, y, text);
        self.content.set_fill_rgb(0.0, 0.0, 0.0);
    }

    /// Draws the page's image (see [`assemble_with`]) into a `w` × `h` box at (`x`, `y`).
    pub fn image(&mut self, x: i16, y: i16, w: i16, h: i16) {
        self.content
            .save_state()
            .transform([pt(w), 0.0, 0.0, pt(h), pt(x), pt(y)])
            .x_object(crate::pdf_image::LOGO)
            .restore_state();
    }

    /// Black boxes given in tenths of a point (`[x, y, w, h]`), above the watermark: barcode
    /// bars and DataMatrix cells, which need finer steps than whole points.
    pub fn boxes_tenths(&mut self, boxes: &[[i16; 4]]) {
        if boxes.is_empty() {
            return;
        }
        self.content
            .save_state()
            .transform([0.1, 0.0, 0.0, 0.1, 0.0, 0.0])
            .set_fill_rgb(0.0, 0.0, 0.0);
        for [x, y, w, h] in boxes {
            self.content.rect(pt(*x), pt(*y), pt(*w), pt(*h));
        }
        self.content.fill_nonzero().restore_state();
    }

    pub fn rule(&mut self, y: i16, weight: f32) {
        self.content
            .set_line_width(weight)
            .move_to(pt(LEFT), pt(y))
            .line_to(pt(RIGHT), pt(y))
            .stroke();
    }
}

pub const REGULAR: &[u8] = b"F1";
pub const BOLD: &[u8] = b"F2";
impl Default for Page {
    fn default() -> Self {
        Self::new()
    }
}

/// Footers "Page n of N" (and `footer` on the left) on every page.
pub fn number_pages(pages: &mut [Page], footer: &str) {
    let count = pages.len();
    for (i, p) in pages.iter_mut().enumerate() {
        if !footer.is_empty() {
            p.text(REGULAR, 8, LEFT, 36, footer);
        }
        p.right(REGULAR, 8, RIGHT, 36, &format!("Page {} of {count}", i + 1));
    }
}

/// Red for the demo mark.
const DEMO_RED: [f32; 3] = [0.75, 0.1, 0.1];

/// The demo mark (plan 9.5), in bold red under the footer of every page, when `mark` is set.
pub fn demo_mark(pages: &mut [Page], mark: Option<&str>) {
    let Some(mark) = mark else { return };
    let x = (WIDTH - width(mark, 9)) / 2;
    for p in pages.iter_mut() {
        p.colored(BOLD, 9, x, 20, mark, DEMO_RED);
    }
}

/// The finished PDF of `pages`.
pub fn assemble(pages: Vec<Page>) -> Vec<u8> {
    assemble_with(pages, None, false)
}

/// The watermark's graphics state: 6% opacity for fills, strokes and images.
const FAINT: Name<'static> = Name(b"GS1");
/// The watermark's opacity, in hundredths.
const WATERMARK_ALPHA: f32 = 0.06;
/// The watermark's box, in points: most of the page's width.
const WATERMARK_BOX: i16 = 400;

/// The finished PDF of `pages`, with `image` available to every page as `/Im1`; with
/// `watermark`, the image is also drawn faint and large in the middle of every page, over the
/// fills and under the text.
pub fn assemble_with(pages: Vec<Page>, image: Option<&Image>, watermark: bool) -> Vec<u8> {
    let watermark = image.filter(|_| watermark);
    let count = pages.len();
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
    let image_id = Ref::new(5 + 2 * count as i32);
    let faint_id = Ref::new(6 + 2 * count as i32);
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
        let mut resources = page.resources();
        resources
            .fonts()
            .pair(Name(REGULAR), regular)
            .pair(Name(BOLD), bold);
        if image.is_some() {
            resources.x_objects().pair(crate::pdf_image::LOGO, image_id);
        }
        if watermark.is_some() {
            resources.ext_g_states().pair(FAINT, faint_id);
        }
        resources.finish();
        page.finish();
        let mut stream = p.back.finish().to_vec();
        stream.push(b'\n');
        if let Some(img) = watermark {
            let (w, h) = img.fit(WATERMARK_BOX, WATERMARK_BOX);
            let mut faint = Content::new();
            faint
                .save_state()
                .set_parameters(FAINT)
                .transform([
                    pt(w),
                    0.0,
                    0.0,
                    pt(h),
                    pt((WIDTH - w) / 2),
                    pt((HEIGHT - h) / 2),
                ])
                .x_object(crate::pdf_image::LOGO)
                .restore_state();
            stream.extend_from_slice(&faint.finish());
            stream.push(b'\n');
        }
        stream.extend_from_slice(&p.content.finish());
        pdf.stream(*content_id, &stream);
    }
    if let Some(img) = image {
        img.write(&mut pdf, image_id);
    }
    if watermark.is_some() {
        pdf.ext_graphics(faint_id)
            .non_stroking_alpha(WATERMARK_ALPHA)
            .stroking_alpha(WATERMARK_ALPHA);
    }
    pdf.finish()
}

// ---------- branded documents (plan purchase-order-documents E.2) ----------

pub const WHITE: [f32; 3] = [1.0, 1.0, 1.0];
/// Near-black text (the app's ink), for a light brand colour.
const NEAR_BLACK: [u8; 3] = [15, 27, 61];
/// The band's height, in points.
pub const BAND: i16 = 96;
/// The logo's box on the band's panel, in points.
const LOGO_W: i16 = 112;
const LOGO_H: i16 = 60;
/// The panel's margin around the logo.
const PANEL_PAD: i16 = 6;

/// A colour's components as the writer takes them (0–1).
// Colour maths is presentation only: no money, stock or cost goes through it.
#[allow(clippy::float_arithmetic)]
pub fn rgb([r, g, b]: [u8; 3]) -> [f32; 3] {
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    ]
}

/// WCAG 2 relative luminance (0 black – 1 white).
#[allow(clippy::float_arithmetic)]
pub fn luminance(c: [u8; 3]) -> f32 {
    let lin = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b] = rgb(c);
    0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
}

/// WCAG 2 contrast ratio of two colours (1–21).
#[allow(clippy::float_arithmetic)]
pub fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `c` mixed with white: `per_cent` of the colour, the rest white.
pub fn tint([r, g, b]: [u8; 3], per_cent: u8) -> [u8; 3] {
    let mix = |c: u8| {
        let (c, p) = (u16::from(c), u16::from(per_cent.min(100)));
        u8::try_from((c * p + 255 * (100 - p) + 50) / 100).unwrap_or(255)
    };
    [mix(r), mix(g), mix(b)]
}

/// How a branded document is coloured: the approved brand colour (the default when none is
/// approved) and whether the logo is watermarked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brand {
    pub color: [u8; 3],
    pub watermark: bool,
}

impl Brand {
    pub fn of(details: Option<&DocumentDetails>) -> Self {
        Self {
            color: details
                .map_or_else(BrandColor::default, |d| d.brand_color)
                .0,
            watermark: details.is_none_or(|d| d.watermark),
        }
    }

    /// The band, table header and total fill.
    pub fn fill(&self) -> [f32; 3] {
        rgb(self.color)
    }

    /// Text on the brand colour: white or near-black, whichever contrasts more.
    pub fn on_fill(&self) -> [f32; 3] {
        rgb(self.on_fill_rgb())
    }

    pub fn on_fill_rgb(&self) -> [u8; 3] {
        if contrast(self.color, [255; 3]) >= contrast(self.color, NEAR_BLACK) {
            [255; 3]
        } else {
            NEAR_BLACK
        }
    }

    /// The row stripes: 9% of the colour on white.
    pub fn stripe(&self) -> [f32; 3] {
        rgb(tint(self.color, 9))
    }

    /// The title on white: the brand colour when it reads as large text (3:1), else
    /// near-black.
    pub fn title(&self) -> [f32; 3] {
        if contrast(self.color, [255; 3]) >= 3.0 {
            rgb(self.color)
        } else {
            rgb(NEAR_BLACK)
        }
    }

    /// A row's stripe behind a 9-point row whose baseline is `y`, `h` high.
    pub fn stripe_row(&self, p: &mut Page, y: i16, h: i16) {
        p.fill(LEFT - 4, y - 5, RIGHT - LEFT + 8, h, self.stripe());
    }

    /// A band of the brand colour behind a row whose baseline is `y`, from `x` to the right
    /// margin; texts drawn next are in the contrasting colour until [`Page::ink_black`].
    pub fn row_band(&self, p: &mut Page, x: i16, y: i16, h: i16) {
        p.fill(x - 4, y - 6, RIGHT - x + 8, h, self.fill());
        p.ink(self.on_fill());
    }
}

/// The branded band at the top of the first page: the logo on a white rounded panel, the
/// organization's name and up to three `lines` (address, contacts) beside it. Returns the y
/// just below the band.
pub fn branded_header(
    p: &mut Page,
    brand: &Brand,
    logo: Option<&Image>,
    name: &str,
    lines: &[String],
) -> i16 {
    let bottom = HEIGHT - BAND;
    p.fill(0, bottom, WIDTH, BAND, brand.fill());
    let mut text_x = LEFT;
    if let Some(img) = logo {
        let (w, h) = img.fit(LOGO_W, LOGO_H);
        let (pw, ph) = (w + 2 * PANEL_PAD, h + 2 * PANEL_PAD);
        let py = bottom + (BAND - ph) / 2;
        p.rounded(LEFT, py, pw, ph, 6, WHITE);
        p.image(LEFT + PANEL_PAD, py + PANEL_PAD, w, h);
        text_x = LEFT + pw + 16;
    }
    let max = RIGHT - text_x;
    // A long address takes two lines; three lines at most under the name.
    let lines: Vec<String> = lines
        .iter()
        .flat_map(|l| wrap(l, 9, max, 2))
        .take(3)
        .collect();
    // The name and lines centred in the band as a block: 16-point name, 12 points a line.
    let block = 16 + 12 * i16::try_from(lines.len()).unwrap_or(3);
    let mut y = bottom + (BAND + block) / 2 - 12;
    p.ink(brand.on_fill());
    p.text(BOLD, 16, text_x, y, &fit(name, 16, max));
    y -= 16;
    for l in &lines {
        p.text(REGULAR, 9, text_x, y, &fit(l, 9, max));
        y -= 12;
    }
    p.ink_black();
    bottom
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

    #[test]
    fn picks_a_text_colour_that_contrasts_with_the_band() {
        let blue = Brand {
            color: [0x0b, 0x4f, 0xd1],
            watermark: true,
        };
        assert_eq!(blue.on_fill_rgb(), [255; 3]);
        assert!(contrast(blue.color, [255; 3]) >= 4.5);
        let yellow = Brand {
            color: [0xff, 0xd6, 0x00],
            watermark: true,
        };
        assert_eq!(yellow.on_fill_rgb(), NEAR_BLACK);
        assert!(contrast(yellow.color, NEAR_BLACK) >= 4.5);
        assert_eq!(
            yellow.title(),
            rgb(NEAR_BLACK),
            "too light for a title on white"
        );
        assert_eq!(blue.title(), rgb(blue.color));
        assert!(contrast([0; 3], [255; 3]) > 20.9);
    }

    #[test]
    fn tints_toward_white() {
        assert_eq!(tint([0x0b, 0x4f, 0xd1], 100), [0x0b, 0x4f, 0xd1]);
        assert_eq!(tint([0, 0, 0], 0), [255, 255, 255]);
        assert_eq!(tint([0x0b, 0x4f, 0xd1], 9), [233, 239, 251]);
    }

    #[test]
    fn a_brand_without_details_is_the_default_colour() {
        assert_eq!(
            Brand::of(None),
            Brand {
                color: [0x0b, 0x4f, 0xd1],
                watermark: true
            }
        );
    }

    #[test]
    fn encodes_for_the_font() {
        assert_eq!(win_ansi("Café – ok"), b"Caf\xe9 \x96 ok".to_vec());
        assert_eq!(win_ansi("药"), b"?".to_vec());
    }
}
