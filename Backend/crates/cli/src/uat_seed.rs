//! `medina dev uat-seed`: what `dev seed` loads, then 50 real medicines as sold in Kenya, for
//! user acceptance testing, stocked and priced so they can be ordered, picked and sold.
//!
//! What is real, read on 2026-12-20:
//!
//! - Brand, active ingredients, strength, pack size, storage, and whether a prescription is
//!   asked for: the product's page on MYDAWA, a Kenyan online pharmacy. `page` is the last
//!   part of that page's address. Where the page gave no storage, it is left empty.
//! - PPB registration number: the Pharmacy and Poisons Board's public retention register
//!   (`products.pharmacyboardkenya.org`), only where brand and strength both match. The
//!   others are left empty rather than guessed. For a numbered one, the company is the
//!   register's holder; for the rest it is the maker.
//! - ATC codes are WHO's. Names are the international ones (paracetamol, salbutamol).
//!
//! What is not real: supplier, lots, expiry dates and quantities. They say TEST. Retail
//! prices start from MYDAWA's shelf price that day; buying and wholesale prices are worked
//! back from them, so all prices are TEST values too.
//!
//! Every step goes through the use cases as the UAT staff member whose job it is
//! (`uat_users::CAST`), with a fixed
//! `uat-ke:` idempotency key, so running it again adds nothing.

use std::collections::BTreeMap;
use std::fmt;

use anyhow::Context;
use medina_application::ports::pricing::PriceStore;
use medina_application::ports::store::Organization;
use medina_application::pricing::{self, ListChangeInput, ListLineInput};
use medina_application::procurement::{self, ContactInput, ItemInput, SupplierInput};
use medina_application::products::{self, ProfileInput};
use medina_application::purchase_orders::{self, LineInput, OrderInput, StepInput};
use medina_application::receiving::{self, ReceiptInput, ReceiptLineInput};
use medina_domain::pricing::{MAX_LINES, PriceLevel};
use medina_domain::procurement::order::OrderAction;
use medina_domain::settings::ProposalAction;
use medina_domain::shared::ids::{ProductCategoryId, ProductId, SkuId};
use medina_infrastructure::postgres::PgDirectory;
use serde_json::json;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::prototype::{Seed, id, location};

const PREFIX: &str = "uat-ke";
const TEST_NOTE: &str = "TEST data for UAT: supplier, prices, lots and quantities are invented";

/// Packs of each medicine received at the main warehouse.
const RECEIVED: u64 = 60;
/// Packs sent on to Branch A, of every second medicine that was released.
const TO_BRANCH_A: i64 = 10;

