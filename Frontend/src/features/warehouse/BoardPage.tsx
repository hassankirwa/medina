//! Warehouse board (design W1): orders at one site by stage (to pick, picking, to pack, sent
//! back, ready, on the road), by route, for a requested delivery date or all; the orders waiting
//! to be picked, from which a picker makes a pick list (PL-00001); and the site's pick lists.
//! Site and date live in the URL.

import { Link, useNavigate } from "@tanstack/react-router";
import { ClipboardList, PackageCheck } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useIsPhone } from "../../lib/useMediaQuery";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import {
  useBoard,
  useCreatePickList,
  usePickLists,
  useToPick,
  type StageCounts,
  type ToPickOrder,
} from "./api";
import { SitePicker, WarehouseShell } from "./shells";
import {
  orderReference,
  pickSite,
  WAREHOUSE_ERROR,
  warehouseAccess,
  type BoardSearch,
} from "./warehouse";

const STAGES: Array<[keyof StageCounts, string]> = [
  ["to_pick", "To pick"],
  ["picking", "Picking"],
  ["to_pack", "To pack"],
  ["sent_back", "Sent back"],
  ["ready", "Ready"],
  ["on_the_road", "On the road"],
];

export function BoardPage(search: BoardSearch) {
  const me = useCurrentMe();
  const access = warehouseAccess(me);
  const navigate = useNavigate();
  const site = pickSite(access.sites, search.site);
  const go = (next: BoardSearch) =>
    void navigate({ to: "/warehouse", search: { ...search, ...next }, replace: true });
  const board = useBoard(site?.id, search.date);

  return (
    <WarehouseShell tab="board" crumbs={[{ label: "Board" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Warehouse board</h1>
            <p className="mt-1">
              {site?.name}: what to pick, check and send today. Picked stock waits in the dispatch
              area until a second person checks it.
            </p>
          </div>
          <form
            role="search"
            aria-label="Board filters"
            className="flex flex-wrap items-center gap-2"
            onSubmit={(e) => e.preventDefault()}
          >
            <SitePicker sites={access.sites} value={site?.id} onChange={(id) => go({ site: id })} />
            <label className="flex items-center gap-2 text-sm font-semibold">
              Delivery date
              <input
                type="date"
                aria-label="Delivery date"
                className="min-h-11 rounded-control border border-line bg-white px-3"
                value={search.date ?? ""}
                onChange={(e) => go({ date: e.target.value || undefined })}
              />
            </label>
          </form>
        </header>

        {board.isPending ? (
          <Loading />
        ) : board.error ? (
          <ErrorNotice error={board.error} friendly={WAREHOUSE_ERROR} />
        ) : (
          <>
            <ul
              aria-label="Orders by stage"
              className="grid grid-cols-2 gap-3 sm:grid-cols-4 lg:grid-cols-7"
            >
              {STAGES.map(([k, label]) => (
                <li key={k} className="glass px-4 py-3" data-testid={`stage-${k}`}>
                  <p className="text-xs font-semibold text-ink-subtle uppercase">{label}</p>
                  <p className="text-2xl font-extrabold tabular-nums">{board.data.counts[k]}</p>
                </li>
              ))}
              <li className="glass px-4 py-3" data-testid="stage-delivered">
                <p className="text-xs font-semibold text-ink-subtle uppercase">Delivered today</p>
                <p className="text-2xl font-extrabold tabular-nums">{board.data.delivered_today}</p>
              </li>
            </ul>
            {board.data.routes.length > 0 && (
              <section aria-labelledby="routes-heading" className="glass min-w-0 px-5 py-5 sm:px-7">
                <h2 id="routes-heading" className="text-lg font-bold">
                  By route
                </h2>
                <div className="relative mt-3 overflow-x-auto rounded-control border border-line">
                  <table className="w-full min-w-[40rem] border-collapse text-sm">
                    <caption className="sr-only">Orders by route and stage</caption>
                    <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
                      <tr>
                        <th scope="col" className="px-3 py-2">
                          Route
                        </th>
                        {STAGES.map(([k, label]) => (
                          <th key={k} scope="col" className="px-3 py-2 text-right">
                            {label}
                          </th>
                        ))}
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-line">
                      {board.data.routes.map((r) => (
                        <tr key={r.route_id ?? "none"} data-testid="route-row">
                          <td className="px-3 py-2.5">{r.route_name ?? "No route · collect"}</td>
                          {STAGES.map(([k]) => (
                            <td key={k} className="px-3 py-2.5 text-right tabular-nums">
                              {r.counts[k]}
                            </td>
                          ))}
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </section>
            )}
          </>
        )}

        {site && (
          <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-2">
            <ToPick siteId={site.id} canPick={access.pick(site.id)} />
            <PickLists siteId={site.id} />
          </div>
        )}
      </div>
    </WarehouseShell>
  );
}

function ToPick({ siteId, canPick }: { siteId: string; canPick: boolean }) {
  const list = useToPick(siteId);
  const create = useCreatePickList();
  const createKey = useIdempotencyKey();
  const navigate = useNavigate();
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const toggle = (id: string) =>
    setChosen((s) => {
      const n = new Set(s);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });
  const items = list.data?.items ?? [];
  const onCreate = () =>
    create.mutate(
      {
        siteId,
        orderIds: items.filter((o) => chosen.has(o.order_id)).map((o) => o.order_id),
        key: createKey.key(),
      },
      {
        onSuccess: (l) => {
          createKey.renew();
          setChosen(new Set());
          void navigate({ to: "/warehouse/pick-lists/$listId", params: { listId: l.id } });
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) createKey.renew();
        },
      },
    );
  return (
    <section aria-labelledby="to-pick-heading" className="glass min-w-0 px-5 py-5 sm:px-7">
      <h2 id="to-pick-heading" className="flex items-center gap-2 text-lg font-bold">
        <ClipboardList aria-hidden className="size-5 text-brand-600" /> To pick
      </h2>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} className="mt-3" friendly={WAREHOUSE_ERROR} />
      ) : items.length === 0 ? (
        <p className="mt-3">Nothing is waiting to be picked.</p>
      ) : (
        <>
          <ul className="mt-3 flex flex-col divide-y divide-line">
            {items.map((o) => (
              <ToPickRow
                key={o.order_id}
                order={o}
                canPick={canPick}
                checked={chosen.has(o.order_id)}
                onToggle={() => toggle(o.order_id)}
              />
            ))}
          </ul>
          {create.error && (
            <ErrorNotice error={create.error} className="mt-3" friendly={WAREHOUSE_ERROR} />
          )}
          {canPick && (
            <button
              type="button"
              className="btn btn-primary mt-3"
              disabled={chosen.size === 0 || create.isPending}
              onClick={onCreate}
            >
              {create.isPending
                ? "Making the pick list…"
                : `Make a pick list${chosen.size ? ` (${chosen.size})` : ""}`}
            </button>
          )}
        </>
      )}
    </section>
  );
}

function ToPickRow({
  order: o,
  canPick,
  checked,
  onToggle,
}: {
  order: ToPickOrder;
  canPick: boolean;
  checked: boolean;
  onToggle: () => void;
}) {
  const ref = orderReference(o.number);
  const text = (
    <span className="flex min-w-0 flex-col">
      <span className="font-semibold">
        {ref} · {o.customer_name}
      </span>
      <span className="text-sm text-ink-subtle">
        {o.line_count} line{o.line_count === 1 ? "" : "s"} ·{" "}
        {o.fulfilment === "collect" ? "Collect" : (o.route_name ?? o.delivery_town ?? "Delivery")}
        {o.requested_delivery_on ? ` · for ${formatDate(o.requested_delivery_on)}` : ""}
      </span>
    </span>
  );
  return (
    <li data-testid="to-pick" className="py-2.5">
      {canPick ? (
        <label className="flex min-h-11 cursor-pointer items-center gap-3">
          <input
            type="checkbox"
            className="size-5 shrink-0"
            checked={checked}
            onChange={onToggle}
            aria-label={`Pick ${ref}`}
          />
          {text}
        </label>
      ) : (
        text
      )}
    </li>
  );
}

function PickLists({ siteId }: { siteId: string }) {
  const lists = usePickLists(siteId);
  const phone = useIsPhone();
  const items = lists.data?.items ?? [];
  return (
    <section aria-labelledby="lists-heading" className="glass min-w-0 px-5 py-5 sm:px-7">
      <h2 id="lists-heading" className="flex items-center gap-2 text-lg font-bold">
        <PackageCheck aria-hidden className="size-5 text-brand-600" /> Pick lists
      </h2>
      {lists.isPending ? (
        <Loading />
      ) : lists.error ? (
        <ErrorNotice error={lists.error} className="mt-3" friendly={WAREHOUSE_ERROR} />
      ) : items.length === 0 ? (
        <p className="mt-3">No pick lists yet.</p>
      ) : (
        <ul className="mt-3 flex flex-col divide-y divide-line">
          {items.map((l) => (
            <li
              key={l.id}
              data-testid="pick-list"
              className="flex items-center justify-between gap-3 py-2.5"
            >
              <span className="flex min-w-0 flex-col">
                <Link
                  to="/warehouse/pick-lists/$listId"
                  params={{ listId: l.id }}
                  className="link font-semibold"
                >
                  {l.reference}
                </Link>
                <span className="text-sm text-ink-subtle">
                  {l.order_count} order{l.order_count === 1 ? "" : "s"} · {l.line_count} line
                  {l.line_count === 1 ? "" : "s"}
                  {phone ? "" : ` · ${formatDate(l.created_at)}`}
                </span>
              </span>
              <span
                className={
                  l.status === "open"
                    ? "chip shrink-0 bg-info-50 px-2.5 py-0.5 text-xs text-brand-700"
                    : "chip shrink-0 bg-success-50 px-2.5 py-0.5 text-xs text-success"
                }
              >
                {l.status === "open" ? `${l.pending_count} to pick` : "Picked"}
              </span>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
