//! Compliance and codes (warehouse plan section 9): the organization's GS1, PPB, eTIMS and
//! storage settings, each site's codes and licences, per-site feature flags, and the go-live
//! checklist. Pure rules; the store keeps the values and their history.

use std::str::FromStr;

use rust_decimal::Decimal;
use time::Date;

use crate::catalogue::catalogue_enum;
use crate::gs1::{CompanyPrefix, DEMO_PREFIX, Gln};
use crate::settings::{SettingsError, invalid};

/// Printed on every label, transfer note and export while in demo mode (plan 9.5).
pub const DEMO_WATERMARK: &str = "DEMO – NOT FOR REAL STOCK";

/// A text value holding this is a demo value (plan 9.6), whatever its case.
const DEMO_MARK: &str = "DEMO";

catalogue_enum!(
    /// `demo` until the go-live checklist passes and two people approve.
    Gs1Mode, "gs1.mode" {
        Demo => "demo",
        Live => "live",
    }
);

catalogue_enum!(
    PpbReportingMode, "ppb.reporting_mode" {
        Off => "off",
        Export => "export",
        Api => "api",
    }
);

catalogue_enum!(
    EtimsEnvironment, "etims.environment" {
        Sandbox => "sandbox",
        Production => "production",
    }
);

catalogue_enum!(
    /// One phase of the warehouse plan, switched on per site (plan 14).
    FeatureFlag, "flag" {
        // Phase 2: sites, zones, bins and labels.
        Bins => "bins",
        // Phase 3: products and scanning.
        Scanning => "scanning",
        // Phase 4: receiving, quarantine and QA.
        ReceivingQa => "receiving_qa",
        // Phase 5: put-away and refill.
        Putaway => "putaway",
        // Phase 6: pick, pack and check.
        PickPack => "pick_pack",
        // Phase 7: dispatch, transfers and branches.
        Dispatch => "dispatch",
        // Phase 8: returns, recalls and counts.
        ReturnsRecalls => "returns_recalls",
        // Phase 9: temperature, compliance and reporting.
        Temperature => "temperature",
    }
);

impl FeatureFlag {
    /// Its key in the settings history.
    pub const fn history_key(self) -> &'static str {
        match self {
            Self::Bins => "feature.bins",
            Self::Scanning => "feature.scanning",
            Self::ReceivingQa => "feature.receiving_qa",
            Self::Putaway => "feature.putaway",
            Self::PickPack => "feature.pick_pack",
            Self::Dispatch => "feature.dispatch",
            Self::ReturnsRecalls => "feature.returns_recalls",
            Self::Temperature => "feature.temperature",
        }
    }
}

catalogue_enum!(
    /// An organization setting an admin can change (plan 9, "Organization settings").
    /// `gs1.mode` and `gs1.sscc_next_serial` are shown but never set here.
    OrgSetting, "setting" {
        CompanyPrefix => "gs1.company_prefix",
        SsccExtensionDigit => "gs1.sscc_extension_digit",
        RequirePackSerial => "gs1.require_pack_serial",
        PpbReportingMode => "ppb.reporting_mode",
        EtimsEnvironment => "etims.environment",
        AmbientMaxC => "storage.ambient_max_c",
        MaxHumidity => "storage.max_humidity",
        ColdMinC => "storage.cold_min_c",
        ColdMaxC => "storage.cold_max_c",
        ReadingsPerDay => "storage.readings_per_day",
        CalibrationIntervalMonths => "calibration.interval_months",
        MappingRepeatMonths => "mapping.repeat_months",
        SelfInspectionPerYear => "self_inspection.per_year",
        LicenceWarnDays => "licence.warn_days",
        ExpiryWarnDays => "expiry.warn_days",
        PickingRoundUpPercent => "picking.round_up_percent",
        RetentionYearsNarcotics => "records.retention_years_narcotics",
        RetentionYearsStock => "records.retention_years_stock",
        RetentionYearsSales => "records.retention_years_sales",
        LayoutConfirmed => "layout.confirmed",
        VatClassesRequired => "vat.classes_required",
        PaymentsAlertRepeatMinutes => "payments.alert_repeat_minutes",
        PaymentsEscalateMinutes => "payments.escalate_minutes",
        DailyCloseStartDate => "daily_close.start_date",
    }
);

