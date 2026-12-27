//! Mock put-away and refill (warehouse plan Phase 5). Like the API: everything needs
//! warehouse.stock.move at the site, except setting a pick bin (warehouse.bins.manage; reading
//! the settings takes either). Storage rules hold on every route: a controlled product only in
//! the controlled zone, a cold-chain product only in the cold room, a whole pallet only in the
//! pallet racks or a dispatch lane (STORAGE_RULE). A refill from a later lot than the earliest
//! waiting needs a reason (LOT_ORDER). A pick bin has at most one open refill. The same
//! Idempotency-Key returns the first answer.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { approvedSkuUnits } from "./catalogue";
import { addMockBins } from "./locations";
import { branches, personas } from "./personas";

type Waiting = Schemas["WaitingStockDto"];
type Setting = Schemas["PickBinSettingDto"];
type Task = Schemas["WarehouseTaskDto"];
type Source = Schemas["RefillSourceDto"];
type Bin = Schemas["BinDto"];

const SITE = branches.main.id;
const PARA = "00000000-0000-4000-8000-0000000005a1";
const MORPH = "00000000-0000-4000-8000-0000000005a2";
const INSULIN = "00000000-0000-4000-8000-0000000005a3";
const PALLET = "00000000-0000-4000-8000-0000000005c1";

interface Sku {
  code: string;
  name: string;
  unit: string;
  controlled: boolean | null;
  cold: boolean;
}
const SKUS: Record<string, Sku> = {
  [PARA]: {
    code: "SKU-PARA500",
    name: "Paracetamol 500mg tablets",
    unit: "tablet",
    controlled: false,
    cold: false,
  },
  [MORPH]: {
    code: "SKU-MORPH10",
    name: "Morphine 10mg/mL injection",
    unit: "ampoule",
    controlled: true,
    cold: false,
  },
  [INSULIN]: {
    code: "SKU-INSGLA",
    name: "Insulin glargine 100 IU/mL",
    unit: "pen",
    controlled: false,
    cold: true,
  },
};

let bins: Bin[] = [];
let waiting: Waiting[] = [];
let sources: Array<Source & { sku_id: string }> = [];
let settings: Setting[] = [];
let tasks: Task[] = [];
let answers = new Map<string, unknown>();
let seq = 0;

const id = (n: number) => `00000000-0000-4000-8000-${String(900000 + n).padStart(12, "0")}`;
const bin = (code: string) => bins.find((b) => b.code === code)!;
const T0 = "2026-12-27T07:30:00Z";

function skuOf(skuId: string): Sku | null {
  if (SKUS[skuId]) return SKUS[skuId];
  const found = approvedSkuUnits().find((s) => s.sku.id === skuId)?.sku;
  return found
    ? {
        code: found.stock_code,
        name: found.display_label,
        unit: found.base_unit,
        controlled: false,
        cold: false,
      }
    : null;
}

