//! Mock warehouse API (plan `sales-delivery` phases 1–2): the orders to pick, pick lists with
//! their picks and shorts, the packing check with four eyes, the board, the Ready list, the
//! delivery note and the counter hand-over. Orders live in the sales orders mock; this store
//! keeps the pick lists, the batches staged per order line, the pack records and (with
//! `dispatch.ts`) the delivery runs. Seeded with synthetic data: SO-00031 delivered on
//! DR-00001, SO-00032 packed for a plain customer, SO-00033 on the road on DR-00002 and
//! SO-00034 picked one short by Samuel Kamau (so another person checks its packing).

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { customerRecord } from "./customers";
import { branches } from "./personas";
import { heldLots, lotPlace, releaseLots } from "./productsModule";
import {
  onRunFrom,
  orderPersona,
  personaName,
  salesOrderRecords,
  touchOrder,
  type StoredOrder,
} from "./salesOrders";
import type { TaskSource } from "./taskSource";

type PickList = Schemas["PickListDto"];
type PickLine = Schemas["PickLineDto"];
type Run = Schemas["DeliveryRunDto"];
type Line = StoredOrder["lines"][number];

export interface Stage {
  batch_id: string;
  lot_number: string;
  expires_on: string;
  location_id: string;
  location_code: string;
  staged: number;
  packed: number;
  in_transit: number;
  delivered: number;
}

interface StoredList extends PickList {
  /** Who picked each line, for four eyes at packing. */
  pickers: Record<number, string>;
}

interface State {
  lists: StoredList[];
  stages: Map<string, Stage[]>;
  packs: Map<string, Schemas["PackRecordDto"][]>;
  pickers: Map<string, Set<string>>;
  runs: Run[];
  scans: Map<string, { type: string; bytes: ArrayBuffer }>;
  keys: Map<string, Result>;
  nextList: number;
  nextRun: number;
}

/** A synthetic picker who is none of the personas: anyone signed in may check their packing. */
export const SAMUEL = "00000000-0000-4000-8000-0000000000e1";
const NAMES: Record<string, string> = { [SAMUEL]: "Samuel Kamau" };
export const nameOf = (id: string) => NAMES[id] ?? personaName(id);

let db: State | null = null;

export function resetWarehouse(): void {
  db = null;
}

// ------------------------------------------------------------------- helpers

export const now = () => new Date().toISOString();
export const ago = (ms: number) => new Date(Date.now() - ms).toISOString();
export const day = 86_400_000;
const pad = (n: number) => String(n).padStart(5, "0");
const orderId = (n: number) => `51000000-0000-4000-8000-${String(n).padStart(12, "0")}`;

export type Result = { status: number; body: unknown };
export const reply = (r: Result) => HttpResponse.json(r.body as object, { status: r.status });
export function fail(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
): Result {
  return {
    status,
    body: {
      code,
      message,
      request_id: `mock-${Math.random().toString(16).slice(2, 10)}`,
      details: fields.length ? { fields } : {},
    },
  };
}
export const ok = (body: unknown, status = 200): Result => ({ status, body });

/** One Idempotency-Key per intent: a retry replays the first answer. */
export async function withKey(request: Request, run: () => Promise<Result> | Result) {
  const key = request.headers.get("Idempotency-Key");
  if (!key) return reply(fail(422, "VALIDATION_FAILED", "Idempotency-Key is required"));
  const s = state();
  const scoped = `${new URL(request.url).pathname}:${key}`;
  const prior = s.keys.get(scoped);
  if (prior) return reply(prior);
  const res = await run();
  if (res.status < 500) s.keys.set(scoped, res);
  return reply(res);
}

export const at = (me: Me, site: string, perm: string) =>
  me.branches.some((b) => b.branch.id === site && b.permissions.includes(perm));
const READ = [
  "inventory.pick",
  "inventory.dispatch.post",
  "inventory.issue.post",
  "inventory.stock.read",
  "sales.order.create",
  "sales.order.confirm",
  "sales.order.approve_exception",
];
export const reads = (me: Me, site: string) => READ.some((p) => at(me, site, p));
/** The packing check: the warehouse team, or the head of the branch. */
const mayPack = (me: Me, site: string) =>
  at(me, site, "inventory.pick") || at(me, site, "sales.order.approve_exception");

export function signedIn(request: Request): Me | Result {
  return orderPersona(request) ?? fail(401, "UNAUTHENTICATED", "Sign in again.");
}
export const isResult = (v: unknown): v is Result =>
  typeof v === "object" && v !== null && "status" in v && "body" in v && !("user_id" in v);

export function orders(): StoredOrder[] {
  return salesOrderRecords();
}
export function findOrder(id: string | readonly string[] | undefined): StoredOrder | null {
  return orders().find((o) => o.id === id) ?? null;
}
export const stagesOf = (o: StoredOrder, l: Line): Stage[] => {
  const s = state();
  const k = `${o.id}:${l.line_no}`;
  if (!s.stages.has(k)) s.stages.set(k, []);
  return s.stages.get(k)!;
};

