//! The page layout every PDF Medina writes shares (remittance advice, sales invoices): A4,
//! the PDF's built-in Helvetica and Helvetica-Bold in WinAnsi (no font files), uncompressed
//! streams. Coordinates are whole points in integers (the workspace denies float arithmetic);
//! they become `f32` only when handed to the writer. Amounts come in as the ledger's strings
//! and are only grouped by thousands.

use pdf_writer::{Content, Finish, Name, Pdf, Rect, Ref, Str};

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

pub struct Page {
    pub content: Content,
}

impl Page {
    pub fn new() -> Self {
        Self {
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

    /// A filled box in an RGB colour (components 0–1), then back to black.
    pub fn fill(&mut self, x: i16, y: i16, w: i16, h: i16, [r, g, b]: [f32; 3]) {
        self.content
            .set_fill_rgb(r, g, b)
            .rect(pt(x), pt(y), pt(w), pt(h))
            .fill_nonzero()
            .set_fill_rgb(0.0, 0.0, 0.0);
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

/// The finished PDF of `pages`.
pub fn assemble(pages: Vec<Page>) -> Vec<u8> {
    assemble_with(pages, None)
}

/// The finished PDF of `pages`, with `image` available to every page as `/Im1`.
pub fn assemble_with(pages: Vec<Page>, image: Option<&crate::pdf_image::Image>) -> Vec<u8> {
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
        resources.finish();
        page.finish();
        pdf.stream(*content_id, &p.content.finish());
    }
    if let Some(img) = image {
        img.write(&mut pdf, image_id);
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

    #[test]
    fn encodes_for_the_font() {
        assert_eq!(win_ansi("Café – ok"), b"Caf\xe9 \x96 ok".to_vec());
        assert_eq!(win_ansi("药"), b"?".to_vec());
    }
}
