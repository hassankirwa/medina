//! An approved purchase order as the supplier's document (plan purchase-order-documents B.2,
//! E.3): the same content and branded look as the PDF (band, brand colour, striped rows,
//! watermark) on an A4 page. The browser prints it; Download PDF saves the server's PDF to
//! attach in WhatsApp or an email.

import { Link } from "@tanstack/react-router";
import { Download, Printer } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Spinner } from "../../components/Spinner";
import { Loading } from "../products/ProductsShell";
import {
  BRAND_FILL,
  BRAND_TITLE,
  BrandBand,
  BrandedArticle,
  STRIPED_ROW,
} from "../documents/Branded";
import { contactLine, useDocumentDetails } from "../sales/documentDetails";
import { useDownloadOrderPdf, useOrderDocument, type OrderDocument } from "./api";
import { day, money, qty } from "./labels";

export function OrderDocumentPage({ orderId }: { orderId: string }) {
  const doc = useOrderDocument(orderId);
  if (doc.isPending) return <Loading />;
  if (doc.error)
    return (
      <div className="mx-auto max-w-xl space-y-4 px-6 py-6">
        <ErrorNotice error={doc.error} />
        <Link to="/procurement/orders/$orderId" params={{ orderId }} className="btn btn-outline">
          Back to the order
        </Link>
      </div>
    );
  return <Document d={doc.data} />;
}