/** Moves `qty` units of a line from one bucket of its staged batches to another, oldest first. */
export function move(
  o: StoredOrder,
  l: Line,
  qty: number,
  from: "staged" | "packed" | "in_transit",
  to: "packed" | "in_transit" | "delivered" | "staged" | null,
) {
  let left = qty;
  for (const b of stagesOf(o, l)) {
    const take = Math.min(left, b[from]);
    b[from] -= take;
    if (to) b[to] += take;
    left -= take;
    if (left === 0) break;
  }
}

/** The order's status from its lines' quantities (after the warehouse moved them). */
export function settle(o: StoredOrder) {
  const sum = (k: keyof Line) => o.lines.reduce((n, l) => n + (l[k] as number), 0);
  const open = sum("reserved_quantity") + sum("backordered_quantity");
  if (sum("in_transit_quantity") > 0) o.status = "dispatched";
  else if (sum("delivered_quantity") > 0)
    o.status =
      open + sum("staged_quantity") + sum("packed_quantity") > 0 ? "partly_delivered" : "delivered";
  else if (sum("staged_quantity") > 0) o.status = "picking";
  else if (sum("packed_quantity") > 0) o.status = "packed";
  else if (sum("picked_quantity") > 0) o.status = "picking";
}

function routeName(o: StoredOrder): string | null {
  const id = o.delivery?.route_id;
  if (!id) return null;
  const a = customerRecord(o.customer_id)?.addresses.find((x) => x.route_id === id);
  return a?.route_name ?? null;
}

// ------------------------------------------------------------------- seed

function state(): State {
  if (db) return db;
  db = {
    lists: [],
    stages: new Map(),
    packs: new Map(),
    pickers: new Map(),
    runs: [],
    scans: new Map(),
    keys: new Map(),
    nextList: 2,
    nextRun: 3,
  };
  const s = db;
  const o31 = orders().find((o) => o.id === orderId(31));
  const o32 = orders().find((o) => o.id === orderId(32));
  const o33 = orders().find((o) => o.id === orderId(33));
  const o34 = orders().find((o) => o.id === orderId(34));
  const sku = o31?.lines[0]?.sku_id;
  const lot = sku ? heldLots(sku, branches.main.id)[0] : undefined;
  const place = lot ? lotPlace(lot.batch_id) : null;
  if (!o31 || !o33 || !o34 || !lot || !place) return s;
  const stage = (o: StoredOrder, q: Partial<Stage>) =>
    s.stages.set(`${o.id}:1`, [
      {
        batch_id: lot.batch_id,
        lot_number: lot.lot_number,
        expires_on: lot.expires_on,
        ...place,
        staged: 0,
        packed: 0,
        in_transit: 0,
        delivered: 0,
        ...q,
      },
    ]);
  stage(o31, { delivered: 1 });
  stage(o33, { in_transit: 1 });
  stage(o34, { staged: 1 });
  for (const o of [o31, o32, o33, o34]) if (o) s.pickers.set(o.id, new Set([SAMUEL]));
  const packed = (when: string, cartons: number, q: number) => ({
    outcome: "packed" as const,
    cartons,
    counts: [{ line_no: 1, quantity: q }],
    note: null,
    override_reason: null,
    packed_at: when,
    packed_by: "00000000-0000-4000-8000-0000000000a4",
    packed_by_name: "Peter Mwangi",
  });
  s.packs.set(o31.id, [packed(ago(4 * day), 1, 1)]);
  s.packs.set(o33.id, [packed(ago(2 * day), 1, 1)]);
  if (o32) {
    stage(o32, { packed: 2 });
    s.packs.set(o32.id, [packed(ago(20 * 3_600_000), 2, 2)]);
  }

  // PL-00001: SO-00034 line 1, one box picked and one not found.
  const l34 = o34.lines[0]!;
  const per = l34.per_unit || 1;
  s.lists.push({
    id: "53000000-0000-4000-8000-000000000001",
    reference: "PL-00001",
    site_id: branches.main.id,
    status: "completed",
    created_at: ago(22 * 3_600_000),
    created_by_name: "Samuel Kamau",
    completed_at: ago(20 * 3_600_000),
    version: 3,
    pickers: { 1: SAMUEL },
    lines: [
      {
        line_no: 1,
        order_id: o34.id,
        order_line_no: 1,
        order_reference: o34.reference,
        customer_name: o34.customer_name,
        sku_id: l34.sku_id,
        stock_code: l34.stock_code,
        sku_label: l34.sku_label,
        unit_code: l34.unit_code,
        per_unit: per,
        if_short: "backorder",
        quantity: 2,
        picked_quantity: 1,
        short_quantity: 1,
        short_reason: "not_found",
        short_note: null,
        swap_reason: null,
        status: "short",
        picked_at: ago(20 * 3_600_000),
        picked_by_name: "Samuel Kamau",
        picked: [
          {
            ...place,
            batch_id: lot.batch_id,
            lot_number: lot.lot_number,
            expires_on: lot.expires_on,
            base_quantity: per,
          },
        ],
        suggested: [],
      },
    ],
  });

  const stop = (
    o: StoredOrder,
    no: number,
    q: Partial<Run["stops"][number]>,
  ): Run["stops"][number] => ({
    stop_no: no,
    kind: "order",
    order_id: o.id,
    order_number: o.number,
    transfer_id: null,
    transfer_number: null,
    party: o.customer_name,
    delivery_address: o.delivery?.address ?? null,
    delivery_town: o.delivery?.town ?? null,
    status: "pending",
    has_scan: false,
    lines: [],
    received_by: null,
    delivered_on: null,
    failure_reason: null,
    reason: null,
    recorded_at: null,
    recorded_by: null,
    recorded_by_name: null,
    ...q,
  });
  const run = (n: number, q: Partial<Run>): Run => ({
    id: `54000000-0000-4000-8000-${String(n).padStart(12, "0")}`,
    number: n,
    site_id: branches.main.id,
    status: "planned",
    run_date: now().slice(0, 10),
    route_id: null,
    route_name: null,
    vehicle: null,
    driver: null,
    note: null,
    created_at: ago(3 * day),
    created_by: "00000000-0000-4000-8000-0000000000a4",
    created_by_name: "Peter Mwangi",
    dispatched_at: null,
    dispatched_by: null,
    dispatched_by_name: null,
    completed_at: null,
    version: 1,
    stops: [],
    ...q,
  });
  s.runs.push(
    run(1, {
      status: "completed",
      run_date: ago(4 * day).slice(0, 10),
      vehicle: "KDA 412B",
      driver: "Joseph Otieno",
      dispatched_at: ago(4 * day),
      dispatched_by: "00000000-0000-4000-8000-0000000000a4",
      dispatched_by_name: "Peter Mwangi",
      completed_at: ago(4 * day - 8 * 3_600_000),
      version: 3,
      stops: [
        stop(o31, 1, {
          status: "delivered",
          received_by: "Wanjiru (counter)",
          delivered_on: ago(4 * day).slice(0, 10),
          lines: [{ line_no: 1, delivered: 1, refused: 0, damaged: 0, returned: 0 }],
          recorded_at: ago(4 * day - 8 * 3_600_000),
          recorded_by: "00000000-0000-4000-8000-0000000000a4",
          recorded_by_name: "Peter Mwangi",
        }),
      ],
    }),
    // Left the yard yesterday morning; the outcome is still to be recorded (My Tasks, G13).
    run(2, {
      status: "dispatched",
      run_date: ago(2 * day).slice(0, 10),
      vehicle: "KCY 908M",
      driver: "Joseph Otieno",
      created_at: ago(2 * day),
      dispatched_at: ago(30 * 3_600_000),
      dispatched_by: "00000000-0000-4000-8000-0000000000a4",
      dispatched_by_name: "Peter Mwangi",
      version: 2,
      stops: [stop(o33, 1, {})],
    }),
  );
  return s;
}

