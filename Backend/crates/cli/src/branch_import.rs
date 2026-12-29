//! `org import-branches`: creates an organization's branches from a CSV file, each with one
//! location to hold stock. Safe to re-run: what is already there is never changed, so a
//! name an administrator edited since stays.

use std::collections::BTreeSet;

use anyhow::{Context, bail, ensure};
use medina_application::context::CommandMeta;
use medina_application::organization;
use medina_application::ports::store::{Branch, OrganizationStore};
use medina_domain::organization::{BranchKind, Code, LocationType, display_name};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRow {
    code: String,
    name: String,
    kind: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub code: String,
    pub name: String,
    pub kind: BranchKind,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub created: Vec<String>,
    /// Already there; the name in the system is kept.
    pub existing: Vec<String>,
    /// Location codes created.
    pub locations: Vec<String>,
}

/// Reads and checks the whole file, so a bad row stops the import before anything is written.
pub fn parse(bytes: &[u8]) -> anyhow::Result<Vec<Row>> {
    // Excel saves "CSV UTF-8" with a byte order mark.
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .from_reader(bytes);
    let mut rows = Vec::new();
    let mut codes = BTreeSet::new();
    for (i, record) in reader.deserialize::<FileRow>().enumerate() {
        let n = i + 1;
        let raw = record.with_context(|| format!("branch {n} in the file"))?;
        let row = Row {
            code: Code::parse("code", &raw.code)
                .with_context(|| format!("branch {n} in the file"))?
                .as_str()
                .to_owned(),
            name: display_name("name", &raw.name)
                .with_context(|| format!("branch {n} in the file"))?,
            kind: raw
                .kind
                .parse()
                .with_context(|| format!("branch {n} in the file"))?,
        };
        ensure!(
            codes.insert(row.code.clone()),
            "branch code {} is in the file twice",
            row.code
        );
        rows.push(row);
    }
    ensure!(!rows.is_empty(), "the file has no branches");
    Ok(rows)
}

/// The file must agree with what is there: same kind for a known code, one main warehouse.
fn check(rows: &[Row], existing: &[Branch]) -> anyhow::Result<()> {
    let mut main: BTreeSet<&str> = existing
        .iter()
        .filter(|b| b.kind == BranchKind::MainWarehouse)
        .map(|b| b.code.as_str())
        .collect();
    for row in rows {
        if let Some(found) = existing.iter().find(|b| b.code == row.code)
            && found.kind != row.kind
        {
            bail!(
                "branch {} is already a {}, the file says {}",
                row.code,
                found.kind,
                row.kind
            );
        }
        if row.kind == BranchKind::MainWarehouse {
            main.insert(&row.code);
        }
    }
    ensure!(
        main.len() <= 1,
        "an organization has one main warehouse, not {}",
        main.into_iter().collect::<Vec<_>>().join(" and ")
    );
    Ok(())
}

