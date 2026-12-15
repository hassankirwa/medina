//! `medina dev demo-data` (BD-39): the 5 Dec prototype demo on the client's real product
//! list, with demo packs, prices and stock.
//!
//! 1. The list is read from a local path (never committed, BD-31) and taken through the real
//!    import: staged, parsed with dosage-form mappings the buyer proposes and the head of
//!    main approves, drafted, submitted by `buyer@` and approved by `head.main@`. Rows the
//!    import would send to review stay there; records the batch leaves out stay in review.
//! 2. Commonly sold painkillers, antimalarials and antibiotics are found by public WHO ATC
//!    groups through catalogue search, and each gets a SKU and units by dosage form. Every
//!    pack factor and price is a DEMO value: the SKU's presentation and each unit's
//!    description say so, as do the order notes that carry the prices.
//! 3. Stock enters only through receiving (BD-31): synthetic suppliers, orders drafted by the
//!    buyer and approved by the director, receipts by the receiving clerk, released (or
//!    left in quarantine) by the verifier. No opening balances.
//!
//! Every step has a fixed `demo-data:` idempotency key, so running it again replays what is
//! done. The client's real pack, price and stock export replaces all of it on a fresh
//! database; nothing here is meant to survive into live data.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::{Context, bail};
use medina_application::catalogue::search;
use medina_application::context::Page;
use medina_application::identity::Principal;
use medina_application::imports::{self, FormMappingInput};
use medina_application::ports::imports::{
    BatchAction, BatchReview, DraftSummary, FormMappingAction, FormMappingStatus, ImportRun,
    ImportRunStatus, ImportStep, ImportStepStatus, ImportStore,
};
use medina_application::ports::search::MatchedOn;
use medina_application::ports::store::Organization;
use medina_application::procurement::{self, ContactInput, ItemInput, SupplierInput};
use medina_application::purchase_orders::{self, LineInput, OrderInput, StepInput};
use medina_application::receiving::{self, ReceiptInput, ReceiptLineInput};
use medina_domain::catalogue::list_import::form_wording_key;
use medina_domain::procurement::order::OrderAction;
use medina_domain::shared::ids::{
    BranchId, LocationId, ProductId, PurchaseOrderId, SkuId, SupplierId,
};
use medina_infrastructure::postgres::PgDirectory;
use serde_json::json;
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};

use crate::prototype::{Seed, id, location};

/// Keeps this command's idempotency keys apart from `dev seed`'s.
const PREFIX: &str = "demo-data";

/// Written on every demo unit; its pack factor is not the client's.
pub const DEMO_UNIT: &str = "DEMO pack factor for the prototype, not client data (BD-39)";
/// Written on every demo order; its prices are not the client's.
pub const DEMO_ORDER: &str = "DEMO order for the prototype: prices are not client data (BD-39)";

/// Plain dosage-form wordings and what a reviewer reads them as. Wordings that could mean
/// more than one thing ("Tablet / Capsule", "Injection", "Drops") are left unmapped, so
/// their rows stay in review as the import intends. Matched by `form_wording_key`, so
/// "TABLET" is "Tablet".
/// `(dosage form, route, release type)` of a medicine mapping.
type MedicineForm = (&'static str, &'static str, &'static str);

const MAPPINGS: &[(&str, &str, Option<MedicineForm>)] = &[
    ("Tablet", "medicine", Some(("tablet", "oral", "immediate"))),
    (
        "Capsule",
        "medicine",
        Some(("capsule", "oral", "immediate")),
    ),
    (
        "Syrup",
        "medicine",
        Some(("syrup", "oral", "not_applicable")),
    ),
    (
        "Suspension",
        "medicine",
        Some(("suspension", "oral", "not_applicable")),
    ),
    (
        "Oral Suspension",
        "medicine",
        Some(("suspension", "oral", "not_applicable")),
    ),
    (
        "Cream",
        "medicine",
        Some(("cream", "topical", "not_applicable")),
    ),
    (
        "Ointment",
        "medicine",
        Some(("ointment", "topical", "not_applicable")),
    ),
    ("Medical Supply / Device", "device", None),
    ("Medical Supply / Consumable", "device", None),
    ("Medical Consumable / Device", "device", None),
];

/// Commonly sold medicines by public WHO ATC group, most sold first. Every packable
/// medicine in them is taken, one per label, until [`MOST_PRODUCTS`]. Psychotropics are left
/// out while controlled-drug rules are open (BD-34), and so are specialist medicines.
const GROUPS: &[(&str, &[&str])] = &[
    ("painkillers", &["N02", "M01A"]),
    ("antimalarials", &["P01B"]),
    ("antibiotics", &["J01"]),
    ("blood pressure", &["C09", "C07", "C08", "C03"]),
    ("diabetes", &["A10"]),
    ("antacids and ulcer", &["A02"]),
    ("antihistamines", &["R06"]),
    ("dewormers and antiprotozoals", &["P02", "P01A"]),
    ("antifungals", &["J02"]),
    ("asthma", &["R03"]),
    ("vitamins", &["A11"]),
    ("steroids", &["H02"]),
];

/// The demo's size (200 to 300 products, 2026-11-30).
pub const MOST_PRODUCTS: usize = 300;

/// The ATC codes one level below `code`, in order, to search when one search cannot list
/// all of `code` (search returns at most 50). `None` at the most specific level.
pub fn narrower(code: &str) -> Option<Vec<String>> {
    match code.len() {
        3 | 4 => Some(('A'..='Z').map(|c| format!("{code}{c}")).collect()),
        5 => Some((1..=99).map(|n| format!("{code}{n:02}")).collect()),
        _ => None,
    }
}

/// How a demo SKU is packed: bought by `purchase`, sold by `sell`. DEMO values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pack {
    /// Tablets or capsules: box of 100, sold by the strip of 10.
    Solid { base: &'static str },
    /// Syrups and suspensions: carton of 24 bottles, sold by the bottle.
    Liquid,
}

impl Pack {
    pub fn for_form(dosage_form: &str) -> Option<Self> {
        match dosage_form {
            "tablet" => Some(Self::Solid { base: "tablet" }),
            "capsule" => Some(Self::Solid { base: "capsule" }),
            "syrup" | "suspension" => Some(Self::Liquid),
            _ => None,
        }
    }

    fn base_unit(self) -> &'static str {
        match self {
            Self::Solid { base } => base,
            Self::Liquid => "bottle",
        }
    }

    fn presentation(self) -> &'static str {
        match self {
            Self::Solid { .. } => "box (demo)",
            Self::Liquid => "bottle (demo)",
        }
    }

    pub fn purchase_unit(self) -> &'static str {
        match self {
            Self::Solid { .. } => "box",
            Self::Liquid => "carton",
        }
    }

    /// `(unit, base units in one, can sell, can purchase)`.
    fn units(self) -> [(&'static str, u64, bool, bool); 2] {
        match self {
            Self::Solid { .. } => [("box", 100, false, true), ("strip", 10, true, false)],
            Self::Liquid => [("carton", 24, false, true), ("bottle", 1, true, false)],
        }
    }

    /// A DEMO price per purchase unit, in shillings, the same for a product on every run
    /// and every database.
    pub fn demo_price(self, label: &str) -> String {
        let digest = Sha256::digest(label.as_bytes());
        let spread = u64::from(digest[0]) * 256 + u64::from(digest[1]);
        let amount = match self {
            Self::Solid { .. } => 200 + (spread % 46) * 50,
            Self::Liquid => 1_500 + (spread % 36) * 100,
        };
        format!("{amount}.00")
    }
}

