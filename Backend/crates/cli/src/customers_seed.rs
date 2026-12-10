//! Synthetic customers and delivery routes for development (plan `sales-customers`). Names
//! follow the sales design's sample data, marked "(dev)"; phone numbers are made up and
//! every customer is `synthetic`. Credit limits are requested by finance and approved by the
//! director, balances recorded by finance (phase 2). Coast Care has a price agreement at
//! Mombasa (phase 3). Runs again without adding anything.

use anyhow::Context;
use medina_application::catalogue::search;
use medina_application::context::Page;
use medina_application::credit::{self, BalanceInput};
use medina_application::customers::{self, AddressInput, ContactInput, CustomerInput};
use medina_application::identity::Principal;
use medina_application::ports::costing::CostStore;
use medina_application::ports::credit::{LimitDecision, LimitRequestStatus};
use medina_application::ports::customers::Customer;
use medina_application::ports::customers::CustomerStore;
use medina_application::ports::pricing::{AgreementFilter, PriceStore};
use medina_application::ports::store::{IdentityStore, Organization, OrganizationStore};
use medina_application::price_agreements::{
    self, AgreementInput, AgreementLineInput, AmendmentInput,
};
use medina_application::pricing::{self, PriceChangeView};
use medina_domain::pricing::PriceLevel;
use medina_domain::sales::customers::{
    ContactPurpose, CustomerStatus, CustomerType, DocumentStyle, PaymentTerms, Weekday,
};
use medina_domain::settings::ProposalAction;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, DeliveryRouteId};
use medina_infrastructure::postgres::PgDirectory;

use crate::prototype::{act_as, prefixed_key};

/// The sales supervisor keeps customers at every branch.
const KEEPER: &str = "supervisor@medina.test";
/// Requests credit limits, records balances, puts customers on hold.
const FINANCE: &str = "finance@medina.test";
/// Approves credit limits, blocks customers.
const DIRECTOR: &str = "director@medina.test";

