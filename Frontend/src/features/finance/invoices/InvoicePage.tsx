//! Finance → Invoices → One invoice (designs F3d draft, F3 issued; plan `finance` phase 7.7):
//! its lines, VAT by code and totals; the Accounting panel with the ledger entry (an issued
//! invoice is undone by reversing that entry); the eTIMS block when eTIMS is on; its credit
//! notes. Finance issues or cancels a draft. Anyone who reads it downloads the PDF or opens the
//! print page in the customer's style, and shares it by email or WhatsApp to the invoice contact.

import { Link } from "@tanstack/react-router";
import { Download, Mail, MessageCircle, Printer, ReceiptText, Send, X } from "lucide-react";
import { useState } from "react";
import { ApiError } from "../../../api/client";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount, financeAccess } from "../finance";
import { InvoiceWriteOffs } from "../credit/WriteOffPages";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { InvoicesNav } from "./InvoicesNav";
import {
  CREDIT_STATUS_LABEL,
  CREDIT_STATUS_TONE,
  INVOICE_ERROR,
  INVOICE_STATUS_LABEL,
  INVOICE_STATUS_TONE,
  REASON_LABEL,
  creditAccess,
  invoiceAccess,
  invoiceLabel,
  orderRef,
  paymentState,
  vatByCode,
  type Invoice,
} from "./invoices";
import {
  useCancelInvoice,
  useCreditNotes,
  useDownloadInvoicePdf,
  useInvoice,
  useIssueInvoice,
} from "./invoicesApi";