export function resetPutAway(): void {
  seq = 0;
  answers = new Map();
  bins = addMockBins(SITE, [
    ["H1-RECV-A01-1A", "receiving", { has_stock: true }],
    ["H2-BULK-A01-1A", "bulk", { has_stock: true }],
    ["H2-BULK-A02-1A", "bulk", { has_stock: true }],
    ["H2-BULK-A03-1A", "bulk"],
    ["H3-PICK-A01-1A", "pick", { single_sku: true, has_stock: true }],
    ["H3-PICK-A01-1B", "pick", { single_sku: true }],
    ["H3-PICK-A02-1A", "pick", { single_sku: true }],
    ["H1-CTRL-A01-1A", "controlled"],
    ["H1-COLD-A01-1A", "cold"],
    ["H1-DISP-A01-1A", "dispatch"],
  ]);
  const recv = bin("H1-RECV-A01-1A");
  const lot = (sku: string, n: number, lotNumber: string, expires: string, quantity: number) => {
    const s = SKUS[sku]!;
    return {
      location_id: recv.id,
      location_code: recv.code,
      zone_type: "receiving",
      sku_id: sku,
      sku_code: s.code,
      product_name: s.name,
      batch_id: id(n),
      lot_number: lotNumber,
      expires_on: expires,
      quantity,
      base_unit: s.unit,
      cold_chain: s.cold,
      controlled: s.controlled,
      units: [] as Schemas["UnitRefDto"][],
    };
  };
  waiting = [
    {
      ...lot(PARA, 1, "PA-2405", "2027-09-30", 1200),
      units: [{ id: PALLET, sscc: "395212340000000017", kind: "pallet" }],
    },
    lot(MORPH, 2, "MO-77", "2027-04-30", 50),
    lot(INSULIN, 3, "IN-5", "2027-02-28", 40),
  ];
  const b1 = bin("H2-BULK-A01-1A");
  const b2 = bin("H2-BULK-A02-1A");
  sources = [
    { sku_id: PARA, location_id: b1.id, location_code: b1.code, batch_id: id(4) },
    { sku_id: PARA, location_id: b2.id, location_code: b2.code, batch_id: id(5) },
  ].map((s, i) => ({
    ...s,
    lot_number: i === 0 ? "PA-2311" : "PA-2402",
    expires_on: i === 0 ? "2027-01-31" : "2027-06-30",
    quantity: i === 0 ? 120 : 600,
  }));
  const pick = bin("H3-PICK-A01-1A");
  settings = [
    {
      location_id: pick.id,
      location_code: pick.code,
      sku_id: PARA,
      sku_code: SKUS[PARA]!.code,
      product_name: SKUS[PARA]!.name,
      base_unit: "tablet",
      min_units: 100,
      max_units: 300,
      on_hand: 20,
      open_task_id: null,
      version: 1,
    },
  ];
  tasks = [];
  raiseRefill(settings[0]!, null);
  const done = raiseRefill(
    { ...settings[0]!, location_id: bin("H3-PICK-A02-1A").id, location_code: "H3-PICK-A02-1A" },
    "Peter Mwangi",
  );
  Object.assign(done, {
    status: "done",
    from_code: b1.code,
    lot_number: "PA-2311",
    moved_quantity: 100,
    done_by_name: "Peter Mwangi",
    done_at: T0,
  });
}

function raiseRefill(s: Setting, by: string | null): Task {
  seq += 1;
  const t: Task = {
    id: id(100 + seq),
    branch_id: SITE,
    kind: "refill",
    status: "open",
    sku_id: s.sku_id,
    sku_code: s.sku_code,
    product_name: s.product_name,
    base_unit: s.base_unit,
    to_location_id: s.location_id,
    to_code: s.location_code,
    quantity: s.max_units - s.on_hand,
    from_location_id: null,
    from_code: null,
    lift_code: null,
    batch_id: null,
    lot_number: null,
    moved_quantity: null,
    lot_reason: null,
    created_by_name: by,
    created_at: T0,
    done_by_name: null,
    done_at: null,
    cancel_reason: null,
    version: 1,
    sources: [],
  };
  tasks.unshift(t);
  s.open_task_id = t.id;
  return t;
}

/** One open refill per pick bin: raised when the bin is below its minimum and has none. */
function checkLow(s: Setting) {
  const open = tasks.some(
    (t) => t.to_location_id === s.location_id && (t.status === "open" || t.status === "in_lift"),
  );
  if (s.on_hand < s.min_units && !open) raiseRefill(s, null);
}

function who(request: Request): Me | null {
  const pid = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === pid);
  return p && !("error" in p.me) ? p.me : null;
}

function can(me: Me, branchId: string, ...perms: string[]) {
  const here = me.branches.find((b) => b.branch.id === branchId)?.permissions ?? [];
  return perms.some((p) => here.includes(p));
}

function err(status: number, code: string, message: string, fields?: unknown[]) {
  return HttpResponse.json(
    { code, message, request_id: "mock", ...(fields ? { details: { fields } } : {}) },
    { status },
  );
}

function once(request: Request, scope: string, run: () => Response): Response {
  const k = `${scope}:${request.headers.get("Idempotency-Key") ?? ""}`;
  const seen = answers.get(k);
  if (seen) return HttpResponse.json(seen as object);
  const res = run();
  if (res.ok)
    void res
      .clone()
      .json()
      .then((b: unknown) => answers.set(k, b));
  return res;
}

type GoodsBody = Schemas["PutAwayGoodsRequest"] & {
  to_dispatch?: boolean;
  to_location_id?: string;
};