/// What one site ends with for one demo SKU, in purchase units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// Received and released; `hold` of them held as damaged.
    Stocked { units: u64, hold: u64 },
    /// One unit received and released.
    Low,
    /// Received, waiting for the verifier.
    Quarantine { units: u64 },
    /// Ordered and issued, not yet delivered.
    OnOrder { units: u64 },
    /// Nothing.
    Nothing,
}

/// The demo's mix at the main warehouse (`main = true`) and Branch A, by the SKU's place
/// in the selection: most in stock, some low, some zero, some in quarantine. Only the main
/// warehouse buys; Branch A's stock comes from it by transfer, which arrives released, so
/// Branch A has nothing in quarantine or on order.
pub fn plan(index: usize, main: bool) -> Plan {
    let n = index as u64;
    if main {
        match index % 6 {
            0..=2 => Plan::Stocked {
                units: 10 + (n * 7) % 31,
                hold: u64::from(index.is_multiple_of(9)),
            },
            3 => Plan::Low,
            4 => Plan::OnOrder { units: 20 },
            _ => Plan::Quarantine { units: 5 + n % 10 },
        }
    } else {
        match (index + 2) % 6 {
            0 | 1 => Plan::Stocked {
                units: 2 + n % 7,
                hold: 0,
            },
            2 => Plan::Low,
            _ => Plan::Nothing,
        }
    }
}

/// One demo SKU.
#[derive(Debug, Clone)]
struct Item {
    index: usize,
    sku: SkuId,
    pack: Pack,
    price: String,
    /// Which of [`SUPPLIERS`] supplies it.
    supplier: usize,
}

/// `(code, name, payment terms in days, orders email)`; all synthetic (BD-31).
const SUPPLIERS: &[(&str, &str, i32, &str)] = &[
    (
        "DEMO-SUP-01",
        "Demo Pharma Distributors (demo)",
        30,
        "orders@demo-pharma.test",
    ),
    (
        "DEMO-SUP-02",
        "Demo Medical Supplies (demo)",
        45,
        "orders@demo-medical.test",
    ),
    (
        "DEMO-SUP-03",
        "Demo Health Wholesalers (demo)",
        60,
        "orders@demo-health.test",
    ),
];

/// Which of [`SUPPLIERS`] supplies a product: from its label, so it is the same on every run
/// and every database, and does not line up with [`plan`] (which follows the pick order).
pub fn supplier_of(label: &str) -> usize {
    usize::from(Sha256::digest(label.as_bytes())[2]) % SUPPLIERS.len()
}

/// Where a receipt is put, and the site whose plan its lots fill.
struct Site {
    code: &'static str,
    location: LocationId,
}

/// What a run did, for the operator.
#[derive(Debug, Default)]
pub struct Report {
    pub run_rows: i32,
    pub mappings_approved: usize,
    pub draft: Option<DraftSummary>,
    pub submitted: Option<BatchReview>,
    pub approved: Option<BatchReview>,
    pub products: BTreeMap<&'static str, usize>,
    pub orders: usize,
    pub receipts: usize,
    pub transfers: usize,
    /// The demo SKUs with released stock at the main warehouse, in pick order: what
    /// `dev demo-seed` may sell.
    pub stocked_at_main: Vec<SkuId>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(f, "import: {} rows", self.run_rows)?;
        writeln!(
            f,
            "  dosage-form mappings approved by this run: {}",
            self.mappings_approved
        )?;
        if let Some(d) = &self.draft {
            writeln!(
                f,
                "  drafted {}, linked {}, left in review {}",
                d.drafted, d.linked, d.in_review
            )?;
        }
        for (what, review) in [("submitted", &self.submitted), ("approved", &self.approved)] {
            if let Some(r) = review {
                let done: i64 = r.reviewed.values().sum();
                writeln!(
                    f,
                    "  {what} {done} records ({} already), {} left in review",
                    r.already,
                    r.left_out.len()
                )?;
            }
        }
        let total: usize = self.products.values().sum();
        let groups: Vec<String> = self
            .products
            .iter()
            .map(|(g, n)| format!("{g} {n}"))
            .collect();
        writeln!(
            f,
            "demo SKUs: {total} ({}), packs and prices marked DEMO",
            groups.join(", ")
        )?;
        write!(
            f,
            "stock: {} purchase orders and {} receipts at MAIN, {} transfer(s) MAIN to BR-A",
            self.orders, self.receipts, self.transfers
        )
    }
}

