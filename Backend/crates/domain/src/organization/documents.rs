//! The organization's details printed on branded documents (governed key
//! `organization_documents`, plan `finance` phase 7.8): registered address, phone, email,
//! website and an optional logo. Plain documents (BD-58) never show them; the seller's
//! registered name and KRA PIN come from the tax settings (A4) and are not part of this value.
//!
//! The logo is a `data:` URL (PNG or JPEG, at most 500 KB once decoded), checked by its first
//! bytes, so a page can show it without another request.
//!
//! Branded documents are drawn in one brand colour (`#rrggbb`, default the app's primary
//! `#0b4fd1`; plan purchase-order-documents E.1) with a faint logo watermark when `watermark`
//! is on (the default). Both fields have serde defaults, so values stored before them still
//! read.

use serde::{Deserialize, Serialize};

use crate::settings::{SettingsError, invalid};

/// The largest logo, decoded.
pub const MAX_LOGO_BYTES: usize = 500 * 1024;
/// The largest logo, in pixels each way: a small file can still decode to a huge image, and
/// branded PDFs decode it on every render.
pub const MAX_LOGO_PIXELS: u32 = 2000;
/// The body limit of a documents proposal: the logo base64-encoded (4/3 of its bytes) with room
/// for the rest of the JSON.
pub const MAX_PROPOSAL_BODY_BYTES: usize = MAX_LOGO_BYTES / 3 * 4 + 64 * 1024;
const MAX_ADDRESS_CHARS: usize = 300;
const MAX_LINE_CHARS: usize = 200;
/// The brand colour when none is set: the app's primary.
pub const DEFAULT_BRAND_COLOR: &str = "#0b4fd1";

fn default_brand_color() -> String {
    DEFAULT_BRAND_COLOR.to_owned()
}

fn default_watermark() -> bool {
    true
}

/// What a proposal carries (and what is stored).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentDetailsInput {
    #[serde(default)]
    pub registered_address: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub website: String,
    /// `data:image/png;base64,…` or `data:image/jpeg;base64,…`; absent for no logo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// `#rrggbb`; blank reads as the default.
    #[serde(default = "default_brand_color")]
    pub brand_color: String,
    /// A faint copy of the logo behind every page (only when there is a logo).
    #[serde(default = "default_watermark")]
    pub watermark: bool,
}

impl Default for DocumentDetailsInput {
    fn default() -> Self {
        Self {
            registered_address: String::new(),
            phone: String::new(),
            email: String::new(),
            website: String::new(),
            logo: None,
            brand_color: default_brand_color(),
            watermark: default_watermark(),
        }
    }
}

/// Checked document details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentDetails {
    pub registered_address: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub website: Option<String>,
    pub logo: Option<Logo>,
    pub brand_color: BrandColor,
    pub watermark: bool,
}

/// A colour as red, green and blue bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrandColor(pub [u8; 3]);

impl BrandColor {
    /// `#rrggbb` (either case); `None` for anything else.
    pub fn parse(hex: &str) -> Option<Self> {
        let digits = hex.strip_prefix('#')?;
        if digits.len() != 6 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
        Some(Self([byte(0)?, byte(2)?, byte(4)?]))
    }

