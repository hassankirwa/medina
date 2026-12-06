//! Mock products module (phase 1) for mock mode and tests: the catalogue list
//! with stock, the overview cards, categories, product profiles, stock by
//! branch, reorder rules, movements and batches. Synthetic data only. Stock is
//! held as batches per branch and location, and every figure is derived from
//! them the way the API derives it (usable = available and not expired; worst
//! status wins). Expiry dates are relative to today so the windows stay real.
//! Pricing reads: weighted-average cost per SKU, prices per level and unit with
//! effective dates, and the pricing settings in force; cost, margin and value at
//! cost only for `pricing.manage`/`pricing.approve` (BD-43).

import { delay, http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import type { CatalogueRecord } from "../features/products/api";
import {
  marginPercent,
  markupPercent,
  roundDecimal,
  sumDecimals,
  timesQuantity,
  toMicro,
} from "../features/products/priceMath";
import { catalogueRecords } from "./catalogue";
import { branches as BRANCHES, personas } from "./personas";

type Rec = CatalogueRecord;
type Product = Extract<Rec, { entity: "product" }>;
type Sku = Extract<Rec, { entity: "sku" }>;
type Status = Rec["status"];

const T0 = "2026-11-20T08:00:00Z";
const STEWARD = "00000000-0000-4000-8000-0000000000a6";
const STEWARD2 = "00000000-0000-4000-8000-0000000000a7";
const WAREHOUSE = "00000000-0000-4000-8000-0000000000a4";

const BRANCH_LIST = [BRANCHES.main, BRANCHES.mombasa, BRANCHES.kisumu];

let seq = 0;
const id = () => `20000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;

function today(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}
function addDays(date: string, n: number): string {
  const d = new Date(`${date}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}
function daysLeft(expires: string): number {
  return Math.round(
    (Date.parse(`${expires}T00:00:00Z`) - Date.parse(`${today()}T00:00:00Z`)) / 86_400_000,
  );
}

function review(status: Status) {
  return {
    status,
    version: 3,
    created_by: STEWARD,
    created_at: T0,
    updated_by: STEWARD,
    updated_at: T0,
    submitted_by: STEWARD,
    submitted_at: T0,
    approved_by: STEWARD2,
    approved_at: T0,
  };
}

interface Lot {
  batch_id: string;
  lot: string;
  sku_id: string;
  branch_id: string;
  location_id: string;
  location_code: string;
  location_name: string;
  expires_on: string;
  precision: "day" | "month";
  manufactured_on: string | null;
  received_at: string | null;
  available: number;
  quarantine: number;
  damaged: number;
  expired: number;
}

interface Store {
  categories: Map<string, { id: string; name: string; created_at: string }>;
  profiles: Map<string, Omit<Schemas["ProductProfileDto"], "updated_by_you">>;
  lots: Lot[];
  rules: Map<string, Schemas["ReorderRuleDto"]>;
  movements: Array<Schemas["MovementDto"] & { sku_id: string }>;
  keys: Map<string, { status: number; body: unknown }>;
  costs: Map<string, CostRec>;
  prices: PriceRec[];
  settings: Schemas["PricingProposalDto"] | null;
}

/** A SKU's weighted-average cost (per base unit, 6 places) and its latest receipt. */
interface CostRec {
  average: string;
  last: string;
  grn: number;
  grnId: string;
  receivedOn: string;
  version: number;
}

type PriceRec = Omit<Schemas["SkuPriceDto"], "figures"> & { sku_id: string };

const FINANCE = "00000000-0000-4000-8000-0000000000ab";
const DIRECTOR = "00000000-0000-4000-8000-0000000000a2";

const LOC: Record<string, { id: string; code: string; name: string }> = {
  [BRANCHES.main.id]: {
    id: "30000000-0000-4000-8000-000000000001",
    code: "MAIN.WH",
    name: "Main warehouse",
  },
  [BRANCHES.mombasa.id]: {
    id: "30000000-0000-4000-8000-000000000002",
    code: "MSA.SHOP",
    name: "Mombasa shop floor",
  },
  [BRANCHES.kisumu.id]: {
    id: "30000000-0000-4000-8000-000000000003",
    code: "KSM.SHOP",
    name: "Kisumu shop floor",
  },
};
const QA_LOC = {
  id: "30000000-0000-4000-8000-000000000004",
  code: "MAIN.QA",
  name: "Quarantine cage",
};

let db: Store = seed();

export function resetProductsModule(): void {
  db = seed();
}