/// Runs a requested import step here, as the worker would, as the person who asked; the
/// queued job then finds it done and does nothing.
async fn finish(store: &PgDirectory, step: ImportStep) -> anyhow::Result<ImportStep> {
    let done = store.run_step(step.id).await?;
    match done.status {
        ImportStepStatus::Done => Ok(done),
        ImportStepStatus::Failed => {
            let error = done.error.map_or_else(String::new, |e| e.message);
            bail!("import step {} was refused: {error}", done.step.as_str())
        }
        ImportStepStatus::Queued => bail!("import step {} did not run", done.step.as_str()),
    }
}

fn result<T: serde::de::DeserializeOwned>(step: &ImportStep) -> anyhow::Result<T> {
    let value = step
        .result
        .clone()
        .context("a finished step without a result")?;
    Ok(serde_json::from_value(value)?)
}

fn mapping_input(
    wording: &str,
    outcome: &str,
    form: Option<(&str, &str, &str)>,
) -> FormMappingInput {
    FormMappingInput {
        wording: wording.into(),
        outcome: outcome.into(),
        dosage_form: form.map(|f| f.0.into()),
        route: form.map(|f| f.1.into()),
        release_type: form.map(|f| f.2.into()),
    }
}

/// Proposes (buyer) and approves (head of main) the plain mappings not yet decided.
async fn map_forms(seed: &Seed<'_>) -> anyhow::Result<usize> {
    let existing = imports::list_form_mappings(
        seed.store,
        &seed.maker,
        &[],
        Page::new(Some(Page::MAX_LIMIT), None)?,
    )
    .await?
    .items;
    let mut approved = 0;
    for (wording, outcome, form) in MAPPINGS {
        let wording_key = form_wording_key(wording);
        let step = format!("mapping.{wording_key}");
        let mapping = match existing.iter().find(|m| m.wording_key == wording_key) {
            // The demo maker's own proposal, left unapproved by a run that stopped.
            Some(m)
                if m.status == FormMappingStatus::Proposed
                    && m.created_by == seed.maker.user_id =>
            {
                m.clone()
            }
            // Any other decision about this wording stands.
            Some(_) => continue,
            None => imports::propose_form_mapping(
                seed.store,
                &seed.maker,
                seed.request(),
                seed.key(&format!("{step}.propose")),
                &mapping_input(wording, outcome, *form),
            )
            .await
            .with_context(|| format!("{step}: propose"))?,
        };
        if mapping.status == FormMappingStatus::Proposed {
            imports::review_form_mapping(
                seed.store,
                &seed.checker,
                seed.request(),
                mapping.id,
                mapping.version,
                FormMappingAction::Approve,
            )
            .await
            .with_context(|| format!("{step}: approve"))?;
            approved += 1;
        }
    }
    Ok(approved)
}

/// Stages, parses, drafts, submits and approves the list; each step is skipped once done.
async fn import(
    seed: &Seed<'_>,
    file_name: &str,
    bytes: &[u8],
    report: &mut Report,
) -> anyhow::Result<ImportRun> {
    let store = seed.store;
    let staged =
        imports::stage_catalogue_list(store, &seed.maker, seed.request(), file_name, bytes)
            .await
            .context("staging the product list")?;
    let mut run = staged.run;
    report.run_rows = run.row_count;
    report.mappings_approved = map_forms(seed).await?;

    if run.status != ImportRunStatus::Drafted {
        run =
            imports::parse_catalogue_list(store, &seed.maker, seed.request(), run.id, run.version)
                .await
                .context("parsing the product list")?;
        let asked = imports::request_draft(store, &seed.maker, seed.request(), run.id, run.version)
            .await
            .context("asking for drafts")?;
        report.draft = Some(result(&finish(store, asked).await?)?);
    }
    for (action, by) in [
        (BatchAction::Submit, &seed.maker),
        (BatchAction::Approve, &seed.checker),
    ] {
        let asked = imports::request_batch(
            store,
            by,
            seed.request(),
            Some(seed.key(&format!("import.{}", action.as_str()))),
            run.id,
            action,
        )
        .await
        .with_context(|| format!("asking to {} the drafts", action.as_str()))?;
        let review: BatchReview = result(&finish(store, asked).await?)?;
        match action {
            BatchAction::Submit => report.submitted = Some(review),
            BatchAction::Approve => report.approved = Some(review),
        }
    }
    Ok(run)
}

/// A product the demo stocks, as search found it.
#[derive(Debug, Clone)]
struct Pick {
    group: &'static str,
    product: ProductId,
    label: String,
    pack: Pack,
}