export function warehouseState(): State {
  return state();
}

// ------------------------------------------------------------------- DTOs

function lineDto(o: StoredOrder, l: Line): Schemas["WarehouseLineDto"] {
  return {
    line_no: l.line_no,
    sku_id: l.sku_id,
    stock_code: l.stock_code,
    sku_label: l.sku_label,
    unit_code: l.unit_code,
    per_unit: l.per_unit,
    quantity: l.quantity,
    reserved: l.reserved_quantity,
    backordered: l.backordered_quantity,
    cancelled: l.cancelled_quantity,
    staged: l.staged_quantity,
    packed: l.packed_quantity,
    in_transit: l.in_transit_quantity,
    delivered: l.delivered_quantity,
    batches: stagesOf(o, l).map((b) => ({ ...b })),
  };
}

export function orderDto(o: StoredOrder, me: Me, note = false): Schemas["WarehouseOrderDto"] {
  const style = customerRecord(o.customer_id)?.document_style ?? "branded";
  const hide = note && style === "plain";
  return {
    id: o.id,
    number: o.number,
    status: o.status,
    version: o.version,
    customer_id: o.customer_id,
    customer_code: o.customer_code,
    customer_name: o.customer_name,
    document_style: style,
    fulfilment: o.fulfilment,
    delivery_label: o.delivery?.label ?? null,
    delivery_address: o.delivery?.address ?? null,
    delivery_town: o.delivery?.town ?? null,
    route_id: o.delivery?.route_id ?? null,
    route_name: routeName(o),
    requested_delivery_on: o.requested_delivery_on ?? null,
    site_id: o.site.id,
    site_code: o.site.code,
    site_name: hide ? "" : o.site.name,
    organization_name: hide ? "" : me.organization.name,
    lines: o.lines.map((l) => lineDto(o, l)),
    packs: [...(state().packs.get(o.id) ?? [])].reverse(),
  };
}

const listDto = ({ pickers: _p, ...l }: StoredList): PickList => {
  void _p;
  return l;
};

function summary(l: StoredList): Schemas["PickListSummaryDto"] {
  return {
    id: l.id,
    reference: l.reference,
    site_id: l.site_id,
    status: l.status,
    created_at: l.created_at,
    line_count: l.lines.length,
    order_count: new Set(l.lines.map((x) => x.order_id)).size,
    pending_count: l.lines.filter((x) => x.status === "pending").length,
  };
}