function seed(): Store {
  seq = 0;
  const records = catalogueRecords();
  const add = <T extends Rec>(r: T) => (records.set(r.id, r), r);
  const all = [...records.values()];
  const amox = all.find(
    (r): r is Product => r.entity === "product" && r.display_label.startsWith("Amoxicillin"),
  );
  const amoxSku = all.find((r): r is Sku => r.entity === "sku" && r.product_id === amox?.id);
  const para = all.find((r) => r.entity === "ingredient" && r.name === "Paracetamol (synthetic)");
  const mfr = all.find((r) => r.entity === "manufacturer");

  const categories = new Map<string, { id: string; name: string; created_at: string }>();
  const cat = (name: string) => {
    const c = { id: id(), name, created_at: T0 };
    categories.set(c.id, c);
    return c;
  };
  const analgesics = cat("Analgesics (synthetic)");
  const antibiotics = cat("Antibiotics (synthetic)");
  const antiInfectives = cat("Anti-infectives (synthetic)");
  const respiratory = cat("Respiratory (synthetic)");
  const rehydration = cat("Rehydration (synthetic)");

  // A medicine: ingredient (when new), formulation, product, SKU, and units.
  const medicine = (o: {
    ingredient: string;
    ingredientId?: string;
    amount: string;
    unit: string;
    form: Extract<Rec, { entity: "formulation" }>["dosage_form"];
    route: Extract<Rec, { entity: "formulation" }>["route"];
    status?: Status;
    atc: string;
    stockCode: string;
    baseUnit: string;
    presentation: string;
    units: Array<[string, number]>;
  }) => {
    // New ingredients stay out of the ingredient list, so catalogue counts other mocks and
    // tests rely on are unchanged; the formulation carries the name.
    const ingId = o.ingredientId ?? id();
    const label = `${o.ingredient} ${o.amount} ${o.unit} ${o.form}`;
    const f = add({
      entity: "formulation",
      id: id(),
      ingredients: [
        {
          ingredient_id: ingId,
          ingredient_name: o.ingredient,
          strength: { amount: o.amount, unit: o.unit },
        },
      ],
      dosage_form: o.form,
      route: o.route,
      release_type: "immediate",
      display_label: label,
      ...review("approved"),
    } as Rec);
    const p = add({
      entity: "product",
      id: id(),
      kind: "medicine",
      formulation_id: f.id,
      manufacturer_id: mfr?.id ?? null,
      manufacturer_verified: true,
      brand_id: null,
      device_attributes: null,
      name: null,
      original_label: null,
      atc_code: o.atc,
      display_label: label,
      ...review(o.status ?? "approved"),
    } as Rec) as Product;
    const s = add({
      entity: "sku",
      id: id(),
      product_id: p.id,
      stock_code: o.stockCode,
      base_unit: o.baseUnit,
      presentation: o.presentation,
      contents: null,
      display_label: `${label}, ${o.presentation}`,
      ...review(o.status ?? "approved"),
    } as Rec) as Sku;
    for (const [unit, n] of o.units)
      add({
        entity: "sku_uom",
        id: id(),
        sku_id: s.id,
        unit_code: unit,
        conversion_version: 1,
        numerator: n,
        denominator: 1,
        can_sell: true,
        can_purchase: unit === o.units[0]?.[0],
        order_multiple: 1,
        ...review("approved"),
      } as Rec);
    return { p, s };
  };

  const paracetamol = medicine({
    ingredient: "Paracetamol (synthetic)",
    ingredientId: para?.id,
    amount: "500",
    unit: "mg",
    form: "tablet",
    route: "oral",
    atc: "N02BE01",
    stockCode: "SKU-000101",
    baseUnit: "tablet",
    presentation: "box of 100",
    units: [
      ["box", 100],
      ["strip", 10],
    ],
  });
  const metro = medicine({
    ingredient: "Metronidazole (synthetic)",
    amount: "400",
    unit: "mg",
    form: "tablet",
    route: "oral",
    atc: "P01AB01",
    stockCode: "SKU-000102",
    baseUnit: "tablet",
    presentation: "box of 100",
    units: [["box", 100]],
  });
  const salbu = medicine({
    ingredient: "Salbutamol (synthetic)",
    amount: "100",
    unit: "mcg",
    form: "inhaler",
    route: "inhalation",
    atc: "R03AC02",
    stockCode: "SKU-000103",
    baseUnit: "inhaler",
    presentation: "single inhaler",
    units: [],
  });
  const chloro = medicine({
    ingredient: "Chloroquine (synthetic)",
    amount: "250",
    unit: "mg",
    form: "tablet",
    route: "oral",
    status: "inactive",
    atc: "P01BA01",
    stockCode: "SKU-000104",
    baseUnit: "tablet",
    presentation: "box of 100",
    units: [["box", 100]],
  });
  // Approved, but no SKU yet.
  const ors = add({
    entity: "product",
    id: id(),
    kind: "other",
    formulation_id: null,
    manufacturer_id: mfr?.id ?? null,
    manufacturer_verified: true,
    brand_id: null,
    device_attributes: null,
    name: "Oral rehydration salts (synthetic) sachet",
    original_label: null,
    atc_code: null,
    display_label: "Oral rehydration salts (synthetic) sachet",
    ...review("approved"),
  } as Rec);

  const profiles = new Map<string, Omit<Schemas["ProductProfileDto"], "updated_by_you">>();
  const profile = (
    p: { id: string } | undefined,
    category: { id: string; name: string },
    schedule: "otc" | "rx",
    extra: { ppb?: string; storage?: string; cold?: boolean } = {},
  ) => {
    if (!p) return;
    profiles.set(p.id, {
      product_id: p.id,
      category: { id: category.id, name: category.name },
      schedule,
      ppb_registration_number: extra.ppb ?? null,
      storage_instructions: extra.storage ?? "Store below 25°C in a dry place",
      cold_chain: extra.cold ?? false,
      version: 1,
      updated_by: STEWARD,
      updated_at: T0,
    });
  };
  profile(amox, antibiotics, "rx", { ppb: "SYN-PPB-0001" });
  profile(paracetamol.p, analgesics, "otc", { ppb: "SYN-PPB-0002" });
  profile(metro.p, antiInfectives, "rx");
  profile(salbu.p, respiratory, "rx", { storage: "Store below 30°C; do not puncture" });
  profile(chloro.p, antiInfectives, "rx");
  profile(ors, rehydration, "otc");

  const t = today();
  const lots: Lot[] = [];
  const lot = (
    sku: Sku | undefined,
    branch: { id: string },
    lotNo: string,
    expires: string,
    q: Partial<Pick<Lot, "available" | "quarantine" | "damaged" | "expired">>,
    o: { precision?: "day" | "month"; qa?: boolean; received?: string | null } = {},
  ) => {
    if (!sku) return;
    const loc = o.qa ? QA_LOC : LOC[branch.id]!;
    lots.push({
      batch_id: id(),
      lot: lotNo,
      sku_id: sku.id,
      branch_id: branch.id,
      location_id: loc.id,
      location_code: loc.code,
      location_name: loc.name,
      expires_on: expires,
      precision: o.precision ?? "day",
      manufactured_on: null,
      received_at: o.received === undefined ? T0 : o.received,
      available: q.available ?? 0,
      quarantine: q.quarantine ?? 0,
      damaged: q.damaged ?? 0,
      expired: q.expired ?? 0,
    });
  };
  // Same figures the older balances and search mocks show for amoxicillin at Nairobi HQ.
  lot(
    amoxSku,
    BRANCHES.main,
    "SYN-LOT-1",
    "2028-03-01",
    { available: 1200 },
    { precision: "month" },
  );
  lot(amoxSku, BRANCHES.main, "SYN-LOT-2", "2028-06-15", { quarantine: 100 }, { qa: true });
  lot(paracetamol.s, BRANCHES.main, "SYN-PA-2406", addDays(t, 75), { available: 900 });
  lot(paracetamol.s, BRANCHES.main, "SYN-PA-2411", addDays(t, 420), {
    available: 1500,
    damaged: 20,
  });
  lot(
    paracetamol.s,
    BRANCHES.mombasa,
    "SYN-PA-2406",
    addDays(t, 75),
    { available: 150 },
    { received: "2026-11-25T09:00:00Z" },
  );
  lot(metro.s, BRANCHES.main, "SYN-MT-2310", addDays(t, -12), { available: 30 });
  lot(salbu.s, BRANCHES.main, "SYN-SB-2501", addDays(t, 20), { available: 40 });
  lot(salbu.s, BRANCHES.kisumu, "SYN-SB-2502", addDays(t, 300), { available: 12 });

  const rules = new Map<string, Schemas["ReorderRuleDto"]>();
  const rule = (sku: Sku | undefined, branch: { id: string }, reorderAt: number, max: number) => {
    if (!sku) return;
    rules.set(`${sku.id}:${branch.id}`, {
      sku_id: sku.id,
      branch_id: branch.id,
      reorder_at: reorderAt,
      max,
      version: 1,
      updated_by: STEWARD,
      updated_at: T0,
    });
  };
  rule(paracetamol.s, BRANCHES.main, 800, 4000);
  rule(paracetamol.s, BRANCHES.mombasa, 200, 600);
  rule(amoxSku, BRANCHES.main, 300, 2000);

  // A receipt for each lot, then a damage adjustment on paracetamol.
  const movements: Store["movements"] = [];
  let siteSeq = 100;
  for (const l of lots) {
    const branch = BRANCH_LIST.find((b) => b.id === l.branch_id)!;
    const qty = l.available + l.quarantine + l.damaged + l.expired;
    movements.push({
      sku_id: l.sku_id,
      posting_id: id(),
      branch_id: branch.id,
      branch_code: branch.code,
      site_seq: ++siteSeq,
      kind: "receipt",
      source_type: "goods_receipt",
      source_id: id(),
      reason: null,
      reverses_posting_id: null,
      net_quantity: qty,
      posted_by: WAREHOUSE,
      posted_by_name: "Peter Mwangi",
      posted_at: l.received_at ?? T0,
      lines: [
        {
          location_id: l.location_id,
          location_code: l.location_code,
          batch_id: l.batch_id,
          lot_number: l.lot,
          expires_on: l.expires_on,
          bucket: l.quarantine > 0 ? "quarantine" : "available",
          quantity: qty,
        },
      ],
    });
  }
  const dmg = lots.find((l) => l.damaged > 0);
  if (dmg) {
    const branch = BRANCH_LIST.find((b) => b.id === dmg.branch_id)!;
    const line = {
      location_id: dmg.location_id,
      location_code: dmg.location_code,
      batch_id: dmg.batch_id,
      lot_number: dmg.lot,
      expires_on: dmg.expires_on,
    };
    movements.push({
      sku_id: dmg.sku_id,
      posting_id: id(),
      branch_id: branch.id,
      branch_code: branch.code,
      site_seq: siteSeq + 1,
      kind: "bucket_move",
      source_type: "stock_adjustment",
      source_id: id(),
      reason: "damaged in handling",
      reverses_posting_id: null,
      net_quantity: 0,
      posted_by: WAREHOUSE,
      posted_by_name: "Peter Mwangi",
      posted_at: "2026-11-28T14:05:00Z",
      lines: [
        { ...line, bucket: "available", quantity: -dmg.damaged },
        { ...line, bucket: "damaged", quantity: dmg.damaged },
      ],
    });
  }
  movements.sort((a, b) => b.posted_at.localeCompare(a.posted_at));

  // Costs: salbutamol was received before costing, so it has stock but no cost.
  const costs = new Map<string, CostRec>();
  let grn = 200;
  const cost = (sku: Sku | undefined, average: string, last: string, receivedOn: string) => {
    if (!sku) return;
    costs.set(sku.id, { average, last, grn: ++grn, grnId: id(), receivedOn, version: 3 });
  };
  cost(amoxSku, "6.100000", "6.050000", "2026-11-12");
  cost(paracetamol.s, "2.480000", "2.500000", "2026-11-21");
  cost(metro.s, "3.300000", "3.300000", "2026-10-30");

  // Prices: a superseded wholesale price, the ones in force, and one scheduled.
  const prices: PriceRec[] = [];
  let pcr = 0;
  const price = (
    sku: Sku | undefined,
    level: "wholesale" | "retail",
    unit: string,
    baseQuantity: number,
    amount: string,
    from: string,
  ) => {
    if (!sku) return;
    prices.push({
      id: id(),
      sku_id: sku.id,
      level,
      unit_code: unit,
      base_quantity: baseQuantity,
      price: amount,
      effective_from: from,
      price_change_id: id(),
      price_change_number: ++pcr,
      approved_by: DIRECTOR,
      approved_by_name: "Grace Wanjiku",
      approved_at: `${from}T07:00:00Z`,
    });
  };
  price(paracetamol.s, "wholesale", "box", 100, "300.00", "2026-06-01");
  price(paracetamol.s, "wholesale", "box", 100, "320.00", "2026-10-01");
  price(paracetamol.s, "retail", "box", 100, "380.00", "2026-10-01");
  price(paracetamol.s, "retail", "strip", 10, "40.00", "2026-10-01");
  price(paracetamol.s, "wholesale", "box", 100, "330.00", addDays(t, 14));
  price(amoxSku, "wholesale", "pack", 100, "760.00", "2026-10-01");
  price(amoxSku, "retail", "pack", 100, "850.00", "2026-10-01");
  price(metro.s, "wholesale", "box", 100, "360.00", "2026-09-15");
  price(salbu.s, "wholesale", "inhaler", 1, "640.00", "2026-09-15");

  const settings: Schemas["PricingProposalDto"] = {
    id: id(),
    number: 1,
    status: "approved",
    value: {
      markup_basis: "markup",
      min_markup_main_to_branch: "2",
      min_markup_branch_selling: "10",
      margin_flag_below: "15",
      rounding: "half_up_whole_shilling",
    },
    comment: "Working defaults from BD-04 (synthetic).",
    version: 2,
    created_by: FINANCE,
    created_by_name: "Joyce Otieno",
    created_at: T0,
    updated_by: FINANCE,
    updated_by_name: "Joyce Otieno",
    updated_at: T0,
    submitted_by: FINANCE,
    submitted_by_name: "Joyce Otieno",
    submitted_at: T0,
    decided_by: DIRECTOR,
    decided_by_name: "Grace Wanjiku",
    decided_at: T0,
    decision_comment: null,
    effective_from: "2026-11-20",
    replaces_id: null,
  };

  return {
    categories,
    profiles,
    lots,
    rules,
    movements,
    keys: new Map(),
    costs,
    prices,
    settings,
  };
}

