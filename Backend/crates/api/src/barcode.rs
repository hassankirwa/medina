//! Barcodes for printed labels (warehouse plan section 7, "Labels Medina prints"):
//!
//! - Code 128 for bin codes, and GS1-128 (Code 128 with FNC1) for ship-to and SSCC labels;
//! - GS1 DataMatrix for zone signs, through the `datamatrix` crate.
//!
//! The output is module widths (Code 128) or dark cells (DataMatrix); `label_pdf` draws them.

use medina_domain::gs1::GROUP_SEPARATOR;

/// Bar and space widths, in modules, of Code 128 values 0–105; the stop pattern follows.
const PATTERNS: [&str; 106] = [
    "212222", "222122", "222221", "121223", "121322", "131222", "122213", "122312", "132212",
    "221213", "221312", "231212", "112232", "122132", "122231", "113222", "123122", "123221",
    "223211", "221132", "221231", "213212", "223112", "312131", "311222", "321122", "321221",
    "312212", "322112", "322211", "212123", "212321", "232121", "111323", "131123", "131321",
    "112313", "132113", "132311", "211313", "231113", "231311", "112133", "112331", "132131",
    "113123", "113321", "133121", "313121", "211331", "231131", "213113", "213311", "213131",
    "311123", "311321", "331121", "312113", "312311", "332111", "314111", "221411", "431111",
    "111224", "111422", "121124", "121421", "141122", "141221", "112214", "112412", "122114",
    "122411", "142112", "142211", "241211", "221114", "413111", "241112", "134111", "111242",
    "121142", "121241", "114212", "124112", "124211", "411212", "421112", "421211", "212141",
    "214121", "412121", "111143", "111341", "131141", "114113", "114311", "411113", "411311",
    "113141", "114131", "311141", "411131", "211412", "211214", "211232",
];
const STOP: &str = "2331112";
const START_B: u8 = 104;
const START_C: u8 = 105;
const CODE_B: u8 = 100;
const CODE_C: u8 = 99;
const FNC1: u8 = 102;

/// The quiet zone each side of a Code 128 symbol, in modules.
pub const QUIET: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Char(u8),
    Fnc1,
}

/// Code 128 values for `text` (printable ASCII); with `gs1`, an FNC1 follows the start and
/// every group separator becomes FNC1. Digits go in code set C where that is shorter.
pub fn code128_values(text: &str, gs1: bool) -> Result<Vec<u8>, String> {
    let mut items = Vec::new();
    if gs1 {
        items.push(Item::Fnc1);
    }
    for c in text.chars() {
        if c == GROUP_SEPARATOR && gs1 {
            items.push(Item::Fnc1);
        } else if (' '..='~').contains(&c) {
            items.push(Item::Char(c as u8));
        } else {
            return Err(format!("cannot print {c:?} in Code 128"));
        }
    }
    let digits_at = |i: usize| {
        items[i..]
            .iter()
            .take_while(|it| matches!(it, Item::Char(b) if b.is_ascii_digit()))
            .count()
    };
    let first_char = items.iter().position(|it| matches!(it, Item::Char(_)));
    let start_c = first_char.is_some_and(|i| {
        let run = digits_at(i);
        run >= 4 || (run >= 2 && run % 2 == 0 && i + run == items.len())
    });
    let mut out = vec![if start_c { START_C } else { START_B }];
    let mut in_c = start_c;
    let mut i = 0;
    while i < items.len() {
        match items[i] {
            Item::Fnc1 => {
                out.push(FNC1);
                i += 1;
            }
            Item::Char(_) if in_c => {
                if digits_at(i) >= 2 {
                    let (Item::Char(a), Item::Char(b)) = (items[i], items[i + 1]) else {
                        unreachable!()
                    };
                    out.push((a - b'0') * 10 + (b - b'0'));
                    i += 2;
                } else {
                    out.push(CODE_B);
                    in_c = false;
                }
            }
            Item::Char(b) => {
                let run = digits_at(i);
                if run >= 4 && run % 2 == 0 {
                    out.push(CODE_C);
                    in_c = true;
                } else {
                    out.push(b - 32);
                    i += 1;
                }
            }
        }
    }
    let check = out
        .iter()
        .enumerate()
        .map(|(i, v)| u32::from(*v) * (i as u32).max(1))
        .sum::<u32>()
        % 103;
    out.push(check as u8);
    Ok(out)
}

/// Bar and space widths in modules, starting with a bar, from start to stop (no quiet zone).
pub fn code128_widths(text: &str, gs1: bool) -> Result<Vec<u8>, String> {
    let values = code128_values(text, gs1)?;
    let mut widths = Vec::with_capacity(values.len() * 6 + 7);
    for v in values {
        widths.extend(PATTERNS[v as usize].bytes().map(|b| b - b'0'));
    }
    widths.extend(STOP.bytes().map(|b| b - b'0'));
    Ok(widths)
}

