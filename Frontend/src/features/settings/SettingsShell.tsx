//! The workspace Settings module (plan purchase-order-documents E.3): the app shell with the
//! module's sections. Documents is built; branches and locations and the other governed
//! settings come later and are listed so people know they are planned.

import { LayoutGrid } from "lucide-react";
import type { ReactNode } from "react";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";

export type SettingsSection = "documents" | "compliance" | "locations" | "payments" | "checker";

export function SettingsShell({
  section,
  crumbs = [],
  children,
}: {
  section: SettingsSection;
  crumbs?: Crumb[];
  children: ReactNode;
}) {
  const subnav = (
    <ModuleNav>
      <nav aria-label="Settings sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          <ModuleTab to="/settings/documents" active={section === "documents"}>
            Documents
          </ModuleTab>
          <ModuleTab to="/settings/compliance" active={section === "compliance"}>
            Compliance and codes
          </ModuleTab>
          <ModuleTab to="/settings/locations" active={section === "locations"}>
            Sites and locations
          </ModuleTab>
          <ModuleTab to="/settings/branch-payments" active={section === "payments"}>
            Branch payments
          </ModuleTab>
          <ModuleTab to="/settings/payment-checker" active={section === "checker"}>
            Payment checker
          </ModuleTab>
        </ul>
      </nav>
    </ModuleNav>
  );
  return (
    <AppShell
      crumbs={[
        { label: "Workspace", to: "/workspace" },
        { label: "Settings", to: "/settings" },
        ...crumbs,
      ]}
      subnav={subnav}
    >
      {children}
    </AppShell>
  );
}
