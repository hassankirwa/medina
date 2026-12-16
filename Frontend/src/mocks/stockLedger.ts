//! Mock stock ledger for the adjustment screens: balances, adjustment
//! postings and reversals. Synthetic data only. It applies the rules the screens
//! depend on: `inventory.adjust.post` at the branch, one Idempotency-Key per body,
//! never below zero (INSUFFICIENT_STOCK), no adding to an expired batch's available
//! stock (BATCH_EXPIRED), a lot keeps its expiry (BATCH_MISMATCH), and a posting is
//! reversed at most once.

import { delay, http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { approvedSkuUnits, catalogueRecords } from "./catalogue";
import { branches, personas } from "./personas";
import { mockLocations } from "./procurement";

type Bucket = Schemas["StockBucketDto"];
type Posting = Schemas["PostingDto"];
type Line = Schemas["PostedLineDto"];

const T0 = "2026-11-20T08:00:00Z";
const OTHER_USER = "00000000-0000-4000-8000-0000000000a4";
const MAIN = branches.main.id;
const MSA = branches.mombasa.id;

let seq = 0;
const nextId = () => `30000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;

interface Batch {
  id: string;
  sku_id: string;
  lot_number: string;
  expires_on: string;
  expiry_precision: "month" | "day";
}

interface Row {
  branch_id: string;
  location_id: string;
  sku_id: string;
  batch_id: string;
  bucket: Bucket;
  quantity: number;
  last_posting_id: string;
  updated_at: string;
}

interface Ledger {
  locations: Schemas["LocationDto"][];
  batches: Map<string, Batch>;
  rows: Row[];
  postings: Posting[];
  seqs: Map<string, number>;
  keys: Map<string, { body: string; posting: Posting }>;
  seededFor: string | null;
}

// Other mocks that post into the ledger (stock counts) add their seeded postings here.
const seededHooks: Array<() => void> = [];

let ledger: Ledger = empty();

function empty(): Ledger {
  return {
    locations: [],
    batches: new Map(),
    rows: [],
    postings: [],
    seqs: new Map(),
    keys: new Map(),
    seededFor: null,
  };
}

export function resetStockLedger(): void {
  seq = 0;
  ledger = empty();
}

/** Seeds on first use: the catalogue mock decides which SKU is approved, and the
 *  procurement mock owns the locations (it answers GET .../locations). */
function ensureSeeded(): void {
  const sku = approvedSkuUnits()[0]?.sku;
  const locations = mockLocations();
  const wh = locations.find((l) => l.branch_id === MAIN);
  const msa = locations.find((l) => l.branch_id === MSA);
  if (!sku || !wh || !msa || ledger.seededFor === `${sku.id}|${wh.id}`) return;
  resetStockLedger();
  ledger.locations = locations;
  ledger.seededFor = `${sku.id}|${wh.id}`;
  const batch = (lot: string, expires_on: string, precision: "month" | "day") => {
    const b = {
      id: nextId(),
      sku_id: sku.id,
      lot_number: lot,
      expires_on,
      expiry_precision: precision,
    };
    ledger.batches.set(b.id, b);
    return b;
  };
  const b1 = batch("SYN-LOT-1", "2028-03-01", "month");
  const b2 = batch("SYN-LOT-2", "2028-06-15", "day");
  const b0 = batch("SYN-LOT-0", "2026-10-01", "month");
  const row = (
    branch_id: string,
    location_id: string,
    batch_id: string,
    bucket: Bucket,
    quantity: number,
  ) =>
    ledger.rows.push({
      branch_id,
      location_id,
      sku_id: sku.id,
      batch_id,
      bucket,
      quantity,
      last_posting_id: nextId(),
      updated_at: T0,
    });
  row(MAIN, wh.id, b1.id, "available", 1200);
  row(MAIN, wh.id, b2.id, "quarantine", 100);
  row(MSA, msa.id, b1.id, "available", 244); // 240 after the earlier adjustment below;
  row(MSA, msa.id, b0.id, "available", 30);
  // One earlier adjustment at Mombasa, by someone else.
  ledger.seqs.set(MSA, 11);
  const earlier = record(MSA, OTHER_USER, "Damaged: two cartons wet after a roof leak", [
    {
      location_id: msa.id,
      sku_id: sku.id,
      batch_id: b1.id,
      bucket: "available",
      quantity: -4,
      unit: sku.base_unit,
    },
  ]);
  earlier.posted_at = "2026-11-28T10:15:00Z";
  for (const hook of seededHooks) hook();
}

/** Runs `hook` each time the ledger is seeded afresh, after its own postings. */
export function onLedgerSeeded(hook: () => void): void {
  seededHooks.push(hook);
}

/** Seeds the ledger now if it is not yet (another mock is about to post). */
export function ensureLedger(): void {
  ensureSeeded();
}

/**
 * Records an approved stock count's variances as one `count` posting (ADR 0018) and
 * returns its id. Lines carry signed base units; zero lines are left out by the caller.
 */
export function recordCountPosting(
  branchId: string,
  by: string,
  document: { id: string; reference: string },
  lines: Array<{
    location_id: string;
    sku_id: string;
    batch_id: string;
    bucket: Bucket;
    quantity: number;
    unit: string;
  }>,
  postedAt?: string,
): string {
  const p = record(branchId, by, `Stock count ${document.reference}`, lines, undefined, {
    kind: "count",
    source_type: "stock_count",
    document: { kind: "stock_count", ...document },
  });
  if (postedAt) p.posted_at = postedAt;
  return p.id;
}

function persona(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function can(me: Me, branchId: string, permission: string): boolean {
  if (me.organization_permissions.includes(permission)) return true;
  return !!me.branches.find((b) => b.branch.id === branchId)?.permissions.includes(permission);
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

const today = () => new Date().toISOString().slice(0, 10);
const isExpired = (b: Batch) => b.expires_on <= today();

function batchDetail(b: Batch, me: Me, branchId: string) {
  return can(me, branchId, "inventory.batch.read")
    ? { lot_number: b.lot_number, expires_on: b.expires_on, expiry_precision: b.expiry_precision }
    : null;
}

function locationCode(id: string) {
  return ledger.locations.find((l) => l.id === id)?.code ?? "?";
}

interface LineIn {
  location_id: string;
  sku_id: string;
  batch_id: string;
  bucket: Bucket;
  quantity: number;
  unit: string;
  entered?: number;
  factor?: [number, number];
  uom?: string | null;
}

/** Writes a posting and moves the balances (checks are done by the caller). */
function record(
  branchId: string,
  by: string,
  reason: string,
  lines: LineIn[],
  reverses?: string,
  as?: { kind: Posting["kind"]; source_type: string; document: Posting["document"] },
): Posting {
  const n = (ledger.seqs.get(branchId) ?? 0) + 1;
  ledger.seqs.set(branchId, n);
  const id = nextId();
  const now = new Date().toISOString();
  const posted: Line[] = lines.map((l, i) => {
    let row = ledger.rows.find(
      (r) =>
        r.branch_id === branchId &&
        r.location_id === l.location_id &&
        r.batch_id === l.batch_id &&
        r.bucket === l.bucket,
    );
    if (!row) {
      row = {
        branch_id: branchId,
        location_id: l.location_id,
        sku_id: l.sku_id,
        batch_id: l.batch_id,
        bucket: l.bucket,
        quantity: 0,
        last_posting_id: id,
        updated_at: now,
      };
      ledger.rows.push(row);
    }
    row.quantity += l.quantity;
    row.last_posting_id = id;
    row.updated_at = now;
    return {
      line_no: i + 1,
      location_id: l.location_id,
      sku_id: l.sku_id,
      batch_id: l.batch_id,
      batch: null,
      bucket: l.bucket,
      quantity: l.quantity,
      entered_quantity: l.entered ?? Math.abs(l.quantity),
      entered_unit: l.unit,
      factor_numerator: l.factor?.[0] ?? 1,
      factor_denominator: l.factor?.[1] ?? 1,
      sku_uom_id: l.uom ?? null,
    };
  });
  const posting: Posting = {
    id,
    branch_id: branchId,
    site_seq: n,
    kind: as?.kind ?? (reverses ? "reversal" : "adjustment"),
    source_type: as?.source_type ?? (reverses ? "posting_reversal" : "stock_adjustment"),
    source_id: nextId(),
    document: as?.document ?? null,
    reason,
    reverses_posting_id: reverses ?? null,
    reversed_by_posting_id: null,
    posted_by: by,
    posted_at: now,
    lines: posted,
  };
  ledger.postings.push(posting);
  return posting;
}

/** A posting as `me` sees it: lot numbers only with batch access there. */
function view(p: Posting, me: Me): Posting {
  return {
    ...p,
    lines: p.lines.map((l) => {
      const b = ledger.batches.get(l.batch_id);
      return { ...l, batch: b ? batchDetail(b, me, p.branch_id) : null };
    }),
  };
}

/** The poster's name, as the API joins it. */
function posterName(userId: string): string {
  for (const p of personas) {
    if ("user_id" in p.me && p.me.user_id === userId) return p.me.display_name;
  }
  return "Another user";
}

function summary(p: Posting) {
  const { lines, ...rest } = p;
  const records = catalogueRecords();
  const skus = [...new Set(lines.map((l) => l.sku_id))]
    .map((id) => records.get(id))
    .filter((r): r is Extract<NonNullable<typeof r>, { entity: "sku" }> => r?.entity === "sku")
    .sort((a, b) => a.stock_code.localeCompare(b.stock_code));
  return {
    ...rest,
    line_count: lines.length,
    sku_count: new Set(lines.map((l) => l.sku_id)).size,
    skus: skus
      .slice(0, 3)
      .map((k) => ({ sku_id: k.id, stock_code: k.stock_code, label: k.display_label })),
    posted_by_name: posterName(p.posted_by),
  };
}

const known = (branchId: string) => Object.values(branches).some((b) => b.id === branchId);

export const stockLedgerHandlers = [
  http.get("*/api/v1/branches/:branch/stock/balances", ({ params, request }) => {
    ensureSeeded();
    const me = persona(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branchId = String(params.branch);
    if (!known(branchId)) return err(404, "NOT_FOUND", "branch not found");
    if (!can(me, branchId, "inventory.stock.read"))
      return err(403, "FORBIDDEN", "You can't read stock at this branch.");
    const url = new URL(request.url);
    const skuId = url.searchParams.get("sku_id");
    const includeEmpty = url.searchParams.get("include_empty") === "true";
    const items = ledger.rows
      .filter((r) => r.branch_id === branchId && (!skuId || r.sku_id === skuId))
      .filter((r) => includeEmpty || r.quantity > 0)
      .map((r) => {
        const b = ledger.batches.get(r.batch_id)!;
        const expired = isExpired(b);
        return {
          location_id: r.location_id,
          location_code: locationCode(r.location_id),
          sku_id: r.sku_id,
          batch_id: r.batch_id,
          batch: batchDetail(b, me, branchId),
          bucket: r.bucket,
          quantity: r.quantity,
          expired,
          usable: r.bucket === "available" && !expired,
          // The ledger mock keeps no orders, so nothing is reserved here.
          reserved: 0,
          available_to_promise: r.bucket === "available" && !expired ? r.quantity : 0,
          last_posting_id: r.last_posting_id,
          updated_at: r.updated_at,
        };
      });
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/branches/:branch/stock/adjustments", async ({ params, request }) => {
    await delay(200);
    ensureSeeded();
    const me = persona(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branchId = String(params.branch);
    if (!known(branchId)) return err(404, "NOT_FOUND", "branch not found");
    if (!can(me, branchId, "inventory.adjust.post"))
      return err(403, "FORBIDDEN", "You can't post adjustments at this branch.");
    const key = request.headers.get("Idempotency-Key");
    if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "Send an Idempotency-Key header.");
    const raw = await request.text();
    const seen = ledger.keys.get(key);
    if (seen) {
      return seen.body === raw
        ? HttpResponse.json(view(seen.posting, me), { status: 201 })
        : err(409, "IDEMPOTENCY_CONFLICT", "This key was used with another request.");
    }
    const body = JSON.parse(raw) as Schemas["AdjustmentRequest"];
    const reason = body.reason?.trim() ?? "";
    if (!reason || reason.length > 500)
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        { field: "reason", message: "must be 1-500 characters" },
      ]);
    const units = approvedSkuUnits();
    const lines: LineIn[] = [];
    for (const [i, l] of body.lines.entries()) {
      const skuUnits = units.find((u) => u.sku.id === l.sku_id);
      if (!skuUnits) return err(404, "NOT_FOUND", `line ${i + 1}: SKU not found`);
      if (l.quantity === 0 || !Number.isInteger(l.quantity))
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: `lines[${i}].quantity`, message: "must be a whole number other than 0" },
        ]);
      const uom = skuUnits.units.find((u) => u.unit_code === l.unit);
      if (l.unit !== skuUnits.sku.base_unit && !uom)
        return err(
          422,
          "INVALID_UOM",
          `line ${i + 1}: the SKU has no approved unit \`${l.unit}\``,
          [{ field: `lines[${i}].unit`, message: "not an approved unit of the SKU" }],
        );
      const [num, den] = uom ? [uom.numerator, uom.denominator] : [1, 1];
      if ((Math.abs(l.quantity) * num) % den !== 0)
        return err(422, "QUANTITY_PRECISION", `line ${i + 1}: not a whole number of base units`);
      const base = (l.quantity * num) / den;
      const loc = ledger.locations.find((x) => x.id === l.location_id && x.branch_id === branchId);
      if (!loc) return err(404, "NOT_FOUND", `line ${i + 1}: location not found at this branch`);
      let batch: Batch | undefined;
      if (l.batch_id) {
        batch = ledger.batches.get(l.batch_id);
        if (!batch || batch.sku_id !== l.sku_id)
          return err(404, "NOT_FOUND", `line ${i + 1}: batch not found`);
      } else if (l.lot_number && l.expiry) {
        if (base < 0)
          return err(422, "VALIDATION_FAILED", "Check the fields.", [
            {
              field: `lines[${i}].lot_number`,
              message: "only a line that adds stock may name a new lot",
            },
          ]);
        const precision = l.expiry.length === 7 ? "month" : "day";
        const expires_on = precision === "month" ? `${l.expiry}-01` : l.expiry;
        batch = [...ledger.batches.values()].find(
          (b) => b.sku_id === l.sku_id && b.lot_number === l.lot_number,
        );
        if (batch && batch.expires_on !== expires_on)
          return err(
            409,
            "BATCH_MISMATCH",
            `line ${i + 1}: this lot is recorded for the SKU with another expiry; check the pack`,
          );
        if (!batch) {
          batch = {
            id: nextId(),
            sku_id: l.sku_id,
            lot_number: l.lot_number,
            expires_on,
            expiry_precision: precision,
          };
          ledger.batches.set(batch.id, batch);
        }
      } else {
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: `lines[${i}].batch_id`, message: "give batch_id, or lot_number and expiry" },
        ]);
      }
      const row = ledger.rows.find(
        (r) =>
          r.branch_id === branchId &&
          r.location_id === loc.id &&
          r.batch_id === batch.id &&
          r.bucket === l.bucket,
      );
      if (base < 0 && (row?.quantity ?? 0) < -base)
        return err(
          409,
          "INSUFFICIENT_STOCK",
          `line ${i + 1}: ${row?.quantity ?? 0} base units ${l.bucket} at this location and batch, ${-base} needed`,
        );
      if (base > 0 && l.bucket === "available" && isExpired(batch))
        return err(
          409,
          "BATCH_EXPIRED",
          `line ${i + 1}: the batch has expired at this site; its stock cannot be issued or made available`,
        );
      lines.push({
        location_id: loc.id,
        sku_id: l.sku_id,
        batch_id: batch.id,
        bucket: l.bucket,
        quantity: base,
        unit: l.unit,
        entered: Math.abs(l.quantity),
        factor: [num, den],
        uom: uom?.id ?? null,
      });
    }
    const posting = record(branchId, me.user_id, reason, lines);
    ledger.keys.set(key, { body: raw, posting });
    return HttpResponse.json(view(posting, me), { status: 201 });
  }),

  // The mock writes balances only through postings, so the ledger always agrees.
  http.get("*/api/v1/branches/:branch/stock/reconciliation", ({ params, request }) => {
    ensureSeeded();
    const me = persona(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branchId = String(params.branch);
    if (!known(branchId)) return err(404, "NOT_FOUND", "branch not found");
    if (!can(me, branchId, "inventory.stock.read"))
      return err(403, "FORBIDDEN", "You can't read stock at this branch.");
    return HttpResponse.json({
      branch_id: branchId,
      balanced: true,
      differences: [],
      checked_at: new Date().toISOString(),
    } satisfies Schemas["ReconciliationDto"]);
  }),

  http.get("*/api/v1/branches/:branch/stock/postings", ({ params, request }) => {
    ensureSeeded();
    const me = persona(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branchId = String(params.branch);
    if (!known(branchId)) return err(404, "NOT_FOUND", "branch not found");
    if (!can(me, branchId, "inventory.stock.read"))
      return err(403, "FORBIDDEN", "You can't read stock at this branch.");
    const url = new URL(request.url);
    const kind = url.searchParams.get("kind");
    const limit = Number(url.searchParams.get("limit") ?? 50);
    const before = url.searchParams.get("before");
    const skuId = url.searchParams.get("sku_id");
    const from = url.searchParams.get("from");
    const to = url.searchParams.get("to");
    const sourceType = url.searchParams.get("source_type");
    const day = (iso: string) => iso.slice(0, 10);
    const all = ledger.postings
      .filter((p) => p.branch_id === branchId && (!kind || p.kind === kind))
      .filter((p) => !before || p.site_seq < Number(before))
      .filter((p) => !skuId || p.lines.some((l) => l.sku_id === skuId))
      .filter((p) => !from || day(p.posted_at) >= from)
      .filter((p) => !to || day(p.posted_at) <= to)
      .filter((p) => !sourceType || p.source_type === sourceType)
      .sort((a, b) => b.site_seq - a.site_seq);
    const items = all.slice(0, limit);
    return HttpResponse.json({
      items: items.map(summary),
      next_before: all.length > limit ? (items[items.length - 1]?.site_seq ?? null) : null,
    });
  }),

  http.get("*/api/v1/stock/postings/:id", ({ params, request }) => {
    ensureSeeded();
    const me = persona(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const p = ledger.postings.find((x) => x.id === params.id);
    if (!p || !can(me, p.branch_id, "inventory.stock.read"))
      return err(404, "NOT_FOUND", "posting not found");
    return HttpResponse.json(view(p, me));
  }),

  http.post("*/api/v1/stock/postings/:id/reverse", async ({ params, request }) => {
    await delay(150);
    ensureSeeded();
    const me = persona(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const p = ledger.postings.find((x) => x.id === params.id);
    if (!p || !can(me, p.branch_id, "inventory.stock.read"))
      return err(404, "NOT_FOUND", "posting not found");
    if (!can(me, p.branch_id, "inventory.adjust.post"))
      return err(403, "FORBIDDEN", "You can't post adjustments at this branch.");
    const key = request.headers.get("Idempotency-Key");
    if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "Send an Idempotency-Key header.");
    const raw = await request.text();
    const seen = ledger.keys.get(key);
    if (seen) {
      return seen.body === raw
        ? HttpResponse.json(view(seen.posting, me), { status: 201 })
        : err(409, "IDEMPOTENCY_CONFLICT", "This key was used with another request.");
    }
    const reason = ((JSON.parse(raw) as { reason?: string }).reason ?? "").trim();
    if (!reason)
      return err(422, "VALIDATION_FAILED", "A reason is required.", [
        { field: "reason", message: "is required" },
      ]);
    if (p.kind === "reversal") return err(409, "INVALID_STATE", "a reversal is never reversed");
    if (p.kind === "count")
      return err(409, "INVALID_STATE", "a count posting is corrected by a new count");
    if (p.reversed_by_posting_id)
      return err(409, "ALREADY_REVERSED", "this posting was already reversed");
    for (const l of p.lines) {
      const row = ledger.rows.find(
        (r) =>
          r.branch_id === p.branch_id &&
          r.location_id === l.location_id &&
          r.batch_id === l.batch_id &&
          r.bucket === l.bucket,
      );
      if (l.quantity > 0 && (row?.quantity ?? 0) < l.quantity)
        return err(409, "INSUFFICIENT_STOCK", `line ${l.line_no}: the stock it added is gone`);
    }
    const reversal = record(
      p.branch_id,
      me.user_id,
      reason,
      p.lines.map((l) => ({
        location_id: l.location_id,
        sku_id: l.sku_id,
        batch_id: l.batch_id,
        bucket: l.bucket,
        quantity: -l.quantity,
        unit: l.entered_unit,
        entered: l.entered_quantity,
        factor: [l.factor_numerator, l.factor_denominator],
        uom: l.sku_uom_id ?? null,
      })),
      p.id,
    );
    p.reversed_by_posting_id = reversal.id;
    ledger.keys.set(key, { body: raw, posting: reversal });
    return HttpResponse.json(view(reversal, me), { status: 201 });
  }),
];
