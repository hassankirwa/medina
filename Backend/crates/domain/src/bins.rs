//! Zones and bins (warehouse plan section 6, Phase 2): the bin code format, zone types and the
//! bin generator. The generator takes ranges, never a fixed file: the racks change after the
//! site is measured. [`hq_layout`] is the plan's planning layout, offered as a starting point
//! that people edit before generating.
//!
//! - HQ codes: `H2-BULK-A03-2B` = hall, zone, aisle + bay, level + position.
//! - Branch codes: `NBO-PICK-A01-1A` = site code in place of the hall.
//! - Letters I and O are never used for aisles or positions.
//! - Codes are at most 15 characters, inside GS1 field 254's 20.
//! - A code that stock has used is permanent: bins are retired, never renamed or reused.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::catalogue::catalogue_enum;

catalogue_enum!(
    /// What a zone is for (plan section 6, "Zone type"). `Unsorted` marks a location from
    /// before Phase 2 whose real bins are not known yet.
    ZoneType, "zone_type" {
        Receiving => "receiving",
        Quarantine => "quarantine",
        Cold => "cold",
        Staging => "staging",
        Hold => "hold",
        Returns => "returns",
        Blocked => "blocked",
        Dispatch => "dispatch",
        Bulk => "bulk",
        Transfer => "transfer",
        Pick => "pick",
        Controlled => "controlled",
        Packing => "packing",
        Unsorted => "unsorted",
    }
);

impl ZoneType {
    /// Plain words for screens and labels.
    pub const fn label(self) -> &'static str {
        match self {
            ZoneType::Receiving => "Receiving",
            ZoneType::Quarantine => "Quarantine",
            ZoneType::Cold => "Cold room",
            ZoneType::Staging => "Staging",
            ZoneType::Hold => "On hold",
            ZoneType::Returns => "Returns",
            ZoneType::Blocked => "Blocked stock",
            ZoneType::Dispatch => "Dispatch",
            ZoneType::Bulk => "Pallet racks",
            ZoneType::Transfer => "Transfer",
            ZoneType::Pick => "Pick shelves",
            ZoneType::Controlled => "Controlled drugs",
            ZoneType::Packing => "Pack and check",
            ZoneType::Unsorted => "Unsorted",
        }
    }
}

/// The longest bin code (plan section 6).
pub const MAX_CODE_LEN: usize = 15;
/// The most bins one generator run may make: the whole HQ plan is 2,101.
pub const MAX_BINS_PER_RUN: usize = 5000;

/// Why a bin code or range was refused. `field` names the request field.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{field}: {message}")]
pub struct BinError {
    pub field: String,
    pub message: String,
}

fn err(field: impl Into<String>, message: impl Into<String>) -> BinError {
    BinError {
        field: field.into(),
        message: message.into(),
    }
}

/// A letter allowed for an aisle or a position: A–Z without I and O.
pub fn bin_letter_ok(c: char) -> bool {
    c.is_ascii_uppercase() && c != 'I' && c != 'O'
}

/// Where a site's codes start: a hall at HQ, the site code at a branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SitePrefix {
    /// The main warehouse: codes start with the hall, `H1`–`H9`.
    Hq,
    /// A branch: codes start with its three-letter site code (D18).
    Branch(String),
}

impl SitePrefix {
    /// A branch prefix: three capital letters.
    pub fn branch(site_code: &str) -> Result<Self, BinError> {
        let code = site_code.trim().to_ascii_uppercase();
        if code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) {
            Ok(Self::Branch(code))
        } else {
            Err(err(
                "branch_id",
                "the branch needs a three-letter site code before it gets bins (Settings, Compliance and codes)",
            ))
        }
    }
}

/// A parsed bin code.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BinCode {
    /// `H2` at HQ, `NBO` at a branch.
    pub prefix: String,
    pub zone: String,
    pub aisle: char,
    pub bay: u8,
    pub level: u8,
    pub position: char,
}

