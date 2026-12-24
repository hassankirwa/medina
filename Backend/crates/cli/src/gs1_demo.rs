//! `medina gs1 demo-seed`: the 12 sites of warehouse plan section 5 with their demo codes
//! (GS1 example prefix 952, `DEMO-` licence numbers). Writes compliance details only; never
//! stock, users or sample data, so it is safe on the `medina_gs1` copy of UAT.
//!
//! - Branches are matched by code (`MAIN`, `NAKURU`… as in `deploy/branches/medina.csv`, plus
//!   `NAIROBI` for the branch split from HQ, D15). `--map BR-A=MSA` says which branch is which
//!   site where codes differ: a person confirms each match (plan 14.5).
//! - A site with no branch is reported; `--create-missing` creates it.
//! - A site that already has details is left as it is. Safe to re-run.
//! - Refused once the organization is live.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::{Context, bail};
use medina_application::compliance::site_diff;
use medina_application::context::{Actor, CommandMeta};
use medina_application::organization;
use medina_application::ports::compliance::ComplianceStore;
use medina_application::ports::store::{Organization, OrganizationStore};
use medina_domain::compliance::{Gs1Mode, SiteCompliance};
use medina_domain::organization::BranchKind;
use medina_infrastructure::postgres::PgDirectory;
use time::macros::date;

/// One site of plan section 5.
pub(crate) struct DemoSite {
    pub(crate) site_code: &'static str,
    /// The branch code it has in `deploy/branches/medina.csv`.
    pub(crate) branch_code: &'static str,
    pub(crate) town: &'static str,
    pub(crate) gln: &'static str,
    pub(crate) etims: Option<&'static str>,
    pub(crate) route: Option<(&'static str, Option<i16>)>,
}

const fn s(
    site_code: &'static str,
    branch_code: &'static str,
    town: &'static str,
    gln: &'static str,
    etims: Option<&'static str>,
    route: Option<(&'static str, Option<i16>)>,
) -> DemoSite {
    DemoSite {
        site_code,
        branch_code,
        town,
        gln,
        etims,
        route,
    }
}

/// Plan section 5, in its order (which numbers the `DEMO-` codes 0001-0012).
pub(crate) const SITES: &[DemoSite] = &[
    s("HQ", "MAIN", "Nairobi", "9521234000013", None, None),
    s(
        "NKU",
        "NAKURU",
        "Nakuru",
        "9521234000112",
        Some("01"),
        Some(("A", Some(1))),
    ),
    s(
        "KCO",
        "KERICHO",
        "Kericho",
        "9521234000129",
        Some("02"),
        Some(("A", Some(2))),
    ),
    s(
        "NDI",
        "NANDI",
        "Nandi",
        "9521234000136",
        Some("03"),
        Some(("A", Some(3))),
    ),
    s(
        "KKG",
        "KAKAMEGA",
        "Kakamega",
        "9521234000143",
        Some("04"),
        Some(("A", Some(4))),
    ),
    s(
        "NRK",
        "NAROK",
        "Narok",
        "9521234000150",
        Some("05"),
        Some(("B", Some(1))),
    ),
    s(
        "BMT",
        "BOMET",
        "Bomet",
        "9521234000167",
        Some("06"),
        Some(("B", Some(2))),
    ),
    s(
        "MGR",
        "MIGORI",
        "Migori",
        "9521234000174",
        Some("07"),
        Some(("B", Some(3))),
    ),
    s(
        "MSA",
        "MOMBASA",
        "Mombasa",
        "9521234000181",
        Some("08"),
        Some(("C", Some(1))),
    ),
    s(
        "MLD",
        "MALINDI",
        "Malindi",
        "9521234000198",
        Some("09"),
        Some(("C", Some(2))),
    ),
    s(
        "GSA",
        "GARISSA",
        "Garissa",
        "9521234000204",
        Some("10"),
        Some(("D", Some(1))),
    ),
    // Route E is next door: on premises, no stop.
    s(
        "NBO",
        "NAIROBI",
        "Nairobi",
        "9521234000211",
        Some("00"),
        Some(("E", None)),
    ),
];

/// The details the seed gives the `n`th site (1-based).
pub(crate) fn details(n: usize, site: &DemoSite) -> SiteCompliance {
    let demo = |kind: &str| Some(format!("DEMO-{kind}-{n:04}"));
    SiteCompliance {
        site_code: site.site_code.into(),
        town: site.town.into(),
        // Registered names wait for the owner (plan section 18, questions 1-2).
        legal_name: None,
        gln: Some(site.gln.into()),
        etims_branch_id: site.etims.map(Into::into),
        ppb_licence_no: demo("PPB-PREM"),
        ppb_licence_expires_on: Some(date!(2027 - 12 - 31)),
        facility_360_id: demo("F360"),
        pharmacist_name: Some("Demo pharmacist".into()),
        pharmacist_registration: demo("PPB-PHARM"),
        practice_360_id: demo("P360"),
        route_code: site.route.map(|(r, _)| r.into()),
        route_stop: site.route.and_then(|(_, stop)| stop),
    }
}

/// `BR-A=MSA` pairs: branch code to site code.
pub(crate) fn parse_map(raw: &[String]) -> anyhow::Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for pair in raw {
        let (branch, site) = pair
            .split_once('=')
            .with_context(|| format!("--map {pair}: write it as BRANCH=SITE, such as BR-A=MSA"))?;
        let site = site.trim().to_ascii_uppercase();
        if !SITES.iter().any(|s| s.site_code == site) {
            bail!("--map {pair}: {site} is not one of the plan's 12 site codes");
        }
        if out.values().any(|s| *s == site) {
            bail!("--map: {site} is given twice");
        }
        out.insert(branch.trim().to_ascii_uppercase(), site);
    }
    Ok(out)
}

#[derive(Debug, Default)]
pub(crate) struct Report {
    pub(crate) saved: Vec<String>,
    pub(crate) kept: Vec<String>,
    pub(crate) created: Vec<String>,
    pub(crate) missing: Vec<String>,
    pub(crate) unmatched_branches: Vec<String>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |v: &[String]| {
            if v.is_empty() {
                "none".into()
            } else {
                v.join(", ")
            }
        };
        writeln!(
            f,
            "gs1 demo seed (demo codes only: DEMO – NOT FOR REAL STOCK)"
        )?;
        writeln!(f, "sites given demo details: {}", list(&self.saved))?;
        writeln!(f, "sites already set, kept: {}", list(&self.kept))?;
        writeln!(f, "branches created: {}", list(&self.created))?;
        writeln!(
            f,
            "sites with no branch (use --create-missing or --map): {}",
            list(&self.missing)
        )?;
        write!(
            f,
            "branches that are no plan site: {}",
            list(&self.unmatched_branches)
        )
    }
}

