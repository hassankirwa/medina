//! Mock stock counts (plan `stock-take`, ADR 0018) for mock mode and tests. Synthetic data
//! only. Seeded at Nairobi HQ: SC-MAIN-000001 posted (shelf A1, two variances), SC-MAIN-000002
//! cancelled, SC-MAIN-000003 waiting for review (main warehouse: a shortfall into reserved
//! stock, a line that moved since it was counted, a recount by the same person and found
//! stock), SC-MAIN-000004 counting and frozen (cold room); at Mombasa SC-MSA-000001 counting.
//!
//! It applies the rules the screens depend on: counters and reviewers at the site read
//! counts; counters (count.post only) count blind; cost readers among reviewers see value;
//! one open count per location + SKU (COUNT_SCOPE_OPEN); the expected quantity is the
//! balance when a line is saved; submit needs every line counted (COUNT_INCOMPLETE);
//! whoever counted or submitted never recounts or approves (SELF_APPROVAL); every variance
//! needs a reason; approval is refused while a line would cut into reserved stock
//! (RESERVED_SHORTFALL) and posts `count` postings into the stock ledger mock.
//!
//! In the browser the counts outlive a page load (session storage), so a count can pass from
//! its counter to its reviewer when the persona changes.

import { delay, http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { approvedSkuUnits, catalogueRecords } from "./catalogue";
import { branches, personas } from "./personas";
import { mockLocations } from "./procurement";
import { productCategoryId } from "./productsModule";
import { ensureLedger, onLedgerSeeded, recordCountPosting } from "./stockLedger";
import type { TaskSource } from "./taskSource";

type Bucket = Schemas["StockBucketDto"];
type Status = Schemas["CountStatusDto"];
type LineCount = Schemas["LineCountDto"];

const PETER = "00000000-0000-4000-8000-0000000000a4"; // warehouse@, counts blind
const DANIEL = "00000000-0000-4000-8000-0000000000ac"; // head.main@
const GRACE = "00000000-0000-4000-8000-0000000000a2"; // director@
const MARY = "00000000-0000-4000-8000-0000000000a5"; // head.a@ (Mombasa)
const MAIN = branches.main;
const MSA = branches.mombasa;
const STORAGE = "medina.mock.stockCounts";
const MAX_LINES = 20_000;

/** Average cost per base unit by stock code (KES), for cost readers' values. */
const COST: Record<string, string> = {
  "SKU-000001": "4.200000",
  "SKU-000101": "0.850000",
  "SKU-000102": "1.100000",
  "SKU-000103": "310.000000",
};

interface Stock {
  branch_id: string;
  location_id: string;
  sku_id: string;
  batch_id: string;
  lot: string;
  expires_on: string;
  bucket: Bucket;
  quantity: number;
  reserved: number;
  /** Orders holding the reserved units. */
  orders: string[];
}

interface Line {
  id: string;
  line_no: number;
  location_id: string;
  sku_id: string;
  batch_id: string | null;
  lot_number: string;
  expires_on: string;
  bucket: Bucket;
  on_sheet: boolean;
  round: number;
  counted_base: number | null;
  entered_quantity: number | null;
  entered_unit: string | null;
  counted_by: string | null;
  counted_at: string | null;
  previous_counter_id: string | null;
  expected_base: number | null;
  posted_quantity: number | null;
  history: LineCount[];
  reason: string | null;
  version: number;
}

interface Count {
  id: string;
  number: number;
  branch_id: string;
  reference: string;
  status: Status;
  all_locations: boolean;
  all_skus: boolean;
  location_ids: string[];
  sku_ids: string[];
  freeze: boolean;
  freeze_lifted_by: string | null;
  freeze_lifted_at: string | null;
  freeze_lift_reason: string | null;
  note: string | null;
  created_by: string;
  created_at: string;
  submitted_by: string | null;
  submitted_at: string | null;
  approved_by: string | null;
  approved_at: string | null;
  cancelled_by: string | null;
  cancelled_at: string | null;
  cancel_reason: string | null;
  posting_ids: string[];
  finance_entry_id: string | null;
  version: number;
  lines: Line[];
}

interface State {
  seq: number;
  counts: Count[];
  stock: Stock[];
  numbers: Record<string, number>;
  seededFor: string;
}

let db: State | null = null;
let persist = false;
const keys = new Map<string, { body: string; status: number; answer: unknown }>();

/** Mock mode in the browser: counts survive a page load, so personas can hand them over. */
export function persistStockCounts(): void {
  persist = true;
}

export function resetStockCounts(): void {
  db = null;
  keys.clear();
}

function save(): void {
  if (!persist || !db) return;
  try {
    window.sessionStorage.setItem(STORAGE, JSON.stringify(db));
  } catch {
    // Storage full or blocked: the counts simply start afresh on the next load.
  }
}

const id = (s: State) => `40000000-0000-4000-8000-${String(++s.seq).padStart(12, "0")}`;
const daysAgo = (n: number, hour = 9) => {
  const d = new Date();
  d.setUTCDate(d.getUTCDate() - n);
  d.setUTCHours(hour, 0, 0, 0);
  return d.toISOString();
};

interface SkuInfo {
  id: string;
  product_id: string;
  stock_code: string;
  label: string;
  base_unit: string;
}

function skus(): SkuInfo[] {
  return [...catalogueRecords().values()]
    .filter(
      (r): r is Extract<typeof r, { entity: "sku" }> =>
        r.entity === "sku" && r.status === "approved",
    )
    .map((r) => ({
      id: r.id,
      product_id: r.product_id,
      stock_code: r.stock_code,
      label: r.display_label,
      base_unit: r.base_unit,
    }));
}

const skuOf = (skuId: string) => skus().find((s) => s.id === skuId);

function countable(branchId: string) {
  return mockLocations().filter((l) => l.branch_id === branchId && l.location_type !== "transit");
}

function state(): State {
  // The seed's own SKUs and locations: approving another SKU in the session keeps the counts.
  const codes = ["SKU-000001", "SKU-000101", "SKU-000102", "SKU-000103"];
  const places = ["MAIN.WH", "MAIN.A1", "MAIN.COLD", "MSA.ST"];
  const list = skus();
  const stamp = [
    ...codes.map((c) => list.find((k) => k.stock_code === c)?.id ?? "-"),
    ...places.map((c) => mockLocations().find((l) => l.code === c)?.id ?? "-"),
  ].join(",");
  if (db && db.seededFor === stamp) return db;
  if (persist) {
    try {
      const raw = window.sessionStorage.getItem(STORAGE);
      const saved = raw ? (JSON.parse(raw) as State) : null;
      if (saved && saved.seededFor === stamp) return (db = saved);
    } catch {
      // Unreadable: seed afresh.
    }
  }
  db = seed(stamp);
  save();
  // The seeded posted count's postings: the ledger hook posts them as it seeds.
  ensureLedger();
  return db;
}

function seed(stamp: string): State {
  const s: State = { seq: 0, counts: [], stock: [], numbers: {}, seededFor: stamp };
  const code = (c: string) => skus().find((k) => k.stock_code === c);
  const loc = (c: string) => mockLocations().find((l) => l.code === c);
  const amox = code("SKU-000001");
  const para = code("SKU-000101");
  const metro = code("SKU-000102");
  const salbu = code("SKU-000103");
  const wh = loc("MAIN.WH");
  const a1 = loc("MAIN.A1");
  const cold = loc("MAIN.COLD");
  const msa = loc("MSA.ST");
  if (!amox || !para || !metro || !salbu || !wh || !a1 || !cold || !msa) return s;

  const stock = (
    branch: { id: string },
    location: { id: string },
    sku: SkuInfo,
    lot: string,
    expires_on: string,
    bucket: Bucket,
    quantity: number,
    reserved = 0,
    orders: string[] = [],
  ) => {
    const same = s.stock.find((x) => x.sku_id === sku.id && x.lot === lot);
    const row: Stock = {
      branch_id: branch.id,
      location_id: location.id,
      sku_id: sku.id,
      batch_id: same?.batch_id ?? id(s),
      lot,
      expires_on,
      bucket,
      quantity,
      reserved,
      orders,
    };
    s.stock.push(row);
    return row;
  };
  // Shelf A1 (counted and posted ten days ago).
  const a1Para = stock(MAIN, a1, para, "SYN-PA-2406", "2027-03-31", "available", 896);
  stock(MAIN, a1, para, "SYN-PA-2411", "2027-11-30", "available", 1500);
  const a1Metro = stock(MAIN, a1, metro, "SYN-MT-2310", "2026-10-31", "expired", 30);
  const a1Found = stock(MAIN, a1, metro, "SYN-MT-2402", "2027-02-28", "available", 200);
  // Main warehouse (waiting for review).
  const whAmox1 = stock(MAIN, wh, amox, "SYN-LOT-1", "2028-03-01", "available", 1200);
  const whAmox2 = stock(MAIN, wh, amox, "SYN-LOT-2", "2028-06-15", "quarantine", 100);
  const whPara1 = stock(MAIN, wh, para, "SYN-PA-2406", "2027-03-31", "available", 900, 300, [
    "SO-00012",
    "SO-00015",
  ]);
  // Sold from after it was counted: the balance moved.
  const whPara2 = stock(MAIN, wh, para, "SYN-PA-2411", "2027-11-30", "available", 1490);
  const whPara3 = stock(MAIN, wh, para, "SYN-PA-2411", "2027-11-30", "damaged", 20);
  const whSalbu = stock(MAIN, wh, salbu, "SYN-SB-2501", "2027-01-15", "available", 40);
  const whMetro = stock(MAIN, wh, metro, "SYN-MT-2310", "2026-10-31", "expired", 30);
  // Cold room (counting now, frozen).
  stock(MAIN, cold, salbu, "SYN-SB-2601", "2027-08-31", "available", 60);
  stock(MAIN, cold, amox, "SYN-LOT-3", "2028-09-30", "available", 400);
  const coldPara = stock(MAIN, cold, para, "SYN-PA-2501", "2027-05-31", "available", 300);
  // Mombasa store.
  stock(MSA, msa, para, "SYN-PA-2406", "2027-03-31", "available", 150);
  stock(MSA, msa, amox, "SYN-LOT-1", "2028-03-01", "available", 240);
  stock(MSA, msa, amox, "SYN-LOT-0", "2026-10-01", "expired", 30);

  const count = (
    branch: { id: string; code: string },
    o: Partial<Count> & { created_by: string; created_at: string },
  ): Count => {
    const n = (s.numbers[branch.id] ?? 0) + 1;
    s.numbers[branch.id] = n;
    const c: Count = {
      id: id(s),
      number: n,
      branch_id: branch.id,
      reference: `SC-${branch.code}-${String(n).padStart(6, "0")}`,
      status: "counting",
      all_locations: false,
      all_skus: true,
      location_ids: [],
      sku_ids: [],
      freeze: true,
      freeze_lifted_by: null,
      freeze_lifted_at: null,
      freeze_lift_reason: null,
      note: null,
      submitted_by: null,
      submitted_at: null,
      approved_by: null,
      approved_at: null,
      cancelled_by: null,
      cancelled_at: null,
      cancel_reason: null,
      posting_ids: [],
      finance_entry_id: null,
      version: 1,
      lines: [],
      ...o,
    };
    s.counts.push(c);
    return c;
  };
  const line = (
    c: Count,
    row: Stock,
    o: {
      counted?: number;
      expected?: number;
      by?: string;
      at?: string;
      unit?: [number, string];
      found?: boolean;
      newLot?: boolean;
      earlier?: Array<[number, string]>;
      reason?: string;
      posted?: boolean;
    } = {},
  ): Line => {
    const sku = skuOf(row.sku_id)!;
    const round = (o.earlier?.length ?? 0) + 1;
    const history: LineCount[] = (o.earlier ?? []).map(([q, by], i) => ({
      counted_at: o.at ?? c.created_at,
      counted_base: q,
      counted_by: by,
      counted_by_name: nameOf(by),
      entered_quantity: q,
      entered_unit: sku.base_unit,
      expected_base: o.expected ?? row.quantity,
      round: i + 1,
    }));
    const l: Line = {
      id: id(s),
      line_no: c.lines.length + 1,
      location_id: row.location_id,
      sku_id: row.sku_id,
      batch_id: o.newLot ? null : row.batch_id,
      lot_number: row.lot,
      expires_on: row.expires_on,
      bucket: row.bucket,
      on_sheet: !o.found,
      round,
      counted_base: null,
      entered_quantity: null,
      entered_unit: null,
      counted_by: null,
      counted_at: null,
      previous_counter_id: o.earlier?.at(-1)?.[1] ?? null,
      expected_base: null,
      posted_quantity: null,
      history,
      reason: o.reason ?? null,
      version: round,
    };
    if (o.counted != null) {
      const by = o.by ?? PETER;
      const at = o.at ?? c.created_at;
      const [entered, unit] = o.unit ?? [o.counted, sku.base_unit];
      Object.assign(l, {
        counted_base: o.counted,
        entered_quantity: entered,
        entered_unit: unit,
        counted_by: by,
        counted_at: at,
        expected_base: o.expected ?? (o.found ? 0 : row.quantity),
      });
      l.history.push({
        counted_at: at,
        counted_base: o.counted,
        counted_by: by,
        counted_by_name: nameOf(by),
        entered_quantity: entered,
        entered_unit: unit,
        expected_base: l.expected_base,
        round,
      });
      if (o.posted) l.posted_quantity = o.counted - l.expected_base!;
    }
    c.lines.push(l);
    return l;
  };

  // SC-MAIN-000001: shelf A1, posted ten days ago with two differences.
  const posted = count(MAIN, {
    status: "posted",
    location_ids: [a1.id],
    created_by: DANIEL,
    created_at: daysAgo(10, 6),
    submitted_by: PETER,
    submitted_at: daysAgo(10, 10),
    approved_by: GRACE,
    approved_at: daysAgo(10, 14),
    note: "Month-end shelf check",
    version: 3,
  });
  const at1 = daysAgo(10, 8);
  line(posted, a1Para, {
    counted: 896,
    expected: 900,
    at: at1,
    reason: "Broken strips found behind the shelf",
    posted: true,
  });
  line(
    posted,
    s.stock.find((x) => x.location_id === a1.id && x.lot === "SYN-PA-2411")!,
    {
      counted: 1500,
      at: at1,
      unit: [15, "box"],
      posted: true,
    },
  );
  line(posted, a1Metro, { counted: 30, at: at1, posted: true });
  line(posted, a1Found, {
    counted: 200,
    expected: 0,
    found: true,
    at: at1,
    unit: [2, "box"],
    reason: "Boxes returned from the clinic, not booked in",
    posted: true,
  });

  // SC-MAIN-000002: cancelled the day it started.
  const cancelled = count(MAIN, {
    status: "cancelled",
    all_locations: true,
    location_ids: [wh.id, a1.id, cold.id],
    created_by: DANIEL,
    created_at: daysAgo(8, 7),
    cancelled_by: DANIEL,
    cancelled_at: daysAgo(8, 8),
    cancel_reason: "Started by mistake: the whole branch instead of shelf B",
    freeze: true,
    version: 2,
  });
  for (const row of s.stock.filter((x) => x.branch_id === MAIN.id && x.quantity > 0))
    line(cancelled, row);

  // SC-MAIN-000003: main warehouse, counted by Peter, waiting for review.
  const review = count(MAIN, {
    status: "submitted",
    location_ids: [wh.id],
    freeze: false,
    created_by: DANIEL,
    created_at: daysAgo(2, 6),
    submitted_by: PETER,
    submitted_at: daysAgo(1, 15),
    note: "Quarterly count of the main warehouse",
    version: 4,
  });
  const at3 = daysAgo(1, 11);
  line(review, whAmox1, { counted: 1188, at: at3, unit: [1188, "capsule"] });
  line(review, whAmox2, { counted: 100, at: at3, unit: [1, "pack"] });
  line(review, whPara1, { counted: 250, at: at3 });
  line(review, whPara2, { counted: 1510, expected: 1500, at: at3 });
  line(review, whPara3, { counted: 20, at: at3, unit: [2, "strip"] });
  line(review, whSalbu, { counted: 38, at: at3, earlier: [[36, PETER]] });
  line(review, whMetro, { counted: 30, at: at3 });
  const foundLot = stock(MAIN, wh, amox, "SYN-LOT-9", "2028-09-30", "available", 0);
  line(review, foundLot, { counted: 24, expected: 0, found: true, newLot: true, at: at3 });
  // The new lot is recorded on approval only.
  s.stock = s.stock.filter((x) => x !== foundLot);

  // SC-MAIN-000004: cold room, counting now, frozen; one of three lines counted.
  const counting = count(MAIN, {
    status: "counting",
    location_ids: [cold.id],
    freeze: true,
    created_by: DANIEL,
    created_at: daysAgo(0, 5),
    note: "Cold room check before the inspection",
  });
  for (const row of s.stock.filter((x) => x.location_id === cold.id))
    line(counting, row, row === coldPara ? { counted: 300, at: daysAgo(0, 6) } : {});

  // SC-MSA-000001: Mombasa store, just started, not frozen.
  const msaCount = count(MSA, {
    status: "counting",
    location_ids: [msa.id],
    freeze: false,
    created_by: MARY,
    created_at: daysAgo(0, 6),
  });
  for (const row of s.stock.filter((x) => x.location_id === msa.id)) line(msaCount, row);
  return s;
}

// The posted count's variances are in the ledger mock each time it is seeded.
onLedgerSeeded(() => {
  const s = state();
  for (const c of s.counts.filter((x) => x.status === "posted"))
    c.posting_ids = postVariances(s, c, c.approved_by ?? GRACE, c.approved_at ?? undefined);
  save();
});

function nameOf(userId: string | null | undefined): string {
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === userId);
  return p?.name ?? "Another user";
}

