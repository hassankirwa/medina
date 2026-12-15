//! Mock pricing (products module phase 2) for mock mode and tests: the governed
//! pricing setting with its proposals, weighted-average costs, the price list
//! and price change requests. Synthetic data only. It applies the rules the
//! screens depend on: nothing is priced before settings are approved, drafts
//! only are edited, `expected_version` is checked, nobody decides their own
//! request or proposal (SELF_APPROVAL), a rejection needs a comment, and a
//! price under cost × (1 + minimum) is approved only with the override and a
//! comment. Arithmetic is exact (the screens' pricingMath), never floats.
//! Branch lists (BD-44): a branch sells at its own price where it has one, else at
//! the organization price; the main warehouse has no list of its own; every price
//! is checked against the branch minimum (branch cost = cost + transfer markup).
//! Served through productsModule.ts's handler list. This is the one pricing
//! store: productsModule reads costs and prices from here (list, overview,
//! batches) and tells it the quantity on hand.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import {
  changePercent,
  checkPrice,
  cmp,
  needsOverride,
  parseDec,
  percentError,
  priceError,
  roundPrice,
  unitCost,
  type PriceFigures,
  type Seller,
} from "../features/products/pricingMath";
import { catalogueRecords } from "./catalogue";
import { customerForPricing } from "./customers";
import type { TaskSource } from "./taskSource";
import { branches, personas } from "./personas";

const SITES = [branches.main, branches.mombasa, branches.kisumu];
const siteOf = (id: string | null | undefined) => SITES.find((b) => b.id === id) ?? null;
/** A branch sells on its branch cost; the main warehouse and the organization list on cost. */
const sellerAt = (id: string | null | undefined): Seller =>
  siteOf(id)?.kind === "branch" ? "branch" : "organization";
const siteDto = (b: (typeof SITES)[number]): Schemas["PriceSiteDto"] => ({
  branch_id: b.id,
  code: b.code,
  name: b.name,
  is_main_warehouse: b.kind === "main_warehouse",
});

type Values = Schemas["PricingValuesDto"];
type Status = Schemas["ProposalStatusDto"];
type Level = Schemas["PriceLevelDto"];
type Rec = ReturnType<typeof catalogueRecords> extends Map<string, infer R> ? R : never;
type Sku = Extract<Rec, { entity: "sku" }>;

const user = (id: string) => `00000000-0000-4000-8000-0000000000${id}`;
const FINANCE = user("ab");
const DIRECTOR = user("a2");

interface Proposal {
  id: string;
  number: number;
  status: Status;
  value: Values;
  comment: string;
  version: number;
  created_by: string;
  created_at: string;
  updated_by: string;
  updated_at: string;
  submitted_by: string | null;
  submitted_at: string | null;
  decided_by: string | null;
  decided_at: string | null;
  decision_comment: string | null;
  effective_from: string | null;
  replaces_id: string | null;
}

interface Line {
  sku_id: string;
  level: Level;
  unit_code: string;
  requested_price: string;
  price: string;
  approved_minimum_price?: string | null;
  approved_below_minimum?: boolean | null;
  approved_average_cost?: string | null;
}

interface Change {
  id: string;
  number: number;
  /** A customer price agreement's request (BD-52); its branch_id is the selling site. */
  agreement_id?: string | null;
  /** The product's request; null for an imported one, whose lines name their SKUs. */
  sku_id: string | null;
  /** A branch's own list; null for the organization list. */
  branch_id: string | null;
  effective_from: string;
  reason: string;
  lines: Line[];
  status: Status;
  version: number;
  created_by: string;
  created_at: string;
  updated_by: string;
  updated_at: string;
  submitted_by: string | null;
  submitted_at: string | null;
  decided_by: string | null;
  decided_at: string | null;
  decision_comment: string | null;
  below_minimum_overridden: boolean;
  average_cost_at_decision: string | null;
  settings_version_id: string | null;
}

interface Price {
  id: string;
  sku_id: string;
  branch_id: string | null;
  level: Level;
  unit_code: string;
  base_quantity: number;
  price: string;
  effective_from: string;
  price_change_id: string;
  price_change_number: number;
  approved_by: string;
  approved_at: string;
  agreement_id?: string | null;
}

/** A customer price agreement (BD-52): one customer, one selling site, a period. */
interface Agreement {
  id: string;
  number: number;
  customer_id: string;
  branch_id: string;
  valid_from: string;
  valid_to: string;
  created_by: string;
  created_at: string;
  updated_at: string;
}

interface Cost {
  average_cost: string | null;
  last_receipt_cost: string | null;
  last_goods_receipt_id: string | null;
  last_goods_receipt_number: number | null;
  last_received_on: string | null;
  version: number;
}

interface State {
  proposals: Proposal[];
  changes: Change[];
  prices: Price[];
  /** Customer agreements and their approved prices, apart from the lists'. */
  agreements: Agreement[];
  agreementPrices: Price[];
  /** The next PCR number (agreement seeds take their own, from 61). */
  nextNumber: number;
  costs: Map<string, Cost>;
  keys: Map<string, { status: number; body: unknown }>;
}

let seq = 0;
const nextId = () => `40000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;

function today(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}
function addDays(date: string, n: number): string {
  const d = new Date(`${date}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}

let db: State | null = null;

/** Seeded on first use, after the products module has added its SKUs to the catalogue. */
function state(): State {
  db ??= seed();
  return db;
}

export function resetPricing(): void {
  db = null;
}

/** Quantity on hand per SKU (base units), from the products module's batches. */
let onHand: (skuId: string) => number = () => 0;
export function onHandFrom(source: (skuId: string) => number): void {
  onHand = source;
}

/** Weighted-average cost per base unit (6 places), or null before the first costed receipt. */
export function averageCost(skuId: string): string | null {
  return state().costs.get(skuId)?.average_cost ?? null;
}

/** Organization prices in force on `day` (latest start per level and unit) and those starting later. */
export function pricesOn(skuId: string, day: string): { now: Price[]; later: Price[] } {
  const s = state();
  const mine = s.prices.filter((p) => p.sku_id === skuId && p.branch_id === null);
  const keys = new Set(mine.map((p) => `${p.level}:${p.unit_code}`));
  const now = [...keys]
    .map((k) => {
      const [level, unit] = k.split(":") as [Level, string];
      return inForce(s, skuId, level, unit, day);
    })
    .filter((p): p is Price => !!p);
  const later = mine
    .filter((p) => p.effective_from > day)
    .sort((a, b) => a.effective_from.localeCompare(b.effective_from));
  return { now, later };
}

export const BD04: Values = {
  markup_basis: "markup",
  min_markup_main_to_branch: "2",
  min_markup_branch_selling: "10",
  margin_flag_below: "15",
  rounding: "half_up_whole_shilling",
};

function skuByCode(code: string): Sku | undefined {
  return [...catalogueRecords().values()].find(
    (r): r is Sku => r.entity === "sku" && r.stock_code === code,
  );
}

function seed(): State {
  seq = 0;
  const s: State = {
    proposals: [],
    changes: [],
    prices: [],
    agreements: [],
    agreementPrices: [],
    nextNumber: 1,
    costs: new Map(),
    keys: new Map(),
  };
  s.proposals.push({
    id: nextId(),
    number: 1,
    status: "approved",
    value: { ...BD04 },
    comment: "Opening values agreed with the director (BD-04, synthetic)",
    version: 3,
    created_by: FINANCE,
    created_at: "2026-01-10T08:00:00Z",
    updated_by: FINANCE,
    updated_at: "2026-01-10T08:00:00Z",
    submitted_by: FINANCE,
    submitted_at: "2026-01-10T08:05:00Z",
    decided_by: DIRECTOR,
    decided_at: "2026-01-11T09:00:00Z",
    decision_comment: null,
    effective_from: "2026-01-11T09:00:00Z",
    replaces_id: null,
  });

  const para = skuByCode("SKU-000101");
  const metro = skuByCode("SKU-000102");
  const salbu = skuByCode("SKU-000103");
  const amox = [...catalogueRecords().values()].find(
    (r): r is Sku => r.entity === "sku" && r.display_label.startsWith("Amoxicillin"),
  );
  const t = today();
  // Costs: salbutamol was received before costing, so it has stock but no cost.
  let grn = 200;
  const cost = (sku: Sku | undefined, average: string, last: string, receivedOn: string) => {
    if (!sku) return;
    grn += 1;
    s.costs.set(sku.id, {
      average_cost: average,
      last_receipt_cost: last,
      last_goods_receipt_id: `50000000-0000-4000-8000-000000000${grn}`,
      last_goods_receipt_number: grn,
      last_received_on: receivedOn,
      version: 3,
    });
  };
  cost(amox, "6.100000", "6.050000", "2026-11-12");
  cost(para, "2.480000", "2.500000", "2026-11-21");
  cost(metro, "3.300000", "3.300000", "2026-10-30");

  const approved = (
    sku: Sku | undefined,
    effective: string,
    reason: string,
    lines: Array<[Level, string, string]>,
    branch: string | null = null,
    override = false,
  ) => {
    if (!sku) return;
    const at = `${effective < t ? effective : "2026-11-20"}T07:00:00Z`;
    const c = change(s, sku.id, effective, reason, lines, FINANCE, at, branch);
    c.below_minimum_overridden = override;
    if (override) c.decision_comment = "Matching a Mombasa competitor on strips (synthetic)";
    c.status = "approved";
    c.version = 3;
    c.submitted_by = FINANCE;
    c.submitted_at = at;
    c.decided_by = DIRECTOR;
    c.decided_at = at;
    c.settings_version_id = s.proposals[0]!.id;
    publish(s, c, DIRECTOR, at);
  };
  // PCR-00001 to 00003: the price list in force (paracetamol's first price superseded).
  approved(para, "2026-06-01", "Opening price list (synthetic)", [["wholesale", "box", "300.00"]]);
  approved(para, "2026-10-01", "Annual review (synthetic)", [
    ["wholesale", "box", "320.00"],
    ["retail", "box", "380.00"],
    ["retail", "strip", "40.00"],
  ]);
  // 360.00 on a box cost of 330.00: an 8.33% margin, under the 15% flag.
  approved(metro, "2026-09-15", "Opening price list (synthetic)", [["wholesale", "box", "360.00"]]);
  if (para) {
    // PCR-00004: awaiting approval.
    const c = change(
      s,
      para.id,
      addDays(t, 25),
      "Supplier cost increase on GRN-00202 (synthetic supplier). Keeps wholesale margin above 20%.",
      [
        ["wholesale", "box", "336.00"],
        ["retail", "box", "399.00"],
        ["retail", "strip", "42.00"],
      ],
      FINANCE,
      "2026-11-28T10:20:00Z",
    );
    c.status = "submitted";
    c.version = 2;
    c.submitted_by = FINANCE;
    c.submitted_at = "2026-11-28T10:25:00Z";
  }
  // PCR-00005: a draft under the minimum markup.
  if (metro)
    change(
      s,
      metro.id,
      addDays(t, 30),
      "Clearance price for slow stock (synthetic)",
      [["wholesale", "box", "330.00"]],
      FINANCE,
      "2026-11-30T09:00:00Z",
    );
  // PCR-00006 to 00008: the rest of the list, and a wholesale price approved to start later.
  approved(amox, "2026-10-01", "Opening price list (synthetic)", [
    ["wholesale", "pack", "760.00"],
    ["retail", "pack", "850.00"],
  ]);
  approved(salbu, "2026-09-15", "Opening price list (synthetic)", [
    ["wholesale", "inhaler", "640.00"],
  ]);
  approved(para, addDays(t, 14), "Freight surcharge (synthetic)", [["wholesale", "box", "330.00"]]);
  // PCR-00009 and 00010: Mombasa's own prices for paracetamol (BD-44). 290.00 a box is a
  // 12.77% margin on its 252.96 branch cost (flagged); 27.50 a strip is under its 27.83
  // minimum, approved with the override.
  approved(
    para,
    "2026-11-01",
    "Match Mombasa competitor pricing (synthetic)",
    [["wholesale", "box", "290.00"]],
    branches.mombasa.id,
  );
  approved(
    para,
    "2026-11-01",
    "Strip price for Mombasa walk-ins (synthetic)",
    [["retail", "strip", "27.50"]],
    branches.mombasa.id,
    true,
  );
  seedAgreements(s, { para, metro, salbu }, t);
  return s;
}

