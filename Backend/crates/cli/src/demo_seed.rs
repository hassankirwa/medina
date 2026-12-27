//! `medina dev demo-seed`: what `dev seed` and `dev demo-data` load, then sales and finance
//! demo data, so every sales, warehouse and finance screen has something to show on a fresh
//! development database.
//!
//! The sales half is here: organization selling prices (cost plus 30% wholesale, 50% retail,
//! marked DEMO), four customers marked "(demo)" with approved credit limits, and orders left
//! at each stage from draft to delivered, with picking, packing and delivery runs at the main
//! warehouse. The finance half is in `demo_finance.rs`.
//!
//! Every step goes through the use cases as the dev user whose job it is, like the other
//! seeds. Each step first reads where its record stands and only takes the steps still
//! missing, so the command runs again without adding anything and finishes a run that was
//! interrupted.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::Context;
use medina_application::catalogue::search;
use medina_application::context::{CommandMeta, IdempotencyKey, Page};
use medina_application::credit;
use medina_application::customers::{self, AddressInput, ContactInput, CustomerInput};
use medina_application::delivery;
use medina_application::fulfilment;
use medina_application::identity::Principal;
use medina_application::inventory;
use medina_application::ports::costing::CostStore;
use medina_application::ports::credit::{LimitDecision, LimitRequestStatus};
use medina_application::ports::customers::{CustomerFilter, CustomerStore};
use medina_application::ports::delivery::{OutcomeInput, PackInput, RunInput, StopRef};
use medina_application::ports::fulfilment::{NewPickList, PickInput, PickTake};
use medina_application::ports::payment_on_delivery::{Collected, PaymentOnDeliveryStore};
use medina_application::ports::pricing::PriceStore;
use medina_application::ports::sales_orders::{CancelInput, OrderFilter};
use medina_application::ports::store::{IdentityStore, Organization, OrganizationStore};
use medina_application::pricing::{self, ListChangeInput, ListLineInput};
use medina_application::sales_orders::{self, ConfirmInput, DraftInput, DraftLineInput};
use medina_application::take_payment::{self, TakeInput};
use medina_application::telesales::{self, CallInput, CallbackInput, EndInput};
use medina_domain::finance::money::Money;
use medina_domain::pricing::PriceLevel;
use medina_domain::sales::calls::{CallDirection, CallOutcome, CallPurpose, CallStatus};
use medina_domain::sales::customers::{
    ContactPurpose, CustomerType, DocumentStyle, PaymentTerms, Weekday,
};
use medina_domain::sales::delivery::{PackOutcome, RunStatus, StopStatus};
use medina_domain::sales::fulfilment::PickLineStatus;
use medina_domain::sales::orders::{Fulfilment, OrderChannel, OrderStatus};
use medina_domain::settings::ProposalAction;
use medina_domain::shared::amount::Decimal;
use medina_domain::shared::ids::{BranchId, CustomerId, DeliveryRouteId, SalesOrderId, SkuId};
use medina_infrastructure::postgres::PgDirectory;
use time::{Date, Duration, OffsetDateTime};

use crate::demo_finance;
use crate::prototype::{act_as, prefixed_key};

/// Keeps this seed's idempotency keys apart from `dev-seed` and `demo-data`.
pub(crate) const PREFIX: &str = "demo-seed";

/// Demo products need this many sale units free at the main warehouse to be sold here, so
/// the orders below never run one out.
const ENOUGH_UNITS: i64 = 60;
/// At most this many of the client's products join the four synthetic ones in the orders.
const MOST_EXTRAS: usize = 6;

/// A scan the demo keeps as proof of delivery: the start of a PDF, which is all the store
/// checks.
const SCAN: &[u8] = b"%PDF-1.4\n% DEMO proof of delivery\n";

/// The dev users who take each step, and the places they work.
pub(crate) struct World<'a> {
    pub(crate) store: &'a PgDirectory,
    pub(crate) org: &'a Organization,
    /// Keeps customers and takes orders at every branch.
    pub(crate) supervisor: Principal,
    /// Takes orders and calls at Branch A.
    pub(crate) agent: Principal,
    /// Packs at the main warehouse (never what they picked) and takes counter receipts.
    pub(crate) head_main: Principal,
    /// Picks, hands over and runs deliveries at the main warehouse.
    pub(crate) warehouse: Principal,
    pub(crate) finance: Principal,
    pub(crate) director: Principal,
    pub(crate) buyer: Principal,
    pub(crate) main: BranchId,
    pub(crate) branch_a: BranchId,
    /// The organization's local date.
    pub(crate) today: Date,
}

impl<'a> World<'a> {
    async fn new(store: &'a PgDirectory, org: &'a Organization) -> anyhow::Result<Self> {
        let members = store
            .list_members(org.id, Page::new(Some(Page::MAX_LIMIT), None)?)
            .await?
            .items;
        let branches = store.list_branches(org.id).await?;
        let branch = |code: &str| -> anyhow::Result<BranchId> {
            branches
                .iter()
                .find(|b| b.code == code)
                .map(|b| b.id)
                .with_context(|| format!("branch {code} missing"))
        };
        Ok(Self {
            store,
            org,
            supervisor: act_as(store, org, &members, "supervisor@medina.test").await?,
            agent: act_as(store, org, &members, "agent.a@medina.test").await?,
            head_main: act_as(store, org, &members, "head.main@medina.test").await?,
            warehouse: act_as(store, org, &members, "warehouse@medina.test").await?,
            finance: act_as(store, org, &members, "finance@medina.test").await?,
            director: act_as(store, org, &members, "director@medina.test").await?,
            buyer: act_as(store, org, &members, "buyer@medina.test").await?,
            main: branch("MAIN")?,
            branch_a: branch("BR-A")?,
            today: store.latest_local_date(org.id).await?,
        })
    }

