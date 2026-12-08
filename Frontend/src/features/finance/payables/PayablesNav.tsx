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
    <nav aria-label="Payables" className="flex flex-wrap gap-2">
      {LINKS.map((l) => (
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