// ------------------------------------------------------------------ helpers

function err(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: `mock-${Math.random().toString(16).slice(2, 10)}`,
      details: { fields },
    },
    { status },
  );
}

function who(request: Request): Me | null {
  const pid = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === pid);
  return p && !("error" in p.me) ? p.me : null;
}

function orgPerms(me: Me): Set<string> {
  const s = new Set(me.organization_permissions);
  for (const b of me.branches) for (const p of b.permissions) s.add(p);
  return s;
}

/** Branches where the user holds `perm` (organization-wide permissions cover them all). */
function branchesWith(me: Me, perm: string): string[] {
  const all = me.organization_permissions.includes(perm);
  return me.branches.filter((b) => all || b.permissions.includes(perm)).map((b) => b.branch.id);
}

function records() {
  return [...catalogueRecords().values()];
}

function approvedSkus(productId: string): Sku[] {
  return records().filter(
    (r): r is Sku => r.entity === "sku" && r.product_id === productId && r.status === "approved",
  );
}

function quantities(lots: Lot[]): Schemas["BucketQuantitiesDto"] {
  const q = { available: 0, quarantine: 0, damaged: 0, expired: 0, on_hand: 0, usable: 0 };
  for (const l of lots) {
    q.available += l.available;
    q.quarantine += l.quarantine;
    q.damaged += l.damaged;
    q.expired += l.expired;
    q.on_hand += l.available + l.quarantine + l.damaged + l.expired;
    if (daysLeft(l.expires_on) > 0) q.usable += l.available;
  }
  return q;
}