function Document({ d }: { d: OrderDocument }) {
  const pdf = useDownloadOrderPdf();
  const details = useDocumentDetails();
  const logo = d.organization.has_logo ? details.data?.logo : null;
  const org = d.organization;
  const r = "py-2 pr-3 text-right tabular-nums";
  const supplierLines = [
    `Supplier code ${d.supplier.code}`,
    d.supplier.address,
    d.supplier.phone && `Tel ${d.supplier.phone}`,
    d.supplier.email,
  ].filter(Boolean);
  const deliverLines = [
    org.name,
    d.deliver_to.address,
    d.deliver_to.phone && `Tel ${d.deliver_to.phone}`,
  ].filter(Boolean);
  return (
    <div className="min-h-dvh bg-white text-ink">
      <div className="mx-auto flex max-w-3xl flex-wrap justify-end gap-2 px-6 pt-6 print:hidden">
        <Link
          to="/procurement/orders/$orderId"
          params={{ orderId: d.id }}
          className="btn btn-outline"
        >
          Back to {d.number_label}
        </Link>
        <button
          type="button"
          className="btn btn-outline gap-2"
          disabled={pdf.isPending}
          onClick={() => pdf.mutate({ id: d.id, number: d.number })}
        >
          {pdf.isPending ? (
            <Spinner className="size-4" />
          ) : (
            <Download aria-hidden className="size-4" />
          )}{" "}
          Download PDF
        </button>
        <button type="button" className="btn btn-primary gap-2" onClick={() => window.print()}>
          <Printer aria-hidden className="size-4" /> Print
        </button>
      </div>
      <div className="mx-auto max-w-3xl px-6 print:hidden">
        <ErrorNotice error={pdf.error} />
      </div>
      <BrandedArticle
        aria-label={`Purchase order ${d.number_label}`}
        className="mx-auto max-w-3xl px-6 py-8 print:max-w-none print:p-0"
        color={details.data?.brand_color}
        logo={logo}
        watermark={details.data?.watermark}
      >
        <BrandBand
          testId="po-organization"
          name={org.name}
          logo={logo}
          lines={[org.address, contactLine(org)]}
        />
        <header className="flex flex-col gap-4 border-b border-line py-5 sm:flex-row sm:justify-between">
          <div className="text-sm">
            {org.registered_name && org.registered_name !== org.name && (
              <p className="font-semibold">{org.registered_name}</p>
            )}
            {org.kra_pin && <p>KRA PIN {org.kra_pin}</p>}
          </div>
          <div className="sm:text-right">
            <h1 className={`text-2xl font-extrabold tracking-tight ${BRAND_TITLE}`}>
              PURCHASE ORDER
            </h1>
            <p className="font-semibold" data-testid="po-number">
              {d.number_label}
            </p>
            <p className="text-sm text-ink-muted">Date approved: {day(d.approved_at)}</p>
            <p className="text-sm text-ink-muted">
              Expected delivery: {d.expected_on ? day(d.expected_on) : "as agreed"}
            </p>
          </div>
        </header>

        <section className="grid gap-4 py-5 text-sm sm:grid-cols-2">
          <div data-testid="po-supplier">
            <p className="text-xs font-semibold text-ink-subtle uppercase">Supplier</p>
            <p className="font-semibold">{d.supplier.name}</p>
            {supplierLines.map((l) => (
              <p key={l}>{l}</p>
            ))}
          </div>
          <div data-testid="po-deliver-to">
            <p className="text-xs font-semibold text-ink-subtle uppercase">Deliver to</p>
            <p className="font-semibold">{d.deliver_to.site_name}</p>
            {deliverLines.map((l) => (
              <p key={l}>{l}</p>
            ))}
          </div>
        </section>

        <div className="overflow-x-auto">
          <table aria-label="Order lines" className="w-full min-w-[34rem] border-collapse text-sm">
            <thead className={`text-left text-xs font-semibold ${BRAND_FILL}`}>
              <tr>
                <th scope="col" className="py-2 pr-3 pl-2">
                  #
                </th>
                <th scope="col" className="py-2 pr-3">
                  Item
                </th>
                <th scope="col" className="py-2 pr-3">
                  Supplier code
                </th>
                <th scope="col" className="py-2 pr-3">
                  Unit
                </th>
                <th scope="col" className="py-2 pr-3 text-right">
                  Qty
                </th>
                <th scope="col" className="py-2 pr-3 text-right">
                  Unit price
                </th>
                <th scope="col" className="py-2 pr-2 text-right">
                  Line total
                </th>
              </tr>
            </thead>
            <tbody>
              {d.lines.map((l) => (
                <tr key={l.line_no} className={STRIPED_ROW}>
                  <td className="py-2 pr-3 pl-2">{l.line_no}</td>
                  <td className="py-2 pr-3">
                    {l.sku_label}
                    <span className="block text-xs text-ink-subtle">{l.stock_code}</span>
                  </td>
                  <td className="py-2 pr-3">{l.supplier_item_code ?? ""}</td>
                  <td className="py-2 pr-3">{l.unit_code}</td>
                  <td className={r}>{qty(l.quantity)}</td>
                  <td className={r}>{money(l.unit_price)}</td>
                  <td className="py-2 pr-2 text-right tabular-nums">{money(l.line_total)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        <dl className="mt-4 flex flex-col gap-1 text-sm sm:items-end">
          <div
            className={`flex gap-4 rounded-control px-3 py-1.5 text-base font-bold ${BRAND_FILL}`}
          >
            <dt>Total (excl. VAT)</dt>
            <dd className="tabular-nums" data-testid="po-total">
              {money(d.total)}
            </dd>
          </div>
          {d.unpriced_lines > 0 && (
            <p className="text-xs text-ink-muted">
              {d.unpriced_lines === 1
                ? "1 line has no agreed price and is not in the total"
                : `${d.unpriced_lines} lines have no agreed price and are not in the total`}
            </p>
          )}
        </dl>

        {d.notes && (
          <section className="mt-6 text-sm">
            <p className="text-xs font-semibold text-ink-subtle uppercase">Notes</p>
            <p className="whitespace-pre-line">{d.notes}</p>
          </section>
        )}

        <footer className="mt-8 text-sm">
          {d.approved_by_name
            ? `Approved by ${d.approved_by_name} on ${day(d.approved_at)}`
            : "Approved"}
        </footer>
      </BrandedArticle>
    </div>
  );
}
