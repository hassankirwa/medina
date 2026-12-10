//! The payables sub-sections under the Bills tab (designs P1, P3, P4): bills, payment runs and
//! supplier ageing.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";

export type PayablesSection = "bills" | "runs" | "ageing";

const LINKS: Array<{ section: PayablesSection; to: string; label: string }> = [
  { section: "bills", to: "/finance/bills", label: "Bills" },
  { section: "runs", to: "/finance/payment-runs", label: "Payment runs" },
  { section: "ageing", to: "/finance/payables/ageing", label: "Supplier ageing" },
];

export function PayablesNav({ current }: { current: PayablesSection }) {
  return (
    <nav aria-label="Payables" className="flex flex-wrap gap-1.5 border-b border-line pb-3">
      {LINKS.map((l) => (
        <Link
          key={l.section}
          to={l.to}
          aria-current={l.section === current ? "page" : undefined}
          className={clsx(
            "inline-flex min-h-10 items-center rounded-control px-3.5 font-semibold transition",
            l.section === current
              ? "bg-brand-100 text-brand-700"
              : "text-ink-muted hover:bg-white/80",
          )}
        >
          {l.label}
        </Link>
      ))}
    </nav>
  );
}