/// A DataMatrix as dark cells (x, y) from the top left, with its width and height in cells.
pub type DataMatrixCells = (Vec<(usize, usize)>, usize, usize);

/// A GS1 DataMatrix of an element string in raw form (group separators between
/// variable-length fields, as `ElementString::to_raw` gives): the dark cells as (x, y) from
/// the top left, and the symbol's side in cells.
pub fn gs1_datamatrix(raw: &str) -> Result<DataMatrixCells, String> {
    use datamatrix::{DataMatrix, Segment, SymbolList};
    let mut segments = vec![Segment::Fnc1];
    let parts: Vec<&str> = raw.split(GROUP_SEPARATOR).collect();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            segments.push(Segment::Fnc1);
        }
        segments.push(Segment::Data(part.as_bytes()));
    }
    let code = DataMatrix::encode_segments(&segments, SymbolList::default())
        .map_err(|e| format!("cannot make a DataMatrix: {e:?}"))?;
    let bitmap = code.bitmap();
    Ok((bitmap.pixels().collect(), bitmap.width(), bitmap.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads widths back to text, checking the check value: the scanner's side.
    fn decode(widths: &[u8]) -> String {
        let symbols: Vec<String> = widths
            .chunks(6)
            .map(|c| c.iter().map(|w| char::from(b'0' + w)).collect())
            .collect();
        // The stop pattern's seven widths fill the last two chunks.
        assert_eq!(symbols[symbols.len() - 2..].concat(), STOP);
        let mut values: Vec<u8> = symbols[..symbols.len() - 2]
            .iter()
            .map(|s| {
                PATTERNS
                    .iter()
                    .position(|p| p == s)
                    .expect("a known symbol") as u8
            })
            .collect();
        assert_eq!(widths.len() % 6, 1);
        let check = values.pop().unwrap();
        let sum: u32 = values
            .iter()
            .enumerate()
            .map(|(i, v)| u32::from(*v) * (i as u32).max(1))
            .sum();
        assert_eq!(sum % 103, u32::from(check), "check value");
        let mut out = String::new();
        let mut in_c = values[0] == START_C;
        for &v in &values[1..] {
            match (v, in_c) {
                (FNC1, _) => out.push(GROUP_SEPARATOR),
                (CODE_B, true) => in_c = false,
                (CODE_C, false) => in_c = true,
                (v, true) => out.push_str(&format!("{v:02}")),
                (v, false) => out.push(char::from(v + 32)),
            }
        }
        out
    }

    #[test]
    fn every_pattern_is_eleven_modules_with_even_bars() {
        for (i, p) in PATTERNS.iter().enumerate() {
            let w: Vec<u32> = p.bytes().map(|b| u32::from(b - b'0')).collect();
            assert_eq!(w.iter().sum::<u32>(), 11, "value {i}");
            assert_eq!((w[0] + w[2] + w[4]) % 2, 0, "value {i} bar parity");
            assert_eq!(
                PATTERNS.iter().filter(|q| *q == p).count(),
                1,
                "value {i} repeats"
            );
        }
        assert_eq!(STOP.bytes().map(|b| u32::from(b - b'0')).sum::<u32>(), 13);
    }

    #[test]
    fn a_bin_code_reads_back_exactly() {
        for code in ["H2-BULK-A03-2B", "NBO-PICK-A01-1A", "H3-PICK-J12-5C"] {
            let widths = code128_widths(code, false).unwrap();
            assert_eq!(decode(&widths), code);
        }
        // Set B throughout: "H2-BULK-A03-2B" is start, 14 characters, check.
        assert_eq!(code128_values("H2-BULK-A03-2B", false).unwrap().len(), 16);
    }

    #[test]
    fn gs1_128_uses_set_c_and_fnc1() {
        let v = code128_values("00395212340000010013", true).unwrap();
        assert_eq!(&v[..3], &[START_C, FNC1, 0]);
        // Start, FNC1, ten digit pairs, check.
        assert_eq!(v.len(), 13);
        let widths = code128_widths("00395212340000010013", true).unwrap();
        assert_eq!(decode(&widths), "\u{1d}00395212340000010013");
        let mixed = format!("0219521234001017{GROUP_SEPARATOR}10PCM2611T");
        let widths = code128_widths(&mixed, true).unwrap();
        assert_eq!(decode(&widths), format!("\u{1d}{mixed}"));
    }

    #[test]
    fn a_zone_sign_datamatrix_reads_back() {
        let raw = format!("4149521234000013{}", "254H1-QUAR");
        let (cells, w, h) = gs1_datamatrix(&raw).unwrap();
        let mut pixels = vec![false; w * h];
        for (x, y) in cells {
            pixels[y * w + x] = true;
        }
        let back = datamatrix::DataMatrix::decode(&pixels, w).unwrap();
        assert_eq!(String::from_utf8(back).unwrap(), raw);
    }

    #[test]
    fn unprintable_text_is_refused() {
        assert!(code128_values("café", false).is_err());
    }
}
