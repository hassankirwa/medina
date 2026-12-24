//! Scanning (warehouse plan Phase 3): what a scanned or typed code is, and the warehouse
//! facts about a product that a scan and put-away rely on. Pure rules only; no I/O.

use time::Date;

use crate::catalogue::catalogue_enum;
use crate::gs1::{self, ElementString, Gtin};

catalogue_enum!(
    /// What the person asked the scan to do.
    ScanAction, "action" {
        // Show what the code is; nothing moves.
        Identify => "identify",
        // Move the scanned pack's lot from one location of the site to another.
        Move => "move",
    }
);

catalogue_enum!(
    /// How the code reached Medina (plan 8.8: a typed code is marked as such).
    ScanEntry, "entry" {
        Scanned => "scanned",
        Typed => "typed",
    }
);

/// Longest raw scan kept (a full pharmaceutical DataMatrix is well under 100 characters).
pub const MAX_RAW_CHARS: usize = 200;

/// What a code turned out to be, before anything is looked up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScannedCode {
    /// A GS1 element string carrying a GTIN (01 or 02) or an SSCC (00).
    Gs1(ElementString),
    /// A bare GTIN-8, -12, -13 or -14 with a good check digit (a plain EAN on a pack).
    Gtin(Gtin),
    /// Anything else: a location code, an internal barcode, or nothing Medina knows.
    Other(String),
}

impl ScannedCode {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Gs1(_) => "gs1",
            Self::Gtin(_) => "gtin",
            Self::Other(_) => "other",
        }
    }
}

/// Reads a scan. A bare run of digits that is a valid GTIN is a GTIN (so an EAN-13 is never
/// misread as GS1 fields); otherwise a GS1 element string with a trade item or SSCC; anything
/// else is passed on as text for the location and barcode lookups.
pub fn classify(raw: &str) -> ScannedCode {
    let text = raw.trim();
    let digits_only = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if digits_only
        && [8, 12, 13, 14].contains(&text.len())
        && let Ok(gtin) = Gtin::parse(text)
    {
        return ScannedCode::Gtin(gtin);
    }
    if let Ok(parsed) = gs1::parse(text)
        && (parsed.gtin().is_some() || parsed.sscc().is_some())
    {
        return ScannedCode::Gs1(parsed);
    }
    ScannedCode::Other(text.to_owned())
}

/// The fields a pack scan fills in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PackFields {
    pub gtin: Option<String>,
    pub lot: Option<String>,
    /// As printed (`YYMMDD`, day `00` allowed) and the day it means.
    pub expiry: Option<(String, Date)>,
    pub serial: Option<String>,
    pub sscc: Option<String>,
}

/// The fields of a classified code, with the expiry read against `reference_year`.
pub fn pack_fields(code: &ScannedCode, reference_year: i32) -> PackFields {
    match code {
        ScannedCode::Gs1(parsed) => PackFields {
            gtin: parsed.gtin().map(|g| g.as_str().to_owned()),
            lot: parsed.lot().map(str::to_owned),
            expiry: parsed.expiry(reference_year),
            serial: parsed.serial().map(str::to_owned),
            sscc: parsed.sscc().map(|s| s.as_str().to_owned()),
        },
        ScannedCode::Gtin(gtin) => PackFields {
            gtin: Some(gtin.as_str().to_owned()),
            ..PackFields::default()
        },
        ScannedCode::Other(_) => PackFields::default(),
    }
}

/// A product's storage range in tenths of a degree Celsius (20 = 2.0 °C). Medina never
/// supplies these: the pharmacist types them from the manufacturer's label (plan 0.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StorageRange {
    pub min_tenths: i16,
    pub max_tenths: i16,
}

/// Coldest and warmest limits accepted, -50.0 °C to 70.0 °C.
pub const LIMIT_TENTHS: std::ops::RangeInclusive<i16> = -500..=700;

impl StorageRange {
    pub fn new(min_tenths: i16, max_tenths: i16) -> Result<Self, &'static str> {
        if !LIMIT_TENTHS.contains(&min_tenths) || !LIMIT_TENTHS.contains(&max_tenths) {
            return Err("must be between -50.0 °C and 70.0 °C");
        }
        if min_tenths >= max_tenths {
            return Err("the lowest temperature must be below the highest");
        }
        Ok(Self {
            min_tenths,
            max_tenths,
        })
    }
}

/// A look-alike group name: 1-60 characters after trimming, single spaces.
pub fn lookalike_group(raw: &str) -> Result<String, &'static str> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    match text.chars().count() {
        0 => Err("must not be blank"),
        1..=60 => Ok(text),
        _ => Err("must be at most 60 characters"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_ean_is_a_gtin_not_gs1_fields() {
        // 9521234001010 is a GTIN-13 with a good check digit.
        let gtin = gs1::build(&[("01", "09521234001010")]).ok();
        assert!(gtin.is_some());
        match classify("9521234001010") {
            ScannedCode::Gtin(g) => assert_eq!(g.as_str(), "09521234001010"),
            other => panic!("read as {other:?}"),
        }
    }

    #[test]
    fn a_datamatrix_fills_gtin_lot_expiry_and_serial() {
        let raw = format!(
            "]d2010952123400101017271130{}10PCM2611T{}21SN0001",
            gs1::GROUP_SEPARATOR,
            gs1::GROUP_SEPARATOR
        );
        let code = classify(&raw);
        assert_eq!(code.kind(), "gs1");
        let fields = pack_fields(&code, 2026);
        assert_eq!(fields.gtin.as_deref(), Some("09521234001010"));
        assert_eq!(fields.lot.as_deref(), Some("PCM2611T"));
        assert_eq!(fields.serial.as_deref(), Some("SN0001"));
        let (printed, day) = fields.expiry.expect("an expiry");
        assert_eq!(printed, "271130");
        assert_eq!(day.to_string(), "2027-11-30");
    }

    #[test]
    fn a_bin_code_or_junk_is_other() {
        assert_eq!(
            classify(" H2-PICK-A01-1A "),
            ScannedCode::Other("H2-PICK-A01-1A".into())
        );
        // A bad check digit is not a GTIN.
        assert_eq!(classify("9521234001011").kind(), "other");
    }

    #[test]
    fn storage_limits_and_group_names() {
        assert!(StorageRange::new(20, 80).is_ok());
        assert!(StorageRange::new(80, 20).is_err());
        assert!(StorageRange::new(-600, 20).is_err());
        assert_eq!(lookalike_group("  Amlo   5mg ").as_deref(), Ok("Amlo 5mg"));
        assert!(lookalike_group("   ").is_err());
    }
}
