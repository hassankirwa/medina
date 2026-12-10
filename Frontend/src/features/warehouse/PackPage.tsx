//! Packing check (design W3): a second person counts each picked line (never the picker, G4,
//! also held in the database). Counts that match are packed with the number of cartons and go to
//! Ready; counts that do not match are sent back to the picker with what was wrong. A head of
//! branch in a one-person branch may check their own pick, giving a reason.

import { Link } from "@tanstack/react-router";
import { PackageCheck, Undo2 } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { OrderStatusPill, OrderStaleNotice, ReasonDialog } from "../sales/parts";
import { usePack, useSendBack, useWarehouseOrder, type WarehouseOrder } from "./api";
import { WarehouseShell } from "./shells";
import { orderReference, WAREHOUSE_ERROR, warehouseAccess } from "./warehouse";

const PACK_ERROR: Record<string, string> = {
  ...WAREHOUSE_ERROR,
  FORBIDDEN:
    "You picked this order: another person checks the packing. A head of branch may check their own pick with a reason.",
};

export function PackPage({ id }: { id: string }) {
  const order = useWarehouseOrder(id);
  const ref = order.data ? orderReference(order.data.number) : "Packing";
  return (
    <WarehouseShell tab="board" crumbs={[{ label: `Packing ${ref}` }]}>
      {order.isPending ? (
        <Loading />
      ) : order.error ? (
        <div className="mx-auto max-w-xl space-y-4">
          <ErrorNotice error={order.error} friendly={WAREHOUSE_ERROR} />
          <Link to="/warehouse" className="btn btn-outline">
            Back to the board
          </Link>
        </div>
      ) : (
        <PackView
          key={order.data.version}
          order={order.data}
          onReload={() => void order.refetch()}
        />
      )}
    </WarehouseShell>
  );
}