impl BinCode {
    /// Reads `H2-BULK-A03-2B` or `NBO-PICK-A01-1A`.
    pub fn parse(raw: &str) -> Result<Self, BinError> {
        let code = raw.trim().to_ascii_uppercase();
        let bad = || {
            err(
                "code",
                "is not a bin code such as H2-BULK-A03-2B or NBO-PICK-A01-1A",
            )
        };
        let parts: Vec<&str> = code.split('-').collect();
        let [prefix, zone, aisle_bay, level_pos] = parts.as_slice() else {
            return Err(bad());
        };
        let hall = prefix.len() == 2
            && prefix.starts_with('H')
            && matches!(prefix.as_bytes()[1], b'1'..=b'9');
        let site = prefix.len() == 3 && prefix.bytes().all(|b| b.is_ascii_uppercase());
        if !(hall || site) || zone.len() != 4 || !zone.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(bad());
        }
        let mut ab = aisle_bay.chars();
        let aisle = ab.next().filter(|c| bin_letter_ok(*c)).ok_or_else(bad)?;
        let bay: String = ab.collect();
        if bay.len() != 2 || !bay.bytes().all(|b| b.is_ascii_digit()) {
            return Err(bad());
        }
        let mut lp = level_pos.chars();
        let level = lp
            .next()
            .and_then(|c| c.to_digit(10))
            .filter(|d| *d >= 1)
            .ok_or_else(bad)?;
        let position = lp.next().filter(|c| bin_letter_ok(*c)).ok_or_else(bad)?;
        if lp.next().is_some() {
            return Err(bad());
        }
        Ok(Self {
            prefix: (*prefix).to_owned(),
            zone: (*zone).to_owned(),
            aisle,
            bay: bay.parse().map_err(|_| bad())?,
            level: level as u8,
            position,
        })
    }

    /// The hall number at HQ (`H2` → 2); `None` at a branch.
    pub fn hall(&self) -> Option<u8> {
        self.prefix
            .strip_prefix('H')
            .filter(|_| self.prefix.len() == 2)
            .and_then(|d| d.parse().ok())
    }

    /// The zone as the GLN extension prints it (field 254): `H1-QUAR`, `NBO-PICK`.
    pub fn zone_extension(&self) -> String {
        format!("{}-{}", self.prefix, self.zone)
    }

    /// The aisle a sign names: `H3-PICK-A`.
    pub fn aisle_code(&self) -> String {
        format!("{}-{}-{}", self.prefix, self.zone, self.aisle)
    }
}

impl fmt::Display for BinCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}-{}-{}{:02}-{}{}",
            self.prefix, self.zone, self.aisle, self.bay, self.level, self.position
        )
    }
}

/// One range for the generator: every combination of its aisles, bays, levels and positions.
/// Letters are lists and spans, such as `A-C`, `A-H,J` or `A,B`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinRange {
    /// Four capital letters, such as `PICK`.
    pub zone: String,
    pub zone_type: ZoneType,
    /// The hall at HQ (1–9); none at a branch.
    #[serde(default)]
    pub hall: Option<u8>,
    pub aisles: String,
    pub bay_from: u8,
    pub bay_to: u8,
    #[serde(default = "one")]
    pub level_from: u8,
    #[serde(default = "one")]
    pub level_to: u8,
    #[serde(default = "letter_a")]
    pub positions: String,
    /// Bins made inactive at once, by the end of their code: `A05-1A`.
    #[serde(default)]
    pub inactive: Vec<String>,
    /// One product per bin.
    #[serde(default)]
    pub single_sku: bool,
    /// The most packs a bin holds, when known.
    #[serde(default)]
    pub max_units: Option<i32>,
}

fn one() -> u8 {
    1
}

fn letter_a() -> String {
    "A".into()
}

/// A bin the generator made, ready to store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedBin {
    pub code: BinCode,
    pub zone_type: ZoneType,
    pub active: bool,
    pub single_sku: bool,
    pub max_units: Option<i32>,
    /// Walking order inside the zone, from 1: aisle, bay, level, position.
    pub pick_sequence: i32,
}