/// `(international name, amount, unit)`, in label order.
type Active = (&'static str, &'static str, &'static str);

/// How one is kept and traded.
enum Pack {
    /// So many tablets or capsules: stocked by the piece, traded by the pack.
    Count(u64),
    /// One bottle, tube, vial or inhaler: `(base unit, presentation, contents)`.
    Each(
        &'static str,
        &'static str,
        Option<(&'static str, &'static str)>,
    ),
    /// So many of something else, traded by the pack: `(base unit, what they are, how many)`.
    Box(&'static str, &'static str, u64),
}

struct Medicine {
    /// Last part of the product's page address on MYDAWA.
    page: &'static str,
    /// Registration number in the PPB register, where it lists this brand and strength.
    ppb: Option<&'static str>,
    /// `None` for one sold under its generic name.
    brand: Option<&'static str>,
    company: &'static str,
    actives: &'static [Active],
    /// The volume or mass the strengths are in: `("5", "ml")`.
    per: Option<(&'static str, &'static str)>,
    form: &'static str,
    route: &'static str,
    release: &'static str,
    atc: &'static str,
    category: &'static str,
    otc: bool,
    storage: Option<&'static str>,
    pack: Pack,
    /// Retail price of one pack, in shillings.
    retail: u32,
}

const MALARIA: &str = "Antimalarials";
const ANTIBIOTIC: &str = "Antibiotics";
const FUNGAL: &str = "Antifungals";
const EPILEPSY: &str = "Epilepsy";
const SKIN: &str = "Skin and eye";
const HEART: &str = "Cardiovascular";
const DIABETES: &str = "Diabetes";
const CHEST: &str = "Respiratory and allergy";
const PAIN: &str = "Pain, fever and gout";
const GUT: &str = "Gastrointestinal";
const HORMONE: &str = "Hormones and steroids";

/// An immediate-release oral prescription tablet kept below 30 °C; rows below change
/// what differs.
const TABLET: Medicine = Medicine {
    page: "",
    ppb: None,
    brand: None,
    company: "",
    actives: &[],
    per: None,
    form: "tablet",
    route: "oral",
    release: "immediate",
    atc: "",
    category: "",
    otc: false,
    storage: Some("Store below 30 °C"),
    pack: Pack::Count(100),
    retail: 0,
};
const CAPSULE: Medicine = Medicine {
    form: "capsule",
    ..TABLET
};

/// The medicines.
const MEDICINES: &[Medicine] = &[
    Medicine {
        page: "coartem-20120mg-tablets-24s",
        brand: Some("Coartem"),
        company: "Novartis",
        actives: &[("Artemether", "20", "mg"), ("Lumefantrine", "120", "mg")],
        atc: "P01BF01",
        category: MALARIA,
        pack: Pack::Count(24),
        retail: 492,
        ..TABLET
    },
    Medicine {
        page: "coartem-80480-tablets-6s",
        brand: Some("Coartem"),
        company: "Novartis",
        actives: &[("Artemether", "80", "mg"), ("Lumefantrine", "480", "mg")],
        atc: "P01BF01",
        category: MALARIA,
        pack: Pack::Count(6),
        retail: 710,
        ..TABLET
    },
    Medicine {
        page: "p-alaxin-tablets-9s",
        brand: Some("P-Alaxin"),
        company: "Bliss GVS Pharma Ltd",
        actives: &[
            ("Dihydroartemisinin", "40", "mg"),
            ("Piperaquine phosphate", "320", "mg"),
        ],
        atc: "P01BF05",
        category: MALARIA,
        pack: Pack::Count(9),
        retail: 278,
        ..TABLET
    },
    Medicine {
        page: "amoxil-500mg-capsules-100s",
        brand: Some("Amoxil"),
        company: "GlaxoSmithKline",
        actives: &[("Amoxicillin", "500", "mg")],
        atc: "J01CA04",
        category: ANTIBIOTIC,
        pack: Pack::Count(100),
        retail: 3100,
        storage: Some("Store below 25 °C in a dry place"),
        ..CAPSULE
    },
    Medicine {
        page: "amoxil-syrup-125mg5ml-100ml",
        brand: Some("Amoxil"),
        company: "GlaxoSmithKline",
        actives: &[("Amoxicillin", "125", "mg")],
        atc: "J01CA04",
        category: ANTIBIOTIC,
        pack: Pack::Each("bottle", "bottle", Some(("100", "ml"))),
        retail: 550,
        per: Some(("5", "ml")),
        form: "suspension",
        release: "not_applicable",
        storage: None,
        ..TABLET
    },
    Medicine {
        page: "amoxil-forte-250mg5ml-100ml",
        brand: Some("Amoxil Forte"),
        company: "GlaxoSmithKline",
        actives: &[("Amoxicillin", "250", "mg")],
        atc: "J01CA04",
        category: ANTIBIOTIC,
        pack: Pack::Each("bottle", "bottle", Some(("100", "ml"))),
        retail: 845,
        per: Some(("5", "ml")),
        form: "suspension",
        release: "not_applicable",
        storage: Some(
            "Store the dry powder below 25 °C; refrigerate after reconstitution as directed",
        ),
        ..TABLET
    },
    Medicine {
        page: "augmentin-625mg-tablets-14s",
        brand: Some("Augmentin"),
        company: "GlaxoSmithKline",
        actives: &[
            ("Amoxicillin", "500", "mg"),
            ("Clavulanic acid", "125", "mg"),
        ],
        atc: "J01CR02",
        category: ANTIBIOTIC,
        pack: Pack::Count(14),
        retail: 2212,
        storage: Some("Store below 25 °C in a dry place"),
        ..TABLET
    },
    Medicine {
        page: "augmentin-1gm-tablets-14s",
        brand: Some("Augmentin"),
        company: "GlaxoSmithKline",
        actives: &[
            ("Amoxicillin", "875", "mg"),
            ("Clavulanic acid", "125", "mg"),
        ],
        atc: "J01CR02",
        category: ANTIBIOTIC,
        pack: Pack::Count(14),
        retail: 2772,
        storage: Some("Store below 25 °C in a dry place"),
        ..TABLET
    },
    Medicine {
        page: "augmentin-228mg5ml-suspension-70ml",
        brand: Some("Augmentin"),
        company: "GlaxoSmithKline",
        actives: &[
            ("Amoxicillin", "200", "mg"),
            ("Clavulanic acid", "28.5", "mg"),
        ],
        atc: "J01CR02",
        category: ANTIBIOTIC,
        pack: Pack::Each("bottle", "bottle", Some(("70", "ml"))),
        retail: 789,
        per: Some(("5", "ml")),
        form: "suspension",
        release: "not_applicable",
        storage: Some(
            "Store the mixed suspension in a refrigerator (2-8 °C) and discard after 7 days",
        ),
        ..TABLET
    },
    Medicine {
        page: "ciprobay-500mg-tablets-10s",
        ppb: Some("H2006/8352/R1"),
        brand: Some("Ciprobay"),
        company: "Bayer Pharma AG",
        actives: &[("Ciprofloxacin", "500", "mg")],
        atc: "J01MA02",
        category: ANTIBIOTIC,
        pack: Pack::Count(10),
        retail: 3960,
        ..TABLET
    },
    Medicine {
        page: "metronidazole-400mg-tablets-100s",
        brand: Some("Trogyl"),
        company: "Biodeal Laboratories Ltd",
        actives: &[("Metronidazole", "400", "mg")],
        atc: "P01AB01",
        category: ANTIBIOTIC,
        pack: Pack::Count(100),
        retail: 200,
        storage: Some("Store below 25 °C"),
        ..TABLET
    },
    Medicine {
        page: "canesten-cream-20g",
        ppb: Some("H1993/457/R1"),
        brand: Some("Canesten"),
        company: "Bayer Pharma AG",
        actives: &[("Clotrimazole", "1", "percent")],
        atc: "D01AC01",
        category: FUNGAL,
        pack: Pack::Each("tube", "tube", Some(("20", "g"))),
        retail: 1270,
        otc: true,
        form: "cream",
        route: "topical",
        release: "not_applicable",
        storage: Some("Store below 25 °C"),
        ..TABLET
    },
    Medicine {
        page: "clotrimazole-pessaries-200mg-3s-clotrine",
        ppb: Some("H1994/068/R1"),
        brand: Some("Clotrine"),
        company: "Universal Corporation Limited",
        actives: &[("Clotrimazole", "200", "mg")],
        atc: "G01AF02",
        category: FUNGAL,
        pack: Pack::Box("piece", "pessaries", 3),
        retail: 300, // No price on the page: invented.
        form: "pessary",
        route: "vaginal",
        release: "not_applicable",
        storage: None,
        ..TABLET
    },
    Medicine {
        page: "norvasc-5mg-tablets-30s",
        brand: Some("Norvasc"),
        company: "Pfizer",
        actives: &[("Amlodipine", "5", "mg")],
        atc: "C08CA01",
        category: HEART,
        pack: Pack::Count(30),
        retail: 2310,
        storage: Some("Store below 30 °C in a dry place"),
        ..TABLET
    },
    Medicine {
        page: "aprovel-150mg-tablets-28s",
        ppb: Some("14630/R1"),
        brand: Some("Aprovel"),
        company: "sanofi-aventis Kenya",
        actives: &[("Irbesartan", "150", "mg")],
        atc: "C09CA04",
        category: HEART,
        pack: Pack::Count(28),
        retail: 4088,
        ..TABLET
    },
    Medicine {
        page: "adalat-la-30mg-tablets-30s",
        ppb: Some("H2011/8459/R1"),
        brand: Some("Adalat LA"),
        company: "Bayer Pharma AG",
        actives: &[("Nifedipine", "30", "mg")],
        atc: "C08CA05",
        category: HEART,
        pack: Pack::Count(30),
        retail: 2970,
        release: "extended",
        storage: Some("Store below 30 °C, protected from light and moisture"),
        ..TABLET
    },
    Medicine {
        page: "betaloc-zok-50mg-tablets-30s",
        ppb: Some("H2007/12435/R1"),
        brand: Some("Betaloc Zok"),
        company: "AstraZeneca UK Limited",
        actives: &[("Metoprolol succinate", "47.5", "mg")],
        atc: "C07AB02",
        category: HEART,
        pack: Pack::Count(30),
        retail: 1620,
        release: "extended",
        ..TABLET
    },
    Medicine {
        page: "concor-5mg-tablets-30s",
        brand: Some("Concor"),
        company: "Merck",
        actives: &[("Bisoprolol fumarate", "5", "mg")],
        atc: "C07AB07",
        category: HEART,
        pack: Pack::Count(30),
        retail: 900,
        ..TABLET
    },
    Medicine {
        page: "diovan-80mg-tablets-28s",
        brand: Some("Diovan"),
        company: "Novartis",
        actives: &[("Valsartan", "80", "mg")],
        atc: "C09CA03",
        category: HEART,
        pack: Pack::Count(28),
        retail: 2940,
        ..TABLET
    },
    Medicine {
        page: "angilock-50mg-tablets-30s",
        ppb: Some("H2009/19490/205/R1"),
        brand: Some("Angilock"),
        company: "Square Pharmaceuticals Ltd.",
        actives: &[("Losartan potassium", "50", "mg")],
        atc: "C09CA01",
        category: HEART,
        pack: Pack::Count(30),
        retail: 199,
        storage: None,
        ..TABLET
    },
    Medicine {
        page: "furosemide-40mg-tablets-100s-cosmos",
        company: "Cosmos Limited",
        actives: &[("Furosemide", "40", "mg")],
        atc: "C03CA01",
        category: HEART,
        pack: Pack::Count(100),
        retail: 200,
        storage: Some("Store below 30 °C in a dry place"),
        ..TABLET
    },
    Medicine {
        page: "plavix-75mg-tablets-28s",
        ppb: Some("14988/R1"),
        brand: Some("Plavix"),
        company: "sanofi-aventis Kenya",
        actives: &[("Clopidogrel", "75", "mg")],
        atc: "B01AC04",
        category: HEART,
        pack: Pack::Count(28),
        retail: 7224,
        ..TABLET
    },
    Medicine {
        page: "brilinta-90mg-tablets-56s",
        ppb: Some("H2013/CTD472/339/R1"),
        brand: Some("Brilinta"),
        company: "AstraZeneca UK Limited",
        actives: &[("Ticagrelor", "90", "mg")],
        atc: "B01AC24",
        category: HEART,
        pack: Pack::Count(56),
        retail: 18648,
        ..TABLET
    },
    Medicine {
        page: "crestor-10mg-tablets-28s",
        ppb: Some("H2005/15687/R1"),
        brand: Some("Crestor"),
        company: "AstraZeneca UK Limited",
        actives: &[("Rosuvastatin", "10", "mg")],
        atc: "C10AA07",
        category: HEART,
        pack: Pack::Count(28),
        retail: 3164,
        ..TABLET
    },
    Medicine {
        page: "aspirin-cardio-100mg-tablets-30s",
        brand: Some("Aspirin Cardio"),
        company: "Bayer AG",
        actives: &[("Acetylsalicylic acid", "100", "mg")],
        atc: "B01AC06",
        category: HEART,
        pack: Pack::Count(30),
        retail: 450,
        release: "delayed",
        storage: Some("Store below 30 °C in a dry place"),
        ..TABLET
    },
    Medicine {
        page: "xarelto-20mg-tablets-14s",
        brand: Some("Xarelto"),
        company: "Bayer AG",
        actives: &[("Rivaroxaban", "20", "mg")],
        atc: "B01AF01",
        category: HEART,
        pack: Pack::Count(14),
        retail: 2814,
        ..TABLET
    },
    Medicine {
        page: "glucophage-500mg-tablets-90s",
        brand: Some("Glucophage"),
        company: "Merck",
        actives: &[("Metformin hydrochloride", "500", "mg")],
        atc: "A10BA02",
        category: DIABETES,
        pack: Pack::Count(90),
        retail: 540,
        ..TABLET
    },
    Medicine {
        page: "forxiga-10mg-tablets-28s",
        ppb: Some("CTD 2978/R1"),
        brand: Some("Forxiga"),
        company: "AstraZeneca UK Limited",
        actives: &[("Dapagliflozin", "10", "mg")],
        atc: "A10BK01",
        category: DIABETES,
        pack: Pack::Count(28),
        retail: 3724,
        ..TABLET
    },
    Medicine {
        page: "diamicron-mr-60mg-tablets-30s",
        brand: Some("Diamicron MR"),
        company: "Servier",
        actives: &[("Gliclazide", "60", "mg")],
        atc: "A10BB09",
        category: DIABETES,
        pack: Pack::Count(30),
        retail: 2130,
        release: "modified",
        ..TABLET
    },
    Medicine {
        page: "humulin-7030-100uml-10ml",
        ppb: Some("H2011/7117/R1"),
        brand: Some("Humulin 70/30"),
        company: "Eli Lilly Exports S.A.",
        actives: &[("Human insulin (30% soluble, 70% isophane)", "100", "iu")],
        atc: "A10AD01",
        category: DIABETES,
        pack: Pack::Each("vial", "vial", Some(("10", "ml"))),
        retail: 1039,
        per: Some(("1", "ml")),
        form: "injection",
        route: "subcutaneous",
        release: "not_applicable",
        storage: Some("Store unopened vials in the fridge at 2-8 °C"),
        ..TABLET
    },
    Medicine {
        page: "ventolin-evohaler-200-doses",
        brand: Some("Ventolin Evohaler"),
        company: "GlaxoSmithKline",
        actives: &[("Salbutamol", "100", "mcg")],
        atc: "R03AC02",
        category: CHEST,
        pack: Pack::Each("piece", "inhaler, 200 doses", None),
        retail: 674,
        form: "inhaler",
        route: "inhalation",
        release: "not_applicable",
        storage: None,
        ..TABLET
    },
    Medicine {
        page: "seretide-evohaler-25125mcg-120-doses",
        brand: Some("Seretide Evohaler"),
        company: "GlaxoSmithKline",
        actives: &[
            ("Salmeterol", "25", "mcg"),
            ("Fluticasone propionate", "125", "mcg"),
        ],
        atc: "R03AK06",
        category: CHEST,
        pack: Pack::Each("piece", "inhaler, 120 doses", None),
        retail: 2581,
        form: "inhaler",
        route: "inhalation",
        release: "not_applicable",
        storage: Some("Store below 30 °C away from heat; do not puncture or burn the canister"),
        ..TABLET
    },
    Medicine {
        page: "pulmicort-025mg-neb-solution-20s",
        ppb: Some("H2004/12161/R1"),
        brand: Some("Pulmicort"),
        company: "AstraZeneca UK Limited",
        actives: &[("Budesonide", "0.25", "mg")],
        atc: "R03BA02",
        category: CHEST,
        pack: Pack::Box("ampoule", "respules of 2 ml", 20),
        retail: 7980,
        per: Some(("1", "ml")),
        form: "suspension",
        route: "inhalation",
        release: "not_applicable",
        storage: Some("Store upright below 30 °C in the foil envelope, away from light"),
        ..TABLET
    },
    Medicine {
        page: "piriton-4mg-tablets-150s",
        ppb: Some("H2010/179/R1"),
        brand: Some("Piriton"),
        company: "Haleon Kenya Limited",
        actives: &[("Chlorphenamine maleate", "4", "mg")],
        atc: "R06AB04",
        category: CHEST,
        pack: Pack::Count(150),
        retail: 750,
        storage: Some("Store below 25 °C"),
        ..TABLET
    },
    Medicine {
        page: "otrivin-nasal-drops-infant-005-10ml",
        brand: Some("Otrivin"),
        company: "Haleon Kenya Limited",
        actives: &[("Xylometazoline hydrochloride", "0.05", "percent")],
        atc: "R01AA07",
        category: CHEST,
        pack: Pack::Each("bottle", "bottle", Some(("10", "ml"))),
        retail: 889,
        otc: true,
        form: "drops",
        route: "nasal",
        release: "not_applicable",
        ..TABLET
    },
    Medicine {
        page: "panadol-advance-500mg-tablets-100s",
        ppb: Some("H2009/20319/447/R1"),
        brand: Some("Panadol Advance"),
        company: "Haleon Kenya Limited",
        actives: &[("Paracetamol", "500", "mg")],
        atc: "N02BE01",
        category: PAIN,
        pack: Pack::Count(100),
        retail: 700,
        otc: true,
        ..TABLET
    },
    Medicine {
        page: "panadol-extra-tablets-100s",
        brand: Some("Panadol Extra"),
        company: "Haleon Kenya Limited",
        actives: &[("Paracetamol", "500", "mg"), ("Caffeine", "65", "mg")],
        atc: "N02BE51",
        category: PAIN,
        pack: Pack::Count(100),
        retail: 1000,
        otc: true,
        storage: Some("Store below 25 °C"),
        ..TABLET
    },
    Medicine {
        page: "brufen-paed-susp-100mg5ml-100ml",
        brand: Some("Brufen Paediatric"),
        company: "Abbott",
        actives: &[("Ibuprofen", "100", "mg")],
        atc: "M01AE01",
        category: PAIN,
        pack: Pack::Each("bottle", "bottle", Some(("100", "ml"))),
        retail: 949,
        otc: true,
        per: Some(("5", "ml")),
        form: "suspension",
        release: "not_applicable",
        storage: Some("Store below 30 °C; use within the period stated after opening"),
        ..TABLET
    },
    Medicine {
        page: "ibuprofen-denk-400mg-tablets-100s",
        brand: Some("Ibuprofen Denk"),
        company: "Denk Pharma",
        actives: &[("Ibuprofen", "400", "mg")],
        atc: "M01AE01",
        category: PAIN,
        pack: Pack::Count(100),
        retail: 1700,
        otc: true,
        ..TABLET
    },
    Medicine {
        page: "voltaren-emulgel-1-50g",
        ppb: Some("4838/R1"),
        brand: Some("Voltaren Emulgel"),
        company: "Haleon Kenya Limited",
        actives: &[("Diclofenac diethylamine", "1.16", "percent")],
        atc: "M02AA15",
        category: PAIN,
        pack: Pack::Each("tube", "tube", Some(("50", "g"))),
        retail: 883,
        otc: true,
        form: "gel",
        route: "topical",
        release: "not_applicable",
        ..TABLET
    },
    Medicine {
        page: "celebrex-200mg-capsules-10s",
        brand: Some("Celebrex"),
        company: "Pfizer",
        actives: &[("Celecoxib", "200", "mg")],
        atc: "M01AH01",
        category: PAIN,
        pack: Pack::Count(10),
        retail: 1010,
        ..CAPSULE
    },
    Medicine {
        page: "zyloric-100mg-tablets-100s",
        ppb: Some("H2001/1248/4040/R1"),
        brand: Some("Zyloric"),
        company: "Beta Healthcare International Limited",
        actives: &[("Allopurinol", "100", "mg")],
        atc: "M04AA01",
        category: PAIN,
        pack: Pack::Count(100),
        retail: 1700,
        storage: None,
        ..TABLET
    },
    Medicine {
        page: "tegretol-200mg-tablets-50s",
        brand: Some("Tegretol"),
        company: "Novartis",
        actives: &[("Carbamazepine", "200", "mg")],
        atc: "N03AF01",
        category: EPILEPSY,
        pack: Pack::Count(50),
        retail: 800,
        ..TABLET
    },
    Medicine {
        page: "epilim-chrono-500mg-tablets-100s",
        ppb: Some("H2000/0289/13147/R1"),
        brand: Some("Epilim Chrono"),
        company: "sanofi-aventis Kenya",
        actives: &[
            ("Sodium valproate", "333", "mg"),
            ("Valproic acid", "145", "mg"),
        ],
        atc: "N03AG01",
        category: EPILEPSY,
        pack: Pack::Count(100),
        retail: 10000,
        release: "extended",
        storage: Some("Store below 30 °C in original packaging"),
        ..TABLET
    },
    Medicine {
        page: "nexium-20mg-tablets-14s",
        ppb: Some("H2002/14289/R1"),
        brand: Some("Nexium"),
        company: "AstraZeneca UK Limited",
        actives: &[("Esomeprazole", "20", "mg")],
        atc: "A02BC05",
        category: GUT,
        pack: Pack::Count(14),
        retail: 2128,
        release: "delayed",
        storage: None,
        ..TABLET
    },
    Medicine {
        page: "imodium-capsules-2mg-6s",
        brand: Some("Imodium"),
        company: "Johnson & Johnson",
        actives: &[("Loperamide hydrochloride", "2", "mg")],
        atc: "A07DA03",
        category: GUT,
        pack: Pack::Count(6),
        retail: 382,
        otc: true,
        ..CAPSULE
    },
    Medicine {
        page: "primolut-n-5mg-tablets-30s",
        ppb: Some("H2006/1948/R1"),
        brand: Some("Primolut N"),
        company: "Bayer Pharma AG",
        actives: &[("Norethisterone", "5", "mg")],
        atc: "G03DC02",
        category: HORMONE,
        pack: Pack::Count(30),
        retail: 1260,
        storage: None,
        ..TABLET
    },
    Medicine {
        page: "yasmin-3003mg-tablets-21s",
        ppb: Some("H2008/18856/031/R1"),
        brand: Some("Yasmin"),
        company: "Bayer Pharma AG",
        actives: &[
            ("Drospirenone", "3", "mg"),
            ("Ethinylestradiol", "0.03", "mg"),
        ],
        atc: "G03AA12",
        category: HORMONE,
        pack: Pack::Count(21),
        retail: 1600,
        otc: true,
        ..TABLET
    },
    Medicine {
        page: "hydrocortisone-cream-dawacort-15g",
        brand: Some("Dawacort"),
        company: "Dawa Limited",
        actives: &[("Hydrocortisone", "1", "percent")],
        atc: "D07AA02",
        category: SKIN,
        pack: Pack::Each("tube", "tube", Some(("15", "g"))),
        retail: 41,
        form: "cream",
        route: "topical",
        release: "not_applicable",
        storage: Some("Store below 25 °C"),
        ..TABLET
    },
    Medicine {
        page: "xalatan-eye-drops-25ml",
        ppb: Some("H2008/12577/R1"),
        brand: Some("Xalatan"),
        company: "Mylan Laboratories Limited, Kenya",
        actives: &[("Latanoprost", "50", "mcg")],
        atc: "S01EE01",
        category: SKIN,
        pack: Pack::Each("bottle", "bottle", Some(("2.5", "ml"))),
        retail: 2758,
        per: Some(("1", "ml")),
        form: "drops",
        route: "ophthalmic",
        release: "not_applicable",
        storage: Some(
            "Store unopened bottles in a refrigerator at 2-8 °C; once opened, use within 4 weeks and keep below 25 °C",
        ),
        ..TABLET
    },
];

/// `(name, ISO country)` of each label company.
const COMPANIES: &[(&str, &str)] = &[
    ("Abbott", "US"),
    ("AstraZeneca UK Limited", "GB"),
    ("Bayer AG", "DE"),
    ("Bayer Pharma AG", "DE"),
    ("Beta Healthcare International Limited", "KE"),
    ("Biodeal Laboratories Ltd", "KE"),
    ("Bliss GVS Pharma Ltd", "IN"),
    ("Cosmos Limited", "KE"),
    ("Dawa Limited", "KE"),
    ("Denk Pharma", "DE"),
    ("Eli Lilly Exports S.A.", "CH"),
    ("GlaxoSmithKline", "GB"),
    ("Haleon Kenya Limited", "KE"),
    ("Johnson & Johnson", "US"),
    ("Merck", "DE"),
    ("Mylan Laboratories Limited, Kenya", "KE"),
    ("Novartis", "CH"),
    ("Pfizer", "US"),
    ("Servier", "FR"),
    ("Square Pharmaceuticals Ltd.", "BD"),
    ("Universal Corporation Limited", "KE"),
    ("sanofi-aventis Kenya", "KE"),
];

impl Medicine {
    /// The unit it is bought and sold in.
    fn unit(&self) -> &'static str {
        match self.pack {
            Pack::Count(_) | Pack::Box(..) => "pack",
            Pack::Each(unit, ..) => unit,
        }
    }

    /// TEST buying price, in whole shillings: what retail is after adding 50%.
    fn cost(&self) -> u32 {
        (self.retail * 2).div_ceil(3)
    }

    /// TEST wholesale price: cost plus 30%.
    fn wholesale(&self) -> u32 {
        (self.cost() * 130).div_ceil(100)
    }

    /// Unopened stock is refrigerated. Not the powders that go in a fridge once mixed.
    fn cold_chain(&self) -> bool {
        self.storage
            .is_some_and(|s| s.starts_with("Store unopened") && s.contains("2-8 °C"))
    }

    /// What every tenth one shows: received, waiting for the verifier.
    fn quarantined(index: usize) -> bool {
        index % 10 == 9
    }
}