/** Order lines on a pick list still to pick. */
const onOpenList = (o: StoredOrder, lineNo: number) =>
  state().lists.some((p) =>
    p.lines.some(
      (x) => x.order_id === o.id && x.order_line_no === lineNo && x.status === "pending",
    ),
  );

const LIVE: StoredOrder["status"][] = [
  "confirmed",
  "picking",
  "packed",
  "dispatched",
  "partly_delivered",
];

function toPick(o: StoredOrder): boolean {
  return (
    LIVE.includes(o.status) &&
    o.lines.some((l) => l.reserved_quantity > 0 && !onOpenList(o, l.line_no))
  );
}

// A packed order on a planned run keeps its delivery (the sales orders mock asks).
onRunFrom((orderId) => !!plannedRunOf(orderId));

/** The run a packed order is on (planned), if any. */
export function plannedRunOf(orderId: string): Run | undefined {
  return state().runs.find(
    (r) => r.status === "planned" && r.stops.some((s) => s.order_id === orderId),
  );
}

// ------------------------------------------------------------------- tasks

export function warehouseTaskSources(): TaskSource[] {
  const s = state();
  const shorts: TaskSource[] = s.lists.flatMap((p) =>
    p.lines
      .filter((l) => l.short_quantity > 0 && l.picked_at && l.picked_at > ago(3 * day))
      .flatMap((l) => {
        const o = findOrder(l.order_id);
        if (!o) return [];
        return [
          {
            task: {
              type: "short_pick" as const,
              document_id: o.id,
              number: o.number,
              title: l.sku_label,
              collection: l.short_reason ?? null,
              agreement_id: null,
              agreement_new: false,
              line_no: l.order_line_no,
              requested_by: l.picked_by_name ?? "Someone",
              requested_at: l.picked_at!,
              branch: { id: o.site.id, name: o.site.name },
              stake: [
                { kind: "quantity" as const, quantity: l.short_quantity, unit: l.unit_code },
                { kind: "party" as const, name: o.customer_name },
              ],
            },
            waiting: true,
            makers: [p.pickers[l.line_no] ?? ""],
            permission: "pricing.override",
            checkedAt: o.site.id,
            decidedBy: null,
            decision: null,
            decidedAt: null,
          },
        ];
      }),
  );
  const runs: TaskSource[] = s.runs
    .filter((r) => r.status === "dispatched" && r.dispatched_at && r.dispatched_at < ago(day))
    .map((r) => ({
      task: {
        type: "delivery_run",
        document_id: r.id,
        number: r.number,
        title: r.route_name ?? r.driver ?? "Delivery run",
        collection: null,
        agreement_id: null,
        agreement_new: false,
        line_no: null,
        requested_by: r.dispatched_by_name ?? "Someone",
        requested_at: r.dispatched_at!,
        branch: {
          id: r.site_id,
          name:
            [branches.main, branches.mombasa, branches.kisumu].find((b) => b.id === r.site_id)
              ?.name ?? "",
        },
        stake: [{ kind: "lines", count: r.stops.filter((x) => x.status === "pending").length }],
      },
      waiting: true,
      makers: [],
      permission: "sales.order.approve_exception",
      checkedAt: r.site_id,
      decidedBy: null,
      decision: null,
      decidedAt: null,
    }));
  // Work for the warehouse, as the board counts it: to pick, to pack, packed and still here.
  const work: TaskSource[] = orders().flatMap((o) => {
    if (o.status === "draft" || o.status === "cancelled") return [];
    const count = (k: keyof Line) => o.lines.filter((l) => (l[k] as number) > 0).length;
    const picking = o.lines.filter((l) => onOpenList(o, l.line_no)).length;
    const toPickLines = LIVE.includes(o.status)
      ? o.lines.filter((l) => l.reserved_quantity > 0 && !onOpenList(o, l.line_no)).length
      : 0;
    const last = s.packs.get(o.id)?.at(-1);
    const pickers = [...(s.pickers.get(o.id) ?? [])];
    const row = (
      type: "order_pick" | "order_pack" | "order_dispatch",
      lines: number,
      permission: string,
      stage: Schemas["WorkStageDto"] | null,
      makers: string[] = [],
    ): TaskSource[] =>
      lines === 0
        ? []
        : [
            {
              task: {
                type,
                document_id: o.id,
                number: o.number,
                title: o.customer_name,
                collection: null,
                agreement_id: null,
                agreement_new: false,
                line_no: null,
                requested_by: o.salesperson_name ?? o.created_by_name ?? null,
                requested_at: o.confirmed_at ?? o.created_at,
                branch: { id: o.site.id, name: o.site.name },
                stake: [
                  { kind: "lines" as const, count: lines },
                  ...(stage ? [{ kind: "progress" as const, stage }] : []),
                ],
              },
              waiting: true,
              makers,
              permission,
              checkedAt: o.site.id,
              decidedBy: null,
              decision: null,
              decidedAt: null,
            },
          ];
    return [
      ...row(
        "order_pick",
        toPickLines + picking,
        "inventory.pick",
        picking ? "picking_started" : null,
      ),
      ...row(
        "order_pack",
        count("staged_quantity"),
        "inventory.pick",
        last?.outcome === "sent_back" ? "sent_back" : null,
        pickers,
      ),
      ...row(
        "order_dispatch",
        count("packed_quantity"),
        "inventory.dispatch.post",
        plannedRunOf(o.id) ? "on_run" : o.fulfilment === "collect" ? "collect" : null,
      ),
    ];
  });
  return [...shorts, ...runs, ...work];
}

