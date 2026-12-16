//! Synthetic development data. Users match `deploy/keycloak/medina-realm.json`.
//! Names are marked "(dev)" and emails use the reserved `.test` domain. Nothing here
//! describes real Medina branches, staff or stock.

use anyhow::Context;
use medina_application::AppError;
use medina_application::context::{Actor, CommandMeta};
use medina_application::identity::members::{self, AccessInput};
use medina_application::organization;
use medina_application::ports::store::{Branch, BranchChanges, OrganizationStore};
use medina_domain::organization::{BranchKind, Code, LocationType};
use medina_domain::shared::ids::BranchId;
use medina_infrastructure::postgres::PgDirectory;

pub const ORG_CODE: &str = "MEDINA";

struct SeedBranch {
    code: &'static str,
    name: &'static str,
    /// The name an older seed gave it; a branch still called this is renamed.
    old_name: &'static str,
    kind: BranchKind,
    locations: &'static [(&'static str, &'static str, LocationType)],
}

const BRANCHES: &[SeedBranch] = &[
    SeedBranch {
        code: "MAIN",
        name: "Nairobi (dev)",
        old_name: "Main Warehouse (dev)",
        kind: BranchKind::MainWarehouse,
        locations: &[
            ("MAIN.WH", "Main warehouse floor", LocationType::Warehouse),
            ("MAIN.TRANSIT", "Outbound transit", LocationType::Transit),
        ],
    },
    SeedBranch {
        code: "BR-A",
        name: "Kisumu (dev)",
        old_name: "Branch A (dev)",
        kind: BranchKind::Branch,
        locations: &[("BR-A.STORE", "Kisumu store", LocationType::Store)],
    },
    SeedBranch {
        code: "BR-B",
        name: "Mombasa (dev)",
        old_name: "Branch B (dev)",
        kind: BranchKind::Branch,
        locations: &[("BR-B.STORE", "Mombasa store", LocationType::Store)],
    },
];

/// (email, display name, roles, branch codes; empty = all branches)
const USERS: &[(&str, &str, &[&str], &[&str])] = &[
    // Both admins are super admins (BD-40, BD-46): every module, and two of them so one
    // approves what the other drafts; nobody approves their own work (ADR 0009).
    (
        "admin@medina.test",
        "Dev Admin",
        &["system_admin", "super_admin"],
        &[],
    ),
    (
        "admin2@medina.test",
        "Dev Admin 2",
        &["system_admin", "super_admin"],
        &[],
    ),
    (
        "agent.a@medina.test",
        "Dev Telesales Agent A",
        &["telesales_agent"],
        &["BR-A"],
    ),
    (
        "supervisor@medina.test",
        "Dev Sales Supervisor",
        &["sales_supervisor"],
        &[],
    ),
    (
        "warehouse@medina.test",
        "Dev Warehouse Operator",
        &["warehouse_operator"],
        &["MAIN"],
    ),
    // Picks and dispatches Branch A's own sales; `head.a@` checks the packing (four eyes).
    (
        "warehouse.a@medina.test",
        "Dev Warehouse Operator A",
        &["warehouse_operator"],
        &["BR-A"],
    ),
    (
        "branch.b@medina.test",
        "Dev Branch B Operator",
        &["branch_operator"],
        &["BR-B"],
    ),
    ("auditor@medina.test", "Dev Auditor", &["auditor"], &[]),
    (
        "head.a@medina.test",
        "Dev Head of Branch A",
        &["branch_manager"],
        &["BR-A"],
    ),
    (
        "head.main@medina.test",
        "Dev Head of Main",
        &["branch_manager"],
        &["MAIN"],
    ),
    ("director@medina.test", "Dev Director", &["director"], &[]),
    // Finance proposes the pricing settings and the director approves them (BD-42), so the
    // dev stack has settings in force; a migration never approves them.
    (
        "finance@medina.test",
        "Dev Finance Officer",
        &["finance_officer"],
        &[],
    ),
    // The prototype walkthrough's people (`prototype.rs`): the buyer also drafts catalogue
    // records, which the head of main approves (BD-46); a receiving clerk and a verifier
    // who is not the clerk.
    (
        "buyer@medina.test",
        "Dev Buyer",
        &["procurement_officer"],
        &["MAIN", "BR-A"],
    ),
    (
        "receiving@medina.test",
        "Dev Receiving Clerk",
        &["receiving_clerk"],
        &["MAIN", "BR-A"],
    ),
    (
        "verifier@medina.test",
        "Dev Receiving Verifier",
        &["receiving_verifier"],
        &["MAIN", "BR-A"],
    ),
];

fn skip_duplicate<T>(result: Result<T, AppError>) -> anyhow::Result<Option<T>> {
    match result {
        Ok(v) => Ok(Some(v)),
        Err(AppError::Duplicate { .. }) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub async fn run(store: &PgDirectory, actor: &Actor) -> anyhow::Result<()> {
    let org = match store.find_organization(ORG_CODE).await? {
        Some(org) => org,
        None => {
            let code = Code::parse("code", ORG_CODE)?;
            store
                .create_organization(&code, "Medina Remedies (dev)", actor)
                .await?
        }
    };
    let meta = CommandMeta {
        organization_id: org.id,
        actor: actor.clone(),
        request_id: None,
        idempotency: None,
    };

    let existing: Vec<Branch> = store.list_branches(org.id).await?;
    for b in BRANCHES {
        let branch = match existing.iter().find(|e| e.code == b.code) {
            // Only the old seeded name: one an administrator chose is kept.
            Some(found) if found.name == b.old_name => {
                let changes = BranchChanges {
                    name: Some(b.name.to_owned()),
                    timezone: None,
                    active: None,
                };
                store
                    .update_branch(&meta, found.id, found.version, &changes)
                    .await?
            }
            Some(found) => found.clone(),
            None => organization::create_branch(store, &meta, b.code, b.name, b.kind, None).await?,
        };
        for (code, name, kind) in b.locations {
            skip_duplicate(
                organization::create_location(store, &meta, branch.id, None, code, name, *kind)
                    .await,
            )?;
        }
    }

    let branches = store.list_branches(org.id).await?;
    let branch_id = |code: &str| -> anyhow::Result<BranchId> {
        branches
            .iter()
            .find(|b| b.code == code)
            .map(|b| b.id)
            .with_context(|| format!("branch {code} missing"))
    };
    for (email, name, roles, branch_codes) in USERS {
        let access = AccessInput {
            roles: roles.iter().map(|r| (*r).to_owned()).collect(),
            all_branches: branch_codes.is_empty(),
            branch_ids: branch_codes
                .iter()
                .map(|c| branch_id(c))
                .collect::<anyhow::Result<_>>()?,
        };
        let created =
            skip_duplicate(members::invite_member(store, &meta, email, name, &access).await)?;
        println!(
            "{} {email} [{}]",
            if created.is_some() {
                "invited "
            } else {
                "exists  "
            },
            roles.join(", ")
        );
    }
    crate::prototype::run(store, &org).await?;
    crate::customers_seed::run(store, &org).await?;
    println!(
        "dev seed complete for organization {} ({})",
        org.code, org.id
    );
    Ok(())
}