/// Approved medicines of each ATC group that the demo can pack, one per label, in search
/// order (ATC code searched, then label, then ID), so the same catalogue always gives the
/// same picks.
async fn pick(store: &PgDirectory, who: &Principal) -> anyhow::Result<Vec<Pick>> {
    let mut picks: Vec<Pick> = Vec::new();
    for (group, prefixes) in GROUPS {
        // Depth first, in code order: a search that cannot list everything is replaced by
        // the searches one level down.
        let mut codes: Vec<String> = prefixes.iter().rev().map(|c| (*c).to_owned()).collect();
        while let Some(code) = codes.pop() {
            if picks.len() == MOST_PRODUCTS {
                return Ok(picks);
            }
            let found =
                search::search_products(store, who, Some(&code), Some(search::MAX_SEARCH_LIMIT))
                    .await
                    .with_context(|| format!("searching ATC {code}"))?;
            if found.truncated
                && let Some(children) = narrower(&code)
            {
                codes.extend(children.into_iter().rev());
                continue;
            }
            for hit in found.items {
                if picks.len() == MOST_PRODUCTS {
                    break;
                }
                let Some(pack) = hit.dosage_form.as_deref().and_then(Pack::for_form) else {
                    continue;
                };
                if hit.matched_on != MatchedOn::AtcCode
                    || picks
                        .iter()
                        .any(|p| p.label == hit.display_label || p.product == hit.product_id)
                {
                    continue;
                }
                picks.push(Pick {
                    group,
                    product: hit.product_id,
                    label: hit.display_label,
                    pack,
                });
            }
        }
    }
    Ok(picks)
}

/// The demo SKU of a picked product and its units, each drafted, submitted and approved.
async fn demo_sku(seed: &Seed<'_>, pick: &Pick) -> anyhow::Result<SkuId> {
    let step = format!("sku.{}", pick.product.as_uuid());
    let sku = seed
        .approved(
            &step,
            "skus",
            json!({"product_id": pick.product.as_uuid(), "base_unit": pick.pack.base_unit(),
                   "presentation": pick.pack.presentation()}),
        )
        .await?;
    for (unit, numerator, sell, buy) in pick.pack.units() {
        let body = json!({"sku_id": id(&sku), "unit_code": unit, "numerator": numerator,
                          "can_sell": sell, "can_purchase": buy, "description": DEMO_UNIT});
        seed.approved(&format!("{step}.uom.{unit}"), "uoms", body)
            .await?;
    }
    Ok(SkuId::from_uuid(id(&sku)))
}

async fn demo_supplier(
    seed: &Seed<'_>,
    number: usize,
    items: &[&Item],
) -> anyhow::Result<SupplierId> {
    let (code, name, terms, email) = SUPPLIERS[number];
    let step = format!("supplier.{code}");
    let supplier = procurement::create_supplier(
        seed.store,
        &seed.buyer,
        seed.request(),
        seed.key(&step),
        &SupplierInput {
            code: code.into(),
            name: name.into(),
            payment_terms_days: Some(terms),
            synthetic: true,
            contacts: vec![ContactInput {
                name: "Orders desk (demo)".into(),
                role: Some("Orders".into()),
                phone: None,
                email: Some(email.into()),
            }],
        },
    )
    .await
    .with_context(|| step.clone())?;
    for item in items {
        let item_code = format!("D{}-{:03}", number + 1, item.index);
        procurement::create_item(
            seed.store,
            &seed.buyer,
            seed.request(),
            seed.key(&format!("{step}.item.{item_code}")),
            supplier.id,
            &ItemInput {
                sku_id: item.sku,
                unit_code: item.pack.purchase_unit().into(),
                supplier_item_code: Some(item_code.clone()),
                preferred: true,
            },
        )
        .await
        .with_context(|| format!("{step}: item {item_code}"))?;
    }
    Ok(supplier.id)
}

/// How far an order is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Draft,
    Submitted,
    Issued,
}

/// An order of `(item, purchase units)` lines by the buyer, taken as far as `stage`; the
/// director approves.
async fn demo_order(
    seed: &Seed<'_>,
    step: &str,
    supplier: SupplierId,
    branch: BranchId,
    lines: &[(&Item, u64)],
    stage: Stage,
) -> anyhow::Result<PurchaseOrderId> {
    let order = purchase_orders::create_order(
        seed.store,
        &seed.buyer,
        seed.request(),
        seed.key(&format!("{step}.create")),
        &OrderInput {
            supplier_id: supplier,
            branch_id: branch,
            expected_on: None,
            notes: Some(DEMO_ORDER.into()),
            lines: lines
                .iter()
                .map(|(item, units)| LineInput {
                    sku_id: item.sku,
                    unit_code: item.pack.purchase_unit().into(),
                    quantity: *units,
                    unit_price: Some(item.price.clone()),
                })
                .collect(),
        },
    )
    .await
    .with_context(|| format!("{step}: create"))?;
    // A replayed order is the one an earlier run made: if the picks have changed since
    // (other ATC groups, more approved products), its lines are not this run's, and going
    // on would decide the wrong lines or stock some products twice.
    let made: Vec<(SkuId, i64)> = order.lines.iter().map(|l| (l.sku_id, l.quantity)).collect();
    let wanted: Vec<(SkuId, i64)> = lines
        .iter()
        .map(|(item, units)| Ok((item.sku, i64::try_from(*units)?)))
        .collect::<anyhow::Result<_>>()?;
    if made != wanted {
        bail!(
            "{step}: an earlier demo-data run picked other products; reset the dev database \
             (drop and create `medina_dev`, then `medina migrate run`) and run `medina dev \
             demo-data` again"
        );
    }
    let steps = [
        (Stage::Submitted, &seed.buyer, OrderAction::Submit, None),
        (Stage::Issued, &seed.director, OrderAction::Approve, None),
        (
            Stage::Issued,
            &seed.buyer,
            OrderAction::Issue,
            Some("phone"),
        ),
    ];
    for (needs, by, action, method) in steps {
        if stage >= needs {
            let input = StepInput {
                method: method.map(str::to_owned),
                ..StepInput::default()
            };
            seed.order_step(step, by, order.id, action, input).await?;
        }
    }
    Ok(order.id)
}