// ------------------------------------------------------------------- handlers

const W = "*/api/v1/warehouse";
const PL = "*/api/v1/pick-lists";

function siteOf(request: Request, me: Me): string | Result {
  const site = new URL(request.url).searchParams.get("site_id");
  if (!site)
    return fail(422, "VALIDATION_FAILED", "site_id is required", [
      { field: "site_id", message: "Required." },
    ]);
  if (!reads(me, site)) return fail(404, "NOT_FOUND", "branch not found");
  return site;
}

function readOrder(me: Me, id: unknown): StoredOrder | Result {
  const o = findOrder(id as string);
  if (!o || o.status === "draft" || !reads(me, o.site.id))
    return fail(404, "NOT_FOUND", "order not found");
  return o;
}

async function body<T>(request: Request): Promise<T> {
  return (await request.json()) as T;
}

function board(site: string, date: string | null): Schemas["BoardDto"] {
  const s = state();
  const zero = (): Schemas["StageCountsDto"] => ({
    to_pick: 0,
    picking: 0,
    to_pack: 0,
    sent_back: 0,
    ready: 0,
    on_the_road: 0,
  });
  const total = zero();
  const routes = new Map<string, Schemas["BoardRouteDto"]>();
  for (const o of orders()) {
    if (o.site.id !== site || o.status === "draft" || o.status === "cancelled") continue;
    if (date && o.requested_delivery_on !== date) continue;
    const has = (k: keyof Line) => o.lines.some((l) => (l[k] as number) > 0);
    const last = s.packs.get(o.id)?.at(-1);
    const c = {
      to_pick: toPick(o),
      picking: o.lines.some((l) => onOpenList(o, l.line_no)),
      to_pack: has("staged_quantity"),
      sent_back: has("staged_quantity") && last?.outcome === "sent_back",
      ready: has("packed_quantity"),
      on_the_road: has("in_transit_quantity"),
    };
    const key = o.delivery?.route_id ?? "";
    if (!routes.has(key))
      routes.set(key, {
        route_id: o.delivery?.route_id ?? null,
        route_name: routeName(o),
        counts: zero(),
      });
    const r = routes.get(key)!;
    for (const k of Object.keys(c) as Array<keyof typeof c>)
      if (c[k]) {
        total[k] += 1;
        r.counts[k] += 1;
      }
  }
  const today = now().slice(0, 10);
  return {
    site_id: site,
    counts: total,
    routes: [...routes.values()]
      .filter((r) => Object.values(r.counts).some((n) => n > 0))
      .sort((a, b) =>
        a.route_name == null
          ? 1
          : b.route_name == null
            ? -1
            : a.route_name.localeCompare(b.route_name),
      ),
    delivered_today: s.runs
      .flatMap((r) => (r.site_id === site ? r.stops : []))
      .filter(
        (x) =>
          x.status !== "pending" && x.status !== "failed" && x.recorded_at?.slice(0, 10) === today,
      ).length,
    runs_on_the_road: s.runs.filter((r) => r.site_id === site && r.status === "dispatched").length,
  };
}

function newLines(me: Me, picked: StoredOrder[], start: number): PickLine[] {
  const out: PickLine[] = [];
  let no = start;
  for (const o of picked)
    for (const l of o.lines) {
      if (l.reserved_quantity <= 0 || onOpenList(o, l.line_no)) continue;
      void me;
      out.push({
        line_no: no++,
        order_id: o.id,
        order_line_no: l.line_no,
        order_reference: o.reference,
        customer_name: o.customer_name,
        sku_id: l.sku_id,
        stock_code: l.stock_code,
        sku_label: l.sku_label,
        unit_code: l.unit_code,
        per_unit: l.per_unit,
        if_short: l.if_short,
        quantity: l.reserved_quantity,
        picked_quantity: 0,
        short_quantity: 0,
        short_reason: null,
        short_note: null,
        swap_reason: null,
        status: "pending",
        picked_at: null,
        picked_by_name: null,
        picked: [],
        suggested: l.held.flatMap((h) => {
          const p = lotPlace(h.batch_id);
          return p
            ? [
                {
                  batch_id: h.batch_id,
                  lot_number: h.lot_number,
                  expires_on: h.expires_on,
                  base_quantity: h.base_quantity,
                  ...p,
                },
              ]
            : [];
        }),
      });
    }
  return out;
}

/** Takes `qty` units off a line's reservation: the held lots shrink, `release` frees them. */
function unreserve(l: Line, qty: number, release: boolean, batchId?: string) {
  let left = qty * (l.per_unit || 1);
  const order = batchId ? [...l.held].sort((a) => (a.batch_id === batchId ? -1 : 1)) : l.held;
  for (const h of order) {
    const take = Math.min(left, h.base_quantity);
    if (release) releaseLots([{ ...h, base_quantity: take }]);
    h.base_quantity -= take;
    left -= take;
  }
  l.held = l.held.filter((h) => h.base_quantity > 0);
  l.reserved_quantity -= qty;
}

