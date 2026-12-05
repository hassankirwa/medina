//! Products module frame: the app shell, the module's section nav (as in the
//! designs), the catalogue tools for stewards, and the permission checks every
//! screen uses.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { LayoutGrid, ShieldX } from "lucide-react";
import type { ReactNode } from "react";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { useCatalogueAccess, type CatalogueAccess } from "./access";
import type { RecordStatus } from "./api";
import { STATUS_LABEL, STATUS_TONE } from "./labels";

export type ProductsTab =
  | "browse"
  | "batches"
  | "lookup"
  | "prices"
  | "adjustments"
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
    show: (a) => a.adjust,
  },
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
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all}>
      {access.read && (
        <div className="mb-6 flex min-w-0 flex-col gap-2">
          <nav aria-label="Products sections" className="min-w-0">
            <ul className="flex min-w-0 items-center gap-1 overflow-x-auto pb-1">
              <li className="shrink-0">
                <Link
                  to="/workspace"
                  className="inline-flex min-h-11 items-center gap-2 rounded-control px-3 font-semibold whitespace-nowrap text-ink hover:bg-white/70"
                >
                  <LayoutGrid aria-hidden className="size-4" /> All modules
                </Link>
              </li>
              {PRODUCT_SECTIONS.filter((s) => s.show(access)).map((s) => (
                <SectionLink key={s.tab} to={s.to} active={tab === s.tab}>
                  {s.label}
                </SectionLink>
              ))}
            </ul>
          </nav>
          {(access.steward || importing) && (
            <nav aria-label="Catalogue tools" className="min-w-0">
              <ul className="flex min-w-0 flex-wrap items-center gap-1 text-sm">
                {access.steward && (
                  <SectionLink to="/products/catalogue" active={tab === "catalogue"} small>
                    Catalogue records
                  </SectionLink>
                )}
                {access.approve && (
                  <SectionLink to="/products/review" active={tab === "review"} small>
                    Review queue
                  </SectionLink>
                )}
                {importing && (
                  <SectionLink to="/products/import" active={tab === "import"} small>
                    Import
                  </SectionLink>
                )}
              </ul>
            </nav>
          )}
        </div>
      )}
      {access.read ? children : <NoAccess what="Products" />}
    </AppShell>
  );
}

function SectionLink({
  to,
  active,
  small,
  children,
}: {
  to: string;
  active: boolean;
  small?: boolean;
  children: ReactNode;
}) {
  return (
    <li className="shrink-0">
      <Link
        // Some sections are routed by their own screens, so the path is a plain string here.
        to={to as "/products"}
        aria-current={active ? "page" : undefined}
        className={clsx(
          "inline-flex shrink-0 items-center rounded-control font-semibold whitespace-nowrap transition",
          small ? "min-h-9 px-3" : "min-h-11 px-4",
          active
            ? "bg-gradient-to-b from-brand-500 to-brand-700 text-white shadow-sm"
            : small
              ? "text-brand-700 hover:bg-white/70"
              : "text-ink hover:bg-white/70 hover:text-brand-700",
        )}
      >
        {children}
      </Link>
    </li>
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
