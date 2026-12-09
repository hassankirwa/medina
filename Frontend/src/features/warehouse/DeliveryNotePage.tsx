//! The delivery note (design D3): what goes out on the vehicle, by line and batch with expiry,
//! a signature box for the customer, and what stays on back order. No prices. A plain
//! customer's note (BD-58) carries no Medina name, site or contacts: the server already leaves
//! them out, and the page follows the order's `document_style`.

import { Link } from "@tanstack/react-router";
import { Printer } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useDeliveryNote, type WarehouseOrder } from "./api";
import { orderReference, WAREHOUSE_ERROR } from "./warehouse";

export function DeliveryNotePage({ id }: { id: string }) {
  const note = useDeliveryNote(id);
  if (note.isPending) return <Loading />;
  if (note.error)
    return (
      <div className="mx-auto max-w-xl space-y-4 px-6 py-6">
        <ErrorNotice error={note.error} friendly={WAREHOUSE_ERROR} />
        <Link to="/sales/orders/$orderId" params={{ orderId: id }} className="btn btn-outline">
          Back to the order
        </Link>
      </div>
    );
  return <Note o={note.data} />;
}

/** Units going out on a line: on the road, or packed and waiting for the vehicle. */
const goingOut = (l: WarehouseOrder["lines"][number]) => l.in_transit + l.packed;

function Note({ o }: { o: WarehouseOrder }) {
  const plain = o.document_style === "plain";
  const ref = orderReference(o.number);
  const today = new Date().toISOString().slice(0, 10);
  const lines = o.lines.filter((l) => goingOut(l) + l.delivered > 0);
  const backordered = o.lines.filter((l) => l.backordered > 0);
  return (
    <div className="min-h-dvh bg-white text-ink">
      <div className="mx-auto flex max-w-3xl flex-wrap justify-end gap-2 px-6 pt-6 print:hidden">
        <Link to="/sales/orders/$orderId" params={{ orderId: o.id }} className="btn btn-outline">
          Back to {ref}
        </Link>
        <button type="button" className="btn btn-primary" onClick={() => window.print()}>
          <Printer aria-hidden className="size-4" /> Print or save as PDF
        </button>
      </div>
      <article
        className="mx-auto max-w-3xl px-6 py-8 print:max-w-none print:p-0"
        data-style={plain ? "plain" : "branded"}
      >
        <header className="flex flex-col gap-4 border-b border-line pb-5 sm:flex-row sm:justify-between">
          {plain ? (
            <div />
          ) : (
            <div data-testid="print-seller">
              <p className="text-lg font-extrabold">{o.organization_name}</p>
              <p className="text-sm text-ink-muted">{o.site_name}</p>
            </div>
          )}
          <div className="sm:text-right">
            <h1 className="text-2xl font-extrabold tracking-tight">Delivery note</h1>
            <p className="font-semibold">{ref}</p>
            <p className="text-sm text-ink-muted">{formatDate(today)}</p>
          </div>
        </header>

        <section className="grid gap-4 py-5 text-sm sm:grid-cols-2">
          <div>
            <p className="text-xs font-semibold text-ink-subtle uppercase">Customer</p>
            <p className="font-semibold">{o.customer_name}</p>
            <p>{o.customer_code}</p>
          </div>
          <div>
            <p className="text-xs font-semibold text-ink-subtle uppercase">
              {o.fulfilment === "collect" ? "Collect" : "Deliver to"}
            </p>
            <p>
              {o.fulfilment === "collect"
                ? "At the counter"
                : [o.delivery_label, o.delivery_address, o.delivery_town]
                    .filter(Boolean)
                    .join(" · ") || "—"}
            </p>
            {o.route_name && <p>Route {o.route_name}</p>}
          </div>
        </section>

        <table className="w-full border-collapse text-sm">
          <thead className="border-y border-line text-left text-xs font-semibold text-ink-subtle">
            <tr>
              <th scope="col" className="py-2 pr-3">
                #
              </th>
              <th scope="col" className="py-2 pr-3">
                Item
              </th>
              <th scope="col" className="py-2 pr-3">
                Batch · expiry
              </th>
              <th scope="col" className="py-2 text-right">
                Qty
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {lines.map((l) => {
              const batches = l.batches.filter((b) => b.packed + b.in_transit + b.delivered > 0);
              return (
                <tr key={l.line_no} data-testid="note-line" className="align-top">
                  <td className="py-2 pr-3">{l.line_no}</td>
                  <td className="py-2 pr-3">
                    {l.sku_label}
                    <span className="block text-xs text-ink-subtle">{l.stock_code}</span>
                  </td>
                  <td className="py-2 pr-3">
                    {batches.map((b) => (
                      <span key={b.batch_id} className="block">
                        {b.lot_number} · exp {formatDate(b.expires_on)}
                      </span>
                    ))}
                  </td>
                  <td className="py-2 text-right tabular-nums">
                    {goingOut(l) + l.delivered} {l.unit_code}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>

        {backordered.length > 0 && (
          <p className="mt-4 text-sm" data-testid="note-backorder">
            To follow:{" "}
            {backordered.map((l) => `${l.sku_label} ${l.backordered} ${l.unit_code}`).join("; ")}.
          </p>
        )}

        <section className="mt-10 grid gap-8 text-sm sm:grid-cols-2" aria-label="Signatures">
          <div>
            <p className="border-b border-ink pb-8" />
            <p className="mt-1 text-ink-muted">Received by (name and signature)</p>
          </div>
          <div>
            <p className="border-b border-ink pb-8" />
            <p className="mt-1 text-ink-muted">Date and stamp</p>
          </div>
        </section>
      </article>
    </div>
  );
}