pub async fn run<S: OrganizationStore>(
    store: &S,
    meta: &CommandMeta,
    rows: &[Row],
) -> anyhow::Result<Report> {
    let existing = store.list_branches(meta.organization_id).await?;
    check(rows, &existing)?;
    let mut report = Report::default();
    for row in rows {
        let branch = match existing.iter().find(|b| b.code == row.code) {
            Some(found) => {
                report.existing.push(row.code.clone());
                found.clone()
            }
            None => {
                let new =
                    organization::create_branch(store, meta, &row.code, &row.name, row.kind, None)
                        .await?;
                report.created.push(row.code.clone());
                new
            }
        };
        // Checked for branches already there too: a run that stopped between a branch and
        // its location is finished by the next one. Transit and dispatch make themselves.
        let holds_stock = store
            .list_locations(meta.organization_id, branch.id)
            .await?
            .iter()
            .any(|l| {
                !matches!(
                    l.location_type,
                    LocationType::Transit | LocationType::Dispatch
                )
            });
        if !holds_stock {
            let (suffix, label, kind) = match row.kind {
                BranchKind::MainWarehouse => ("WH", "warehouse", LocationType::Warehouse),
                BranchKind::Branch => ("STORE", "store", LocationType::Store),
            };
            let code = format!("{}.{suffix}", row.code);
            let name = format!("{} {label}", branch.name);
            organization::create_location(store, meta, branch.id, None, &code, &name, kind).await?;
            report.locations.push(code);
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use medina_application::context::Actor;
    use medina_infrastructure::postgres::PgDirectory;
    use sqlx::PgPool;

    use super::*;

    /// The file the runbook imports.
    const MEDINA: &[u8] = include_bytes!("../../../deploy/branches/medina.csv");

    fn error(csv: &str) -> String {
        format!("{:#}", parse(csv.as_bytes()).expect_err("refused"))
    }

    #[test]
    fn the_medina_file_lists_the_eleven_branches() {
        let rows = parse(MEDINA).expect("file");
        let codes: Vec<&str> = rows.iter().map(|r| &*r.code).collect();
        assert_eq!(
            codes,
            [
                "MAIN", "KAKAMEGA", "MALINDI", "MIGORI", "MOMBASA", "NAKURU", "NANDI", "NAROK",
                "BOMET", "KERICHO", "GARISSA"
            ]
        );
        assert!(
            rows.iter()
                .all(|r| (r.kind == BranchKind::MainWarehouse) == (r.code == "MAIN"))
        );
    }

    #[test]
    fn a_file_is_refused_with_the_row_that_is_wrong() {
        assert!(error("code,name,kind\nA,Town,branch\nB B,Town,branch\n").contains("branch 2"));
        assert!(error("code,name,kind\nA,Town,depot\n").contains("branch 1"));
        assert!(error("code,name,kind\nA,,branch\n").contains("branch 1"));
        assert!(error("code,name,kind\nA,Town,branch\na,City,branch\n").contains("twice"));
        assert!(error("code,name,kind\n").contains("no branches"));
        assert!(error("code,name\nA,Town\n").contains("kind"));
    }

    #[test]
    fn a_file_saved_by_excel_is_read() {
        let rows = parse(b"\xef\xbb\xbfcode,name,kind\r\nnyeri, Nyeri ,branch\r\n").expect("file");
        assert_eq!(
            rows,
            [Row {
                code: "NYERI".into(),
                name: "Nyeri".into(),
                kind: BranchKind::Branch
            }]
        );
    }

    async fn organization(pool: &PgPool) -> (PgDirectory, CommandMeta) {
        let store = PgDirectory::new(pool.clone());
        let actor = Actor::OperatorCli {
            label: "cli:test".into(),
        };
        let code = Code::parse("code", "TEST").expect("code");
        let org = store
            .create_organization(&code, "Test", &actor)
            .await
            .expect("organization");
        let meta = CommandMeta {
            organization_id: org.id,
            actor,
            request_id: None,
            idempotency: None,
        };
        (store, meta)
    }

    async fn locations(pool: &PgPool) -> Vec<String> {
        sqlx::query_scalar("SELECT code::text FROM locations ORDER BY code")
            .fetch_all(pool)
            .await
            .expect("locations")
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn branches_are_created_once_and_edited_names_are_kept(pool: PgPool) {
        let (store, meta) = organization(&pool).await;
        let rows = parse(MEDINA).expect("file");
        let first = run(&store, &meta, &rows).await.expect("import");
        assert_eq!(first.created.len(), 11);
        assert_eq!(first.locations.len(), 11);
        assert!(first.existing.is_empty());

        // An administrator renames one, and one lost its location to a run that stopped.
        sqlx::query("UPDATE branches SET name = 'Coast' WHERE code = 'MOMBASA'")
            .execute(&pool)
            .await
            .expect("rename");
        sqlx::query("DELETE FROM locations WHERE code = 'NAROK.STORE'")
            .execute(&pool)
            .await
            .expect("no location");

        let second = run(&store, &meta, &rows).await.expect("again");
        assert!(second.created.is_empty());
        assert_eq!(second.existing.len(), 11);
        assert_eq!(second.locations, ["NAROK.STORE"]);
        let branches = store
            .list_branches(meta.organization_id)
            .await
            .expect("list");
        assert_eq!(branches.len(), 11);
        assert!(
            branches
                .iter()
                .any(|b| b.code == "MOMBASA" && b.name == "Coast")
        );
        let codes = locations(&pool).await;
        assert_eq!(codes.len(), 11);
        assert!(codes.contains(&"MAIN.WH".to_owned()));
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn a_file_that_disagrees_with_the_system_writes_nothing(pool: PgPool) {
        let (store, meta) = organization(&pool).await;
        let rows = |csv: &str| parse(csv.as_bytes()).expect("file");
        run(
            &store,
            &meta,
            &rows("code,name,kind\nHQ,Town,main_warehouse\n"),
        )
        .await
        .expect("main");
        for csv in [
            "code,name,kind\nNEW,New,branch\nHQ2,City,main_warehouse\n",
            "code,name,kind\nNEW,New,branch\nHQ,Town,branch\n",
        ] {
            run(&store, &meta, &rows(csv)).await.expect_err("refused");
        }
        let branches = store
            .list_branches(meta.organization_id)
            .await
            .expect("list");
        assert_eq!(branches.len(), 1, "NEW was not created");
    }
}