/** The waiting row and quantity the goods name, or an error response. */
function goodsOf(b: GoodsBody): { row: Waiting; quantity: number; unit: boolean } | Response {
  if (b.handling_unit_id) {
    const row = waiting.find(
      (w) =>
        w.location_id === b.from_location_id && w.units.some((u) => u.id === b.handling_unit_id),
    );
    if (!row) return err(409, "UNIT_NOT_HERE", "that pallet or case is not at this location");
    return { row, quantity: row.quantity, unit: true };
  }
  const row = waiting.find(
    (w) =>
      w.location_id === b.from_location_id && w.batch_id === b.batch_id && w.sku_id === b.sku_id,
  );
  if (!row) return err(409, "NOT_RELEASED", "no released stock of that lot here");
  const q = b.quantity ?? 0;
  if (!Number.isInteger(q) || q <= 0)
    return err(422, "VALIDATION_FAILED", "Check the fields.", [
      { field: "quantity", message: "must be more than 0" },
    ]);
  return { row, quantity: q, unit: false };
}

function zoneFor(row: Waiting, unit: boolean, toDispatch: boolean): string {
  if (toDispatch) return "dispatch";
  if (row.controlled) return "controlled";
  if (row.cold_chain) return "cold";
  return unit ? "bulk" : "pick";
}

function storageRule(row: Waiting, unit: boolean, zone: string): string | null {
  if (row.controlled && zone !== "controlled")
    return "a controlled product is stored only in the controlled zone";
  if (!row.controlled && zone === "controlled")
    return "only controlled products are stored in the controlled zone";
  if (row.cold_chain && zone !== "cold")
    return "a cold-chain product is stored only in the cold room";
  if (unit && zone !== "bulk" && zone !== "dispatch" && zone !== "cold" && zone !== "controlled")
    return "a whole pallet goes to the pallet racks or a dispatch lane";
  return null;
}

function withSources(t: Task): Task {
  if (t.status !== "open") return t;
  return {
    ...t,
    sources: sources
      .filter((s) => s.sku_id === t.sku_id && s.quantity > 0)
      .sort((a, b) => a.expires_on.localeCompare(b.expires_on))
      .map(({ sku_id: _sku, ...s }) => s),
  };
}

const hallOf = (locationId: string) => bins.find((b) => b.id === locationId)?.hall ?? null;
const meName = (me: Me) => me.display_name;

function taskOr(params: Record<string, unknown>, me: Me): Task | Response {
  const t = tasks.find((x) => x.id === params.id);
  if (!t) return err(404, "NOT_FOUND", "task not found");
  if (!can(me, t.branch_id, "warehouse.stock.move"))
    return err(403, "FORBIDDEN", "missing permission warehouse.stock.move");
  return t;
}