function persona(request: Request): Me | null {
  const pid = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === pid);
  return p && !("error" in p.me) ? p.me : null;
}

function can(me: Me, branchId: string, permission: string): boolean {
  if (me.organization_permissions.includes(permission)) return true;
  return !!me.branches.find((b) => b.branch.id === branchId)?.permissions.includes(permission);
}

const reads = (me: Me, site: string) =>
  can(me, site, "inventory.count.post") || can(me, site, "inventory.count.approve");
const costReader = (me: Me) =>
  ["pricing.manage", "pricing.approve"].some((p) => me.organization_permissions.includes(p));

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

const isOpen = (c: Count) => c.status === "counting" || c.status === "submitted";

function stockOf(s: State, c: Count, l: Line): Stock | undefined {
  return s.stock.find(
    (x) =>
      x.branch_id === c.branch_id &&
      x.location_id === l.location_id &&
      x.sku_id === l.sku_id &&
      (l.batch_id ? x.batch_id === l.batch_id : x.lot === l.lot_number) &&
      x.bucket === l.bucket,
  );
}

function variance(c: Count, l: Line): number | null {
  if (c.status === "posted" && l.posted_quantity != null) return l.posted_quantity;
  return l.counted_base != null && l.expected_base != null
    ? l.counted_base - l.expected_base
    : null;
}