#[derive(Debug, Default)]
pub struct Report {
    pub medicines: usize,
    pub categories: usize,
    pub released: usize,
    pub quarantined: usize,
    pub at_branch_a: usize,
    pub prices_set: usize,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "medicines: {} real products in {} categories as sold in Kenya",
            self.medicines, self.categories
        )?;
        writeln!(
            f,
            "stock: {} released at MAIN, {} in quarantine, {} also at BR-A (TEST quantities)",
            self.released, self.quarantined, self.at_branch_a
        )?;
        write!(
            f,
            "prices: {} set by this run (TEST values)",
            self.prices_set
        )
    }
}

/// Catalogue records already made in this run, by name.
#[derive(Default)]
struct Made {
    ingredients: BTreeMap<&'static str, Uuid>,
    companies: BTreeMap<&'static str, Uuid>,
    /// By company and brand name: one brand can have several packs.
    brands: BTreeMap<(&'static str, &'static str), Uuid>,
    categories: BTreeMap<&'static str, ProductCategoryId>,
}

async fn category(
    seed: &Seed<'_>,
    made: &mut Made,
    name: &'static str,
) -> anyhow::Result<ProductCategoryId> {
    if let Some(found) = made.categories.get(name) {
        return Ok(*found);
    }
    let existing = products::list_categories(seed.store, &seed.maker)
        .await?
        .into_iter()
        .find(|c| c.name.eq_ignore_ascii_case(name));
    let found = match existing {
        Some(c) => c.id,
        None => {
            products::create_category(
                seed.store,
                &seed.maker,
                seed.request(),
                seed.key(&format!("category.{name}")),
                name,
            )
            .await
            .with_context(|| format!("category {name}"))?
            .id
        }
    };
    made.categories.insert(name, found);
    Ok(found)
}

