//! Mock delivery runs API (plan `sales-delivery` phase 2, BD-49): plan a run from packed
//! orders, change it while planned, dispatch it (packed goes on the road), record each stop's
//! outcome at a desk (delivered, partly delivered, not delivered: what comes back returns to
//! staging) and keep the signed delivery note or a photo (PDF or JPEG, at most 5 MB). The runs
//! live in the warehouse mock's store, so the board and the Ready list follow.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { customerRecord } from "./customers";
import { touchOrder, type StoredOrder } from "./salesOrders";
import { noteCollected } from "./takePayment";
import {
  at,
  fail,
  findOrder,
  isResult,
  move,
  now,
  ok,
  plannedRunOf,
  reads,
  reply,
  settle,
  signedIn,
  warehouseState,
  withKey,
  type Result,
} from "./warehouse";

type Run = Schemas["DeliveryRunDto"];
type Stop = Run["stops"][number];

const RUNS = "*/api/v1/delivery-runs";
const MAX_SCAN = 5 * 1024 * 1024;

function summary(r: Run): Schemas["DeliveryRunSummaryDto"] {
  return {
    id: r.id,
    number: r.number,
    site_id: r.site_id,
    status: r.status,
    run_date: r.run_date,
    route_name: r.route_name ?? null,
    vehicle: r.vehicle ?? null,
    driver: r.driver ?? null,
    stop_count: r.stops.length,
    pending_count: r.stops.filter((s) => s.status === "pending").length,
  };
}

function findRun(me: Me, id: unknown): Run | Result {
  const r = warehouseState().runs.find((x) => x.id === id);
  if (!r || !reads(me, r.site_id)) return fail(404, "NOT_FOUND", "run not found");
  return r;
}

/** The stops of a run request: packed orders at the site, on no other planned run. */
function readStops(b: Schemas["RunRequest"], runId: string | null): Stop[] | Result {
  if (!b.stops?.length || b.stops.length > 200)
    return fail(422, "VALIDATION_FAILED", "1 to 200 stops", [
      { field: "stops", message: "From 1 to 200 stops." },
    ]);
  if (!/^\d{4}-\d{2}-\d{2}$/.test(b.run_date ?? ""))
    return fail(422, "VALIDATION_FAILED", "run_date", [{ field: "run_date", message: "A date." }]);
  const stops: Stop[] = [];
  for (const [i, s] of b.stops.entries()) {
    const o = s.order_id ? findOrder(s.order_id) : null;
    if (!o || o.site.id !== b.site_id || !o.lines.some((l) => l.packed_quantity > 0))
      return fail(409, "INVALID_STATE", "a stop's order is not packed and waiting");
    if (o.fulfilment === "collect")
      return fail(409, "INVALID_STATE", "a collect order is handed over at the counter");
    const other = plannedRunOf(o.id);
    if (other && other.id !== runId)
      return fail(
        409,
        "INVALID_STATE",
        `${o.reference} is already on DR-${String(other.number).padStart(5, "0")}`,
      );
    stops.push(stopOf(o, i + 1));
  }
  return stops;
}

function stopOf(o: StoredOrder, no: number): Stop {
  return {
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
  };
}

function routeNameOf(id: string | null | undefined, stops: Stop[]): string | null {
  if (!id) return null;
  for (const s of stops) {
    const o = s.order_id ? findOrder(s.order_id) : null;
    const a = o && customerRecord(o.customer_id)?.addresses.find((x) => x.route_id === id);
    if (a) return a.route_name ?? null;
  }
  return null;
}

async function json<T>(request: Request): Promise<T> {
  return (await request.json()) as T;
}

