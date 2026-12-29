//! Mock stock transfers (ADR 0014; plan `branch-pricing` phase 3) for mock mode and
//! tests. Synthetic data only. It applies the rules the screens depend on: MAIN to an
//! active branch only, permissions at the right site (request and receive at the
//! branch, approve and dispatch at the main warehouse), nobody decides their own
//! transfer (SELF_APPROVAL), reject and cancel need a comment, `expected_version` is
//! checked, a line with no cost blocks dispatch (NO_COST), picks never exceed the
//! batch (INSUFFICIENT_STOCK), and receipt splits each batch into received, damaged
//! and short. Costs, transfer prices and values only for cost readers (BD-43).
//! Arithmetic is exact (pricingMath), never floats. Seeds TR-00001 to TR-00004, so new
//! mock transfers start at TR-00005.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import {
  mul,
  parseDec,
  round,
  sub,
  toFixed,
  transferCost,
  unitCost,
} from "../features/products/pricingMath";
import { catalogueRecords } from "./catalogue";
import { branches, personas } from "./personas";
import { averageCost, BD04 } from "./pricing";
import { mockLocations } from "./procurement";
import type { TaskSource } from "./taskSource";

type Status = Schemas["TransferStatusDto"];
type Rec = ReturnType<typeof catalogueRecords> extends Map<string, infer R> ? R : never;
type Sku = Extract<Rec, { entity: "sku" }>;

const user = (id: string) => `00000000-0000-4000-8000-0000000000${id}`;
const HEAD = user("a5");
const DIRECTOR = user("a2");
const WAREHOUSE = user("a4");
const SITES = [branches.main, branches.mombasa, branches.kisumu];

interface Batch {
  id: string;
  sku_id: string;
  lot_number: string;
  expires_on: string;
  expiry_precision: "month" | "day";
  /** Base units available at MAIN.WH. */
  available: number;
}

interface PickRow {
  pick_no: number;
  batch_id: string;
  location_id: string;
  quantity: number;
  received_quantity: number | null;
  damaged_quantity: number | null;
  found_quantity: number;
  lost_quantity: number;
}

interface Line {
  line_no: number;
  sku_id: string;
  unit_code: string;
  per_unit: number;
  quantity: number;
  /** Fixed at dispatch. */
  average_cost: string | null;
  transfer_unit_cost: string | null;
  transfer_price: string | null;
  picks: PickRow[];
}

interface Resolution {
  id: string;
  line_no: number;
  pick_no: number;
  kind: "found" | "lost";
  quantity: number;
  reason: string;
  resolved_by: string;
  resolved_at: string;
}

interface Transfer {
  id: string;
  number: number;
  from: string;
  to: string;
  status: Status;
  note: string | null;
  lines: Line[];
  resolutions: Resolution[];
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
  cancelled_by: string | null;
  cancelled_at: string | null;
  cancel_reason: string | null;
  dispatched_by: string | null;
  dispatched_at: string | null;
  received_by: string | null;
  received_at: string | null;
  receiving_location_id: string | null;
}

interface State {
  transfers: Transfer[];
  batches: Batch[];
  keys: Map<string, { status: number; body: unknown }>;
}

