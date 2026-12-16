//! The order as a printable document (design O4 "PDF"): the browser prints it or saves it as
//! a PDF. A draft prints as a quotation at today's prices (BD-57); a confirmed order as an
//! order confirmation with its frozen prices. No cost is shown. A plain customer's document
//! (BD-58) carries no Medina name, site or contacts.

import { Link } from "@tanstack/react-router";
import { Printer } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useSalesOrder, type SalesOrder } from "./api";
import { usePlainDocuments } from "./documentStyle";
import { documentTitle, ORDER_ERROR, STATUS_LABEL } from "./orders";
import { SellerBlock } from "./SellerBlock";

export function PrintPage({ id }: { id: string }) {
  const order = useSalesOrder(id);
  if (order.isPending) return <Loading />;
  if (order.error)
    return (
      <div className="mx-auto max-w-xl space-y-4 px-6 py-6">
        <ErrorNotice error={order.error} friendly={ORDER_ERROR} />
        <Link to="/sales/orders" className="btn btn-outline">
          Back to orders
        </Link>
      </div>
    );
  return <Styled order={order.data} />;
}

function Styled({ order }: { order: SalesOrder }) {
  const style = usePlainDocuments(order.customer_id);
  if (style.pending) return <Loading />;
  return <Document order={order} plain={style.plain} />;
}

function Document({ order: o, plain }: { order: SalesOrder; plain: boolean }) {
  const me = useCurrentMe();
  const draft = o.status === "draft";
  const title = documentTitle(o);
  const today = new Date().toISOString().slice(0, 10);
  return (
    <div className="min-h-dvh bg-white text-ink">
      <div className="mx-auto flex max-w-3xl flex-wrap justify-end gap-2 px-6 pt-6 print:hidden">
        <Link to="/sales/orders/$orderId" params={{ orderId: o.id }} className="btn btn-outline">
          Back to {o.reference}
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
          {plain ? <div /> : <SellerBlock name={me.organization.name} site={o.site.name} />}
          <div className="sm:text-right">
            <h1 className="text-2xl font-extrabold tracking-tight">{title}</h1>
            <p className="font-semibold">{o.reference}</p>
            <p className="text-sm text-ink-muted">
              {formatDate(draft ? today : (o.confirmed_at ?? o.created_at))}
              {!draft && ` · ${STATUS_LABEL[o.status]}`}
            </p>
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
                ? plain
                  ? "Ready for collection"
                  : `At ${o.site.name}`
                : o.delivery
                  ? `${o.delivery.label} · ${o.delivery.address}`
                  : "—"}
            </p>
            {o.requested_delivery_on && <p>Requested {formatDate(o.requested_delivery_on)}</p>}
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
              <th scope="col" className="py-2 pr-3 text-right">
                Qty
              </th>
              <th scope="col" className="py-2 pr-3 text-right">
                Price
              </th>
              <th scope="col" className="py-2 text-right">
                Amount
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {o.lines.map((l) => {
              const pl = o.preview?.lines.find((x) => x.line_no === l.line_no);
              const price = draft ? pl?.unit_price : l.unit_price;
              const total = draft ? pl?.line_total : l.line_total;
              return (
                <tr key={l.line_no} data-testid="print-line">
                  <td className="py-2 pr-3">{l.line_no}</td>
                  <td className="py-2 pr-3">
                    {l.sku_label}
                    <span className="block text-xs text-ink-subtle">{l.stock_code}</span>
                  </td>
                  <td className="py-2 pr-3 text-right tabular-nums">
                    {l.quantity} {l.unit_code}
                  </td>
                  <td className="py-2 pr-3 text-right tabular-nums">
                    {price ? formatKes(price) : "—"}
                  </td>
                  <td className="py-2 text-right tabular-nums">{total ? formatKes(total) : "—"}</td>
                </tr>
              );
            })}
          </tbody>
          <tfoot>
            <tr className="border-t-2 border-ink">
              <td colSpan={4} className="py-1 pr-3 text-right">
                Subtotal
              </td>
              <td className="py-1 text-right tabular-nums">{formatKes(o.total)}</td>
            </tr>
            <tr>
              <td colSpan={4} className="py-1 pr-3 text-right">
                VAT
              </td>
              <td className="py-1 text-right tabular-nums" data-testid="print-vat">
                {formatKes(o.vat)}
              </td>
            </tr>
            <tr className="font-bold">
              <td colSpan={4} className="py-2 pr-3 text-right">
                Total incl. VAT
              </td>
              <td className="py-2 text-right tabular-nums" data-testid="print-total">
                {formatKes(o.total_with_vat)}
              </td>
            </tr>
          </tfoot>
        </table>

        <footer className="mt-6 space-y-1 text-sm text-ink-muted">
          {draft && <p>Prices are today&apos;s and may change until the order is confirmed.</p>}
          {o.note && <p>Note: {o.note}</p>}
        </footer>
      </article>
    </div>
  );
}