export const dispatchHandlers = [
  http.get(RUNS, ({ request }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const q = new URL(request.url).searchParams;
    const site = q.get("site_id");
    const status = q.get("status");
    const items = warehouseState()
      .runs.filter(
        (r) =>
          (!site || r.site_id === site) && reads(me, r.site_id) && (!status || r.status === status),
      )
      .sort((a, b) => b.run_date.localeCompare(a.run_date) || b.number - a.number)
      .map(summary);
    return reply(ok({ items }));
  }),

  http.post(RUNS, ({ request }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const b = await json<Schemas["RunRequest"]>(request);
      if (!at(me, b.site_id, "inventory.dispatch.post"))
        return fail(403, "FORBIDDEN", "you may not plan runs at this branch");
      const stops = readStops(b, null);
      if (isResult(stops)) return stops;
      const s = warehouseState();
      const n = s.nextRun++;
      const run: Run = {
        id: `54000000-0000-4000-8000-${String(n).padStart(12, "0")}`,
        number: n,
        site_id: b.site_id,
        status: "planned",
        run_date: b.run_date,
        route_id: b.route_id ?? null,
        route_name: routeNameOf(b.route_id, stops),
        vehicle: b.vehicle?.trim() || null,
        driver: b.driver?.trim() || null,
        note: b.note?.trim() || null,
        created_at: now(),
        created_by: me.user_id,
        created_by_name: me.display_name,
        dispatched_at: null,
        dispatched_by: null,
        dispatched_by_name: null,
        completed_at: null,
        version: 1,
        stops,
      };
      s.runs.push(run);
      return ok(run, 201);
    }),
  ),

  http.get(`${RUNS}/:id`, ({ request, params }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const r = findRun(me, params.id);
    return reply(isResult(r) ? r : ok(r));
  }),

  http.put(`${RUNS}/:id`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const r = findRun(me, params.id);
      if (isResult(r)) return r;
      if (!at(me, r.site_id, "inventory.dispatch.post"))
        return fail(403, "FORBIDDEN", "you may not plan runs at this branch");
      const b = await json<Schemas["ReplaceRunRequest"]>(request);
      if (b.expected_version !== r.version) return fail(409, "VERSION_CONFLICT", "the run changed");
      if (r.status !== "planned") return fail(409, "INVALID_STATE", "only a planned run changes");
      const stops = readStops(b, r.id);
      if (isResult(stops)) return stops;
      Object.assign(r, {
        run_date: b.run_date,
        route_id: b.route_id ?? null,
        vehicle: b.vehicle?.trim() || null,
        driver: b.driver?.trim() || null,
        note: b.note?.trim() || null,
        stops,
        version: r.version + 1,
      });
      return ok(r);
    }),
  ),

  http.post(`${RUNS}/:id/cancel`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const r = findRun(me, params.id);
      if (isResult(r)) return r;
      if (!at(me, r.site_id, "inventory.dispatch.post"))
        return fail(403, "FORBIDDEN", "you may not plan runs at this branch");
      const b = await json<Schemas["CancelRunRequest"]>(request);
      if (b.expected_version !== r.version) return fail(409, "VERSION_CONFLICT", "the run changed");
      if (r.status !== "planned")
        return fail(409, "INVALID_STATE", "only a planned run is cancelled");
      if (!b.reason?.trim()) return fail(422, "VALIDATION_FAILED", "say why the run is cancelled");
      Object.assign(r, { status: "cancelled", stops: [], version: r.version + 1 });
      return ok(r);
    }),
  ),

  http.post(`${RUNS}/:id/dispatch`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const r = findRun(me, params.id);
      if (isResult(r)) return r;
      if (!at(me, r.site_id, "inventory.dispatch.post"))
        return fail(403, "FORBIDDEN", "you may not dispatch at this branch");
      const b = await json<Schemas["DispatchRunRequest"]>(request);
      if (b.expected_version !== r.version) return fail(409, "VERSION_CONFLICT", "the run changed");
      if (r.status !== "planned") return fail(409, "INVALID_STATE", "the run has already left");
      if (r.stops.length === 0)
        return fail(409, "INVALID_STATE", "the run has no stops left; add stops or cancel it");
      for (const s of r.stops) {
        const o = s.order_id ? findOrder(s.order_id) : null;
        if (!o) continue;
        for (const l of o.lines) {
          if (l.packed_quantity === 0) continue;
          move(o, l, l.packed_quantity, "packed", "in_transit");
          l.in_transit_quantity += l.packed_quantity;
          l.packed_quantity = 0;
        }
        settle(o);
        touchOrder(o, me);
      }
      Object.assign(r, {
        status: "dispatched",
        dispatched_at: now(),
        dispatched_by: me.user_id,
        dispatched_by_name: me.display_name,
        version: r.version + 1,
      });
      return ok(r);
    }),
  ),

  http.post(`${RUNS}/:id/stops/:no/outcome`, ({ request, params }) =>
    withKey(request, async () => {
      const me = signedIn(request);
      if (isResult(me)) return me;
      const r = findRun(me, params.id);
      if (isResult(r)) return r;
      if (!at(me, r.site_id, "inventory.dispatch.post"))
        return fail(403, "FORBIDDEN", "you may not record outcomes at this branch");
      const b = await json<Schemas["OutcomeRequest"]>(request);
      if (b.expected_version !== r.version) return fail(409, "VERSION_CONFLICT", "the run changed");
      const s = r.stops.find((x) => x.stop_no === Number(params.no));
      if (!s) return fail(404, "NOT_FOUND", "stop not found");
      if (r.status !== "dispatched" || s.status !== "pending")
        return fail(409, "INVALID_STATE", "the outcome is recorded once the run has left");
      if (b.status === "pending")
        return fail(422, "VALIDATION_FAILED", "an outcome", [
          { field: "status", message: "Choose an outcome." },
        ]);
      if (b.status !== "failed" && !b.received_by?.trim())
        return fail(422, "VALIDATION_FAILED", "who signed", [
          { field: "received_by", message: "Say who signed for it." },
        ]);
      if (b.status === "failed" && !b.failure_reason)
        return fail(422, "VALIDATION_FAILED", "why", [
          { field: "failure_reason", message: "Say why." },
        ]);
      if ((b.status === "partly_delivered" || b.failure_reason === "other") && !b.reason?.trim())
        return fail(422, "VALIDATION_FAILED", "why", [{ field: "reason", message: "Say why." }]);
      const o = s.order_id ? findOrder(s.order_id) : null;
      const lines: Stop["lines"] = [];
      if (o) {
        for (const l of o.lines) {
          const out = l.in_transit_quantity;
          if (out === 0) continue;
          const rep = b.lines?.find((x) => x.line_no === l.line_no);
          const delivered =
            b.status === "delivered" ? out : b.status === "failed" ? 0 : (rep?.delivered ?? 0);
          const refused = b.status === "partly_delivered" ? (rep?.refused ?? 0) : 0;
          const damaged = b.status === "partly_delivered" ? (rep?.damaged ?? 0) : 0;
          if (delivered + refused + damaged > out)
            return fail(422, "VALIDATION_FAILED", "more than went out", [
              { field: `lines[${l.line_no}]`, message: `${out} went out.` },
            ]);
          lines.push({
            line_no: l.line_no,
            delivered,
            refused,
            damaged,
            returned: out - delivered - refused - damaged,
          });
        }
        for (const x of lines) {
          const l = o.lines.find((y) => y.line_no === x.line_no)!;
          move(o, l, x.delivered, "in_transit", "delivered");
          move(o, l, x.refused + x.damaged, "in_transit", null);
          move(o, l, x.returned, "in_transit", "packed");
          l.in_transit_quantity = 0;
          l.delivered_quantity += x.delivered;
          l.cancelled_quantity += x.refused + x.damaged;
          l.packed_quantity += x.returned;
        }
        settle(o);
        touchOrder(o, me);
      }
      Object.assign(s, {
        status: b.status,
        lines,
        received_by: b.status === "failed" ? null : b.received_by!.trim(),
        delivered_on: b.status === "failed" ? null : (b.delivered_on ?? r.run_date),
        failure_reason: b.status === "failed" ? b.failure_reason : null,
        reason: b.reason?.trim() || null,
        recorded_at: now(),
        recorded_by: me.user_id,
        recorded_by_name: me.display_name,
      });
      if (b.collected && b.status !== "failed")
        noteCollected(r.id, s.stop_no, s.order_id, b.collected, me);
      r.version += 1;
      if (r.stops.every((x) => x.status !== "pending")) {
        r.status = "completed";
        r.completed_at = now();
      }
      return ok(r);
    }),
  ),

  http.put(`${RUNS}/:id/stops/:no/scan`, async ({ request, params }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const r = findRun(me, params.id);
    if (isResult(r)) return reply(r);
    if (!at(me, r.site_id, "inventory.dispatch.post"))
      return reply(fail(403, "FORBIDDEN", "you may not keep scans at this branch"));
    const s = r.stops.find((x) => x.stop_no === Number(params.no));
    if (!s) return reply(fail(404, "NOT_FOUND", "stop not found"));
    const bytes = await request.arrayBuffer();
    if (bytes.byteLength === 0) return reply(fail(422, "VALIDATION_FAILED", "the file is empty"));
    if (bytes.byteLength > MAX_SCAN)
      return reply(fail(413, "PAYLOAD_TOO_LARGE", "the file is over 5 MB"));
    const head = new Uint8Array(bytes.slice(0, 5));
    const pdf = String.fromCharCode(...head) === "%PDF-";
    const jpeg = head[0] === 0xff && head[1] === 0xd8 && head[2] === 0xff;
    if (!pdf && !jpeg) return reply(fail(415, "UNSUPPORTED_MEDIA_TYPE", "a PDF or a JPEG photo"));
    warehouseState().scans.set(`${r.id}:${s.stop_no}`, {
      type: pdf ? "application/pdf" : "image/jpeg",
      bytes,
    });
    s.has_scan = true;
    return reply(ok(r));
  }),

  http.get(`${RUNS}/:id/stops/:no/scan`, ({ request, params }) => {
    const me = signedIn(request);
    if (isResult(me)) return reply(me);
    const r = findRun(me, params.id);
    if (isResult(r)) return reply(r);
    const scan = warehouseState().scans.get(`${r.id}:${Number(params.no)}`);
    if (!scan) return reply(fail(404, "NOT_FOUND", "no scan is kept for this stop"));
    return new HttpResponse(scan.bytes, { headers: { "Content-Type": scan.type } });
  }),
];