    pub(crate) fn key(&self, step: &str) -> IdempotencyKey {
        prefixed_key(PREFIX, step)
    }

    /// What a customer on cash terms still has to pay for the order, if anything.
    async fn cash_due(&self, order: SalesOrderId) -> anyhow::Result<Option<Money>> {
        let pay = self
            .store
            .order_payment(self.warehouse.organization_id(), order)
            .await?
            .context("order payment")?;
        Ok((pay.cash_terms && pay.due > Money::ZERO).then_some(pay.due))
    }

    /// Takes the exact cash a customer on cash terms owes before the goods are handed over.
    async fn pay_cash(
        &self,
        who: &Principal,
        order: SalesOrderId,
        step: &str,
    ) -> anyhow::Result<()> {
        let Some(due) = self.cash_due(order).await? else {
            return Ok(());
        };
        take_payment::take(
            self.store,
            who,
            self.request(),
            self.key(step),
            order,
            &TakeInput {
                balance: None,
                mpesa_codes: vec![],
                cash: Some(due.to_string()),
                keep_change: false,
            },
        )
        .await
        .context("take payment")?;
        Ok(())
    }

    pub(crate) fn request(&self) -> Option<String> {
        Some(PREFIX.to_owned())
    }

    /// `who` taking the keyed `step`.
    pub(crate) fn meta(&self, who: &Principal, step: &str) -> CommandMeta {
        who.command(self.request(), Some(self.key(step)))
    }
}

/// Something the demo sells: a SKU by its sale unit, with that unit's company cost.
#[derive(Debug, Clone)]
pub(crate) struct Sellable {
    pub(crate) sku: SkuId,
    pub(crate) unit: String,
    pub(crate) cost: Decimal,
}

impl Sellable {
    fn wholesale(&self) -> Decimal {
        (self.cost * Decimal::new(130, 2)).round_dp(0)
    }

    fn retail(&self) -> Decimal {
        (self.cost * Decimal::new(150, 2)).round_dp(0)
    }
}

/// What each site sells in the demo.
struct Pool {
    /// In stock at the main warehouse: Synthamox, Paratestamol and the syringe from `dev
    /// seed`, then up to [`MOST_EXTRAS`] of the client's products `dev demo-data` stocked.
    main: Vec<Sellable>,
    /// Priced but in quarantine at the main warehouse: an order for it waits on stock.
    ibusynth: Sellable,
    /// In stock at Branch A: Synthamox, Ibusynth and the syringe.
    branch_a: Vec<Sellable>,
}

