//! `medina dev uat-users`: the people a user acceptance test or demo signs in as. Staff at
//! the main warehouse in Nairobi and at the Mombasa (BR-A) and Kisumu (BR-B) branches, the managing
//! director over all of them, and head-office finance, sales, buying, audit and IT.
//!
//! The people are fictional. Emails use the reserved `.test` domain, so no mail reaches
//! anyone. Each one is also in `deploy/keycloak/medina-realm.json` with the UAT password;
//! `scripts/uat-keycloak-users.sh` adds them to a Keycloak that imported the realm earlier.
//!
//! It also makes the sample data read like a real company for a demo: the organization is
//! "Medina Remedies", the branches and their stores are named after their towns, and the
//! sample customers, their contacts and the delivery routes lose "(dev)" and "(demo)".
//! Customers are renamed through the customer use case, as an administrator, so their
//! history shows it. Organization, location and route names have no use case that renames
//! them, so they are set directly, and only while they still hold a seeded name. A name an
//! administrator chose is kept. Running it again changes nothing.

use anyhow::Context;
use medina_application::AppError;
use medina_application::context::{Actor, CommandMeta, Page};
use medina_application::customers::{self, AddressInput, ContactInput, CustomerInput};
use medina_application::identity::Principal;
use medina_application::identity::members::{self, AccessInput};
use medina_application::ports::customers::{Customer, CustomerFilter};
use medina_application::ports::store::{
    BranchChanges, IdentityStore, Organization, OrganizationStore,
};
use medina_infrastructure::postgres::PgDirectory;
use sqlx::PgPool;

use crate::prototype::{Cast, act_as};

/// What the seeds add to a sample name.
const MARKS: &[&str] = &[" (dev)", " (demo)"];

fn unmarked(name: &str) -> Option<&str> {
    MARKS.iter().find_map(|m| name.strip_suffix(m))
}

/// `(code, name for UAT, names the dev seed has given it)`. Branch A is Mombasa: the
/// customers, delivery routes (Mombasa Island, Nyali), agreements and orders the seeds make for
/// it are all Mombasa's, and Branch B's are Kisumu's, whatever `dev seed` calls them (it calls
/// BR-A Kakamega since the real-branches merge). Any other seeded branch just loses its mark.
const BRANCH_NAMES: &[(&str, &str, &[&str])] = &[
    ("MAIN", "Nairobi", &["Nairobi (dev)"]),
    ("BR-A", "Mombasa", &["Kisumu (dev)", "Kakamega (dev)"]),
    ("BR-B", "Kisumu", &["Mombasa (dev)"]),
];

/// `(location code, name for UAT)`.
const LOCATION_NAMES: &[(&str, &str)] = &[
    ("BR-A.STORE", "Mombasa store"),
    ("BR-B.STORE", "Kisumu store"),
];

pub(crate) struct UatUser {
    pub(crate) email: &'static str,
    pub(crate) name: &'static str,
    pub(crate) title: &'static str,
    pub(crate) roles: &'static [&'static str],
    /// Branch codes; empty is every branch.
    pub(crate) branches: &'static [&'static str],
}

const fn user(
    email: &'static str,
    name: &'static str,
    title: &'static str,
    roles: &'static [&'static str],
    branches: &'static [&'static str],
) -> UatUser {
    UatUser {
        email,
        name,
        title,
        roles,
        branches,
    }
}

const ALL: &[&str] = &[];
const ADMIN: &[&str] = &["system_admin", "super_admin"];