/// The sales design's credit sample.
struct SeedCredit {
    key: &'static str,
    limit: &'static str,
    balance: &'static str,
    /// not due, 1-30, 31-60, 61-90, over 90
    bands: [&'static str; 5],
    status: Option<(CustomerStatus, &'static str)>,
}

const CREDIT: &[SeedCredit] = &[
    SeedCredit {
        key: "coast-care",
        limit: "100000.00",
        balance: "94800.00",
        bands: ["82400.00", "0.00", "12400.00", "0.00", "0.00"],
        status: None,
    },
    SeedCredit {
        key: "lakeview",
        limit: "50000.00",
        balance: "61200.00",
        bands: ["41200.00", "20000.00", "0.00", "0.00", "0.00"],
        status: Some((CustomerStatus::OnHold, "Over the credit limit (dev)")),
    },
    SeedCredit {
        key: "uhuru",
        limit: "40000.00",
        balance: "7630.00",
        bands: ["7630.00", "0.00", "0.00", "0.00", "0.00"],
        status: None,
    },
    SeedCredit {
        key: "jamii",
        limit: "20000.00",
        balance: "18900.00",
        bands: ["0.00", "0.00", "0.00", "0.00", "18900.00"],
        status: Some((CustomerStatus::Blocked, "Unpaid over 90 days (dev)")),
    },
];

/// Coast Care's open request, waiting for the director.
const PENDING: (&str, &str) = ("coast-care", "130000.00");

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
    let mut seeded: Vec<(&str, Customer)> = Vec::new();
    for c in CUSTOMERS {
        let input = CustomerInput {
            name: c.name.into(),
            customer_type: c.customer_type,
            kra_pin: None,
            ppb_licence: None,
            ppb_licence_expires_on: None,
            home_branch_id: c.branch.map(branch).transpose()?,
            price_level: c.level,
            payment_terms: c.terms,
            document_style: Some(DocumentStyle::Branded),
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
                    id: None,
                    receives_statements: false,
                    receives_invoices: false,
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
        let customer = customers::create_customer(
            store,
            &keeper,
            None,
            prefixed_key("dev-seed", &format!("customer.{}", c.key)),
            &input,
            true,
        )
        .await
        .with_context(|| format!("customer {}", c.key))?;
        seeded.push((c.key, customer));
    }
    let finance = act_as(store, org, &members, FINANCE).await?;
    let director = act_as(store, org, &members, DIRECTOR).await?;
    seed_credit(store, org, &finance, &director, &seeded).await?;
    seed_agreement(store, org, &finance, &director, &seeded, branch("BR-A")?).await?;
    println!(
        "customers: {} synthetic, routes {}",
        CUSTOMERS.len(),
        ROUTES.iter().map(|r| r.1).collect::<Vec<_>>().join(" ")
    );
    Ok(())
}

/// Limits (requested by finance, approved by the director), balances, Coast Care's open
/// request, and the statuses the balances call for. Skips what is already there.
async fn seed_credit(
    store: &PgDirectory,
    org: &Organization,
    finance: &Principal,
    director: &Principal,
    seeded: &[(&str, Customer)],
) -> anyhow::Result<()> {
    let customer = |key: &str| -> anyhow::Result<&Customer> {
        seeded
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, c)| c)
            .with_context(|| format!("customer {key} missing"))
    };
    let today = store.latest_local_date(org.id).await?;
    for c in CREDIT {
        let id = customer(c.key)?.id;
        let figures = credit::figures(store, finance, &[id]).await?;
        let figures = figures.get(&id).cloned().unwrap_or_default();
        if figures.credit_limit.is_none() {
            let request = credit::request_limit(
                store,
                finance,
                None,
                Some(prefixed_key("dev-seed", &format!("credit.limit.{}", c.key))),
                id,
                c.limit,
                "Opening credit limit (dev)",
                None,
            )
            .await
            .with_context(|| format!("credit limit {}", c.key))?;
            if request.status == LimitRequestStatus::Submitted {
                credit::decide_limit(
                    store,
                    director,
                    None,
                    request.id,
                    request.version,
                    LimitDecision::Approve,
                    None,
                )
                .await
                .with_context(|| format!("approve credit limit {}", c.key))?;
            }
        }
        if figures.balance.is_none() {
            let [not_due, a, b, d, e] = c.bands;
            credit::record_balance(
                store,
                finance,
                None,
                prefixed_key("dev-seed", &format!("credit.balance.{}", c.key)),
                id,
                &BalanceInput {
                    as_of: Some(today),
                    balance: c.balance.into(),
                    not_due: Some(not_due.into()),
                    days_1_30: Some(a.into()),
                    days_31_60: Some(b.into()),
                    days_61_90: Some(d.into()),
                    days_90_plus: Some(e.into()),
                    note: Some("Opening balance (dev)".into()),
                },
            )
            .await
            .with_context(|| format!("balance {}", c.key))?;
        }
        if let Some((status, reason)) = c.status {
            let current = customers::get_customer(store, finance, id).await?;
            if current.status == CustomerStatus::Active {
                let by = if status == CustomerStatus::Blocked {
                    director
                } else {
                    finance
                };
                customers::set_status(store, by, None, id, current.version, status, reason)
                    .await
                    .with_context(|| format!("status {}", c.key))?;
            }
        }
    }
    let (key, limit) = PENDING;
    let id = customer(key)?.id;
    let figures = credit::figures(store, finance, &[id]).await?;
    if figures.get(&id).is_some_and(|f| f.pending.is_none()) {
        credit::request_limit(
            store,
            finance,
            None,
            Some(prefixed_key(
                "dev-seed",
                &format!("credit.limit.{key}.raise"),
            )),
            id,
            limit,
            "Second outlet opening in Nyali; pays within terms (dev)",
            None,
        )
        .await
        .with_context(|| format!("credit limit raise {key}"))?;
    }
    println!(
        "credit: limits and balances for {} customers, one request waiting",
        CREDIT.len()
    );
    Ok(())
}

