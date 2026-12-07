//! Synthetic customers and delivery routes for development (plan `sales-customers`). Names
//! follow the sales design's sample data, marked "(dev)"; phone numbers are made up and
//! every customer is `synthetic`. Runs again without adding anything.

use anyhow::Context;
use medina_application::context::Page;
use medina_application::customers::{self, AddressInput, ContactInput, CustomerInput};
use medina_application::ports::customers::CustomerStore;
use medina_application::ports::store::{IdentityStore, Organization, OrganizationStore};
use medina_domain::pricing::PriceLevel;
use medina_domain::sales::customers::{ContactPurpose, CustomerType, PaymentTerms, Weekday};
use medina_domain::shared::ids::{BranchId, DeliveryRouteId};
use medina_infrastructure::postgres::PgDirectory;

use crate::prototype::{act_as, prefixed_key};

/// The sales supervisor keeps customers at every branch.
const KEEPER: &str = "supervisor@medina.test";

/// (branch code, route code, route name)
const ROUTES: &[(&str, &str, &str)] = &[
    ("MAIN", "N1", "Nairobi CBD (dev)"),
    ("MAIN", "N3", "Eastlands (dev)"),
    ("BR-A", "M1", "Mombasa Island (dev)"),
    ("BR-A", "M2", "Nyali (dev)"),
    ("BR-B", "K1", "Kisumu Town (dev)"),
    ("BR-B", "K2", "Kondele (dev)"),
];

struct SeedCustomer {
    key: &'static str,
    name: &'static str,
    customer_type: CustomerType,
    branch: Option<&'static str>,
    level: PriceLevel,
    terms: PaymentTerms,
    contact: Option<(&'static str, &'static str)>,
    address: Option<(
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static [Weekday],
    )>,
}

const CUSTOMERS: &[SeedCustomer] = &[
    SeedCustomer {
        key: "coast-care",
        name: "Coast Care Pharmacy (dev)",
        customer_type: CustomerType::Pharmacy,
        branch: Some("BR-A"),
        level: PriceLevel::Wholesale,
        terms: PaymentTerms::Days30,
        contact: Some(("Amina Hassan (dev)", "0700 000 412")),
        address: Some((
            "Main shop",
            "Links Road, Nyali",
            "Mombasa",
            "M2",
            &[Weekday::Tue, Weekday::Fri],
        )),
    },
    SeedCustomer {
        key: "lakeview",
        name: "Lakeview Chemists (dev)",
        customer_type: CustomerType::Pharmacy,
        branch: Some("BR-B"),
        level: PriceLevel::Wholesale,
        terms: PaymentTerms::Days30,
        contact: Some(("Otieno Ouma (dev)", "0700 000 131")),
        address: Some((
            "Town shop",
            "Oginga Odinga Street",
            "Kisumu",
            "K1",
            &[Weekday::Wed],
        )),
    },
    SeedCustomer {
        key: "uhuru",
        name: "Uhuru Clinic (dev)",
        customer_type: CustomerType::Clinic,
        branch: Some("MAIN"),
        level: PriceLevel::Retail,
        terms: PaymentTerms::Days14,
        contact: Some(("Wanjiru Kamau (dev)", "0700 000 087")),
        address: Some((
            "Clinic",
            "Jogoo Road",
            "Nairobi",
            "N3",
            &[Weekday::Mon, Weekday::Thu],
        )),
    },
    SeedCustomer {
        key: "jamii",
        name: "Jamii Dispensary (dev)",
        customer_type: CustomerType::Clinic,
        branch: Some("BR-B"),
        level: PriceLevel::Retail,
        terms: PaymentTerms::Days7,
        contact: Some(("Achieng Atieno (dev)", "0700 000 142")),
        address: Some((
            "Dispensary",
            "Kondele Market",
            "Kisumu",
            "K2",
            &[Weekday::Fri],
        )),
    },
    SeedCustomer {
        key: "walk-in",
        name: "Cash walk-in (dev)",
        customer_type: CustomerType::WalkIn,
        branch: None,
        level: PriceLevel::Retail,
        terms: PaymentTerms::Cash,
        contact: None,
        address: None,
    },
];

pub async fn run(store: &PgDirectory, org: &Organization) -> anyhow::Result<()> {
    let members = store
        .list_members(org.id, Page::new(Some(Page::MAX_LIMIT), None)?)
        .await?
        .items;
    let keeper = act_as(store, org, &members, KEEPER).await?;
    let branches = store.list_branches(org.id).await?;
    let branch = |code: &str| -> anyhow::Result<BranchId> {
        branches
            .iter()
            .find(|b| b.code == code)
            .map(|b| b.id)
            .with_context(|| format!("branch {code} missing"))
    };
    let mut routes: Vec<(&str, DeliveryRouteId)> = Vec::new();
    for (site, code, name) in ROUTES {
        let route = store
            .ensure_route(org.id, branch(site)?, code, name)
            .await?;
        routes.push((code, route.id));
    }
    for c in CUSTOMERS {
        let input = CustomerInput {
            name: c.name.into(),
            customer_type: c.customer_type,
            kra_pin: None,
            ppb_licence: None,
            home_branch_id: c.branch.map(branch).transpose()?,
            price_level: c.level,
            payment_terms: c.terms,
            notes: None,
            legacy_code: None,
            contacts: c
                .contact
                .iter()
                .map(|(name, phone)| ContactInput {
                    name: (*name).into(),
                    purpose: ContactPurpose::Orders,
                    phone: Some((*phone).into()),
                    email: None,
                    is_primary: true,
                })
                .collect(),
            addresses: c
                .address
                .iter()
                .map(|(label, address, town, route, days)| AddressInput {
                    label: (*label).into(),
                    address: (*address).into(),
                    town: Some((*town).into()),
                    route_id: routes.iter().find(|(r, _)| r == route).map(|(_, id)| *id),
                    delivery_days: days.to_vec(),
                    is_default: true,
                })
                .collect(),
            confirm_not_duplicate: true,
        };
        customers::create_customer(
            store,
            &keeper,
            None,
            prefixed_key("dev-seed", &format!("customer.{}", c.key)),
            &input,
            true,
        )
        .await
        .with_context(|| format!("customer {}", c.key))?;
    }
    println!(
        "customers: {} synthetic, routes {}",
        CUSTOMERS.len(),
        ROUTES.iter().map(|r| r.1).collect::<Vec<_>>().join(" ")
    );
    Ok(())
}