    /// `#rrggbb`, lower case.
    pub fn hex(self) -> String {
        let [r, g, b] = self.0;
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

impl Default for BrandColor {
    fn default() -> Self {
        Self::parse(DEFAULT_BRAND_COLOR).unwrap_or(Self([11, 79, 209]))
    }
}

/// A checked logo: its type and the `data:` URL it came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logo {
    pub content_type: &'static str,
    pub data_url: String,
    pub bytes: usize,
}

fn text(field: String, raw: &str, max: usize, errors: &mut Vec<SettingsError>) -> Option<String> {
    let t = raw.trim();
    if t.chars().count() > max {
        errors.push(invalid(field, format!("at most {max} characters")));
        return None;
    }
    (!t.is_empty()).then(|| t.to_owned())
}

impl DocumentDetails {
    /// Checks every field; errors are keyed `{prefix}field`.
    pub fn parse(prefix: &str, input: &DocumentDetailsInput) -> Result<Self, Vec<SettingsError>> {
        let mut errors = Vec::new();
        let at = |f: &str| format!("{prefix}{f}");
        let registered_address = text(
            at("registered_address"),
            &input.registered_address,
            MAX_ADDRESS_CHARS,
            &mut errors,
        );
        let phone = text(at("phone"), &input.phone, 40, &mut errors);
        if let Some(p) = &phone
            && !p
                .chars()
                .all(|c| c.is_ascii_digit() || " +()-/".contains(c))
        {
            errors.push(invalid(at("phone"), "digits, spaces and + ( ) - / only"));
        }
        let email = text(at("email"), &input.email, MAX_LINE_CHARS, &mut errors);
        if let Some(e) = &email {
            let ok = e.split_once('@').is_some_and(|(local, domain)| {
                !local.is_empty() && domain.contains('.') && !e.contains(char::is_whitespace)
            });
            if !ok {
                errors.push(invalid(at("email"), "must be an email address"));
            }
        }
        let website = text(at("website"), &input.website, MAX_LINE_CHARS, &mut errors);
        if let Some(w) = &website
            && (w.contains(char::is_whitespace) || !w.contains('.'))
        {
            errors.push(invalid(at("website"), "must be a web address"));
        }
        let brand_color = match input.brand_color.trim() {
            "" => BrandColor::default(),
            hex => BrandColor::parse(hex).unwrap_or_else(|| {
                errors.push(invalid(
                    at("brand_color"),
                    "must be a colour like #0b4fd1 (# and six hex digits)",
                ));
                BrandColor::default()
            }),
        };
        let logo = match input.logo.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(url) => match logo(url) {
                Ok(l) => Some(l),
                Err(message) => {
                    errors.push(invalid(at("logo"), message));
                    None
                }
            },
        };
        if errors.is_empty() {
            Ok(Self {
                registered_address,
                phone,
                email,
                website,
                logo,
                brand_color,
                watermark: input.watermark,
            })
        } else {
            Err(errors)
        }
    }

    /// The input this value reads back as (what is stored).
    pub fn to_input(&self) -> DocumentDetailsInput {
        DocumentDetailsInput {
            registered_address: self.registered_address.clone().unwrap_or_default(),
            phone: self.phone.clone().unwrap_or_default(),
            email: self.email.clone().unwrap_or_default(),
            website: self.website.clone().unwrap_or_default(),
            logo: self.logo.as_ref().map(|l| l.data_url.clone()),
            brand_color: self.brand_color.hex(),
            watermark: self.watermark,
        }
    }

    /// The contact line under the name on a branded header: "phone | email | website", in
    /// ASCII because the PDF writer hex-encodes anything else.
    pub fn contact_line(&self) -> Option<String> {
        let parts: Vec<&str> = [&self.phone, &self.email, &self.website]
            .into_iter()
            .filter_map(|p| p.as_deref())
            .collect();
        (!parts.is_empty()).then(|| parts.join(" | "))
    }
}

impl Logo {
    /// The image's bytes (PNG or JPEG), decoded from its `data:` URL; checked on parse.
    pub fn decoded(&self) -> Option<Vec<u8>> {
        let (_, data) = self.data_url.split_once(";base64,")?;
        decode_base64(data)
    }
}

