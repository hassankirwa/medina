//! Finance module frame (designs F0, J1, J2): the app shell with the module's section tabs and
//! the permission check every screen shares. Finance, the director and the auditor read; only
//! finance posts and reverses. Tabs appear as their screens are built (plan `finance`).

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { financeAccess } from "./finance";

export type FinanceTab = "overview" | "journals" | "bills" | "settings";

export function FinanceShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: FinanceTab;
  children: ReactNode;
}) {
  const access = financeAccess(useCurrentMe());
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Finance", to: "/finance" },
  ];
  const subnav = access.read ? (
    <ModuleNav>
      <nav aria-label="Finance sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          <ModuleTab to="/finance" active={tab === "overview"}>
            Overview
          </ModuleTab>
          <ModuleTab to="/finance/journals" active={tab === "journals"}>
            Journals
          </ModuleTab>
          <ModuleTab to="/finance/bills" active={tab === "bills"}>
            Bills
          </ModuleTab>
          <ModuleTab to="/finance/settings/accounts" active={tab === "settings"}>
            Settings
          </ModuleTab>
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {access.read ? children : <NoAccess what="Finance" />}
    </AppShell>
  );
}
