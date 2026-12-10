//! Pick list (designs W2 desktop, W2p1 and W2p2 phone): the lines in walking order with the
//! batches held for each, earliest expiry first. The picker scans or types the lot they took
//! (a text field: a held lot confirms it, another available lot is a swap and asks why when it
//! is not the earliest expiry, G3), the quantity, and why when it is less than asked (G2: the
//! rest follows the order line's choice, backorder or cancel). When an order's lines are all
//! done, a second person checks its packing (W3).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, ScanLine } from "lucide-react";
import { useMemo, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { useStockBatches } from "../products/stockApi";
import { formatDate } from "../products/stockLabels";
import { OrderStaleNotice } from "../sales/parts";
import {
  usePickLine,
  usePickList,
  useShortLine,
  type PickBatch,
  type PickLine,
  type PickList,
  type ShortReason,
} from "./api";
import { WarehouseShell } from "./shells";
import {
  isStoreShelf,
  SHORT_REASON_LABEL,
  SHORT_REASONS,
  toPick,
  WAREHOUSE_ERROR,
  warehouseAccess,
} from "./warehouse";

export function PickListPage({ id }: { id: string }) {
  const list = usePickList(id);
  return (
    <WarehouseShell tab="board" crumbs={[{ label: list.data?.reference ?? "Pick list" }]}>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <div className="mx-auto max-w-xl space-y-4">
          <ErrorNotice error={list.error} friendly={WAREHOUSE_ERROR} />
          <Link to="/warehouse" className="btn btn-outline">
            Back to the board
          </Link>
        </div>
      ) : (
        <ListView list={list.data} onReload={() => void list.refetch()} />
      )}
    </WarehouseShell>
  );
}

function ListView({ list, onReload }: { list: PickList; onReload: () => void }) {
  const me = useCurrentMe();
  const canPick = warehouseAccess(me).pick(list.site_id);
  const pending = list.lines.filter((l) => l.status === "pending").length;
  // Orders on the list, and whether all their lines are done (ready for the packing check).
  const orders = useMemo(() => {
    const m = new Map<string, { ref: string; customer: string; done: boolean; picked: number }>();
    for (const l of list.lines) {
      const o = m.get(l.order_id) ?? {
        ref: l.order_reference,
        customer: l.customer_name ?? "",
        done: true,
        picked: 0,
      };
      o.done &&= l.status !== "pending";
      o.picked += l.picked_quantity;
      m.set(l.order_id, o);
    }
    return [...m.entries()];
  }, [list]);

  return (
    <div className="mx-auto flex max-w-5xl flex-col gap-5">
      <header className="glass flex flex-col gap-2 px-5 py-5 sm:px-7">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{list.reference}</h1>
          <span
            className={clsx(
              "chip px-2.5 py-0.5 text-xs",
              list.status === "open" ? "bg-info-50 text-brand-700" : "bg-success-50 text-success",
            )}
          >
            {list.status === "open"
              ? `${pending} line${pending === 1 ? "" : "s"} to pick`
              : "Picked"}
          </span>
        </div>
        <p>
          Made by {list.created_by_name} · {formatDate(list.created_at)}. Take the batch shown
          first: it expires soonest.
        </p>
      </header>

      <section aria-labelledby="lines-heading" className="flex flex-col gap-3">
        <h2 id="lines-heading" className="sr-only">
          Lines
        </h2>
        {list.lines.map((l) => (
          <LineCard key={l.line_no} list={list} line={l} canPick={canPick} onReload={onReload} />
        ))}
      </section>

      <section aria-labelledby="orders-heading" className="glass px-5 py-5 sm:px-7">
        <h2 id="orders-heading" className="text-lg font-bold">
          Orders on this list
        </h2>
        <ul className="mt-3 flex flex-col divide-y divide-line">
          {orders.map(([orderId, o]) => (
            <li
              key={orderId}
              data-testid="list-order"
              className="flex flex-wrap items-center justify-between gap-2 py-2.5"
            >
              <span>
                <span className="font-semibold">{o.ref}</span> · {o.customer}
              </span>
              {o.done && o.picked > 0 ? (
                <Link
                  to="/warehouse/orders/$orderId/pack"
                  params={{ orderId }}
                  className="btn btn-outline min-h-9 px-3 text-sm"
                >
                  Check packing
                </Link>
              ) : (
                <span className="text-sm text-ink-subtle">
                  {o.done ? "Nothing picked" : "Still picking"}
                </span>
              )}
            </li>
          ))}
        </ul>
      </section>
    </div>
  );
}

const units = (b: { base_quantity: number }, per: number) =>
  b.base_quantity % per === 0 ? b.base_quantity / per : b.base_quantity / per;

