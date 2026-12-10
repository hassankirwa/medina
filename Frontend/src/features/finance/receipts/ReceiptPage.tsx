//! A payment receipt for an 80 mm till printer (design F5cr; plan `finance` phase 5.3):
//! organisation and branch, the receipt number and time, customer, method and reference, the
//! amount, who served. No accounting detail. Outside the app frame, so only the slip prints.

import { Link } from "@tanstack/react-router";
import { ArrowLeft, MessageCircle, Printer } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useCurrentMe } from "../../me/MeContext";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { amount } from "../finance";
import { PAYMENT_ERROR, paymentAccess } from "./payments";
import { usePayment } from "./paymentsApi";
import { receiptFacts, receiptTime, whatsAppLink } from "./receipt";

const RULE = "--------------------------------";

export function ReceiptPage({ paymentId }: { paymentId: string }) {
  const me = useCurrentMe();
  const access = paymentAccess(me);
  const payment = usePayment(paymentId);
  if (!access.read && access.counterBranches.length === 0) return <NoAccess what="Finance" />;
  if (payment.isPending) return <Loading />;
  if (payment.error)
    return <ErrorNotice error={payment.error} friendly={PAYMENT_ERROR} className="m-6" />;
  const p = payment.data;
  const org = me.organization.name;
  return (
    <main className="flex flex-col items-center gap-5 bg-surface p-6 print:bg-white print:p-0">
      <style>{"@page { size: 80mm auto; margin: 3mm; }"}</style>
      <div className="flex flex-wrap justify-center gap-2 print:hidden">
        <Link to="/finance/counter" className="btn btn-outline">
          <ArrowLeft aria-hidden className="size-5" /> Back to the counter
        </Link>
        <button type="button" className="btn btn-primary" onClick={() => window.print()}>
          <Printer aria-hidden className="size-5" /> Print
        </button>
        <a href={whatsAppLink(p, org)} target="_blank" rel="noreferrer" className="btn btn-outline">
          <MessageCircle aria-hidden className="size-5" /> WhatsApp
        </a>
      </div>
      <article
        aria-label={`Receipt ${p.code}`}
        className="w-[80mm] max-w-full bg-white px-4 py-5 font-mono text-[12px] leading-snug text-black shadow-card print:w-full print:px-0 print:py-0 print:shadow-none"
      >
        <header className="text-center">
          <p className="font-bold uppercase">{org}</p>
          <p>{p.branch_name}</p>
        </header>
        <p aria-hidden className="overflow-hidden text-center whitespace-nowrap">
          {RULE}
        </p>
        <h1 className="text-center font-bold">PAYMENT RECEIPT</h1>
        <p className="text-center font-bold">{p.code}</p>
        <p className="text-center">{receiptTime(p.recorded_at)}</p>
        <p aria-hidden className="overflow-hidden text-center whitespace-nowrap">
          {RULE}
        </p>
        <dl className="grid grid-cols-[auto_1fr] gap-x-2">
          {receiptFacts(p).map(([k, v]) => (
            <div key={k} className="contents">
              <dt>{k.padEnd(9, " ")}:</dt>
              <dd className="break-words">{v}</dd>
            </div>
          ))}
        </dl>
        <p aria-hidden className="overflow-hidden text-center whitespace-nowrap">
          {RULE}
        </p>
        <p className="flex justify-between text-[14px] font-bold">
          <span>AMOUNT</span>
          <span>KES {amount(p.amount)}</span>
        </p>
        <p aria-hidden className="overflow-hidden text-center whitespace-nowrap">
          {RULE}
        </p>
        {p.status === "reversed" && (
          <p className="text-center font-bold">REVERSED: {p.reverse_reason}</p>
        )}
        <p className="text-center">Served by {p.recorded_by_name}</p>
        <p className="mt-2 text-center">Thank you</p>
      </article>
    </main>
  );
}