async fn catalogue(seed: &Seed<'_>, made: &mut Made, m: &Medicine) -> anyhow::Result<SkuId> {
    let step = m.page;
    let mut ingredients = Vec::new();
    for (name, amount, unit) in m.actives {
        let ingredient = match made.ingredients.get(name) {
            Some(found) => *found,
            None => {
                let key = format!("ingredient.{name}");
                let made_now = id(&seed
                    .approved(&key, "ingredients", json!({ "name": name }))
                    .await?);
                made.ingredients.insert(name, made_now);
                made_now
            }
        };
        ingredients.push(json!({"ingredient_id": ingredient, "strength": {
            "amount": amount, "unit": unit,
            "per_amount": m.per.map(|p| p.0), "per_unit": m.per.map(|p| p.1)}}));
    }
    let company = match made.companies.get(m.company) {
        Some(found) => *found,
        None => {
            let country = COMPANIES.iter().find(|c| c.0 == m.company).map(|c| c.1);
            let body = json!({"name": m.company, "country_code": country});
            let key = format!("company.{}", m.company);
            let made_now = id(&seed.approved(&key, "manufacturers", body).await?);
            made.companies.insert(m.company, made_now);
            made_now
        }
    };
    let formulation = seed
        .approved(
            &format!("{step}.formulation"),
            "formulations",
            json!({"ingredients": ingredients, "dosage_form": m.form, "route": m.route,
                   "release_type": m.release}),
        )
        .await?;
    let brand = match m.brand {
        Some(name) => Some(match made.brands.get(&(m.company, name)) {
            Some(found) => *found,
            None => {
                let body = json!({"name": name, "manufacturer_id": company});
                let key = format!("{step}.brand");
                let made_now = id(&seed.approved(&key, "brands", body).await?);
                made.brands.insert((m.company, name), made_now);
                made_now
            }
        }),
        None => None,
    };
    let product = id(&seed
        .approved(
            &format!("{step}.product"),
            "products",
            json!({"kind": "medicine", "formulation_id": id(&formulation),
                   "manufacturer_id": company, "brand_id": brand, "atc_code": m.atc}),
        )
        .await?);
    let category_id = category(seed, made, m.category).await?;
    products::write_profile(
        seed.store,
        &seed.maker,
        seed.request(),
        seed.key(&format!("{step}.profile")),
        ProductId::from_uuid(product),
        0,
        &ProfileInput {
            category_id: Some(category_id),
            schedule: Some(if m.otc { "otc" } else { "rx" }.into()),
            ppb_registration_number: m.ppb.map(str::to_owned),
            storage_instructions: m.storage.map(str::to_owned),
            cold_chain: m.cold_chain(),
            general_sale: false,
        },
    )
    .await
    .with_context(|| format!("{step}: profile"))?;

    let (base, presentation, contents, numerator, description) = match m.pack {
        Pack::Count(n) => (m.form, "pack", None, n, format!("pack of {n} {}s", m.form)),
        Pack::Each(unit, presentation, contents) => {
            (unit, presentation, contents, 1, presentation.to_owned())
        }
        Pack::Box(unit, noun, n) => (unit, "pack", None, n, format!("pack of {n} {noun}")),
    };
    let sku = id(&seed
        .approved(
            &format!("{step}.sku"),
            "skus",
            json!({"product_id": product, "base_unit": base, "presentation": presentation,
                   "contents": contents.map(|(amount, unit)| json!({"amount": amount, "unit": unit}))}),
        )
        .await?);
    seed.approved(
        &format!("{step}.uom"),
        "uoms",
        json!({"sku_id": sku, "unit_code": m.unit(), "numerator": numerator, "can_sell": true,
               "can_purchase": true, "description": description}),
    )
    .await?;
    Ok(SkuId::from_uuid(sku))
}

