//! Sales Orders module frame (designs O1–O6): the app shell with the module's section tabs
//! (Orders, Awaiting approval, Backorders) and the access check every screen shares.

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { salesAccess } from "./orders";

export type SalesTab = "orders" | "approval" | "backorders";

export function SalesShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: SalesTab;
  children: ReactNode;
}) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Sales Orders", to: "/sales/orders" },
  ];
  const subnav = access.read ? (
    <ModuleNav>
      <nav aria-label="Sales orders sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          <ModuleTab to="/sales/orders" active={tab === "orders"}>
            Orders
          </ModuleTab>
          <ModuleTab
            to="/sales/orders"
            search={{ status: "awaiting_approval" }}
            active={tab === "approval"}
          >
            Awaiting approval
          </ModuleTab>
          {access.backorders && (
            <ModuleTab to="/sales/backorders" active={tab === "backorders"}>
              Backorders
            </ModuleTab>
          )}
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {access.read ? children : <NoAccess what="Sales Orders" />}
    </AppShell>
  );
}
