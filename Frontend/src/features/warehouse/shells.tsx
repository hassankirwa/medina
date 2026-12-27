//! The Warehouse (designs W1–W3) and Dispatch & Delivery (D1–D4) module frames: the app shell
//! with each module's section tabs and the access check every screen shares.

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { putAwayAccess } from "./putAwayApi";
import { handlingAccess, scanAccess } from "./scanApi";
import { warehouseAccess } from "./warehouse";

export function WarehouseShell({
  crumbs,
  tab,
  allow,
  children,
}: {
  crumbs?: Crumb[];
  tab?: "board" | "receiving" | "scan" | "put-away" | "tasks" | "pick-bins" | "gaps";
  /** The screen's own access check, when it is not the board's (scanning, the gaps report). */
  allow?: boolean;
  children: ReactNode;
}) {
  const me = useCurrentMe();
  const access = warehouseAccess(me);
  const scan = scanAccess(me);
  const gaps = handlingAccess(me).read;
  const putAway = putAwayAccess(me);
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Warehouse", to: "/warehouse" },
  ];
  const ok = allow ?? access.sites.length > 0;
  const subnav = ok ? (
    <ModuleNav>
      <nav aria-label="Warehouse sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          <ModuleTab to="/warehouse" active={tab === "board"}>
            Board
          </ModuleTab>
          <ModuleTab to="/procurement/receipts" active={tab === "receiving"}>
            Goods receiving
          </ModuleTab>
          {scan.sites.length > 0 && (
            <ModuleTab to="/warehouse/scan" active={tab === "scan"}>
              Scan and do
            </ModuleTab>
          )}
          {putAway.sites.length > 0 && (
            <>
              <ModuleTab to="/warehouse/put-away" active={tab === "put-away"}>
                Put away
              </ModuleTab>
              <ModuleTab to="/warehouse/tasks" active={tab === "tasks"}>
                Tasks
              </ModuleTab>
            </>
          )}
          {putAway.binSites.length > 0 && (
            <ModuleTab to="/warehouse/pick-bins" active={tab === "pick-bins"}>
              Pick bins
            </ModuleTab>
          )}
          {gaps && (
            <ModuleTab to="/warehouse/product-gaps" active={tab === "gaps"}>
              Product gaps
            </ModuleTab>
          )}
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {ok ? children : <NoAccess what="the Warehouse" />}
    </AppShell>
  );
}

export function DispatchShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: "ready" | "runs";
  children: ReactNode;
}) {
  const access = warehouseAccess(useCurrentMe());
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Dispatch & Delivery", to: "/dispatch" },
  ];
  const ok = access.dispatchSites.length > 0;
  const subnav = ok ? (
    <ModuleNav>
      <nav aria-label="Dispatch sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          <ModuleTab to="/dispatch" active={tab === "ready"}>
            Ready to dispatch
          </ModuleTab>
          <ModuleTab to="/dispatch/runs" active={tab === "runs"}>
            Delivery runs
          </ModuleTab>
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {ok ? children : <NoAccess what="Dispatch & Delivery" />}
    </AppShell>
  );
}

/** A branch picker for screens that work at one site; nothing when the user has one. */
export function SitePicker({
  sites,
  value,
  onChange,
}: {
  sites: Array<{ id: string; name: string }>;
  value: string | undefined;
  onChange: (id: string) => void;
}) {
  if (sites.length < 2) return null;
  return (
    <select
      aria-label="Branch"
      className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200"
      value={value ?? ""}
      onChange={(e) => onChange(e.target.value)}
    >
      {sites.map((s) => (
        <option key={s.id} value={s.id}>
          {s.name}
        </option>
      ))}
    </select>
  );
}