impl GeneratedBin {
    /// The location's name, for lists: "Pick shelves A01, level 1, position A".
    pub fn name(&self) -> String {
        format!(
            "{} {}{:02}, level {}, position {}",
            self.zone_type.label(),
            self.code.aisle,
            self.code.bay,
            self.code.level,
            self.code.position
        )
    }
}

/// Letters from `A-C`, `A-H,J` or `A,B`, in order, without repeats. I and O are refused.
pub fn letters(field: &str, spec: &str) -> Result<Vec<char>, BinError> {
    let mut out = BTreeSet::new();
    let bad = || {
        err(
            field,
            "must be letters or spans such as A-C or A-H,J (never I or O)",
        )
    };
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let chars: Vec<char> = part.to_ascii_uppercase().chars().collect();
        let (from, to) = match chars.as_slice() {
            [c] => (*c, *c),
            [a, '-', b] => (*a, *b),
            _ => return Err(bad()),
        };
        if !from.is_ascii_uppercase() || !to.is_ascii_uppercase() || from > to {
            return Err(bad());
        }
        for c in from..=to {
            if bin_letter_ok(c) {
                out.insert(c);
            } else if from == to {
                // I or O named on its own is a mistake, not a span that passes over it.
                return Err(bad());
            }
        }
    }
    if out.is_empty() {
        return Err(bad());
    }
    Ok(out.into_iter().collect())
}

/// Makes every bin of `ranges` for a site. Refuses a code made twice, a zone given two types,
/// a hall at a branch or none at HQ, and more than [`MAX_BINS_PER_RUN`] bins.
pub fn generate(site: &SitePrefix, ranges: &[BinRange]) -> Result<Vec<GeneratedBin>, BinError> {
    if ranges.is_empty() {
        return Err(err("ranges", "add at least one range"));
    }
    let mut zone_types: BTreeMap<String, ZoneType> = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut sequence: BTreeMap<String, i32> = BTreeMap::new();
    let mut out = Vec::new();
    for (i, r) in ranges.iter().enumerate() {
        let f = |name: &str| format!("ranges[{i}].{name}");
        let zone = r.zone.trim().to_ascii_uppercase();
        if zone.len() != 4 || !zone.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(err(f("zone"), "must be four capital letters, such as PICK"));
        }
        if r.zone_type == ZoneType::Unsorted {
            return Err(err(
                f("zone_type"),
                "unsorted is only for locations from before bins",
            ));
        }
        let prefix = match (site, r.hall) {
            (SitePrefix::Hq, Some(h @ 1..=9)) => format!("H{h}"),
            (SitePrefix::Hq, _) => {
                return Err(err(f("hall"), "the main warehouse needs a hall, 1 to 9"));
            }
            (SitePrefix::Branch(code), None) => code.clone(),
            (SitePrefix::Branch(_), Some(_)) => {
                return Err(err(f("hall"), "a branch has no halls: leave it empty"));
            }
        };
        let key = format!("{prefix}-{zone}");
        match zone_types.get(&key) {
            Some(t) if *t != r.zone_type => {
                return Err(err(
                    f("zone_type"),
                    format!("{key} is already {}", t.as_str()),
                ));
            }
            _ => {
                zone_types.insert(key.clone(), r.zone_type);
            }
        }
        if r.bay_from < 1 || r.bay_from > r.bay_to || r.bay_to > 99 {
            return Err(err(f("bay_to"), "bays run from 01 to 99, first to last"));
        }
        if r.level_from < 1 || r.level_from > r.level_to || r.level_to > 9 {
            return Err(err(f("level_to"), "levels run from 1 to 9, first to last"));
        }
        if r.max_units.is_some_and(|m| m < 1) {
            return Err(err(f("max_units"), "must be at least 1"));
        }
        let aisles = letters(&f("aisles"), &r.aisles)?;
        let positions = letters(&f("positions"), &r.positions)?;
        let inactive: BTreeSet<String> = r
            .inactive
            .iter()
            .map(|s| s.trim().to_ascii_uppercase())
            .collect();
        let mut unused_inactive = inactive.clone();
        for &aisle in &aisles {
            for bay in r.bay_from..=r.bay_to {
                for level in r.level_from..=r.level_to {
                    for &position in &positions {
                        let code = BinCode {
                            prefix: prefix.clone(),
                            zone: zone.clone(),
                            aisle,
                            bay,
                            level,
                            position,
                        };
                        let text = code.to_string();
                        debug_assert!(text.len() <= MAX_CODE_LEN);
                        if !seen.insert(text.clone()) {
                            return Err(err(f("aisles"), format!("{text} is made twice")));
                        }
                        let tail = format!("{aisle}{bay:02}-{level}{position}");
                        unused_inactive.remove(&tail);
                        let n = sequence.entry(key.clone()).or_insert(0);
                        *n += 1;
                        out.push(GeneratedBin {
                            active: !inactive.contains(&tail),
                            code,
                            zone_type: r.zone_type,
                            single_sku: r.single_sku,
                            max_units: r.max_units,
                            pick_sequence: *n,
                        });
                        if out.len() > MAX_BINS_PER_RUN {
                            return Err(err(
                                "ranges",
                                format!("at most {MAX_BINS_PER_RUN} bins in one run"),
                            ));
                        }
                    }
                }
            }
        }
        if let Some(tail) = unused_inactive.into_iter().next() {
            return Err(err(f("inactive"), format!("{tail} is not in this range")));
        }
    }
    Ok(out)
}