function change(
  s: State,
  skuId: string,
  effective: string,
  reason: string,
  lines: Array<[Level, string, string]>,
  by: string,
  at: string,
  branch: string | null = null,
): Change {
  const c: Change = {
    id: nextId(),
    number: s.nextNumber++,
    sku_id: skuId,
    branch_id: branch,
    effective_from: effective,
    reason,
    lines: lines.map(([level, unit_code, price]) => ({
      sku_id: skuId,
      level,
      unit_code,
      requested_price: price,
      price,
    })),
    status: "draft",
    version: 1,
    created_by: by,
    created_at: at,
    updated_by: by,
    updated_at: at,
    submitted_by: null,
    submitted_at: null,
    decided_by: null,
    decided_at: null,
    decision_comment: null,
    below_minimum_overridden: false,
    average_cost_at_decision: null,
    settings_version_id: null,
  };
  s.changes.push(c);
  return c;
}

function publish(s: State, c: Change, by: string, at: string) {
  const into = c.agreement_id ? s.agreementPrices : s.prices;
  for (const l of c.lines)
    into.push({
      agreement_id: c.agreement_id ?? null,
      id: nextId(),
      sku_id: l.sku_id,
      branch_id: c.branch_id,
      level: l.level,
      unit_code: l.unit_code,
      base_quantity:
        saleUnits(l.sku_id).find((u) => u.unit_code === l.unit_code)?.base_quantity ?? 1,
      price: l.price,
      effective_from: c.effective_from,
      price_change_id: c.id,
      price_change_number: c.number,
      approved_by: by,
      approved_at: at,
    });
}

// ----------------------------------------------------------------- reads

function who(request: Request): Me | null {
  const pid = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === pid);
  return p && !("error" in p.me) ? p.me : null;
}

function can(me: Me, perm: string, branchId?: string | null): boolean {
  if (me.organization_permissions.includes(perm)) return true;
  return me.branches.some(
    (b) => (!branchId || b.branch.id === branchId) && b.permissions.includes(perm),
  );
}

const costReader = (me: Me) => can(me, "pricing.manage") || can(me, "pricing.approve");

function nameOf(id: string | null): string | null {
  if (!id) return null;
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === id);
  return p && !("error" in p.me) ? p.me.display_name : "Medina user";
}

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

function body(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
) {
  return { status, body: { code, message, request_id: "mock-pricing", details: { fields } } };
}

function idempotent(key: string | null, run: () => { status: number; body: unknown }) {
  if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
  const s = state();
  const prior = s.keys.get(key);
  const res = prior ?? run();
  if (!prior && res.status < 500) s.keys.set(key, res);
  return HttpResponse.json(res.body as object, { status: res.status });
}

function effective(s: State): Proposal | null {
  return (
    s.proposals
      .filter((p) => p.status === "approved")
      .sort((a, b) => (b.effective_from ?? "").localeCompare(a.effective_from ?? ""))[0] ?? null
  );
}

/** Approved sellable units, largest first; a SKU with none is sold in its base unit. */
function saleUnits(skuId: string): Array<{ unit_code: string; base_quantity: number }> {
  const units = [...catalogueRecords().values()]
    .filter(
      (r): r is Extract<Rec, { entity: "sku_uom" }> =>
        r.entity === "sku_uom" && r.sku_id === skuId && r.status === "approved" && r.can_sell,
    )
    .map((u) => ({ unit_code: u.unit_code, base_quantity: u.numerator / u.denominator }))
    .sort((a, b) => b.base_quantity - a.base_quantity);
  const sku = catalogueRecords().get(skuId);
  if (units.length === 0 && sku?.entity === "sku")
    return [{ unit_code: sku.base_unit, base_quantity: 1 }];
  return units;
}

function skuInfo(skuId: string) {
  const sku = catalogueRecords().get(skuId);
  if (!sku || sku.entity !== "sku") return null;
  const p = catalogueRecords().get(sku.product_id);
  return {
    sku,
    product_label: p && p.entity === "product" ? p.display_label : sku.display_label,
  };
}

function costDto(s: State, skuId: string): Schemas["SkuCostDto"] {
  const c = s.costs.get(skuId);
  const avg = c?.average_cost ?? null;
  const held = onHand(skuId);
  const value = avg ? unitCost(avg, held) : null;
  return {
    sku_id: skuId,
    average_cost: avg,
    average_cost_display: avg ? roundPrice(avg, "half_up_cent") : null,
    last_receipt_cost: c?.last_receipt_cost ?? null,
    last_goods_receipt_id: c?.last_goods_receipt_id ?? null,
    last_goods_receipt_number: c?.last_goods_receipt_number ?? null,
    last_received_on: c?.last_received_on ?? null,
    on_hand: held,
    stock_value: value ? roundPrice(value, "half_up_cent") : null,
    updated_at: c ? "2026-11-20T08:00:00Z" : null,
    version: c?.version ?? 0,
  };
}

/** Like the API: a line repeating the price already in force from `day` is refused. */
function refuseUnchanged(
  s: State,
  day: string,
  lines: Array<{ sku_id: string; level: Level; unit_code: string; price: string }>,
  errors: FieldErr[],
  branch: string | null = null,
) {
  lines.forEach((l, i) => {
    const now = inForce(s, l.sku_id, l.level, l.unit_code, day, branch);
    const [a, b] = [parseDec(l.price), parseDec(now?.price)];
    if (a && b && cmp(a, b) === 0)
      errors.push({
        field: `lines[${i}].price`,
        message: `${l.price} is already the price from ${day}; leave this line out`,
      });
  });
}

/** At a branch, its own price where it has one, else the organization's; else the organization's. */
function inForce(
  s: State,
  skuId: string,
  level: Level,
  unit: string,
  day: string,
  branch: string | null = null,
) {
  const latest = (list: string | null) =>
    s.prices
      .filter(
        (p) =>
          p.sku_id === skuId &&
          p.branch_id === list &&
          p.level === level &&
          p.unit_code === unit &&
          p.effective_from <= day,
      )
      .sort(
        (a, b) =>
          b.effective_from.localeCompare(a.effective_from) ||
          b.approved_at.localeCompare(a.approved_at),
      )[0];
  return (
    (branch && sellerAt(branch) === "branch" ? latest(branch) : undefined) ??
    latest(null) ??
    samplePrice(skuId, level, unit, day)
  );
}

/** The order-entry sample's organization prices (Panadol, Generic Paracetamol, Piriton): kept
 *  out of `s.prices`, so the price lists, histories and PCR numbers stay as they were. */
const SAMPLE_PRICES: Record<string, Array<[Level, string, string]>> = {
  "MED-00124": [
    ["wholesale", "box", "320.00"],
    ["wholesale", "strip", "34.00"],
    ["retail", "box", "380.00"],
    ["retail", "strip", "40.00"],
  ],
  "MED-00125": [
    ["wholesale", "box", "180.00"],
    ["retail", "box", "220.00"],
  ],
  "MED-00131": [
    ["wholesale", "box", "260.00"],
    ["retail", "box", "310.00"],
  ],
};

function samplePrice(skuId: string, level: Level, unit: string, day: string): Price | undefined {
  const sku = catalogueRecords().get(skuId);
  if (!sku || sku.entity !== "sku") return undefined;
  const row = SAMPLE_PRICES[sku.stock_code]?.find(([l, u]) => l === level && u === unit);
  if (!row || day < "2026-01-01") return undefined;
  return {
    id: `4f000000-0000-4000-8000-${sku.stock_code.slice(4).padStart(12, "0")}`,
    sku_id: skuId,
    branch_id: null,
    level,
    unit_code: unit,
    base_quantity: saleUnits(skuId).find((u) => u.unit_code === unit)?.base_quantity ?? 1,
    price: row[2],
    effective_from: "2026-01-01",
    price_change_id: "4f000000-0000-4000-8000-000000000000",
    price_change_number: 0,
    approved_by: DIRECTOR,
    approved_at: "2026-01-01T07:00:00Z",
  };
}

/** What a site sells the SKU at today, per level and unit (BD-44 resolution). */
function pricesAt(s: State, skuId: string, day: string, branch: string | null): Price[] {
  const out: Price[] = [];
  for (const level of ["wholesale", "retail"] as Level[])
    for (const u of saleUnits(skuId)) {
      const p = inForce(s, skuId, level, u.unit_code, day, branch);
      if (p) out.push(p);
    }
  return out;
}

/** Active sites, main warehouse first: every site for cost readers, else where pricing.quote is held. */
function sitesFor(me: Me) {
  return SITES.filter((b) => costReader(me) || can(me, "pricing.quote", b.id));
}

function figures(f: PriceFigures): Schemas["PriceFiguresDto"] {
  return { ...f };
}

function priceDto(
  s: State,
  p: Price,
  withFigures: boolean,
  seller: Seller = "organization",
): Schemas["SkuPriceDto"] {
  const avg = s.costs.get(p.sku_id)?.average_cost ?? null;
  return {
    id: p.id,
    source: p.branch_id ? "branch" : "organization",
    branch_id: p.branch_id,
    level: p.level,
    unit_code: p.unit_code,
    base_quantity: p.base_quantity,
    price: p.price,
    effective_from: p.effective_from,
    price_change_id: p.price_change_id,
    price_change_number: p.price_change_number,
    approved_by: p.approved_by,
    approved_by_name: nameOf(p.approved_by) ?? "",
    approved_at: p.approved_at,
    figures: withFigures
      ? figures(checkPrice(p.price, avg, p.base_quantity, effective(s)?.value, seller))
      : null,
  };
}

function proposalDto(p: Proposal): Schemas["PricingProposalDto"] {
  return {
    ...p,
    created_by_name: nameOf(p.created_by) ?? "",
    updated_by_name: nameOf(p.updated_by) ?? "",
    submitted_by_name: nameOf(p.submitted_by),
    decided_by_name: nameOf(p.decided_by),
  };
}

