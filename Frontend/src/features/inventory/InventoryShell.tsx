//! Inventory module frame: how much we hold and where (plan `inventory-module`). Products
//! keeps the catalogue and prices; Warehouse keeps the floor work (pick, pack, receive).
//! The module shows to anyone who reads stock at a branch, works stock transfers or counts.

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCatalogueAccess, type CatalogueAccess } from "../products/access";
import { NoAccess } from "../products/ProductsShell";

export type InventoryTab =
  | "overview"
  | "stock"
  | "batches"
  | "movements"
  | "adjustments"
  | "transfers"
  | "stocktake"
  | "lookup";

interface Section {
  tab: InventoryTab;
  label: string;
  to: string;
  show: (a: CatalogueAccess) => boolean;
}

const INVENTORY_SECTIONS: Section[] = [
  { tab: "overview", label: "Overview", to: "/inventory", show: (a) => a.stock },
  { tab: "stock", label: "Stock on hand", to: "/inventory/stock", show: (a) => a.stock },
  {
    tab: "batches",
    label: "Batches & expiry",
    to: "/inventory/batches",
    show: (a) => a.stock && a.batches,
  },
  { tab: "movements", label: "Movements", to: "/inventory/movements", show: (a) => a.stock },
  { tab: "adjustments", label: "Adjustments", to: "/inventory/adjustments", show: (a) => a.stock },
  { tab: "transfers", label: "Transfers", to: "/inventory/transfers", show: (a) => a.transfers },
  { tab: "stocktake", label: "Stock take", to: "/inventory/stock-take", show: (a) => a.counts },
  { tab: "lookup", label: "Lookup", to: "/inventory/lookup", show: (a) => a.stock },
];

export function InventoryShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: InventoryTab;
  children: ReactNode;
}) {
  const access = useCatalogueAccess();
  const ok = access.stock || access.transfers || access.counts;
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Inventory", to: "/inventory" },
  ];
  const subnav = ok ? (
    <ModuleNav>
      <nav aria-label="Inventory sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          {INVENTORY_SECTIONS.filter((s) => s.show(access)).map((s) => (
            <ModuleTab key={s.tab} to={s.to} active={tab === s.tab}>
              {s.label}
            </ModuleTab>
          ))}
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {ok ? children : <NoAccess what="Inventory" />}
    </AppShell>
  );
}