impl Pool {
    fn get(&self, slot: Slot) -> &Sellable {
        match slot {
            Slot::Main(n) => &self.main[n % self.main.len()],
            Slot::Ibusynth => &self.ibusynth,
            Slot::BranchA(n) => &self.branch_a[n % self.branch_a.len()],
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Slot {
    Main(usize),
    Ibusynth,
    BranchA(usize),
}

struct DemoCustomer {
    key: &'static str,
    name: &'static str,
    customer_type: CustomerType,
    branch: &'static str,
    level: PriceLevel,
    terms: PaymentTerms,
    contact: (&'static str, &'static str),
    /// label, street, town, route, delivery days
    address: (
        &'static str,
        &'static str,
        &'static str,
        &'static str,
        &'static [Weekday],
    ),
    limit: &'static str,
}

/// New customers for the orders. The four credit customers of `dev seed` carry an uploaded
/// balance dated the day they were seeded, and finance does not invoice a delivery made on
/// or before such a balance's date, so the invoiced orders need customers without one.
/// Phone numbers are made up; every customer is `synthetic`.
const CUSTOMERS: &[DemoCustomer] = &[
    DemoCustomer {
        key: "westlands",
        name: "Westlands Pharmacy (demo)",
        customer_type: CustomerType::Pharmacy,
        branch: "MAIN",
        level: PriceLevel::Wholesale,
        terms: PaymentTerms::Days30,
        contact: ("Njeri Mwangi (demo)", "0700 000 501"),
        address: (
            "Shop",
            "Waiyaki Way, Westlands",
            "Nairobi",
            "N1",
            &[Weekday::Mon, Weekday::Wed, Weekday::Fri],
        ),
        limit: "500000.00",
    },
    DemoCustomer {
        key: "eastleigh",
        name: "Eastleigh Medical Centre (demo)",
        customer_type: CustomerType::Clinic,
        branch: "MAIN",
        level: PriceLevel::Retail,
        terms: PaymentTerms::Days14,
        contact: ("Abdi Noor (demo)", "0700 000 502"),
        address: (
            "Clinic",
            "General Waruinge Street, Eastleigh",
            "Nairobi",
            "N3",
            &[Weekday::Tue, Weekday::Thu],
        ),
        limit: "200000.00",
    },
    DemoCustomer {
        key: "kilimani",
        name: "Kilimani Chemist (demo)",
        customer_type: CustomerType::Pharmacy,
        branch: "MAIN",
        level: PriceLevel::Wholesale,
        terms: PaymentTerms::Days30,
        contact: ("Kevin Otieno (demo)", "0700 000 503"),
        address: (
            "Shop",
            "Argwings Kodhek Road, Kilimani",
            "Nairobi",
            "N1",
            &[Weekday::Mon, Weekday::Thu],
        ),
        limit: "300000.00",
    },
    DemoCustomer {
        key: "nyali",
        name: "Nyali Health Clinic (demo)",
        customer_type: CustomerType::Clinic,
        branch: "BR-A",
        level: PriceLevel::Retail,
        terms: PaymentTerms::Days14,
        contact: ("Fatuma Ali (demo)", "0700 000 504"),
        address: (
            "Clinic",
            "Mount Kenya Road, Nyali",
            "Mombasa",
            "M2",
            &[Weekday::Tue, Weekday::Fri],
        ),
        limit: "100000.00",
    },
    // Owes old invoices only (`demo_finance`): takes no orders.
    DemoCustomer {
        key: "ngong",
        name: "Ngong Road Pharmacy (demo)",
        customer_type: CustomerType::Pharmacy,
        branch: "MAIN",
        level: PriceLevel::Wholesale,
        terms: PaymentTerms::Days30,
        contact: ("Grace Wambui (demo)", "0700 000 505"),
        address: (
            "Shop",
            "Ngong Road, Adams Arcade",
            "Nairobi",
            "N1",
            &[Weekday::Wed],
        ),
        limit: "150000.00",
    },
];

/// Customers of `dev seed` the demo also sells to: `(key, name)`.
const KNOWN: &[(&str, &str)] = &[
    ("coast-care", "Coast Care Pharmacy (dev)"),
    ("walk-in", "Cash walk-in (dev)"),
];

/// (branch code, route code, route name): the routes `dev seed` keeps, asked for again here
/// for their ids.
const ROUTES: &[(&str, &str, &str)] = &[
    ("MAIN", "N1", "Nairobi CBD (dev)"),
    ("MAIN", "N3", "Eastlands (dev)"),
    ("BR-A", "M2", "Nyali (dev)"),
];

/// How far an order is taken. The warehouse stages are in the order the work happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    /// Written, not confirmed.
    Draft,
    /// Confirmed with an exception (a price override or over the credit limit): waiting for
    /// a second person. Its stock is held for four hours.
    Awaiting,
    /// Confirmed, then cancelled.
    Cancelled,
    /// Confirmed: waiting to be picked.
    Confirmed,
    /// On an open pick list.
    Picking,
    /// Picked, waiting for the packing check.
    ToPack,
    /// Picked, and sent back by the head at the packing check.
    SentBack,
    /// Packed: ready for a delivery run (see [`RUNS`]) or, for a collection, handed over.
    Packed,
}

/// What makes an order wait for approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Twist {
    None,
    /// The first line is sold under the list price, with a reason.
    PriceOverride,
    /// The customer is over the credit limit; the seller gives a reason.
    OverLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Site {
    Main,
    BranchA,
}

struct OrderSpec {
    key: &'static str,
    customer: &'static str,
    site: Site,
    channel: OrderChannel,
    fulfilment: Fulfilment,
    lines: &'static [(Slot, i64)],
    stage: Stage,
    twist: Twist,
    /// 1: delivered before invoices are drafted. 2: after, so one delivery waits for its
    /// invoice and the rest fill the warehouse and order screens.
    wave: u8,
    /// Where an email or WhatsApp order came from (received by the head of the main
    /// warehouse, credited to the seller).
    provenance: Option<Provenance>,
}

/// An emailed or WhatsApp order's own details (synthetic).
#[derive(Clone, Copy)]
struct Provenance {
    subject: Option<&'static str>,
    customer_po: Option<&'static str>,
}

const fn order(
    key: &'static str,
    customer: &'static str,
    lines: &'static [(Slot, i64)],
    stage: Stage,
    wave: u8,
) -> OrderSpec {
    OrderSpec {
        key,
        customer,
        site: Site::Main,
        channel: OrderChannel::Phone,
        fulfilment: Fulfilment::Delivery,
        lines,
        stage,
        twist: Twist::None,
        wave,
        provenance: None,
    }
}

use Slot::{BranchA as A, Ibusynth, Main as M};

/// The demo's orders. Keys starting `w-`, `e-`, `k-` are Westlands, Eastleigh and Kilimani
/// at the main warehouse; `a-` is Branch A, which has no warehouse operator among the dev
/// users, so its orders stop before picking.
const ORDERS: &[OrderSpec] = &[
    // Wave 1: delivered on run `r1` (or collected), then invoiced by `demo_finance`.
    order(
        "w-paid",
        "westlands",
        &[(M(0), 4), (M(1), 3)],
        Stage::Packed,
        1,
    ),
    order(
        "e-part",
        "eastleigh",
        &[(M(1), 3), (M(2), 2)],
        Stage::Packed,
        1,
    ),
    order(
        "k-credit",
        "kilimani",
        &[(M(2), 3), (M(3), 4)],
        Stage::Packed,
        1,
    ),
    order(
        "w-cheque",
        "westlands",
        &[(M(3), 2), (M(4), 3)],
        Stage::Packed,
        1,
    ),
    order(
        "e-draft-invoice",
        "eastleigh",
        &[(M(4), 2), (M(5), 2)],
        Stage::Packed,
        1,
    ),
    OrderSpec {
        channel: OrderChannel::WalkIn,
        fulfilment: Fulfilment::Collect,
        ..order(
            "c-counter",
            "walk-in",
            &[(M(0), 2), (M(2), 1)],
            Stage::Packed,
            1,
        )
    },
    // Wave 2.
    order(
        "k-ready",
        "kilimani",
        &[(M(5), 3), (M(6), 2)],
        Stage::Packed,
        2,
    ),
    order(
        "w-road",
        "westlands",
        &[(M(6), 2), (M(7), 3)],
        Stage::Packed,
        2,
    ),
    order(
        "e-road",
        "eastleigh",
        &[(M(7), 2), (M(8), 2)],
        Stage::Packed,
        2,
    ),
    order(
        "k-planned",
        "kilimani",
        &[(M(8), 3), (M(9), 2)],
        Stage::Packed,
        2,
    ),
    order(
        "w-packed",
        "westlands",
        &[(M(9), 2), (M(10), 2)],
        Stage::Packed,
        2,
    ),
    order(
        "e-to-pack",
        "eastleigh",
        &[(M(10), 3), (M(11), 2)],
        Stage::ToPack,
        2,
    ),
    order(
        "k-sent-back",
        "kilimani",
        &[(M(11), 2), (M(12), 2)],
        Stage::SentBack,
        2,
    ),
    order(
        "w-picking",
        "westlands",
        &[(M(12), 3), (M(13), 2)],
        Stage::Picking,
        2,
    ),
    OrderSpec {
        channel: OrderChannel::Whatsapp,
        provenance: Some(Provenance {
            subject: None,
            customer_po: Some("EL-PO-0412 (demo)"),
        }),
        ..order(
            "e-confirmed",
            "eastleigh",
            &[(M(13), 2), (M(14), 3)],
            Stage::Confirmed,
            2,
        )
    },
    order(
        "k-backorder",
        "kilimani",
        &[(Ibusynth, 5), (M(14), 2)],
        Stage::Confirmed,
        2,
    ),
    OrderSpec {
        twist: Twist::PriceOverride,
        ..order(
            "w-awaiting",
            "westlands",
            &[(M(15), 4), (M(16), 2)],
            Stage::Awaiting,
            2,
        )
    },
    OrderSpec {
        channel: OrderChannel::Email,
        provenance: Some(Provenance {
            subject: Some("Stock order request (demo)"),
            customer_po: Some("PO-2026-084 (demo)"),
        }),
        ..order(
            "e-draft",
            "eastleigh",
            &[(M(16), 2), (M(17), 2)],
            Stage::Draft,
            2,
        )
    },
    order(
        "k-cancelled",
        "kilimani",
        &[(M(17), 2), (M(18), 1)],
        Stage::Cancelled,
        2,
    ),
    OrderSpec {
        site: Site::BranchA,
        ..order(
            "a-draft",
            "coast-care",
            &[(A(1), 4), (A(2), 1)],
            Stage::Draft,
            2,
        )
    },
    // Coast Care has 5,200 of its limit left; 20 strips at its agreed price is over that.
    OrderSpec {
        site: Site::BranchA,
        twist: Twist::OverLimit,
        ..order(
            "a-awaiting",
            "coast-care",
            &[(A(0), 20)],
            Stage::Awaiting,
            2,
        )
    },
    OrderSpec {
        site: Site::BranchA,
        ..order(
            "a-confirmed",
            "nyali",
            &[(A(1), 3), (A(2), 2)],
            Stage::Confirmed,
            2,
        )
    },
];

/// How far a delivery run is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum RunStage {
    /// Planned: its orders stay packed.
    Planned,
    /// Left the warehouse: its orders are on the road.
    Dispatched,
    /// Every stop delivered and signed for, with a scan kept.
    Completed,
}

struct RunSpec {
    key: &'static str,
    route: &'static str,
    vehicle: &'static str,
    driver: &'static str,
    orders: &'static [&'static str],
    stage: RunStage,
    wave: u8,
}

