//! Procurement module frame: the app shell and a pill nav for purchase orders,
//! goods receipts, suppliers and the quarantine queue. Planning and purchase
//! requests are shown as coming later (they wait on increment 8).

import clsx from "clsx";
import { useEffect, useRef, type ReactNode } from "react";
import { ModuleNav, ModuleTab } from "../../layout/ModuleNav";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { NoAccess } from "../products/ProductsShell";
import { useProcurementAccess } from "./access";

export type ProcurementTab = "orders" | "receipts" | "suppliers" | "quarantine";

type TabPath =
  "/procurement" | "/procurement/receipts" | "/procurement/suppliers" | "/procurement/quarantine";

const TABS: Array<{ id: ProcurementTab; label: string; to: TabPath }> = [
  { id: "orders", label: "Purchase orders", to: "/procurement" },
  { id: "receipts", label: "Goods receipts", to: "/procurement/receipts" },
  { id: "suppliers", label: "Suppliers", to: "/procurement/suppliers" },
  { id: "quarantine", label: "Quarantine", to: "/procurement/quarantine" },
];

export function ProcurementShell({
  crumbs,
  tab,
  allow = false,
  children,
}: {
  crumbs?: Crumb[];
  tab?: ProcurementTab;
  /** Shows the page to someone without Procurement (an import's approver). */
  allow?: boolean;
  children: ReactNode;
}) {
  const access = useProcurementAccess();
  // On a phone the pills scroll sideways; bring the current one into view.
  const current = useRef<HTMLAnchorElement>(null);
  useEffect(() => {
    current.current?.scrollIntoView?.({ block: "nearest", inline: "center" });
  }, [tab]);
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Procurement", to: "/procurement" },
  ];
  return (
    <AppShell
      crumbs={crumbs ? [...all, ...crumbs] : all}
      subnav={
        access.read ? (
          <ModuleNav>
            <nav aria-label="Procurement" className="min-w-0 shrink-0">
              <ul className="flex items-stretch">
                <SoonPill>Planning</SoonPill>
                <SoonPill>Requests</SoonPill>
                {TABS.map((t) => (
                  <ModuleTab
                    key={t.id}
                    ref={tab === t.id ? current : undefined}
                    to={t.to}
                    active={tab === t.id}
                  >
                    {t.label}
                  </ModuleTab>
                ))}
              </ul>
            </nav>
          </ModuleNav>
        ) : undefined
      }
    >
      {access.read || allow ? children : <NoAccess what="Procurement" />}
    </AppShell>
  );
}

/** A screen that is planned but not built: visible, labelled, not clickable. */
function SoonPill({ children }: { children: ReactNode }) {
  return (
    <li className="flex shrink-0">
      <span
        aria-disabled="true"
        title="Coming later"
        className="inline-flex min-h-11 shrink-0 cursor-not-allowed items-center gap-1.5 border-b-2 border-transparent px-3 font-semibold whitespace-nowrap text-ink-subtle/70"
      >
        {children}
        <span className="rounded-full bg-line/60 px-1.5 py-0.5 text-[0.65rem] font-bold tracking-wide uppercase">
          Soon
        </span>
      </span>
    </li>
  );
}

export function Chip({ tone, children }: { tone: string; children: ReactNode }) {
  return <span className={clsx("chip shrink-0 px-2.5 py-0.5 text-xs", tone)}>{children}</span>;
}

/** A small "coming later" button: shows what the screen will offer without pretending it works. */
export function SoonButton({ children, hint }: { children: ReactNode; hint: string }) {
  return (
    <button
      type="button"
      disabled
      title={hint}
      className="btn btn-outline cursor-not-allowed gap-2 opacity-60"
    >
      {children}
      <span className="rounded-full bg-line/60 px-1.5 py-0.5 text-[0.65rem] font-bold tracking-wide uppercase">
        Soon
      </span>
    </button>
  );
}