pub(crate) async fn run(
    store: &PgDirectory,
    org: &Organization,
    actor: &Actor,
    map: &BTreeMap<String, String>,
    create_missing: bool,
) -> anyhow::Result<Report> {
    let meta = CommandMeta {
        organization_id: org.id,
        actor: actor.clone(),
        request_id: None,
        idempotency: None,
    };
    if store.org_compliance(org.id).await?.settings.gs1_mode == Gs1Mode::Live {
        bail!("refusing to seed demo codes: {} is live", org.code);
    }
    let mut report = Report::default();
    let mut branches = store.list_branches(org.id).await?;
    // Which plan site each branch is: the map first, then the CSV code.
    let site_of = |code: &str| -> Option<&'static DemoSite> {
        match map.get(code) {
            Some(site) => SITES.iter().find(|s| s.site_code == site),
            None => SITES
                .iter()
                .find(|s| s.branch_code == code && !map.values().any(|m| m == s.site_code)),
        }
    };
    for code in map.keys() {
        if !branches.iter().any(|b| b.code == *code) {
            bail!("--map: there is no branch {code}");
        }
    }
    for (n, site) in SITES.iter().enumerate() {
        let found = branches
            .iter()
            .find(|b| site_of(&b.code).is_some_and(|s| s.site_code == site.site_code))
            .cloned();
        let branch = match found {
            Some(b) => b,
            None if create_missing => {
                let kind = if site.site_code == "HQ" {
                    BranchKind::MainWarehouse
                } else {
                    BranchKind::Branch
                };
                let b = organization::create_branch(
                    store,
                    &meta,
                    site.branch_code,
                    site.town,
                    kind,
                    None,
                )
                .await
                .with_context(|| format!("creating branch {}", site.branch_code))?;
                report.created.push(format!("{} {}", b.code, b.name));
                branches.push(b.clone());
                b
            }
            None => {
                report.missing.push(site.site_code.into());
                continue;
            }
        };
        let current = store
            .get_site(org.id, branch.id)
            .await?
            .context("branch vanished")?;
        let label = format!("{} = {} {}", branch.code, site.site_code, site.town);
        if current.compliance.is_some() {
            report.kept.push(label);
            continue;
        }
        let new = details(n + 1, site);
        let is_main = branch.kind == BranchKind::MainWarehouse;
        new.check(is_main, !is_main)
            .map_err(|e| anyhow::anyhow!("{label}: {e}"))?;
        let changes = site_diff(None, &new);
        store
            .save_site(
                &meta,
                branch.id,
                0,
                &new,
                &changes,
                "GS1 demo seed (plan section 5)",
            )
            .await
            .with_context(|| label.clone())?;
        report.saved.push(label);
    }
    report.unmatched_branches = branches
        .iter()
        .filter(|b| site_of(&b.code).is_none())
        .map(|b| format!("{} {}", b.code, b.name))
        .collect();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use medina_domain::gs1::Gln;
    use medina_domain::organization::Code;
    use sqlx::PgPool;

    #[test]
    fn every_demo_gln_is_valid_and_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for (n, site) in SITES.iter().enumerate() {
            assert!(Gln::parse(site.gln).is_ok(), "{}", site.site_code);
            assert!(seen.insert(site.gln));
            let is_main = site.site_code == "HQ";
            details(n + 1, site)
                .check(is_main, !is_main)
                .unwrap_or_else(|e| panic!("{}: {e}", site.site_code));
        }
        assert_eq!(SITES.len(), 12);
        assert_eq!(
            details(12, &SITES[11]).ppb_licence_no.as_deref(),
            Some("DEMO-PPB-PREM-0012")
        );
    }

    #[test]
    fn the_map_names_plan_sites_once() {
        let m = parse_map(&["br-a=msa".into()]).unwrap();
        assert_eq!(m.get("BR-A").map(String::as_str), Some("MSA"));
        assert!(parse_map(&["BR-A".into()]).is_err());
        assert!(parse_map(&["BR-A=KSM".into()]).is_err());
        assert!(parse_map(&["BR-A=MSA".into(), "BR-B=MSA".into()]).is_err());
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn twelve_sites_from_three_branches_and_a_map(pool: PgPool) {
        let store = PgDirectory::new(pool.clone());
        let actor = Actor::OperatorCli {
            label: "cli:test".into(),
        };
        let org = store
            .create_organization(&Code::parse("code", "MEDINA").unwrap(), "Medina", &actor)
            .await
            .unwrap();
        let meta = CommandMeta {
            organization_id: org.id,
            actor: actor.clone(),
            request_id: None,
            idempotency: None,
        };
        // As in UAT: MAIN, BR-A Mombasa, BR-B Kisumu.
        for (code, name, kind) in [
            ("MAIN", "Nairobi", BranchKind::MainWarehouse),
            ("BR-A", "Mombasa", BranchKind::Branch),
            ("BR-B", "Kisumu", BranchKind::Branch),
        ] {
            organization::create_branch(&store, &meta, code, name, kind, None)
                .await
                .unwrap();
        }
        let map = parse_map(&["BR-A=MSA".into()]).unwrap();
        let report = run(&store, &org, &actor, &map, false).await.unwrap();
        assert_eq!(report.saved, ["MAIN = HQ Nairobi", "BR-A = MSA Mombasa"]);
        assert_eq!(report.missing.len(), 10);
        assert_eq!(report.unmatched_branches, ["BR-B Kisumu"]);

        let report = run(&store, &org, &actor, &map, true).await.unwrap();
        assert_eq!(report.created.len(), 10);
        assert_eq!(report.saved.len(), 10);
        assert_eq!(report.kept.len(), 2);
        let sites = store.list_sites(org.id).await.unwrap();
        let with_details = sites.iter().filter(|s| s.compliance.is_some()).count();
        assert_eq!(with_details, 12);
        let nbo = sites
            .iter()
            .find(|s| s.branch_code == "NAIROBI")
            .and_then(|s| s.compliance.clone())
            .unwrap();
        assert_eq!(nbo.etims_branch_id.as_deref(), Some("00"));
        assert_eq!(nbo.route_code.as_deref(), Some("E"));

        let again = run(&store, &org, &actor, &map, true).await.unwrap();
        assert!(again.saved.is_empty() && again.created.is_empty());
        assert_eq!(again.kept.len(), 12);
        let history: i64 = sqlx::query_scalar("SELECT count(*) FROM compliance_settings_history")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(history > 0, "the seed is in the history like any change");
    }
}