function money(n: number): string {
  return (Math.round(n * 100) / 100).toFixed(2);
}

function lineDto(s: State, c: Count, l: Line, me: Me): Schemas["CountLineDto"] {
  const reviewer = can(me, c.branch_id, "inventory.count.approve");
  const cost = reviewer && costReader(me);
  const sku = skuOf(l.sku_id);
  const row = stockOf(s, c, l);
  const now = row?.quantity ?? 0;
  const reserved = row?.reserved ?? 0;
  const open = isOpen(c);
  const v = variance(c, l);
  const unitCost = sku ? (COST[sku.stock_code] ?? null) : null;
  const loc = mockLocations().find((x) => x.id === l.location_id);
  return {
    id: l.id,
    line_no: l.line_no,
    location_id: l.location_id,
    location_code: loc?.code ?? "?",
    sku_id: l.sku_id,
    stock_code: sku?.stock_code ?? "?",
    sku_label: sku?.label ?? "Unknown SKU",
    base_unit: sku?.base_unit ?? "unit",
    batch_id: l.batch_id,
    lot_number: l.lot_number,
    expires_on: l.expires_on,
    bucket: l.bucket,
    on_sheet: l.on_sheet,
    round: l.round,
    counted_base: l.counted_base,
    entered_quantity: l.entered_quantity,
    entered_unit: l.entered_unit,
    counted_by: l.counted_by,
    counted_by_name: l.counted_by ? nameOf(l.counted_by) : null,
    counted_at: l.counted_at,
    previous_counter_id: l.previous_counter_id,
    reason: l.reason,
    version: l.version,
    history: l.history.map((h) => ({ ...h, expected_base: reviewer ? h.expected_base : null })),
    expected_base: reviewer ? l.expected_base : null,
    variance: reviewer ? v : null,
    moved_since_counted:
      reviewer && open && l.counted_base != null ? now !== l.expected_base : null,
    current_base: reviewer ? now : null,
    reserved: reviewer ? reserved : null,
    reserved_shortfall:
      reviewer && open && v != null
        ? l.bucket === "available"
          ? Math.max(0, reserved - (now + v))
          : 0
        : null,
    unit_cost: cost ? unitCost : null,
    value: cost && v != null && unitCost != null ? money(v * Number(unitCost)) : null,
  };
}