/// One TEST supplier, one order of everything, received at the main warehouse; most of it
/// released and part of that sent to Branch A.
async fn stock(
    seed: &Seed<'_>,
    org: &Organization,
    skus: &[SkuId],
    report: &mut Report,
) -> anyhow::Result<()> {
    let (main, main_wh) = location(seed.store, org, "MAIN", "MAIN.WH").await?;
    let (branch_a, branch_a_store) = location(seed.store, org, "BR-A", "BR-A.STORE").await?;
    let supplier = procurement::create_supplier(
        seed.store,
        &seed.buyer,
        seed.request(),
        seed.key("supplier"),
        &SupplierInput {
            code: "UAT-SUP-01".into(),
            name: "UAT Test Wholesaler (test)".into(),
            payment_terms_days: Some(30),
            synthetic: true,
            contacts: vec![ContactInput {
                name: "Orders desk (test)".into(),
                role: Some("Orders".into()),
                phone: None,
                email: Some("orders@uat-wholesaler.test".into()),
            }],
        },
    )
    .await
    .context("supplier")?;
    for (index, (m, sku)) in MEDICINES.iter().zip(skus).enumerate() {
        procurement::create_item(
            seed.store,
            &seed.buyer,
            seed.request(),
            seed.key(&format!("{}.supplier-item", m.page)),
            supplier.id,
            &ItemInput {
                sku_id: *sku,
                unit_code: m.unit().into(),
                supplier_item_code: Some(format!("UAT-{:03}", index + 1)),
                preferred: true,
            },
        )
        .await
        .with_context(|| format!("{}: supplier item", m.page))?;
    }
    let order = purchase_orders::create_order(
        seed.store,
        &seed.buyer,
        seed.request(),
        seed.key("po.create"),
        &OrderInput {
            supplier_id: supplier.id,
            branch_id: main,
            expected_on: None,
            notes: Some(TEST_NOTE.into()),
            lines: MEDICINES
                .iter()
                .zip(skus)
                .map(|(m, sku)| LineInput {
                    sku_id: *sku,
                    unit_code: m.unit().into(),
                    quantity: RECEIVED,
                    unit_price: Some(format!("{}.00", m.cost())),
                })
                .collect(),
        },
    )
    .await
    .context("purchase order")?;
    for (by, action, method) in [
        (&seed.buyer, OrderAction::Submit, None),
        (&seed.director, OrderAction::Approve, None),
        (&seed.buyer, OrderAction::Issue, Some("phone")),
    ] {
        let input = StepInput {
            method: method.map(str::to_owned),
            ..StepInput::default()
        };
        seed.order_step("po", by, order.id, action, input).await?;
    }
    let today = OffsetDateTime::now_utc().date();
    let receipt = receiving::create_receipt(
        seed.store,
        &seed.clerk,
        seed.request(),
        seed.key("receipt.create"),
        &ReceiptInput {
            purchase_order_id: order.id,
            location_id: main_wh,
            supplier_document: "UAT-TEST-INV-0001".into(),
            received_on: today.to_string(),
            notes: Some(TEST_NOTE.into()),
            lines: (0..MEDICINES.len())
                .map(|index| {
                    Ok(ReceiptLineInput {
                        order_line_no: i16::try_from(index + 1)?,
                        quantity: RECEIVED,
                        bonus_quantity: 0,
                        lot_number: format!("TEST-{:03}", index + 1),
                        expiry: (today + Duration::days(360 + i64::try_from(index)? * 9))
                            .to_string(),
                        manufactured_on: None,
                        unit_price: None,
                    })
                })
                .collect::<anyhow::Result<_>>()?,
            landed_costs: vec![],
        },
    )
    .await
    .context("goods receipt")?;
    receiving::post_receipt(
        seed.store,
        &seed.clerk,
        seed.request(),
        seed.key("receipt.post"),
        receipt.id,
    )
    .await
    .context("posting the goods receipt")?;
    let mut to_branch_a = Vec::new();
    for (index, (m, sku)) in MEDICINES.iter().zip(skus).enumerate() {
        if Medicine::quarantined(index) {
            report.quarantined += 1;
            continue;
        }
        seed.decide(
            "receipt",
            receipt.id,
            i16::try_from(index + 1)?,
            RECEIVED,
            None,
        )
        .await?;
        report.released += 1;
        if index % 2 == 0 {
            to_branch_a.push((*sku, m.unit(), TO_BRANCH_A));
        }
    }
    report.at_branch_a = to_branch_a.len();
    seed.transfer(
        "transfer.BR-A",
        branch_a,
        branch_a_store,
        TEST_NOTE,
        &to_branch_a,
    )
    .await?;
    Ok(())
}