/// Delivery runs from the main warehouse. Vehicles and drivers are made up.
const RUNS: &[RunSpec] = &[
    RunSpec {
        key: "r1",
        route: "N1",
        vehicle: "KDA 001A (demo)",
        driver: "Peter Kariuki (demo)",
        orders: &[
            "w-paid",
            "e-part",
            "k-credit",
            "w-cheque",
            "e-draft-invoice",
        ],
        stage: RunStage::Completed,
        wave: 1,
    },
    RunSpec {
        key: "r2",
        route: "N1",
        vehicle: "KDA 001A (demo)",
        driver: "Peter Kariuki (demo)",
        orders: &["k-ready"],
        stage: RunStage::Completed,
        wave: 2,
    },
    RunSpec {
        key: "r3",
        route: "N3",
        vehicle: "KDB 002B (demo)",
        driver: "Mary Achieng (demo)",
        orders: &["w-road", "e-road"],
        stage: RunStage::Dispatched,
        wave: 2,
    },
    RunSpec {
        key: "r4",
        route: "N1",
        vehicle: "KDA 001A (demo)",
        driver: "Peter Kariuki (demo)",
        orders: &["k-planned"],
        stage: RunStage::Planned,
        wave: 2,
    },
];

/// What a run did, for the operator.
#[derive(Debug, Default)]
pub struct Report {
    pub priced: usize,
    pub customers: usize,
    /// Orders by the status they ended in.
    pub orders: BTreeMap<String, usize>,
    pub runs: usize,
    pub finance: demo_finance::Report,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "selling prices: {} products, wholesale and retail, marked DEMO",
            self.priced
        )?;
        writeln!(f, "demo customers: {} with credit limits", self.customers)?;
        let total: usize = self.orders.values().sum();
        let by_status: Vec<String> = self
            .orders
            .iter()
            .map(|(status, n)| format!("{status} {n}"))
            .collect();
        writeln!(f, "sales orders: {total} ({})", by_status.join(", "))?;
        writeln!(
            f,
            "delivery runs: {} from the main warehouse, one call and one callback at Branch A",
            self.runs
        )?;
        write!(f, "{}", self.finance)
    }
}

