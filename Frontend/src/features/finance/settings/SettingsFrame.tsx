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

export type SettingsPage = "accounts" | "tax";

const PAGES: Array<{ id: SettingsPage; label: string; to: string }> = [
  { id: "accounts", label: "Account mapping", to: "/finance/settings/accounts" },
  { id: "tax", label: "Tax codes", to: "/finance/settings/tax" },
];

export function SettingsFrame({
  page,
  title,
  intro,
  children,
}: {
  page: SettingsPage;
  title: string;
  intro: string;
  children: ReactNode;
}) {
  const access = financeSettingsAccess(useCurrentMe());
  return (
    <FinanceShell tab="settings" crumbs={[{ label: "Settings" }, { label: title }]}>
      {!access.read ? (
        <NoAccess what="finance settings" />
      ) : (
        <div className="flex min-w-0 flex-col gap-6">
          <nav
            aria-label="Finance settings"
            className="flex flex-wrap gap-1.5 border-b border-line pb-3"
          >
            {PAGES.map((p) => (
              <Link
                key={p.id}
                to={p.to}
                aria-current={p.id === page ? "page" : undefined}
                className={clsx(
                  "inline-flex min-h-10 items-center rounded-control px-3.5 font-semibold transition",
                  p.id === page
                    ? "bg-brand-100 text-brand-700"
                    : "text-ink-muted hover:bg-white/80",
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
          <SampleBanner />
          {children}
        </div>
      )}
    </FinanceShell>
  );
}
