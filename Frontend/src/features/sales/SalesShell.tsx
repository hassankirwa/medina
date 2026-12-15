//! The Sales module frame (plan `sales-module-unified`, designs U1–U6): one module for the call
//! desk and the orders. The app shell in the soft look, crumbs "Workspace / Sales", and the
//! section tabs, each shown only when the user's rights allow it: My call desk, Sales orders,
//! Callbacks, Call history, Backorders, Customers. "Awaiting approval" is a status filter on
//! Sales orders, not a tab.

import {
  ClipboardList,
  History,
  LayoutGrid,
  Monitor,
  Package,
  PhoneCall,
  Users,
} from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { mayOpen, salesModuleOpen, salesTabs, type SalesNeed, type SalesTab } from "./salesTabs";

export function SalesShell({
  crumbs,
  tab,
  need = "orders",
  children,
}: {
  crumbs?: Crumb[];
  tab?: SalesTab;
  need?: SalesNeed;
  children: ReactNode;
}) {
  const me = useCurrentMe();
  const tabs = salesTabs(me);
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Sales", to: "/sales" },
  ];
  const icon = "size-[1.1rem]";
  const subnav = salesModuleOpen(tabs) ? (
    <ModuleNav variant="pill">
      <nav aria-label="Sales sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch gap-1">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className={icon} /> All modules
          </ModuleTab>
          <li aria-hidden className="mx-1 my-2.5 w-px shrink-0 bg-line" />
          {tabs.desk && (
            <ModuleTab to="/telesales" active={tab === "desk"}>
              <Monitor aria-hidden className={icon} /> My call desk
            </ModuleTab>
          )}
          {tabs.orders && (
            <ModuleTab to="/sales/orders" active={tab === "orders"}>
              <Package aria-hidden className={icon} /> Sales orders
            </ModuleTab>
          )}
          {tabs.callbacks && (
            <ModuleTab to="/telesales/callbacks" active={tab === "callbacks"}>
              <PhoneCall aria-hidden className={icon} /> Callbacks
            </ModuleTab>
          )}
          {tabs.history && (
            <ModuleTab to="/telesales/history" active={tab === "history"}>
              <History aria-hidden className={icon} /> Call history
            </ModuleTab>
          )}
          {tabs.backorders && (
            <ModuleTab to="/sales/backorders" active={tab === "backorders"}>
              <ClipboardList aria-hidden className={icon} /> Backorders
            </ModuleTab>
          )}
          {tabs.customers && (
            <ModuleTab to="/sales/customers" active={tab === "customers"}>
              <Users aria-hidden className={icon} /> Customers
            </ModuleTab>
          )}
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav} tone="soft">
      {mayOpen(tabs, need) ? children : <NoAccess what="Sales" />}
    </AppShell>
  );
}