function countDto(s: State, c: Count, me: Me): Schemas["StockCountDto"] {
  const branch = Object.values(branches).find((b) => b.id === c.branch_id)!;
  const counters = [...new Set(c.lines.flatMap((l) => l.history.map((h) => h.counted_by)))];
  const locs = mockLocations().filter((l) => c.location_ids.includes(l.id));
  return {
    id: c.id,
    number: c.number,
    reference: c.reference,
    branch_id: c.branch_id,
    branch_code: branch.code,
    branch_name: branch.name,
    status: c.status,
    all_locations: c.all_locations,
    all_skus: c.all_skus,
    blind: !can(me, c.branch_id, "inventory.count.approve"),
    freeze: c.freeze,
    frozen: c.freeze && isOpen(c) && !c.freeze_lifted_at,
    freeze_lifted_by: c.freeze_lifted_by,
    freeze_lifted_by_name: c.freeze_lifted_by ? nameOf(c.freeze_lifted_by) : null,
    freeze_lifted_at: c.freeze_lifted_at,
    freeze_lift_reason: c.freeze_lift_reason,
    note: c.note,
    created_by: c.created_by,
    created_by_name: nameOf(c.created_by),
    created_at: c.created_at,
    submitted_by: c.submitted_by,
    submitted_by_name: c.submitted_by ? nameOf(c.submitted_by) : null,
    submitted_at: c.submitted_at,
    approved_by: c.approved_by,
    approved_by_name: c.approved_by ? nameOf(c.approved_by) : null,
    approved_at: c.approved_at,
    cancelled_by: c.cancelled_by,
    cancelled_by_name: c.cancelled_by ? nameOf(c.cancelled_by) : null,
    cancelled_at: c.cancelled_at,
    cancel_reason: c.cancel_reason,
    counter_ids: counters,
    posting_ids: c.posting_ids,
    finance_entry_id: c.finance_entry_id,
    line_count: c.lines.length,
    counted_count: c.lines.filter((l) => l.counted_base != null).length,
    locations: locs.map((l) => ({ id: l.id, code: l.code, name: l.name })),
    skus: c.all_skus
      ? []
      : c.sku_ids
          .map(skuOf)
          .filter((k): k is SkuInfo => !!k)
          .map((k) => ({ sku_id: k.id, stock_code: k.stock_code, label: k.label })),
    version: c.version,
    lines: c.lines.map((l) => lineDto(s, c, l, me)),
  };
}