fn logo(url: &str) -> Result<Logo, String> {
    let (content_type, data) = if let Some(rest) = url.strip_prefix("data:image/png;base64,") {
        ("image/png", rest)
    } else if let Some(rest) = url
        .strip_prefix("data:image/jpeg;base64,")
        .or_else(|| url.strip_prefix("data:image/jpg;base64,"))
    {
        ("image/jpeg", rest)
    } else {
        return Err("must be a PNG or JPEG image".into());
    };
    // Base64 is 4 characters per 3 bytes: refuse an oversized one before decoding it.
    if data.len() / 4 * 3 > MAX_LOGO_BYTES + 3 {
        return Err("must be at most 500 KB".into());
    }
    let bytes = decode_base64(data).ok_or_else(|| "is not valid base64".to_owned())?;
    if bytes.len() > MAX_LOGO_BYTES {
        return Err("must be at most 500 KB".into());
    }
    let png = bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let jpeg = bytes.starts_with(&[0xFF, 0xD8, 0xFF]);
    match (content_type, png, jpeg) {
        ("image/png", true, _) | ("image/jpeg", _, true) => {
            let (w, h) =
                image_size(&bytes).ok_or_else(|| "must be a PNG or JPEG image".to_owned())?;
            if w > MAX_LOGO_PIXELS || h > MAX_LOGO_PIXELS {
                return Err(format!(
                    "must be at most {MAX_LOGO_PIXELS} × {MAX_LOGO_PIXELS} pixels (this one is {w} × {h})"
                ));
            }
            Ok(Logo {
                content_type,
                data_url: url.to_owned(),
                bytes: bytes.len(),
            })
        }
        _ => Err("must be a PNG or JPEG image".into()),
    }
}

/// A PNG's or JPEG's width and height in pixels, read from its header (PNG IHDR, JPEG start of
/// frame); `None` when it can't be read.
pub fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let be32 = |b: &[u8]| -> Option<u32> { Some(u32::from_be_bytes(b.try_into().ok()?)) };
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        if bytes.get(12..16)? != b"IHDR" {
            return None;
        }
        let (w, h) = (be32(bytes.get(16..20)?)?, be32(bytes.get(20..24)?)?);
        return (w > 0 && h > 0).then_some((w, h));
    }
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut i = 2;
    while i + 4 <= bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if (0xD0..=0xD9).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let seg = bytes.get(i + 4..i + 2 + len)?;
            let h = u32::from(u16::from_be_bytes([*seg.get(1)?, *seg.get(2)?]));
            let w = u32::from(u16::from_be_bytes([*seg.get(3)?, *seg.get(4)?]));
            return (w > 0 && h > 0).then_some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// Standard base64 with padding (RFC 4648 §4); `None` for anything else.