function branchStatus(usable: number, rule: Schemas["ReorderRuleDto"] | undefined) {
  if (usable === 0) return "out_of_stock" as const;
  if (rule && usable <= rule.reorder_at) return "below_reorder" as const;
  return "in_stock" as const;
}

/** As the API: nothing sellable → out; any branch with a rule at or below → low. */
function skuStatus(skuId: string, stockBranches: string[]) {
  const lots = db.lots.filter((l) => l.sku_id === skuId && stockBranches.includes(l.branch_id));
  const q = quantities(lots);
  const below = stockBranches.some((b) => {
    const r = db.rules.get(`${skuId}:${b}`);
    return r && quantities(lots.filter((l) => l.branch_id === b)).usable <= r.reorder_at;
  });
  const status = q.usable === 0 ? "out_of_stock" : below ? "below_reorder" : "in_stock";
  return { q, below, status: status as Schemas["StockStatusDto"] };
}

function formulationOf(p: Product) {
  const f = p.formulation_id ? catalogueRecords().get(p.formulation_id) : null;
  return f && f.entity === "formulation" ? f : null;
}

function listItem(
  p: Product,
  stockBranches: string[] | null,
  batchBranches: string[],
  me: Me,
): Schemas["ProductListItemDto"] {
  const f = formulationOf(p);
  const m = p.manufacturer_id ? catalogueRecords().get(p.manufacturer_id) : null;
  const b = p.brand_id ? catalogueRecords().get(p.brand_id) : null;
  const pr = db.profiles.get(p.id);
  const skus = approvedSkus(p.id);
  const per = skus.map((s) => ({ s, st: stockBranches ? skuStatus(s.id, stockBranches) : null }));
  const usable = per.reduce((n, x) => n + (x.st?.q.usable ?? 0), 0);
  const onHand = per.reduce((n, x) => n + (x.st?.q.on_hand ?? 0), 0);
  const stockStatus: Schemas["ProductStockStatusDto"] | null = !stockBranches
    ? null
    : skus.length === 0
      ? "no_sku"
      : usable === 0
        ? "out_of_stock"
        : per.some((x) => x.st?.below)
          ? "below_reorder"
          : "in_stock";
  const sellable = db.lots
    .filter(
      (l) =>
        skus.some((s) => s.id === l.sku_id) &&
        batchBranches.includes(l.branch_id) &&
        l.available > 0 &&
        daysLeft(l.expires_on) > 0,
    )
    .map((l) => l.expires_on)
    .sort();
  return {
    id: p.id,
    kind: p.kind,
    status: p.status,
    display_label: p.display_label,
    original_label: p.original_label ?? null,
    atc_code: p.atc_code ?? null,
    manufacturer_name: m && m.entity === "manufacturer" ? m.name : null,
    brand_name: b && b.entity === "brand" ? b.name : null,
    generic_names: f ? f.ingredients.map((i) => i.ingredient_name).sort() : [],
    dosage_form: f?.dosage_form,
    category: pr?.category ?? null,
    schedule: pr?.schedule ?? null,
    cold_chain: pr?.cold_chain ?? false,
    skus: per.map(({ s, st }) => ({
      id: s.id,
      stock_code: s.stock_code,
      display_label: s.display_label,
      base_unit: s.base_unit,
      presentation: s.presentation,
      usable: st ? st.q.usable : null,
      on_hand: st ? st.q.on_hand : null,
      stock_status: st ? st.status : null,
      average_cost: readsCost(me) ? (db.costs.get(s.id)?.average ?? null) : null,
      wholesale: wholesaleOf(s.id, me),
    })),
    wholesale: skus.map((k) => wholesaleOf(k.id, me)).find(Boolean) ?? null,
    usable: stockBranches ? usable : null,
    on_hand: stockBranches ? onHand : null,
    stock_status: stockStatus,
    nearest_expiry: batchBranches.length ? (sellable[0] ?? null) : null,
  };
}

function scope(me: Me, branchId: string | null) {
  let stock = branchesWith(me, "inventory.stock.read");
  let batch = branchesWith(me, "inventory.batch.read").filter((b) => stock.includes(b));
  if (branchId) {
    if (!me.branches.some((b) => b.branch.id === branchId)) return null;
    stock = stock.filter((b) => b === branchId);
    batch = batch.filter((b) => b === branchId);
  }
  return { stock, batch };
}

/** Replay an Idempotency-Key, or remember the answer for it. */
function idempotent(key: string | null, run: () => { status: number; body: unknown }) {
  if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
  const prior = db.keys.get(key);
  const res = prior ?? run();
  if (!prior && res.status < 500) db.keys.set(key, res);
  return res.status === 204
    ? new HttpResponse(null, { status: 204 })
    : HttpResponse.json(res.body as object, { status: res.status });
}

function errBody(
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
) {
  return { code, message, request_id: "mock-idem", details: { fields } };
}

// ---------------------------------------------------------------- pricing

/** Cost, margin and value at cost: `pricing.manage` or `pricing.approve` (BD-43). */
function readsCost(me: Me): boolean {
  const org = me.organization_permissions;
  return org.includes("pricing.manage") || org.includes("pricing.approve");
}

/** Selling prices: cost readers, or `pricing.quote` anywhere. */
function readsPrices(me: Me): boolean {
  return readsCost(me) || orgPerms(me).has("pricing.quote");
}