function LineCard({
  list,
  line: l,
  canPick,
  onReload,
}: {
  list: PickList;
  line: PickLine;
  canPick: boolean;
  onReload: () => void;
}) {
  const open = l.status === "pending";
  return (
    <article
      data-testid="pick-line"
      aria-label={`Line ${l.line_no}: ${l.sku_label}`}
      className={clsx("glass px-5 py-4 sm:px-6", !open && "opacity-90")}
    >
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <p className="text-xs font-semibold text-ink-subtle uppercase">
            Line {l.line_no} · {l.order_reference}
            {l.customer_name ? ` · ${l.customer_name}` : ""}
          </p>
          <p className="text-lg font-bold">
            {l.quantity} {l.unit_code} · {l.sku_label}
          </p>
          <p className="text-sm text-ink-subtle">{l.stock_code}</p>
        </div>
        {l.status === "picked" && (
          <span className="chip bg-success-50 px-2.5 py-0.5 text-xs text-success">
            <Check aria-hidden className="size-3.5" /> Picked
          </span>
        )}
        {l.status === "short" && (
          <span className="chip bg-warning-50 px-2.5 py-0.5 text-xs text-warning">
            Short {l.short_quantity} {l.unit_code}
          </span>
        )}
      </div>
      {open ? (
        <>
          <ul aria-label="Where to pick" className="mt-2 flex flex-col gap-1 text-sm">
            {l.suggested.map((b) => (
              <li key={`${b.batch_id}:${b.location_id}`}>
                <span className="font-semibold">{b.location_code}</span> · lot {b.lot_number} · exp{" "}
                {formatDate(b.expires_on)} · {units(b, l.per_unit || 1)} {l.unit_code}
              </li>
            ))}
          </ul>
          {canPick && <PickForm list={list} line={l} onReload={onReload} />}
        </>
      ) : (
        <div className="mt-2 text-sm">
          {l.picked.map((b) => (
            <p key={`${b.batch_id}:${b.location_id}`}>
              Took {units(b, l.per_unit || 1)} {l.unit_code} of lot {b.lot_number} from{" "}
              {b.location_code}
            </p>
          ))}
          {l.short_reason && (
            <p className="text-ink-subtle">
              Short: {SHORT_REASON_LABEL[l.short_reason]}
              {l.short_note ? ` · ${l.short_note}` : ""} ·{" "}
              {l.if_short === "backorder"
                ? "the rest waits as a backorder"
                : "the rest is cancelled"}
            </p>
          )}
          {l.swap_reason && <p className="text-ink-subtle">Other batch: {l.swap_reason}</p>}
          {l.picked_by_name && <p className="text-ink-subtle">By {l.picked_by_name}</p>}
        </div>
      )}
    </article>
  );
}

interface Chosen {
  batch_id: string;
  location_id: string;
  lot_number: string;
  expires_on: string;
  held: boolean;
}

