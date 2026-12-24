//! `gs1 hq-bins`: generates the plan's HQ planning layout (warehouse plan section 6, 2,101
//! bins) at the main warehouse, for development and rehearsal databases. Codes already there
//! are left untouched, so it is safe to re-run. No stock moves.

use anyhow::Context;
use medina_application::bins::prefix_of;
use medina_application::context::{Actor, CommandMeta};
use medina_application::ports::bins::{BinStore, GenerateOutcome};
use medina_application::ports::store::{Organization, OrganizationStore};
use medina_domain::bins::{generate, hq_layout};
use medina_domain::organization::BranchKind;
use medina_infrastructure::postgres::PgDirectory;

pub async fn run(
    store: &PgDirectory,
    org: &Organization,
    actor: &Actor,
    dry_run: bool,
) -> anyhow::Result<(GenerateOutcome, usize)> {
    let main = store
        .list_branches(org.id)
        .await?
        .into_iter()
        .find(|b| b.kind == BranchKind::MainWarehouse)
        .context("the organization has no main warehouse")?;
    let site = store
        .bin_site(org.id, main.id)
        .await?
        .context("the main warehouse was not found")?;
    let bins = generate(&prefix_of(&site)?, &hq_layout())?;
    let total = bins.len();
    if dry_run {
        return Ok((
            GenerateOutcome {
                created: 0,
                already_there: 0,
            },
            total,
        ));
    }
    let meta = CommandMeta {
        organization_id: org.id,
        actor: actor.clone(),
        request_id: None,
        idempotency: None,
    };
    Ok((store.generate_bins(&meta, &site, &bins).await?, total))
}
