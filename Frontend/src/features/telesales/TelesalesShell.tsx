//! Telesales module frame (designs T1–T4): the app shell with the section tabs (Call desk,
//! Callbacks, Call history) and the access check every screen shares.

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { useCurrentMe } from "../me/MeContext";
import { NoAccess } from "../products/ProductsShell";
import { telesalesAccess } from "./telesales";

export type TelesalesTab = "desk" | "callbacks" | "history";

export function TelesalesShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: TelesalesTab;
  children: ReactNode;
}) {
  const access = telesalesAccess(useCurrentMe());
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Telesales", to: "/telesales" },
  ];
  const subnav = access.any ? (
    <ModuleNav>
      <nav aria-label="Telesales sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          <ModuleTab to="/telesales" active={tab === "desk"}>
            Call desk
          </ModuleTab>
          <ModuleTab to="/telesales/callbacks" active={tab === "callbacks"}>
            Callbacks
          </ModuleTab>
          <ModuleTab to="/telesales/history" active={tab === "history"}>
            Call history
          </ModuleTab>
        </ul>
      </nav>
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {access.any ? children : <NoAccess what="Telesales" />}
    </AppShell>
  );
}