/// Coast Care's agreement at Mombasa (like the design's AG-0003): a Synthamox strip price
/// drafted by finance and approved by the director, then an amendment taking it under the
/// branch minimum, submitted and waiting. Synthamox sells by the strip only, so the
/// amendment re-prices that strip. From today to 31 March 2027 (or 120 days on, past
/// February 2027), since an agreement never starts in the past.
async fn seed_agreement(
    store: &PgDirectory,
    org: &Organization,
    finance: &Principal,
    director: &Principal,
    seeded: &[(&str, Customer)],
    mombasa: BranchId,
) -> anyhow::Result<()> {
    let customer = seeded
        .iter()
        .find(|(k, _)| *k == "coast-care")
        .map(|(_, c)| c.id)
        .context("customer coast-care missing")?;
    let existing = store
        .list_agreements(
            org.id,
            &AgreementFilter {
                customer: Some(customer),
                branch: Some(mombasa),
                ..AgreementFilter::default()
            },
        )
        .await?;
    if !existing.is_empty() {
        println!("agreements: Coast Care at Mombasa exists");
        return Ok(());
    }
    let found = search::search_products(store, finance, Some("Synthamox"), None).await?;
    let sku = found
        .items
        .first()
        .and_then(|p| p.skus.first())
        .map(|s| s.id)
        .context("Synthamox missing")?;
    let unit = store
        .sale_units(org.id, sku)
        .await?
        .into_iter()
        .next()
        .context("Synthamox has no sale unit")?;
    let average = store
        .sku_cost(org.id, sku)
        .await?
        .and_then(|c| c.average_cost)
        .context("Synthamox is not costed")?;
    // The unit's company cost: three times it is well above the branch minimum (cost x 1.02
    // x 1.10), the cost itself under it.
    let unit_cost = (average * Decimal::from(unit.base_quantity)).round_dp(0);
    let today = store.latest_local_date(org.id).await?;
    let march = time::Date::from_calendar_date(2027, time::Month::March, 31)?;
    let valid_to = if today + time::Duration::days(30) <= march {
        march
    } else {
        today + time::Duration::days(120)
    };
    let key = |step: &str| prefixed_key("dev-seed", &format!("agreement.coast-care.{step}"));
    let first = price_agreements::create_agreement(
        store,
        finance,
        None,
        key("create"),
        &AgreementInput {
            customer,
            branch: mombasa,
            valid_from: today.to_string(),
            valid_to: valid_to.to_string(),
            reason: Some("Quarterly volume agreement (dev)".into()),
            lines: vec![AgreementLineInput {
                sku,
                unit_code: unit.unit_code.clone(),
                price: (unit_cost * Decimal::from(3)).to_string(),
            }],
        },
    )
    .await
    .context("agreement")?;
    let first = step(
        store,
        finance,
        &first,
        key("submit"),
        ProposalAction::Submit,
    )
    .await?;
    step(
        store,
        director,
        &first,
        key("approve"),
        ProposalAction::Approve,
    )
    .await?;
    let amendment = price_agreements::amend_agreement(
        store,
        finance,
        None,
        key("amend"),
        first.change.agreement.as_ref().context("an agreement")?.id,
        &AmendmentInput {
            effective_from: today.to_string(),
            reason: Some("Matching a competitor's strip price (dev)".into()),
            lines: vec![AgreementLineInput {
                sku,
                unit_code: unit.unit_code,
                price: unit_cost.to_string(),
            }],
        },
    )
    .await
    .context("agreement amendment")?;
    step(
        store,
        finance,
        &amendment,
        key("amend.submit"),
        ProposalAction::Submit,
    )
    .await?;
    println!(
        "agreements: Coast Care at Mombasa until {valid_to}, an amendment under the minimum waiting"
    );
    Ok(())
}

/// Takes one step; an approval the minimum blocks is overridden with a reason.
async fn step(
    store: &PgDirectory,
    who: &Principal,
    v: &PriceChangeView,
    idempotency: medina_application::context::IdempotencyKey,
    action: ProposalAction,
) -> anyhow::Result<PriceChangeView> {
    let override_below = action == ProposalAction::Approve && v.needs_override == Some(true);
    pricing::step_change(
        store,
        who,
        None,
        idempotency,
        v.change.id,
        v.change.version,
        action,
        override_below.then_some("Agreed volume justifies the price (dev)"),
        override_below,
    )
    .await
    .with_context(|| format!("agreement {action:?}"))
}
