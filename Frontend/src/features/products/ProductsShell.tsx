//! Products module frame: the app shell, the module's section nav (as in the
//! designs), the catalogue tools for catalogue editors, and the permission checks every
//! screen uses.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { LayoutGrid, ShieldX } from "lucide-react";
import type { ReactNode } from "react";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { ModuleNav, ModuleTab, ModuleTool } from "../../layout/ModuleNav";
import { useCatalogueAccess, type CatalogueAccess } from "./access";
import type { RecordStatus } from "./api";
import { STATUS_LABEL, STATUS_TONE } from "./labels";

export type ProductsTab =
  | "browse"
  | "batches"
  | "lookup"
  | "prices"
  | "adjustments"
  | "transfers"
  | "stocktake"
  | "categories"
  | "catalogue"
  | "review"
  | "import";

interface Section {
  tab: ProductsTab;
  label: string;
  to: string;
  show: (a: CatalogueAccess) => boolean;
}

/**
 * The module's sections, as in the designs. Batches & expiry and Stock
 * adjustments are screens of their own; Price lists, Stock take and Categories
 * & units hold a placeholder until their modules arrive.
 */
const PRODUCT_SECTIONS: Section[] = [
  { tab: "browse", label: "Products", to: "/products", show: () => true },
  {
    tab: "batches",
    label: "Batches & expiry",
    to: "/products/batches",
    show: (a) => a.stock && a.batches,
  },
  { tab: "lookup", label: "Lookup", to: "/products/lookup", show: (a) => a.stock },
  { tab: "prices", label: "Price lists", to: "/products/price-lists", show: () => true },
  {
    tab: "adjustments",
    label: "Stock adjustments",
    to: "/products/adjustments",
    show: (a) => a.stock,
  },
  { tab: "transfers", label: "Transfers", to: "/products/transfers", show: (a) => a.transfers },
  { tab: "stocktake", label: "Stock take", to: "/products/stock-take", show: () => true },
  {
    tab: "categories",
    label: "Categories & units",
    to: "/products/categories",
    show: () => true,
  },
];

export function ProductsShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: ProductsTab;
  children: ReactNode;
}) {
  const access = useCatalogueAccess();
  const importing = access.importStage || access.importApprove;
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Products", to: "/products" },
  ];
  const subnav = access.read ? (
    <ModuleNav>
      <nav aria-label="Products sections" className="min-w-0 shrink-0">
        <ul className="flex items-stretch">
          <ModuleTab to="/workspace">
            <LayoutGrid aria-hidden className="size-4" /> All modules
          </ModuleTab>
          {PRODUCT_SECTIONS.filter((s) => s.show(access)).map((s) => (
            <ModuleTab key={s.tab} to={s.to} active={tab === s.tab}>
              {s.label}
            </ModuleTab>
          ))}
        </ul>
      </nav>
      {(access.catalogueEditor || importing) && (
        <nav
          aria-label="Catalogue tools"
          className="ml-auto flex shrink-0 items-center border-l border-line pl-2"
        >
          <ul className="flex items-center gap-1">
            {access.catalogueEditor && (
              <ModuleTool to="/products/catalogue" active={tab === "catalogue"}>
                Catalogue records
              </ModuleTool>
            )}
            {access.approve && (
              <ModuleTool to="/products/review" active={tab === "review"}>
                Review queue
              </ModuleTool>
            )}
            {importing && (
              <ModuleTool to="/products/import" active={tab === "import"}>
                Import
              </ModuleTool>
            )}
          </ul>
        </nav>
      )}
    </ModuleNav>
  ) : undefined;
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all} subnav={subnav}>
      {access.read ? children : <NoAccess what="Products" />}
    </AppShell>
  );
}

export function NoAccess({ what }: { what: string }) {
  return (
    <div className="glass mx-auto max-w-lg px-6 py-8">
      <StatusScreen
        icon={ShieldX}
        tone="danger"
        title={`No access to ${what}`}
        actions={
          <Link to="/workspace" className="btn btn-primary w-full">
            Back to workspace
          </Link>
        }
      >
        <p>Your roles don&apos;t include this.</p>
        <p className="text-sm text-ink-subtle">Ask your administrator if you need it.</p>
      </StatusScreen>
    </div>
  );
}

export function StatusBadge({ status }: { status: RecordStatus }) {
  return (
    <span className={clsx("chip shrink-0 px-2.5 py-0.5 text-xs", STATUS_TONE[status])}>
      {STATUS_LABEL[status]}
    </span>
  );
}

export function Loading({ label = "Loading…" }: { label?: string }) {
  return (
    <p role="status" className="flex items-center justify-center gap-2 py-10">
      <Spinner className="size-5 text-brand-600" /> {label}
    </p>
  );
}

/** Label / value rows that stack on a phone. */
export function Facts({ rows }: { rows: Array<[string, ReactNode]> }) {
  return (
    <dl className="grid gap-x-6 gap-y-3 sm:grid-cols-[minmax(8rem,auto)_1fr]">
      {rows.map(([k, v]) => (
        <div key={k} className="contents">
          <dt className="text-sm font-semibold text-ink-subtle">{k}</dt>
          <dd className="-mt-2 text-ink sm:mt-0">{v ?? "—"}</dd>
        </div>
      ))}
    </dl>
  );
}

/** An honest "not yet" panel: the layout keeps its place, with no made-up figures. */
export function PhasePlaceholder({
  title,
  note,
  children,
  className,
}: {
  title?: string;
  note: string;
  children?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={clsx(
        "rounded-control border border-dashed border-brand-200 bg-white/50 px-4 py-4 text-sm",
        className,
      )}
    >
      {title && <p className="font-semibold text-ink">{title}</p>}
      <p className="text-ink-subtle">{note}</p>
      {children}
    </div>
  );
}
