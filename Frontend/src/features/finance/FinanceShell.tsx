//! Finance module frame (designs F0, J1, J2): the app shell with the module's section tabs and
//! the permission check every screen shares. Finance, the director and the auditor read; only
//! finance posts and reverses. A branch counter (`finance.counter`) reaches only the counter
//! screens (design F5c), so those pass `counter`. Tabs appear as their screens are built (plan
//! `finance`).

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { financeAccess } from "./finance";
import { paymentAccess } from "./receipts/payments";

export type FinanceTab =
  "overview" | "journals" | "payments" | "statements" | "credit" | "bills" | "close" | "settings";

export function FinanceShell({
  crumbs,
  tab,
  counter = false,
  children,
}: {
  crumbs?: Crumb[];
  tab?: FinanceTab;
  /** A counter screen: open to whoever takes payments at a branch. */
  counter?: boolean;
  children: ReactNode;
}) {
  const me = useCurrentMe();
  const access = financeAccess(me);
  const atCounter = counter && paymentAccess(me).counterBranches.length > 0;
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Finance", to: access.read ? "/finance" : "/finance/counter" },
  ];
  const subnav =
    access.read || atCounter ? (
      <ModuleNav>
        <nav aria-label="Finance sections" className="min-w-0 shrink-0">
          <ul className="flex items-stretch">
            <ModuleTab to="/workspace">
              <LayoutGrid aria-hidden className="size-4" /> All modules
            </ModuleTab>
            {access.read ? (
              <>
                <ModuleTab to="/finance" active={tab === "overview"}>
                  Overview
                </ModuleTab>
                <ModuleTab to="/finance/payments" active={tab === "payments"}>
                  Payments
                </ModuleTab>
                <ModuleTab to="/finance/statements" active={tab === "statements"}>
                  Statements
                </ModuleTab>
                <ModuleTab to="/finance/ageing" active={tab === "credit"}>
                  Credit control
                </ModuleTab>
                <ModuleTab to="/finance/journals" active={tab === "journals"}>
                  Journals
                </ModuleTab>
                <ModuleTab to="/finance/bills" active={tab === "bills"}>
                  Bills
                </ModuleTab>
                <ModuleTab to="/finance/close" active={tab === "close"}>
                  Month end
                </ModuleTab>
                <ModuleTab to="/finance/settings/accounts" active={tab === "settings"}>
                  Settings
                </ModuleTab>
              </>
            ) : (
              <ModuleTab to="/finance/counter" active={tab === "payments"}>
                Counter receipt
              </ModuleTab>
            )}
          </ul>
        </nav>
      </ModuleNav>
    ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {access.read || atCounter ? children : <NoAccess what="Finance" />}
    </AppShell>
  );
}