/// The organization's settings as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgCompliance {
    pub gs1_mode: Gs1Mode,
    pub company_prefix: String,
    pub sscc_extension_digit: i16,
    pub sscc_next_serial: i64,
    pub require_pack_serial: bool,
    pub ppb_reporting_mode: PpbReportingMode,
    pub etims_environment: EtimsEnvironment,
    pub ambient_max_c: Decimal,
    pub max_humidity: Decimal,
    pub cold_min_c: Decimal,
    pub cold_max_c: Decimal,
    pub readings_per_day: i16,
    pub calibration_interval_months: i16,
    pub mapping_repeat_months: i16,
    pub self_inspection_per_year: i16,
    pub licence_warn_days: Vec<i32>,
    pub expiry_warn_days: Vec<i32>,
    pub picking_round_up_percent: Decimal,
    pub retention_years_narcotics: i16,
    pub retention_years_stock: i16,
    pub retention_years_sales: i16,
    pub layout_confirmed: bool,
    /// When on, a product without an approved VAT class is neither sold nor invoiced
    /// (plan `finance-revision` 10B).
    pub vat_classes_required: bool,
    /// A payment waiting for its order alerts again after this many minutes (accountant
    /// default 2).
    pub payments_alert_repeat_minutes: i16,
    /// ... and reaches the head of branch after this many (accountant default 5).
    pub payments_escalate_minutes: i16,
    /// Branch days, payments and statements are reconciled from this date
    /// (plan `finance-revision` section 7).
    pub daily_close_from: Date,
}

fn small(field: &str, raw: &str, min: i16, max: i16) -> Result<i16, SettingsError> {
    raw.trim()
        .parse::<i16>()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| invalid(field, format!("must be a whole number from {min} to {max}")))
}

fn flag(field: &str, raw: &str) -> Result<bool, SettingsError> {
    match raw.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(invalid(field, "must be true or false")),
    }
}

/// A calendar day such as `2027-01-04`.
fn day(field: &str, raw: &str) -> Result<Date, SettingsError> {
    let parts: Vec<&str> = raw.trim().split('-').collect();
    let parsed = match parts[..] {
        [y, m, d] if y.len() == 4 => (|| {
            let month = time::Month::try_from(m.parse::<u8>().ok()?).ok()?;
            Date::from_calendar_date(y.parse().ok()?, month, d.parse().ok()?).ok()
        })(),
        _ => None,
    };
    parsed.ok_or_else(|| invalid(field, "must be a date such as 2027-01-04"))
}

/// A plain decimal with at most `places` places, `min..=max`.
fn decimal(
    field: &str,
    raw: &str,
    places: u32,
    min: i64,
    max: i64,
) -> Result<Decimal, SettingsError> {
    let text = raw.trim();
    let plain = !text.is_empty()
        && text.trim_start_matches('-').split('.').count() <= 2
        && text
            .trim_start_matches('-')
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.')
        && !text.ends_with('.')
        && !text.trim_start_matches('-').starts_with('.');
    let value = Decimal::from_str(text)
        .ok()
        .filter(|_| plain)
        .ok_or_else(|| invalid(field, "must be a plain number such as \"30\" or \"2.5\""))?;
    if value.normalize().scale() > places {
        return Err(invalid(
            field,
            format!("has at most {places} decimal place(s)"),
        ));
    }
    if value < Decimal::from(min) || value > Decimal::from(max) {
        return Err(invalid(field, format!("must be from {min} to {max}")));
    }
    Ok(value.normalize())
}

