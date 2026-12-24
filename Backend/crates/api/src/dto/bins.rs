//! Sites, zones and bins (warehouse plan Phase 2).

use medina_application::ports::bins::{Bin, BinSite, GenerateOutcome, LocationMatch, ZoneSummary};
use medina_domain::bins::{BinRange, ZoneType};
use medina_domain::organization::BranchKind;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// A site as the bin screens need it.
#[derive(Debug, Serialize, ToSchema)]
pub struct BinSiteDto {
    pub branch_id: Uuid,
    pub branch_code: String,
    pub branch_name: String,
    /// `main_warehouse` or `branch`.
    pub kind: String,
    /// The short label code: `HQ`, `NBO`. None until set in Compliance and codes.
    pub site_code: Option<String>,
    pub town: Option<String>,
    pub gln: Option<String>,
    /// How this site's bin codes start: `H` and a hall at the main warehouse, the site code at
    /// a branch; none while a branch has no site code.
    #[schema(example = "NBO")]
    pub code_prefix: Option<String>,
}

impl From<&BinSite> for BinSiteDto {
    fn from(s: &BinSite) -> Self {
        Self {
            branch_id: s.branch_id.as_uuid(),
            branch_code: s.branch_code.clone(),
            branch_name: s.branch_name.clone(),
            kind: s.kind.as_str().to_owned(),
            site_code: s.site_code.clone(),
            town: s.town.clone(),
            gln: s.gln.clone(),
            code_prefix: match s.kind {
                BranchKind::MainWarehouse => Some("H".into()),
                BranchKind::Branch => s.site_code.clone().filter(|c| c.len() == 3),
            },
        }
    }
}

/// One zone with its bin counts.
#[derive(Debug, Serialize, ToSchema)]
pub struct ZoneDto {
    /// `H1-QUAR`, `NBO-PICK`; an old location's own code.
    #[schema(example = "H1-QUAR")]
    pub zone: String,
    pub zone_type: String,
    /// Plain words: "Quarantine".
    pub zone_type_label: String,
    pub hall: Option<i16>,
    pub zone_code: Option<String>,
    pub bins: i64,
    pub active: i64,
    pub with_stock: i64,
}

impl From<ZoneSummary> for ZoneDto {
    fn from(z: ZoneSummary) -> Self {
        Self {
            zone: z.zone,
            zone_type: z.zone_type.as_str().into(),
            zone_type_label: z.zone_type.label().into(),
            hall: z.hall,
            zone_code: z.zone_code,
            bins: z.bins,
            active: z.active,
            with_stock: z.with_stock,
        }
    }
}

/// A site and its zones.
#[derive(Debug, Serialize, ToSchema)]
pub struct SiteZonesDto {
    pub site: BinSiteDto,
    pub zones: Vec<ZoneDto>,
}

/// A location with its bin fields.
#[derive(Debug, Serialize, ToSchema)]
pub struct BinDto {
    pub id: Uuid,
    pub branch_id: Uuid,
    #[schema(example = "H2-BULK-A03-2B")]
    pub code: String,
    pub name: String,
    pub location_type: String,
    pub zone_type: String,
    pub zone: String,
    pub hall: Option<i16>,
    pub zone_code: Option<String>,
    pub aisle: Option<String>,
    pub bay: Option<i16>,
    pub level: Option<i16>,
    pub position: Option<String>,
    pub pick_sequence: Option<i32>,
    pub max_units: Option<i32>,
    pub single_sku: bool,
    pub active: bool,
    pub version: i32,
    pub has_stock: bool,
    /// Old codes that lead here.
    pub aliases: Vec<String>,
}