/// Adds the sales and finance demo data. Needs what `seed::run` creates; `extras` are the
/// products `demo::run` stocked at the main warehouse (none without the product list).
pub async fn run(
    store: &PgDirectory,
    org: &Organization,
    extras: &[SkuId],
) -> anyhow::Result<Report> {
    let world = World::new(store, org).await?;
    let mut report = Report::default();

    let pool = world.pool(extras).await?;
    world.prices(&pool).await?;
    report.priced = pool.main.len() + 1;

    let routes = world.routes().await?;
    let customers = world.customers(&routes).await?;
    report.customers = CUSTOMERS.len();

    let mut orders: BTreeMap<&'static str, SalesOrderId> = BTreeMap::new();
    for wave in [1, 2] {
        for spec in ORDERS.iter().filter(|o| o.wave == wave) {
            let id = world
                .order(spec, &pool, &customers)
                .await
                .with_context(|| format!("order {}", spec.key))?;
            orders.insert(spec.key, id);
        }
        for spec in RUNS.iter().filter(|r| r.wave == wave) {
            world
                .delivery_run(spec, &routes, &orders)
                .await
                .with_context(|| format!("delivery run {}", spec.key))?;
            report.runs += 1;
        }
        if wave == 1 {
            // Between the waves, so that `k-ready` is delivered after the drafts are made
            // and waits on the ready-to-invoice list.
            demo_finance::receivables(&world, &orders, &mut report.finance)
                .await
                .context("invoices and payments")?;
        }
    }
    world.calls(&customers, &orders).await.context("calls")?;
    demo_finance::rest(&world, &customers, &mut report.finance)
        .await
        .context("finance")?;

    for id in orders.values() {
        let view = sales_orders::get(store, &world.supervisor, *id).await?;
        *report
            .orders
            .entry(view.order.status.as_str().to_owned())
            .or_default() += 1;
    }
    Ok(report)
}