/// Days such as `90, 60, 30, 7`: 1-5 distinct whole days of 1-3650, kept largest first.
fn days(field: &str, raw: &str) -> Result<Vec<i32>, SettingsError> {
    let mut out = raw
        .split(',')
        .map(|d| {
            d.trim()
                .parse::<i32>()
                .ok()
                .filter(|n| (1..=3650).contains(n))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| invalid(field, "must be days such as \"90, 60, 30, 7\""))?;
    out.sort_unstable_by(|a, b| b.cmp(a));
    out.dedup();
    if out.is_empty() || out.len() > 5 {
        return Err(invalid(field, "must list 1-5 days"));
    }
    Ok(out)
}

fn choice<T: FromStr>(field: &str, raw: &str, allowed: &str) -> Result<T, SettingsError> {
    raw.trim()
        .parse()
        .map_err(|_| invalid(field, format!("must be one of: {allowed}")))
}

fn days_text(days: &[i32]) -> String {
    days.iter()
        .map(i32::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl OrgCompliance {
    /// The canonical text of a setting, as shown and as stored in history.
    pub fn get(&self, key: OrgSetting) -> String {
        use OrgSetting as K;
        match key {
            K::CompanyPrefix => self.company_prefix.clone(),
            K::SsccExtensionDigit => self.sscc_extension_digit.to_string(),
            K::RequirePackSerial => self.require_pack_serial.to_string(),
            K::PpbReportingMode => self.ppb_reporting_mode.as_str().into(),
            K::EtimsEnvironment => self.etims_environment.as_str().into(),
            K::AmbientMaxC => self.ambient_max_c.normalize().to_string(),
            K::MaxHumidity => self.max_humidity.normalize().to_string(),
            K::ColdMinC => self.cold_min_c.normalize().to_string(),
            K::ColdMaxC => self.cold_max_c.normalize().to_string(),
            K::ReadingsPerDay => self.readings_per_day.to_string(),
            K::CalibrationIntervalMonths => self.calibration_interval_months.to_string(),
            K::MappingRepeatMonths => self.mapping_repeat_months.to_string(),
            K::SelfInspectionPerYear => self.self_inspection_per_year.to_string(),
            K::LicenceWarnDays => days_text(&self.licence_warn_days),
            K::ExpiryWarnDays => days_text(&self.expiry_warn_days),
            K::PickingRoundUpPercent => self.picking_round_up_percent.normalize().to_string(),
            K::RetentionYearsNarcotics => self.retention_years_narcotics.to_string(),
            K::RetentionYearsStock => self.retention_years_stock.to_string(),
            K::RetentionYearsSales => self.retention_years_sales.to_string(),
            K::LayoutConfirmed => self.layout_confirmed.to_string(),
            K::VatClassesRequired => self.vat_classes_required.to_string(),
            K::PaymentsAlertRepeatMinutes => self.payments_alert_repeat_minutes.to_string(),
            K::PaymentsEscalateMinutes => self.payments_escalate_minutes.to_string(),
            K::DailyCloseStartDate => self.daily_close_from.to_string(),
        }
    }

    /// Sets one value from text, checked. The field in an error is the setting's key.
    pub fn set(&mut self, key: OrgSetting, raw: &str) -> Result<(), SettingsError> {
        use OrgSetting as K;
        let f = key.as_str();
        match key {
            K::CompanyPrefix => {
                self.company_prefix = CompanyPrefix::parse(raw)
                    .map_err(|e| invalid(f, e.to_string()))?
                    .as_str()
                    .to_owned();
            }
            K::SsccExtensionDigit => self.sscc_extension_digit = small(f, raw, 0, 9)?,
            K::RequirePackSerial => self.require_pack_serial = flag(f, raw)?,
            K::PpbReportingMode => {
                self.ppb_reporting_mode = choice(f, raw, "off, export, api")?;
            }
            K::EtimsEnvironment => {
                self.etims_environment = choice(f, raw, "sandbox, production")?;
            }
            K::AmbientMaxC => self.ambient_max_c = decimal(f, raw, 1, -50, 99)?,
            K::MaxHumidity => self.max_humidity = decimal(f, raw, 1, 0, 100)?,
            K::ColdMinC => self.cold_min_c = decimal(f, raw, 1, -50, 99)?,
            K::ColdMaxC => self.cold_max_c = decimal(f, raw, 1, -50, 99)?,
            K::ReadingsPerDay => self.readings_per_day = small(f, raw, 1, 48)?,
            K::CalibrationIntervalMonths => {
                self.calibration_interval_months = small(f, raw, 1, 120)?
            }
            K::MappingRepeatMonths => self.mapping_repeat_months = small(f, raw, 1, 120)?,
            K::SelfInspectionPerYear => self.self_inspection_per_year = small(f, raw, 1, 12)?,
            K::LicenceWarnDays => self.licence_warn_days = days(f, raw)?,
            K::ExpiryWarnDays => self.expiry_warn_days = days(f, raw)?,
            K::PickingRoundUpPercent => self.picking_round_up_percent = decimal(f, raw, 2, 0, 100)?,
            K::RetentionYearsNarcotics => self.retention_years_narcotics = small(f, raw, 1, 50)?,
            K::RetentionYearsStock => self.retention_years_stock = small(f, raw, 1, 50)?,
            K::RetentionYearsSales => self.retention_years_sales = small(f, raw, 1, 50)?,
            K::LayoutConfirmed => self.layout_confirmed = flag(f, raw)?,
            K::VatClassesRequired => self.vat_classes_required = flag(f, raw)?,
            K::PaymentsAlertRepeatMinutes => {
                self.payments_alert_repeat_minutes = small(f, raw, 1, 60)?
            }
            K::PaymentsEscalateMinutes => self.payments_escalate_minutes = small(f, raw, 1, 240)?,
            K::DailyCloseStartDate => self.daily_close_from = day(f, raw)?,
        }
        Ok(())
    }

    /// Rules across settings, checked after a set of changes.
    pub fn check(&self) -> Result<(), SettingsError> {
        if self.cold_min_c >= self.cold_max_c {
            return Err(invalid(
                OrgSetting::ColdMinC.as_str(),
                "must be below storage.cold_max_c",
            ));
        }
        if self.payments_escalate_minutes <= self.payments_alert_repeat_minutes {
            return Err(invalid(
                OrgSetting::PaymentsEscalateMinutes.as_str(),
                "must be longer than payments.alert_repeat_minutes",
            ));
        }
        // Plan 9.5: demo mode blocks PPB reporting and production eTIMS.
        if self.gs1_mode == Gs1Mode::Demo {
            if self.ppb_reporting_mode != PpbReportingMode::Off {
                return Err(invalid(
                    OrgSetting::PpbReportingMode.as_str(),
                    "PPB reporting is blocked in demo mode",
                ));
            }
            if self.etims_environment != EtimsEnvironment::Sandbox {
                return Err(invalid(
                    OrgSetting::EtimsEnvironment.as_str(),
                    "production eTIMS is blocked in demo mode",
                ));
            }
        }
        Ok(())
    }
}

catalogue_enum!(
    /// A site field an admin can change (plan 9, "Settings for each site", and plan 5).
    SiteField, "field" {
        SiteCode => "site.site_code",
        Town => "site.town",
        LegalName => "site.legal_name",
        Gln => "site.gln",
        EtimsBranchId => "site.etims_branch_id",
        PpbLicenceNo => "site.ppb_licence_no",
        PpbLicenceExpiresOn => "site.ppb_licence_expires_on",
        Facility360Id => "site.facility_360_id",
        PharmacistName => "site.pharmacist_name",
        PharmacistRegistration => "site.pharmacist_registration",
        Practice360Id => "site.practice_360_id",
        RouteCode => "site.route_code",
        RouteStop => "site.route_stop",
    }
);

/// A site's codes and licences. `None` is blank.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SiteCompliance {
    pub site_code: String,
    pub town: String,
    pub legal_name: Option<String>,
    pub gln: Option<String>,
    pub etims_branch_id: Option<String>,
    pub ppb_licence_no: Option<String>,
    pub ppb_licence_expires_on: Option<time::Date>,
    pub facility_360_id: Option<String>,
    pub pharmacist_name: Option<String>,
    pub pharmacist_registration: Option<String>,
    pub practice_360_id: Option<String>,
    pub route_code: Option<String>,
    pub route_stop: Option<i16>,
}

fn free_text(field: &str, raw: &str, max: usize) -> Result<Option<String>, SettingsError> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.chars().count() > max || t.chars().any(char::is_control) {
        return Err(invalid(
            field,
            format!("must be at most {max} characters, on one line"),
        ));
    }
    Ok(Some(t.to_owned()))
}

impl SiteCompliance {
    pub fn get(&self, field: SiteField) -> Option<String> {
        use SiteField as F;
        match field {
            F::SiteCode => Some(self.site_code.clone()).filter(|s| !s.is_empty()),
            F::Town => Some(self.town.clone()).filter(|s| !s.is_empty()),
            F::LegalName => self.legal_name.clone(),
            F::Gln => self.gln.clone(),
            F::EtimsBranchId => self.etims_branch_id.clone(),
            F::PpbLicenceNo => self.ppb_licence_no.clone(),
            F::PpbLicenceExpiresOn => self.ppb_licence_expires_on.map(|d| d.to_string()),
            F::Facility360Id => self.facility_360_id.clone(),
            F::PharmacistName => self.pharmacist_name.clone(),
            F::PharmacistRegistration => self.pharmacist_registration.clone(),
            F::Practice360Id => self.practice_360_id.clone(),
            F::RouteCode => self.route_code.clone(),
            F::RouteStop => self.route_stop.map(|n| n.to_string()),
        }
    }

    /// Sets one field from text; blank clears it (site code and town cannot be blank).
    /// PPB and 360 fields are free text with no format check until real examples exist.
    pub fn set(&mut self, field: SiteField, raw: &str) -> Result<(), SettingsError> {
        use SiteField as F;
        let f = field.as_str();
        match field {
            F::SiteCode => {
                let code = raw.trim().to_ascii_uppercase();
                if !(2..=3).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_uppercase()) {
                    return Err(invalid(f, "must be 2-3 letters, such as HQ or NKU"));
                }
                self.site_code = code;
            }
            F::Town => {
                self.town = free_text(f, raw, 100)?.ok_or_else(|| invalid(f, "is required"))?;
            }
            F::LegalName => self.legal_name = free_text(f, raw, 200)?,
            F::Gln => {
                self.gln = match raw.trim() {
                    "" => None,
                    t => Some(
                        Gln::parse(t)
                            .map_err(|e| invalid(f, e.to_string()))?
                            .as_str()
                            .to_owned(),
                    ),
                };
            }
            F::EtimsBranchId => {
                let t = raw.trim();
                if !t.is_empty() && (t.len() > 10 || !t.bytes().all(|b| b.is_ascii_alphanumeric()))
                {
                    return Err(invalid(f, "must be 1-10 letters or digits, such as 00"));
                }
                self.etims_branch_id = Some(t.to_owned()).filter(|s| !s.is_empty());
            }
            F::PpbLicenceNo => self.ppb_licence_no = free_text(f, raw, 100)?,
            F::PpbLicenceExpiresOn => {
                self.ppb_licence_expires_on = match raw.trim() {
                    "" => None,
                    t => Some(
                        time::Date::parse(t, &time::format_description::well_known::Iso8601::DATE)
                            .map_err(|_| invalid(f, "must be a date as YYYY-MM-DD"))?,
                    ),
                };
            }
            F::Facility360Id => self.facility_360_id = free_text(f, raw, 100)?,
            F::PharmacistName => self.pharmacist_name = free_text(f, raw, 200)?,
            F::PharmacistRegistration => self.pharmacist_registration = free_text(f, raw, 100)?,
            F::Practice360Id => self.practice_360_id = free_text(f, raw, 100)?,
            F::RouteCode => {
                let t = raw.trim().to_ascii_uppercase();
                if !t.is_empty() && !(t.len() == 1 && t.bytes().all(|b| b.is_ascii_uppercase())) {
                    return Err(invalid(f, "must be one letter, such as A"));
                }
                self.route_code = Some(t).filter(|s| !s.is_empty());
            }
            F::RouteStop => {
                self.route_stop = match raw.trim() {
                    "" => None,
                    t => Some(small(f, t, 1, 99)?),
                };
            }
        }
        Ok(())
    }

    /// Rules across fields: `sells` is false only for the main warehouse (D15).
    pub fn check(&self, is_main: bool, sells: bool) -> Result<(), SettingsError> {
        let code_len = if is_main { 2..=3 } else { 3..=3 };
        if !code_len.contains(&self.site_code.len()) {
            return Err(invalid(
                SiteField::SiteCode.as_str(),
                "must be 3 letters for a branch: its bin codes start with it",
            ));
        }
        if self.town.is_empty() {
            return Err(invalid(SiteField::Town.as_str(), "is required"));
        }
        // Plan 9.2: the eTIMS ID is required only for sites that sell.
        if sells && self.etims_branch_id.is_none() {
            return Err(invalid(
                SiteField::EtimsBranchId.as_str(),
                "is required for a site that sells",
            ));
        }
        if self.route_stop.is_some() && self.route_code.is_none() {
            return Err(invalid(SiteField::RouteStop.as_str(), "needs a route"));
        }
        Ok(())
    }

    /// Text fields that still hold a demo value.
    fn demo_fields(&self) -> Vec<SiteField> {
        use SiteField as F;
        [
            F::LegalName,
            F::PpbLicenceNo,
            F::Facility360Id,
            F::PharmacistName,
            F::PharmacistRegistration,
            F::Practice360Id,
            F::EtimsBranchId,
        ]
        .into_iter()
        .filter(|f| {
            self.get(*f)
                .is_some_and(|v| v.to_ascii_uppercase().contains(DEMO_MARK))
        })
        .collect()
    }
}