impl From<Bin> for BinDto {
    fn from(b: Bin) -> Self {
        Self {
            zone: b.zone(),
            id: b.id.as_uuid(),
            branch_id: b.branch_id.as_uuid(),
            code: b.code,
            name: b.name,
            location_type: b.location_type,
            zone_type: b.zone_type.as_str().into(),
            hall: b.hall,
            zone_code: b.zone_code,
            aisle: b.aisle,
            bay: b.bay,
            level: b.level,
            position: b.position,
            pick_sequence: b.pick_sequence,
            max_units: b.max_units,
            single_sku: b.single_sku,
            active: b.active,
            version: b.version,
            has_stock: b.has_stock,
            aliases: b.aliases,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct BinPage {
    pub items: Vec<BinDto>,
    pub next_cursor: Option<Uuid>,
}

/// One range of the bin generator. Letters are lists and spans: `A-C`, `A-H,J`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BinRangeDto {
    #[schema(example = "PICK")]
    pub zone: String,
    /// `receiving`, `quarantine`, `cold`, `staging`, `hold`, `returns`, `blocked`, `dispatch`,
    /// `bulk`, `transfer`, `pick`, `controlled` or `packing`.
    #[schema(example = "pick")]
    pub zone_type: String,
    /// The hall at the main warehouse (1–9); none at a branch.
    pub hall: Option<u8>,
    #[schema(example = "A-H,J")]
    pub aisles: String,
    pub bay_from: u8,
    pub bay_to: u8,
    pub level_from: Option<u8>,
    pub level_to: Option<u8>,
    #[schema(example = "A-C")]
    pub positions: Option<String>,
    /// Bins made inactive at once, by the end of their code: `A05-1A`.
    #[serde(default)]
    pub inactive: Vec<String>,
    #[serde(default)]
    pub single_sku: bool,
    pub max_units: Option<i32>,
}

impl BinRangeDto {
    pub fn into_range(self, i: usize) -> Result<BinRange, (String, String)> {
        let zone_type: ZoneType = self.zone_type.parse().map_err(|_| {
            (
                format!("ranges[{i}].zone_type"),
                "is not a zone type".to_owned(),
            )
        })?;
        Ok(BinRange {
            zone: self.zone,
            zone_type,
            hall: self.hall,
            aisles: self.aisles,
            bay_from: self.bay_from,
            bay_to: self.bay_to,
            level_from: self.level_from.unwrap_or(1),
            level_to: self.level_to.unwrap_or(1),
            positions: self.positions.unwrap_or_else(|| "A".into()),
            inactive: self.inactive,
            single_sku: self.single_sku,
            max_units: self.max_units,
        })
    }
}

impl From<BinRange> for BinRangeDto {
    fn from(r: BinRange) -> Self {
        Self {
            zone: r.zone,
            zone_type: r.zone_type.as_str().into(),
            hall: r.hall,
            aisles: r.aisles,
            bay_from: r.bay_from,
            bay_to: r.bay_to,
            level_from: Some(r.level_from),
            level_to: Some(r.level_to),
            positions: Some(r.positions),
            inactive: r.inactive,
            single_sku: r.single_sku,
            max_units: r.max_units,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct GenerateBinsRequest {
    pub ranges: Vec<BinRangeDto>,
    /// Check and count only; nothing is made and no `Idempotency-Key` is needed.
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct GenerateBinsResult {
    /// Bins the ranges describe.
    pub total: u32,
    pub created: u32,
    /// Codes already there, left exactly as they were.
    pub already_there: u32,
    pub dry_run: bool,
}

impl GenerateBinsResult {
    pub fn of(o: GenerateOutcome, total: usize, dry_run: bool) -> Self {
        Self {
            total: total as u32,
            created: o.created,
            already_there: o.already_there,
            dry_run,
        }
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SetLocationActiveRequest {
    pub active: bool,
    pub expected_version: i32,
    pub reason: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AddLocationAliasRequest {
    /// The old code as printed on the old label.
    #[schema(example = "MAIN-BULK-A03-2B")]
    pub alias: String,
    pub reason: String,
}

/// What a scanned code leads to.
#[derive(Debug, Serialize, ToSchema)]
pub struct LocationLookupDto {
    pub location: BinDto,
    /// The old code scanned, when it led here through an alias.
    pub via_alias: Option<String>,
}

impl From<LocationMatch> for LocationLookupDto {
    fn from(m: LocationMatch) -> Self {
        Self {
            location: m.bin.into(),
            via_alias: m.via_alias,
        }
    }
}