/** The sale units of a SKU: its base unit and every approved unit it is sold in. */
function saleUnits(sku: Sku, average: string | null): Schemas["SaleUnitDto"][] {
  const uoms = records().filter(
    (r): r is Extract<Rec, { entity: "sku_uom" }> =>
      r.entity === "sku_uom" && r.sku_id === sku.id && r.status === "approved" && r.can_sell,
  );
  const units = [
    { unit_code: sku.base_unit, unit_name: sku.base_unit, base_quantity: 1 },
    ...uoms
      .filter((u) => u.unit_code !== sku.base_unit && u.numerator % u.denominator === 0)
      .map((u) => ({
        unit_code: u.unit_code,
        unit_name: u.unit_code,
        base_quantity: u.numerator / u.denominator,
      })),
  ];
  return units
    .sort((a, b) => a.base_quantity - b.base_quantity)
    .map((u) => ({ ...u, unit_cost: average ? timesQuantity(average, u.base_quantity) : null }));
}

/** Prices in force on `day` (latest start per level and unit) and those starting later. */
function pricesOn(skuId: string, day: string) {
  const mine = db.prices.filter((p) => p.sku_id === skuId);
  const now = new Map<string, PriceRec>();
  for (const p of mine) {
    if (p.effective_from > day) continue;
    const k = `${p.level}:${p.unit_code}`;
    const cur = now.get(k);
    if (!cur || cur.effective_from < p.effective_from) now.set(k, p);
  }
  const later = mine
    .filter((p) => p.effective_from > day)
    .sort((a, b) => a.effective_from.localeCompare(b.effective_from));
  return { now: [...now.values()], later };
}

/** cost × (1 + markup %), rounded up to the cent. */
function minimumPrice(unitCost: string, minMarkup: string): string | null {
  const c = toMicro(unitCost);
  const m = toMicro(minMarkup);
  if (c == null || m == null) return null;
  const raw = (c * (100_000_000n + m)) / 100_000_000n; // millionths
  const cents = (raw + 9_999n) / 10_000n;
  const whole = cents / 100n;
  return `${whole}.${String(cents % 100n).padStart(2, "0")}`;
}

function figures(p: PriceRec, average: string | null): Schemas["PriceFiguresDto"] {
  const unitCost = average ? timesQuantity(average, p.base_quantity) : null;
  const s = db.settings?.value ?? null;
  const margin = unitCost ? marginPercent(p.price, unitCost) : null;
  const minimum = unitCost && s ? minimumPrice(unitCost, s.min_markup_branch_selling) : null;
  return {
    unit_cost: unitCost,
    markup_percent: unitCost ? markupPercent(p.price, unitCost) : null,
    margin_percent: margin,
    minimum_price: minimum,
    below_minimum: minimum ? (toMicro(p.price) ?? 0n) < (toMicro(minimum) ?? 0n) : null,
    margin_flagged:
      margin && s ? (toMicro(margin) ?? 0n) < (toMicro(s.margin_flag_below) ?? 0n) : null,
  };
}

function priceDto(p: PriceRec, average: string | null | undefined): Schemas["SkuPriceDto"] {
  const dto: Schemas["SkuPriceDto"] & { sku_id?: string } = {
    ...p,
    figures: average === undefined ? null : figures(p, average),
  };
  delete dto.sku_id;
  return dto;
}

function costDto(skuId: string): Schemas["SkuCostDto"] {
  const c = db.costs.get(skuId);
  const onHand = quantities(db.lots.filter((l) => l.sku_id === skuId)).on_hand;
  return {
    sku_id: skuId,
    average_cost: c?.average ?? null,
    average_cost_display: c ? roundDecimal(c.average, 2) : null,
    last_receipt_cost: c?.last ?? null,
    last_goods_receipt_id: c?.grnId ?? null,
    last_goods_receipt_number: c?.grn ?? null,
    last_received_on: c?.receivedOn ?? null,
    on_hand: onHand,
    stock_value: c ? roundDecimal(timesQuantity(c.average, onHand), 2) : null,
    updated_at: c ? T0 : null,
    version: c?.version ?? 0,
  };
}

/** The wholesale price of the smallest priced sale unit, with its margin for cost readers. */
function wholesaleOf(skuId: string, me: Me): Schemas["WholesalePriceDto"] | null {
  if (!readsPrices(me)) return null;
  const w = pricesOn(skuId, today())
    .now.filter((p) => p.level === "wholesale")
    .sort((a, b) => a.base_quantity - b.base_quantity)[0];
  if (!w) return null;
  const avg = readsCost(me) ? (db.costs.get(skuId)?.average ?? null) : null;
  const unitCost = avg ? roundDecimal(timesQuantity(avg, w.base_quantity), 2) : null;
  return {
    sku_id: skuId,
    unit_code: w.unit_code,
    base_quantity: w.base_quantity,
    price: w.price,
    effective_from: w.effective_from,
    unit_cost: unitCost,
    margin_percent: avg ? marginPercent(w.price, timesQuantity(avg, w.base_quantity)) : null,
  };
}

function lotValue(l: Lot): string | null {
  const c = db.costs.get(l.sku_id);
  if (!c) return null;
  const q = l.available + l.quarantine + l.damaged + l.expired;
  return roundDecimal(timesQuantity(c.average, q), 2);
}

function stockValue(stockBranches: string[], batchBranches: string[]) {
  const held = db.lots.filter((l) => stockBranches.includes(l.branch_id));
  const valued = (pred: (l: Lot) => boolean) =>
    roundDecimal(
      sumDecimals(
        held
          .filter((l) => batchBranches.includes(l.branch_id) && pred(l))
          .map((l) => lotValue(l) ?? "0"),
      ),
      2,
    );
  const withoutCost = new Set(
    held.filter((l) => !db.costs.has(l.sku_id) && quantities([l]).on_hand > 0).map((l) => l.sku_id),
  );
  const batches = batchBranches.length > 0;
  return {
    stock_value: roundDecimal(sumDecimals(held.map((l) => lotValue(l) ?? "0")), 2) ?? "0.00",
    skus_without_cost: withoutCost.size,
    expired_value: batches ? valued((l) => daysLeft(l.expires_on) <= 0) : null,
    expiring_within_30_days_value: batches
      ? valued((l) => daysLeft(l.expires_on) >= 1 && daysLeft(l.expires_on) <= 30)
      : null,
    expiring_in_31_to_90_days_value: batches
      ? valued((l) => daysLeft(l.expires_on) >= 31 && daysLeft(l.expires_on) <= 90)
      : null,
  } satisfies Schemas["StockValueDto"];
}

// ----------------------------------------------------------------- handlers