/// A site as the go-live check sees it.
#[derive(Debug, Clone)]
pub struct SiteForCheck {
    pub branch_code: String,
    pub active: bool,
    pub sells: bool,
    /// `None` when the site has no compliance details at all.
    pub compliance: Option<SiteCompliance>,
    /// The number of its approved, active M-Pesa till, if any (plan `finance-revision` F1).
    pub till: Option<String>,
    /// The number of its approved, active Gulf account, if any.
    pub gulf: Option<String>,
}

/// One reason going live is refused, with the site it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocker {
    pub code: &'static str,
    pub site: Option<String>,
    pub message: String,
}

fn blocker(code: &'static str, site: Option<&str>, message: impl Into<String>) -> Blocker {
    Blocker {
        code,
        site: site.map(str::to_owned),
        message: message.into(),
    }
}

/// Everything that stops going live (plan 9.6). Empty means the checklist passes.
pub fn go_live_blockers(org: &OrgCompliance, sites: &[SiteForCheck]) -> Vec<Blocker> {
    let mut out = Vec::new();
    if org.company_prefix.starts_with(DEMO_PREFIX) {
        out.push(blocker(
            "DEMO_PREFIX",
            None,
            "the GS1 company prefix is still GS1's example (952)",
        ));
    }
    if !org.layout_confirmed {
        out.push(blocker(
            "LAYOUT_NOT_CONFIRMED",
            None,
            "hall sizes and bins have not been confirmed against real measurements",
        ));
    }
    if !org.vat_classes_required {
        out.push(blocker(
            "VAT_CLASSES_OFF",
            None,
            "products may still be sold without an approved VAT class",
        ));
    }
    for s in sites.iter().filter(|s| s.active) {
        let at = Some(s.branch_code.as_str());
        let Some(c) = &s.compliance else {
            out.push(blocker(
                "SITE_DETAILS_MISSING",
                at,
                "has no compliance details",
            ));
            continue;
        };
        match &c.gln {
            None => out.push(blocker("GLN_MISSING", at, "has no GLN")),
            Some(g) if g.starts_with(DEMO_PREFIX) => {
                out.push(blocker("DEMO_GLN", at, "GLN is still a demo number (952)"));
            }
            Some(_) => {}
        }
        if c.ppb_licence_no.is_none() || c.ppb_licence_expires_on.is_none() {
            out.push(blocker(
                "LICENCE_MISSING",
                at,
                "has no PPB premises licence number and expiry",
            ));
        }
        for (what, number) in [("M-Pesa till", &s.till), ("Gulf account", &s.gulf)] {
            match number {
                None if s.sells => out.push(blocker(
                    "PAYMENT_ACCOUNT_MISSING",
                    at,
                    format!("sells but has no approved {what}"),
                )),
                Some(n) if n.starts_with("DEMO") => out.push(blocker(
                    "DEMO_PAYMENT_ACCOUNT",
                    at,
                    format!("{what} is still a DEMO number"),
                )),
                _ => {}
            }
        }
        if s.sells && c.etims_branch_id.is_none() {
            out.push(blocker(
                "ETIMS_MISSING",
                at,
                "sells but has no eTIMS branch ID",
            ));
        }
        for f in c.demo_fields() {
            out.push(blocker(
                "DEMO_VALUE",
                at,
                format!("{} still holds a DEMO value", f.as_str()),
            ));
        }
    }
    out
}

