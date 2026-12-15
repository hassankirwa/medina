//! The invoice as a printable page (design F3p; plan `finance` phase 7.7), in the customer's
//! style (BD-58). Branded (plan purchase-order-documents E.3): the PDF's look, a band in the
//! brand colour with the logo, name, address and contacts, the title, table header and total
//! in the brand colour, striped rows, the issuing site and the faint logo watermark. Plain:
//! none of them, only the seller's registered name and KRA PIN in small print, as the law asks.
//! The browser prints it or saves it as a PDF; the PDF button gives the same.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Printer } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import {
  BRAND_FILL,
  BRAND_TITLE,
  BrandBand,
  BrandedArticle,
  STRIPED_ROW,
} from "../../documents/Branded";
import { contactLine, useDocumentDetails } from "../../sales/documentDetails";
import { amount } from "../finance";
import { INVOICE_ERROR, invoiceLabel, orderRef, vatByCode, type Invoice } from "./invoices";
import { useInvoice } from "./invoicesApi";

export function InvoicePrintPage({ invoiceId }: { invoiceId: string }) {
  const invoice = useInvoice(invoiceId);
  if (invoice.isPending) return <Loading />;
  if (invoice.error)
    return (
      <div className="mx-auto max-w-xl space-y-4 px-6 py-6">
        <ErrorNotice error={invoice.error} friendly={INVOICE_ERROR} />
        <Link to="/finance/invoices" className="btn btn-outline">
          Back to invoices
        </Link>
      </div>
    );
  return <Document i={invoice.data} />;
}

function Document({ i }: { i: Invoice }) {
  const me = useCurrentMe();
  const plain = i.document_style === "plain";
  const draft = i.status === "draft";
  // Plain invoices never show the document details.
  const details = useDocumentDetails(!plain).data;
  const brand = plain ? null : details;
  const r = "py-2 pr-3 text-right tabular-nums";
  return (
    <div className="min-h-dvh bg-white text-ink">
      <div className="mx-auto flex max-w-3xl flex-wrap justify-end gap-2 px-6 pt-6 print:hidden">
        <Link
          to="/finance/invoices/$invoiceId"
          params={{ invoiceId: i.id }}
          className="btn btn-outline"
        >
          Back to {invoiceLabel(i)}
        </Link>
        <button type="button" className="btn btn-primary" onClick={() => window.print()}>
          <Printer aria-hidden className="size-4" /> Print or save as PDF
        </button>
      </div>
      <BrandedArticle
        className="mx-auto max-w-3xl px-6 py-8 print:max-w-none print:p-0"
        data-style={plain ? "plain" : "branded"}
        color={brand?.brand_color}
        logo={brand?.logo}
        watermark={brand?.watermark}
      >
        {!plain && (
          <BrandBand
            testId="print-seller"
            name={me.organization.name}
            logo={brand?.logo}
            lines={[brand?.registered_address, contactLine(brand)]}
          />
        )}
        <header
          className={clsx(
            "flex flex-col gap-4 border-b border-line pb-5 sm:flex-row sm:justify-between",
            !plain && "pt-5",
          )}
        >
          {plain ? <div /> : <p className="text-sm text-ink-muted">Issued from {i.site_name}</p>}
          <div className="sm:text-right">
            <h1 className={clsx("text-2xl font-extrabold tracking-tight", !plain && BRAND_TITLE)}>
              {draft ? "Draft invoice" : "Tax invoice"}
            </h1>
            <p className="font-semibold">{draft ? "Not issued" : invoiceLabel(i)}</p>
            <p className="text-sm text-ink-muted">
              {formatDate(i.invoice_date)} · due {formatDate(i.due_date)}
            </p>
          </div>
        </header>

        <section className="grid gap-4 py-5 text-sm sm:grid-cols-2">
          <div>
            <p className="text-xs font-semibold text-ink-subtle uppercase">Bill to</p>
            <p className="font-semibold">{i.customer_name}</p>
            <p>{i.customer_code}</p>
            {i.customer_kra_pin && <p>KRA PIN {i.customer_kra_pin}</p>}
          </div>
          <div>
            <p className="text-xs font-semibold text-ink-subtle uppercase">Order</p>
            <p>{orderRef(i.order_number)}</p>
          </div>
        </section>

        <table className="w-full border-collapse text-sm">
          <thead
            className={clsx(
              "text-left text-xs font-semibold",
              plain ? "border-y border-line text-ink-subtle" : BRAND_FILL,
            )}
          >
            <tr>
              <th scope="col" className="py-2 pr-3 pl-2">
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
              <th scope="col" className="py-2 pr-3">
                Tax
              </th>
              <th scope="col" className="py-2 pr-2 text-right">
                Amount
              </th>
            </tr>
          </thead>
          <tbody className={clsx(plain && "divide-y divide-line")}>
            {i.lines.map((l) => (
              <tr key={l.line_no} data-testid="print-line" className={clsx(!plain && STRIPED_ROW)}>
                <td className="py-2 pr-3 pl-2">{l.line_no}</td>
                <td className="py-2 pr-3">{l.product_name}</td>
                <td className={r}>
                  {l.quantity} {l.unit_code}
                </td>
                <td className={r}>{amount(l.unit_price)}</td>
                <td className="py-2 pr-3 font-mono">{l.tax_code}</td>
                <td className="py-2 pr-2 text-right tabular-nums">{amount(l.net)}</td>
              </tr>
            ))}
          </tbody>
        </table>

        <section className="mt-4 grid gap-4 text-sm sm:grid-cols-2">
          <table className="w-full border-collapse">
            <caption className="text-left text-xs font-semibold text-ink-subtle uppercase">
              VAT by code
            </caption>
            <tbody>
              {vatByCode(i.lines).map((v) => (
                <tr key={v.code}>
                  <td className="py-0.5 font-mono">
                    {v.code}
                    {v.rate != null && ` ${v.rate}%`}
                  </td>
                  <td className="py-0.5 text-right tabular-nums">{amount(v.net)}</td>
                  <td className="py-0.5 text-right tabular-nums">{amount(v.vat)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <dl className="flex flex-col gap-1 sm:items-end">
            <div className="flex gap-4">
              <dt>Net</dt>
              <dd className="tabular-nums">{amount(i.net)}</dd>
            </div>
            <div className="flex gap-4">
              <dt>VAT</dt>
              <dd className="tabular-nums">{amount(i.vat)}</dd>
            </div>
            <div
              className={clsx(
                "flex gap-4 text-base font-bold",
                plain ? "border-t-2 border-ink pt-1" : `rounded-control px-3 py-1.5 ${BRAND_FILL}`,
              )}
            >
              <dt>Total KES</dt>
              <dd className="tabular-nums" data-testid="print-total">
                {amount(i.gross)}
              </dd>
            </div>
          </dl>
        </section>

        <footer className="mt-8 space-y-1 text-xs text-ink-muted" data-testid="print-small-print">
          {i.etims.enabled && (
            <p>
              eTIMS invoice: {i.etims.invoice_no ?? "pending"}
              {i.etims.cu_serial && ` · CU ${i.etims.cu_serial}`}
            </p>
          )}
          {i.seller_name && <p>Seller: {i.seller_name}</p>}
          {i.seller_kra_pin && <p>Seller KRA PIN: {i.seller_kra_pin}</p>}
        </footer>
      </BrandedArticle>
    </div>
  );
}