function summary(c: Count): Schemas["StockCountSummaryDto"] {
  const branch = Object.values(branches).find((b) => b.id === c.branch_id)!;
  return {
    id: c.id,
    branch_id: c.branch_id,
    branch_name: branch.name,
    reference: c.reference,
    status: c.status,
    all_locations: c.all_locations,
    all_skus: c.all_skus,
    frozen: c.freeze && isOpen(c) && !c.freeze_lifted_at,
    location_count: c.location_ids.length,
    line_count: c.lines.length,
    counted_count: c.lines.filter((l) => l.counted_base != null).length,
    created_by_name: nameOf(c.created_by),
    created_at: c.created_at,
    submitted_at: c.submitted_at,
    approved_at: c.approved_at,
    cancelled_at: c.cancelled_at,
    version: c.version,
  };
}

/** Base units in `quantity` of `unit` for the SKU, or an error message. */
function toBase(skuId: string, quantity: number, unit: string | null | undefined) {
  const sku = skuOf(skuId);
  if (!sku) return { error: "SKU not found" };
  if (!unit || unit === sku.base_unit) return { base: quantity, unit: sku.base_unit };
  const u = approvedSkuUnits()
    .find((x) => x.sku.id === skuId)
    ?.units.find((x) => x.unit_code === unit);
  if (!u) return { error: `the SKU has no approved unit \`${unit}\`` };
  const n = quantity * u.numerator;
  if (n % u.denominator !== 0) return { error: "not a whole number of base units" };
  return { base: n / u.denominator, unit };
}

/** Posts the count's variances into the stock ledger mock and the count's own balances. */
function postVariances(s: State, c: Count, by: string, at?: string): string[] {
  ensureLedger();
  const lines = c.lines.map((l) => ({ l, v: variance(c, l) ?? 0 })).filter(({ v }) => v !== 0);
  if (lines.length === 0) return [];
  const id = recordCountPosting(
    c.branch_id,
    by,
    { id: c.id, reference: c.reference },
    lines.map(({ l, v }) => ({
      location_id: l.location_id,
      sku_id: l.sku_id,
      batch_id: l.batch_id ?? stockOf(s, c, l)?.batch_id ?? l.id,
      bucket: l.bucket,
      quantity: v,
      unit: skuOf(l.sku_id)?.base_unit ?? "unit",
    })),
    at,
  );
  return [id];
}

/** The Idempotency-Key check: the same key and body answer the first answer again. */
async function once(
  request: Request,
  run: (raw: string) => Response | Promise<Response>,
): Promise<Response> {
  const key = request.headers.get("Idempotency-Key");
  if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "Send an Idempotency-Key header.");
  const raw = await request.text();
  const seen = keys.get(key);
  if (seen) {
    return seen.body === raw
      ? HttpResponse.json(seen.answer as Record<string, unknown>, { status: seen.status })
      : err(409, "IDEMPOTENCY_CONFLICT", "This key was used with another request.");
  }
  const res = await run(raw);
  if (res.ok) {
    keys.set(key, { body: raw, status: res.status, answer: await res.clone().json() });
    save();
  }
  return res;
}

const tookPart = (c: Count, userId: string) =>
  c.submitted_by === userId || c.lines.some((l) => l.history.some((h) => h.counted_by === userId));

function find(request: Request, countId: string) {
  const me = persona(request);
  if (!me) return { error: err(401, "UNAUTHENTICATED", "Sign in again.") };
  const s = state();
  const c = s.counts.find((x) => x.id === countId);
  if (!c || !reads(me, c.branch_id))
    return { error: err(404, "NOT_FOUND", "stock count not found") };
  return { me, s, c };
}

function stepCheck(c: Count, version: unknown, status: Status[]) {
  if (!status.includes(c.status))
    return err(409, "INVALID_STATE", `the count is ${c.status}, so this step does not apply`);
  if (version !== c.version)
    return err(409, "VERSION_CONFLICT", "the count changed since you read it; reload");
  return null;
}

/** Waiting and decided counts as My Tasks lists them (mocks/tasks.ts). */
export function countTaskSources(): TaskSource[] {
  return state()
    .counts.filter((c) => c.submitted_at)
    .map((c): TaskSource => {
      const branch = Object.values(branches).find((b) => b.id === c.branch_id)!;
      const decided = c.status === "posted" || (c.status === "cancelled" && !!c.cancelled_by);
      return {
        task: {
          type: "stock_count",
          document_id: c.id,
          number: c.number,
          title: c.reference,
          collection: null,
          agreement_id: null,
          agreement_new: false,
          line_no: null,
          requested_by: nameOf(c.submitted_by),
          requested_at: c.submitted_at!,
          branch: { id: branch.id, name: branch.name },
          stake: [{ kind: "lines", count: c.lines.length }],
        },
        waiting: c.status === "submitted",
        makers: [
          ...new Set([
            ...(c.submitted_by ? [c.submitted_by] : []),
            ...c.lines.flatMap((l) => l.history.map((h) => h.counted_by)),
          ]),
        ],
        permission: "inventory.count.approve",
        checkedAt: c.branch_id,
        decidedBy: decided ? (c.approved_by ?? c.cancelled_by) : null,
        decision: decided ? (c.status === "posted" ? "approved" : "rejected") : null,
        decidedAt: decided ? (c.approved_at ?? c.cancelled_at) : null,
      };
    });
}