catalogue_enum!(
    /// A label Medina prints in Phase 1 (plan 7, "Labels Medina prints"). Bin labels follow
    /// with the bin generator in Phase 2.
    LabelKind, "kind" {
        // GS1-128 (410): the ship-to branch, with its town in large letters.
        ShipTo => "ship_to",
        // GS1 DataMatrix (414)+(254): a zone sign such as H1-QUAR.
        Zone => "zone",
        // GS1-128 (00): a shipping box or pallet Medina packs.
        Sscc => "sscc",
    }
);

/// What a new label encodes: its element string, and the SSCC when it is one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelContent {
    pub element_string: String,
    pub sscc: Option<String>,
}

/// Builds a label from the codes in force now; the result is stored and never rebuilt
/// (plan 9.4). `serial` is the SSCC counter's value, taken under its lock.
pub fn build_label(
    kind: LabelKind,
    org: &OrgCompliance,
    site: &SiteCompliance,
    zone: Option<&str>,
    serial: i64,
) -> Result<LabelContent, SettingsError> {
    let gln = || {
        site.gln
            .as_deref()
            .ok_or_else(|| invalid("branch_id", "the site has no GLN yet"))
    };
    let gs1 = |e: crate::gs1::Gs1Error| invalid("kind", e.to_string());
    match kind {
        LabelKind::ShipTo => {
            let e = crate::gs1::build(&[("410", gln()?)]).map_err(gs1)?;
            Ok(LabelContent {
                element_string: e.to_human(),
                sscc: None,
            })
        }
        LabelKind::Zone => {
            let zone = zone
                .map(str::trim)
                .filter(|z| !z.is_empty())
                .ok_or_else(|| invalid("zone", "is required for a zone sign"))?;
            let e = crate::gs1::build(&[("414", gln()?), ("254", zone)])
                .map_err(|e| invalid("zone", e.to_string()))?;
            Ok(LabelContent {
                element_string: e.to_human(),
                sscc: None,
            })
        }
        LabelKind::Sscc => {
            let prefix = CompanyPrefix::parse(&org.company_prefix).map_err(gs1)?;
            let extension = u8::try_from(org.sscc_extension_digit).unwrap_or(10);
            let serial = u64::try_from(serial).map_err(|_| invalid("kind", "bad SSCC serial"))?;
            let sscc = crate::gs1::Sscc::build(extension, &prefix, serial).map_err(gs1)?;
            Ok(LabelContent {
                element_string: format!("(00){}", sscc.as_str()),
                sscc: Some(sscc.as_str().to_owned()),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn org() -> OrgCompliance {
        OrgCompliance {
            gs1_mode: Gs1Mode::Demo,
            company_prefix: "9521234".into(),
            sscc_extension_digit: 3,
            sscc_next_serial: 1001,
            require_pack_serial: false,
            ppb_reporting_mode: PpbReportingMode::Off,
            etims_environment: EtimsEnvironment::Sandbox,
            ambient_max_c: Decimal::from(30),
            max_humidity: Decimal::from(75),
            cold_min_c: Decimal::from(2),
            cold_max_c: Decimal::from(8),
            readings_per_day: 2,
            calibration_interval_months: 12,
            mapping_repeat_months: 24,
            self_inspection_per_year: 2,
            licence_warn_days: vec![90, 60, 30, 7],
            expiry_warn_days: vec![180, 90, 30],
            picking_round_up_percent: Decimal::from(10),
            retention_years_narcotics: 5,
            retention_years_stock: 2,
            retention_years_sales: 5,
            layout_confirmed: false,
            vat_classes_required: false,
            payments_alert_repeat_minutes: 2,
            payments_escalate_minutes: 5,
            daily_close_from: time::macros::date!(2026 - 12 - 27),
        }
    }

    fn demo_site(code: &str, gln: &str, etims: Option<&str>) -> SiteCompliance {
        SiteCompliance {
            site_code: code.into(),
            town: "Nakuru".into(),
            gln: Some(gln.into()),
            etims_branch_id: etims.map(Into::into),
            ppb_licence_no: Some("DEMO-PPB-PREM-0002".into()),
            ppb_licence_expires_on: Some(time::macros::date!(2027 - 12 - 31)),
            ..SiteCompliance::default()
        }
    }

    #[test]
    fn every_setting_round_trips_as_text() {
        let mut o = org();
        for key in OrgSetting::ALL {
            let text = o.get(*key);
            o.set(*key, &text).unwrap_or_else(|e| panic!("{key}: {e}"));
            assert_eq!(o.get(*key), text, "{key}");
        }
        assert_eq!(o, org());
    }

    #[test]
    fn settings_are_checked_by_key() {
        let mut o = org();
        let err = o.set(OrgSetting::CompanyPrefix, "95212").unwrap_err();
        assert_eq!(err.field, "gs1.company_prefix");
        assert!(o.set(OrgSetting::SsccExtensionDigit, "10").is_err());
        assert!(o.set(OrgSetting::AmbientMaxC, "30.25").is_err());
        assert!(o.set(OrgSetting::AmbientMaxC, "1e2").is_err());
        o.set(OrgSetting::LicenceWarnDays, " 7, 90,30, 90").unwrap();
        assert_eq!(o.get(OrgSetting::LicenceWarnDays), "90, 30, 7");
        assert!(o.set(OrgSetting::ExpiryWarnDays, "180, x").is_err());
        o.set(OrgSetting::ColdMinC, "9").unwrap();
        assert_eq!(o.check().unwrap_err().field, "storage.cold_min_c");
    }

    #[test]
    fn demo_mode_blocks_ppb_reporting_and_production_etims() {
        let mut o = org();
        o.set(OrgSetting::PpbReportingMode, "api").unwrap();
        assert_eq!(o.check().unwrap_err().field, "ppb.reporting_mode");
        o.set(OrgSetting::PpbReportingMode, "off").unwrap();
        o.set(OrgSetting::EtimsEnvironment, "production").unwrap();
        assert_eq!(o.check().unwrap_err().field, "etims.environment");
        o.gs1_mode = Gs1Mode::Live;
        assert!(o.check().is_ok());
    }

    #[test]
    fn site_fields_are_checked() {
        let mut s = SiteCompliance::default();
        s.set(SiteField::SiteCode, "nku").unwrap();
        assert_eq!(s.site_code, "NKU");
        assert!(s.set(SiteField::SiteCode, "NAKU").is_err());
        let err = s.set(SiteField::Gln, "9521234000113").unwrap_err();
        assert!(err.message.contains("should be 2"), "{}", err.message);
        s.set(SiteField::Gln, "9521234000112").unwrap();
        s.set(SiteField::Town, "Nakuru").unwrap();
        assert!(s.set(SiteField::Town, " ").is_err());
        s.set(SiteField::PpbLicenceExpiresOn, "2027-12-31").unwrap();
        assert!(s.set(SiteField::PpbLicenceExpiresOn, "31/12/2027").is_err());
        assert_eq!(
            s.check(false, true).unwrap_err().field,
            "site.etims_branch_id"
        );
        s.set(SiteField::EtimsBranchId, "01").unwrap();
        assert!(s.check(false, true).is_ok());
        s.set(SiteField::SiteCode, "HQ").unwrap();
        assert!(s.check(false, true).is_err(), "a branch needs 3 letters");
        assert!(s.check(true, false).is_ok());
        s.set(SiteField::RouteStop, "1").unwrap();
        assert_eq!(s.check(true, false).unwrap_err().field, "site.route_stop");
        s.set(SiteField::PpbLicenceNo, "").unwrap();
        assert_eq!(s.ppb_licence_no, None);
    }

    #[test]
    fn go_live_is_refused_while_demo_values_remain() {
        let sites = [
            SiteForCheck {
                branch_code: "MAIN".into(),
                active: true,
                sells: false,
                compliance: Some(demo_site("HQ", "9521234000013", None)),
                till: None,
                gulf: None,
            },
            SiteForCheck {
                branch_code: "NAKURU".into(),
                active: true,
                sells: true,
                compliance: Some(demo_site("NKU", "9521234000112", None)),
                till: Some("DEMO-TILL-NAKURU".into()),
                gulf: None,
            },
            SiteForCheck {
                branch_code: "OLD".into(),
                active: false,
                sells: true,
                compliance: None,
                till: None,
                gulf: None,
            },
        ];
        let codes: Vec<_> = go_live_blockers(&org(), &sites)
            .into_iter()
            .map(|b| (b.code, b.site))
            .collect();
        assert_eq!(
            codes,
            [
                ("DEMO_PREFIX", None),
                ("LAYOUT_NOT_CONFIRMED", None),
                ("VAT_CLASSES_OFF", None),
                ("DEMO_GLN", Some("MAIN".into())),
                ("DEMO_VALUE", Some("MAIN".into())),
                ("DEMO_GLN", Some("NAKURU".into())),
                ("DEMO_PAYMENT_ACCOUNT", Some("NAKURU".into())),
                ("PAYMENT_ACCOUNT_MISSING", Some("NAKURU".into())),
                ("ETIMS_MISSING", Some("NAKURU".into())),
                ("DEMO_VALUE", Some("NAKURU".into())),
            ]
        );
        let real_gln = Gln::build(&CompanyPrefix::parse("6161234").unwrap(), 1)
            .unwrap()
            .as_str()
            .to_owned();
        let mut live = org();
        live.company_prefix = "6161234".into();
        live.layout_confirmed = true;
        live.vat_classes_required = true;
        let real = |code: &str, gln: &str, etims: Option<&str>| SiteCompliance {
            ppb_licence_no: Some("PPB/2027/0001".into()),
            ..demo_site(code, gln, etims)
        };
        let ok = [SiteForCheck {
            branch_code: "MAIN".into(),
            active: true,
            sells: false,
            compliance: Some(real("HQ", &real_gln, None)),
            till: None,
            gulf: None,
        }];
        assert_eq!(go_live_blockers(&live, &ok), []);
    }

    #[test]
    fn flag_history_keys_follow_the_flag() {
        for f in FeatureFlag::ALL {
            assert_eq!(f.history_key(), format!("feature.{}", f.as_str()));
        }
    }

    #[test]
    fn labels_use_the_codes_in_force() {
        let site = demo_site("NKU", "9521234000112", Some("01"));
        let ship = build_label(LabelKind::ShipTo, &org(), &site, None, 0).unwrap();
        assert_eq!(ship.element_string, "(410)9521234000112");
        let zone = build_label(LabelKind::Zone, &org(), &site, Some("H1-QUAR"), 0).unwrap();
        assert_eq!(zone.element_string, "(414)9521234000112(254)H1-QUAR");
        assert!(build_label(LabelKind::Zone, &org(), &site, None, 0).is_err());
        let box_ = build_label(LabelKind::Sscc, &org(), &site, None, 1001).unwrap();
        assert_eq!(box_.sscc.as_deref(), Some("395212340000010013"));
        let blank = SiteCompliance::default();
        assert_eq!(
            build_label(LabelKind::ShipTo, &org(), &blank, None, 0)
                .unwrap_err()
                .field,
            "branch_id"
        );
    }
}