function changeDto(s: State, c: Change): Schemas["PriceChangeDto"] {
  const info = c.sku_id ? skuInfo(c.sku_id) : null;
  const t = today();
  const settings = effective(s);
  const seller = sellerAt(c.branch_id);
  const site = siteOf(c.branch_id);
  const lines = c.lines.map((l, i): Schemas["PriceChangeLineDto"] => {
    const info = skuInfo(l.sku_id);
    const avg = s.costs.get(l.sku_id)?.average_cost ?? null;
    const base = saleUnits(l.sku_id).find((u) => u.unit_code === l.unit_code)?.base_quantity ?? 1;
    const ag = c.agreement_id ? s.agreements.find((a) => a.id === c.agreement_id) : undefined;
    const current = ag
      ? agreementPrice(s, ag, l.sku_id, l.unit_code, t < ag.valid_from ? ag.valid_from : t)
      : inForce(s, l.sku_id, l.level, l.unit_code, t, c.branch_id);
    return {
      line_no: i + 1,
      sku_id: l.sku_id,
      stock_code: info?.sku.stock_code ?? "",
      sku_label: info?.sku.display_label ?? "",
      product_id: info?.sku.product_id ?? "",
      product_label: info?.product_label ?? "",
      level: l.level,
      unit_code: l.unit_code,
      base_quantity: base,
      requested_price: l.requested_price,
      price: l.price,
      current_price: current?.price ?? null,
      current_effective_from: current?.effective_from ?? null,
      current_source: current
        ? current.agreement_id
          ? "agreement"
          : current.branch_id
            ? "branch"
            : "organization"
        : null,
      current_price_change_number: current?.price_change_number ?? null,
      change_percent: current ? changePercent(l.price, current.price) : null,
      now: current ? figures(checkPrice(current.price, avg, base, settings?.value, seller)) : null,
      new: figures(checkPrice(l.price, avg, base, settings?.value, seller)),
      approved_minimum_price: l.approved_minimum_price ?? null,
      approved_below_minimum: l.approved_below_minimum ?? null,
      approved_average_cost: l.approved_average_cost ?? null,
    };
  });
  const agreement = c.agreement_id ? s.agreements.find((a) => a.id === c.agreement_id) : undefined;
  return {
    id: c.id,
    number: c.number,
    agreement: agreement ? agreementRef(agreement) : null,
    status: c.status,
    version: c.version,
    branch: site ? siteDto(site) : null,
    seller,
    sku_id: c.sku_id,
    sku_label: info?.sku.display_label ?? null,
    stock_code: info?.sku.stock_code ?? null,
    product_id: info?.sku.product_id ?? null,
    product_label: info?.product_label ?? null,
    product_count: new Set(c.lines.map((l) => skuInfo(l.sku_id)?.sku.product_id ?? l.sku_id)).size,
    effective_from: c.effective_from,
    reason: c.reason,
    as_of: t,
    lines,
    cost: c.sku_id ? costDto(s, c.sku_id) : null,
    settings: settings?.value ?? null,
    settings_version_id: c.settings_version_id,
    needs_override: settings ? lines.some((l) => needsOverride(l.new)) : null,
    below_minimum_overridden: c.below_minimum_overridden,
    average_cost_at_decision: c.average_cost_at_decision,
    created_by: c.created_by,
    created_by_name: nameOf(c.created_by) ?? "",
    created_at: c.created_at,
    updated_by: c.updated_by,
    updated_by_name: nameOf(c.updated_by) ?? "",
    updated_at: c.updated_at,
    submitted_by: c.submitted_by,
    submitted_by_name: nameOf(c.submitted_by),
    submitted_at: c.submitted_at,
    decided_by: c.decided_by,
    decided_by_name: nameOf(c.decided_by),
    decided_at: c.decided_at,
    decision_comment: c.decision_comment,
  };
}

function summaryDto(s: State, c: Change): Schemas["PriceChangeSummaryDto"] {
  const d = changeDto(s, c);
  return {
    id: d.id,
    number: d.number,
    agreement: d.agreement,
    status: d.status,
    version: d.version,
    branch: d.branch,
    sku_id: d.sku_id,
    sku_label: d.sku_label,
    stock_code: d.stock_code,
    product_label: d.product_label,
    effective_from: d.effective_from,
    reason: d.reason,
    line_count: d.lines.length,
    sku_count: new Set(c.lines.map((l) => l.sku_id)).size,
    below_minimum_overridden: d.below_minimum_overridden,
    created_at: d.created_at,
    created_by_name: d.created_by_name,
    submitted_at: d.submitted_at,
    decided_at: d.decided_at,
    decided_by_name: d.decided_by_name,
  };
}

function page<T extends { id: string }>(items: T[], url: URL) {
  const limit = Math.min(200, Math.max(1, Number(url.searchParams.get("limit") ?? 50)));
  const before = url.searchParams.get("before");
  const start = before ? items.findIndex((i) => i.id === before) + 1 : 0;
  const out = items.slice(start, start + limit);
  return {
    items: out,
    next_before: start + limit < items.length ? (out[out.length - 1]?.id ?? null) : null,
  };
}

// ----------------------------------------------------------------- My Tasks

/** Price change and agreement requests as My Tasks lists them (mocks/tasks.ts). */
export function priceTaskSources(): TaskSource[] {
  const s = state();
  return s.changes
    .filter((c) => c.status !== "draft" && c.submitted_at)
    .map((c): TaskSource => {
      const dto = changeDto(s, c);
      const ag = c.agreement_id ? s.agreements.find((a) => a.id === c.agreement_id) : undefined;
      const site = siteOf(c.branch_id);
      const below = dto.lines.filter((l) => needsOverride(l.new)).length;
      const decided = c.status === "approved" || c.status === "rejected";
      return {
        task: {
          type: ag ? "price_agreement" : "price_change",
          document_id: c.id,
          number: ag ? ag.number : c.number,
          title: ag
            ? agreementCustomer(ag).name
            : site
              ? `${site.code} price list`
              : "Organization price list",
          collection: null,
          agreement_id: ag?.id ?? null,
          agreement_new: ag
            ? !s.changes.some((x) => x.agreement_id === ag.id && x.number < c.number)
            : false,
          line_no: null,
          requested_by: nameOf(c.submitted_by),
          requested_at: c.submitted_at!,
          branch: site ? { id: site.id, name: site.name } : null,
          stake: [
            { kind: "lines", count: c.lines.length },
            ...(below > 0 && c.lines.length <= 50
              ? [{ kind: "below_minimum" as const, count: below }]
              : []),
          ],
        },
        waiting: c.status === "submitted",
        makers: [c.created_by, c.updated_by, c.submitted_by].filter((x): x is string => !!x),
        permission: "pricing.approve",
        checkedAt: null,
        decidedBy: decided ? c.decided_by : null,
        decision: decided ? (c.status as "approved" | "rejected") : null,
        decidedAt: decided ? c.decided_at : null,
      };
    });
}

// ----------------------------------------------------------------- writes

type Input = { level?: string; unit_code?: string; price?: string };
type FieldErr = { field: string; message: string };

function linesFrom(
  skuId: string,
  input: Input[] | undefined,
  rounding: Values["rounding"],
  errors: FieldErr[],
): Line[] {
  const units = saleUnits(skuId);
  if (!input || input.length < 1 || input.length > 20) {
    errors.push({ field: "lines", message: "1-20 prices" });
    return [];
  }
  const seen = new Set<string>();
  const out: Line[] = [];
  input.forEach((l, i) => {
    const level = l.level === "wholesale" || l.level === "retail" ? l.level : null;
    if (!level) errors.push({ field: `lines[${i}].level`, message: "wholesale or retail" });
    const unit = units.find((u) => u.unit_code === (l.unit_code ?? "").toLowerCase());
    if (!unit)
      errors.push({ field: `lines[${i}].unit_code`, message: "is not a unit this SKU is sold in" });
    const key = `${level}:${unit?.unit_code}`;
    if (level && unit && seen.has(key))
      errors.push({ field: `lines[${i}]`, message: "repeats a level and unit" });
    seen.add(key);
    const pe = priceError(l.price ?? "");
    if (pe) errors.push({ field: `lines[${i}].price`, message: pe });
    const rounded = pe ? null : roundPrice(l.price!, rounding);
    if (rounded === "0.00")
      errors.push({
        field: `lines[${i}].price`,
        message: "rounds to KES 0.00 under the approved rounding",
      });
    if (level && unit && rounded && rounded !== "0.00")
      out.push({
        sku_id: skuId,
        level,
        unit_code: unit.unit_code,
        requested_price: roundPrice(l.price!, "half_up_cent")!,
        price: rounded,
      });
  });
  return out;
}

function dateError(raw: string | undefined, errors: FieldErr[]): string | null {
  const t = today();
  if (!raw || !/^\d{4}-\d{2}-\d{2}$/.test(raw)) {
    errors.push({ field: "effective_from", message: "a date, YYYY-MM-DD" });
    return null;
  }
  if (raw < t) errors.push({ field: "effective_from", message: "is in the past" });
  else if (raw > addDays(t, 366))
    errors.push({ field: "effective_from", message: "is more than 366 days ahead" });
  return raw;
}

function reasonError(
  field: string,
  raw: string | null | undefined,
  errors: FieldErr[],
): string | null {
  const t = (raw ?? "").trim();
  if (t.length < 1 || t.length > 1000) {
    errors.push({ field, message: "1-1000 characters" });
    return null;
  }
  return t;
}

const isMaker = (
  r: { created_by: string; updated_by: string; submitted_by: string | null },
  me: string,
) => r.created_by === me || r.updated_by === me || r.submitted_by === me;

const NEXT: Record<string, Partial<Record<Status, Status>>> = {
  submit: { draft: "submitted" },
  approve: { submitted: "approved" },
  reject: { submitted: "rejected" },
  withdraw: { draft: "withdrawn", submitted: "withdrawn" },
};

function valuesErrors(v: Partial<Values> | undefined, errors: FieldErr[]): Values | null {
  if (!v) {
    errors.push({ field: "value", message: "is required" });
    return null;
  }
  if (v.markup_basis !== "markup" && v.markup_basis !== "margin")
    errors.push({ field: "value.markup_basis", message: "markup or margin" });
  if (v.rounding !== "half_up_whole_shilling" && v.rounding !== "half_up_cent")
    errors.push({ field: "value.rounding", message: "half_up_whole_shilling or half_up_cent" });
  const check = (k: keyof Values, max: string, inclusive: boolean) => {
    const e = percentError(String(v[k] ?? ""), max, inclusive);
    if (e) errors.push({ field: `value.${k}`, message: e });
  };
  check("min_markup_main_to_branch", "1000", true);
  check("min_markup_branch_selling", "1000", true);
  check("margin_flag_below", "100", false);
  return errors.length ? null : (v as Values);
}

// ----------------------------------------------------------------- import and export
// Like the API's price_import (BD-45), for CSV files: mock mode writes and reads CSV only
// (an .xlsx export comes back as CSV). The same columns, matching and row checks.

const IMPORT_COLUMNS = [
  "product_code",
  "branch_code",
  "price_level",
  "new_price",
  "effective_date",
] as const;
type ImportColumn = (typeof IMPORT_COLUMNS)[number];
const INFO_COLUMNS = ["product_name", "sale_unit", "current_price", "source", "organization_price"];
const COST_COLUMNS = ["cost", "minimum_price", "markup_percent", "margin_percent", "below_minimum"];
const ALIASES: Record<ImportColumn, string[]> = {
  product_code: ["productcode", "code", "stockcode", "sku", "skucode", "itemcode"],
  branch_code: ["branchcode", "branch", "list", "pricelist"],
  price_level: ["pricelevel", "level", "priceunit"],
  new_price: ["newprice", "newpricekes", "price", "newsellingprice"],
  effective_date: ["effectivedate", "effectivefrom", "date", "from"],
};
const MAX_IMPORT_ROWS = 5000;
const squash = (h: string) => h.replace(/[^\p{L}\p{N}]/gu, "").toLowerCase();
const levelCode = (level: Level, unit: string) => `${level}_${unit}`.toUpperCase();

function toCsv(rows: string[][]): string {
  const cell = (v: string) => (/[",\r\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v);
  return "\uFEFF" + rows.map((r) => r.map(cell).join(",")).join("\r\n") + "\r\n";
}

/** RFC 4180 CSV: quoted cells may hold commas, quotes ("") and line breaks. */
export function parseCsv(text: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let quoted = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i]!;
    if (quoted) {
      if (ch === '"' && text[i + 1] === '"') {
        cell += '"';
        i++;
      } else if (ch === '"') quoted = false;
      else cell += ch;
    } else if (ch === '"') quoted = true;
    else if (ch === ",") {
      row.push(cell);
      cell = "";
    } else if (ch === "\n" || ch === "\r") {
      if (ch === "\r" && text[i + 1] === "\n") i++;
      row.push(cell);
      rows.push(row);
      row = [];
      cell = "";
    } else cell += ch;
  }
  if (cell || row.length) {
    row.push(cell);
    rows.push(row);
  }
  return rows;
}