let seq = 0;
const nextId = () => `70000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;
let db: State | null = null;

export function resetTransfers(): void {
  db = null;
  seq = 0;
}

function skuByCode(code: string): Sku | undefined {
  return [...catalogueRecords().values()].find(
    (r): r is Sku => r.entity === "sku" && r.stock_code === code,
  );
}

/** Base units in one `unit` of the SKU: an approved unit, or the base unit itself. */
function perUnit(skuId: string, unit: string): number | null {
  const sku = catalogueRecords().get(skuId);
  if (!sku || sku.entity !== "sku") return null;
  if (unit === sku.base_unit) return 1;
  const u = [...catalogueRecords().values()].find(
    (r): r is Extract<Rec, { entity: "sku_uom" }> =>
      r.entity === "sku_uom" &&
      r.sku_id === skuId &&
      r.status === "approved" &&
      r.unit_code === unit,
  );
  return u ? u.numerator / u.denominator : null;
}

function mainStore() {
  return mockLocations().find((l) => l.branch_id === branches.main.id)!;
}

/** The transfer price of one unit at today's average, as dispatch fixes it. */
function priceOf(skuId: string, per: number) {
  const avg = averageCost(skuId);
  if (!avg || !parseDec(avg) || parseDec(avg)!.v === 0n) return null;
  const tc = transferCost(avg, BD04);
  const unit = unitCost(avg, per);
  const price = transferCost(unit, BD04);
  if (!tc || !price) return null;
  return {
    average_cost: avg,
    transfer_unit_cost: tc,
    transfer_price: toFixed(round(parseDec(price)!, 2), 2),
  };
}

function state(): State {
  if (db) return db;
  seq = 0;
  const s: State = { transfers: [], batches: [], keys: new Map() };
  db = s;
  const para = skuByCode("SKU-000101");
  const salbu = skuByCode("SKU-000103");
  const wh = mainStore();
  if (!para || !salbu || !wh) return s;
  const batch = (sku: Sku, lot: string, expires_on: string, available: number) => {
    const b: Batch = {
      id: nextId(),
      sku_id: sku.id,
      lot_number: lot,
      expires_on,
      expiry_precision: "month",
      available,
    };
    s.batches.push(b);
    return b;
  };
  const b1 = batch(para, "PCM-2406", "2027-06-01", 1500);
  const b2 = batch(para, "PCM-2411", "2027-11-01", 3000);
  batch(salbu, "SAL-2501", "2027-01-01", 200);
  const at = (d: string) => `2026-12-0${d}Z`;
  const base = (n: number, status: Status, lines: Line[]): Transfer => ({
    id: nextId(),
    number: n,
    from: branches.main.id,
    to: branches.mombasa.id,
    status,
    note: n === 2 ? "Weekly top-up after the reorder alert (synthetic)" : null,
    lines,
    resolutions: [],
    version: 1,
    created_by: HEAD,
    created_at: at("1T08:00:00"),
    updated_by: HEAD,
    updated_at: at("1T08:00:00"),
    submitted_by: null,
    submitted_at: null,
    decided_by: null,
    decided_at: null,
    decision_comment: null,
    cancelled_by: null,
    cancelled_at: null,
    cancel_reason: null,
    dispatched_by: null,
    dispatched_at: null,
    received_by: null,
    received_at: null,
    receiving_location_id: null,
  });
  const line = (no: number, sku: Sku, unit: string, quantity: number, picks: PickRow[] = []) => ({
    line_no: no,
    sku_id: sku.id,
    unit_code: unit,
    per_unit: perUnit(sku.id, unit) ?? 1,
    quantity,
    average_cost: null,
    transfer_unit_cost: null,
    transfer_price: null,
    picks,
  });
  const pick = (no: number, b: Batch, quantity: number, received: number | null = null) => ({
    pick_no: no,
    batch_id: b.id,
    location_id: wh.id,
    quantity,
    received_quantity: received,
    damaged_quantity: received === null ? null : 0,
    found_quantity: 0,
    lost_quantity: 0,
  });
  const fix = (t: Transfer) => {
    for (const l of t.lines) Object.assign(l, priceOf(l.sku_id, l.per_unit));
  };
  const advance = (t: Transfer, to: Status, day: string) => {
    t.submitted_by = HEAD;
    t.submitted_at = at(`${day}T09:00:00`);
    if (to === "submitted") return;
    t.decided_by = DIRECTOR;
    t.decided_at = at(`${day}T10:00:00`);
    if (to === "approved") return;
    t.dispatched_by = WAREHOUSE;
    t.dispatched_at = at(`${day}T14:30:00`);
    fix(t);
    if (to === "dispatched") return;
    t.received_by = HEAD;
    t.received_at = at(`${Number(day) + 1}T09:10:00`);
    t.receiving_location_id = mockLocations().find((l) => l.branch_id === branches.mombasa.id)!.id;
  };

  // TR-00001: received in full.
  const t1 = base(1, "received", [line(1, para, "box", 20, [pick(1, b1, 20, 20)])]);
  advance(t1, "received", "2");
  // TR-00002: in transit, 40 boxes from two batches.
  const t2 = base(2, "dispatched", [line(1, para, "box", 40, [pick(1, b1, 30), pick(2, b2, 10)])]);
  advance(t2, "dispatched", "5");
  // TR-00003: awaiting approval.
  const t3 = base(3, "submitted", [line(1, para, "box", 10)]);
  advance(t3, "submitted", "6");
  // TR-00004: approved, but salbutamol has no cost yet: dispatch is blocked.
  const t4 = base(4, "approved", [line(1, para, "box", 15), line(2, salbu, "inhaler", 6)]);
  advance(t4, "approved", "6");
  for (const t of [t1, t2, t3, t4])
    t.version = { received: 5, dispatched: 4, approved: 3 }[t.status as "received"] ?? 2;
  s.transfers.push(t1, t2, t3, t4);
  return s;
}

// ------------------------------------------------------------------- helpers

function persona(request: Request): Me | null {
  const token = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === token);
  return p && !("error" in p.me) ? p.me : null;
}

function can(me: Me, site: string, perm: string): boolean {
  return (
    me.organization_permissions.includes(perm) ||
    me.branches.some((b) => b.branch.id === site && b.permissions.includes(perm))
  );
}

const READ = [
  "transfers.request",
  "transfers.approve",
  "transfers.dispatch",
  "transfers.receive",
  "inventory.stock.read",
];
const reads = (me: Me, site: string) => READ.some((p) => can(me, site, p));
const readsCost = (me: Me) =>
  me.organization_permissions.includes("pricing.manage") ||
  me.organization_permissions.includes("pricing.approve");

function nameOf(id: string | null): string | null {
  if (!id) return null;
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === id);
  return p && !("error" in p.me) ? p.me.display_name : "Medina user";
}

type Result = { status: number; body: unknown };

function fail(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
): Result {
  return { status, body: { code, message, request_id: "mock-transfers", details: { fields } } };
}

const invalid = (field: string, message: string) =>
  fail(422, "VALIDATION_FAILED", "Check the highlighted fields.", [{ field, message }]);

function reply(r: Result) {
  return HttpResponse.json(r.body as object, { status: r.status });
}

function idempotent(request: Request, run: () => Result) {
  const key = request.headers.get("Idempotency-Key");
  if (!key)
    return reply(fail(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required"));
  const s = state();
  const prior = s.keys.get(key);
  const res = prior ?? run();
  if (!prior && res.status < 500) s.keys.set(key, res);
  return reply(res);
}

const site = (id: string) => SITES.find((b) => b.id === id)!;
const siteDto = (id: string) => ({ id, code: site(id).code, name: site(id).name });
const reference = (n: number) => `TR-${String(n).padStart(5, "0")}`;
const now = () => new Date().toISOString();

function skuNames(skuId: string) {
  const s = catalogueRecords().get(skuId);
  return s && s.entity === "sku"
    ? { stock_code: s.stock_code, sku_label: s.display_label }
    : { stock_code: "?", sku_label: "Unknown SKU" };
}

function openShort(p: PickRow): number {
  if (p.received_quantity === null) return 0;
  return Math.max(
    0,
    p.quantity -
      p.received_quantity -
      (p.damaged_quantity ?? 0) -
      p.found_quantity -
      p.lost_quantity,
  );
}

const times = (v: string | null, n: number) =>
  v ? toFixed(round(mul(parseDec(v)!, { v: BigInt(n), s: 0 }), 2), 2) : null;
function sum(vs: Array<string | null>): string | null {
  const ok = vs.filter((v): v is string => !!v);
  if (ok.length === 0) return null;
  let total = parseDec("0")!;
  for (const v of ok) total = sub(total, sub(parseDec("0")!, parseDec(v)!));
  return toFixed(round(total, 2), 2);
}

function view(t: Transfer, me: Me): Schemas["TransferDto"] {
  const costs = readsCost(me);
  const fixed = t.status === "dispatched" || t.status === "received";
  const before = ["draft", "submitted", "approved"].includes(t.status);
  const lines = t.lines.map((l) => {
    const quote = before ? priceOf(l.sku_id, l.per_unit) : null;
    const p = before
      ? quote
      : {
          average_cost: l.average_cost,
          transfer_unit_cost: l.transfer_unit_cost,
          transfer_price: l.transfer_price,
        };
    const qty = before ? l.quantity : l.picks.reduce((a, x) => a + x.quantity, 0);
    const value = times(p?.transfer_price ?? null, qty);
    const costValue = times(unitCost(p?.average_cost ?? null, l.per_unit), qty);
    return {
      line_no: l.line_no,
      sku_id: l.sku_id,
      ...skuNames(l.sku_id),
      unit_code: l.unit_code,
      quantity: l.quantity,
      base_quantity: l.quantity * l.per_unit,
      dispatched: l.picks.reduce((a, x) => a + x.quantity, 0),
      cost_missing: before && !averageCost(l.sku_id),
      average_cost: costs ? (p?.average_cost ?? null) : null,
      transfer_unit_cost: costs ? (p?.transfer_unit_cost ?? null) : null,
      transfer_price: costs ? (p?.transfer_price ?? null) : null,
      value: costs ? value : null,
      cost_value: costs ? costValue : null,
      picks: l.picks.map((x) => {
        const b = state().batches.find((y) => y.id === x.batch_id)!;
        return {
          pick_no: x.pick_no,
          batch_id: x.batch_id,
          lot_number: b.lot_number,
          expires_on: b.expires_on,
          expiry_precision: b.expiry_precision,
          from_location_id: x.location_id,
          from_location_code: mockLocations().find((y) => y.id === x.location_id)?.code ?? "?",
          quantity: x.quantity,
          received_quantity: x.received_quantity,
          damaged_quantity: x.damaged_quantity,
          found_quantity: x.found_quantity,
          lost_quantity: x.lost_quantity,
          open_short: openShort(x),
        };
      }),
    };
  });
  const dispatcher = t.status === "approved" && can(me, t.from, "transfers.dispatch");
  const receiver = t.status === "dispatched" && can(me, t.to, "transfers.receive");
  return {
    id: t.id,
    number: t.number,
    reference: reference(t.number),
    from_branch: siteDto(t.from),
    to_branch: siteDto(t.to),
    status: t.status,
    note: t.note,
    costs_visible: costs,
    lines,
    prices_fixed: !before,
    transfer_markup: costs && before ? BD04.min_markup_main_to_branch : null,
    total_value: costs ? sum(lines.map((l) => l.value)) : null,
    total_cost_value: costs ? sum(lines.map((l) => l.cost_value)) : null,
    open_short: t.lines.flatMap((l) => l.picks).reduce((a, p) => a + openShort(p), 0),
    resolutions: t.resolutions.map((r) => ({
      ...r,
      sender_posting_id: nextId(),
      receipt_posting_id: r.kind === "found" ? nextId() : null,
      resolved_by_name: nameOf(r.resolved_by) ?? "",
    })),
    created_by: t.created_by,
    created_by_name: nameOf(t.created_by) ?? "",
    created_at: t.created_at,
    updated_by: t.updated_by,
    updated_by_name: nameOf(t.updated_by) ?? "",
    updated_at: t.updated_at,
    submitted_by: t.submitted_by,
    submitted_by_name: nameOf(t.submitted_by),
    submitted_at: t.submitted_at,
    decided_by: t.decided_by,
    decided_by_name: nameOf(t.decided_by),
    decided_at: t.decided_at,
    decision_comment: t.decision_comment,
    cancelled_by: t.cancelled_by,
    cancelled_by_name: nameOf(t.cancelled_by),
    cancelled_at: t.cancelled_at,
    cancel_reason: t.cancel_reason,
    dispatched_by: t.dispatched_by,
    dispatched_by_name: nameOf(t.dispatched_by),
    dispatched_at: t.dispatched_at,
    dispatch_posting_id: fixed ? `${t.id.slice(0, -4)}d001` : null,
    settings_proposal_id: null,
    received_by: t.received_by,
    received_by_name: nameOf(t.received_by),
    received_at: t.received_at,
    receiving_location_id: t.receiving_location_id,
    receiving_location_code:
      mockLocations().find((l) => l.id === t.receiving_location_id)?.code ?? null,
    release_posting_id: null,
    receipt_posting_id: null,
    available_stock: dispatcher
      ? state()
          .batches.filter((b) => t.lines.some((l) => l.sku_id === b.sku_id) && b.available > 0)
          .sort((a, b) => a.expires_on.localeCompare(b.expires_on))
          .map((b) => ({
            batch_id: b.id,
            sku_id: b.sku_id,
            lot_number: b.lot_number,
            expires_on: b.expires_on,
            expiry_precision: b.expiry_precision,
            location_id: mainStore().id,
            location_code: mainStore().code,
            base_quantity: b.available,
            // No order holds transfer stock in the mocks.
            reserved: 0,
          }))
      : [],
    receiving_locations: receiver ? mockLocations().filter((l) => l.branch_id === t.to) : [],
    version: t.version,
  };
}

/** Transfers as My Tasks lists them (mocks/tasks.ts): decided at the supplying site. */
/** Transfers touching these branches, by stage (the inventory overview's card). */
export function transferCounts(branchIds: string[]) {
  const all = state().transfers;
  const touching = all.filter((t) => branchIds.includes(t.from) || branchIds.includes(t.to));
  return {
    awaiting_approval: touching.filter((t) => t.status === "submitted").length,
    awaiting_dispatch: touching.filter((t) => t.status === "approved").length,
    in_transit_in: all.filter((t) => t.status === "dispatched" && branchIds.includes(t.to)).length,
    in_transit_out: all.filter((t) => t.status === "dispatched" && branchIds.includes(t.from))
      .length,
  };
}

/** Approved transfers waiting to leave: work for whoever dispatches at the supplying site. */
function dispatchTaskSources(): TaskSource[] {
  return state()
    .transfers.filter((t) => t.status === "approved")
    .map((t): TaskSource => {
      const from = SITES.find((b) => b.id === t.from)!;
      const to = SITES.find((b) => b.id === t.to)!;
      return {
        task: {
          type: "transfer_dispatch",
          document_id: t.id,
          number: t.number,
          title: `${from.name} → ${to.name}`,
          collection: null,
          agreement_id: null,
          agreement_new: false,
          line_no: null,
          requested_by: nameOf(t.submitted_by),
          requested_at: t.decided_at ?? t.submitted_at!,
          branch: { id: from.id, name: from.name },
          stake: [
            { kind: "lines", count: t.lines.length },
            { kind: "route", from: from.name, to: to.name },
          ],
        },
        waiting: true,
        makers: [],
        permission: "transfers.dispatch",
        checkedAt: t.from,
        decidedBy: null,
        decision: null,
        decidedAt: null,
      };
    });
}

export function transferTaskSources(): TaskSource[] {
  return [...approvalTaskSources(), ...dispatchTaskSources()];
}

function approvalTaskSources(): TaskSource[] {
  return state()
    .transfers.filter((t) => t.submitted_at)
    .map((t): TaskSource => {
      const from = SITES.find((b) => b.id === t.from)!;
      const to = SITES.find((b) => b.id === t.to)!;
      const decided = !!t.decided_at && t.status !== "cancelled";
      return {
        task: {
          type: "transfer",
          document_id: t.id,
          number: t.number,
          title: `${from.name} → ${to.name}`,
          collection: null,
          agreement_id: null,
          agreement_new: false,
          line_no: null,
          requested_by: nameOf(t.submitted_by),
          requested_at: t.submitted_at!,
          branch: { id: from.id, name: from.name },
          stake: [
            { kind: "lines", count: t.lines.length },
            { kind: "route", from: from.name, to: to.name },
          ],
        },
        waiting: t.status === "submitted",
        makers: [t.created_by, t.updated_by, t.submitted_by].filter((x): x is string => !!x),
        permission: "transfers.approve",
        checkedAt: t.from,
        decidedBy: decided ? t.decided_by : null,
        decision: decided ? (t.status === "rejected" ? "rejected" : "approved") : null,
        decidedAt: decided ? t.decided_at : null,
      };
    });
}

function summary(t: Transfer): Schemas["TransferSummaryDto"] {
  return {
    id: t.id,
    number: t.number,
    reference: reference(t.number),
    from_branch: siteDto(t.from),
    to_branch: siteDto(t.to),
    status: t.status,
    line_count: t.lines.length,
    open_short: t.lines.flatMap((l) => l.picks).reduce((a, p) => a + openShort(p), 0),
    created_by: t.created_by,
    created_by_name: nameOf(t.created_by) ?? "",
    created_at: t.created_at,
    dispatched_at: t.dispatched_at,
    received_at: t.received_at,
    version: t.version,
  };
}

function touch(t: Transfer, me: Me) {
  t.version += 1;
  t.updated_by = me.user_id;
  t.updated_at = now();
}

function find(me: Me, id: string): Transfer | Result {
  const t = state().transfers.find((x) => x.id === id);
  if (!t || !(reads(me, t.from) || reads(me, t.to)))
    return fail(404, "NOT_FOUND", "transfer not found");
  return t;
}

const isResult = (x: Transfer | Result): x is Result => "status" in x && "body" in x;
const forbidden = (what: string) => fail(403, "FORBIDDEN", `this needs ${what}`);
const stale = () =>
  fail(409, "VERSION_CONFLICT", "the transfer changed since you read it; reload and try again");
const wrongState = (t: Transfer) => fail(409, "INVALID_STATE", `the transfer is ${t.status}`);

type LineIn = { sku_id: string; unit_code: string; quantity: number };

function linesFrom(input: LineIn[] | undefined): Line[] | Result {
  if (!input || input.length === 0) return invalid("lines", "1-200 lines");
  const out: Line[] = [];
  for (const [i, l] of input.entries()) {
    if (!Number.isInteger(l.quantity) || l.quantity < 1)
      return invalid(`lines[${i}].quantity`, "must be a whole number of 1 or more");
    const per = perUnit(l.sku_id, l.unit_code);
    if (per === null) return invalid(`lines[${i}].unit_code`, "is not an approved unit of the SKU");
    if (out.some((o) => o.sku_id === l.sku_id && o.unit_code === l.unit_code))
      return invalid(`lines[${i}]`, "repeats a SKU and unit: add the quantities on one line");
    out.push({
      line_no: i + 1,
      sku_id: l.sku_id,
      unit_code: l.unit_code,
      per_unit: per,
      quantity: l.quantity,
      average_cost: null,
      transfer_unit_cost: null,
      transfer_price: null,
      picks: [],
    });
  }
  return out;
}

// ------------------------------------------------------------------ handlers

export const transferHandlers = [
  http.get("*/api/v1/transfers", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const visible = SITES.filter((b) => reads(me, b.id)).map((b) => b.id);
    if (visible.length === 0)
      return reply(forbidden("a transfer permission or inventory.stock.read at a site"));
    const q = new URL(request.url).searchParams;
    const status = q.get("status");
    const branch = q.get("branch_id");
    const short = q.get("open_short") === "true";
    const limit = Number(q.get("limit") ?? 50);
    const items = state()
      .transfers.filter((t) => visible.includes(t.from) || visible.includes(t.to))
      .filter((t) => !status || t.status === status)
      .filter((t) => !branch || t.from === branch || t.to === branch)
      .filter((t) => !short || summary(t).open_short > 0)
      .sort((a, b) => b.number - a.number);
    return HttpResponse.json({
      items: items.slice(0, limit).map(summary),
      next_before: items.length > limit ? items[limit - 1]!.number : null,
    });
  }),

  http.post("*/api/v1/transfers", async ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as {
      from_branch_id?: string | null;
      to_branch_id: string;
      note?: string | null;
      lines: LineIn[];
    };
    return idempotent(request, () => {
      const to = SITES.find((b) => b.id === body.to_branch_id);
      if (!to || to.kind !== "branch")
        return invalid("to_branch_id", "transfers go to an active branch");
      if (!can(me, to.id, "transfers.request")) return forbidden(`transfers.request at ${to.name}`);
      const from = body.from_branch_id ?? branches.main.id;
      if (from !== branches.main.id)
        return invalid("from_branch_id", "transfers come from the main warehouse");
      const lines = linesFrom(body.lines);
      if (!Array.isArray(lines)) return lines;
      const s = state();
      const at = now();
      const t: Transfer = {
        id: nextId(),
        number: Math.max(0, ...s.transfers.map((x) => x.number)) + 1,
        from,
        to: to.id,
        status: "draft",
        note: body.note?.trim() || null,
        lines,
        resolutions: [],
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
        cancelled_by: null,
        cancelled_at: null,
        cancel_reason: null,
        dispatched_by: null,
        dispatched_at: null,
        received_by: null,
        received_at: null,
        receiving_location_id: null,
      };
      s.transfers.push(t);
      return { status: 201, body: view(t, me) };
    });
  }),

  http.get("*/api/v1/transfers/:id", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const t = find(me, String(params.id));
    return isResult(t) ? reply(t) : HttpResponse.json(view(t, me));
  }),

  http.patch("*/api/v1/transfers/:id", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as {
      expected_version: number;
      note?: string | null;
      lines?: LineIn[] | null;
    };
    const t = find(me, String(params.id));
    if (isResult(t)) return reply(t);
    if (!can(me, t.to, "transfers.request")) return reply(forbidden("transfers.request"));
    if (t.status !== "draft") return reply(wrongState(t));
    if (body.expected_version !== t.version) return reply(stale());
    if (body.lines) {
      const lines = linesFrom(body.lines);
      if (!Array.isArray(lines)) return reply(lines);
      t.lines = lines;
    }
    if (body.note !== undefined) t.note = body.note?.trim() || null;
    touch(t, me);
    return HttpResponse.json(view(t, me));
  }),

  http.post("*/api/v1/transfers/:id/steps", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as {
      step: "submit" | "approve" | "reject" | "cancel";
      expected_version: number;
      comment?: string | null;
    };
    return idempotent(request, () => {
      const t = find(me, String(params.id));
      if (isResult(t)) return t;
      const comment = body.comment?.trim() || null;
      const approver = can(me, t.from, "transfers.approve");
      const requester = can(me, t.to, "transfers.request");
      const allowed = {
        submit: t.status === "draft",
        approve: t.status === "submitted",
        reject: t.status === "submitted",
        cancel: ["draft", "submitted", "approved"].includes(t.status),
      }[body.step];
      if (!allowed) return wrongState(t);
      if (body.step === "submit" && !requester) return forbidden("transfers.request");
      if ((body.step === "approve" || body.step === "reject") && !approver)
        return forbidden("transfers.approve at the main warehouse");
      if (body.step === "cancel" && !(t.status === "approved" ? approver : requester))
        return forbidden(t.status === "approved" ? "transfers.approve" : "transfers.request");
      if ((body.step === "reject" || body.step === "cancel") && !comment)
        return invalid("comment", "say why");
      if (
        (body.step === "approve" || body.step === "reject") &&
        [t.created_by, t.submitted_by, t.updated_by].includes(me.user_id)
      )
        return fail(
          403,
          "SELF_APPROVAL",
          "SELF_APPROVAL: you drafted, edited or submitted this transfer; someone else decides it",
        );
      if (body.expected_version !== t.version) return stale();
      const at = now();
      if (body.step === "submit") {
        t.status = "submitted";
        t.submitted_by = me.user_id;
        t.submitted_at = at;
      } else if (body.step === "approve" || body.step === "reject") {
        t.status = body.step === "approve" ? "approved" : "rejected";
        t.decided_by = me.user_id;
        t.decided_at = at;
        t.decision_comment = comment;
      } else {
        t.status = "cancelled";
        t.cancelled_by = me.user_id;
        t.cancelled_at = at;
        t.cancel_reason = comment;
      }
      touch(t, me);
      return { status: 200, body: view(t, me) };
    });
  }),

  http.post("*/api/v1/transfers/:id/dispatch", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as {
      expected_version: number;
      picks: Array<{ line_no: number; batch_id: string; location_id: string; quantity: number }>;
    };
    return idempotent(request, () => {
      const t = find(me, String(params.id));
      if (isResult(t)) return t;
      if (!can(me, t.from, "transfers.dispatch")) return forbidden("transfers.dispatch");
      if (t.status !== "approved") return wrongState(t);
      if (body.expected_version !== t.version) return stale();
      if (!body.picks?.length) return invalid("picks", "pick at least one batch");
      const s = state();
      for (const l of t.lines) {
        const picked = body.picks
          .filter((p) => p.line_no === l.line_no)
          .reduce((a, p) => a + p.quantity, 0);
        if (picked > l.quantity) return invalid("picks", `line ${l.line_no}: more than asked for`);
      }
      for (const p of body.picks) {
        const l = t.lines.find((x) => x.line_no === p.line_no);
        const b = s.batches.find((x) => x.id === p.batch_id);
        if (!l || !b || b.sku_id !== l.sku_id)
          return invalid("picks", "not a batch of the line's SKU");
        const need = body.picks
          .filter((x) => x.batch_id === p.batch_id)
          .reduce((a, x) => a + x.quantity * l.per_unit, 0);
        if (need > b.available)
          return fail(409, "INSUFFICIENT_STOCK", `batch ${b.lot_number} holds ${b.available}`);
      }
      for (const l of t.lines) {
        if (!body.picks.some((p) => p.line_no === l.line_no && p.quantity > 0)) continue;
        if (!averageCost(l.sku_id))
          return fail(409, "NO_COST", `${skuNames(l.sku_id).sku_label} has no cost yet`);
      }
      for (const l of t.lines) {
        const mine = body.picks.filter((p) => p.line_no === l.line_no && p.quantity > 0);
        l.picks = mine.map((p, i) => ({
          pick_no: i + 1,
          batch_id: p.batch_id,
          location_id: p.location_id,
          quantity: p.quantity,
          received_quantity: null,
          damaged_quantity: null,
          found_quantity: 0,
          lost_quantity: 0,
        }));
        for (const p of mine)
          s.batches.find((b) => b.id === p.batch_id)!.available -= p.quantity * l.per_unit;
        if (mine.length) Object.assign(l, priceOf(l.sku_id, l.per_unit));
      }
      t.status = "dispatched";
      t.dispatched_by = me.user_id;
      t.dispatched_at = now();
      touch(t, me);
      return { status: 200, body: view(t, me) };
    });
  }),

  http.post("*/api/v1/transfers/:id/receive", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as {
      expected_version: number;
      location_id?: string | null;
      picks: Array<{ line_no: number; pick_no: number; received: number; damaged: number }>;
    };
    return idempotent(request, () => {
      const t = find(me, String(params.id));
      if (isResult(t)) return t;
      if (!can(me, t.to, "transfers.receive")) return forbidden("transfers.receive");
      if (t.status !== "dispatched") return wrongState(t);
      if (body.expected_version !== t.version) return stale();
      const all = t.lines.flatMap((l) => l.picks.map((p) => ({ l, p })));
      for (const { l, p } of all) {
        const r = body.picks.find((x) => x.line_no === l.line_no && x.pick_no === p.pick_no);
        if (!r) return invalid("picks", "count every batch sent");
        if (r.received < 0 || r.damaged < 0 || r.received + r.damaged > p.quantity)
          return invalid("picks", `line ${l.line_no}: more counted than sent`);
      }
      if (body.picks.every((r) => r.received + r.damaged === 0))
        return invalid("picks", "nothing arrived");
      const location =
        body.location_id ?? mockLocations().find((l) => l.branch_id === t.to)?.id ?? null;
      for (const { l, p } of all) {
        const r = body.picks.find((x) => x.line_no === l.line_no && x.pick_no === p.pick_no)!;
        p.received_quantity = r.received;
        p.damaged_quantity = r.damaged;
      }
      t.status = "received";
      t.received_by = me.user_id;
      t.received_at = now();
      t.receiving_location_id = location;
      touch(t, me);
      return { status: 200, body: view(t, me) };
    });
  }),

  http.post("*/api/v1/transfers/:id/resolutions", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const body = (await request.json()) as {
      expected_version: number;
      line_no: number;
      pick_no: number;
      kind: "found" | "lost";
      quantity: number;
      reason: string;
    };
    return idempotent(request, () => {
      const t = find(me, String(params.id));
      if (isResult(t)) return t;
      if (!can(me, t.from, "transfers.approve")) return forbidden("transfers.approve");
      if (t.status !== "received") return wrongState(t);
      if (body.expected_version !== t.version) return stale();
      const p = t.lines
        .find((l) => l.line_no === body.line_no)
        ?.picks.find((x) => x.pick_no === body.pick_no);
      if (!p) return invalid("pick_no", "is not a dispatched batch of this transfer");
      if (!Number.isInteger(body.quantity) || body.quantity < 1 || body.quantity > openShort(p))
        return invalid("quantity", `must be 1 to ${openShort(p)}`);
      if (!body.reason?.trim()) return invalid("reason", "say what happened");
      if (body.kind === "found") p.found_quantity += body.quantity;
      else p.lost_quantity += body.quantity;
      t.resolutions.push({
        id: nextId(),
        line_no: body.line_no,
        pick_no: body.pick_no,
        kind: body.kind,
        quantity: body.quantity,
        reason: body.reason.trim(),
        resolved_by: me.user_id,
        resolved_at: now(),
      });
      touch(t, me);
      return { status: 200, body: view(t, me) };
    });
  }),
];