function PickForm({
  list,
  line: l,
  onReload,
}: {
  list: PickList;
  line: PickLine;
  onReload: () => void;
}) {
  const pick = usePickLine(list.id);
  const short = useShortLine(list.id);
  const pickKey = useIdempotencyKey();
  const shortKey = useIdempotencyKey();
  const want = toPick(l);
  const [scan, setScan] = useState("");
  const [qty, setQty] = useState(String(want));
  const [reason, setReason] = useState<ShortReason | "">("");
  const [note, setNote] = useState("");
  const [swapReason, setSwapReason] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  // Other available lots at the site, looked up only when the scanned lot is not one held.
  const typed = scan.trim().toUpperCase();
  const heldMatch = l.suggested.find((b) => b.lot_number.toUpperCase() === typed);
  const lookup = useStockBatches(
    { sku_id: l.sku_id, branch_id: list.site_id, limit: 50 },
    !!typed && !heldMatch,
  );
  // Only a shelf in the store with free stock: never dispatch staging or transit (stock
  // already picked or on the road), never units held for another order.
  const otherMatch = lookup.data?.items.find(
    (b) =>
      b.lot_number.toUpperCase() === typed &&
      !b.expired &&
      isStoreShelf(b.location_code) &&
      b.quantities.available_to_promise > 0,
  );
  const chosen: Chosen | null = heldMatch
    ? { ...heldMatch, held: true }
    : otherMatch
      ? {
          batch_id: otherMatch.batch_id,
          location_id: otherMatch.location_id,
          lot_number: otherMatch.lot_number,
          expires_on: otherMatch.expires_on,
          held: false,
        }
      : null;
  const earliest = l.suggested[0]?.expires_on;
  const laterThanHeld = !!chosen && !chosen.held && !!earliest && chosen.expires_on > earliest;
  const n = Number(qty);
  const shortBy = Number.isInteger(n) ? want - n : 0;
  const busy = pick.isPending || short.isPending;
  const error = pick.error ?? short.error;
  const stale = error?.code === "VERSION_CONFLICT";

  const takes = (count: number) => {
    if (chosen)
      return [{ batch_id: chosen.batch_id, location_id: chosen.location_id, quantity: count }];
    // No scan: the held batches in order, up to the count.
    const per = l.per_unit || 1;
    let left = count;
    const out: Array<{ batch_id: string; location_id: string; quantity: number }> = [];
    for (const b of l.suggested as PickBatch[]) {
      if (left <= 0) break;
      const q = Math.min(left, Math.floor(b.base_quantity / per));
      if (q > 0) out.push({ batch_id: b.batch_id, location_id: b.location_id, quantity: q });
      left -= q;
    }
    return out;
  };

  const onPick = () => {
    setProblem(null);
    if (!Number.isInteger(n) || n < 1 || n > want)
      return setProblem(`Enter a whole number from 1 to ${want}.`);
    if (typed && !chosen)
      return setProblem("That lot is not held for this line or free at this branch.");
    if (shortBy > 0 && !reason) return setProblem("Say why fewer were picked.");
    if (reason === "other" && !note.trim()) return setProblem("Describe the reason.");
    if (laterThanHeld && !swapReason.trim())
      return setProblem("Say why you took a batch that expires later.");
    pick.mutate(
      {
        lineNo: l.line_no,
        key: pickKey.key(),
        body: {
          expected_version: list.version,
          picks: takes(n),
          ...(shortBy > 0 ? { short_reason: reason || null, short_note: note.trim() || null } : {}),
          ...(chosen && !chosen.held ? { swap_reason: swapReason.trim() || null } : {}),
        },
      },
      {
        onSuccess: () => pickKey.renew(),
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) pickKey.renew();
        },
      },
    );
  };

  const onNothing = () => {
    setProblem(null);
    if (!reason) return setProblem("Say why nothing was picked.");
    if (reason === "other" && !note.trim()) return setProblem("Describe the reason.");
    short.mutate(
      {
        lineNo: l.line_no,
        key: shortKey.key(),
        body: {
          expected_version: list.version,
          short_reason: reason,
          short_note: note.trim() || null,
        },
      },
      {
        onSuccess: () => shortKey.renew(),
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) shortKey.renew();
        },
      },
    );
  };

  const id = `line-${l.line_no}`;
  return (
    <form
      className="mt-3 flex flex-col gap-3 border-t border-line pt-3"
      onSubmit={(e) => {
        e.preventDefault();
        onPick();
      }}
    >
      <div className="grid gap-3 sm:grid-cols-[minmax(0,1fr)_8rem]">
        <label className="flex flex-col gap-1 text-sm font-semibold" htmlFor={`${id}-scan`}>
          <span className="flex items-center gap-1.5">
            <ScanLine aria-hidden className="size-4 text-brand-600" /> Scan or type the lot
          </span>
          <input
            id={`${id}-scan`}
            value={scan}
            onChange={(e) => setScan(e.target.value)}
            placeholder={l.suggested[0]?.lot_number ?? "Lot number"}
            autoComplete="off"
            className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
          />
          {typed && chosen && (
            <span className="text-xs font-normal text-success">
              {chosen.held
                ? "Held for this line."
                : `Another batch: exp ${formatDate(chosen.expires_on)}.`}
            </span>
          )}
        </label>
        <label className="flex flex-col gap-1 text-sm font-semibold" htmlFor={`${id}-qty`}>
          Picked ({l.unit_code})
          <input
            id={`${id}-qty`}
            inputMode="numeric"
            value={qty}
            onChange={(e) => setQty(e.target.value)}
            className="min-h-11 rounded-control border border-line bg-white px-3 text-right font-normal tabular-nums"
          />
        </label>
      </div>
      {laterThanHeld && (
        <label className="flex flex-col gap-1 text-sm font-semibold" htmlFor={`${id}-swap`}>
          Why this batch, not the one that expires first?
          <input
            id={`${id}-swap`}
            value={swapReason}
            onChange={(e) => setSwapReason(e.target.value)}
            className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
          />
        </label>
      )}
      <div className="grid gap-3 sm:grid-cols-2">
        <label className="flex flex-col gap-1 text-sm font-semibold" htmlFor={`${id}-reason`}>
          If fewer than {want}: why
          <select
            id={`${id}-reason`}
            value={reason}
            onChange={(e) => setReason(e.target.value as ShortReason | "")}
            className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
          >
            <option value="">—</option>
            {SHORT_REASONS.map((r) => (
              <option key={r} value={r}>
                {SHORT_REASON_LABEL[r]}
              </option>
            ))}
          </select>
        </label>
        {reason === "other" && (
          <label className="flex flex-col gap-1 text-sm font-semibold" htmlFor={`${id}-note`}>
            Describe
            <input
              id={`${id}-note`}
              value={note}
              onChange={(e) => setNote(e.target.value)}
              className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
            />
          </label>
        )}
      </div>
      {problem && (
        <p role="alert" className="text-sm text-danger">
          {problem}
        </p>
      )}
      {stale ? (
        <OrderStaleNotice onReload={onReload} error={error ?? undefined} />
      ) : (
        error && <ErrorNotice error={error} friendly={WAREHOUSE_ERROR} />
      )}
      <div className="flex flex-col gap-2 sm:flex-row">
        <button type="submit" className="btn btn-primary min-h-12" disabled={busy}>
          {pick.isPending ? "Saving…" : "Confirm pick"}
        </button>
        <button
          type="button"
          className="btn btn-outline min-h-12"
          disabled={busy}
          onClick={onNothing}
        >
          Nothing found
        </button>
      </div>
    </form>
  );
}
