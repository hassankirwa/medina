//! Customers module frame (sales designs S1–S5): the app shell with the module's section
//! tabs, and the permission check every screen shares. Credit control shows to finance and
//! the director (BD-51). Price agreements show to those who read prices (manage, approve or
//! quote; BD-52). The Import tab shows to those who check or apply customer imports.

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { agreementAccess } from "./agreements";
import { creditAccess } from "./credit";
import { SalesShell } from "../sales/SalesShell";
import { useCustomersHost } from "./host";
import { customerAccess } from "./labels";

export type CustomersTab = "customers" | "credit" | "agreements" | "import";

export function CustomersShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: CustomersTab;
  children: ReactNode;
}) {
  const me = useCurrentMe();
  const host = useCustomersHost();
  const access = customerAccess(me);
  const credit = creditAccess(me);
  const agreements = agreementAccess(me);
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Customers", to: "/customers" },
  ];
  // The Sales module's Customers tab: the same screens in the Sales frame.
  if (host === "sales") {
    return (
      <SalesShell
        tab="customers"
        need="customers"
        crumbs={crumbs ? [{ label: "Customers", to: "/sales/customers" }, ...crumbs] : undefined}
      >
        {children}
      </SalesShell>
    );
  }
  const subnav = access.read ? (
    <ModuleNav>
      <nav aria-label="Customers sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          <ModuleTab to="/customers" active={tab === "customers"}>
            Customers
          </ModuleTab>
          {credit.detail && (
            <ModuleTab to="/customers/credit" active={tab === "credit"}>
              Credit control
            </ModuleTab>
          )}
          {agreements.read && (
            <ModuleTab to="/customers/agreements" active={tab === "agreements"}>
              Price agreements
            </ModuleTab>
          )}
          {(access.importStage || access.importApply) && (
            <ModuleTab to="/customers/import" active={tab === "import"}>
              Import
            </ModuleTab>
          )}
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {access.read ? children : <NoAccess what="Customers" />}
    </AppShell>
  );
}