/// Everyone, head office first, then each site.
pub(crate) const USERS: &[UatUser] = &[
    user(
        "margaret.wairimu@medinaremedies.test",
        "Margaret Wairimu",
        "Managing Director",
        &["director"],
        ALL,
    ),
    user(
        "brian.otieno@medinaremedies.test",
        "Brian Otieno",
        "IT and Systems Administrator",
        ADMIN,
        ALL,
    ),
    user(
        "faith.wambui@medinaremedies.test",
        "Faith Wambui",
        "Operations Administrator",
        ADMIN,
        ALL,
    ),
    user(
        "lucy.njeri@medinaremedies.test",
        "Lucy Njeri",
        "Finance Officer",
        &["finance_officer"],
        ALL,
    ),
    user(
        "grace.achieng@medinaremedies.test",
        "Grace Achieng",
        "Sales Supervisor",
        &["sales_supervisor"],
        ALL,
    ),
    user(
        "samuel.kiprono@medinaremedies.test",
        "Samuel Kiprono",
        "Procurement Officer",
        &["procurement_officer"],
        ALL,
    ),
    user(
        "daniel.mutua@medinaremedies.test",
        "Daniel Mutua",
        "Internal Auditor",
        &["auditor"],
        ALL,
    ),
    // Nairobi: the main warehouse.
    user(
        "james.mwangi@medinaremedies.test",
        "James Mwangi",
        "Nairobi Branch Manager",
        &["branch_manager"],
        &["MAIN"],
    ),
    user(
        "kevin.ochieng@medinaremedies.test",
        "Kevin Ochieng",
        "Nairobi Warehouse Operator",
        &["warehouse_operator"],
        &["MAIN"],
    ),
    user(
        "mercy.wanjiku@medinaremedies.test",
        "Mercy Wanjiku",
        "Nairobi Receiving Clerk",
        &["receiving_clerk"],
        &["MAIN"],
    ),
    user(
        "joseph.kariuki@medinaremedies.test",
        "Joseph Kariuki",
        "Nairobi Quality Verifier",
        &["receiving_verifier"],
        &["MAIN"],
    ),
    user(
        "esther.nyambura@medinaremedies.test",
        "Esther Nyambura",
        "Nairobi Telesales Agent",
        &["telesales_agent"],
        &["MAIN"],
    ),
    // Mombasa (Branch A).
    user(
        "halima.omar@medinaremedies.test",
        "Halima Omar",
        "Mombasa Branch Manager",
        &["branch_manager"],
        &["BR-A"],
    ),
    user(
        "zainab.said@medinaremedies.test",
        "Zainab Said",
        "Mombasa Warehouse Operator",
        &["warehouse_operator"],
        &["BR-A"],
    ),
    user(
        "rashid.mwinyi@medinaremedies.test",
        "Rashid Mwinyi",
        "Mombasa Receiving Clerk",
        &["receiving_clerk"],
        &["BR-A"],
    ),
    user(
        "mwanaisha.juma@medinaremedies.test",
        "Mwanaisha Juma",
        "Mombasa Quality Verifier",
        &["receiving_verifier"],
        &["BR-A"],
    ),
    user(
        "salim.abdalla@medinaremedies.test",
        "Salim Abdalla",
        "Mombasa Telesales Agent",
        &["telesales_agent"],
        &["BR-A"],
    ),
    // Kisumu (Branch B).
    user(
        "moses.onyango@medinaremedies.test",
        "Moses Onyango",
        "Kisumu Branch Manager",
        &["branch_manager"],
        &["BR-B"],
    ),
    user(
        "collins.omondi@medinaremedies.test",
        "Collins Omondi",
        "Kisumu Warehouse Operator",
        &["warehouse_operator"],
        &["BR-B"],
    ),
    user(
        "beatrice.adhiambo@medinaremedies.test",
        "Beatrice Adhiambo",
        "Kisumu Receiving Clerk",
        &["receiving_clerk"],
        &["BR-B"],
    ),
    user(
        "victor.ouma@medinaremedies.test",
        "Victor Ouma",
        "Kisumu Quality Verifier",
        &["receiving_verifier"],
        &["BR-B"],
    ),
    user(
        "diana.akinyi@medinaremedies.test",
        "Diana Akinyi",
        "Kisumu Telesales Agent",
        &["telesales_agent"],
        &["BR-B"],
    ),
];