export const stockCountHandlers = [
  http.get("*/api/v1/stock-counts", ({ request }) => {
    const me = persona(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const url = new URL(request.url);
    const site = url.searchParams.get("site_id");
    const status = url.searchParams.get("status");
    const limit = Number(url.searchParams.get("limit") ?? 50);
    const all = state()
      .counts.filter((c) => reads(me, c.branch_id))
      .filter((c) => !site || c.branch_id === site)
      .filter((c) => !status || c.status === status)
      .sort((a, b) => b.created_at.localeCompare(a.created_at));
    const items = all.slice(0, limit);
    return HttpResponse.json({
      items: items.map(summary),
      next_cursor: all.length > limit ? (items.at(-1)?.id ?? null) : null,
    } satisfies Schemas["StockCountPage"]);
  }),

  http.post("*/api/v1/stock-counts", async ({ request }) => {
    await delay(200);
    const me = persona(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    return once(request, (raw) => {
      const body = JSON.parse(raw) as Schemas["StartCountRequest"];
      const s = state();
      if (!reads(me, body.site_id))
        return err(403, "FORBIDDEN", "You can't start counts at this site.");
      const branch = Object.values(branches).find((b) => b.id === body.site_id);
      if (!branch) return err(404, "NOT_FOUND", "site not found");
      if ((body.note ?? "").length > 1000)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "note", message: "at most 1000 characters" },
        ]);
      const sites = countable(branch.id);
      const askedLocs = body.location_ids ?? [];
      if (askedLocs.some((l) => !sites.some((x) => x.id === l)))
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "location_ids", message: "a location is not a countable location of the site" },
        ]);
      const all_locations = askedLocs.length === 0;
      const location_ids = all_locations ? sites.map((l) => l.id) : askedLocs;
      const products = new Set(body.product_ids ?? []);
      const categories = new Set(body.category_ids ?? []);
      const chosen = new Set(body.sku_ids ?? []);
      for (const k of skus())
        if (products.has(k.product_id) || categories.has(productCategoryId(k.product_id) ?? ""))
          chosen.add(k.id);
      const all_skus = !(body.sku_ids?.length || products.size || categories.size);
      if (!all_skus && chosen.size === 0)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "product_ids", message: "no approved SKU in the chosen products or categories" },
        ]);
      const inScope = (locationId: string, skuId: string) =>
        location_ids.includes(locationId) && (all_skus || chosen.has(skuId));
      const clash = s.counts.find(
        (c) =>
          isOpen(c) &&
          c.branch_id === branch.id &&
          c.location_ids.some((l) => location_ids.includes(l)) &&
          (c.all_skus || all_skus || c.sku_ids.some((k) => chosen.has(k))),
      );
      if (clash)
        return err(
          409,
          "COUNT_SCOPE_OPEN",
          `${clash.reference} is still open over some of these locations and SKUs: a location and SKU is in one open count at a time`,
        );
      const rows = s.stock.filter(
        (x) => x.branch_id === branch.id && x.quantity > 0 && inScope(x.location_id, x.sku_id),
      );
      if (rows.length > MAX_LINES)
        return err(422, "COUNT_TOO_LARGE", `the sheet would have ${rows.length} lines`);
      const n = (s.numbers[branch.id] ?? 0) + 1;
      s.numbers[branch.id] = n;
      const c: Count = {
        id: id(s),
        number: n,
        branch_id: branch.id,
        reference: `SC-${branch.code}-${String(n).padStart(6, "0")}`,
        status: "counting",
        all_locations,
        all_skus,
        location_ids,
        sku_ids: all_skus ? [] : [...chosen],
        freeze: body.freeze ?? true,
        freeze_lifted_by: null,
        freeze_lifted_at: null,
        freeze_lift_reason: null,
        note: body.note?.trim() || null,
        created_by: me.user_id,
        created_at: new Date().toISOString(),
        submitted_by: null,
        submitted_at: null,
        approved_by: null,
        approved_at: null,
        cancelled_by: null,
        cancelled_at: null,
        cancel_reason: null,
        posting_ids: [],
        finance_entry_id: null,
        version: 1,
        lines: [],
      };
      const locOrder = (l: string) => location_ids.indexOf(l);
      rows
        .sort(
          (a, b) =>
            locOrder(a.location_id) - locOrder(b.location_id) ||
            (skuOf(a.sku_id)?.stock_code ?? "").localeCompare(skuOf(b.sku_id)?.stock_code ?? "") ||
            a.lot.localeCompare(b.lot),
        )
        .forEach((row, i) =>
          c.lines.push({
            id: id(s),
            line_no: i + 1,
            location_id: row.location_id,
            sku_id: row.sku_id,
            batch_id: row.batch_id,
            lot_number: row.lot,
            expires_on: row.expires_on,
            bucket: row.bucket,
            on_sheet: true,
            round: 1,
            counted_base: null,
            entered_quantity: null,
            entered_unit: null,
            counted_by: null,
            counted_at: null,
            previous_counter_id: null,
            expected_base: null,
            posted_quantity: null,
            history: [],
            reason: null,
            version: 1,
          }),
        );
      s.counts.push(c);
      return HttpResponse.json(countDto(s, c, me), { status: 201 });
    });
  }),

  http.get("*/api/v1/stock-counts/:countId", ({ params, request }) => {
    const f = find(request, String(params.countId));
    if ("error" in f) return f.error;
    return HttpResponse.json(countDto(f.s, f.c, f.me));
  }),

  http.put("*/api/v1/stock-counts/:countId/lines/:lineId", async ({ params, request }) => {
    await delay(120);
    const f = find(request, String(params.countId));
    if ("error" in f) return f.error;
    const { me, s, c } = f;
    if (!can(me, c.branch_id, "inventory.count.post"))
      return err(403, "FORBIDDEN", "You can't count at this site.");
    return once(request, (raw) => {
      const body = JSON.parse(raw) as Schemas["SaveCountLineRequest"];
      if (c.status !== "counting")
        return err(409, "INVALID_STATE", `the count is ${c.status}: counts are closed`);
      const l = c.lines.find((x) => x.id === params.lineId);
      if (!l) return err(404, "NOT_FOUND", "line not found");
      if (body.expected_version !== l.version)
        return err(409, "VERSION_CONFLICT", "someone saved this line since you read it; reload");
      if (!Number.isInteger(body.quantity) || body.quantity < 0)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "quantity", message: "must be a whole number, 0 or more" },
        ]);
      const conv = toBase(l.sku_id, body.quantity, body.unit);
      if ("error" in conv)
        return err(422, "INVALID_UOM", conv.error!, [{ field: "unit", message: conv.error! }]);
      const at = new Date().toISOString();
      Object.assign(l, {
        counted_base: conv.base,
        entered_quantity: body.quantity,
        entered_unit: conv.unit,
        counted_by: me.user_id,
        counted_at: at,
        expected_base: stockOf(s, c, l)?.quantity ?? 0,
        version: l.version + 1,
      });
      l.history.push({
        counted_at: at,
        counted_base: conv.base,
        counted_by: me.user_id,
        counted_by_name: me.display_name,
        entered_quantity: body.quantity,
        entered_unit: conv.unit,
        expected_base: l.expected_base,
        round: l.round,
      });
      return HttpResponse.json(lineDto(s, c, l, me));
    });
  }),

  http.post("*/api/v1/stock-counts/:countId/lines", async ({ params, request }) => {
    await delay(150);
    const f = find(request, String(params.countId));
    if ("error" in f) return f.error;
    const { me, s, c } = f;
    if (!can(me, c.branch_id, "inventory.count.post"))
      return err(403, "FORBIDDEN", "You can't count at this site.");
    return once(request, (raw) => {
      const body = JSON.parse(raw) as Schemas["FoundLineRequest"];
      if (c.status !== "counting")
        return err(409, "INVALID_STATE", `the count is ${c.status}: counts are closed`);
      if (!c.location_ids.includes(body.location_id))
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "location_id", message: "not a location of this count" },
        ]);
      if (!c.all_skus && !c.sku_ids.includes(body.sku_id))
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "sku_id", message: "not a SKU of this count" },
        ]);
      if (!Number.isInteger(body.quantity) || body.quantity < 0)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "quantity", message: "must be a whole number, 0 or more" },
        ]);
      const conv = toBase(body.sku_id, body.quantity, body.unit);
      if ("error" in conv)
        return err(422, "INVALID_UOM", conv.error!, [{ field: "unit", message: conv.error! }]);
      let batch_id: string | null = null;
      let lot = "";
      let expires_on = "";
      if (body.batch_id) {
        const known = s.stock.find((x) => x.batch_id === body.batch_id && x.sku_id === body.sku_id);
        if (!known) return err(404, "NOT_FOUND", "batch not found");
        batch_id = known.batch_id;
        lot = known.lot;
        expires_on = known.expires_on;
      }
      if (!body.batch_id) {
        lot = (body.lot_number ?? "").trim().toUpperCase();
        const exp = (body.expiry ?? "").trim();
        if (!lot || !/^\d{4}-\d{2}(-\d{2})?$/.test(exp))
          return err(422, "VALIDATION_FAILED", "Check the fields.", [
            !lot
              ? { field: "lot_number", message: "give the lot number" }
              : { field: "expiry", message: "give the expiry as 2027-03 or 2027-03-31" },
          ]);
        expires_on = exp.length === 7 ? `${exp}-01` : exp;
        const known = s.stock.find((x) => x.sku_id === body.sku_id && x.lot === lot);
        if (known) {
          if (known.expires_on.slice(0, 7) !== expires_on.slice(0, 7))
            return err(
              409,
              "BATCH_MISMATCH",
              "this lot is recorded for the SKU with another expiry; check the pack",
            );
          batch_id = known.batch_id;
          expires_on = known.expires_on;
        }
      }
      const bucket = body.bucket ?? "available";
      const dup = c.lines.find(
        (l) =>
          l.location_id === body.location_id &&
          l.sku_id === body.sku_id &&
          l.bucket === bucket &&
          (batch_id ? l.batch_id === batch_id : l.lot_number === lot),
      );
      if (dup)
        return err(
          409,
          "COUNT_LINE_EXISTS",
          `this stock is already line ${dup.line_no} of the count: count it there`,
        );
      const at = new Date().toISOString();
      const l: Line = {
        id: id(s),
        line_no: c.lines.length + 1,
        location_id: body.location_id,
        sku_id: body.sku_id,
        batch_id,
        lot_number: lot,
        expires_on,
        bucket,
        on_sheet: false,
        round: 1,
        counted_base: conv.base!,
        entered_quantity: body.quantity,
        entered_unit: conv.unit!,
        counted_by: me.user_id,
        counted_at: at,
        previous_counter_id: null,
        expected_base: 0,
        posted_quantity: null,
        history: [],
        reason: null,
        version: 1,
      };
      l.expected_base = stockOf(s, c, l)?.quantity ?? 0;
      l.history.push({
        counted_at: at,
        counted_base: conv.base!,
        counted_by: me.user_id,
        counted_by_name: me.display_name,
        entered_quantity: body.quantity,
        entered_unit: conv.unit!,
        expected_base: l.expected_base,
        round: 1,
      });
      c.lines.push(l);
      return HttpResponse.json(lineDto(s, c, l, me), { status: 201 });
    });
  }),

  http.post("*/api/v1/stock-counts/:countId/submit", async ({ params, request }) => {
    await delay(150);
    const f = find(request, String(params.countId));
    if ("error" in f) return f.error;
    const { me, s, c } = f;
    if (!can(me, c.branch_id, "inventory.count.post"))
      return err(403, "FORBIDDEN", "You can't count at this site.");
    return once(request, (raw) => {
      const body = JSON.parse(raw) as Schemas["CountVersionRequest"];
      const bad = stepCheck(c, body.expected_version, ["counting"]);
      if (bad) return bad;
      const open = c.lines.filter((l) => l.counted_base == null).length;
      if (open > 0)
        return err(
          409,
          "COUNT_INCOMPLETE",
          `${open} line(s) have no count yet: count them, or enter 0 when none is found`,
        );
      Object.assign(c, {
        status: "submitted",
        submitted_by: me.user_id,
        submitted_at: new Date().toISOString(),
        version: c.version + 1,
      });
      return HttpResponse.json(countDto(s, c, me));
    });
  }),

  http.post("*/api/v1/stock-counts/:countId/recount", async ({ params, request }) => {
    await delay(150);
    const f = find(request, String(params.countId));
    if ("error" in f) return f.error;
    const { me, s, c } = f;
    if (!can(me, c.branch_id, "inventory.count.approve"))
      return err(403, "FORBIDDEN", "You can't review counts at this site.");
    return once(request, (raw) => {
      const body = JSON.parse(raw) as Schemas["RecountRequest"];
      const bad = stepCheck(c, body.expected_version, ["submitted"]);
      if (bad) return bad;
      if (tookPart(c, me.user_id))
        return err(403, "SELF_APPROVAL", "you counted or submitted this count");
      const lines = c.lines.filter((l) => body.line_ids.includes(l.id));
      if (lines.length === 0 || lines.length !== new Set(body.line_ids).size)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "line_ids", message: "choose lines of this count" },
        ]);
      for (const l of lines)
        Object.assign(l, {
          previous_counter_id: l.counted_by,
          round: l.round + 1,
          counted_base: null,
          entered_quantity: null,
          entered_unit: null,
          counted_by: null,
          counted_at: null,
          expected_base: null,
          version: l.version + 1,
        });
      Object.assign(c, { status: "counting", version: c.version + 1 });
      return HttpResponse.json(countDto(s, c, me));
    });
  }),

  http.post("*/api/v1/stock-counts/:countId/approve", async ({ params, request }) => {
    await delay(200);
    const f = find(request, String(params.countId));
    if ("error" in f) return f.error;
    const { me, s, c } = f;
    if (!can(me, c.branch_id, "inventory.count.approve"))
      return err(403, "FORBIDDEN", "You can't review counts at this site.");
    return once(request, (raw) => {
      const body = JSON.parse(raw) as Schemas["ApproveCountRequest"];
      const bad = stepCheck(c, body.expected_version, ["submitted"]);
      if (bad) return bad;
      if (tookPart(c, me.user_id))
        return err(403, "SELF_APPROVAL", "you counted or submitted this count");
      const all = body.reason?.trim() ?? "";
      const per = new Map((body.lines ?? []).map((x) => [x.line_id, x.reason.trim()]));
      const withVariance = c.lines.filter((l) => (variance(c, l) ?? 0) !== 0);
      const missing = withVariance.filter((l) => !(per.get(l.id) || all));
      if (missing.length > 0)
        return err(
          422,
          "VALIDATION_FAILED",
          "Every line with a difference needs a reason.",
          missing.map((l) => ({ field: `lines.${l.line_no}.reason`, message: "give a reason" })),
        );
      const short = withVariance
        .map((l) => ({ l, row: stockOf(s, c, l), v: variance(c, l)! }))
        .filter(
          ({ l, row, v }) =>
            l.bucket === "available" && row && row.reserved - (row.quantity + v) > 0,
        );
      if (short.length > 0)
        return err(
          409,
          "RESERVED_SHORTFALL",
          `line(s) ${short.map(({ l }) => l.line_no).join(", ")} would take stock reserved for ${[
            ...new Set(short.flatMap(({ row }) => row!.orders)),
          ].join(", ")}: release or move those reservations, or recount, before approving`,
        );
      const at = new Date().toISOString();
      for (const l of c.lines) {
        const v = variance(c, l) ?? 0;
        l.posted_quantity = v;
        if (v !== 0) l.reason = per.get(l.id) || all;
      }
      c.posting_ids = postVariances(s, c, me.user_id);
      for (const l of c.lines) {
        const v = l.posted_quantity ?? 0;
        if (v === 0) continue;
        const row = stockOf(s, c, l);
        if (row) row.quantity += v;
        else {
          const batch = s.stock.find((x) => x.sku_id === l.sku_id && x.lot === l.lot_number);
          const batch_id = l.batch_id ?? batch?.batch_id ?? id(s);
          l.batch_id = batch_id;
          s.stock.push({
            branch_id: c.branch_id,
            location_id: l.location_id,
            sku_id: l.sku_id,
            batch_id,
            lot: l.lot_number,
            expires_on: l.expires_on,
            bucket: l.bucket,
            quantity: v,
            reserved: 0,
            orders: [],
          });
        }
      }
      Object.assign(c, {
        status: "posted",
        approved_by: me.user_id,
        approved_at: at,
        version: c.version + 1,
      });
      return HttpResponse.json(countDto(s, c, me));
    });
  }),

  http.post("*/api/v1/stock-counts/:countId/:step", async ({ params, request }) => {
    const step = String(params.step);
    if (step !== "cancel" && step !== "lift-freeze") return undefined;
    await delay(150);
    const f = find(request, String(params.countId));
    if ("error" in f) return f.error;
    const { me, s, c } = f;
    if (!can(me, c.branch_id, "inventory.count.approve"))
      return err(403, "FORBIDDEN", "You can't review counts at this site.");
    return once(request, (raw) => {
      const body = JSON.parse(raw) as Schemas["CountReasonRequest"];
      const bad = stepCheck(c, body.expected_version, ["counting", "submitted"]);
      if (bad) return bad;
      const reason = body.reason?.trim() ?? "";
      if (!reason || reason.length > 500)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "reason", message: "must be 1-500 characters" },
        ]);
      const at = new Date().toISOString();
      if (step === "cancel")
        Object.assign(c, {
          status: "cancelled",
          cancelled_by: me.user_id,
          cancelled_at: at,
          cancel_reason: reason,
          version: c.version + 1,
        });
      else {
        if (!c.freeze || c.freeze_lifted_at)
          return err(409, "INVALID_STATE", "the count is not frozen");
        Object.assign(c, {
          freeze_lifted_by: me.user_id,
          freeze_lifted_at: at,
          freeze_lift_reason: reason,
          version: c.version + 1,
        });
      }
      return HttpResponse.json(countDto(s, c, me));
    });
  }),
];