/// Lots and expiry dates are DEMO values too; a few lines are short-dated for the demo.
fn expiry_days(index: usize) -> i64 {
    if index % 10 == 7 {
        80
    } else {
        400 + i64::try_from(index * 53 % 500).unwrap_or(0)
    }
}

/// Receives every line of an issued order at the site, then releases or holds what the
/// plan says; quarantine lines are left for the verifier.
async fn receive(
    seed: &Seed<'_>,
    step: &str,
    order: PurchaseOrderId,
    site: &Site,
    document: &str,
    lines: &[(&Item, u64, Plan)],
) -> anyhow::Result<()> {
    let today = OffsetDateTime::now_utc().date();
    let receipt = receiving::create_receipt(
        seed.store,
        &seed.clerk,
        seed.request(),
        seed.key(&format!("{step}.receipt")),
        &ReceiptInput {
            purchase_order_id: order,
            location_id: site.location,
            supplier_document: document.into(),
            received_on: today.to_string(),
            notes: Some(DEMO_ORDER.into()),
            lines: lines
                .iter()
                .enumerate()
                .map(|(n, (item, units, _))| {
                    Ok(ReceiptLineInput {
                        order_line_no: i16::try_from(n + 1)?,
                        quantity: *units,
                        bonus_quantity: 0,
                        lot_number: format!("DEMO-{}-{:03}", site.code, item.index),
                        expiry: (today + Duration::days(expiry_days(item.index))).to_string(),
                        manufactured_on: None,
                        unit_price: None,
                    })
                })
                .collect::<anyhow::Result<_>>()?,
            landed_costs: vec![],
        },
    )
    .await
    .with_context(|| format!("{step}: receipt"))?;
    receiving::post_receipt(
        seed.store,
        &seed.clerk,
        seed.request(),
        seed.key(&format!("{step}.post")),
        receipt.id,
    )
    .await
    .with_context(|| format!("{step}: post"))?;
    for (n, (_, units, plan)) in lines.iter().enumerate() {
        let line = i16::try_from(n + 1)?;
        let (release, hold) = match plan {
            Plan::Stocked { hold, .. } => (units - hold, *hold),
            Plan::Low => (*units, 0),
            _ => continue,
        };
        seed.decide(step, receipt.id, line, release, None).await?;
        if hold > 0 {
            seed.decide(
                step,
                receipt.id,
                line,
                hold,
                Some("Carton crushed in transit (demo)"),
            )
            .await?;
        }
    }
    Ok(())
}

/// What a site's plan has it receive: `(item, purchase units, plan)`.
fn received<'i>(items: &[&'i Item], main: bool) -> Vec<(&'i Item, u64, Plan)> {
    items
        .iter()
        .filter_map(|item| match plan(item.index, main) {
            p @ (Plan::Stocked { units, .. } | Plan::Quarantine { units }) => {
                Some((*item, units, p))
            }
            p @ Plan::Low => Some((*item, 1, p)),
            Plan::OnOrder { .. } | Plan::Nothing => None,
        })
        .collect()
}

/// Suppliers, orders and receipts that give each site its plan, plus one order waiting
/// for the director and one draft for the procurement screens. Only the main warehouse
/// buys: it receives its own plan and, on a second order, Branch A's, which it then sends
/// to Branch A by one transfer.
async fn stock(
    seed: &Seed<'_>,
    org: &Organization,
    items: &[Item],
    report: &mut Report,
) -> anyhow::Result<()> {
    let (main, main_wh) = location(seed.store, org, "MAIN", "MAIN.WH").await?;
    let (branch_a, branch_a_store) = location(seed.store, org, "BR-A", "BR-A.STORE").await?;
    // Lots name the site whose plan they fill; both are received at the main warehouse.
    let for_main = Site {
        code: "MAIN",
        location: main_wh,
    };
    let for_branch_a = Site {
        code: "BR-A",
        location: main_wh,
    };
    let mut to_branch_a: Vec<(SkuId, &str, i64)> = Vec::new();
    for (number, (code, ..)) in SUPPLIERS.iter().enumerate() {
        let supplied: Vec<&Item> = items.iter().filter(|i| i.supplier == number).collect();
        if supplied.is_empty() {
            continue;
        }
        let supplier = demo_supplier(seed, number, &supplied).await?;
        for (site, main_plan, step, document) in [
            (
                &for_main,
                true,
                format!("po.{code}.MAIN.received"),
                format!("DEMO-INV-{code}-MAIN"),
            ),
            (
                &for_branch_a,
                false,
                format!("po.{code}.MAIN.for-BR-A"),
                format!("DEMO-INV-{code}-FOR-BR-A"),
            ),
        ] {
            let received = received(&supplied, main_plan);
            if received.is_empty() {
                continue;
            }
            let lines: Vec<(&Item, u64)> = received.iter().map(|(i, u, _)| (*i, *u)).collect();
            let po = demo_order(seed, &step, supplier, main, &lines, Stage::Issued).await?;
            receive(seed, &step, po, site, &document, &received).await?;
            report.orders += 1;
            report.receipts += 1;
            if !main_plan {
                for (item, units, _) in &received {
                    to_branch_a.push((item.sku, item.pack.purchase_unit(), i64::try_from(*units)?));
                }
            }
        }
        let on_order: Vec<(&Item, u64)> = supplied
            .iter()
            .filter_map(|item| match plan(item.index, true) {
                Plan::OnOrder { units } => Some((*item, units)),
                _ => None,
            })
            .collect();
        if !on_order.is_empty() {
            let step = format!("po.{code}.MAIN.on-order");
            demo_order(seed, &step, supplier, main, &on_order, Stage::Issued).await?;
            report.orders += 1;
        }
        // Restocking what Branch A has none of, bought by the main warehouse: waiting for
        // the director.
        let restock: Vec<(&Item, u64)> = supplied
            .iter()
            .filter(|i| plan(i.index, false) == Plan::Nothing)
            .take(4)
            .map(|i| (*i, 3))
            .collect();
        if !restock.is_empty() {
            let step = format!("po.{code}.MAIN.awaiting-approval");
            demo_order(seed, &step, supplier, main, &restock, Stage::Submitted).await?;
            report.orders += 1;
        }
        // The buyer reordering what runs low at the main warehouse: still a draft.
        let reorder: Vec<(&Item, u64)> = supplied
            .iter()
            .filter(|i| plan(i.index, true) == Plan::Low)
            .take(3)
            .map(|i| (*i, 15))
            .collect();
        if !reorder.is_empty() {
            let step = format!("po.{code}.MAIN.draft");
            demo_order(seed, &step, supplier, main, &reorder, Stage::Draft).await?;
            report.orders += 1;
        }
    }
    if !to_branch_a.is_empty() {
        seed.transfer(
            "transfer.BR-A.stocked",
            branch_a,
            branch_a_store,
            "Branch A stock (demo)",
            &to_branch_a,
        )
        .await?;
        report.transfers += 1;
    }
    Ok(())
}