/// Who takes each step of `dev uat-seed`.
pub(crate) const CAST: Cast = Cast {
    maker: "samuel.kiprono@medinaremedies.test",
    checker: "james.mwangi@medinaremedies.test",
    buyer: "samuel.kiprono@medinaremedies.test",
    director: "margaret.wairimu@medinaremedies.test",
    clerk: "mercy.wanjiku@medinaremedies.test",
    verifier: "joseph.kariuki@medinaremedies.test",
    finance: "lucy.njeri@medinaremedies.test",
    branch_head: "halima.omar@medinaremedies.test",
    dispatcher: "kevin.ochieng@medinaremedies.test",
    admin: "brian.otieno@medinaremedies.test",
    admin2: "faith.wambui@medinaremedies.test",
};

/// Renames the branches and invites everyone not yet invited. Needs `seed::run` first.
pub async fn run(
    store: &PgDirectory,
    pool: &PgPool,
    org: &Organization,
    actor: &Actor,
) -> anyhow::Result<()> {
    let meta = CommandMeta {
        organization_id: org.id,
        actor: actor.clone(),
        request_id: None,
        idempotency: None,
    };
    let branches = store.list_branches(org.id).await?;
    for found in &branches {
        let name = match BRANCH_NAMES.iter().find(|(code, ..)| found.code == *code) {
            Some((_, name, dev_names)) if dev_names.contains(&found.name.as_str()) => *name,
            Some(_) => continue,
            None => match unmarked(&found.name) {
                Some(name) => name,
                None => continue,
            },
        };
        let changes = BranchChanges {
            name: Some(name.to_owned()),
            timezone: None,
            active: None,
        };
        store
            .update_branch(&meta, found.id, found.version, &changes)
            .await?;
        println!("renamed  {} to {name}", found.code);
    }
    for u in USERS {
        let access = AccessInput {
            roles: u.roles.iter().map(|r| (*r).to_owned()).collect(),
            all_branches: u.branches.is_empty(),
            branch_ids: u
                .branches
                .iter()
                .map(|code| {
                    branches
                        .iter()
                        .find(|b| b.code == *code)
                        .map(|b| b.id)
                        .with_context(|| format!("branch {code} missing"))
                })
                .collect::<anyhow::Result<_>>()?,
        };
        let created = match members::invite_member(store, &meta, u.email, u.name, &access).await {
            Ok(_) => true,
            Err(AppError::Duplicate { .. }) => false,
            Err(e) => return Err(e.into()),
        };
        println!(
            "{} {} ({}) [{}]",
            if created { "invited " } else { "exists  " },
            u.email,
            u.title,
            u.roles.join(", ")
        );
    }
    names(pool, org).await?;
    let members = store
        .list_members(org.id, Page::new(Some(Page::MAX_LIMIT), None)?)
        .await?
        .items;
    let admin = act_as(store, org, &members, CAST.admin).await?;
    customer_names(store, &admin).await
}

/// The organization, store and route names, while they are still the seeded ones.
async fn names(pool: &PgPool, org: &Organization) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    let renamed = sqlx::query(
        "UPDATE organizations SET name = 'Medina Remedies', version = version + 1,
                updated_at = now()
          WHERE id = $1 AND name = 'Medina Remedies (dev)'",
    )
    .bind(org.id.as_uuid())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if renamed > 0 {
        println!("renamed  organization to Medina Remedies");
    }
    for (code, name) in LOCATION_NAMES {
        let renamed = sqlx::query(
            "UPDATE locations SET name = $3, version = version + 1, updated_at = now()
              WHERE organization_id = $1 AND code = $2
                AND name IN ('Branch A store', 'Branch B store', 'Kisumu store', 'Mombasa store',
                             'Kakamega store')
                AND name <> $3",
        )
        .bind(org.id.as_uuid())
        .bind(code)
        .bind(name)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if renamed > 0 {
            println!("renamed  {code} to {name}");
        }
    }
    let routes = sqlx::query(
        "UPDATE delivery_routes SET name = left(name, length(name) - 6)
          WHERE organization_id = $1 AND name LIKE '% (dev)'",
    )
    .bind(org.id.as_uuid())
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if routes > 0 {
        println!("renamed  {routes} delivery routes");
    }
    tx.commit().await?;
    Ok(())
}

