//! The one GS1 module (warehouse plan section 7, "Rules for code"): check digits, the keys
//! Medina reads and prints (GTIN, GLN, SSCC), and parsing and building element strings.
//! Everything else that touches a GS1 number calls this module.
//!
//! - Numbers are text: a GTIN keeps its leading zeros (rule 5).
//! - Element strings are parsed by the application identifier (AI) list, never by position,
//!   with FNC1 (ASCII 29) ending a variable-length field (rule 2).
//! - A wrong check digit is refused with the digit that was expected (rule 3).
//! - Dates are YYMMDD; a day of `00` means the last day of the month. The original text is
//!   kept beside the resolved date (rule 4).

use time::{Date, Month};

/// FNC1 as a scanner sends it: ASCII 29, the group separator.
pub const GROUP_SEPARATOR: char = '\u{1d}';

/// GS1's example company prefixes begin with 952: never valid on real stock.
pub const DEMO_PREFIX: &str = "952";

/// Why a GS1 number or element string was refused. Messages are for people at a scanner.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Gs1Error {
    #[error("{key} must be {expected} digits")]
    Length { key: &'static str, expected: String },
    #[error("{key} check digit is wrong: the last digit should be {expected}")]
    CheckDigit { key: &'static str, expected: u8 },
    #[error("nothing to read")]
    Empty,
    #[error("no known GS1 field starts at character {at}")]
    UnknownAi { at: usize },
    #[error("({ai}) {message}")]
    Field { ai: String, message: String },
    #[error("({ai}) appears twice with different values")]
    Conflict { ai: String },
    #[error("{0}")]
    Invalid(String),
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// The GS1 mod-10 check digit for `body` (the digits before the check digit): weights 3 and 1
/// alternate from the rightmost digit. `None` when `body` is not all digits.
pub fn check_digit(body: &str) -> Option<u8> {
    if !all_digits(body) {
        return None;
    }
    let sum: u32 = body
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    Some(((10 - sum % 10) % 10) as u8)
}

/// True when the last digit of `digits` is its GS1 check digit.
pub fn check_digit_ok(digits: &str) -> bool {
    digits.len() >= 2
        && all_digits(digits)
        && check_digit(&digits[..digits.len() - 1])
            == Some(digits.as_bytes()[digits.len() - 1] - b'0')
}

/// Checks a fixed-length key: digits, length, check digit.
fn key(name: &'static str, raw: &str, lengths: &[usize]) -> Result<String, Gs1Error> {
    let text = raw.trim();
    if !all_digits(text) || !lengths.contains(&text.len()) {
        let expected = lengths
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Gs1Error::Length {
            key: name,
            expected,
        });
    }
    let (body, last) = text.split_at(text.len() - 1);
    let expected = check_digit(body).unwrap_or_default();
    if last.as_bytes()[0] - b'0' != expected {
        return Err(Gs1Error::CheckDigit {
            key: name,
            expected,
        });
    }
    Ok(text.to_owned())
}

/// A trade item number, always held as 14 digits (GTIN-8, -12 and -13 are left-padded).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Gtin(String);

impl Gtin {
    pub fn parse(raw: &str) -> Result<Self, Gs1Error> {
        key("GTIN", raw, &[8, 12, 13, 14]).map(|t| Self(format!("{t:0>14}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A Global Location Number: 13 digits. Medina's sites carry one each (field 414).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Gln(String);

impl Gln {
    pub fn parse(raw: &str) -> Result<Self, Gs1Error> {
        key("GLN", raw, &[13]).map(Self)
    }

    /// The GLN for `location_reference` under `prefix`, with its check digit.
    pub fn build(prefix: &CompanyPrefix, location_reference: u64) -> Result<Self, Gs1Error> {
        let width = 12 - prefix.as_str().len();
        let reference = format!("{location_reference:0width$}");
        if reference.len() != width {
            return Err(Gs1Error::Invalid(format!(
                "location reference must fit in {width} digits under this prefix"
            )));
        }
        let body = format!("{}{reference}", prefix.as_str());
        let check = check_digit(&body).unwrap_or_default();
        Ok(Self(format!("{body}{check}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_demo(&self) -> bool {
        self.0.starts_with(DEMO_PREFIX)
    }
}

/// A Serial Shipping Container Code: 18 digits, one per pallet or box (field 00).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sscc(String);

impl Sscc {
    pub fn parse(raw: &str) -> Result<Self, Gs1Error> {
        key("SSCC", raw, &[18]).map(Self)
    }

    /// Extension digit, company prefix, serial reference, check digit (rule 6: the serial comes
    /// from a locked counter that only moves up; this only lays out the digits).
    pub fn build(extension: u8, prefix: &CompanyPrefix, serial: u64) -> Result<Self, Gs1Error> {
        if extension > 9 {
            return Err(Gs1Error::Invalid("extension digit must be 0-9".into()));
        }
        let width = 16 - prefix.as_str().len();
        let reference = format!("{serial:0width$}");
        if reference.len() != width {
            return Err(Gs1Error::Invalid(format!(
                "serial {serial} does not fit in {width} digits under this prefix"
            )));
        }
        let body = format!("{extension}{}{reference}", prefix.as_str());
        let check = check_digit(&body).unwrap_or_default();
        Ok(Self(format!("{body}{check}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A GS1 company prefix: 6-12 digits, issued by GS1 Kenya (real Kenyan ones begin with 616).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CompanyPrefix(String);

impl CompanyPrefix {
    pub fn parse(raw: &str) -> Result<Self, Gs1Error> {
        let text = raw.trim();
        if !all_digits(text) || !(6..=12).contains(&text.len()) {
            return Err(Gs1Error::Length {
                key: "company prefix",
                expected: "6-12".into(),
            });
        }
        Ok(Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_demo(&self) -> bool {
        self.0.starts_with(DEMO_PREFIX)
    }
}

/// What a field holds, for checking its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Content {
    /// Digits, ending in a GS1 check digit.
    Key,
    /// YYMMDD.
    Date,
    Digits,
    /// The GS1 82-character set.
    Text,
}

/// One application identifier: its digits, its name, and its length rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ai {
    pub code: &'static str,
    pub title: &'static str,
    /// Exact length when `fixed`, otherwise the most characters.
    pub length: usize,
    pub fixed: bool,
    content: Content,
}

const fn ai(
    code: &'static str,
    title: &'static str,
    length: usize,
    fixed: bool,
    content: Content,
) -> Ai {
    Ai {
        code,
        title,
        length,
        fixed,
        content,
    }
}

/// The fields Medina reads and prints (GS1 General Specifications, section 3). A scan holding
/// any other field is refused by name, never guessed at.
const AIS: &[Ai] = &[
    ai("00", "SSCC", 18, true, Content::Key),
    ai("01", "GTIN", 14, true, Content::Key),
    ai("02", "CONTENT", 14, true, Content::Key),
    ai("10", "BATCH/LOT", 20, false, Content::Text),
    ai("11", "PROD DATE", 6, true, Content::Date),
    ai("13", "PACK DATE", 6, true, Content::Date),
    ai("15", "BEST BEFORE", 6, true, Content::Date),
    ai("16", "SELL BY", 6, true, Content::Date),
    ai("17", "USE BY", 6, true, Content::Date),
    ai("20", "VARIANT", 2, true, Content::Digits),
    ai("21", "SERIAL", 20, false, Content::Text),
    ai("22", "CPV", 20, false, Content::Text),
    ai("30", "VAR. COUNT", 8, false, Content::Digits),
    ai("37", "COUNT", 8, false, Content::Digits),
    ai("240", "ADDITIONAL ID", 30, false, Content::Text),
    ai("241", "CUST. PART No.", 30, false, Content::Text),
    ai("250", "SECONDARY SERIAL", 30, false, Content::Text),
    ai("254", "GLN EXTENSION COMPONENT", 20, false, Content::Text),
    ai("400", "ORDER NUMBER", 30, false, Content::Text),
    ai("401", "GINC", 30, false, Content::Text),
    ai("402", "GSIN", 17, true, Content::Key),
    ai("403", "ROUTE", 30, false, Content::Text),
    ai("410", "SHIP TO LOC", 13, true, Content::Key),
    ai("411", "BILL TO", 13, true, Content::Key),
    ai("412", "PURCHASE FROM", 13, true, Content::Key),
    ai("413", "SHIP FOR LOC", 13, true, Content::Key),
    ai("414", "LOC No.", 13, true, Content::Key),
    ai("415", "PAY TO", 13, true, Content::Key),
    ai("416", "PROD/SERV LOC", 13, true, Content::Key),
    ai("422", "ORIGIN", 3, true, Content::Digits),
    ai("7003", "EXPIRY TIME", 10, true, Content::Digits),
    ai("710", "NHRN PZN", 20, false, Content::Text),
    ai("711", "NHRN CIP", 20, false, Content::Text),
    ai("712", "NHRN CN", 20, false, Content::Text),
    ai("713", "NHRN DRN", 20, false, Content::Text),
    ai("714", "NHRN AIM", 20, false, Content::Text),
];

/// The identifier `code`, if Medina knows it.
pub fn find_ai(code: &str) -> Option<&'static Ai> {
    AIS.iter().find(|a| a.code == code)
}

/// GS1's encodable character set 82 (General Specifications figure 7.11-1).
fn gs1_text(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_ascii_alphanumeric() || "!\"%&'()*+,-./:;<=>?_".contains(c))
}

/// A YYMMDD date as printed, and the day it means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gs1Date {
    pub year: i32,
    pub month: Month,
    /// `None` when printed as `00`: the last day of the month.
    pub day: Option<u8>,
}

impl Gs1Date {
    /// `yymmdd` against `reference_year` (normally this year): GS1's sliding century, so a
    /// year 51 or more ahead is read in the century before and 50 or more behind in the next.
    pub fn parse(yymmdd: &str, reference_year: i32) -> Result<Self, String> {
        if yymmdd.len() != 6 || !all_digits(yymmdd) {
            return Err("must be a date as YYMMDD".into());
        }
        let n = |r: std::ops::Range<usize>| yymmdd[r].parse::<i32>().unwrap_or_default();
        let (yy, mm, dd) = (n(0..2), n(2..4), n(4..6));
        let mut year = reference_year - reference_year.rem_euclid(100) + yy;
        let ahead = year - reference_year;
        if ahead >= 51 {
            year -= 100;
        } else if ahead <= -50 {
            year += 100;
        }
        let month = u8::try_from(mm)
            .ok()
            .and_then(|m| Month::try_from(m).ok())
            .ok_or("has no month like that")?;
        let day = if dd == 0 {
            None
        } else {
            let d = u8::try_from(dd).map_err(|_| "has no day like that")?;
            Date::from_calendar_date(year, month, d).map_err(|_| "has no day like that")?;
            Some(d)
        };
        Ok(Self { year, month, day })
    }

    /// The day meant: a `00` day is the month's last.
    pub fn date(&self) -> Date {
        let day = self.day.unwrap_or_else(|| self.month.length(self.year));
        Date::from_calendar_date(self.year, self.month, day).unwrap_or(Date::MIN)
    }
}

/// One field of an element string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub ai: &'static Ai,
    pub value: String,
}

/// A parsed element string: the fields in the order they were read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElementString {
    pub elements: Vec<Element>,
}

impl ElementString {
    /// The value of field `ai`, if present.
    pub fn get(&self, ai: &str) -> Option<&str> {
        self.elements
            .iter()
            .find(|e| e.ai.code == ai)
            .map(|e| e.value.as_str())
    }

    pub fn gtin(&self) -> Option<Gtin> {
        self.get("01")
            .or_else(|| self.get("02"))
            .map(|v| Gtin(v.to_owned()))
    }

    pub fn sscc(&self) -> Option<Sscc> {
        self.get("00").map(|v| Sscc(v.to_owned()))
    }

    pub fn lot(&self) -> Option<&str> {
        self.get("10")
    }

    pub fn serial(&self) -> Option<&str> {
        self.get("21")
    }

    /// The expiry (field 17) as printed and as resolved against `reference_year`.
    pub fn expiry(&self, reference_year: i32) -> Option<(String, Date)> {
        let raw = self.get("17")?;
        let date = Gs1Date::parse(raw, reference_year).ok()?.date();
        Some((raw.to_owned(), date))
    }

    /// Human-readable text: `(01)09521234001010(17)271130`.
    pub fn to_human(&self) -> String {
        self.elements
            .iter()
            .map(|e| format!("({}){}", e.ai.code, e.value))
            .collect()
    }

    /// What a barcode encodes after the leading FNC1: a group separator ends every
    /// variable-length field except the last.
    pub fn to_raw(&self) -> String {
        let mut out = String::new();
        let last = self.elements.len().saturating_sub(1);
        for (i, e) in self.elements.iter().enumerate() {
            out.push_str(e.ai.code);
            out.push_str(&e.value);
            if !e.ai.fixed && i < last {
                out.push(GROUP_SEPARATOR);
            }
        }
        out
    }
}

fn field_error(ai: &Ai, message: impl Into<String>) -> Gs1Error {
    Gs1Error::Field {
        ai: ai.code.to_owned(),
        message: message.into(),
    }
}

/// Checks one value against its identifier.
fn check_value(ai: &'static Ai, value: &str) -> Result<(), Gs1Error> {
    let len = value.chars().count();
    if len == 0 || (ai.fixed && len != ai.length) || len > ai.length {
        let rule = if ai.fixed {
            format!("must be {} characters", ai.length)
        } else {
            format!("must be 1-{} characters", ai.length)
        };
        return Err(field_error(ai, format!("{} {rule}", ai.title)));
    }
    match ai.content {
        Content::Key => {
            if !all_digits(value) {
                return Err(field_error(ai, format!("{} must be digits", ai.title)));
            }
            if !check_digit_ok(value) {
                let expected = check_digit(&value[..value.len() - 1]).unwrap_or_default();
                return Err(field_error(
                    ai,
                    format!(
                        "{} check digit is wrong: the last digit should be {expected}",
                        ai.title
                    ),
                ));
            }
        }
        Content::Date => {
            // The century does not matter for checking month and day; 2000 is a leap year,
            // so 29 February is accepted here and resolved properly later.
            Gs1Date::parse(value, 2000)
                .map_err(|m| field_error(ai, format!("{} {m}", ai.title)))?;
        }
        Content::Digits => {
            if !all_digits(value) {
                return Err(field_error(ai, format!("{} must be digits", ai.title)));
            }
        }
        Content::Text => {
            if !gs1_text(value) {
                return Err(field_error(
                    ai,
                    format!("{} holds a character GS1 does not allow", ai.title),
                ));
            }
        }
    }
    Ok(())
}

fn push(out: &mut ElementString, ai: &'static Ai, value: String) -> Result<(), Gs1Error> {
    check_value(ai, &value)?;
    if let Some(prior) = out.get(ai.code) {
        if prior != value {
            return Err(Gs1Error::Conflict {
                ai: ai.code.to_owned(),
            });
        }
        return Ok(());
    }
    out.elements.push(Element { ai, value });
    Ok(())
}

/// Identifier at the start of `s`: AIs are prefix-free, so the first 2-, 3- or 4-digit match
/// is the only one.
fn ai_at(s: &str) -> Option<&'static Ai> {
    (2..=4)
        .filter(|&n| s.len() >= n && s.is_char_boundary(n))
        .find_map(|n| find_ai(&s[..n]))
}

/// Parses what a scanner sent, or what a person typed:
///
/// - human-readable, `(01)09521234001010(17)271130(10)PCM2611T`;
/// - raw, `010952123400101017271130` + `10PCM2611T`, with ASCII 29 after variable fields, with or
///   without a symbology identifier such as `]C1` or `]d2` and a leading FNC1.
pub fn parse(input: &str) -> Result<ElementString, Gs1Error> {
    let text = input.trim_matches(|c: char| c.is_whitespace());
    let text = ["]C1", "]d2", "]Q3", "]e0", "]J1"]
        .iter()
        .find_map(|id| text.strip_prefix(id))
        .unwrap_or(text);
    let text = text.trim_start_matches(GROUP_SEPARATOR);
    if text.is_empty() {
        return Err(Gs1Error::Empty);
    }
    let mut out = ElementString::default();
    if text.starts_with('(') {
        parse_human(text, &mut out)?;
    } else {
        parse_raw(text, &mut out)?;
    }
    Ok(out)
}

fn parse_human(text: &str, out: &mut ElementString) -> Result<(), Gs1Error> {
    let mut rest = text;
    let mut at = 0;
    while !rest.is_empty() {
        let Some(after) = rest.strip_prefix('(') else {
            return Err(Gs1Error::UnknownAi { at: at + 1 });
        };
        let close = after.find(')').ok_or(Gs1Error::UnknownAi { at: at + 1 })?;
        let code = &after[..close];
        let ai = find_ai(code).ok_or(Gs1Error::UnknownAi { at: at + 1 })?;
        let body = &after[close + 1..];
        let end = if ai.fixed {
            // Exactly its length; the next field (if any) must start right after.
            body.char_indices()
                .nth(ai.length)
                .map_or(body.len(), |(i, _)| i)
        } else {
            // A value runs to the next "(" that opens a known AI; brackets are legal in lots.
            body.match_indices('(')
                .map(|(i, _)| i)
                .find(|&i| {
                    body[i + 1..]
                        .find(')')
                        .is_some_and(|c| find_ai(&body[i + 1..i + 1 + c]).is_some())
                })
                .unwrap_or(body.len())
        };
        push(out, ai, body[..end].to_owned())?;
        at += 2 + close + end;
        rest = &body[end..];
    }
    Ok(())
}

fn parse_raw(text: &str, out: &mut ElementString) -> Result<(), Gs1Error> {
    let mut pos = 0;
    while pos < text.len() {
        if text[pos..].starts_with(GROUP_SEPARATOR) {
            pos += GROUP_SEPARATOR.len_utf8();
            continue;
        }
        let ai = ai_at(&text[pos..]).ok_or(Gs1Error::UnknownAi { at: pos + 1 })?;
        let start = pos + ai.code.len();
        let end = if ai.fixed {
            let end = start + ai.length;
            if end > text.len() || !text.is_char_boundary(end) {
                return Err(field_error(ai, format!("{} is cut short", ai.title)));
            }
            end
        } else {
            let limit = text[start..]
                .find(GROUP_SEPARATOR)
                .map_or(text.len(), |i| start + i);
            if limit - start > ai.length {
                return Err(field_error(
                    ai,
                    format!(
                        "{} is longer than {} characters: is a group separator (FNC1) missing?",
                        ai.title, ai.length
                    ),
                ));
            }
            limit
        };
        push(out, ai, text[start..end].to_owned())?;
        pos = end;
    }
    Ok(())
}

/// Builds an element string from `(ai, value)` pairs, checking each one as a scan would.
pub fn build(fields: &[(&str, &str)]) -> Result<ElementString, Gs1Error> {
    let mut out = ElementString::default();
    for (code, value) in fields {
        let ai = find_ai(code).ok_or_else(|| Gs1Error::Field {
            ai: (*code).to_owned(),
            message: "is not a field Medina prints".into(),
        })?;
        push(&mut out, ai, (*value).to_owned())?;
    }
    if out.elements.is_empty() {
        return Err(Gs1Error::Empty);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_digits_match_the_plan_examples() {
        // Plan section 5 and 16: every demo GLN, GTIN and SSCC has a valid check digit.
        for gln in [
            "9521234000013",
            "9521234000112",
            "9521234000129",
            "9521234000136",
            "9521234000143",
            "9521234000150",
            "9521234000167",
            "9521234000174",
            "9521234000181",
            "9521234000198",
            "9521234000204",
            "9521234000211",
        ] {
            assert!(Gln::parse(gln).is_ok(), "{gln}");
        }
        assert_eq!(
            Gtin::parse("09521234001010").unwrap().as_str(),
            "09521234001010"
        );
        assert!(Gtin::parse("19521234001017").is_ok());
        assert!(Sscc::parse("395212340000010013").is_ok());
        assert_eq!(check_digit("952123400001"), Some(3));
    }

    #[test]
    fn a_wrong_check_digit_says_which_digit_was_expected() {
        assert_eq!(
            Gln::parse("9521234000014").unwrap_err(),
            Gs1Error::CheckDigit {
                key: "GLN",
                expected: 3
            }
        );
        assert_eq!(
            Gln::parse("952123400001").unwrap_err().to_string(),
            "GLN must be 13 digits"
        );
        assert!(Gtin::parse("09521234001011").is_err());
        assert!(Sscc::parse("395212340000010014").is_err());
    }

    #[test]
    fn short_gtins_are_padded_to_fourteen() {
        assert_eq!(
            Gtin::parse("9521234001010").unwrap().as_str(),
            "09521234001010"
        );
        assert_eq!(
            Gtin::parse(" 96385074 ").unwrap().as_str(),
            "00000096385074"
        );
    }

    #[test]
    fn sscc_and_gln_are_built_from_prefix_and_serial() {
        let prefix = CompanyPrefix::parse("9521234").unwrap();
        assert!(prefix.is_demo());
        assert_eq!(
            Sscc::build(3, &prefix, 1001).unwrap().as_str(),
            "395212340000010013"
        );
        assert_eq!(Gln::build(&prefix, 1).unwrap().as_str(), "9521234000013");
        assert_eq!(Gln::build(&prefix, 21).unwrap().as_str(), "9521234000211");
        assert!(Sscc::build(10, &prefix, 1).is_err());
        assert!(Sscc::build(3, &prefix, 1_000_000_000).is_err());
        assert!(CompanyPrefix::parse("12345").is_err());
        assert!(!CompanyPrefix::parse("6161234").unwrap().is_demo());
    }

    #[test]
    fn human_readable_strings_parse_by_field() {
        let e = parse("(02)19521234001017(17)271130(37)36(10)PCM2611T").unwrap();
        assert_eq!(e.get("02"), Some("19521234001017"));
        assert_eq!(e.get("37"), Some("36"));
        assert_eq!(e.lot(), Some("PCM2611T"));
        assert_eq!(
            e.expiry(2026),
            Some((
                "271130".into(),
                Date::from_calendar_date(2027, Month::November, 30).unwrap()
            ))
        );
        assert_eq!(
            e.to_human(),
            "(02)19521234001017(17)271130(37)36(10)PCM2611T"
        );
        let zone = parse("(414)9521234000013(254)H1-QUAR").unwrap();
        assert_eq!(zone.get("254"), Some("H1-QUAR"));
    }

    #[test]
    fn raw_scans_use_the_group_separator_after_variable_fields() {
        let raw = "]d2010952123400101010PCM2611T\u{1d}17271130";
        let e = parse(raw).unwrap();
        assert_eq!(e.gtin().unwrap().as_str(), "09521234001010");
        assert_eq!(e.lot(), Some("PCM2611T"));
        assert_eq!(e.get("17"), Some("271130"));
        assert_eq!(e.to_raw(), "010952123400101010PCM2611T\u{1d}17271130");
        // Fixed fields need no separator; a leading FNC1 is ignored.
        let e = parse("\u{1d}00395212340000010013").unwrap();
        assert_eq!(e.sscc().unwrap().as_str(), "395212340000010013");
        // Without the separator the lot swallows the rest and is refused, never guessed.
        let err = parse("010952123400101010PCM2611T172711301234567890").unwrap_err();
        assert!(err.to_string().contains("group separator"), "{err}");
    }

    #[test]
    fn bad_fields_are_refused_with_a_reason() {
        assert!(matches!(
            parse("(01)09521234001011"),
            Err(Gs1Error::Field { .. })
        ));
        assert!(matches!(parse("(99)ABC"), Err(Gs1Error::UnknownAi { .. })));
        assert!(matches!(parse("(17)271331"), Err(Gs1Error::Field { .. })));
        assert!(matches!(parse("(10)PCM 2611"), Err(Gs1Error::Field { .. })));
        assert!(matches!(
            parse("(10)A(10)B"),
            Err(Gs1Error::Conflict { .. })
        ));
        assert_eq!(parse("  "), Err(Gs1Error::Empty));
        assert!(matches!(parse("9912"), Err(Gs1Error::UnknownAi { at: 1 })));
    }

    #[test]
    fn a_zero_day_is_the_last_day_of_the_month() {
        let d = Gs1Date::parse("280200", 2026).unwrap();
        assert_eq!(d.day, None);
        assert_eq!(
            d.date(),
            Date::from_calendar_date(2028, Month::February, 29).unwrap()
        );
        assert_eq!(
            Gs1Date::parse("271100", 2026).unwrap().date(),
            Date::from_calendar_date(2027, Month::November, 30).unwrap()
        );
        assert!(Gs1Date::parse("271301", 2026).is_err());
        assert!(Gs1Date::parse("270230", 2026).is_err());
    }

    #[test]
    fn the_century_slides_around_this_year() {
        assert_eq!(Gs1Date::parse("760101", 2026).unwrap().year, 2076);
        assert_eq!(Gs1Date::parse("770101", 2026).unwrap().year, 1977);
        assert_eq!(Gs1Date::parse("990101", 2026).unwrap().year, 1999);
        assert_eq!(Gs1Date::parse("010101", 2098).unwrap().year, 2101);
    }

    #[test]
    fn built_strings_are_checked_like_scans() {
        let ship = build(&[("410", "9521234000112")]).unwrap();
        assert_eq!(ship.to_human(), "(410)9521234000112");
        assert!(build(&[("410", "9521234000113")]).is_err());
        assert!(build(&[("999", "x")]).is_err());
        assert!(build(&[]).is_err());
        let contents = build(&[
            ("02", "19521234001017"),
            ("17", "271130"),
            ("37", "36"),
            ("10", "PCM2611T"),
        ])
        .unwrap();
        assert_eq!(
            contents.to_raw(),
            "0219521234001017172711303736\u{1d}10PCM2611T"
        );
    }
}
