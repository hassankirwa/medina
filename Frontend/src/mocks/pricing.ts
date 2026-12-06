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
  level: Level;
  unit_code: string;
  requested_price: string;
  price: string;
  approved_minimum_price?: string | null;
  approved_below_minimum?: boolean | null;
}

interface Change {
  id: string;
  number: number;
  sku_id: string;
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
  const s: State = { proposals: [], changes: [], prices: [], costs: new Map(), keys: new Map() };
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
    number: s.changes.length + 1,
    sku_id: skuId,
    branch_id: branch,
    effective_from: effective,
    reason,
    lines: lines.map(([level, unit_code, price]) => ({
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
  const units = saleUnits(c.sku_id);
  for (const l of c.lines)
    s.prices.push({
      id: nextId(),
      sku_id: c.sku_id,
      branch_id: c.branch_id,
      level: l.level,
      unit_code: l.unit_code,
      base_quantity: units.find((u) => u.unit_code === l.unit_code)?.base_quantity ?? 1,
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
  skuId: string,
  day: string,
  lines: Array<{ level: Level; unit_code: string; price: string }>,
  errors: FieldErr[],
  branch: string | null = null,
) {
  lines.forEach((l, i) => {
    const now = inForce(s, skuId, l.level, l.unit_code, day, branch);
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
  return (branch && sellerAt(branch) === "branch" ? latest(branch) : undefined) ?? latest(null);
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
  const info = skuInfo(c.sku_id);
  const t = today();
  const settings = effective(s);
  const avg = s.costs.get(c.sku_id)?.average_cost ?? null;
  const units = saleUnits(c.sku_id);
  const seller = sellerAt(c.branch_id);
  const site = siteOf(c.branch_id);
  const lines = c.lines.map((l, i): Schemas["PriceChangeLineDto"] => {
    const base = units.find((u) => u.unit_code === l.unit_code)?.base_quantity ?? 1;
    const current = inForce(s, c.sku_id, l.level, l.unit_code, t, c.branch_id);
    return {
      line_no: i + 1,
      sku_id: c.sku_id,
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
      current_source: current ? (current.branch_id ? "branch" : "organization") : null,
      current_price_change_number: current?.price_change_number ?? null,
      change_percent: current ? changePercent(l.price, current.price) : null,
      now: current ? figures(checkPrice(current.price, avg, base, settings?.value, seller)) : null,
      new: figures(checkPrice(l.price, avg, base, settings?.value, seller)),
      approved_minimum_price: l.approved_minimum_price ?? null,
      approved_below_minimum: l.approved_below_minimum ?? null,
    };
  });
  return {
    id: c.id,
    number: c.number,
    status: c.status,
    version: c.version,
    branch: site ? siteDto(site) : null,
    seller,
    sku_id: c.sku_id,
    sku_label: info?.sku.display_label ?? "",
    stock_code: info?.sku.stock_code ?? "",
    product_id: info?.sku.product_id ?? "",
    product_label: info?.product_label ?? "",
    product_count: 1,
    effective_from: c.effective_from,
    reason: c.reason,
    as_of: t,
    lines,
    cost: costDto(s, c.sku_id),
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
    sku_count: 1,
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

// ----------------------------------------------------------------- handlers

export const pricingHandlers = [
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
    const s = state();
    const items = s.changes
      .filter(
        (c) =>
          (!status || c.status === status) &&
          (!sku || c.sku_id === sku) &&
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
      if (!errors.length && date) refuseUnchanged(s, info.sku.id, date, lines, errors, branch);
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
    const lines =
      input.lines != null ? linesFrom(c.sku_id, input.lines, e.value.rounding, errors) : null;
    if (!errors.length && (date || lines))
      refuseUnchanged(s, c.sku_id, date ?? c.effective_from, lines ?? c.lines, errors, c.branch_id);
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
        const dto = changeDto(s, c);
        if (dto.needs_override && !override)
          return body(409, "BELOW_MINIMUM_MARKUP", "a price is under the minimum markup on cost");
        c.lines = c.lines.map((l, i) => ({
          ...l,
          approved_minimum_price: dto.lines[i]?.new.minimum_price ?? null,
          approved_below_minimum: dto.lines[i]?.new.below_minimum ?? null,
        }));
        c.below_minimum_overridden = override && !!dto.needs_override;
        c.average_cost_at_decision = s.costs.get(c.sku_id)?.average_cost ?? null;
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
];