export const productsModuleHandlers = [
  http.get("*/api/v1/product-categories", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!orgPerms(me).has("catalogue.read") && !orgPerms(me).has("catalogue.draft"))
      return err(403, "FORBIDDEN", "catalogue.read is required");
    const counts = new Map<string, number>();
    for (const [pid, pr] of db.profiles) {
      const p = catalogueRecords().get(pid);
      if (pr.category && p?.status === "approved")
        counts.set(pr.category.id, (counts.get(pr.category.id) ?? 0) + 1);
    }
    const items = [...db.categories.values()]
      .map((c) => ({ ...c, product_count: counts.get(c.id) ?? 0 }))
      .sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
    return HttpResponse.json({ items });
  }),

  http.post("*/api/v1/product-categories", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!orgPerms(me).has("catalogue.draft"))
      return err(403, "FORBIDDEN", "catalogue.draft is required");
    const { name } = (await request.json()) as { name?: string };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const n = (name ?? "").trim().replace(/\s+/g, " ");
      if (n.length < 1 || n.length > 100)
        return {
          status: 422,
          body: errBody("VALIDATION_FAILED", "request validation failed", [
            { field: "name", message: "1-100 characters" },
          ]),
        };
      if ([...db.categories.values()].some((c) => c.name.toLowerCase() === n.toLowerCase()))
        return { status: 409, body: errBody("DUPLICATE_NAME", "a category with that name exists") };
      const c = { id: id(), name: n, created_at: new Date().toISOString() };
      db.categories.set(c.id, c);
      return { status: 201, body: { ...c, product_count: 0 } };
    });
  }),

  http.get("*/api/v1/products/overview", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const s = scope(me, new URL(request.url).searchParams.get("branch_id"));
    if (!s) return err(404, "NOT_FOUND", "no such branch");
    const products = records().filter((r): r is Product => r.entity === "product");
    const approved = products.filter((p) => p.status === "approved");
    const items = approved.map((p) => listItem(p, s.stock, s.batch, me));
    const batchesWithStock = db.lots.filter((l) => s.stock.includes(l.branch_id));
    const distinct = (pred: (l: Lot) => boolean) =>
      new Set(batchesWithStock.filter(pred).map((l) => l.batch_id)).size;
    const cats = new Set(approved.map((p) => db.profiles.get(p.id)?.category?.id).filter(Boolean));
    return HttpResponse.json({
      active_products: approved.length,
      inactive_products: products.filter((p) => p.status === "inactive").length,
      prescription_products: approved.filter((p) => db.profiles.get(p.id)?.schedule === "rx")
        .length,
      categories_in_use: cats.size,
      stock_branch_ids: s.stock,
      stock:
        s.stock.length === 0
          ? null
          : {
              below_reorder: items.filter((i) => i.stock_status === "below_reorder").length,
              out_of_stock: items.filter((i) => i.stock_status === "out_of_stock").length,
              without_sku: items.filter((i) => i.stock_status === "no_sku").length,
              expired_batches: distinct((l) => daysLeft(l.expires_on) <= 0),
              expiring_within_30_days: distinct((l) => {
                const d = daysLeft(l.expires_on);
                return d >= 1 && d <= 30;
              }),
              expiring_in_31_to_90_days: distinct((l) => {
                const d = daysLeft(l.expires_on);
                return d >= 31 && d <= 90;
              }),
              quarantine_batches: distinct((l) => l.quarantine > 0),
              value: readsCost(me) ? stockValue(s.stock, s.batch) : null,
            },
    } satisfies Schemas["ProductsOverviewDto"]);
  }),

  http.get("*/api/v1/products", async ({ request }) => {
    await delay(100);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const url = new URL(request.url);
    const sp = url.searchParams;
    const perms = orgPerms(me);
    const s = scope(me, sp.get("branch_id"));
    if (!s) return err(404, "NOT_FOUND", "no such branch");
    if (sp.get("stock_status") && s.stock.length === 0)
      return err(403, "FORBIDDEN", "inventory.stock.read is required for a stock filter");
    if (sp.get("expiring") === "true" && s.batch.length === 0)
      return err(403, "FORBIDDEN", "inventory.batch.read is required for the expiry filter");
    const status = sp.get("status") ?? "approved";
    const steward = perms.has("catalogue.draft") || perms.has("catalogue.approve");
    const q = sp.get("q")?.trim().toLowerCase();
    const norm = (t: string) =>
      ` ${t
        .toLowerCase()
        .replace(/[^\p{L}\p{N}-]+/gu, " ")
        .trim()}`;
    let items = records()
      .filter((r): r is Product => r.entity === "product" && r.status === status)
      .filter(() => steward || status === "approved")
      .map((p) => listItem(p, s.stock.length ? s.stock : null, s.batch, me));
    if (q)
      items = items.filter((i) =>
        norm(
          [
            i.display_label,
            i.original_label,
            i.brand_name,
            ...i.generic_names,
            ...i.skus.map((k) => k.stock_code),
          ]
            .filter(Boolean)
            .join(" "),
        ).includes(` ${q}`),
      );
    const cat = sp.get("category_id");
    if (cat) items = items.filter((i) => i.category?.id === cat);
    const sched = sp.get("schedule");
    if (sched) items = items.filter((i) => i.schedule === sched);
    const ss = sp.get("stock_status");
    if (ss) items = items.filter((i) => i.stock_status === ss);
    if (sp.get("expiring") === "true")
      items = items.filter((i) => i.nearest_expiry && daysLeft(i.nearest_expiry) <= 90);
    items.sort((a, b) => a.display_label.localeCompare(b.display_label));
    const limit = Math.min(200, Math.max(1, Number(sp.get("limit") ?? 50)));
    const after = sp.get("after");
    const start = after ? items.findIndex((i) => i.id === after) + 1 : 0;
    const page = items.slice(start, start + limit);
    return HttpResponse.json({
      items: page,
      total: items.length,
      next_cursor: start + limit < items.length ? (page[page.length - 1]?.id ?? null) : null,
      stock_branch_ids: s.stock,
    } satisfies Schemas["ProductListPage"]);
  }),

  http.get("*/api/v1/products/:productId/profile", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const p = catalogueRecords().get(String(params.productId));
    const perms = orgPerms(me);
    const steward = perms.has("catalogue.draft") || perms.has("catalogue.approve");
    if (!p || p.entity !== "product" || (!steward && p.status !== "approved"))
      return err(404, "NOT_FOUND", "no such product");
    const pr = db.profiles.get(p.id);
    return HttpResponse.json({
      ...(pr ?? {
        product_id: p.id,
        category: null,
        schedule: null,
        ppb_registration_number: null,
        storage_instructions: null,
        cold_chain: false,
        version: 0,
        updated_by: null,
        updated_at: null,
      }),
      updated_by_you: !!pr && pr.updated_by === me.user_id,
    } satisfies Schemas["ProductProfileDto"]);
  }),

  http.put("*/api/v1/products/:productId/profile", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!orgPerms(me).has("catalogue.draft"))
      return err(403, "FORBIDDEN", "catalogue.draft is required");
    const body = (await request.json()) as Schemas["ProductProfileRequest"];
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const p = catalogueRecords().get(String(params.productId));
      if (!p || p.entity !== "product")
        return { status: 404, body: errBody("NOT_FOUND", "no such product") };
      if (p.status !== "draft" && p.status !== "approved")
        return {
          status: 409,
          body: errBody("INVALID_STATE", "the product is in review or inactive"),
        };
      const cur = db.profiles.get(p.id);
      if (body.expected_version !== (cur?.version ?? 0))
        return {
          status: 409,
          body: errBody("VERSION_CONFLICT", "the profile changed since you read it"),
        };
      const category = body.category_id ? db.categories.get(body.category_id) : null;
      if (body.category_id && !category)
        return { status: 404, body: errBody("NOT_FOUND", "no such category") };
      const blank = (v?: string | null) => (v && v.trim() ? v.trim() : null);
      const next = {
        product_id: p.id,
        category: category ? { id: category.id, name: category.name } : null,
        schedule: body.schedule ?? null,
        ppb_registration_number: blank(body.ppb_registration_number),
        storage_instructions: blank(body.storage_instructions),
        cold_chain: body.cold_chain ?? false,
        version: (cur?.version ?? 0) + 1,
        updated_by: me.user_id,
        updated_at: new Date().toISOString(),
      };
      db.profiles.set(p.id, next);
      return { status: 200, body: { ...next, updated_by_you: true } };
    });
  }),

  http.get("*/api/v1/skus/:skuId/stock", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const sku = catalogueRecords().get(String(params.skuId));
    if (!sku || sku.entity !== "sku") return err(404, "NOT_FOUND", "no such SKU");
    const s = scope(me, new URL(request.url).searchParams.get("branch_id"));
    if (!s) return err(404, "NOT_FOUND", "no such branch");
    if (s.stock.length === 0) return err(403, "FORBIDDEN", "inventory.stock.read is required");
    const manage = branchesWith(me, "inventory.rules.manage");
    const rows = BRANCH_LIST.filter((b) => s.stock.includes(b.id)).map((b) => {
      const q = quantities(db.lots.filter((l) => l.sku_id === sku.id && l.branch_id === b.id));
      const rule = db.rules.get(`${sku.id}:${b.id}`);
      return {
        branch_id: b.id,
        branch_code: b.code,
        branch_name: b.name,
        quantities: q,
        reorder_rule: rule ?? null,
        status: branchStatus(q.usable, rule),
        can_manage_rule: manage.includes(b.id),
      };
    });
    return HttpResponse.json({
      sku_id: sku.id,
      branches: rows,
      total: quantities(
        db.lots.filter((l) => l.sku_id === sku.id && s.stock.includes(l.branch_id)),
      ),
    } satisfies Schemas["SkuStockByBranch"]);
  }),

  http.put("*/api/v1/skus/:skuId/reorder-rules/:branchId", async ({ params, request }) => {
    await delay(100);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const body = (await request.json()) as Schemas["ReorderRuleRequest"];
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const skuId = String(params.skuId);
      const branchId = String(params.branchId);
      const sku = catalogueRecords().get(skuId);
      if (!sku || sku.entity !== "sku" || !me.branches.some((b) => b.branch.id === branchId))
        return { status: 404, body: errBody("NOT_FOUND", "no such SKU or branch") };
      if (!branchesWith(me, "inventory.rules.manage").includes(branchId))
        return {
          status: 403,
          body: errBody("FORBIDDEN", "inventory.rules.manage is required at this branch"),
        };
      if (sku.status === "inactive")
        return { status: 409, body: errBody("INVALID_STATE", "the SKU is inactive") };
      const fields = [];
      if (!Number.isInteger(body.reorder_at) || body.reorder_at < 0)
        fields.push({ field: "reorder_at", message: "must be a whole number, 0 or more" });
      if (!Number.isInteger(body.max) || body.max <= body.reorder_at)
        fields.push({ field: "max", message: "must be above the reorder level" });
      if (fields.length)
        return {
          status: 422,
          body: errBody("VALIDATION_FAILED", "request validation failed", fields),
        };
      const k = `${skuId}:${branchId}`;
      const cur = db.rules.get(k);
      if (body.expected_version !== (cur?.version ?? 0))
        return {
          status: 409,
          body: errBody("VERSION_CONFLICT", "the rule changed since you read it"),
        };
      const next = {
        sku_id: skuId,
        branch_id: branchId,
        reorder_at: body.reorder_at,
        max: body.max,
        version: (cur?.version ?? 0) + 1,
        updated_by: me.user_id,
        updated_at: new Date().toISOString(),
      };
      db.rules.set(k, next);
      return { status: 200, body: next };
    });
  }),

  http.delete("*/api/v1/skus/:skuId/reorder-rules/:branchId", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const expected = Number(new URL(request.url).searchParams.get("expected_version"));
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const branchId = String(params.branchId);
      if (!branchesWith(me, "inventory.rules.manage").includes(branchId))
        return {
          status: 403,
          body: errBody("FORBIDDEN", "inventory.rules.manage is required at this branch"),
        };
      const k = `${String(params.skuId)}:${branchId}`;
      const cur = db.rules.get(k);
      if (!cur) return { status: 404, body: errBody("NOT_FOUND", "no rule here") };
      if (cur.version !== expected)
        return {
          status: 409,
          body: errBody("VERSION_CONFLICT", "the rule changed since you read it"),
        };
      db.rules.delete(k);
      return { status: 204, body: null };
    });
  }),

  http.get("*/api/v1/skus/:skuId/movements", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const sp = new URL(request.url).searchParams;
    const s = scope(me, sp.get("branch_id"));
    if (!s) return err(404, "NOT_FOUND", "no such branch");
    if (s.stock.length === 0) return err(403, "FORBIDDEN", "inventory.stock.read is required");
    const all = db.movements.filter(
      (m) => m.sku_id === params.skuId && s.stock.includes(m.branch_id),
    );
    const before = sp.get("before");
    const start = before ? all.findIndex((m) => m.posting_id === before) + 1 : 0;
    const limit = Math.min(200, Math.max(1, Number(sp.get("limit") ?? 50)));
    const page = all.slice(start, start + limit);
    return HttpResponse.json({
      items: page.map(({ sku_id: _sku, ...m }) => ({
        ...m,
        lines: m.lines.map((l) =>
          s.batch.includes(m.branch_id) ? l : { ...l, lot_number: null, expires_on: null },
        ),
      })),
      next_before: start + limit < all.length ? (page[page.length - 1]?.posting_id ?? null) : null,
    } satisfies Schemas["MovementPage"]);
  }),

  http.get("*/api/v1/stock/batches", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const sp = new URL(request.url).searchParams;
    const s = scope(me, sp.get("branch_id"));
    if (!s) return err(404, "NOT_FOUND", "no such branch");
    if (s.batch.length === 0)
      return err(403, "FORBIDDEN", "inventory.stock.read and inventory.batch.read are required");
    const sku = sp.get("sku_id");
    const product = sp.get("product_id");
    const expiry = sp.get("expiry");
    const bucket = (["available", "quarantine", "damaged", "expired"] as const).find(
      (b) => b === sp.get("bucket"),
    );
    let rows = db.lots.filter((l) => s.batch.includes(l.branch_id));
    if (sku) rows = rows.filter((l) => l.sku_id === sku);
    if (product)
      rows = rows.filter(
        (l) =>
          catalogueRecords().get(l.sku_id)?.entity === "sku" &&
          (catalogueRecords().get(l.sku_id) as Sku).product_id === product,
      );
    if (bucket) rows = rows.filter((l) => l[bucket] > 0);
    if (expiry)
      rows = rows.filter((l) => {
        const d = daysLeft(l.expires_on);
        return expiry === "expired"
          ? d <= 0
          : expiry === "within_30_days"
            ? d >= 1 && d <= 30
            : expiry === "within_31_to_90_days"
              ? d >= 31 && d <= 90
              : expiry === "short_dated"
                ? d <= 90
                : false;
      });
    rows.sort((a, b) => a.expires_on.localeCompare(b.expires_on) || a.lot.localeCompare(b.lot));
    const limit = Math.min(200, Math.max(1, Number(sp.get("limit") ?? 50)));
    const after = sp.get("after");
    const start = after ? rows.findIndex((l) => `${l.batch_id}:${l.location_id}` === after) + 1 : 0;
    const page = rows.slice(start, start + limit);
    const cost = readsCost(me);
    const items = page.map((l) => {
      const k = catalogueRecords().get(l.sku_id) as Sku;
      const p = catalogueRecords().get(k.product_id);
      const b = BRANCH_LIST.find((x) => x.id === l.branch_id)!;
      const d = daysLeft(l.expires_on);
      return {
        batch_id: l.batch_id,
        lot_number: l.lot,
        expires_on: l.expires_on,
        expiry_precision: l.precision,
        manufactured_on: l.manufactured_on,
        days_left: d,
        expired: d <= 0,
        sku_id: k.id,
        stock_code: k.stock_code,
        sku_label: k.display_label,
        base_unit: k.base_unit,
        product_id: k.product_id,
        product_label: p && p.entity === "product" ? p.display_label : "",
        branch_id: b.id,
        branch_code: b.code,
        branch_name: b.name,
        location_id: l.location_id,
        location_code: l.location_code,
        location_name: l.location_name,
        quantities: quantities([l]),
        first_received_at: l.received_at,
        average_cost: cost ? (db.costs.get(k.id)?.average ?? null) : null,
        value_at_cost: cost ? lotValue(l) : null,
      };
    });
    // The API's cursor is opaque; this mock uses batch:location.
    const last = page[page.length - 1];
    return HttpResponse.json({
      items,
      next_cursor:
        start + limit < rows.length && last ? `${last.batch_id}:${last.location_id}` : null,
    } satisfies Schemas["BatchStockPage"]);
  }),

  http.get("*/api/v1/settings/pricing", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!readsCost(me))
      return err(403, "FORBIDDEN", "missing permission pricing.manage or pricing.approve");
    return HttpResponse.json({
      effective: db.settings,
      pending: [],
    } satisfies Schemas["PricingSettingsDto"]);
  }),

  http.get("*/api/v1/skus/:skuId/cost", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!readsCost(me))
      return err(403, "FORBIDDEN", "missing permission pricing.manage or pricing.approve");
    const sku = catalogueRecords().get(String(params.skuId));
    if (!sku || sku.entity !== "sku") return err(404, "NOT_FOUND", "no such SKU");
    return HttpResponse.json(costDto(sku.id) satisfies Schemas["SkuCostDto"]);
  }),

  http.get("*/api/v1/skus/:skuId/prices", async ({ params, request }) => {
    await delay(50);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!readsPrices(me))
      return err(
        403,
        "FORBIDDEN",
        "missing permission pricing.quote, pricing.manage or pricing.approve",
      );
    const sku = catalogueRecords().get(String(params.skuId));
    if (!sku || sku.entity !== "sku" || sku.status !== "approved")
      return err(404, "NOT_FOUND", "no such SKU");
    const branch = new URL(request.url).searchParams.get("branch_id");
    const cost = readsCost(me);
    const average = cost ? (db.costs.get(sku.id)?.average ?? null) : undefined;
    const product = catalogueRecords().get(sku.product_id);
    const { now, later } = pricesOn(sku.id, today());
    return HttpResponse.json({
      sku_id: sku.id,
      stock_code: sku.stock_code,
      sku_label: sku.display_label,
      product_id: sku.product_id,
      product_label: product && product.entity === "product" ? product.display_label : "",
      as_of: today(),
      branch_id: branch,
      units: saleUnits(sku, average ?? null),
      cost: cost ? costDto(sku.id) : null,
      settings: cost ? (db.settings?.value ?? null) : null,
      settings_version_id: cost ? (db.settings?.id ?? null) : null,
      in_force: now.map((p) => priceDto(p, average)),
      scheduled: later.map((p) => priceDto(p, average)),
    } satisfies Schemas["SkuPricesDto"]);
  }),

  http.get("*/api/v1/skus/:skuId/prices/history", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!readsPrices(me))
      return err(
        403,
        "FORBIDDEN",
        "missing permission pricing.quote, pricing.manage or pricing.approve",
      );
    const sp = new URL(request.url).searchParams;
    const level = sp.get("level");
    const unit = sp.get("unit_code");
    const all = db.prices
      .filter(
        (p) =>
          p.sku_id === params.skuId &&
          (!level || p.level === level) &&
          (!unit || p.unit_code === unit),
      )
      .sort(
        (a, b) =>
          b.effective_from.localeCompare(a.effective_from) ||
          b.price_change_number - a.price_change_number,
      );
    const before = sp.get("before");
    const start = before ? all.findIndex((p) => p.id === before) + 1 : 0;
    const limit = Math.min(200, Math.max(1, Number(sp.get("limit") ?? 50)));
    const page = all.slice(start, start + limit);
    return HttpResponse.json({
      items: page.map((p) => priceDto(p, undefined)),
      next_before: start + limit < all.length ? (page[page.length - 1]?.id ?? null) : null,
    } satisfies Schemas["SkuPricePage"]);
  }),
];
