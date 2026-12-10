//! The receivables documents under the Invoices tab (designs F1, F2, F4): deliveries ready to
//! invoice, invoices and credit notes. A sales supervisor sees credit notes only.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { useCurrentMe } from "../../me/MeContext";
import { invoiceAccess } from "./invoices";

export type InvoicesSection = "ready" | "invoices" | "credit";

const LINKS: Array<{ section: InvoicesSection; to: string; label: string; finance: boolean }> = [
  { section: "ready", to: "/finance/invoices/ready", label: "Ready to invoice", finance: true },
  { section: "invoices", to: "/finance/invoices", label: "Invoices", finance: true },
  { section: "credit", to: "/finance/credit-notes", label: "Credit notes", finance: false },
];

export function InvoicesNav({ current }: { current: InvoicesSection }) {
  const read = invoiceAccess(useCurrentMe()).read;
  const links = LINKS.filter((l) => read || !l.finance);
  if (links.length < 2) return null;
  return (
    <nav aria-label="Invoicing" className="flex flex-wrap gap-2">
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