/// Wholesale and retail prices, proposed by finance and approved
/// by the director. A level that already has a price keeps it.
async fn prices(
    seed: &Seed<'_>,
    org: &Organization,
    skus: &[SkuId],
    report: &mut Report,
) -> anyhow::Result<()> {
    let today = seed.store.latest_local_date(org.id).await?;
    let mut lines = Vec::new();
    for (m, sku) in MEDICINES.iter().zip(skus) {
        let unit = m.unit();
        let (now, later) = seed.store.prices(org.id, *sku, today, None).await?;
        for (level, price) in [
            (PriceLevel::Wholesale, m.wholesale()),
            (PriceLevel::Retail, m.retail),
        ] {
            let priced = now
                .iter()
                .chain(&later)
                .any(|p| p.level == level && p.unit_code == unit);
            if !priced {
                lines.push(ListLineInput {
                    sku: *sku,
                    level,
                    unit_code: unit.into(),
                    price: format!("{}.00", price),
                });
            }
        }
    }
    report.prices_set = lines.len();
    for chunk in lines.chunks(MAX_LINES) {
        let first = chunk[0].sku.as_uuid();
        let key = |step: &str| seed.key(&format!("prices.{first}.{step}"));
        let mut view = pricing::create_list_change(
            seed.store,
            &seed.finance,
            seed.request(),
            key("create"),
            &ListChangeInput {
                branch: None,
                effective_from: today.to_string(),
                reason: Some("TEST selling prices for UAT: worked from a shelf price".into()),
                lines: chunk.to_vec(),
            },
        )
        .await
        .context("price change")?;
        for (who, step, action) in [
            (&seed.finance, "submit", ProposalAction::Submit),
            (&seed.director, "approve", ProposalAction::Approve),
        ] {
            let over = action == ProposalAction::Approve && view.needs_override == Some(true);
            view = pricing::step_change(
                seed.store,
                who,
                seed.request(),
                key(step),
                view.change.id,
                view.change.version,
                action,
                over.then_some("TEST prices for UAT"),
                over,
            )
            .await
            .with_context(|| format!("price change: {step}"))?;
        }
    }
    Ok(())
}

