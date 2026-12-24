//! Storage for zones, bins and old location codes (warehouse plan Phase 2; migration
//! `20261226000006_bins_and_zones`).

use std::future::Future;

use medina_domain::bins::{GeneratedBin, ZoneType};
use medina_domain::organization::BranchKind;
use medina_domain::shared::ids::{BranchId, LocationId, OrganizationId};
use serde::{Deserialize, Serialize};

use crate::context::{CommandMeta, Page, Paged};
use crate::error::AppResult;

/// What a site's bin codes and signs need: its kind, site code, town and GLN.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinSite {
    pub branch_id: BranchId,
    pub branch_code: String,
    pub branch_name: String,
    pub kind: BranchKind,
    /// The short label code (D18): `HQ`, `NBO`. None until set in Compliance and codes.
    pub site_code: Option<String>,
    /// Printed in large letters on every label.
    pub town: Option<String>,
    pub gln: Option<String>,
}

/// A location with its bin fields. Locations from before bins have no hall, zone or parts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bin {
    pub id: LocationId,
    pub branch_id: BranchId,
    pub code: String,
    pub name: String,
    pub location_type: String,
    pub zone_type: ZoneType,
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
    /// Holds stock now, in any bucket.
    pub has_stock: bool,
    /// Old codes that lead here.
    pub aliases: Vec<String>,
}

impl Bin {
    /// The zone as printed (`H1-QUAR`, `NBO-PICK`), or the location's own code before bins.
    pub fn zone(&self) -> String {
        match &self.zone_code {
            Some(z) => match self.code.split_once('-') {
                Some((prefix, _)) => format!("{prefix}-{z}"),
                None => z.clone(),
            },
            None => self.code.clone(),
        }
    }
}

/// One zone of a site with its bin counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneSummary {
    /// `H1-QUAR`, `NBO-PICK`; the location's code for one from before bins.
    pub zone: String,
    pub zone_type: ZoneType,
    pub hall: Option<i16>,
    pub zone_code: Option<String>,
    pub bins: i64,
    pub active: i64,
    /// Bins holding stock now.
    pub with_stock: i64,
}

/// Which of a site's locations to list or print.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BinFilter {
    /// `H3-PICK`, `NBO-PICK`, or an old location's code.
    pub zone: Option<String>,
    /// One aisle letter inside the zone.
    pub aisle: Option<String>,
    pub active: Option<bool>,
    /// Part of the code.
    pub code: Option<String>,
}

/// What one generator run did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct GenerateOutcome {
    pub created: u32,
    /// Bins whose code was already there: left exactly as they were.
    pub already_there: u32,
}

/// A code as scanned, and the location it leads to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationMatch {
    pub bin: Bin,
    /// The old code that was scanned, when it led here through an alias.
    pub via_alias: Option<String>,
}

pub trait BinStore: Send + Sync {
    fn bin_site(
        &self,
        organization: OrganizationId,
        branch: BranchId,
    ) -> impl Future<Output = AppResult<Option<BinSite>>> + Send;

    /// Makes the bins whose codes are new; leaves any code already there untouched. One audit
    /// event for the run.
    fn generate_bins(
        &self,
        meta: &CommandMeta,
        site: &BinSite,
        bins: &[GeneratedBin],
    ) -> impl Future<Output = AppResult<GenerateOutcome>> + Send;

    fn zones(
        &self,
        organization: OrganizationId,
        branch: BranchId,
    ) -> impl Future<Output = AppResult<Vec<ZoneSummary>>> + Send;

    fn bins(
        &self,
        organization: OrganizationId,
        branch: BranchId,
        filter: &BinFilter,
        page: Page,
    ) -> impl Future<Output = AppResult<Paged<Bin>>> + Send;

    /// Up to `limit` locations in walking order, for labels.
    fn bins_for_labels(
        &self,
        organization: OrganizationId,
        branch: BranchId,
        filter: &BinFilter,
        limit: u32,
    ) -> impl Future<Output = AppResult<Vec<Bin>>> + Send;

    fn get_bin(
        &self,
        organization: OrganizationId,
        id: LocationId,
    ) -> impl Future<Output = AppResult<Option<Bin>>> + Send;

    /// Retires or reopens a location. Retiring one that holds stock is refused (`BIN_HAS_STOCK`).
    fn set_bin_active(
        &self,
        meta: &CommandMeta,
        id: LocationId,
        active: bool,
        expected_version: i32,
        reason: &str,
    ) -> impl Future<Output = AppResult<Bin>> + Send;

    /// Maps an old code to a location. Refused when the code is an active location's
    /// (`ALIAS_IS_LIVE`) or already an alias (`DUPLICATE_ALIAS`).
    fn add_alias(
        &self,
        meta: &CommandMeta,
        alias: &str,
        location: LocationId,
        reason: &str,
    ) -> impl Future<Output = AppResult<Bin>> + Send;

    /// The location a scanned code leads to: an active location with that code first, then an
    /// alias, then a retired location with that code.
    fn lookup_code(
        &self,
        organization: OrganizationId,
        code: &str,
    ) -> impl Future<Output = AppResult<Option<LocationMatch>>> + Send;

    /// Records a label print in the audit log: what, where and how many.
    fn record_print(
        &self,
        meta: &CommandMeta,
        branch: BranchId,
        what: &str,
        count: usize,
    ) -> impl Future<Output = AppResult<()>> + Send;
}