export function InvoicePage({ invoiceId }: { invoiceId: string }) {
  const invoice = useInvoice(invoiceId);
  return (
    <FinanceShell
      tab="invoices"
      credit
      crumbs={[
        { label: "Invoices", to: "/finance/invoices" },
        { label: invoice.data ? invoiceLabel(invoice.data) : "Invoice" },
      ]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <InvoicesNav current="invoices" />
        {invoice.isPending ? (
          <Loading />
        ) : invoice.error ? (
          <ErrorNotice error={invoice.error} friendly={INVOICE_ERROR} />
        ) : (
          <Detail i={invoice.data} />
        )}
      </div>
    </FinanceShell>
  );
}

function Detail({ i }: { i: Invoice }) {
  const me = useCurrentMe();
  const access = invoiceAccess(me);
  const credit = creditAccess(me);
  const draft = i.status === "draft";
  const paid = paymentState(i);
  const pdf = useDownloadInvoicePdf();
  const [dialog, setDialog] = useState<"issue" | "cancel" | null>(null);
  const plain = i.document_style === "plain";

  return (
    <>
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <h1 className="flex flex-wrap items-center gap-3 text-2xl font-extrabold tracking-tight sm:text-3xl">
            <span className="font-mono">{draft ? "Draft invoice" : invoiceLabel(i)}</span>
            <Pill tone={INVOICE_STATUS_TONE[i.status]}>{INVOICE_STATUS_LABEL[i.status]}</Pill>
            {paid && <Pill tone={paid.tone}>{paid.label}</Pill>}
          </h1>
          <p className="mt-1">
            {i.customer_name} · {i.customer_code}
            {plain && <span className="text-ink-subtle"> · plain documents</span>}
          </p>
        </div>
        <div className="text-right">
          <p className="text-xl font-bold tabular-nums">KES {amount(i.gross)}</p>
          {i.balance_due != null && (
            <p className="text-sm">
              Still due <strong className="tabular-nums">KES {amount(i.balance_due)}</strong>
            </p>
          )}
        </div>
      </header>

      <div className="flex flex-wrap gap-2">
        {draft && access.manage && (
          <>
            <button type="button" className="btn btn-primary" onClick={() => setDialog("issue")}>
              <Send aria-hidden className="size-4" /> Issue invoice
            </button>
            <button type="button" className="btn btn-outline" onClick={() => setDialog("cancel")}>
              <X aria-hidden className="size-4" /> Cancel draft
            </button>
          </>
        )}
        <button
          type="button"
          className="btn btn-outline"
          disabled={pdf.isPending}
          onClick={() => pdf.mutate({ id: i.id, code: i.code })}
        >
          {pdf.isPending ? <Spinner /> : <Download aria-hidden className="size-4" />} PDF
        </button>
        <Link
          to="/finance/invoices/$invoiceId/print"
          params={{ invoiceId: i.id }}
          className="btn btn-outline"
        >
          <Printer aria-hidden className="size-4" /> Print
        </Link>
        {!draft && i.share.email_link && (
          <a href={i.share.email_link} className="btn btn-outline">
            <Mail aria-hidden className="size-4" /> Email
          </a>
        )}
        {!draft && i.share.whatsapp_link && (
          <a
            href={i.share.whatsapp_link}
            target="_blank"
            rel="noreferrer"
            className="btn btn-outline"
          >
            <MessageCircle aria-hidden className="size-4" /> WhatsApp
          </a>
        )}
        {i.status === "issued" && credit.raise && (
          <Link
            to="/finance/credit-notes/new"
            search={{ invoice: i.id }}
            className="btn btn-outline"
          >
            <ReceiptText aria-hidden className="size-4" /> Raise credit note
          </Link>
        )}
      </div>
      {pdf.error && <ErrorNotice error={pdf.error} friendly={INVOICE_ERROR} />}
      {!draft && !i.share.email_link && !i.share.whatsapp_link && (
        <p className="text-sm text-ink-subtle">
          No contact on this customer receives invoices. Mark one in the customer&apos;s contacts to
          share from here.
        </p>
      )}
      {!draft && (i.share.email_link || i.share.whatsapp_link) && i.share.recipient_name && (
        <p className="text-sm text-ink-subtle">
          Shares go to {i.share.recipient_name}
          {i.share.email ? ` (${i.share.email})` : ""}. Attach the PDF to the message.
        </p>
      )}

      <section className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
        <dl className="grid gap-x-6 gap-y-2 text-sm sm:grid-cols-2">
          <Fact
            label="Order"
            value={
              <Link
                to="/sales/orders/$orderId"
                params={{ orderId: i.order_id }}
                className="font-mono"
              >
                {orderRef(i.order_number)}
              </Link>
            }
          />
          <Fact label="Site" value={i.site_name} />
          <Fact label="Invoice date" value={formatDate(i.invoice_date)} />
          <Fact label="Due" value={formatDate(i.due_date)} />
          {i.customer_kra_pin && <Fact label="Customer KRA PIN" value={i.customer_kra_pin} />}
          <Fact
            label="VAT rounding"
            value={i.rounding === "per_line" ? "Per line" : "Per invoice"}
          />
          {i.issued_at && <Fact label="Issued" value={formatDateTime(i.issued_at)} />}
          {i.cancel_reason && <Fact label="Cancelled because" value={`“${i.cancel_reason}”`} />}
        </dl>
        <Lines i={i} />
      </section>

      <div className="grid gap-5 md:grid-cols-2">
        <Accounting i={i} />
        {i.etims.enabled && <Etims i={i} />}
      </div>

      {!draft && <InvoiceCredits invoiceId={i.id} />}
      {!draft && i.code && financeAccess(me).read && (
        <InvoiceWriteOffs customerId={i.customer_id} document={i.code} />
      )}

      {dialog === "issue" && <IssueDialog i={i} onClose={() => setDialog(null)} />}
      {dialog === "cancel" && <CancelDialog i={i} onClose={() => setDialog(null)} />}
    </>
  );
}

function Fact({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className="flex gap-2">
      <dt className="text-ink-subtle">{label}</dt>
      <dd className="font-semibold">{value}</dd>
    </div>
  );
}

function Lines({ i }: { i: Invoice }) {
  const vat = vatByCode(i.lines);
  const r = "px-3 py-2 text-right tabular-nums";
  return (
    <div className="flex flex-col gap-4">
      <div className="overflow-x-auto rounded-card border border-line bg-white">
        <table className="w-full min-w-[44rem] border-collapse text-sm">
          <caption className="sr-only">Invoice lines</caption>
          <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
            <tr className="text-left">
              <th scope="col" className="px-3 py-2">
                #
              </th>
              <th scope="col" className="px-3 py-2">
                Item
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Qty
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Price
              </th>
              <th scope="col" className="px-3 py-2">
                Tax
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Net
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                VAT
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Gross
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {i.lines.map((l) => (
              <tr key={l.line_no} data-testid="invoice-line">
                <td className="px-3 py-2">{l.line_no}</td>
                <td className="px-3 py-2">{l.product_name}</td>
                <td className={r}>
                  {l.quantity} {l.unit_code}
                </td>
                <td className={r}>{amount(l.unit_price)}</td>
                <td className="px-3 py-2 font-mono">{l.tax_code}</td>
                <td className={r}>{amount(l.net)}</td>
                <td className={r}>{amount(l.vat)}</td>
                <td className={r}>{amount(l.gross)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="grid gap-4 sm:grid-cols-2">
        <table className="w-full border-collapse text-sm" data-testid="vat-by-code">
          <caption className="mb-1 text-left font-bold">VAT by code</caption>
          <thead className="text-xs font-semibold text-ink-subtle">
            <tr>
              <th scope="col" className="py-1 text-left">
                Code
              </th>
              <th scope="col" className="py-1 text-right">
                Net
              </th>
              <th scope="col" className="py-1 text-right">
                VAT
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {vat.map((v) => (
              <tr key={v.code}>
                <td className="py-1 font-mono">
                  {v.code}
                  {v.rate != null && ` · ${v.rate}%`}
                </td>
                <td className="py-1 text-right tabular-nums">{amount(v.net)}</td>
                <td className="py-1 text-right tabular-nums">{amount(v.vat)}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <dl className="flex flex-col gap-1 text-sm sm:items-end">
          <div className="flex gap-4">
            <dt className="text-ink-subtle">Net</dt>
            <dd className="tabular-nums">KES {amount(i.net)}</dd>
          </div>
          <div className="flex gap-4">
            <dt className="text-ink-subtle">VAT</dt>
            <dd className="tabular-nums">KES {amount(i.vat)}</dd>
          </div>
          <div className="flex gap-4 text-base font-bold">
            <dt>Total</dt>
            <dd className="tabular-nums" data-testid="invoice-total">
              KES {amount(i.gross)}
            </dd>
          </div>
        </dl>
      </div>
    </div>
  );
}

function Accounting({ i }: { i: Invoice }) {
  return (
    <section
      aria-labelledby="accounting-heading"
      className="glass flex flex-col gap-2 px-5 py-5 sm:px-7"
    >
      <h2 id="accounting-heading" className="text-lg font-bold">
        Accounting
      </h2>
      {i.entry_id && i.entry_code ? (
        <>
          <p className="text-sm">
            Posted as{" "}
            <Link
              to="/finance/journals/$entryId"
              params={{ entryId: i.entry_id }}
              className="font-mono font-semibold"
            >
              {i.entry_code}
            </Link>
            : the customer&apos;s account owes KES {amount(i.gross)}; sales KES {amount(i.net)}; VAT
            KES {amount(i.vat)}.
          </p>
          <p className="text-sm text-ink-subtle">
            {i.status === "reversed"
              ? "The entry was reversed: this invoice no longer counts."
              : "An issued invoice never changes. Credit it with a credit note, or reverse its entry to undo it."}
          </p>
        </>
      ) : (
        <p className="text-sm text-ink-subtle">
          {i.status === "cancelled"
            ? "Cancelled before issue: nothing was posted."
            : "Nothing is posted until the invoice is issued."}
        </p>
      )}
    </section>
  );
}

function Etims({ i }: { i: Invoice }) {
  const e = i.etims;
  return (
    <section
      aria-labelledby="etims-heading"
      className="glass flex flex-col gap-2 px-5 py-5 sm:px-7"
    >
      <h2 id="etims-heading" className="text-lg font-bold">
        eTIMS
      </h2>
      {e.invoice_no ? (
        <dl className="grid gap-1 text-sm">
          <Fact label="eTIMS invoice" value={e.invoice_no} />
          {e.cu_serial && <Fact label="CU serial" value={e.cu_serial} />}
          {e.signed_at && <Fact label="Signed" value={formatDateTime(e.signed_at)} />}
        </dl>
      ) : (
        <p className="text-sm text-ink-subtle">
          Pending: the invoice is sent to KRA once the eTIMS link is in place.
        </p>
      )}
    </section>
  );
}

function InvoiceCredits({ invoiceId }: { invoiceId: string }) {
  const notes = useCreditNotes({ invoice_id: invoiceId });
  const items = notes.data?.items ?? [];
  if (notes.isPending || notes.error || items.length === 0) return null;
  return (
    <section
      aria-labelledby="credits-heading"
      className="glass flex flex-col gap-2 px-5 py-5 sm:px-7"
    >
      <h2 id="credits-heading" className="text-lg font-bold">
        Credit notes
      </h2>
      <ul className="flex flex-col divide-y divide-line text-sm">
        {items.map((n) => (
          <li key={n.id} className="flex flex-wrap items-center justify-between gap-2 py-2">
            <Link to="/finance/credit-notes/$creditNoteId" params={{ creditNoteId: n.id }}>
              {n.code ?? "Draft credit note"}
            </Link>
            <span>{REASON_LABEL[n.reason]}</span>
            <span className="tabular-nums">KES {amount(n.gross)}</span>
            <Pill tone={CREDIT_STATUS_TONE[n.status]}>{CREDIT_STATUS_LABEL[n.status]}</Pill>
          </li>
        ))}
      </ul>
    </section>
  );
}

function IssueDialog({ i, onClose }: { i: Invoice; onClose: () => void }) {
  const issue = useIssueInvoice();
  const idem = useIdempotencyKey();
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Issue the invoice to ${i.customer_name}`}
      description={`It takes the next invoice number and posts KES ${amount(i.gross)} to the customer's account. It never changes after.`}
    >
      {issue.error && <ErrorNotice error={issue.error} friendly={INVOICE_ERROR} />}
      <div className="mt-4 flex flex-wrap justify-end gap-2">
        <button type="button" className="btn btn-ghost" onClick={onClose}>
          Back
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={issue.isPending}
          onClick={() =>
            issue.mutate(
              { id: i.id, expected_version: i.version, key: idem.key() },
              {
                onSuccess: () => {
                  idem.renew();
                  onClose();
                },
              },
            )
          }
        >
          {issue.isPending && <Spinner />} Issue invoice
        </button>
      </div>
    </Dialog>
  );
}

function CancelDialog({ i, onClose }: { i: Invoice; onClose: () => void }) {
  const cancel = useCancelInvoice();
  const idem = useIdempotencyKey();
  const [reason, setReason] = useState("");
  const errors =
    cancel.error instanceof ApiError && cancel.error.code === "VALIDATION_FAILED"
      ? fieldErrors(cancel.error.fields)
      : {};
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Cancel this draft"
      description="Its deliveries go back to Ready to invoice. Nothing was posted."
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          cancel.mutate(
            { id: i.id, expected_version: i.version, reason, key: idem.key() },
            {
              onSuccess: () => {
                idem.renew();
                onClose();
              },
            },
          );
        }}
      >
        <Field label="Why" hint="Up to 500 characters" error={errors.reason}>
          {(f) => (
            <textarea
              {...f}
              rows={3}
              maxLength={500}
              className={inputClass}
              value={reason}
              onChange={(e) => setReason(e.target.value)}
            />
          )}
        </Field>
        {cancel.error &&
          !(cancel.error instanceof ApiError && cancel.error.code === "VALIDATION_FAILED") && (
            <ErrorNotice error={cancel.error} friendly={INVOICE_ERROR} />
          )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Back
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={cancel.isPending || reason.trim() === ""}
          >
            {cancel.isPending && <Spinner />} Cancel draft
          </button>
        </div>
      </form>
    </Dialog>
  );
}