impl World<'_> {
    /// The SKU of a product of `dev seed`, by a word of its name.
    async fn seed_sku(&self, name: &str) -> anyhow::Result<SkuId> {
        let found = search::search_products(self.store, &self.finance, Some(name), None).await?;
        found
            .items
            .first()
            .and_then(|p| p.skus.first())
            .map(|s| s.id)
            .with_context(|| format!("{name} missing: run `dev seed` first"))
    }

    /// A SKU with its sale unit and that unit's cost, or nothing when it has neither.
    async fn sellable(&self, sku: SkuId) -> anyhow::Result<Option<Sellable>> {
        let Some(unit) = self
            .store
            .sale_units(self.org.id, sku)
            .await?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        let Some(average) = self
            .store
            .sku_cost(self.org.id, sku)
            .await?
            .and_then(|c| c.average_cost)
        else {
            return Ok(None);
        };
        Ok(Some(Sellable {
            sku,
            cost: (average * Decimal::from(unit.base_quantity)).round_dp(2),
            unit: unit.unit_code,
        }))
    }

    async fn seeded(&self, name: &str) -> anyhow::Result<Sellable> {
        let sku = self.seed_sku(name).await?;
        self.sellable(sku).await?.with_context(|| {
            format!(
                "{name} has no sale unit or no cost (stock received before receipts were \
                 costed has none): start from a fresh dev database"
            )
        })
    }

    async fn pool(&self, extras: &[SkuId]) -> anyhow::Result<Pool> {
        let synthamox = self.seeded("Synthamox").await?;
        let paratestamol = self.seeded("Paratestamol").await?;
        let ibusynth = self.seeded("Ibusynth").await?;
        let syringe = self.seeded("Synthetic Syringe").await?;
        let mut main = vec![synthamox.clone(), paratestamol, syringe.clone()];
        let stock = inventory::site_stock(self.store, &self.supervisor, self.main, extras).await?;
        for sku in extras {
            if main.len() == 3 + MOST_EXTRAS {
                break;
            }
            let Some(item) = self.sellable(*sku).await? else {
                continue;
            };
            let per_unit = self
                .store
                .sale_units(self.org.id, *sku)
                .await?
                .into_iter()
                .next()
                .map_or(1, |u| u.base_quantity);
            let free = stock.get(sku).map_or(0, |s| s.available) / per_unit.max(1);
            if free >= ENOUGH_UNITS {
                main.push(item);
            }
        }
        Ok(Pool {
            main,
            branch_a: vec![synthamox, ibusynth.clone(), syringe],
            ibusynth,
        })
    }

    /// One organization price list change with a wholesale and a retail price per product,
    /// drafted and submitted by finance and approved by the director. Cost plus 30% and 50%
    /// clears the selling minimum, so no order below needs a price approval by accident.
    async fn prices(&self, pool: &Pool) -> anyhow::Result<()> {
        let mut lines = Vec::new();
        for item in pool.main.iter().chain([&pool.ibusynth]) {
            // A price already in force (or approved to start) is refused before the key is
            // looked up, so a later run leaves priced levels out. A level someone priced by
            // hand keeps that price; only a level with no price gets the demo one.
            let (now, later) = self
                .store
                .prices(self.org.id, item.sku, self.today, None)
                .await?;
            for (level, price) in [
                (PriceLevel::Wholesale, item.wholesale()),
                (PriceLevel::Retail, item.retail()),
            ] {
                let priced = now
                    .iter()
                    .chain(&later)
                    .any(|p| p.level == level && p.unit_code == item.unit);
                if priced {
                    continue;
                }
                lines.push(ListLineInput {
                    sku: item.sku,
                    level,
                    unit_code: item.unit.clone(),
                    price: price.to_string(),
                });
            }
        }
        // Keyed by its first product, so products added by a later run (the product list
        // after a run without it) get a change of their own.
        let Some(first) = lines.first().map(|l| l.sku.as_uuid()) else {
            return Ok(());
        };
        let key = |step: &str| self.key(&format!("prices.{first}.{step}"));
        let mut view = pricing::create_list_change(
            self.store,
            &self.finance,
            self.request(),
            key("create"),
            &ListChangeInput {
                branch: None,
                effective_from: self.today.to_string(),
                reason: Some("DEMO selling prices: cost plus 30% wholesale, 50% retail".into()),
                lines,
            },
        )
        .await
        .context("price list")?;
        for (who, step, action) in [
            (&self.finance, "submit", ProposalAction::Submit),
            (&self.director, "approve", ProposalAction::Approve),
        ] {
            let over = action == ProposalAction::Approve && view.needs_override == Some(true);
            view = pricing::step_change(
                self.store,
                who,
                self.request(),
                key(step),
                view.change.id,
                view.change.version,
                action,
                over.then_some("DEMO prices (demo)"),
                over,
            )
            .await
            .with_context(|| format!("price list {action:?}"))?;
        }
        Ok(())
    }

    async fn routes(&self) -> anyhow::Result<BTreeMap<&'static str, DeliveryRouteId>> {
        let mut routes = BTreeMap::new();
        for (site, code, name) in ROUTES {
            let branch = if *site == "MAIN" {
                self.main
            } else {
                self.branch_a
            };
            let route = self
                .store
                .ensure_route(self.org.id, branch, code, name)
                .await?;
            routes.insert(*code, route.id);
        }
        Ok(routes)
    }

    /// The demo's customers with their credit limits (requested by finance, approved by the
    /// director), and the two of `dev seed` it also sells to.
    async fn customers(
        &self,
        routes: &BTreeMap<&'static str, DeliveryRouteId>,
    ) -> anyhow::Result<BTreeMap<&'static str, CustomerId>> {
        let mut ids = BTreeMap::new();
        for c in CUSTOMERS {
            let (label, street, town, route, days) = c.address;
            let input = CustomerInput {
                name: c.name.into(),
                customer_type: c.customer_type,
                kra_pin: None,
                ppb_licence: None,
                ppb_licence_expires_on: None,
                home_branch_id: Some(if c.branch == "MAIN" {
                    self.main
                } else {
                    self.branch_a
                }),
                price_level: c.level,
                payment_terms: c.terms,
                document_style: Some(DocumentStyle::Branded),
                notes: None,
                legacy_code: None,
                contacts: vec![ContactInput {
                    name: c.contact.0.into(),
                    purpose: ContactPurpose::Orders,
                    phone: Some(c.contact.1.into()),
                    email: None,
                    is_primary: true,
                    id: None,
                    receives_statements: false,
                    receives_invoices: false,
                }],
                addresses: vec![AddressInput {
                    label: label.into(),
                    address: street.into(),
                    town: Some(town.into()),
                    route_id: routes.get(route).copied(),
                    delivery_days: days.to_vec(),
                    is_default: true,
                }],
                confirm_not_duplicate: true,
            };
            let customer = customers::create_customer(
                self.store,
                &self.supervisor,
                self.request(),
                self.key(&format!("customer.{}", c.key)),
                &input,
                true,
            )
            .await
            .with_context(|| format!("customer {}", c.key))?;
            let figures = credit::figures(self.store, &self.finance, &[customer.id]).await?;
            if figures
                .get(&customer.id)
                .is_none_or(|f| f.credit_limit.is_none())
            {
                let request = credit::request_limit(
                    self.store,
                    &self.finance,
                    self.request(),
                    Some(self.key(&format!("credit.limit.{}", c.key))),
                    customer.id,
                    c.limit,
                    "Opening credit limit (demo)",
                    None,
                )
                .await
                .with_context(|| format!("credit limit {}", c.key))?;
                if request.status == LimitRequestStatus::Submitted {
                    credit::decide_limit(
                        self.store,
                        &self.director,
                        self.request(),
                        request.id,
                        request.version,
                        LimitDecision::Approve,
                        None,
                    )
                    .await
                    .with_context(|| format!("approve credit limit {}", c.key))?;
                }
            }
            ids.insert(c.key, customer.id);
        }
        for (key, name) in KNOWN {
            let found = customers::list_customers(
                self.store,
                &self.supervisor,
                &CustomerFilter {
                    text: Some((*name).into()),
                    ..CustomerFilter::default()
                },
                Page::new(Some(10), None)?,
            )
            .await?;
            let customer = found
                .items
                .iter()
                .find(|c| c.name == *name)
                .with_context(|| format!("{name} missing: run `dev seed` first"))?;
            ids.insert(*key, customer.id);
        }
        Ok(ids)
    }

    /// Takes one order to its stage. Reads the order before each step, so a second run does
    /// only what is left.
    async fn order(
        &self,
        spec: &OrderSpec,
        pool: &Pool,
        customers: &BTreeMap<&'static str, CustomerId>,
    ) -> anyhow::Result<SalesOrderId> {
        let (site, seller) = match spec.site {
            Site::Main => (self.main, &self.supervisor),
            Site::BranchA => (self.branch_a, &self.agent),
        };
        let lines = spec
            .lines
            .iter()
            .enumerate()
            .map(|(n, (slot, quantity))| {
                let item = pool.get(*slot);
                let under = spec.twist == Twist::PriceOverride && n == 0;
                DraftLineInput {
                    sku: item.sku,
                    unit_code: item.unit.clone(),
                    quantity: *quantity,
                    if_short: None,
                    // Cost plus 20%: under the list, above the minimum.
                    override_price: under
                        .then(|| (item.cost * Decimal::new(120, 2)).round_dp(0).to_string()),
                    override_reason: under
                        .then(|| "Matching a competitor's quote for a bulk order (demo)".into()),
                }
            })
            .collect();
        let customer = *customers
            .get(spec.customer)
            .with_context(|| format!("customer {} missing", spec.customer))?;
        let reference = format!("DEMO {}", spec.key);
        let input = DraftInput {
            customer,
            site,
            channel: spec.channel,
            source_reference: Some(reference.clone()),
            received_by: spec.provenance.map(|_| self.head_main.user_id),
            salesperson: None,
            customer_po: spec
                .provenance
                .and_then(|p| p.customer_po)
                .map(str::to_owned),
            source_subject: spec.provenance.and_then(|p| p.subject).map(str::to_owned),
            fulfilment: spec.fulfilment,
            delivery_label: None,
            requested_delivery_on: None,
            note: None,
            lines,
        };
        let key = |step: &str| format!("so.{}.{step}", spec.key);
        // Creating checks the customer and the products before it looks up the key, so an
        // order that is already there is found by its reference instead.
        let made = sales_orders::list(
            self.store,
            seller,
            OrderFilter {
                site: Some(site),
                customer: Some(customer),
                limit: 200,
                ..OrderFilter::default()
            },
            false,
        )
        .await?
        .items
        .into_iter()
        .find(|o| o.source_reference.as_deref() == Some(reference.as_str()))
        .map(|o| o.id);
        let id = match made {
            Some(id) => id,
            None => {
                sales_orders::create(
                    self.store,
                    seller,
                    &self.meta(seller, &key("create")),
                    &input,
                )
                .await
                .context("create")?
                .order
                .id
            }
        };
        if spec.stage == Stage::Draft {
            return Ok(id);
        }

        let mut view = sales_orders::get(self.store, seller, id).await?;
        let reason = (spec.twist == Twist::OverLimit)
            .then(|| "Pays within terms; the raised limit is with the director (demo)".to_owned());
        if view.order.status == OrderStatus::Draft {
            sales_orders::confirm(
                self.store,
                seller,
                &self.meta(seller, &key("confirm")),
                id,
                &ConfirmInput {
                    expected_version: view.order.version,
                    credit_reason: reason.clone(),
                    licence_reason: None,
                },
            )
            .await
            .context("confirm")?;
            // A replayed key answers with the order as it was the first time (a head may
            // have rejected it back to a draft since), so read it as it is now.
            view = sales_orders::get(self.store, seller, id).await?;
        }
        match spec.stage {
            Stage::Awaiting => {
                // The hold lasts four hours. A later run confirms again, which holds the
                // stock afresh; this step has no key because it repeats. An order a head
                // has decided since is left as decided. Holding again is a courtesy: if it
                // is refused (the customer was put on hold, say) the order just stays as is.
                if view.order.status == OrderStatus::AwaitingApproval && view.hold_expired {
                    let again = sales_orders::confirm(
                        self.store,
                        seller,
                        &seller.command(self.request(), None),
                        id,
                        &ConfirmInput {
                            expected_version: view.order.version,
                            credit_reason: reason,
                            licence_reason: None,
                        },
                    )
                    .await;
                    if let Err(error) = again {
                        eprintln!("note: DEMO {} keeps its expired hold: {error}", spec.key);
                    }
                }
                return Ok(id);
            }
            Stage::Cancelled => {
                if view.order.status != OrderStatus::Cancelled {
                    sales_orders::cancel(
                        self.store,
                        seller,
                        &self.meta(seller, &key("cancel")),
                        id,
                        &CancelInput {
                            expected_version: view.order.version,
                            line_no: None,
                            reason: "The customer ordered twice by mistake (demo)".into(),
                        },
                    )
                    .await
                    .context("cancel")?;
                }
                return Ok(id);
            }
            Stage::Confirmed => return Ok(id),
            _ => {}
        }
        if view.order.status == OrderStatus::AwaitingApproval {
            anyhow::bail!("{} waits for an approval the demo did not plan", spec.key);
        }

        if spec.fulfilment == Fulfilment::Collect {
            // Collected at the counter: handed over straight from the shelf.
            if view.order.status != OrderStatus::Delivered {
                // A customer on cash terms pays at the counter first (finance F4).
                self.pay_cash(&self.head_main, id, &key("take-payment"))
                    .await?;
                delivery::hand_over(
                    self.store,
                    &self.warehouse,
                    &self.meta(&self.warehouse, &key("hand-over")),
                    id,
                    view.order.version,
                )
                .await
                .context("hand over")?;
            }
            return Ok(id);
        }

        // Picking: the same key gives the same list back on a later run.
        let list = fulfilment::create_pick_list(
            self.store,
            &self.warehouse,
            &self.meta(&self.warehouse, &key("pick-list")),
            &NewPickList {
                site,
                orders: vec![id],
            },
        )
        .await
        .context("pick list")?;
        if spec.stage == Stage::Picking {
            return Ok(id);
        }
        let mut list = fulfilment::get_pick_list(self.store, &self.warehouse, list.id).await?;
        for line in list.lines.clone() {
            if line.status != PickLineStatus::Pending {
                continue;
            }
            let takes = line
                .suggested
                .iter()
                .map(|b| PickTake {
                    location_id: b.location_id,
                    batch_id: b.batch_id,
                    quantity: b.base_quantity / line.per_unit,
                })
                .filter(|t| t.quantity > 0)
                .collect();
            list = fulfilment::record_pick(
                self.store,
                &self.warehouse,
                &self.meta(&self.warehouse, &key(&format!("pick.{}", line.line_no))),
                list.id,
                line.line_no,
                &PickInput {
                    expected_version: list.version,
                    takes,
                    short_reason: None,
                    short_note: None,
                    swap_reason: None,
                },
            )
            .await
            .with_context(|| format!("pick line {}", line.line_no))?;
        }
        if spec.stage == Stage::ToPack {
            return Ok(id);
        }

        // The packing check, by the head of the main warehouse: never the picker.
        let order = delivery::get_order(self.store, &self.head_main, id).await?;
        let staged: Vec<(i32, i64)> = order
            .lines
            .iter()
            .filter(|l| l.staged > 0)
            .map(|l| (l.line_no, l.staged))
            .collect();
        if staged.is_empty() {
            return Ok(id);
        }
        if spec.stage == Stage::SentBack {
            if !order
                .packs
                .iter()
                .any(|p| p.outcome == PackOutcome::SentBack)
            {
                delivery::send_back(
                    self.store,
                    &self.head_main,
                    &self.meta(&self.head_main, &key("send-back")),
                    id,
                    order.version,
                    "One carton is dented: pick a clean one (demo)",
                )
                .await
                .context("send back")?;
            }
            return Ok(id);
        }
        delivery::pack(
            self.store,
            &self.head_main,
            &self.meta(&self.head_main, &key("pack")),
            id,
            &PackInput {
                expected_version: order.version,
                counts: staged,
                cartons: 1,
                note: None,
                override_reason: None,
            },
        )
        .await
        .context("pack")?;
        Ok(id)
    }

    /// Plans a run of packed orders and takes it to its stage.
    async fn delivery_run(
        &self,
        spec: &RunSpec,
        routes: &BTreeMap<&'static str, DeliveryRouteId>,
        orders: &BTreeMap<&'static str, SalesOrderId>,
    ) -> anyhow::Result<()> {
        let stops = spec
            .orders
            .iter()
            .map(|key| {
                orders
                    .get(key)
                    .map(|id| StopRef::Order(*id))
                    .with_context(|| format!("order {key} missing"))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let key = |step: &str| format!("run.{}.{step}", spec.key);
        let driver = &self.warehouse;
        let created = delivery::create_run(
            self.store,
            driver,
            &self.meta(driver, &key("create")),
            &RunInput {
                site: self.main,
                route_id: routes.get(spec.route).map(|r| r.as_uuid()),
                run_date: self.today,
                vehicle: Some(spec.vehicle.into()),
                driver: Some(spec.driver.into()),
                note: None,
                stops,
            },
        )
        .await
        .context("plan")?;
        if spec.stage == RunStage::Planned {
            return Ok(());
        }
        let mut run = delivery::get_run(self.store, driver, created.id).await?;
        if run.status == RunStatus::Planned {
            run = delivery::dispatch_run(
                self.store,
                driver,
                &self.meta(driver, &key("dispatch")),
                run.id,
                run.version,
            )
            .await
            .context("dispatch")?;
        }
        if spec.stage == RunStage::Dispatched {
            return Ok(());
        }
        for stop in run.stops.clone() {
            if stop.status != StopStatus::Pending {
                continue;
            }
            // A customer on cash terms pays the driver (finance F4).
            let collected = match stop.order_id {
                Some(order) => self.cash_due(order).await?.map(|amount| Collected {
                    method: "cash".into(),
                    amount,
                    code: None,
                }),
                None => None,
            };
            run = delivery::record_outcome(
                self.store,
                driver,
                &self.meta(driver, &key(&format!("stop.{}", stop.stop_no))),
                run.id,
                stop.stop_no,
                &OutcomeInput {
                    expected_version: run.version,
                    status: StopStatus::Delivered,
                    failure_reason: None,
                    reason: None,
                    received_by: Some("Received at the counter (demo)".into()),
                    delivered_on: None,
                    lines: vec![],
                    collected,
                },
            )
            .await
            .with_context(|| format!("stop {}", stop.stop_no))?;
        }
        // Keeping a scan has no idempotency claim, so only where none is kept yet.
        for stop in run.stops.iter().filter(|s| !s.has_scan) {
            delivery::put_scan(
                self.store,
                driver,
                &driver.command(self.request(), None),
                run.id,
                stop.stop_no,
                SCAN,
            )
            .await
            .with_context(|| format!("scan for stop {}", stop.stop_no))?;
        }
        Ok(())
    }

    /// The Branch A agent's call that took `a-confirmed`, and a callback due tomorrow.
    async fn calls(
        &self,
        customers: &BTreeMap<&'static str, CustomerId>,
        orders: &BTreeMap<&'static str, SalesOrderId>,
    ) -> anyhow::Result<()> {
        let nyali = *customers.get("nyali").context("customer nyali missing")?;
        let coast = *customers
            .get("coast-care")
            .context("customer coast-care missing")?;
        let order = *orders
            .get("a-confirmed")
            .context("order a-confirmed missing")?;
        let started = telesales::start_call(
            self.store,
            &self.agent,
            &self.meta(&self.agent, "call.nyali.start"),
            &CallInput {
                site: self.branch_a,
                customer: nyali,
                purpose: CallPurpose::Sales,
                direction: CallDirection::Inbound,
                phone: Some("0700 000 504".into()),
                started_at: None,
                callback: None,
            },
        )
        .await
        .context("start call")?;
        let call = telesales::get_call(self.store, &self.agent, started.id).await?;
        if call.status == CallStatus::InProgress {
            telesales::end_call(
                self.store,
                &self.agent,
                &self.meta(&self.agent, "call.nyali.end"),
                call.id,
                &EndInput {
                    expected_version: call.version,
                    outcome: CallOutcome::OrderTaken,
                    notes: Some("Weekly top-up for the clinic (demo)".into()),
                    order: Some(order),
                    duration_seconds: Some(240),
                },
            )
            .await
            .context("end call")?;
        }
        telesales::create_callback(
            self.store,
            &self.agent,
            &self.meta(&self.agent, "callback.coast-care"),
            &CallbackInput {
                site: self.branch_a,
                customer: coast,
                purpose: CallPurpose::Sales,
                assignee: None,
                due_at: OffsetDateTime::now_utc() + Duration::days(1),
                reason: "Call back once the director decides the credit limit (demo)".into(),
                source_call: None,
            },
        )
        .await
        .context("callback")?;
        Ok(())
    }
}
