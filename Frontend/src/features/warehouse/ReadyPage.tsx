//! Ready to dispatch (design D1): packed orders at one site waiting for a run, grouped by
//! route, with their cartons; the dispatcher ticks orders and plans a delivery run (DR-00001)
//! with its date, vehicle and driver (free text, BD-49). Collect orders are handed over at the
//! counter instead. The delivery runs list (D2's index) is on its own tab, filtered in the URL.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Truck } from "lucide-react";
import { useMemo, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useCreateRun, useHandOver, useReady, useRuns, type ReadyOrder } from "./api";
import { DispatchShell, SitePicker } from "./shells";
import {
  orderReference,
  pickSite,
  RUN_STATUS_LABEL,
  RUN_STATUS_TONE,
  runReference,
  siteToday,
  WAREHOUSE_ERROR,
  warehouseAccess,
  type DispatchSearch,
} from "./warehouse";

const input =
  "min-h-11 rounded-control border border-line bg-white px-3 font-normal outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200";

export function ReadyPage(search: DispatchSearch) {
  const access = warehouseAccess(useCurrentMe());
  const navigate = useNavigate();
  const site = pickSite(access.dispatchSites, search.site);
  const ready = useReady(site?.id);
  const create = useCreateRun();
  const createKey = useIdempotencyKey();
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const today = siteToday();
  const [date, setDate] = useState(today);
  const [vehicle, setVehicle] = useState("");
  const [driver, setDriver] = useState("");
  const items = useMemo(() => ready.data?.items ?? [], [ready.data]);
  const groups = useMemo(() => {
    const m = new Map<string, ReadyOrder[]>();
    for (const o of items) {
      const k =
        o.fulfilment === "collect" ? "Collect at the counter" : (o.route_name ?? "No route");
      m.set(k, [...(m.get(k) ?? []), o]);
    }
    return [...m.entries()];
  }, [items]);
  const routeOf = (ids: Set<string>) => {
    const routes = new Set(items.filter((o) => ids.has(o.order_id)).map((o) => o.route_id ?? null));
    return routes.size === 1 ? [...routes][0] : null;
  };

  const onPlan = () =>
    site &&
    create.mutate(
      {
        key: createKey.key(),
        body: {
          site_id: site.id,
          run_date: date,
          route_id: routeOf(chosen),
          vehicle: vehicle.trim() || null,
          driver: driver.trim() || null,
          stops: items.filter((o) => chosen.has(o.order_id)).map((o) => ({ order_id: o.order_id })),
        },
      },
      {
        onSuccess: (r) => {
          createKey.renew();
          void navigate({ to: "/dispatch/runs/$runId", params: { runId: r.id } });
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) createKey.renew();
        },
      },
    );

  return (
    <DispatchShell tab="ready" crumbs={[{ label: "Ready to dispatch" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Ready to dispatch
            </h1>
            <p className="mt-1">
              Packed and checked at {site?.name}. Tick the orders for one vehicle and plan the run.
            </p>
          </div>
          <SitePicker
            sites={access.dispatchSites}
            value={site?.id}
            onChange={(id) =>
              void navigate({ to: "/dispatch", search: { site: id }, replace: true })
            }
          />
        </header>

        {ready.isPending ? (
          <Loading />
        ) : ready.error ? (
          <ErrorNotice error={ready.error} friendly={WAREHOUSE_ERROR} />
        ) : items.length === 0 ? (
          <p className="glass px-5 py-5">Nothing is packed and waiting.</p>
        ) : (
          <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-[minmax(0,1fr)_22rem]">
            <div className="flex min-w-0 flex-col gap-4">
              {groups.map(([group, orders]) => (
                <section key={group} aria-label={group} className="glass px-5 py-4 sm:px-6">
                  <h2 className="text-lg font-bold">{group}</h2>
                  <ul className="mt-2 flex flex-col divide-y divide-line">
                    {orders.map((o) => {
                      const ref = orderReference(o.number);
                      const onRun = o.run_number != null;
                      const collect = o.fulfilment === "collect";
                      return (
                        <li
                          key={o.order_id}
                          data-testid="ready-order"
                          className="flex flex-wrap items-center gap-3 py-2.5"
                        >
                          {!collect && !onRun && (
                            <input
                              type="checkbox"
                              className="size-5"
                              aria-label={`Add ${ref} to the run`}
                              checked={chosen.has(o.order_id)}
                              onChange={() =>
                                setChosen((s) => {
                                  const n = new Set(s);
                                  if (n.has(o.order_id)) n.delete(o.order_id);
                                  else n.add(o.order_id);
                                  return n;
                                })
                              }
                            />
                          )}
                          <span className="flex min-w-0 flex-1 flex-col">
                            <span className="font-semibold">
                              {ref} · {o.customer_name}
                            </span>
                            <span className="text-sm text-ink-subtle">
                              {[
                                o.delivery_town,
                                o.cartons
                                  ? `${o.cartons} carton${o.cartons === 1 ? "" : "s"}`
                                  : null,
                                o.requested_delivery_on
                                  ? `for ${formatDate(o.requested_delivery_on)}`
                                  : null,
                              ]
                                .filter(Boolean)
                                .join(" · ")}
                            </span>
                          </span>
                          {collect && site && access.handOver(site.id) && (
                            <HandOverButton order={o} />
                          )}
                          {onRun && (
                            <span className="chip bg-info-50 px-2.5 py-0.5 text-xs text-brand-700">
                              On {runReference(o.run_number!)}
                            </span>
                          )}
                          <Link
                            to="/warehouse/orders/$orderId/delivery-note"
                            params={{ orderId: o.order_id }}
                            className="btn btn-ghost min-h-9 px-3 text-sm"
                          >
                            Delivery note
                          </Link>
                        </li>
                      );
                    })}
                  </ul>
                </section>
              ))}
            </div>
            <form
              aria-label="Plan a delivery run"
              className="glass flex h-fit flex-col gap-3 px-5 py-5"
              onSubmit={(e) => {
                e.preventDefault();
                onPlan();
              }}
            >
              <h2 className="flex items-center gap-2 text-lg font-bold">
                <Truck aria-hidden className="size-5 text-brand-600" /> Plan a run
              </h2>
              <p className="text-sm">
                {chosen.size} order{chosen.size === 1 ? "" : "s"} ticked.
              </p>
              <label className="flex flex-col gap-1 text-sm font-semibold">
                Run date
                <input
                  type="date"
                  className={input}
                  value={date}
                  onChange={(e) => setDate(e.target.value)}
                />
              </label>
              <label className="flex flex-col gap-1 text-sm font-semibold">
                Vehicle
                <input
                  className={input}
                  value={vehicle}
                  onChange={(e) => setVehicle(e.target.value)}
                  placeholder="KAA 123A"
                />
              </label>
              <label className="flex flex-col gap-1 text-sm font-semibold">
                Driver
                <input
                  className={input}
                  value={driver}
                  onChange={(e) => setDriver(e.target.value)}
                />
              </label>
              {create.error && <ErrorNotice error={create.error} friendly={WAREHOUSE_ERROR} />}
              <button
                type="submit"
                className="btn btn-primary"
                disabled={chosen.size === 0 || create.isPending || !date}
              >
                {create.isPending ? "Planning…" : "Plan the run"}
              </button>
            </form>
          </div>
        )}
      </div>
    </DispatchShell>
  );
}

export function RunsPage(search: DispatchSearch) {
  const access = warehouseAccess(useCurrentMe());
  const navigate = useNavigate();
  const site = pickSite(access.dispatchSites, search.site);
  const runs = useRuns(site?.id, search.status);
  const go = (next: DispatchSearch) =>
    void navigate({ to: "/dispatch/runs", search: { ...search, ...next }, replace: true });
  const items = runs.data?.items ?? [];
  return (
    <DispatchShell tab="runs" crumbs={[{ label: "Delivery runs" }]}>
      <div className="mx-auto flex max-w-5xl flex-col gap-5">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Delivery runs</h1>
            <p className="mt-1">Planned, on the road and completed runs at {site?.name}.</p>
          </div>
          <form
            role="search"
            aria-label="Run filters"
            className="flex flex-wrap gap-2"
            onSubmit={(e) => e.preventDefault()}
          >
            <SitePicker
              sites={access.dispatchSites}
              value={site?.id}
              onChange={(id) => go({ site: id })}
            />
            <select
              aria-label="Status"
              className={input}
              value={search.status ?? ""}
              onChange={(e) =>
                go({ status: (e.target.value || undefined) as DispatchSearch["status"] })
              }
            >
              <option value="">All runs</option>
              <option value="planned">Planned</option>
              <option value="dispatched">On the road</option>
              <option value="completed">Completed</option>
            </select>
          </form>
        </header>
        <section className="glass px-5 py-5 sm:px-7">
          {runs.isPending ? (
            <Loading />
          ) : runs.error ? (
            <ErrorNotice error={runs.error} friendly={WAREHOUSE_ERROR} />
          ) : items.length === 0 ? (
            <p>No runs match.</p>
          ) : (
            <ul className="flex flex-col divide-y divide-line">
              {items.map((r) => (
                <li
                  key={r.id}
                  data-testid="run"
                  className="flex flex-wrap items-center justify-between gap-2 py-2.5"
                >
                  <span className="flex min-w-0 flex-col">
                    <Link
                      to="/dispatch/runs/$runId"
                      params={{ runId: r.id }}
                      className="link font-semibold"
                    >
                      {runReference(r.number)}
                    </Link>
                    <span className="text-sm text-ink-subtle">
                      {formatDate(r.run_date)} · {r.stop_count} stop{r.stop_count === 1 ? "" : "s"}
                      {r.vehicle ? ` · ${r.vehicle}` : ""}
                      {r.driver ? ` · ${r.driver}` : ""}
                      {r.status === "dispatched" && r.pending_count > 0
                        ? ` · ${r.pending_count} without outcome`
                        : ""}
                    </span>
                  </span>
                  <span className={clsx("chip px-2.5 py-0.5 text-xs", RUN_STATUS_TONE[r.status])}>
                    {RUN_STATUS_LABEL[r.status]}
                  </span>
                </li>
              ))}
            </ul>
          )}
        </section>
      </div>
    </DispatchShell>
  );
}

/** A packed collect order goes over the counter from staging (G10); the page reloads after. */
function HandOverButton({ order: o }: { order: ReadyOrder }) {
  const hand = useHandOver(o.order_id);
  const k = useIdempotencyKey();
  return (
    <span className="flex flex-col items-end gap-1">
      <button
        type="button"
        className="btn btn-primary min-h-9 px-3 text-sm"
        disabled={hand.isPending}
        onClick={() =>
          hand.mutate(
            { expected_version: o.version, key: k.key() },
            {
              onSuccess: () => k.renew(),
              onError: (e) => {
                if (e.status >= 400 && e.status < 500) k.renew();
              },
            },
          )
        }
      >
        {hand.isPending ? "Handing over…" : "Hand over"}
      </button>
      {hand.error && <ErrorNotice error={hand.error} friendly={WAREHOUSE_ERROR} />}
    </span>
  );
}