function csvFile(name: string, rows: string[][]) {
  return new HttpResponse(toCsv(rows), {
    status: 200,
    headers: {
      "Content-Type": "text/csv; charset=utf-8",
      "Content-Disposition": `attachment; filename="${name}"`,
    },
  });
}

/** One list's prices today, as the API's export table. */
function exportTable(
  s: State,
  branch: (typeof SITES)[number] | null,
  levels: Level[],
  costs: boolean,
): string[][] {
  const header = [...IMPORT_COLUMNS, ...INFO_COLUMNS, ...(costs ? COST_COLUMNS : [])];
  const out: string[][] = [header];
  const t = today();
  const settings = effective(s)?.value;
  const code = branch ? branch.code : "ORG";
  const skus = [...new Set(s.prices.map((p) => p.sku_id))]
    .map((id) => skuInfo(id))
    .filter((i): i is NonNullable<typeof i> => !!i)
    .sort((a, b) => a.sku.stock_code.localeCompare(b.sku.stock_code));
  for (const info of skus)
    for (const level of levels)
      for (const u of saleUnits(info.sku.id)) {
        const p = inForce(s, info.sku.id, level, u.unit_code, t, branch?.id ?? null);
        if (!p) continue;
        const org = inForce(s, info.sku.id, level, u.unit_code, t);
        const row = [
          info.sku.stock_code,
          code,
          levelCode(level, u.unit_code),
          "",
          "",
          info.product_label,
          u.unit_code,
          p.price,
          p.branch_id ? "branch" : "organization",
          org?.price ?? "",
        ];
        if (costs) {
          const avg = s.costs.get(info.sku.id)?.average_cost ?? null;
          const f = checkPrice(p.price, avg, p.base_quantity, settings, sellerAt(branch?.id));
          row.push(
            (branch ? f.branch_cost : f.unit_cost) ?? "",
            f.minimum_price ?? "",
            f.markup_percent ?? "",
            f.margin_percent ?? "",
            f.below_minimum == null ? "" : f.below_minimum ? "yes" : "no",
          );
        }
        out.push(row);
      }
  return out;
}

type ImportRowDto = Schemas["PriceImportRowDto"];

function checkImport(
  s: State,
  me: Me,
  fileName: string,
  text: string,
  q: URLSearchParams,
): { status: number; body: unknown } {
  const settings = effective(s);
  if (!settings)
    return body(409, "PRICING_SETTINGS_NOT_APPROVED", "no pricing setting is approved yet");
  const ext = /\.([a-z]+)$/i.exec(fileName.trim())?.[1]?.toLowerCase();
  if (ext !== "csv" && ext !== "xlsx" && ext !== "xls")
    return body(422, "VALIDATION_FAILED", "request validation failed", [
      { field: "file_name", message: "must end in .xlsx, .xls or .csv" },
    ]);
  if (ext !== "csv")
    return body(422, "VALIDATION_FAILED", "request validation failed", [
      { field: "file", message: "mock mode reads CSV files only: export as CSV" },
    ]);
  const errors: FieldErr[] = [];
  const day = q.get("effective_from") ? dateError(q.get("effective_from")!, errors) : today();
  if (errors.length || !day)
    return body(422, "VALIDATION_FAILED", "request validation failed", errors);
  const cells = parseCsv(text.replace(/^\uFEFF/, ""))
    .map((r, i) => [i + 1, r.map((c) => c.trim())] as const)
    .filter(([, r]) => r.some((c) => c !== ""));
  if (!cells.length)
    return body(422, "VALIDATION_FAILED", "request validation failed", [
      { field: "file", message: "is empty" },
    ]);
  const [, header] = cells.shift()!;
  if (cells.length > MAX_IMPORT_ROWS)
    return body(422, "VALIDATION_FAILED", "request validation failed", [
      {
        field: "file",
        message: `has ${cells.length} rows; an import reads up to ${MAX_IMPORT_ROWS}`,
      },
    ]);
  const names = header
    .filter((h) => h)
    .slice(0, 30)
    .map((h) => `"${h}"`)
    .join(", ");
  const at = new Map<ImportColumn, number>();
  for (const field of IMPORT_COLUMNS) {
    const chosen = q.get(field);
    const found = chosen
      ? header.findIndex((h) => h === chosen.trim())
      : (() => {
          const exact = header.findIndex((h) => squash(h) === squash(field));
          return exact >= 0 ? exact : header.findIndex((h) => ALIASES[field].includes(squash(h)));
        })();
    if (found >= 0 && ![...at.values()].includes(found)) at.set(field, found);
    else if (field !== "effective_date")
      errors.push({
        field: `columns.${field}`,
        message: names
          ? `no column of the file matches; choose one of ${names}`
          : "no column of the file matches: the first row has no column names",
      });
  }
  if (errors.length) return body(422, "VALIDATION_FAILED", "request validation failed", errors);
  const cell = (r: readonly string[], f: ImportColumn) => {
    const i = at.get(f);
    return i == null ? "" : (r[i] ?? "");
  };
  const columns = header.map((h, i) => ({
    file_column: h,
    field: [...at.entries()].find(([, j]) => j === i)?.[0] ?? null,
    sample: cells[0]?.[1][i] ?? "",
  }));

  // The list: the first row that names one.
  let list: (typeof SITES)[number] | "ORG" | null = null;
  for (const [, r] of cells) {
    const code = cell(r, "branch_code").toUpperCase();
    if (code === "ORG") list = "ORG";
    else list = SITES.find((b) => b.code === code && b.kind === "branch") ?? null;
    if (list) break;
  }
  const listCode = list === "ORG" ? "ORG" : (list?.code ?? null);
  const branchId = list && list !== "ORG" ? list.id : null;
  const finance = costReader(me);
  const seen = new Set<string>();
  const rows: ImportRowDto[] = cells.map(([number, r]) => {
    const notes: string[] = [];
    const product_code = cell(r, "product_code");
    const price_level = cell(r, "price_level");
    const typed = cell(r, "new_price");
    const row: ImportRowDto = {
      row: number,
      product_code,
      price_level,
      new_price_text: typed,
      result: "error",
      notes,
    };
    const code = cell(r, "branch_code").toUpperCase();
    if (code !== listCode)
      notes.push(
        !code
          ? "branch_code is blank: ORG for the organization list, or a branch code"
          : SITES.some((b) => b.code === code && b.kind === "main_warehouse")
            ? `${code} is the main warehouse, which sells from the organization list: use ORG`
            : code === "ORG" || SITES.some((b) => b.code === code)
              ? `another list: this file is for ${listCode ?? "?"}; import each list in its own file`
              : `unknown branch code ${code}`,
      );
    const sku = product_code ? skuByCode(product_code) : undefined;
    if (!product_code) notes.push("product_code is blank");
    else if (!sku) notes.push(`unknown product code ${product_code}`);
    else if (sku.status !== "approved")
      notes.push(`${sku.stock_code} is ${sku.status}: only an approved SKU is priced`);
    const info = sku && sku.status === "approved" ? skuInfo(sku.id) : null;
    if (info) {
      row.sku_id = info.sku.id;
      row.product_label = info.product_label;
    }
    const m = /^(wholesale|retail)[_ -](.+)$/.exec(price_level.trim().toLowerCase());
    const units = info ? saleUnits(info.sku.id) : [];
    if (!m) notes.push(`price_level "${price_level}" is not like WHOLESALE_BOX or RETAIL_STRIP`);
    else if (info) {
      const unit = units.find((u) => u.unit_code === m[2]!.trim());
      if (unit) {
        row.level = m[1] as Level;
        row.unit_code = unit.unit_code;
      } else
        notes.push(
          `${info.sku.stock_code} is not sold per ${m[2]}; it is sold per ${units.map((u) => u.unit_code).join(", ")}`,
        );
    }
    if (!typed) {
      if (!notes.length) {
        row.result = "no_change";
        notes.push("new_price is blank: left as it is");
      }
      return row;
    }
    if (typed.includes(","))
      notes.push(
        `${typed} is not a number: use a dot for cents and no thousands separator (299.00)`,
      );
    else {
      const pe = priceError(typed);
      const rounded = pe ? null : roundPrice(typed, settings.value.rounding);
      if (pe) notes.push(`${typed}: ${pe}`);
      else if (rounded === "0.00") notes.push(`${typed}: rounds to KES 0.00`);
      else row.new_price = rounded;
    }
    const date = cell(r, "effective_date");
    if (date && date !== day)
      notes.push(
        `effective_date ${date} differs from the request's ${day}; one request takes effect on one date`,
      );
    if (info && row.level && row.unit_code) {
      const key = `${info.sku.id}:${row.level}:${row.unit_code}`;
      if (seen.has(key)) notes.push("the same product, level and unit is in the file twice");
      seen.add(key);
      const now = inForce(s, info.sku.id, row.level, row.unit_code, day, branchId);
      row.current_price = now?.price ?? null;
      row.current_source = now ? (now.branch_id ? "branch" : "organization") : null;
      if (finance && row.new_price) {
        const base = units.find((u) => u.unit_code === row.unit_code)?.base_quantity ?? 1;
        const avg = s.costs.get(info.sku.id)?.average_cost ?? null;
        row.figures = figures(
          checkPrice(row.new_price, avg, base, settings.value, sellerAt(branchId)),
        );
      }
    }
    if (notes.length) return row;
    const [a, b] = [parseDec(row.new_price), parseDec(row.current_price)];
    if (a && b && cmp(a, b) === 0) {
      row.result = "no_change";
      notes.push("already the price: left as it is");
      return row;
    }
    row.result = "ok";
    if (row.figures && needsOverride(row.figures))
      notes.push(
        row.figures.minimum_price
          ? `under the minimum ${row.figures.minimum_price}: approval needs the override`
          : "no cost to check against: approval needs the override",
      );
    else if (row.figures?.margin_flagged) notes.push("margin under the flag");
    return row;
  });
  const ok = rows.filter((r) => r.result === "ok");
  return {
    status: 200,
    body: {
      file_name: fileName.trim(),
      format: "csv",
      sheet: null,
      columns,
      list:
        list === "ORG"
          ? { code: "ORG", branch: null }
          : list
            ? { code: list.code, branch: siteDto(list) }
            : null,
      effective_from: day,
      settings: finance ? settings.value : null,
      rows,
      counts: {
        ok: ok.length,
        no_change: rows.filter((r) => r.result === "no_change").length,
        errors: rows.filter((r) => r.result === "error").length,
        below_minimum: finance
          ? ok.filter((r) => r.figures && needsOverride(r.figures)).length
          : null,
        margin_flagged: finance ? ok.filter((r) => r.figures?.margin_flagged).length : null,
      },
    } satisfies Schemas["PriceImportCheckDto"],
  };
}

// ----------------------------------------------------------------- handlers

// ----------------------------------------------------------------- agreements (BD-52)