/// Takes "(dev)" and "(demo)" off the customers' and their contacts' names.
async fn customer_names(store: &PgDirectory, admin: &Principal) -> anyhow::Result<()> {
    let found = customers::list_customers(
        store,
        admin,
        &CustomerFilter::default(),
        Page::new(Some(Page::MAX_LIMIT), None)?,
    )
    .await?
    .items;
    for summary in found {
        let c = customers::get_customer(store, admin, summary.id).await?;
        let marked =
            unmarked(&c.name).is_some() || c.contacts.iter().any(|k| unmarked(&k.name).is_some());
        if !marked {
            continue;
        }
        let input = clean(&c);
        customers::update_customer(store, admin, None, c.id, c.version, &input)
            .await
            .with_context(|| format!("customer {}", c.code))?;
        println!("renamed  {} to {}", c.name, input.name);
    }
    Ok(())
}

/// The customer as it is, with the marks off its names.
fn clean(c: &Customer) -> CustomerInput {
    let strip = |name: &str| unmarked(name).unwrap_or(name).to_owned();
    CustomerInput {
        name: strip(&c.name),
        customer_type: c.customer_type,
        kra_pin: c.kra_pin.clone(),
        ppb_licence: c.ppb_licence.clone(),
        ppb_licence_expires_on: c.ppb_licence_expires_on.map(|d| d.to_string()),
        home_branch_id: c.home_branch_id,
        price_level: c.price_level,
        payment_terms: c.payment_terms,
        document_style: Some(c.document_style),
        notes: c.notes.clone(),
        legacy_code: c.legacy_code.clone(),
        contacts: c
            .contacts
            .iter()
            .map(|k| ContactInput {
                name: strip(&k.name),
                ..ContactInput::from(k)
            })
            .collect(),
        addresses: c
            .addresses
            .iter()
            .map(|a| AddressInput {
                label: a.label.clone(),
                address: a.address.clone(),
                town: a.town.clone(),
                route_id: a.route_id,
                delivery_days: a.delivery_days.clone(),
                is_default: a.is_default,
            })
            .collect(),
        // They are the same customers, renamed.
        confirm_not_duplicate: true,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    const REALM: &str = include_str!("../../../deploy/keycloak/medina-realm.json");

    #[test]
    fn every_uat_user_signs_in_with_the_uat_password() {
        let realm: serde_json::Value = serde_json::from_str(REALM).expect("realm");
        let users = realm["users"].as_array().expect("users");
        let emails: BTreeSet<_> = USERS.iter().map(|u| u.email).collect();
        assert_eq!(emails.len(), USERS.len(), "an email is used twice");
        for u in USERS {
            let found = users
                .iter()
                .find(|k| k["email"] == u.email)
                .unwrap_or_else(|| panic!("{} is not in the realm", u.email));
            assert_eq!(found["username"], u.email);
            assert_eq!(found["emailVerified"], true);
            assert_eq!(found["credentials"][0]["value"], "Medina-UAT-2026");
            let full = format!(
                "{} {}",
                found["firstName"].as_str().unwrap_or(""),
                found["lastName"].as_str().unwrap_or("")
            );
            assert_eq!(full, u.name);
        }
        for cast in [
            CAST.maker,
            CAST.checker,
            CAST.buyer,
            CAST.director,
            CAST.clerk,
            CAST.verifier,
            CAST.finance,
            CAST.branch_head,
            CAST.dispatcher,
            CAST.admin,
            CAST.admin2,
        ] {
            assert!(emails.contains(cast), "{cast}");
        }
    }
}