fn decode_base64(data: &str) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let raw = data.as_bytes();
    if raw.is_empty() || !raw.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(raw.len() / 4 * 3);
    for (n, chunk) in raw.chunks(4).enumerate() {
        let last = n == raw.len() / 4 - 1;
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut acc = 0u32;
        for &c in &chunk[..4 - pad] {
            acc = (acc << 6) | value(c)?;
        }
        acc <<= 6 * pad as u32;
        let b = acc.to_be_bytes();
        out.extend_from_slice(&b[1..4 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_1PX: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";

    fn input() -> DocumentDetailsInput {
        DocumentDetailsInput {
            registered_address: " P.O. Box 1, Nairobi ".into(),
            phone: "+254 700 000 000".into(),
            email: "info@medina.example".into(),
            website: "www.medina.example".into(),
            logo: Some(PNG_1PX.into()),
            brand_color: "#3957A6".into(),
            watermark: false,
        }
    }

    #[test]
    fn reads_and_round_trips() {
        let d = DocumentDetails::parse("value.", &input()).expect("valid");
        assert_eq!(d.registered_address.as_deref(), Some("P.O. Box 1, Nairobi"));
        assert_eq!(d.logo.as_ref().map(|l| l.content_type), Some("image/png"));
        assert_eq!(d.brand_color, BrandColor([0x39, 0x57, 0xa6]));
        assert_eq!(d.to_input().brand_color, "#3957a6", "stored in lower case");
        assert!(!d.watermark);
        assert_eq!(
            d.contact_line().as_deref(),
            Some("+254 700 000 000 | info@medina.example | www.medina.example")
        );
        assert_eq!(
            DocumentDetails::parse("", &d.to_input()).expect("round trip"),
            d
        );
    }

    #[test]
    fn blank_is_allowed() {
        let d = DocumentDetails::parse("", &DocumentDetailsInput::default()).expect("valid");
        assert_eq!(d.contact_line(), None);
        assert_eq!(d.logo, None);
        assert_eq!(d.brand_color.hex(), DEFAULT_BRAND_COLOR);
        assert!(d.watermark, "on by default");
        let blank = DocumentDetailsInput {
            brand_color: " ".into(),
            ..Default::default()
        };
        let d = DocumentDetails::parse("", &blank).expect("blank colour");
        assert_eq!(d.brand_color.hex(), DEFAULT_BRAND_COLOR);
    }

    #[test]
    fn a_value_stored_before_brand_colour_and_watermark_still_reads() {
        let stored = serde_json::json!({
            "registered_address": "P.O. Box 1, Nairobi",
            "phone": "",
            "email": "",
            "website": ""
        });
        let input: DocumentDetailsInput = serde_json::from_value(stored).expect("old value");
        assert_eq!(input.brand_color, DEFAULT_BRAND_COLOR);
        assert!(input.watermark);
        let d = DocumentDetails::parse("", &input).expect("valid");
        assert_eq!(d.brand_color, BrandColor([0x0b, 0x4f, 0xd1]));
        let json = serde_json::to_value(d.to_input()).expect("serialize");
        assert_eq!(json["brand_color"], "#0b4fd1");
        assert_eq!(json["watermark"], true);
    }

    #[test]
    fn refuses_a_colour_that_is_not_hex() {
        for bad in ["0b4fd1", "#0b4fd", "#0b4fd1f", "#zz4fd1", "blue", "#0b4 d1"] {
            let input = DocumentDetailsInput {
                brand_color: bad.into(),
                ..Default::default()
            };
            let errors = DocumentDetails::parse("value.", &input).expect_err(bad);
            assert_eq!(errors[0].field, "value.brand_color", "{bad}");
        }
        assert_eq!(
            BrandColor::parse("#FFFFFF"),
            Some(BrandColor([255, 255, 255]))
        );
    }

    #[test]
    fn refuses_bad_fields() {
        let bad = DocumentDetailsInput {
            phone: "call me".into(),
            email: "nobody".into(),
            website: "not a site".into(),
            // A GIF's first bytes under a PNG label.
            logo: Some("data:image/png;base64,R0lGODlhAQABAAAAACw=".into()),
            ..input()
        };
        let errors = DocumentDetails::parse("value.", &bad).expect_err("invalid");
        let fields: Vec<&str> = errors.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(
            fields,
            ["value.phone", "value.email", "value.website", "value.logo"]
        );
    }

    #[test]
    fn refuses_a_logo_over_2000_pixels() {
        // A PNG header 3000 wide and 10 high: tiny as a file, too large as an image.
        let wide = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAC7gAAAAKCAIAAACrcoSq";
        let err = logo(wide).expect_err("too wide");
        assert!(err.contains("2000"), "{err}");
        assert_eq!(
            image_size(&logo(PNG_1PX).expect("1px").decoded().expect("bytes")),
            Some((1, 1))
        );
        // A JPEG's size comes from its start of frame (40 wide, 20 high).
        let jpeg = [
            0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00,
            0x14, 0x00, 0x28, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01, 0xFF,
            0xD9,
        ];
        assert_eq!(image_size(&jpeg), Some((40, 20)));
    }

    #[test]
    fn refuses_a_logo_over_500_kb_and_other_types() {
        let big = format!("data:image/png;base64,{}", "A".repeat(700_000));
        let e = DocumentDetails::parse(
            "",
            &DocumentDetailsInput {
                logo: Some(big),
                ..Default::default()
            },
        )
        .expect_err("too big");
        assert_eq!(e[0].message, "must be at most 500 KB");
        let e = DocumentDetails::parse(
            "",
            &DocumentDetailsInput {
                logo: Some("data:image/svg+xml;base64,PHN2Zz4=".into()),
                ..Default::default()
            },
        )
        .expect_err("svg");
        assert_eq!(e[0].message, "must be a PNG or JPEG image");
    }

    #[test]
    fn decodes_base64() {
        assert_eq!(decode_base64("TWFu").as_deref(), Some(&b"Man"[..]));
        assert_eq!(decode_base64("TWE=").as_deref(), Some(&b"Ma"[..]));
        assert_eq!(decode_base64("TQ==").as_deref(), Some(&b"M"[..]));
        assert_eq!(decode_base64("TQ=a"), None);
        assert_eq!(decode_base64("TWF"), None);
    }
}