function PackView({ order: o, onReload }: { order: WarehouseOrder; onReload: () => void }) {
  const access = warehouseAccess(useCurrentMe());
  const pack = usePack(o.id);
  const sendBack = useSendBack(o.id);
  const packKey = useIdempotencyKey();
  const backKey = useIdempotencyKey();
  const lines = o.lines.filter((l) => l.staged > 0);
  const [counts, setCounts] = useState<Record<number, string>>({});
  const [cartons, setCartons] = useState("1");
  const [note, setNote] = useState("");
  const [override, setOverride] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [sending, setSending] = useState(false);
  const may = access.pick(o.site_id) || access.override(o.site_id);
  const error = pack.error ?? sendBack.error;
  const stale = error?.code === "VERSION_CONFLICT";
  const ref = orderReference(o.number);
  const last = o.packs[o.packs.length - 1];

  const onPack = () => {
    setProblem(null);
    const body = lines.map((l) => ({
      line_no: l.line_no,
      quantity: Number(counts[l.line_no] ?? ""),
    }));
    if (
      body.some(
        (b) => !Number.isInteger(b.quantity) || b.quantity < 0 || counts[b.line_no] === undefined,
      )
    )
      return setProblem("Count every line.");
    const off = lines.filter(
      (l) => body.find((b) => b.line_no === l.line_no)?.quantity !== l.staged,
    );
    if (off.length)
      return setProblem(
        `The count for line ${off.map((l) => l.line_no).join(", ")} does not match what was picked. Count again, or send it back.`,
      );
    const c = Number(cartons);
    if (!Number.isInteger(c) || c < 1 || c > 1000) return setProblem("Cartons: 1 to 1000.");
    pack.mutate(
      {
        key: packKey.key(),
        body: {
          expected_version: o.version,
          lines: body,
          cartons: c,
          note: note.trim() || null,
          override_reason: override.trim() || null,
        },
      },
      {
        onSuccess: () => packKey.renew(),
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) packKey.renew();
        },
      },
    );
  };

  const onSendBack = (reason: string) =>
    sendBack.mutate(
      { key: backKey.key(), body: { expected_version: o.version, reason } },
      {
        onSuccess: () => {
          backKey.renew();
          setSending(false);
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) backKey.renew();
        },
      },
    );

  return (
    <div className="mx-auto flex max-w-4xl flex-col gap-5">
      <header className="glass flex flex-col gap-2 px-5 py-5 sm:px-7">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Packing check · {ref}
          </h1>
          <OrderStatusPill status={o.status} />
        </div>
        <p>
          {o.customer_name} ·{" "}
          {o.fulfilment === "collect"
            ? "Collect at the branch"
            : [o.delivery_label, o.delivery_town, o.route_name].filter(Boolean).join(" · ")}
          {o.requested_delivery_on ? ` · for ${formatDate(o.requested_delivery_on)}` : ""}
        </p>
        {last && (
          <p className="text-sm text-ink-subtle" data-testid="last-pack">
            {last.outcome === "packed" ? "Packed" : "Sent back"} by {last.packed_by_name}
            {last.cartons ? ` · ${last.cartons} carton${last.cartons === 1 ? "" : "s"}` : ""}
            {last.note ? ` · ${last.note}` : ""}
          </p>
        )}
      </header>

      {lines.length === 0 ? (
        <section className="glass px-5 py-5 sm:px-7">
          <p>Nothing is waiting for the check on this order.</p>
          <Link to="/warehouse" className="btn btn-outline mt-3">
            Back to the board
          </Link>
        </section>
      ) : (
        <form
          className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
          onSubmit={(e) => {
            e.preventDefault();
            onPack();
          }}
        >
          <h2 className="text-lg font-bold">Count each line</h2>
          <ul className="flex flex-col divide-y divide-line">
            {lines.map((l) => (
              <li
                key={l.line_no}
                data-testid="pack-line"
                className="grid gap-2 py-3 sm:grid-cols-[minmax(0,1fr)_9rem] sm:items-center"
              >
                <div className="min-w-0">
                  <p className="font-semibold">
                    {l.line_no}. {l.sku_label}
                  </p>
                  <p className="text-sm text-ink-subtle">
                    Picked {l.staged} {l.unit_code}
                    {l.batches.length
                      ? ` · ${l.batches.map((b) => `lot ${b.lot_number} exp ${formatDate(b.expires_on)}`).join(", ")}`
                      : ""}
                  </p>
                </div>
                <label className="flex flex-col gap-1 text-sm font-semibold">
                  Counted ({l.unit_code})
                  <input
                    inputMode="numeric"
                    aria-label={`Counted for line ${l.line_no}`}
                    value={counts[l.line_no] ?? ""}
                    onChange={(e) => setCounts((c) => ({ ...c, [l.line_no]: e.target.value }))}
                    className="min-h-11 rounded-control border border-line bg-white px-3 text-right font-normal tabular-nums"
                  />
                </label>
              </li>
            ))}
          </ul>
          <div className="grid gap-3 sm:grid-cols-[9rem_minmax(0,1fr)]">
            <label className="flex flex-col gap-1 text-sm font-semibold">
              Cartons
              <input
                inputMode="numeric"
                value={cartons}
                onChange={(e) => setCartons(e.target.value)}
                className="min-h-11 rounded-control border border-line bg-white px-3 text-right font-normal tabular-nums"
              />
            </label>
            <label className="flex flex-col gap-1 text-sm font-semibold">
              Note (optional)
              <input
                value={note}
                onChange={(e) => setNote(e.target.value)}
                className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
              />
            </label>
          </div>
          {access.override(o.site_id) && (
            <label className="flex flex-col gap-1 text-sm font-semibold">
              Checking your own pick? Say why (head of branch)
              <input
                value={override}
                onChange={(e) => setOverride(e.target.value)}
                placeholder="Only person on shift today"
                className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
              />
            </label>
          )}
          {problem && (
            <p role="alert" className="text-sm text-danger">
              {problem}
            </p>
          )}
          {stale ? (
            <OrderStaleNotice onReload={onReload} error={error ?? undefined} />
          ) : (
            error && <ErrorNotice error={error} friendly={PACK_ERROR} />
          )}
          {may && (
            <div className="flex flex-col gap-2 sm:flex-row">
              <button type="submit" className="btn btn-primary min-h-12" disabled={pack.isPending}>
                <PackageCheck aria-hidden className="size-4" />
                {pack.isPending ? "Saving…" : "Packed: counts match"}
              </button>
              <button
                type="button"
                className="btn btn-outline min-h-12"
                onClick={() => {
                  sendBack.reset();
                  setSending(true);
                }}
              >
                <Undo2 aria-hidden className="size-4" /> Send back…
              </button>
            </div>
          )}
        </form>
      )}

      {sending && (
        <ReasonDialog
          title={`Send ${ref} back to the picker`}
          description="Say what did not match. The order goes back to the picker; nothing moves."
          action="Send back"
          pending={sendBack.isPending}
          error={sendBack.error}
          onSubmit={onSendBack}
          onClose={() => setSending(false)}
        />
      )}
    </div>
  );
}