/// Loads the demo from the product list `bytes` (read by the caller from a local path).
/// Needs the organization, sites and users from `seed::run`.
pub async fn run(
    store: &PgDirectory,
    org: &Organization,
    file_name: &str,
    bytes: &[u8],
) -> anyhow::Result<Report> {
    let seed = Seed::new(store, org, PREFIX).await?;
    let mut report = Report::default();
    import(&seed, file_name, bytes, &mut report).await?;

    let picks = pick(store, &seed.maker).await?;
    if picks.is_empty() {
        bail!(
            "no approved painkillers, antimalarials or antibiotics to stock; is this the product list?"
        );
    }
    let mut items = Vec::with_capacity(picks.len());
    for (index, pick) in picks.iter().enumerate() {
        let sku = demo_sku(&seed, pick)
            .await
            .with_context(|| format!("demo SKU for {}", pick.label))?;
        *report.products.entry(pick.group).or_default() += 1;
        items.push(Item {
            index,
            sku,
            pack: pick.pack,
            price: pick.pack.demo_price(&pick.label),
            supplier: supplier_of(&pick.label),
        });
    }
    stock(&seed, org, &items, &mut report).await?;
    report.stocked_at_main = items
        .iter()
        .filter(|i| matches!(plan(i.index, true), Plan::Stocked { .. }))
        .map(|i| i.sku)
        .collect();
    Ok(report)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_mix_has_every_state_at_both_sites() {
        let at = |main: bool| -> Vec<Plan> { (0..12).map(|i| plan(i, main)).collect() };
        for main in [true, false] {
            let plans = at(main);
            assert!(plans.iter().any(|p| matches!(p, Plan::Stocked { .. })));
            assert!(plans.contains(&Plan::Low));
            assert!(
                plans
                    .iter()
                    .any(|p| matches!(p, Plan::OnOrder { .. } | Plan::Nothing)),
                "some zero"
            );
        }
        // Quarantine and orders are the main warehouse's: a branch is stocked by transfer,
        // which arrives released.
        assert!(
            at(true)
                .iter()
                .any(|p| matches!(p, Plan::Quarantine { .. }))
        );
        assert!(at(true).iter().any(|p| matches!(p, Plan::OnOrder { .. })));
        assert!(
            at(false)
                .iter()
                .all(|p| !matches!(p, Plan::Quarantine { .. } | Plan::OnOrder { .. }))
        );
        assert!(
            at(true)
                .iter()
                .any(|p| matches!(p, Plan::Stocked { hold: 1, .. }))
        );
        for p in at(true).iter().chain(&at(false)) {
            if let Plan::Stocked { units, hold } = p {
                assert!(units > hold, "something is released");
            }
        }
    }

    #[test]
    fn packs_follow_the_dosage_form_and_prices_are_stable() {
        assert_eq!(
            Pack::for_form("capsule"),
            Some(Pack::Solid { base: "capsule" })
        );
        assert_eq!(Pack::for_form("suspension"), Some(Pack::Liquid));
        assert_eq!(Pack::for_form("injection"), None);
        let solid = Pack::Solid { base: "tablet" };
        assert_eq!(solid.demo_price("A"), solid.demo_price("A"));
        for label in ["A", "B", "C", "Synthol 500 mg tablet"] {
            let price: u64 = solid
                .demo_price(label)
                .trim_end_matches(".00")
                .parse()
                .expect("number");
            assert!((200..=2_450).contains(&price), "{price}");
            let price: u64 = Pack::Liquid
                .demo_price(label)
                .trim_end_matches(".00")
                .parse()
                .expect("number");
            assert!((1_500..=5_000).contains(&price), "{price}");
        }
        for pack in [solid, Pack::Liquid] {
            assert!(pack.presentation().contains("demo"));
            assert!(
                pack.units()
                    .iter()
                    .any(|u| u.0 == pack.purchase_unit() && u.3)
            );
            assert!(pack.units().iter().any(|u| u.2), "something sells");
        }
    }

    #[test]
    fn a_search_too_broad_is_narrowed_one_atc_level_at_a_time() {
        let level = |code: &str| narrower(code).expect("narrower");
        assert_eq!(level("J01")[..2], ["J01A", "J01B"]);
        assert_eq!(level("J01").len(), 26);
        assert_eq!(level("J01C").last().map(String::as_str), Some("J01CZ"));
        assert_eq!(level("J01CA")[..2], ["J01CA01", "J01CA02"]);
        assert_eq!(level("J01CA").last().map(String::as_str), Some("J01CA99"));
        assert_eq!(narrower("J01CA04"), None, "the most specific level");
    }

    #[test]
    fn mappings_are_unique_wordings() {
        let mut keys: Vec<String> = MAPPINGS.iter().map(|m| form_wording_key(m.0)).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), MAPPINGS.len());
        for (wording, outcome, form) in MAPPINGS {
            mapping_input(wording, outcome, *form)
                .validate()
                .unwrap_or_else(|e| panic!("{wording}: {e}"));
        }
    }

    use medina_application::context::Actor;
    use medina_application::inventory;
    use medina_application::ports::inventory::SkuStock;
    use medina_application::ports::store::{IdentityStore, OrganizationStore};
    use sqlx::PgPool;

    use crate::prototype::{MAKER, act_as};

    /// A synthetic product list in the client's column layout: invented names, public ATC
    /// codes. 13 rows the demo stocks, and four it does not (two left in review, a device
    /// and a cream outside the ATC groups).
    pub(crate) const LIST: &str = "\u{feff}Product / SKU,generic_name (INN),strength_value,strength_unit,dosage_form,who_atc_code,,