function closeList(p: StoredList) {
  p.version += 1;
  if (p.lines.every((x) => x.status !== "pending")) {
    p.status = "completed";
    p.completed_at = now();
  }
}

export const warehouseHandlers = [
  http.get(`${W}/to-pick`, ({ request }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const site = siteOf(request, me);
    if (typeof site !== "string") return reply(site);
    const items: Schemas["ToPickOrderDto"][] = orders()
      .filter((o) => o.site.id === site && toPick(o))
      .sort(
        (a, b) =>
          (a.requested_delivery_on ?? "9999").localeCompare(b.requested_delivery_on ?? "9999") ||
          (a.confirmed_at ?? "").localeCompare(b.confirmed_at ?? "") ||
          a.number - b.number,
      )
      .map((o) => ({
        order_id: o.id,
        number: o.number,
        customer_name: o.customer_name,
        fulfilment: o.fulfilment,
        delivery_town: o.delivery?.town ?? null,
        route_id: o.delivery?.route_id ?? null,
        route_name: routeName(o),
        requested_delivery_on: o.requested_delivery_on ?? null,
        confirmed_at: o.approved_at ?? o.confirmed_at ?? null,
        line_count: o.lines.filter((l) => l.reserved_quantity > 0 && !onOpenList(o, l.line_no))
          .length,
      }));
    return reply(ok({ items }));
  }),

  http.get(`${W}/board`, ({ request }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const site = siteOf(request, me);
    if (typeof site !== "string") return reply(site);
    return reply(ok(board(site, new URL(request.url).searchParams.get("date"))));
  }),

  http.get(`${W}/ready`, ({ request }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const site = siteOf(request, me);
    if (typeof site !== "string") return reply(site);
    const s = state();
    const items: Schemas["ReadyOrderDto"][] = orders()
      .filter((o) => o.site.id === site && o.lines.some((l) => l.packed_quantity > 0))
      .map((o) => {
        const last = s.packs
          .get(o.id)
          ?.filter((p) => p.outcome === "packed")
          .at(-1);
        return {
          order_id: o.id,
          number: o.number,
          customer_name: o.customer_name,
          fulfilment: o.fulfilment,
          delivery_town: o.delivery?.town ?? null,
          route_id: o.delivery?.route_id ?? null,
          route_name: routeName(o),
          requested_delivery_on: o.requested_delivery_on ?? null,
          cartons: last?.cartons ?? null,
          packed_at: last?.packed_at ?? null,
          run_number: plannedRunOf(o.id)?.number ?? null,
          version: o.version,
        };
      });
    return reply(ok({ items }));
  }),

  http.get(`${W}/orders/:id`, ({ request, params }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const o = readOrder(me, params.id);
    return reply(isResult(o) ? o : ok(orderDto(o, me)));
  }),

  http.get(`${W}/orders/:id/delivery-note`, ({ request, params }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const o = readOrder(me, params.id);
    if (isResult(o)) return reply(o);
    if (!o.lines.some((l) => l.packed_quantity + l.in_transit_quantity + l.delivered_quantity > 0))
      return reply(fail(409, "INVALID_STATE", "nothing is packed for this order yet"));
    return reply(ok(orderDto(o, me, true)));
  }),

  http.post(`${W}/orders/:id/pack`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const o = readOrder(me, params.id);
      if (isResult(o)) return o;
      if (!mayPack(me, o.site.id)) return fail(403, "FORBIDDEN", "you may not pack at this branch");
      const b = await body<Schemas["PackRequest"]>(request);
      if (b.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "the order changed");
      const staged = o.lines.filter((l) => l.staged_quantity > 0);
      if (staged.length === 0)
        return fail(409, "INVALID_STATE", "nothing is waiting for the packing check");
      const picked = state().pickers.get(o.id) ?? new Set();
      const override = b.override_reason?.trim();
      if (picked.has(me.user_id)) {
        if (!override || !at(me, o.site.id, "sales.order.approve_exception"))
          return fail(403, "FORBIDDEN", "you picked this order: another person checks the packing");
      }
      if (!(b.cartons >= 1 && b.cartons <= 1000))
        return fail(422, "VALIDATION_FAILED", "cartons 1 to 1000", [
          { field: "cartons", message: "From 1 to 1,000." },
        ]);
      for (const l of staged) {
        const c = b.lines.find((x) => x.line_no === l.line_no);
        if (!c || c.quantity !== l.staged_quantity)
          return fail(422, "VALIDATION_FAILED", "the counts do not match what was picked", [
            { field: `lines[${l.line_no}].quantity`, message: `Picked ${l.staged_quantity}.` },
          ]);
      }
      for (const l of staged) {
        move(o, l, l.staged_quantity, "staged", "packed");
        l.packed_quantity += l.staged_quantity;
        l.staged_quantity = 0;
      }
      const packs = state().packs.get(o.id) ?? [];
      packs.push({
        outcome: "packed",
        cartons: b.cartons,
        counts: b.lines,
        note: b.note?.trim() || null,
        override_reason: picked.has(me.user_id) ? (override ?? null) : null,
        packed_at: now(),
        packed_by: me.user_id,
        packed_by_name: me.display_name,
      });
      state().packs.set(o.id, packs);
      settle(o);
      touchOrder(o, me);
      return ok(orderDto(o, me));
    }),
  ),

  http.post(`${W}/orders/:id/send-back`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const o = readOrder(me, params.id);
      if (isResult(o)) return o;
      if (!mayPack(me, o.site.id)) return fail(403, "FORBIDDEN", "you may not pack at this branch");
      const b = await body<Schemas["SendBackRequest"]>(request);
      if (b.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "the order changed");
      if (!b.reason?.trim())
        return fail(422, "VALIDATION_FAILED", "say why", [
          { field: "reason", message: "Say why." },
        ]);
      if (!o.lines.some((l) => l.staged_quantity > 0))
        return fail(409, "INVALID_STATE", "nothing is waiting for the packing check");
      const packs = state().packs.get(o.id) ?? [];
      packs.push({
        outcome: "sent_back",
        cartons: null,
        counts: [],
        note: b.reason.trim(),
        override_reason: null,
        packed_at: now(),
        packed_by: me.user_id,
        packed_by_name: me.display_name,
      });
      state().packs.set(o.id, packs);
      touchOrder(o, me);
      return ok(orderDto(o, me));
    }),
  ),

  http.post(`${W}/orders/:id/hand-over`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const o = readOrder(me, params.id);
      if (isResult(o)) return o;
      if (!at(me, o.site.id, "inventory.issue.post"))
        return fail(403, "FORBIDDEN", "you may not hand over at this branch");
      const b = await body<Schemas["HandOverRequest"]>(request);
      if (b.expected_version !== o.version)
        return fail(409, "VERSION_CONFLICT", "the order changed");
      if (
        o.fulfilment !== "collect" ||
        !["confirmed", "picking", "packed"].includes(o.status) ||
        o.lines.some((l) => l.staged_quantity > 0 || l.in_transit_quantity > 0)
      )
        return fail(
          409,
          "INVALID_STATE",
          "a collect order is handed over when nothing is waiting for the packing check",
        );
      // Packed in the warehouse: staging → out.
      for (const l of o.lines) {
        if (l.packed_quantity === 0) continue;
        move(o, l, l.packed_quantity, "packed", "delivered");
        l.delivered_quantity += l.packed_quantity;
        l.packed_quantity = 0;
      }
      for (const l of o.lines) {
        const q = l.reserved_quantity;
        if (q === 0) continue;
        const lots = [...l.held];
        unreserve(l, q, false);
        stagesOf(o, l).push(
          ...lots.flatMap((h) => {
            const p = lotPlace(h.batch_id);
            return p
              ? [
                  {
                    batch_id: h.batch_id,
                    lot_number: h.lot_number,
                    expires_on: h.expires_on,
                    ...p,
                    staged: 0,
                    packed: 0,
                    in_transit: 0,
                    delivered: h.base_quantity / (l.per_unit || 1),
                  },
                ]
              : [];
          }),
        );
        l.picked_quantity += q;
        l.delivered_quantity += q;
      }
      settle(o);
      touchOrder(o, me);
      return ok(orderDto(o, me));
    }),
  ),

  http.get(PL, ({ request }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const q = new URL(request.url).searchParams;
    const site = q.get("site_id");
    const status = q.get("status");
    const items = state()
      .lists.filter(
        (p) =>
          (!site || p.site_id === site) && reads(me, p.site_id) && (!status || p.status === status),
      )
      .sort((a, b) => b.created_at.localeCompare(a.created_at))
      .slice(0, Number(q.get("limit") ?? 50))
      .map(summary);
    return reply(ok({ items }));
  }),

  http.post(PL, async ({ request }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const b = await body<Schemas["CreatePickListRequest"]>(request);
    if (!at(me, b.site_id, "inventory.pick"))
      return reply(fail(403, "FORBIDDEN", "you may not pick at this branch"));
    const picked = b.order_ids.map((id) => findOrder(id));
    if (picked.some((o) => !o || o.site.id !== b.site_id || !toPick(o)))
      return reply(fail(409, "INVALID_STATE", "an order has nothing to pick"));
    const s = state();
    const lines = newLines(me, picked as StoredOrder[], 1);
    if (lines.length === 0) return reply(fail(409, "INVALID_STATE", "nothing to pick"));
    const n = s.nextList++;
    const list: StoredList = {
      id: `53000000-0000-4000-8000-${String(n).padStart(12, "0")}`,
      reference: `PL-${pad(n)}`,
      site_id: b.site_id,
      status: "open",
      created_at: now(),
      created_by_name: me.display_name,
      completed_at: null,
      version: 1,
      lines,
      pickers: {},
    };
    s.lists.push(list);
    return reply(ok(listDto(list), 201));
  }),

  http.get(`${PL}/:id`, ({ request, params }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const p = state().lists.find((x) => x.id === params.id);
    if (!p || !reads(me, p.site_id)) return reply(fail(404, "NOT_FOUND", "pick list not found"));
    return reply(ok(listDto(p)));
  }),

  http.post(`${PL}/:id/lines/:no/pick`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const p = state().lists.find((x) => x.id === params.id);
      if (!p || !reads(me, p.site_id)) return fail(404, "NOT_FOUND", "pick list not found");
      if (!at(me, p.site_id, "inventory.pick"))
        return fail(403, "FORBIDDEN", "you may not pick at this branch");
      const b = await body<Schemas["PickLineRequest"]>(request);
      if (b.expected_version !== p.version)
        return fail(409, "VERSION_CONFLICT", "the pick list changed");
      const x = p.lines.find((l) => l.line_no === Number(params.no));
      if (!x) return fail(404, "NOT_FOUND", "line not found");
      if (x.status !== "pending") return fail(409, "INVALID_STATE", "the line is already done");
      const o = findOrder(x.order_id)!;
      const l = o.lines.find((y) => y.line_no === x.order_line_no)!;
      const total = b.picks.reduce((n, t) => n + t.quantity, 0);
      if (total <= 0 || total > x.quantity)
        return fail(422, "VALIDATION_FAILED", "pick between 1 and the line's quantity", [
          { field: "picks", message: `At most ${x.quantity}.` },
        ]);
      const short = x.quantity - total;
      if (short > 0 && !b.short_reason)
        return fail(422, "VALIDATION_FAILED", "say why fewer were picked", [
          { field: "short_reason", message: "Say why." },
        ]);
      const now_ = now();
      for (const t of b.picks) {
        const held =
          l.held.find((h) => h.batch_id === t.batch_id) ??
          x.suggested.find((h) => h.batch_id === t.batch_id);
        const place = lotPlace(t.batch_id);
        const info = held ?? { lot_number: "—", expires_on: now_.slice(0, 10) };
        x.picked.push({
          batch_id: t.batch_id,
          lot_number: info.lot_number,
          expires_on: info.expires_on,
          base_quantity: t.quantity * (x.per_unit || 1),
          location_id: t.location_id,
          location_code: place?.location_code ?? "—",
        });
        const st = stagesOf(o, l);
        const ex = st.find((y) => y.batch_id === t.batch_id);
        if (ex) ex.staged += t.quantity;
        else
          st.push({
            batch_id: t.batch_id,
            lot_number: info.lot_number,
            expires_on: info.expires_on,
            location_id: t.location_id,
            location_code: place?.location_code ?? "—",
            staged: t.quantity,
            packed: 0,
            in_transit: 0,
            delivered: 0,
          });
        unreserve(l, t.quantity, false, t.batch_id);
      }
      l.picked_quantity += total;
      l.staged_quantity += total;
      x.picked_quantity = total;
      x.swap_reason = b.swap_reason?.trim() || null;
      if (short > 0) {
        unreserve(l, short, true);
        if (x.if_short === "backorder") {
          l.backordered_quantity += short;
          l.backordered_at = now_;
        } else l.cancelled_quantity += short;
        x.short_quantity = short;
        x.short_reason = b.short_reason ?? null;
        x.short_note = b.short_note?.trim() || null;
      }
      x.status = short > 0 ? "short" : "picked";
      x.picked_at = now_;
      x.picked_by_name = me.display_name;
      p.pickers[x.line_no] = me.user_id;
      const pk = state().pickers.get(o.id) ?? new Set();
      pk.add(me.user_id);
      state().pickers.set(o.id, pk);
      closeList(p);
      settle(o);
      touchOrder(o, me);
      return ok(listDto(p));
    }),
  ),

  http.post(`${PL}/:id/lines/:no/short`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const p = state().lists.find((x) => x.id === params.id);
      if (!p || !reads(me, p.site_id)) return fail(404, "NOT_FOUND", "pick list not found");
      if (!at(me, p.site_id, "inventory.pick"))
        return fail(403, "FORBIDDEN", "you may not pick at this branch");
      const b = await body<Schemas["ShortLineRequest"]>(request);
      if (b.expected_version !== p.version)
        return fail(409, "VERSION_CONFLICT", "the pick list changed");
      const x = p.lines.find((l) => l.line_no === Number(params.no));
      if (!x) return fail(404, "NOT_FOUND", "line not found");
      if (x.status !== "pending") return fail(409, "INVALID_STATE", "the line is already done");
      if (b.short_reason === "other" && !b.short_note?.trim())
        return fail(422, "VALIDATION_FAILED", "say why", [
          { field: "short_note", message: "Say why." },
        ]);
      const o = findOrder(x.order_id)!;
      const l = o.lines.find((y) => y.line_no === x.order_line_no)!;
      unreserve(l, x.quantity, true);
      if (x.if_short === "backorder") {
        l.backordered_quantity += x.quantity;
        l.backordered_at = now();
      } else l.cancelled_quantity += x.quantity;
      Object.assign(x, {
        status: "short",
        short_quantity: x.quantity,
        short_reason: b.short_reason,
        short_note: b.short_note?.trim() || null,
        picked_at: now(),
        picked_by_name: me.display_name,
      });
      p.pickers[x.line_no] = me.user_id;
      closeList(p);
      settle(o);
      touchOrder(o, me);
      return ok(listDto(p));
    }),
  ),
];