export const putAwayHandlers = [
  http.get("*/api/v1/branches/:branch/put-away", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, String(params.branch), "warehouse.stock.move"))
      return err(403, "FORBIDDEN", "missing permission warehouse.stock.move");
    return HttpResponse.json(params.branch === SITE ? waiting.filter((w) => w.quantity > 0) : []);
  }),

  http.post("*/api/v1/branches/:branch/put-away/suggestions", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, String(params.branch), "warehouse.stock.move"))
      return err(403, "FORBIDDEN", "missing permission warehouse.stock.move");
    const body = (await request.json()) as GoodsBody;
    const g = goodsOf(body);
    if (g instanceof Response) return g;
    if (body.to_dispatch && !g.unit)
      return err(409, "WHOLE_UNIT_ONLY", "only a whole pallet or case goes to a dispatch lane");
    if (g.row.controlled === null)
      return err(409, "CONTROLLED_UNKNOWN", "the pharmacist has not decided if it is controlled");
    const zone = zoneFor(g.row, g.unit, !!body.to_dispatch);
    const list = bins
      .filter((b) => b.zone_type === zone && b.active)
      .map((b) => {
        const holds = settings.some((s) => s.location_id === b.id && s.sku_id === g.row.sku_id);
        return {
          location_id: b.id,
          code: b.code,
          why: holds ? "Holds this product already" : b.has_stock ? "Has room" : "Empty",
          holds,
        };
      })
      .sort((a, b) => Number(b.holds) - Number(a.holds))
      .slice(0, 5)
      .map(({ holds: _h, ...b }) => b);
    if (list.length === 0) return err(409, "NO_BIN", "no free bin in that zone");
    return HttpResponse.json({ zone_type: zone, bins: list });
  }),

  http.post("*/api/v1/branches/:branch/put-away", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, String(params.branch), "warehouse.stock.move"))
      return err(403, "FORBIDDEN", "missing permission warehouse.stock.move");
    const body = (await request.json()) as GoodsBody & { to_location_id: string };
    return once(request, "put-away", () => {
      const g = goodsOf(body);
      if (g instanceof Response) return g;
      const to = bins.find((b) => b.id === body.to_location_id);
      if (!to || to.branch_id !== params.branch) return err(404, "NOT_FOUND", "location not found");
      if (!to.active) return err(409, "ZONE_STATUS", "that bin is closed");
      const rule = storageRule(g.row, g.unit, to.zone_type);
      if (rule) return err(409, "STORAGE_RULE", rule);
      if (g.quantity > g.row.quantity)
        return err(409, "INSUFFICIENT_STOCK", `only ${g.row.quantity} here`);
      g.row.quantity -= g.quantity;
      const unit = g.unit ? g.row.units.find((u) => u.id === body.handling_unit_id) : undefined;
      if (unit) g.row.units = g.row.units.filter((u) => u !== unit);
      to.has_stock = true;
      const s = settings.find((x) => x.location_id === to.id && x.sku_id === g.row.sku_id);
      if (s) s.on_hand += g.quantity;
      seq += 1;
      return HttpResponse.json(
        {
          id: id(500 + seq),
          posting_id: id(700 + seq),
          from_code: g.row.location_code,
          to_code: to.code,
          to_zone_type: to.zone_type,
          handling_unit: unit ?? null,
        },
        { status: 201 },
      );
    });
  }),

  http.get("*/api/v1/branches/:branch/pick-bin-settings", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, String(params.branch), "warehouse.stock.move", "warehouse.bins.manage"))
      return err(403, "FORBIDDEN", "missing permission warehouse.bins.manage");
    return HttpResponse.json(params.branch === SITE ? settings : []);
  }),

  http.put("*/api/v1/branches/:branch/pick-bin-settings/:location", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, String(params.branch), "warehouse.bins.manage"))
      return err(403, "FORBIDDEN", "missing permission warehouse.bins.manage");
    const body = (await request.json()) as Schemas["SetPickBinRequest"];
    return once(request, "pick-bin", () => {
      const loc = bins.find((b) => b.id === params.location && b.branch_id === params.branch);
      if (!loc) return err(404, "NOT_FOUND", "location not found");
      if (loc.zone_type !== "pick")
        return err(409, "NOT_PICK_BIN", "that location is not a pick bin");
      const sku = skuOf(body.sku_id);
      if (!sku) return err(404, "NOT_FOUND", "SKU not found");
      if (sku.controlled !== false || sku.cold)
        return err(409, "PICK_BIN_SETTING", "that product may not be stored in a pick bin");
      if (body.min_units < 0 || body.max_units <= body.min_units)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "max_units", message: "must be more than the minimum" },
        ]);
      let s = settings.find((x) => x.location_id === loc.id);
      if (s && body.expected_version !== s.version)
        return err(409, "VERSION_CONFLICT", "Someone changed it first.");
      if (!s) {
        s = {
          location_id: loc.id,
          location_code: loc.code,
          sku_id: body.sku_id,
          sku_code: sku.code,
          product_name: sku.name,
          base_unit: sku.unit,
          min_units: 0,
          max_units: 0,
          on_hand: 0,
          open_task_id: null,
          version: 0,
        };
        settings.push(s);
      }
      Object.assign(s, {
        sku_id: body.sku_id,
        sku_code: sku.code,
        product_name: sku.name,
        base_unit: sku.unit,
        min_units: body.min_units,
        max_units: body.max_units,
        version: s.version + 1,
      });
      checkLow(s);
      return HttpResponse.json(s);
    });
  }),

  http.get("*/api/v1/branches/:branch/warehouse-tasks", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!can(me, String(params.branch), "warehouse.stock.move"))
      return err(403, "FORBIDDEN", "missing permission warehouse.stock.move");
    const all = new URL(request.url).searchParams.get("status") === "all";
    return HttpResponse.json(
      tasks.filter(
        (t) =>
          t.branch_id === params.branch && (all || t.status === "open" || t.status === "in_lift"),
      ),
    );
  }),

  http.get("*/api/v1/warehouse-tasks/:id", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const t = taskOr(params, me);
    return t instanceof Response ? t : HttpResponse.json(withSources(t));
  }),

  http.post("*/api/v1/warehouse-tasks/:id/take", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const t = taskOr(params, me);
    if (t instanceof Response) return t;
    const body = (await request.json()) as Schemas["TakeRefillRequest"];
    return once(request, `take:${t.id}`, () => {
      if (t.status !== "open") return err(409, "TASK_NOT_OPEN", `this task is ${t.status}`);
      if (body.expected_version !== t.version)
        return err(409, "VERSION_CONFLICT", "Someone changed it first.");
      if (!Number.isInteger(body.quantity) || body.quantity <= 0)
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "quantity", message: "must be more than 0" },
        ]);
      const open = withSources(t).sources;
      const chosen = sources.find(
        (s) =>
          s.sku_id === t.sku_id &&
          s.location_id === body.from_location_id &&
          s.batch_id === body.batch_id,
      );
      if (!chosen || chosen.quantity < body.quantity)
        return err(409, "NOT_RELEASED", `only ${chosen?.quantity ?? 0} released there`);
      const reason = body.lot_reason?.trim();
      if (open[0] && chosen.expires_on > open[0].expires_on && !reason)
        return err(
          409,
          "LOT_ORDER",
          "an earlier-expiring lot is waiting: take it first, or say why not",
        );
      chosen.quantity -= body.quantity;
      const lift = hallOf(chosen.location_id) !== hallOf(t.to_location_id);
      Object.assign(t, {
        status: lift ? "in_lift" : "done",
        from_location_id: chosen.location_id,
        from_code: chosen.location_code,
        lift_code: lift ? "H2-LIFT" : null,
        batch_id: chosen.batch_id,
        lot_number: chosen.lot_number,
        moved_quantity: body.quantity,
        lot_reason: reason ?? null,
        version: t.version + 1,
        ...(lift ? {} : { done_by_name: meName(me), done_at: new Date().toISOString() }),
      });
      if (!lift) placed(t);
      return HttpResponse.json({ ...t, sources: [] });
    });
  }),

  http.post("*/api/v1/warehouse-tasks/:id/place", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const t = taskOr(params, me);
    if (t instanceof Response) return t;
    const body = (await request.json()) as Schemas["TaskVersionRequest"];
    return once(request, `place:${t.id}`, () => {
      if (t.status !== "in_lift")
        return err(409, "TASK_NOT_IN_LIFT", "only a refill waiting in the lift is placed");
      if (body.expected_version !== t.version)
        return err(409, "VERSION_CONFLICT", "Someone changed it first.");
      Object.assign(t, {
        status: "done",
        done_by_name: meName(me),
        done_at: new Date().toISOString(),
        version: t.version + 1,
      });
      placed(t);
      return HttpResponse.json(t);
    });
  }),

  http.post("*/api/v1/warehouse-tasks/:id/cancel", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const t = taskOr(params, me);
    if (t instanceof Response) return t;
    const body = (await request.json()) as Schemas["CancelTaskRequest"];
    return once(request, `cancel:${t.id}`, () => {
      if (!body.reason?.trim())
        return err(422, "VALIDATION_FAILED", "Check the fields.", [
          { field: "reason", message: "is required" },
        ]);
      if (t.status !== "open") return err(409, "TASK_NOT_OPEN", `this task is ${t.status}`);
      if (body.expected_version !== t.version)
        return err(409, "VERSION_CONFLICT", "Someone changed it first.");
      Object.assign(t, {
        status: "cancelled",
        cancel_reason: body.reason.trim(),
        done_by_name: meName(me),
        done_at: new Date().toISOString(),
        version: t.version + 1,
      });
      const s = settings.find((x) => x.open_task_id === t.id);
      if (s) s.open_task_id = null;
      return HttpResponse.json(t);
    });
  }),
];

/** The refill reached its pick bin: the bin's stock goes up and its task closes. */
function placed(t: Task) {
  const s = settings.find((x) => x.location_id === t.to_location_id);
  if (!s) return;
  s.on_hand += t.moved_quantity ?? 0;
  if (s.open_task_id === t.id) s.open_task_id = null;
}

resetPutAway();