Synthol 500 Tabs,Synthol,500,MG,Tablet,N02BE01,,
Synthol 120 Syrup,Synthol,120,MG,Syrup,N02BE01,,
Brufentest 200 Tabs,Brufentest,200,MG,TABLET,M01AE01,,
Brufentest 400 Tabs,Brufentest,400,MG,Tablet,M01AE01,,
Klofenac 50 Tabs,Klofenac,50,MG,Tablet,M01AB05,,
Martemin 20 Tabs,Martemin,20,MG,Tablet,P01BF01,,
Martemin 80 Tabs,Martemin,80,MG,Tablet,P01BF01,,
Quorvine 300 Tabs,Quorvine,300,MG,Tablet,P01BC01,,
Moxivan 500 Caps,Moxivan,500,MG,Capsule,J01CA04,,
Moxivan 125 Susp,Moxivan,125,MG,ORAL SUSPENSION,J01CA04,,
Zethrolid 500 Tabs,Zethrolid,500,MG,Tablet,J01FA10,,
Floxadine 500 Tabs,Floxadine,500,MG,Tablet,J01MA02,,
Dycline 100 Caps,Dycline,100,MG,Capsule,J01AA02,,
Pendrix Tabs or Caps,Pendrix,250,MG,Tablet / Capsule,J01CA01,,
Cillatest 1g Inj,Cillatest,1,G,Injection,J01CE01,,
Test Gauze Roll,,10,CM,Medical Supply / Consumable,,,
Tinavex Cream,Tinavex,1,%,Cream,D01AE15,,
";

    async fn count(pool: &PgPool, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_owned()))
            .fetch_one(pool)
            .await
            .expect(sql)
    }

    /// Row counts that a second run must leave alone.
    async fn footprint(pool: &PgPool) -> Vec<(&'static str, i64)> {
        let mut counts = Vec::new();
        for table in [
            "import_runs",
            "import_steps",
            "import_form_mappings",
            "products",
            "skus",
            "sku_uoms",
            "suppliers",
            "supplier_items",
            "purchase_orders",
            "goods_receipts",
            "quality_decisions",
            "transfers",
            "inventory_postings",
            "audit_events",
        ] {
            counts.push((
                table,
                count(pool, &format!("SELECT count(*) FROM {table}")).await,
            ));
        }
        counts
    }

    /// Base units in one purchase unit of a demo pack.
    fn per_unit(pack: Pack) -> i64 {
        match pack {
            Pack::Solid { .. } => 100,
            Pack::Liquid => 24,
        }
    }

    fn expected(plan: Plan, per_unit: i64) -> SkuStock {
        let base = |units: u64| i64::try_from(units).expect("small") * per_unit;
        match plan {
            Plan::Stocked { units, hold } => SkuStock {
                available: base(units - hold),
                on_hand: base(units),
                reserved: 0,
            },
            Plan::Low => SkuStock {
                available: per_unit,
                on_hand: per_unit,
                reserved: 0,
            },
            Plan::Quarantine { units } => SkuStock {
                available: 0,
                on_hand: base(units),
                reserved: 0,
            },
            Plan::OnOrder { .. } | Plan::Nothing => SkuStock::default(),
        }
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn demo_data_imports_packs_and_stocks_through_receiving_once(pool: PgPool) {
        let store = PgDirectory::new(pool.clone());
        let operator = Actor::OperatorCli {
            label: "cli:test".into(),
        };
        crate::seed::run(&store, &operator).await.expect("seed");
        let org = store
            .find_organization(crate::seed::ORG_CODE)
            .await
            .expect("organization")
            .expect("organization");
        let report = run(&store, &org, "list.csv", LIST.as_bytes())
            .await
            .expect("first run");
        let first = footprint(&pool).await;
        let again = run(&store, &org, "list.csv", LIST.as_bytes())
            .await
            .expect("second run");
        assert_eq!(
            footprint(&pool).await,
            first,
            "a second run changes nothing"
        );
        assert_eq!(again.products, report.products, "the same picks");
        assert!(again.draft.is_none(), "drafts are made once");

        // The import: every mapped row drafted and approved, two left in review.
        assert_eq!(report.run_rows, 17);
        let draft = report.draft.as_ref().expect("drafted on the first run");
        assert_eq!((draft.drafted, draft.in_review), (15, 2), "{draft:?}");
        let approved = report.approved.as_ref().expect("approved");
        assert!(approved.left_out.is_empty(), "{approved:?}");
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM products
                 WHERE status = 'approved' AND original_label IS NOT NULL"
            )
            .await,
            15
        );
        assert_eq!(
            report
                .products
                .iter()
                .map(|(g, n)| (*g, *n))
                .collect::<Vec<_>>(),
            [("antibiotics", 5), ("antimalarials", 3), ("painkillers", 5)]
        );

        // Every demo pack says so.
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM skus
                 WHERE presentation LIKE '%(demo)' AND status = 'approved'"
            )
            .await,
            13
        );
        let units = |condition: &str| {
            format!(
                "SELECT count(*) FROM sku_uoms u JOIN skus s ON s.id = u.sku_id
                 WHERE s.presentation LIKE '%(demo)' AND {condition}"
            )
        };
        assert_eq!(
            count(
                &pool,
                &units(&format!(
                    "u.status = 'approved' AND u.description = '{DEMO_UNIT}'"
                ))
            )
            .await,
            26
        );
        assert_eq!(
            count(
                &pool,
                &units(&format!("u.description IS DISTINCT FROM '{DEMO_UNIT}'"))
            )
            .await,
            0
        );
        assert_eq!(
            count(
                &pool,
                &format!("SELECT count(*) FROM purchase_orders WHERE notes = '{DEMO_ORDER}'")
            )
            .await,
            i64::try_from(report.orders).expect("small")
        );

        // Stock entered only by receipts, quality decisions and transfers: no opening
        // balances.
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM inventory_postings
                 WHERE kind NOT IN ('receipt', 'bucket_move', 'transfer_dispatch',
                                    'transit_release', 'transfer_receipt')"
            )
            .await,
            0
        );
        // Only the main warehouse buys; Branch A's stock came by one received transfer.
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM purchase_orders p JOIN branches b ON b.id = p.branch_id
                 WHERE b.kind <> 'main_warehouse'"
            )
            .await,
            0
        );
        assert_eq!(report.transfers, 1);
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM transfers x JOIN branches b ON b.id = x.to_branch_id
                 WHERE b.code = 'BR-A' AND x.status = 'received' AND x.note = 'Branch A stock (demo)'"
            )
            .await,
            1
        );
        // Each step by the dev user whose job it is, never the operator.
        assert_eq!(
            count(
                &pool,
                "SELECT count(*) FROM audit_events
                 WHERE object_type IN ('purchase_order', 'goods_receipt', 'supplier', 'import_run',
                                       'transfer')
                   AND actor_type <> 'user'"
            )
            .await,
            0
        );

        // Each site holds exactly what its plan says, in base units.
        let members = store
            .list_members(
                org.id,
                Page::new(Some(Page::MAX_LIMIT), None).expect("page"),
            )
            .await
            .expect("members")
            .items;
        let maker = act_as(&store, &org, &members, MAKER).await.expect("maker");
        let picks = pick(&store, &maker).await.expect("picks");
        assert_eq!(picks.len(), 13);
        let mut skus = Vec::new();
        for p in &picks {
            let sku: uuid::Uuid = sqlx::query_scalar(
                "SELECT id FROM skus WHERE product_id = $1 AND presentation LIKE '%(demo)'",
            )
            .bind(p.product.as_uuid())
            .fetch_one(&pool)
            .await
            .expect("demo SKU");
            skus.push(SkuId::from_uuid(sku));
        }
        for (main, branch, place, who) in [
            (true, "MAIN", "MAIN.WH", "warehouse@medina.test"),
            (false, "BR-A", "BR-A.STORE", "agent.a@medina.test"),
        ] {
            let (site, _) = location(&store, &org, branch, place).await.expect("site");
            let who = act_as(&store, &org, &members, who).await.expect("member");
            let stock = inventory::site_stock(&store, &who, site, &skus)
                .await
                .expect("stock");
            for (index, (p, sku)) in picks.iter().zip(&skus).enumerate() {
                assert_eq!(
                    stock[sku],
                    expected(plan(index, main), per_unit(p.pack)),
                    "{branch} {}",
                    p.label
                );
            }
        }

        // Held stock is in the damaged bucket, not left in quarantine (the counts above
        // cannot tell the two apart).
        let holds = (0..picks.len())
            .filter(|i| matches!(plan(*i, true), Plan::Stocked { hold: 1, .. }))
            .count();
        assert!(holds > 0);
        assert_eq!(
            count(
                &pool,
                &format!(
                    "SELECT count(*) FROM quality_decisions q
                     JOIN goods_receipts g ON g.id = q.goods_receipt_id
                     WHERE g.notes = '{DEMO_ORDER}' AND q.outcome = 'hold'
                       AND q.bucket = 'damaged'"
                )
            )
            .await,
            i64::try_from(holds).expect("small")
        );

        // Orders in every state the procurement screens show.
        let states: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT status::text FROM purchase_orders WHERE notes LIKE 'DEMO%' ORDER BY 1",
        )
        .fetch_all(&pool)
        .await
        .expect("states");
        assert_eq!(states, ["draft", "issued", "received", "submitted"]);
    }
}
