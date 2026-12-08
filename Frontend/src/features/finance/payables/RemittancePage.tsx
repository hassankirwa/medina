//! A supplier's remittance advice as a printable page (plan `finance` phase 4.4): the same
//! facts as the PDF the API makes, laid out for A4 and the browser's print. Outside the app
//! frame so only the advice prints.

import { Link } from "@tanstack/react-router";
import { ArrowLeft, Printer } from "lucide-react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useCurrentMe } from "../../me/MeContext";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { RUN_ERROR, runAccess } from "./runs";
import { useRun } from "./runsApi";

export function RemittancePage({ runId, supplierId }: { runId: string; supplierId: string }) {
  const access = runAccess(useCurrentMe());
  const run = useRun(runId);
  if (!access.read) return <NoAccess what="Finance" />;
  if (run.isPending) return <Loading />;
  if (run.error) return <ErrorNotice error={run.error} friendly={RUN_ERROR} className="m-6" />;
  const r = run.data;
  const s = r.suppliers.find((x) => x.supplier_id === supplierId);
  const back = (
    <Link to="/finance/payment-runs/$runId" params={{ runId }} className="btn btn-outline">
      <ArrowLeft aria-hidden className="size-5" /> Back to {r.code}
    </Link>
  );
  if (!s || r.status !== "paid")
    return (
      <main className="mx-auto flex max-w-3xl flex-col gap-4 p-6">
        <p>{s ? RUN_ERROR.RUN_NOT_PAID : "This supplier isn't on the run."}</p>
        <div>{back}</div>
      </main>
    );

  const facts: Array<[string, string]> = [
    ["To", `${s.supplier_name} (${s.supplier_code})`],
    ["Payment run", r.code],
    ["Paid on", formatDate(r.pay_date)],
    ["Paid from", r.journal_name],
    ...(s.reference ? ([["Payment reference", s.reference]] as Array<[string, string]>) : []),
    ...(s.entry_code ? ([["Our reference", s.entry_code]] as Array<[string, string]>) : []),
  ];

  return (
    <main className="mx-auto flex max-w-3xl flex-col gap-6 bg-white p-6 text-ink print:max-w-none print:p-0">
      <div className="flex flex-wrap gap-2 print:hidden">
        {back}
        <button type="button" className="btn btn-primary" onClick={() => window.print()}>
          <Printer aria-hidden className="size-5" /> Print
        </button>
      </div>
      <header>
        <p className="text-lg font-bold">{r.organization_name}</p>
        <h1 className="text-3xl font-extrabold">Remittance advice</h1>
      </header>
      <dl className="grid grid-cols-[max-content_1fr] gap-x-6 gap-y-1">
        {facts.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-ink-subtle">{k}</dt>
            <dd className="font-semibold">{v}</dd>
          </div>
        ))}
      </dl>
      <table className="w-full border-collapse text-sm">
        <caption className="sr-only">Bills paid</caption>
        <thead>
          <tr className="border-b-2 border-ink text-left">
            <th scope="col" className="py-2 pr-3">
              Your invoice
            </th>
            <th scope="col" className="py-2 pr-3">
              Our bill
            </th>
            <th scope="col" className="py-2 pr-3">
              Invoice date
            </th>
            <th scope="col" className="py-2 text-right">
              Paid (KES)
            </th>
          </tr>
        </thead>
        <tbody>
          {s.bills.map((b) => (
            <tr key={b.bill_id} className="border-b border-line">
              <td className="py-2 pr-3">{b.supplier_invoice}</td>
              <td className="py-2 pr-3">{b.bill_code}</td>
              <td className="py-2 pr-3">{formatDate(b.bill_date)}</td>
              <td className="py-2 text-right tabular-nums">{amount(b.amount)}</td>
            </tr>
          ))}
        </tbody>
        <tfoot>
          <tr className="font-bold">
            <td colSpan={3} className="py-2 pr-3">
              Total paid
            </td>
            <td className="py-2 text-right tabular-nums">KES {amount(s.amount)}</td>
          </tr>
        </tfoot>
      </table>
      <p className="text-sm text-ink-subtle">
        Please allocate this payment to the invoices above. Questions: contact our finance office.
      </p>
    </main>
  );
}