/// Loads the medicines. Needs `seed::run` and `uat_users::run` first.
pub async fn run(store: &PgDirectory, org: &Organization) -> anyhow::Result<Report> {
    let seed = Seed::with_cast(store, org, PREFIX, &crate::uat_users::CAST).await?;
    let mut made = Made::default();
    let mut skus = Vec::with_capacity(MEDICINES.len());
    for m in MEDICINES {
        skus.push(catalogue(&seed, &mut made, m).await?);
    }
    let mut report = Report {
        medicines: skus.len(),
        categories: made.categories.len(),
        ..Report::default()
    };
    stock(&seed, org, &skus, &mut report).await?;
    prices(&seed, org, &skus, &mut report).await?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use medina_application::context::Actor;
    use medina_application::ports::store::OrganizationStore;
    use sqlx::PgPool;

    use super::*;

    #[test]
    fn there_are_fifty_distinct_medicines_with_known_companies() {
        assert_eq!(MEDICINES.len(), 50);
        let pages: BTreeSet<_> = MEDICINES.iter().map(|m| m.page).collect();
        assert_eq!(pages.len(), 50);
        for m in MEDICINES {
            assert!(
                COMPANIES.iter().any(|c| c.0 == m.company),
                "{}: {}",
                m.page,
                m.company
            );
            assert!(!m.actives.is_empty() && m.retail > 0, "{}", m.page);
        }
    }

    async fn counts(pool: &PgPool) -> Vec<i64> {
        let mut out = Vec::new();
        for table in [
            "products",
            "skus",
            "sku_uoms",
            "brands",
            "product_profiles",
            "supplier_items",
            "purchase_orders",
            "goods_receipts",
            "transfers",
            "inventory_postings",
            "price_changes",
            "sku_prices",
            "audit_events",
        ] {
            out.push(
                sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                    .fetch_one(pool)
                    .await
                    .expect(table),
            );
        }
        out
    }

    #[sqlx::test(migrations = "../../migrations")]
    async fn uat_seed_stocks_and_prices_every_medicine_once(pool: PgPool) {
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
        crate::uat_users::run(&store, &pool, &org, &operator)
            .await
            .expect("uat users");
        let report = run(&store, &org).await.expect("first run");
        assert_eq!(
            (report.medicines, report.released, report.quarantined),
            (50, 45, 5)
        );
        assert_eq!(report.prices_set, 100);
        let names: Vec<String> = sqlx::query_scalar(
            "SELECT name FROM organizations
             UNION ALL (SELECT code || ' ' || name FROM branches ORDER BY code)
             UNION ALL SELECT name FROM customers WHERE name ~ '\\((dev|demo)\\)'
             UNION ALL SELECT name FROM customer_contacts WHERE name ~ '\\((dev|demo)\\)'
             UNION ALL SELECT name FROM delivery_routes WHERE name ~ '\\(dev\\)'",
        )
        .fetch_all(&pool)
        .await
        .expect("names");
        assert_eq!(
            names,
            [
                "Medina Remedies",
                "BOMET Bomet",
                "BR-A Mombasa",
                "BR-B Kisumu",
                "GARISSA Garissa",
                "KERICHO Kericho",
                "MAIN Nairobi",
                "MALINDI Malindi",
                "MIGORI Migori",
                "NAKURU Nakuru",
                "NANDI Nandi",
                "NAROK Narok"
            ],
            "the company, the branches, and no sample marks left"
        );
        let first = counts(&pool).await;
        let again = run(&store, &org).await.expect("second run");
        assert_eq!(again.prices_set, 0);
        assert_eq!(counts(&pool).await, first, "a second run changes nothing");
    }
}