/// The groups an aisle sign covers: aisle code, zone type and its first and last bay.
pub fn aisles(bins: &[BinCode]) -> Vec<(String, u8, u8)> {
    let mut map: BTreeMap<String, (u8, u8)> = BTreeMap::new();
    for b in bins {
        let e = map.entry(b.aisle_code()).or_insert((b.bay, b.bay));
        e.0 = e.0.min(b.bay);
        e.1 = e.1.max(b.bay);
    }
    map.into_iter().map(|(k, (a, b))| (k, a, b)).collect()
}

#[allow(clippy::too_many_arguments)]
fn range(
    hall: u8,
    zone: &str,
    zone_type: ZoneType,
    aisles: &str,
    bays: (u8, u8),
    levels: (u8, u8),
    positions: &str,
    single_sku: bool,
) -> BinRange {
    BinRange {
        zone: zone.into(),
        zone_type,
        hall: Some(hall),
        aisles: aisles.into(),
        bay_from: bays.0,
        bay_to: bays.1,
        level_from: levels.0,
        level_to: levels.1,
        positions: positions.into(),
        inactive: Vec::new(),
        single_sku,
        max_units: None,
    }
}

/// The plan's HQ planning layout (section 6, "Bins to generate"): 2,101 bins. Planning sizes,
/// not a survey: people edit it before generating, and go-live waits for real measurements.
pub fn hq_layout() -> Vec<BinRange> {
    use ZoneType as Z;
    let floor =
        |hall, zone, t, aisles, bays| range(hall, zone, t, aisles, bays, (1, 1), "A", false);
    let mut quar = floor(1, "QUAR", Z::Quarantine, "A-B", (1, 5));
    // A05 is the QA desk: a place, not a shelf.
    quar.inactive = vec!["A05-1A".into()];
    vec![
        range(2, "BULK", Z::Bulk, "A-C", (1, 14), (1, 3), "A-B", false),
        range(3, "PICK", Z::Pick, "A-H,J", (1, 12), (1, 5), "A-C", true),
        range(3, "CTRL", Z::Controlled, "A", (1, 5), (1, 4), "A-C", false),
        range(3, "SLOW", Z::Pick, "A", (1, 10), (1, 4), "A-C", false),
        floor(1, "RECV", Z::Receiving, "A-C", (1, 2)),
        quar,
        // The controlled drugs cabinet inside the quarantine cage.
        floor(1, "QUAR", Z::Quarantine, "C", (1, 1)),
        floor(1, "COLD", Z::Cold, "A-B", (1, 2)),
        floor(1, "RELS", Z::Staging, "A-B", (1, 1)),
        floor(1, "UNEX", Z::Hold, "A", (1, 2)),
        floor(1, "RETN", Z::Returns, "A", (1, 2)),
        // A01 rejected, A02 expired, B01 recalled, B02 suspected fake.
        floor(1, "REJT", Z::Blocked, "A-B", (1, 2)),
        // Dispatch lanes A–E: one spot per branch on the route.
        floor(1, "DISP", Z::Dispatch, "A", (1, 4)),
        floor(1, "DISP", Z::Dispatch, "B", (1, 3)),
        floor(1, "DISP", Z::Dispatch, "C", (1, 2)),
        floor(1, "DISP", Z::Dispatch, "D-E", (1, 1)),
        floor(3, "REFL", Z::Staging, "A", (1, 3)),
        floor(3, "PACK", Z::Packing, "A", (1, 3)),
        floor(2, "LIFT", Z::Transfer, "A", (1, 1)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(bins: &[GeneratedBin], zone: &str) -> usize {
        bins.iter().filter(|b| b.code.zone == zone).count()
    }

    #[test]
    fn the_hq_layout_makes_exactly_the_plans_counts_and_no_code_twice() {
        let bins = generate(&SitePrefix::Hq, &hq_layout()).unwrap();
        for (zone, n) in [
            ("BULK", 252),
            ("PICK", 1620),
            ("CTRL", 60),
            ("SLOW", 120),
            ("RECV", 6),
            ("QUAR", 11),
            ("COLD", 4),
            ("RELS", 2),
            ("UNEX", 2),
            ("RETN", 2),
            ("REJT", 4),
            ("DISP", 11),
            ("REFL", 3),
            ("PACK", 3),
            ("LIFT", 1),
        ] {
            assert_eq!(count(&bins, zone), n, "{zone}");
        }
        assert_eq!(bins.len(), 2101);
        let codes: BTreeSet<String> = bins.iter().map(|b| b.code.to_string()).collect();
        assert_eq!(codes.len(), bins.len());
        for b in &bins {
            let text = b.code.to_string();
            assert!(text.len() <= MAX_CODE_LEN, "{text}");
            assert_eq!(BinCode::parse(&text).unwrap(), b.code, "{text}");
            assert!(
                !text[8..].contains('I') && !text[8..].contains('O'),
                "{text}"
            );
        }
        let qa_desk = bins
            .iter()
            .find(|b| b.code.to_string() == "H1-QUAR-A05-1A")
            .unwrap();
        assert!(!qa_desk.active);
        assert!(bins.iter().any(|b| b.code.to_string() == "H1-QUAR-C01-1A"));
        assert!(bins.iter().any(|b| b.code.to_string() == "H2-LIFT-A01-1A"));
        assert!(
            bins.iter()
                .filter(|b| b.code.zone == "PICK")
                .all(|b| b.single_sku)
        );
        assert_eq!(bins.iter().filter(|b| !b.active).count(), 1);
        // Pick aisles skip I: A–H then J.
        assert!(bins.iter().any(|b| b.code.to_string() == "H3-PICK-J12-5C"));
        assert!(!bins.iter().any(|b| b.code.aisle == 'I'));
    }

    #[test]
    fn walking_order_runs_through_each_zone_from_one() {
        let bins = generate(&SitePrefix::Hq, &hq_layout()).unwrap();
        let disp: Vec<i32> = bins
            .iter()
            .filter(|b| b.code.zone == "DISP")
            .map(|b| b.pick_sequence)
            .collect();
        assert_eq!(disp, (1..=11).collect::<Vec<_>>());
        let first = bins.iter().find(|b| b.code.zone == "BULK").unwrap();
        assert_eq!(
            (first.code.to_string().as_str(), first.pick_sequence),
            ("H2-BULK-A01-1A", 1)
        );
    }

    #[test]
    fn a_branch_uses_its_site_code_and_never_a_hall() {
        let site = SitePrefix::branch("nbo").unwrap();
        let mut r = range(1, "PICK", ZoneType::Pick, "A", (1, 2), (1, 1), "A", true);
        assert!(
            generate(&site, std::slice::from_ref(&r))
                .unwrap_err()
                .field
                .ends_with("hall")
        );
        r.hall = None;
        let bins = generate(&site, &[r]).unwrap();
        assert_eq!(bins[0].code.to_string(), "NBO-PICK-A01-1A");
        assert_eq!(bins[0].code.hall(), None);
        assert_eq!(bins[0].code.zone_extension(), "NBO-PICK");
        assert!(SitePrefix::branch("NAIROBI").is_err());
    }

    #[test]
    fn bad_ranges_are_refused_with_their_field() {
        let ok = range(2, "BULK", ZoneType::Bulk, "A", (1, 2), (1, 1), "A", false);
        let field = |r: BinRange| generate(&SitePrefix::Hq, &[r]).unwrap_err().field;
        assert_eq!(
            field(BinRange {
                aisles: "I".into(),
                ..ok.clone()
            }),
            "ranges[0].aisles"
        );
        assert_eq!(
            field(BinRange {
                positions: "O".into(),
                ..ok.clone()
            }),
            "ranges[0].positions"
        );
        assert_eq!(
            field(BinRange {
                zone: "BLK".into(),
                ..ok.clone()
            }),
            "ranges[0].zone"
        );
        assert_eq!(
            field(BinRange {
                hall: None,
                ..ok.clone()
            }),
            "ranges[0].hall"
        );
        assert_eq!(
            field(BinRange {
                bay_from: 3,
                ..ok.clone()
            }),
            "ranges[0].bay_to"
        );
        assert_eq!(
            field(BinRange {
                level_to: 10,
                ..ok.clone()
            }),
            "ranges[0].level_to"
        );
        assert_eq!(
            field(BinRange {
                inactive: vec!["Z99-1A".into()],
                ..ok.clone()
            }),
            "ranges[0].inactive"
        );
        // The same bin twice, and one zone given two types.
        let twice = generate(&SitePrefix::Hq, &[ok.clone(), ok.clone()]).unwrap_err();
        assert!(twice.message.contains("H2-BULK-A01-1A is made twice"));
        let typed = BinRange {
            zone_type: ZoneType::Pick,
            aisles: "B".into(),
            ..ok.clone()
        };
        assert_eq!(
            generate(&SitePrefix::Hq, &[ok, typed]).unwrap_err().field,
            "ranges[1].zone_type"
        );
    }

    #[test]
    fn spans_skip_i_and_o() {
        assert_eq!(letters("a", "A-H,J").unwrap().len(), 9);
        assert_eq!(
            letters("a", "H-P").unwrap(),
            vec!['H', 'J', 'K', 'L', 'M', 'N', 'P']
        );
        assert!(letters("a", "C-A").is_err());
        assert!(letters("a", "").is_err());
    }

    #[test]
    fn codes_are_read_strictly() {
        let c = BinCode::parse("h2-bulk-a03-2b").unwrap();
        assert_eq!(c.to_string(), "H2-BULK-A03-2B");
        assert_eq!(c.hall(), Some(2));
        assert_eq!(c.aisle_code(), "H2-BULK-A");
        for bad in [
            "H0-BULK-A03-2B",
            "H2-BULK-I03-2B",
            "H2-BULK-A03-0B",
            "H2-BULK-A3-2B",
            "H2-BUL-A03-2B",
            "MAIN.WH",
            "H2-BULK-A03-2BB",
            "NB-PICK-A01-1A",
        ] {
            assert!(BinCode::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn aisle_signs_cover_each_aisles_bays() {
        let bins = generate(&SitePrefix::Hq, &hq_layout()).unwrap();
        let codes: Vec<BinCode> = bins
            .into_iter()
            .filter(|b| b.code.zone == "PICK")
            .map(|b| b.code)
            .collect();
        let signs = aisles(&codes);
        assert_eq!(signs.len(), 9);
        assert_eq!(signs[0], ("H3-PICK-A".to_owned(), 1, 12));
    }
}