const agreementCode = (n: number) => `AG-${String(n).padStart(4, "0")}`;
const customerId = (n: number) => `c2000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

/**
 * AG-0001 to AG-0004 as the S5a design lists them, on the mock's own SKUs. AG-0003 (Coast
 * Care at Mombasa) prices metronidazole by the box and has an amendment awaiting approval
 * with a paracetamol strip under Mombasa's minimum. Their requests are PCR-00061 onwards, so
 * the next request anyone makes is still PCR-00011.
 */
function seedAgreements(
  s: State,
  sku: { para: Sku | undefined; metro: Sku | undefined; salbu: Sku | undefined },
  t: string,
) {
  const { para, metro, salbu } = sku;
  if (!para || !metro || !salbu) return;
  let number = 60;
  const add = (
    n: number,
    customer: number,
    branch: string,
    from: string,
    to: string,
    at: string,
  ): Agreement => {
    const a: Agreement = {
      id: nextId(),
      number: n,
      customer_id: customerId(customer),
      branch_id: branch,
      valid_from: from,
      valid_to: to,
      created_by: FINANCE,
      created_at: at,
      updated_at: at,
    };
    s.agreements.push(a);
    return a;
  };
  const request = (
    a: Agreement,
    level: Level,
    effective: string,
    reason: string,
    lines: Array<[Sku, string, string]>,
    status: Status,
    at: string,
    override = false,
  ): Change => {
    const c = agreementChange(s, a, level, effective, reason, lines, FINANCE, at, ++number);
    if (status !== "draft") {
      c.submitted_by = FINANCE;
      c.submitted_at = at;
      c.version = 2;
    }
    if (status === "approved") {
      c.decided_by = DIRECTOR;
      c.decided_at = at;
      c.version = 3;
      c.settings_version_id = s.proposals[0]!.id;
      c.below_minimum_overridden = override;
      if (override) c.decision_comment = "Tender price for the clinic (synthetic)";
      publish(s, c, DIRECTOR, at);
    }
    c.status = status;
    return c;
  };
  const ago = (n: number) => `${addDays(t, -n)}T08:00:00Z`;

  const ag1 = add(1, 87, branches.main.id, addDays(t, -340), addDays(t, -160), ago(345));
  request(
    ag1,
    "retail",
    ag1.valid_from,
    "Clinic tender (synthetic)",
    [[para, "strip", "38.00"]],
    "approved",
    ago(345),
  );
  const ag2 = add(2, 131, branches.kisumu.id, addDays(t, -159), addDays(t, 24), ago(160));
  request(
    ag2,
    "wholesale",
    ag2.valid_from,
    "Volume commitment, six months (synthetic)",
    [[para, "box", "310.00"]],
    "approved",
    ago(160),
  );
  const ag3 = add(3, 118, branches.mombasa.id, addDays(t, -6), addDays(t, 114), ago(8));
  request(
    ag3,
    "wholesale",
    ag3.valid_from,
    "Coast Care buys its metronidazole from us only (synthetic)",
    [[metro, "box", "372.00"]],
    "approved",
    ago(8),
  );
  request(
    ag3,
    "wholesale",
    t,
    "Add paracetamol: matching a Nyali competitor on strips (synthetic)",
    [
      [para, "box", "280.00"],
      [para, "strip", "26.00"],
    ],
    "submitted",
    `${t}T05:30:00Z`,
  );
  const ag4 = add(4, 87, branches.main.id, addDays(t, 25), addDays(t, 205), ago(2));
  request(
    ag4,
    "retail",
    ag4.valid_from,
    "Inhalers for the asthma clinic (synthetic)",
    [[salbu, "inhaler", "600.00"]],
    "draft",
    ago(2),
  );
}

/** A request on an agreement: no product of its own; its lines carry the customer's level. */
function agreementChange(
  s: State,
  a: Agreement,
  level: Level,
  effective: string,
  reason: string,
  lines: Array<[Sku, string, string]>,
  by: string,
  at: string,
  number = s.nextNumber++,
): Change {
  const c: Change = {
    id: nextId(),
    number,
    agreement_id: a.id,
    sku_id: null,
    branch_id: a.branch_id,
    effective_from: effective,
    reason,
    lines: lines.map(([sku, unit_code, price]) => ({
      sku_id: sku.id,
      level,
      unit_code,
      requested_price: price,
      price,
    })),
    status: "draft",
    version: 1,
    created_by: by,
    created_at: at,
    updated_by: by,
    updated_at: at,
    submitted_by: null,
    submitted_at: null,
    decided_by: null,
    decided_at: null,
    decision_comment: null,
    below_minimum_overridden: false,
    average_cost_at_decision: null,
    settings_version_id: null,
  };
  s.changes.push(c);
  return c;
}

/** The customer, as the customers mock holds them now. */
function agreementCustomer(a: Agreement) {
  return (
    customerForPricing(a.customer_id) ?? {
      id: a.customer_id,
      code: "CUS-?????",
      name: "Unknown customer",
      price_level: "wholesale" as Level,
      home_branch_id: null,
    }
  );
}

function openChange(s: State, a: Agreement): Change | null {
  return (
    s.changes.find(
      (c) => c.agreement_id === a.id && (c.status === "draft" || c.status === "submitted"),
    ) ?? null
  );
}

/** The agreement's price for a SKU and unit on a day: the latest approved row on or before it. */
function agreementPrice(s: State, a: Agreement, skuId: string, unit: string, day: string) {
  if (day < a.valid_from || day > a.valid_to) return undefined;
  return s.agreementPrices
    .filter(
      (p) =>
        p.agreement_id === a.id &&
        p.sku_id === skuId &&
        p.unit_code === unit &&
        p.effective_from <= day,
    )
    .sort(
      (x, y) =>
        y.effective_from.localeCompare(x.effective_from) ||
        y.approved_at.localeCompare(x.approved_at),
    )[0];
}

function agreementStatus(s: State, a: Agreement, t: string): Schemas["AgreementStatusDto"] {
  if (!s.agreementPrices.some((p) => p.agreement_id === a.id)) {
    const open = openChange(s, a);
    return open ? (open.status === "draft" ? "draft" : "awaiting_approval") : "not_approved";
  }
  if (t > a.valid_to) return "expired";
  if (t < a.valid_from) return "scheduled";
  return "active";
}

/** Whether an agreement holds its period: it has prices or a request open. */
function holdsPeriod(s: State, a: Agreement): boolean {
  return s.agreementPrices.some((p) => p.agreement_id === a.id) || !!openChange(s, a);
}

function agreementRef(a: Agreement): Schemas["PriceAgreementRefDto"] {
  const c = agreementCustomer(a);
  return {
    id: a.id,
    number: agreementCode(a.number),
    customer_id: c.id,
    customer_code: c.code,
    customer_name: c.name,
    branch_id: a.branch_id,
    valid_from: a.valid_from,
    valid_to: a.valid_to,
  };
}

/** Pairs it prices: in force or ended; before its first approval, those its request proposes. */
function pricedPairs(s: State, a: Agreement): Set<string> {
  return new Set(
    s.agreementPrices
      .filter((p) => p.agreement_id === a.id)
      .map((p) => `${p.sku_id}:${p.unit_code}`),
  );
}

function agreementSummary(s: State, a: Agreement): Schemas["PriceAgreementSummaryDto"] {
  const t = today();
  const c = agreementCustomer(a);
  const open = openChange(s, a);
  const priced = pricedPairs(s, a);
  const site = siteOf(a.branch_id)!;
  return {
    id: a.id,
    number: agreementCode(a.number),
    as_of: t,
    branch: siteDto(site),
    customer_id: c.id,
    customer_code: c.code,
    customer_name: c.name,
    customer_level: c.price_level,
    valid_from: a.valid_from,
    valid_to: a.valid_to,
    status: agreementStatus(s, a, t),
    line_count: priced.size > 0 ? priced.size : (open?.lines.length ?? 0),
    open_amendment: priced.size > 0 && !!open,
    open_change_id: open?.id ?? null,
    open_change_number: open?.number ?? null,
    created_at: a.created_at,
    created_by: a.created_by,
    updated_at: [
      a.updated_at,
      ...s.changes.filter((x) => x.agreement_id === a.id).map((x) => x.decided_at ?? x.updated_at),
    ]
      .sort()
      .at(-1)!,
  };
}

function agreementSku(skuId: string): Schemas["AgreementSkuDto"] {
  const info = skuInfo(skuId);
  return {
    sku_id: skuId,
    sku_label: info?.sku.display_label ?? "",
    stock_code: info?.sku.stock_code ?? "",
    product_id: info?.sku.product_id ?? "",
    product_label: info?.product_label ?? "",
  };
}

function agreementDto(s: State, a: Agreement, me: Me): Schemas["PriceAgreementDto"] {
  const finance = costReader(me);
  const t = today();
  const asOf = t < a.valid_from ? a.valid_from : t > a.valid_to ? a.valid_to : t;
  const c = agreementCustomer(a);
  const seller = sellerAt(a.branch_id);
  const settings = effective(s)?.value;
  const check = (skuId: string, unit: string, price: string) => {
    const base = saleUnits(skuId).find((u) => u.unit_code === unit)?.base_quantity ?? 1;
    const avg = s.costs.get(skuId)?.average_cost ?? null;
    return {
      base,
      figures: finance ? figures(checkPrice(price, avg, base, settings, seller)) : null,
    };
  };
  const pairs = [...pricedPairs(s, a)].map((k) => k.split(":") as [string, string]);
  const lines = pairs
    .map(([skuId, unit]) => [skuId, unit, agreementPrice(s, a, skuId, unit, asOf)] as const)
    .filter((x): x is readonly [string, string, Price] => !!x[2])
    .map(([skuId, unit, p]): Schemas["AgreementLineDto"] => {
      const list = inForce(s, skuId, c.price_level, unit, asOf, a.branch_id);
      const { base, figures: f } = check(skuId, unit, p.price);
      return {
        sku: agreementSku(skuId),
        unit_code: unit,
        base_quantity: base,
        agreed_price: p.price,
        effective_from: p.effective_from,
        price_change_id: p.price_change_id,
        price_change_number: p.price_change_number,
        list_price: list?.price ?? null,
        list_source: list ? (list.branch_id ? "branch" : "organization") : null,
        figures: f,
      };
    });
  const open = openChange(s, a);
  const pending =
    finance && open
      ? open.lines.map((l): Schemas["AgreementPendingLineDto"] => {
          const { base, figures: f } = check(l.sku_id, l.unit_code, l.price);
          return {
            sku: agreementSku(l.sku_id),
            unit_code: l.unit_code,
            base_quantity: base,
            proposed_price: l.price,
            list_price:
              inForce(s, l.sku_id, c.price_level, l.unit_code, asOf, a.branch_id)?.price ?? null,
            figures: f,
          };
        })
      : [];
  const changes = finance
    ? s.changes
        .filter((x) => x.agreement_id === a.id)
        .sort((x, y) => y.number - x.number)
        .map((x): Schemas["AgreementChangeDto"] => ({
          id: x.id,
          number: x.number,
          status: x.status,
          effective_from: x.effective_from,
          reason: x.reason,
          line_count: x.lines.length,
          below_minimum_overridden: x.below_minimum_overridden,
          created_at: x.created_at,
          created_by_name: nameOf(x.created_by) ?? "",
          decided_at: x.decided_at,
          decided_by_name: nameOf(x.decided_by),
        }))
    : [];
  return { ...agreementSummary(s, a), prices_as_of: asOf, lines, pending_lines: pending, changes };
}

/** Quoters read agreements at the sites where they quote; finance and approvers everywhere. */
const readsAgreement = (me: Me, a: Agreement) =>
  costReader(me) || can(me, "pricing.quote", a.branch_id);

type AgreementLineInput = { sku_id?: string; unit_code?: string; price?: string };

function agreementLines(
  input: AgreementLineInput[] | undefined,
  level: Level,
  rounding: Values["rounding"],
  errors: FieldErr[],
): Line[] {
  if (!input || input.length < 1 || input.length > 5000) {
    errors.push({ field: "lines", message: "1-5000 prices" });
    return [];
  }
  const seen = new Set<string>();
  const out: Line[] = [];
  input.forEach((l, i) => {
    const info = skuInfo(l.sku_id ?? "");
    if (!info || info.sku.status !== "approved") {
      errors.push({ field: `lines[${i}].sku_id`, message: "is not an approved SKU" });
      return;
    }
    const unit = saleUnits(info.sku.id).find(
      (u) => u.unit_code === (l.unit_code ?? "").toLowerCase(),
    );
    if (!unit)
      errors.push({ field: `lines[${i}].unit_code`, message: "is not a unit this SKU is sold in" });
    const key = `${info.sku.id}:${unit?.unit_code}`;
    if (unit && seen.has(key))
      errors.push({ field: `lines[${i}]`, message: "repeats a SKU and unit" });
    seen.add(key);
    const pe = priceError(l.price ?? "");
    if (pe) errors.push({ field: `lines[${i}].price`, message: pe });
    const rounded = pe ? null : roundPrice(l.price!, rounding);
    if (unit && rounded && rounded !== "0.00")
      out.push({
        sku_id: info.sku.id,
        level,
        unit_code: unit.unit_code,
        requested_price: roundPrice(l.price!, "half_up_cent")!,
        price: rounded,
      });
  });
  return out;
}

/** Agreements active today for a customer that `me` reads (the hub summary's count); null
 * when they read no agreements. */
export function activeAgreementCount(me: Me, customerId: string): number | null {
  if (!costReader(me) && !can(me, "pricing.quote")) return null;
  const s = state();
  const t = today();
  return s.agreements.filter(
    (a) =>
      a.customer_id === customerId &&
      readsAgreement(me, a) &&
      agreementStatus(s, a, t) === "active",
  ).length;
}

const agreementHandlers = [
  http.get("*/api/v1/price-agreements", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!costReader(me) && !can(me, "pricing.quote"))
      return err(403, "FORBIDDEN", "pricing.manage, pricing.approve or pricing.quote is required");
    const url = new URL(request.url);
    const status = url.searchParams.get("status");
    const branch = url.searchParams.get("branch_id");
    const customer = url.searchParams.get("customer_id");
    const ending = url.searchParams.get("ending_within_days");
    const s = state();
    const t = today();
    const items = s.agreements
      .filter((a) => readsAgreement(me, a))
      .map((a) => agreementSummary(s, a))
      .filter(
        (a) =>
          (!status || a.status === status) &&
          (!branch || a.branch.branch_id === branch) &&
          (!customer || a.customer_id === customer) &&
          (ending == null ||
            ((a.status === "active" || a.status === "scheduled") &&
              a.valid_to <= addDays(t, Number(ending)))),
      )
      .sort((a, b) => b.number.localeCompare(a.number));
    return HttpResponse.json({ items } satisfies Schemas["PriceAgreementList"]);
  }),

  http.get("*/api/v1/price-agreements/:id", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const s = state();
    const a = s.agreements.find((x) => x.id === params.id);
    if (!a) return err(404, "NOT_FOUND", "no such agreement");
    if (!readsAgreement(me, a))
      return err(403, "FORBIDDEN", "pricing.manage, pricing.approve or pricing.quote is required");
    return HttpResponse.json(agreementDto(s, a, me));
  }),

  http.post("*/api/v1/price-agreements", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    const input = (await request.json()) as {
      customer_id?: string;
      branch_id?: string;
      valid_from?: string;
      valid_to?: string;
      reason?: string;
      lines?: AgreementLineInput[];
    };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const s = state();
      const e = effective(s);
      if (!e)
        return body(409, "PRICING_SETTINGS_NOT_APPROVED", "no pricing setting is approved yet");
      const errors: FieldErr[] = [];
      const customer = customerForPricing(input.customer_id ?? "");
      if (!customer) errors.push({ field: "customer_id", message: "no such customer" });
      const site = siteOf(input.branch_id);
      if (!site) errors.push({ field: "branch_id", message: "no such site" });
      const from = dateError(input.valid_from, errors);
      if (from && errors.at(-1)?.field === "effective_from") errors.at(-1)!.field = "valid_from";
      const to = input.valid_to ?? "";
      if (!/^\d{4}-\d{2}-\d{2}$/.test(to))
        errors.push({ field: "valid_to", message: "a date, YYYY-MM-DD" });
      else if (from && to < from)
        errors.push({ field: "valid_to", message: "is before valid_from" });
      const reason = reasonError("reason", input.reason, errors);
      const lines = agreementLines(
        input.lines,
        customer?.price_level ?? "wholesale",
        e.value.rounding,
        errors,
      );
      if (errors.length || !customer || !site || !from || !reason)
        return body(422, "VALIDATION_FAILED", "request validation failed", errors);
      const clash = s.agreements.find(
        (a) =>
          a.customer_id === customer.id &&
          a.branch_id === site.id &&
          holdsPeriod(s, a) &&
          a.valid_from <= to &&
          from <= a.valid_to,
      );
      if (clash)
        return body(
          409,
          "AGREEMENT_OVERLAPS",
          `${agreementCode(clash.number)} already covers ${clash.valid_from} to ${clash.valid_to} for this customer at ${site.name}`,
        );
      const at = new Date().toISOString();
      const a: Agreement = {
        id: nextId(),
        number: Math.max(0, ...s.agreements.map((x) => x.number)) + 1,
        customer_id: customer.id,
        branch_id: site.id,
        valid_from: from,
        valid_to: to,
        created_by: me.user_id,
        created_at: at,
        updated_at: at,
      };
      s.agreements.push(a);
      const c = agreementChange(s, a, customer.price_level, from, reason, [], me.user_id, at);
      c.lines = lines;
      return { status: 201, body: changeDto(s, c) };
    });
  }),

  http.post("*/api/v1/price-agreements/:id/changes", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    const input = (await request.json()) as {
      effective_from?: string;
      reason?: string;
      lines?: AgreementLineInput[];
    };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const s = state();
      const a = s.agreements.find((x) => x.id === params.id);
      if (!a) return body(404, "NOT_FOUND", "no such agreement");
      const e = effective(s);
      if (!e)
        return body(409, "PRICING_SETTINGS_NOT_APPROVED", "no pricing setting is approved yet");
      const open = openChange(s, a);
      if (open)
        return body(
          409,
          "INVALID_STATE",
          `PCR-${String(open.number).padStart(5, "0")} is open on this agreement: decide or withdraw it first`,
        );
      const errors: FieldErr[] = [];
      const date = dateError(input.effective_from, errors);
      if (date && date > a.valid_to)
        errors.push({
          field: "effective_from",
          message: `is after the agreement ends (${a.valid_to})`,
        });
      if (date && date < a.valid_from)
        errors.push({
          field: "effective_from",
          message: `is before the agreement starts (${a.valid_from})`,
        });
      const reason = reasonError("reason", input.reason, errors);
      const customer = agreementCustomer(a);
      const lines = agreementLines(input.lines, customer.price_level, e.value.rounding, errors);
      if (errors.length || !date || !reason)
        return body(422, "VALIDATION_FAILED", "request validation failed", errors);
      const at = new Date().toISOString();
      const c = agreementChange(s, a, customer.price_level, date, reason, [], me.user_id, at);
      c.lines = lines;
      a.updated_at = at;
      return { status: 201, body: changeDto(s, c) };
    });
  }),

  http.get("*/api/v1/customers/:id/prices", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const url = new URL(request.url);
    const branch = url.searchParams.get("branch_id");
    const skuId = url.searchParams.get("sku_id");
    if (!branch || !skuId)
      return err(422, "VALIDATION_FAILED", "sku_id and branch_id are required");
    if (!costReader(me) && !can(me, "pricing.quote", branch))
      return err(403, "FORBIDDEN", "pricing.quote at the branch is required");
    const customer = customerForPricing(String(params.id));
    if (!customer) return err(404, "NOT_FOUND", "customer not found");
    const site = siteOf(branch);
    if (!site) return err(404, "NOT_FOUND", "no such site");
    const info = skuInfo(skuId);
    if (!info) return err(404, "NOT_FOUND", "no such SKU");
    const s = state();
    const day = url.searchParams.get("date") ?? today();
    const mine = s.agreements.filter(
      (a) => a.customer_id === customer.id && a.branch_id === site.id,
    );
    return HttpResponse.json({
      customer_id: customer.id,
      customer_code: customer.code,
      customer_name: customer.name,
      price_level: customer.price_level,
      branch: siteDto(site),
      date: day,
      sku: agreementSku(info.sku.id),
      units: saleUnits(info.sku.id).map((u): Schemas["CustomerUnitPriceDto"] => {
        for (const a of mine) {
          const p = agreementPrice(s, a, info.sku.id, u.unit_code, day);
          if (p)
            return {
              unit_code: u.unit_code,
              unit_name: u.unit_code,
              base_quantity: u.base_quantity,
              price: p.price,
              source: "agreement",
              source_label: agreementCode(a.number),
              agreement_id: a.id,
              effective_from: p.effective_from,
              price_change_number: p.price_change_number,
            };
        }
        const p = inForce(s, info.sku.id, customer.price_level, u.unit_code, day, site.id);
        return {
          unit_code: u.unit_code,
          unit_name: u.unit_code,
          base_quantity: u.base_quantity,
          price: p?.price ?? null,
          source: p ? (p.branch_id ? "branch" : "organization") : null,
          source_label: p ? (p.branch_id ? `${site.name} list` : "Organization list") : null,
          agreement_id: null,
          effective_from: p?.effective_from ?? null,
          price_change_number: p?.price_change_number || null,
        };
      }),
    } satisfies Schemas["CustomerPricesDto"]);
  }),
];

/** What the customer pays for one sale unit at a site today (agreement → branch → organization
 * list; BD-55: no retail fallback), for the sales orders mock; null when the unit has no price. */
export function customerUnitPrice(
  customerId: string,
  skuId: string,
  unitCode: string,
  siteId: string,
): { price: string; source: "agreement" | "branch" | "organization"; label: string } | null {
  const customer = customerForPricing(customerId);
  const site = siteOf(siteId);
  if (!customer || !site) return null;
  const s = state();
  const day = today();
  for (const a of s.agreements.filter(
    (x) => x.customer_id === customer.id && x.branch_id === site.id,
  )) {
    const p = agreementPrice(s, a, skuId, unitCode, day);
    if (p) return { price: p.price, source: "agreement", label: agreementCode(a.number) };
  }
  const p = inForce(s, skuId, customer.price_level, unitCode, day, site.id);
  if (!p) return null;
  return p.branch_id
    ? { price: p.price, source: "branch", label: `${site.name} list` }
    : { price: p.price, source: "organization", label: "Organization list" };
}

/** The sale units of a SKU with their base quantity (sales orders mock). */
export function saleUnitsOf(skuId: string): Array<{ unit_code: string; base_quantity: number }> {
  return saleUnits(skuId);
}

export const pricingHandlers = [
  ...agreementHandlers,
  http.get("*/api/v1/settings/pricing", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!costReader(me))
      return err(403, "FORBIDDEN", "pricing.manage or pricing.approve is required");
    const s = state();
    const e = effective(s);
    return HttpResponse.json({
      effective: e ? proposalDto(e) : null,
      pending: s.proposals
        .filter((p) => p.status === "draft" || p.status === "submitted")
        .map(proposalDto),
    } satisfies Schemas["PricingSettingsDto"]);
  }),

  http.get("*/api/v1/settings/pricing/history", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!costReader(me))
      return err(403, "FORBIDDEN", "pricing.manage or pricing.approve is required");
    const items = [...state().proposals].sort((a, b) => b.number - a.number).map(proposalDto);
    return HttpResponse.json(
      page(items, new URL(request.url)) satisfies Schemas["PricingProposalPage"],
    );
  }),

  http.post("*/api/v1/settings/pricing/proposals", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    const input = (await request.json()) as { value?: Partial<Values>; comment?: string };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const s = state();
      const errors: FieldErr[] = [];
      const value = valuesErrors(input.value, errors);
      const comment = reasonError("comment", input.comment, errors);
      if (!value || !comment)
        return body(422, "VALIDATION_FAILED", "request validation failed", errors);
      if (s.proposals.some((p) => p.status === "draft" || p.status === "submitted"))
        return body(409, "PROPOSAL_PENDING", "a pricing proposal is already under way");
      const at = new Date().toISOString();
      const p: Proposal = {
        id: nextId(),
        number: s.proposals.length + 1,
        status: "draft",
        value,
        comment,
        version: 1,
        created_by: me.user_id,
        created_at: at,
        updated_by: me.user_id,
        updated_at: at,
        submitted_by: null,
        submitted_at: null,
        decided_by: null,
        decided_at: null,
        decision_comment: null,
        effective_from: null,
        replaces_id: null,
      };
      s.proposals.push(p);
      return { status: 201, body: proposalDto(p) };
    });
  }),

  http.get("*/api/v1/settings/pricing/proposals/:id", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!costReader(me))
      return err(403, "FORBIDDEN", "pricing.manage or pricing.approve is required");
    const p = state().proposals.find((x) => x.id === params.id);
    return p ? HttpResponse.json(proposalDto(p)) : err(404, "NOT_FOUND", "no such proposal");
  }),

  http.patch("*/api/v1/settings/pricing/proposals/:id", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    const p = state().proposals.find((x) => x.id === params.id);
    if (!p) return err(404, "NOT_FOUND", "no such proposal");
    const input = (await request.json()) as {
      expected_version?: number;
      value?: Partial<Values>;
      comment?: string;
    };
    if (p.status !== "draft") return err(409, "INVALID_STATE", "only a draft is edited");
    if (input.expected_version !== p.version)
      return err(409, "VERSION_CONFLICT", "the proposal changed");
    const errors: FieldErr[] = [];
    const value = input.value ? valuesErrors(input.value, errors) : null;
    const comment = input.comment != null ? reasonError("comment", input.comment, errors) : null;
    if (errors.length) return err(422, "VALIDATION_FAILED", "request validation failed", errors);
    if (value) p.value = value;
    if (comment) p.comment = comment;
    p.version += 1;
    p.updated_by = me.user_id;
    p.updated_at = new Date().toISOString();
    return HttpResponse.json(proposalDto(p));
  }),

  http.post("*/api/v1/settings/pricing/proposals/:id/:step", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const step = String(params.step);
    if (!NEXT[step]) return err(404, "NOT_FOUND", "no such step");
    const decision = step === "approve" || step === "reject";
    if (!can(me, decision ? "pricing.approve" : "pricing.manage"))
      return err(
        403,
        "FORBIDDEN",
        `${decision ? "pricing.approve" : "pricing.manage"} is required`,
      );
    const input = (await request.json()) as Record<string, unknown> & { comment?: string | null };
    // Like the API (deny_unknown_fields): the body is `{ comment }` only, with no version.
    const unknown = Object.keys(input).filter((k) => k !== "comment");
    if (unknown.length)
      return err(
        422,
        "VALIDATION_FAILED",
        "request validation failed",
        unknown.map((field) => ({ field, message: "unknown field" })),
      );
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const s = state();
      const p = s.proposals.find((x) => x.id === params.id);
      if (!p) return body(404, "NOT_FOUND", "no such proposal");
      const next = NEXT[step]![p.status];
      if (!next) return body(409, "INVALID_STATE", `a ${p.status} proposal can't be ${step}ed`);
      if (decision && isMaker(p, me.user_id))
        return body(403, "SELF_APPROVAL", "you drafted, edited or submitted this proposal");
      const comment = (input.comment ?? "").trim();
      if (step === "reject" && !comment)
        return body(422, "VALIDATION_FAILED", "request validation failed", [
          { field: "comment", message: "is required to reject" },
        ]);
      const at = new Date().toISOString();
      if (step === "submit") {
        p.submitted_by = me.user_id;
        p.submitted_at = at;
      } else {
        p.decided_by = me.user_id;
        p.decided_at = at;
        p.decision_comment = comment || null;
      }
      if (step === "approve") {
        p.replaces_id = effective(s)?.id ?? null;
        p.effective_from = at;
      }
      p.status = next;
      p.version += 1;
      return { status: 200, body: proposalDto(p) };
    });
  }),

  http.get("*/api/v1/skus/:skuId/cost", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!costReader(me))
      return err(403, "FORBIDDEN", "pricing.manage or pricing.approve is required");
    const info = skuInfo(String(params.skuId));
    if (!info) return err(404, "NOT_FOUND", "no such SKU");
    return HttpResponse.json(costDto(state(), info.sku.id) satisfies Schemas["SkuCostDto"]);
  }),

  http.get("*/api/v1/skus/:skuId/prices", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branch = new URL(request.url).searchParams.get("branch_id");
    const finance = costReader(me);
    // Without a branch, pricing.quote anywhere will do; at a branch, it must be held there.
    if (!finance && !can(me, "pricing.quote", branch))
      return err(
        403,
        "FORBIDDEN",
        "pricing.manage, pricing.approve or pricing.quote at the branch is required",
      );
    const info = skuInfo(String(params.skuId));
    if (!info) return err(404, "NOT_FOUND", "no such SKU");
    const site = branch ? siteOf(branch) : null;
    if (branch && !site) return err(404, "NOT_FOUND", "no such branch");
    const s = state();
    const t = today();
    const e = effective(s);
    const avg = s.costs.get(info.sku.id)?.average_cost ?? null;
    const units = saleUnits(info.sku.id);
    const seller = sellerAt(branch);
    const current = pricesAt(s, info.sku.id, t, branch);
    const lists = (p: Price) =>
      p.branch_id === null || (seller === "branch" && p.branch_id === branch);
    return HttpResponse.json({
      sku_id: info.sku.id,
      sku_label: info.sku.display_label,
      stock_code: info.sku.stock_code,
      product_id: info.sku.product_id,
      product_label: info.product_label,
      as_of: t,
      branch_id: branch,
      branch: site ? siteDto(site) : null,
      seller,
      units: units.map((u) => ({
        unit_code: u.unit_code,
        unit_name: u.unit_code,
        base_quantity: u.base_quantity,
        unit_cost: finance ? unitCost(avg, u.base_quantity) : null,
      })),
      cost: finance ? costDto(s, info.sku.id) : null,
      settings: finance ? (e?.value ?? null) : null,
      settings_version_id: finance ? (e?.id ?? null) : null,
      in_force: current.map((p) => priceDto(s, p, finance, seller)),
      scheduled: s.prices
        .filter((p) => p.sku_id === info.sku.id && p.effective_from > t && lists(p))
        .sort((a, b) => a.effective_from.localeCompare(b.effective_from))
        .map((p) => priceDto(s, p, finance, seller)),
    } satisfies Schemas["SkuPricesDto"]);
  }),

  http.get("*/api/v1/skus/:skuId/branch-prices", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const finance = costReader(me);
    if (!finance && !can(me, "pricing.quote"))
      return err(403, "FORBIDDEN", "pricing.manage, pricing.approve or pricing.quote is required");
    const info = skuInfo(String(params.skuId));
    if (!info) return err(404, "NOT_FOUND", "no such SKU");
    const s = state();
    const t = today();
    return HttpResponse.json({
      sku_id: info.sku.id,
      sku_label: info.sku.display_label,
      stock_code: info.sku.stock_code,
      product_label: info.product_label,
      cost: finance ? costDto(s, info.sku.id) : null,
      sites: sitesFor(me).map((b) => ({
        branch: siteDto(b),
        seller: sellerAt(b.id),
        as_of: t,
        prices: pricesAt(s, info.sku.id, t, b.id).map((p) =>
          priceDto(s, p, finance, sellerAt(b.id)),
        ),
      })),
    } satisfies Schemas["BranchPricesDto"]);
  }),

  http.get("*/api/v1/price-lists", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const finance = costReader(me);
    const url = new URL(request.url);
    const q = url.searchParams;
    const branch = q.get("branch_id");
    if (!finance && !can(me, "pricing.quote", branch))
      return err(403, "FORBIDDEN", "pricing.manage, pricing.approve or pricing.quote is required");
    const flag = (k: string) => q.get(k) === "true";
    if (!finance && (flag("below_minimum") || flag("margin_flagged")))
      return err(403, "FORBIDDEN", "filtering by cost needs pricing.manage or pricing.approve");
    const level = (q.get("level") ?? "wholesale") as Level;
    const readable = sitesFor(me);
    const shown = branch ? readable.filter((b) => b.id === branch) : readable;
    if (branch && !shown.length) return err(404, "NOT_FOUND", "no such branch");
    const s = state();
    const t = today();
    const e = finance ? effective(s) : undefined;
    const skus = [...new Set(s.prices.map((p) => p.sku_id))]
      .map((id) => skuInfo(id))
      .filter((i): i is NonNullable<typeof i> => !!i)
      .sort((a, b) => a.sku.stock_code.localeCompare(b.sku.stock_code));
    const rows: Schemas["PriceListRowDto"][] = [];
    for (const info of skus)
      for (const u of saleUnits(info.sku.id)) {
        const org = inForce(s, info.sku.id, level, u.unit_code, t);
        for (const b of shown) {
          const p = inForce(s, info.sku.id, level, u.unit_code, t, b.id);
          if (!p) continue;
          const avg = s.costs.get(info.sku.id)?.average_cost ?? null;
          rows.push({
            sku_id: info.sku.id,
            product_id: info.sku.product_id,
            stock_code: info.sku.stock_code,
            sku_label: info.sku.display_label,
            product_label: info.product_label,
            unit_code: p.unit_code,
            base_quantity: p.base_quantity,
            branch: siteDto(b),
            source: p.branch_id ? "branch" : "organization",
            price: p.price,
            organization_price: org?.price ?? null,
            effective_from: p.effective_from,
            price_change_number: p.price_change_number,
            figures: finance
              ? figures(checkPrice(p.price, avg, p.base_quantity, e?.value, sellerAt(b.id)))
              : null,
          });
        }
      }
    const below = (r: Schemas["PriceListRowDto"]) => !!r.figures && needsOverride(r.figures);
    const flagged = (r: Schemas["PriceListRowDto"]) => r.figures?.margin_flagged === true;
    const counts = {
      branch_prices: rows.filter((r) => r.source === "branch").length,
      below_minimum: finance ? rows.filter(below).length : null,
      margin_flagged: finance ? rows.filter(flagged).length : null,
    };
    const kept = rows.filter(
      (r) =>
        (!flag("branch_only") || r.source === "branch") &&
        (!flag("below_minimum") || below(r)) &&
        (!flag("margin_flagged") || flagged(r)),
    );
    const offset = Number(q.get("offset") ?? 0);
    const limit = Math.min(200, Math.max(1, Number(q.get("limit") ?? 50)));
    const items = kept.slice(offset, offset + limit);
    return HttpResponse.json({
      level,
      as_of: t,
      sites: readable.map(siteDto),
      settings: e?.value ?? null,
      items,
      total: kept.length,
      next_offset: offset + items.length < kept.length ? offset + items.length : null,
      counts,
    } satisfies Schemas["PriceListPageDto"]);
  }),

  http.get("*/api/v1/skus/:skuId/prices/history", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!costReader(me) && !can(me, "pricing.quote"))
      return err(403, "FORBIDDEN", "pricing.manage, pricing.approve or pricing.quote is required");
    const url = new URL(request.url);
    const level = url.searchParams.get("level");
    const unit = url.searchParams.get("unit_code");
    const list = url.searchParams.get("branch_id");
    const s = state();
    const items = s.prices
      .filter(
        (p) =>
          p.sku_id === params.skuId &&
          p.branch_id === (list || null) &&
          (!level || p.level === level) &&
          (!unit || p.unit_code === unit),
      )
      .sort((a, b) => b.effective_from.localeCompare(a.effective_from))
      .map((p) => priceDto(s, p, false));
    return HttpResponse.json(page(items, url) satisfies Schemas["SkuPricePage"]);
  }),

  http.get("*/api/v1/price-changes", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!costReader(me))
      return err(403, "FORBIDDEN", "pricing.manage or pricing.approve is required");
    const url = new URL(request.url);
    const status = url.searchParams.get("status");
    const sku = url.searchParams.get("sku_id");
    const branch = url.searchParams.get("branch_id");
    const agreement = url.searchParams.get("agreement_id");
    const s = state();
    // The mock lists an agreement's requests only when asked for that agreement.
    const items = s.changes
      .filter(
        (c) =>
          (agreement ? c.agreement_id === agreement : !c.agreement_id) &&
          (!status || c.status === status) &&
          (!sku || c.sku_id === sku || c.lines.some((l) => l.sku_id === sku)) &&
          (!branch || c.branch_id === branch),
      )
      .sort((a, b) => b.number - a.number)
      .map((c) => summaryDto(s, c));
    return HttpResponse.json({
      ...page(items, url),
      as_of: today(),
    } satisfies Schemas["PriceChangePage"]);
  }),

  http.post("*/api/v1/price-changes", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    const input = (await request.json()) as {
      sku_id?: string;
      branch_id?: string | null;
      effective_from?: string;
      reason?: string;
      lines?: Input[];
    };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const s = state();
      const info = skuInfo(input.sku_id ?? "");
      if (!info) return body(404, "NOT_FOUND", "no such SKU");
      if (info.sku.status !== "approved")
        return body(409, "INVALID_STATE", `SKU ${info.sku.stock_code} is ${info.sku.status}`);
      const e = effective(s);
      if (!e)
        return body(409, "PRICING_SETTINGS_NOT_APPROVED", "no pricing setting is approved yet");
      const errors: FieldErr[] = [];
      const branch = input.branch_id ?? null;
      const site = branch ? siteOf(branch) : null;
      if (branch && !site) return body(404, "NOT_FOUND", "no such branch");
      if (site?.kind === "main_warehouse")
        errors.push({
          field: "branch_id",
          message:
            "the main warehouse sells from the organization list: leave branch_id out to change it",
        });
      const date = dateError(input.effective_from, errors);
      const reason = reasonError("reason", input.reason, errors);
      const lines = linesFrom(info.sku.id, input.lines, e.value.rounding, errors);
      if (!errors.length && date) refuseUnchanged(s, date, lines, errors, branch);
      if (errors.length || !date || !reason)
        return body(422, "VALIDATION_FAILED", "request validation failed", errors);
      const c = change(
        s,
        info.sku.id,
        date,
        reason,
        [],
        me.user_id,
        new Date().toISOString(),
        branch,
      );
      c.lines = lines;
      return { status: 201, body: changeDto(s, c) };
    });
  }),

  http.get("*/api/v1/price-changes/:id", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!costReader(me))
      return err(403, "FORBIDDEN", "pricing.manage or pricing.approve is required");
    const s = state();
    const c = s.changes.find((x) => x.id === params.id);
    return c ? HttpResponse.json(changeDto(s, c)) : err(404, "NOT_FOUND", "no such price change");
  }),

  http.patch("*/api/v1/price-changes/:id", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    const s = state();
    const c = s.changes.find((x) => x.id === params.id);
    if (!c) return err(404, "NOT_FOUND", "no such price change");
    const input = (await request.json()) as {
      expected_version?: number;
      effective_from?: string | null;
      reason?: string | null;
      lines?: Input[] | null;
    };
    const e = effective(s);
    if (!e) return err(409, "PRICING_SETTINGS_NOT_APPROVED", "no pricing setting is approved yet");
    if (c.status !== "draft") return err(409, "INVALID_STATE", "only a draft is edited");
    if (input.expected_version !== c.version)
      return err(409, "VERSION_CONFLICT", "the price change changed");
    const errors: FieldErr[] = [];
    const date = input.effective_from != null ? dateError(input.effective_from, errors) : null;
    const reason = input.reason != null ? reasonError("reason", input.reason, errors) : null;
    // An imported request's lines are not edited one by one (like the API).
    if (input.lines != null && !c.sku_id)
      errors.push({
        field: "lines",
        message:
          "an imported request's prices are not edited here: withdraw it and import the file again",
      });
    const lines =
      input.lines != null && c.sku_id
        ? linesFrom(c.sku_id, input.lines, e.value.rounding, errors)
        : null;
    if (!errors.length && (date || lines))
      refuseUnchanged(s, date ?? c.effective_from, lines ?? c.lines, errors, c.branch_id);
    if (errors.length) return err(422, "VALIDATION_FAILED", "request validation failed", errors);
    if (date) c.effective_from = date;
    if (reason) c.reason = reason;
    if (lines) c.lines = lines;
    c.version += 1;
    c.updated_by = me.user_id;
    c.updated_at = new Date().toISOString();
    return HttpResponse.json(changeDto(s, c));
  }),

  http.post("*/api/v1/price-changes/:id/:step", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const step = String(params.step);
    if (!NEXT[step]) return err(404, "NOT_FOUND", "no such step");
    const decision = step === "approve" || step === "reject";
    if (!can(me, decision ? "pricing.approve" : "pricing.manage"))
      return err(
        403,
        "FORBIDDEN",
        `${decision ? "pricing.approve" : "pricing.manage"} is required`,
      );
    const input = (await request.json()) as {
      expected_version?: number;
      comment?: string | null;
      override_below_minimum?: boolean;
    };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const s = state();
      const c = s.changes.find((x) => x.id === params.id);
      if (!c) return body(404, "NOT_FOUND", "no such price change");
      const override = input.override_below_minimum === true;
      const comment = (input.comment ?? "").trim();
      if (override && step !== "approve")
        return body(422, "VALIDATION_FAILED", "request validation failed", [
          { field: "override_below_minimum", message: "is only given when approving" },
        ]);
      if ((step === "reject" || override) && !comment)
        return body(422, "VALIDATION_FAILED", "request validation failed", [
          { field: "comment", message: "is required" },
        ]);
      const next = NEXT[step]![c.status];
      if (!next) return body(409, "INVALID_STATE", `a ${c.status} price change can't be ${step}ed`);
      if (input.expected_version !== c.version)
        return body(409, "VERSION_CONFLICT", "the price change changed");
      if (decision && isMaker(c, me.user_id))
        return body(403, "SELF_APPROVAL", "you drafted, edited or submitted this price change");
      const at = new Date().toISOString();
      if (step === "approve") {
        const e = effective(s);
        if (!e)
          return body(409, "PRICING_SETTINGS_NOT_APPROVED", "no pricing setting is approved yet");
        if (c.effective_from < today())
          return body(409, "EFFECTIVE_DATE_PASSED", "the effective date has passed");
        const ag = c.agreement_id ? s.agreements.find((a) => a.id === c.agreement_id) : undefined;
        if (ag && c.effective_from > ag.valid_to)
          return body(409, "AGREEMENT_ENDED", `${agreementCode(ag.number)} ends ${ag.valid_to}`);
        const dto = changeDto(s, c);
        if (dto.needs_override && !override)
          return body(409, "BELOW_MINIMUM_MARKUP", "a price is under the minimum markup on cost");
        c.lines = c.lines.map((l, i) => ({
          ...l,
          approved_minimum_price: dto.lines[i]?.new.minimum_price ?? null,
          approved_below_minimum: dto.lines[i]?.new.below_minimum ?? null,
          approved_average_cost: s.costs.get(l.sku_id)?.average_cost ?? null,
        }));
        c.below_minimum_overridden = override && !!dto.needs_override;
        c.average_cost_at_decision = c.sku_id
          ? (s.costs.get(c.sku_id)?.average_cost ?? null)
          : null;
        c.settings_version_id = e.id;
        publish(s, c, me.user_id, at);
      }
      if (step === "submit") {
        c.submitted_by = me.user_id;
        c.submitted_at = at;
      } else {
        c.decided_by = me.user_id;
        c.decided_at = at;
        c.decision_comment = comment || null;
      }
      c.status = next;
      c.version += 1;
      return { status: 200, body: changeDto(s, c) };
    });
  }),
  http.get("*/api/v1/price-lists/export", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const q = new URL(request.url).searchParams;
    const branchId = q.get("branch_id");
    const finance = costReader(me);
    if (!finance && !can(me, "pricing.quote", branchId))
      return err(403, "FORBIDDEN", "pricing.manage, pricing.approve or pricing.quote is required");
    const levels: Level[] = q.get("level") ? [q.get("level") as Level] : ["wholesale", "retail"];
    let branch: (typeof SITES)[number] | null = null;
    if (!branchId) {
      if (!finance)
        return err(
          403,
          "FORBIDDEN",
          "exporting the organization list needs pricing.manage or pricing.approve",
        );
    } else {
      branch = sitesFor(me).find((b) => b.id === branchId) ?? null;
      if (!branch) return err(404, "NOT_FOUND", "no such branch");
      if (branch.kind === "main_warehouse")
        return err(422, "VALIDATION_FAILED", "request validation failed", [
          {
            field: "branch_id",
            message: "the main warehouse sells from the organization list: export that instead",
          },
        ]);
    }
    const s = state();
    return csvFile(
      `prices-${branch?.code ?? "ORG"}-${today()}.csv`,
      exportTable(s, branch, levels, finance),
    );
  }),

  http.get("*/api/v1/price-lists/template", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    return csvFile("price-import-template.csv", [[...IMPORT_COLUMNS]]);
  }),

  http.post("*/api/v1/price-lists/import/check", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    const q = new URL(request.url).searchParams;
    const res = checkImport(state(), me, q.get("file_name") ?? "", await request.text(), q);
    return HttpResponse.json(res.body as object, { status: res.status });
  }),

  http.post("*/api/v1/price-changes/import", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, "pricing.manage")) return err(403, "FORBIDDEN", "pricing.manage is required");
    const input = (await request.json()) as {
      branch_id?: string | null;
      effective_from?: string;
      reason?: string;
      lines?: Array<Input & { sku_id?: string }>;
    };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const s = state();
      const e = effective(s);
      if (!e)
        return body(409, "PRICING_SETTINGS_NOT_APPROVED", "no pricing setting is approved yet");
      const errors: FieldErr[] = [];
      const branch = input.branch_id ?? null;
      const site = branch ? siteOf(branch) : null;
      if (branch && !site) return body(404, "NOT_FOUND", "no such branch");
      if (site?.kind === "main_warehouse")
        errors.push({
          field: "branch_id",
          message:
            "the main warehouse sells from the organization list: leave branch_id out to change it",
        });
      const date = dateError(input.effective_from, errors);
      const reason = reasonError("reason", input.reason, errors);
      const raw = input.lines ?? [];
      if (raw.length < 1 || raw.length > MAX_IMPORT_ROWS)
        errors.push({ field: "lines", message: `1-${MAX_IMPORT_ROWS} prices` });
      const lines: Line[] = [];
      const seen = new Set<string>();
      raw.forEach((l, i) => {
        const info = skuInfo(l.sku_id ?? "");
        if (!info || info.sku.status !== "approved") {
          errors.push({ field: `lines[${i}].sku_id`, message: "is not an approved SKU" });
          return;
        }
        const one: Line[] = [];
        const lineErrors: FieldErr[] = [];
        const built = linesFrom(info.sku.id, [l], e.value.rounding, lineErrors);
        for (const fe of lineErrors)
          errors.push({
            field: fe.field.replace(/^lines\[0\]/, `lines[${i}]`),
            message: fe.message,
          });
        one.push(...built);
        for (const b of one) {
          const key = `${b.sku_id}:${b.level}:${b.unit_code}`;
          if (seen.has(key))
            errors.push({ field: `lines[${i}]`, message: "repeats a product, level and unit" });
          seen.add(key);
          lines.push(b);
        }
      });
      if (!errors.length && date) refuseUnchanged(s, date, lines, errors, branch);
      if (errors.length || !date || !reason)
        return body(422, "VALIDATION_FAILED", "request validation failed", errors);
      const c = change(s, "", date, reason, [], me.user_id, new Date().toISOString(), branch);
      c.sku_id = null;
      c.lines = lines;
      return { status: 201, body: changeDto(s, c) };
    });
  }),
];
