//! Finance → Settings frame (designs A3, A4): the module shell on its Settings tab, the two
//! settings screens as links, and the sample banner while BD-05 is open.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import type { ReactNode } from "react";
import { useCurrentMe } from "../../me/MeContext";
import { NoAccess } from "../../products/ProductsShell";
import { FinanceShell } from "../FinanceShell";
import { financeSettingsAccess } from "../finance";
import { SampleBanner } from "./GovernedSetting";

export type SettingsPage = "accounts" | "tax" | "invoicing" | "documents" | "credit" | "payments";

const PAGES: Array<{ id: SettingsPage; label: string; to: string }> = [
  { id: "accounts", label: "Account mapping", to: "/finance/settings/accounts" },
  { id: "tax", label: "Tax codes", to: "/finance/settings/tax" },
  { id: "invoicing", label: "Invoicing", to: "/finance/settings/invoicing" },
  // Moved to Settings → Documents (plan purchase-order-documents E.3).
  { id: "documents", label: "Document details", to: "/settings/documents" },
  { id: "credit", label: "Credit control", to: "/finance/settings/credit-control" },
  { id: "payments", label: "Branch payment accounts", to: "/finance/settings/payment-accounts" },
];

export function SettingsFrame({
  page,
  title,
  intro,
  sample = true,
  children,
}: {
  page: SettingsPage;
  title: string;
  intro: string;
  /** The BD-05 sample banner: tax and accounting values only. */
  sample?: boolean;
  children: ReactNode;
}) {
  const access = financeSettingsAccess(useCurrentMe());
  return (
    <FinanceShell tab="settings" crumbs={[{ label: "Settings" }, { label: title }]}>
      {!access.read ? (
        <NoAccess what="finance settings" />
      ) : (
        <div className="mx-auto flex max-w-5xl flex-col gap-6">
          <nav aria-label="Finance settings" className="flex flex-wrap gap-2">
            {PAGES.map((p) => (
              <Link
                key={p.id}
                to={p.to}
                aria-current={p.id === page ? "page" : undefined}
                className={clsx(
                  "chip px-3 py-1.5 text-sm font-semibold",
                  p.id === page ? "bg-brand-600 text-white" : "bg-line/60 text-ink",
                )}
              >
                {p.label}
              </Link>
            ))}
          </nav>
          <header>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{title}</h1>
            <p className="mt-1">{intro}</p>
          </header>
          {sample && <SampleBanner />}
          {children}
        </div>
      )}
    </FinanceShell>
  );
}
