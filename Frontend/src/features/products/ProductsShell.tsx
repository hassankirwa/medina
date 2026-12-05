//! Products module frame: the app shell, a pill nav for the module's screens, and
//! the permission checks every screen uses.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { ShieldX } from "lucide-react";
import type { ReactNode } from "react";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { AppShell, type Crumb } from "../../layout/AppShell";
import { useCatalogueAccess } from "./access";
import type { RecordStatus } from "./api";
import { STATUS_LABEL, STATUS_TONE } from "./labels";

type Tab = "browse" | "catalogue" | "review" | "import" | "batches" | "lookup";

export function ProductsShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: Tab;
  children: ReactNode;
}) {
  const access = useCatalogueAccess();
  const importing = access.importStage || access.importApprove;
  const batches = access.stock && access.batches;
  const all: Crumb[] = [
    { label: "Workspace", to: "/workspace" },
    { label: "Products", to: "/products" },
  ];
  return (
    <AppShell crumbs={crumbs ? [...all, ...crumbs] : all}>
      {(access.steward || importing || access.stock) && (
        <nav aria-label="Products" className="mb-6 flex justify-center">
          <ul className="glass inline-flex max-w-full min-w-0 gap-1 overflow-x-auto rounded-full p-1">
            <PillLink to="/products" active={tab === "browse"}>
              Browse
            </PillLink>
            {access.steward && (
              <PillLink to="/products/catalogue" active={tab === "catalogue"}>
                Catalogue
              </PillLink>
            )}
            {access.approve && (
              <PillLink to="/products/review" active={tab === "review"}>
                Review queue
              </PillLink>
            )}
            {importing && (
              <PillLink to="/products/import" active={tab === "import"}>
                Import
              </PillLink>
            )}
            {batches && (
              <PillLink to="/products/batches" active={tab === "batches"}>
                Batches &amp; expiry
              </PillLink>
            )}
            {access.stock && (
              <PillLink to="/products/lookup" active={tab === "lookup"}>
                Lookup
              </PillLink>
            )}
          </ul>
        </nav>
      )}
      {access.read ? children : <NoAccess what="Products" />}
    </AppShell>
  );
}

function PillLink({
  to,
  active,
  children,
}: {
  to:
    | "/products"
    | "/products/catalogue"
    | "/products/review"
    | "/products/import"
    | "/products/batches"
    | "/products/lookup";
  active: boolean;
  children: ReactNode;
}) {
  return (
    <li>
      <Link
        to={to}
        aria-current={active ? "page" : undefined}
        className={clsx(
          "inline-flex min-h-11 shrink-0 items-center rounded-full px-4 font-semibold transition sm:px-5",
          active
            ? "bg-gradient-to-b from-brand-500 to-brand-700 text-white shadow-sm"
            : "text-ink-muted hover:bg-brand-50 hover:text-brand-700",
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
