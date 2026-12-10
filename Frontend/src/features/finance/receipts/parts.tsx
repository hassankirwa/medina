//! Pieces the payment screens share (designs F5, F5s, F6): the Payments sub-sections, the
//! status pill, and the collapsible Accounting panel (finance, the director, the auditor),
//! whose debit and credit totals sit side by side and must agree.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { useCurrentMe } from "../../me/MeContext";
import { amount } from "../finance";
import { Pill } from "../payables/Pill";
import {
  PAYMENT_STATUS_LABEL,
  PAYMENT_STATUS_TONE,
  cents,
  paymentAccess,
  plus,
  type PreviewLine,
} from "./payments";
import type { PaymentStatus } from "./paymentsApi";

export type ReceiptsSection =
  "payments" | "record" | "counter" | "opening" | "mpesa" | "bank" | "cheques";

const LINKS: Array<{ section: ReceiptsSection; to: string; label: string; finance: boolean }> = [
  { section: "payments", to: "/finance/payments", label: "Payments", finance: true },
  { section: "record", to: "/finance/payments/new", label: "Record payment", finance: true },
  { section: "counter", to: "/finance/counter", label: "Counter receipt", finance: false },
  { section: "mpesa", to: "/finance/matching/mpesa", label: "M-Pesa matching", finance: true },
  { section: "bank", to: "/finance/matching/bank", label: "Bank matching", finance: true },
  { section: "cheques", to: "/finance/cheques", label: "Cheques", finance: true },
  { section: "opening", to: "/finance/opening-invoices", label: "Opening invoices", finance: true },
];

export function ReceiptsNav({ current }: { current: ReceiptsSection }) {
  const access = paymentAccess(useCurrentMe());
  const links = LINKS.filter((l) =>
    l.section === "record"
      ? access.manage
      : l.section === "counter"
        ? access.counterBranches.length > 0 || access.manage
        : access.read,
  );
  if (links.length < 2) return null;
  return (
    <nav aria-label="Payments" className="flex flex-wrap gap-2">
      {links.map((l) => (
        <Link
          key={l.section}
          to={l.to}
          aria-current={l.section === current ? "page" : undefined}
          className={clsx(
            "inline-flex min-h-11 items-center rounded-control border px-4 text-sm font-semibold",
            l.section === current
              ? "border-brand-600 bg-brand-50 text-brand-700"
              : "border-line bg-white text-ink hover:border-brand-400",
          )}
        >
          {l.label}
        </Link>
      ))}
    </nav>
  );
}

export function PaymentPill({ status }: { status: PaymentStatus }) {
  return <Pill tone={PAYMENT_STATUS_TONE[status]}>{PAYMENT_STATUS_LABEL[status]}</Pill>;
}

/**
 * The Accounting panel: the entry's lines with debit and credit side by side, totals that must
 * agree ("Not balanced" in red when they don't). `title` names the entry or says it will post.
 */
export function AccountingPanel({
  lines,
  facts,
  status,
  open = false,
}: {
  lines: PreviewLine[];
  facts: Array<[string, string]>;
  /** "Will post", "Posted", "Reversed". */
  status: string;
  open?: boolean;
}) {
  const debit = plus(...lines.map((l) => l.debit ?? "0"));
  const credit = plus(...lines.map((l) => l.credit ?? "0"));
  const balanced = cents(debit) === cents(credit);
  return (
    <details open={open} className="glass px-5 py-4 sm:px-7">
      <summary className="flex cursor-pointer flex-wrap items-center gap-2 text-lg font-bold">
        Accounting
        <span className="chip bg-violet-50 px-2 py-0.5 text-xs font-bold text-violet-700">
          finance · director · auditor
        </span>
        <span className="text-sm font-normal text-ink-subtle">
          Account codes are samples, mapped in A3
        </span>
      </summary>
      <dl className="mt-3 flex flex-wrap gap-x-6 gap-y-1 text-sm">
        {facts.map(([k, v]) => (
          <div key={k} className="flex gap-2">
            <dt className="text-ink-subtle">{k}</dt>
            <dd className="font-semibold">{v}</dd>
          </div>
        ))}
        <div className="flex gap-2">
          <dt className="sr-only">Status</dt>
          <dd className="chip bg-brand-50 px-2 py-0.5 text-xs text-brand-700">{status}</dd>
        </div>
      </dl>
      <div className="mt-3 overflow-x-auto rounded-control border border-line bg-white">
        <table className="w-full min-w-[36rem] border-collapse text-sm">
          <caption className="sr-only">Entry lines</caption>
          <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
            <tr className="text-left">
              <th scope="col" className="px-3 py-2">
                Account
              </th>
              <th scope="col" className="px-3 py-2">
                Customer / supplier
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Debit
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Credit
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {lines.map((l, i) => (
              <tr key={i} className="align-top">
                <td className="px-3 py-2">{l.account}</td>
                <td className="px-3 py-2">
                  {l.partner ?? "—"}
                  {l.note && <span className="block text-xs text-ink-subtle">{l.note}</span>}
                </td>
                <td className="px-3 py-2 text-right tabular-nums">
                  {l.debit ? amount(l.debit) : ""}
                </td>
                <td className="px-3 py-2 text-right tabular-nums">
                  {l.credit ? amount(l.credit) : ""}
                </td>
              </tr>
            ))}
          </tbody>
          <tfoot>
            <tr className="border-t border-line font-semibold">
              <th scope="row" colSpan={2} className="px-3 py-2 text-left">
                Totals{" "}
                {balanced ? (
                  <span className="text-success">Balanced ✓</span>
                ) : (
                  <span className="text-danger">
                    Not balanced: debits KES {amount(debit)}, credits KES {amount(credit)}
                  </span>
                )}
              </th>
              <td className="px-3 py-2 text-right tabular-nums">KES {amount(debit)}</td>
              <td className="px-3 py-2 text-right tabular-nums">KES {amount(credit)}</td>
            </tr>
          </tfoot>
        </table>
      </div>
    </details>
  );
}
