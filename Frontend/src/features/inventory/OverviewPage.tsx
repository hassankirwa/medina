//! Inventory overview (/inventory?branch=): how much we hold and what needs attention,
//! over the user's branches or one. Figure cards link to the screen that lists them; below,
//! what needs action (reorder, expiry, quarantine), transfers on the way, the latest
//! movements at a site and the ledger check. Full width; the side column drops under the
//! main one below the xl breakpoint.

import { useQuery } from "@tanstack/react-query";
import { Link, Navigate, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import {
  AlertTriangle,
  ArrowLeftRight,
  CalendarClock,
  CheckCircle2,
  PackageX,
  ScanLine,
  ShieldAlert,
  SlidersHorizontal,
  Truck,
  type LucideIcon,
} from "lucide-react";
import type { ReactNode } from "react";
import { api, call, type ApiError, type Schemas } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { useCatalogueAccess } from "../products/access";
import { batchAccess } from "../products/batchesApi";
import { formatDateTime, formatQty } from "../products/labels";
import { formatKes, formatKesCompact } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { pickBranch, branchesWith, postingRef } from "../products/stockAdjust";
import { InventoryShell } from "./InventoryShell";
import { KIND_LABEL, KIND_TONE } from "./inventory";

type Overview = Schemas["InventoryOverviewDto"];
type PostingPage = Schemas["PostingPage"];
type Reconciliation = Schemas["ReconciliationDto"];

function useInventoryOverview(branchId?: string) {
  return useQuery<Overview, ApiError>({
    queryKey: ["stock", "inventory-overview", branchId ?? null],
    queryFn: () =>
      call(
        api.GET("/api/v1/inventory/overview", {
          params: { query: branchId ? { branch_id: branchId } : {} },
        }),
      ),
  });
}

function useRecentPostings(branchId: string | null) {
  return useQuery<PostingPage, ApiError>({
    queryKey: ["stock", "postings", branchId, "recent"],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/stock/postings", {
          params: { path: { branch_id: branchId ?? "" }, query: { limit: 8 } },
        }),
      ),
    enabled: !!branchId,
  });
}

function useReconciliation(branchId: string | null) {
  return useQuery<Reconciliation, ApiError>({
    queryKey: ["stock", "reconciliation", branchId],
    queryFn: () =>
      call(
        api.GET("/api/v1/branches/{branch_id}/stock/reconciliation", {
          params: { path: { branch_id: branchId ?? "" } },
        }),
      ),
    enabled: !!branchId,
    staleTime: 5 * 60_000,
  });
}

export function OverviewPage({ branch }: { branch?: string }) {
  const access = useCatalogueAccess();
  // Transfer-only users (no stock read) start at the screen they can use.
  if (!access.stock && access.transfers) return <Navigate to="/inventory/transfers" replace />;
  return (
    <InventoryShell tab="overview">
      <Overview branch={branch} />
    </InventoryShell>
  );
}

function Overview({ branch }: { branch?: string }) {
  const me = useCurrentMe();
  const { stockBranches } = batchAccess(me);
  const navigate = useNavigate();
  const overview = useInventoryOverview(branch);
  const scopeName = branch
    ? (stockBranches.find((b) => b.id === branch)?.name ?? "this branch")
    : "all your branches";

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
        <div className="min-w-0">
          <h1 className="text-3xl font-extrabold tracking-tight">Inventory</h1>
          <p className="mt-1">
            How much we hold and where, at {scopeName}. Picking, packing and receiving work lives in{" "}
            <Link to="/warehouse" className="link">
              Warehouse
            </Link>
            .
          </p>
        </div>
        {stockBranches.length > 1 && (
          <label className="flex flex-col gap-1 text-sm font-semibold text-ink-muted sm:items-end">
            Branch
            <select
              className="min-h-11 rounded-control border border-line bg-white px-3 font-medium text-ink"
              value={branch ?? ""}
              onChange={(e) =>
                void navigate({
                  to: "/inventory",
                  search: { branch: e.target.value || undefined },
                  replace: true,
                })
              }
            >
              <option value="">All my branches</option>
              {stockBranches.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.name}
                </option>
              ))}
            </select>
          </label>
        )}
      </div>

      {overview.isPending ? (
        <Loading />
      ) : overview.error ? (
        <ErrorNotice error={overview.error} />
      ) : (
        <Body o={overview.data} branch={branch} />
      )}
    </div>
  );
}

function Body({ o, branch }: { o: Overview; branch?: string }) {
  const access = useCatalogueAccess();
  const s = o.stock;
  const value = s.value;
  return (
    <>
      <ul
        aria-label="Stock figures"
        className="grid grid-cols-2 gap-px overflow-hidden rounded-lg border border-line bg-line md:grid-cols-3 2xl:grid-cols-6"
      >
        <Kpi
          label="SKUs in stock"
          value={formatQty(o.skus_in_stock)}
          note={`${formatQty(o.skus_reserved)} with reservations`}
          to={{ to: "/inventory/stock", search: { branch, status: "in_stock" } }}
        />
        <Kpi
          label="Below reorder level"
          value={formatQty(s.below_reorder)}
          tone={s.below_reorder > 0 ? "text-warning" : undefined}
          note="Top up from main or buy"
          to={{ to: "/inventory/stock", search: { branch, status: "below_reorder" } }}
        />
        <Kpi
          label="Out of stock"
          value={formatQty(s.out_of_stock)}
          tone={s.out_of_stock > 0 ? "text-danger" : undefined}
          note={
            s.without_sku > 0
              ? `${formatQty(s.without_sku)} ${s.without_sku === 1 ? "product has" : "products have"} no SKU`
              : "Nothing to sell"
          }
          to={{ to: "/inventory/stock", search: { branch, status: "out_of_stock" } }}
        />
        <Kpi
          label="Expiring in 30 days"
          value={s.expiring_within_30_days == null ? null : formatQty(s.expiring_within_30_days)}
          tone={(s.expiring_within_30_days ?? 0) > 0 ? "text-danger" : undefined}
          note={
            s.expiring_within_30_days == null
              ? "Needs batch access"
              : `${formatQty(s.expiring_in_31_to_90_days ?? 0)} more in 31–90 days`
          }
          to={
            access.batches
              ? { to: "/inventory/batches", search: { branch, view: "30" } }
              : undefined
          }
        />
        <Kpi
          label="Quarantine batches"
          value={s.quarantine_batches == null ? null : formatQty(s.quarantine_batches)}
          tone={(s.quarantine_batches ?? 0) > 0 ? "text-warning" : undefined}
          note={
            s.quarantine_batches == null
              ? "Needs batch access"
              : `${formatQty(o.damaged_batches ?? 0)} damaged · ${formatQty(s.expired_batches ?? 0)} expired`
          }
          to={
            access.batches
              ? { to: "/inventory/batches", search: { branch, view: "quarantine" } }
              : undefined
          }
        />
        <Kpi
          label="Stock value (cost)"
          value={value ? formatKesCompact(value.stock_value) : null}
          title={value ? formatKes(value.stock_value) : undefined}
          note={
            !value
              ? "Needs pricing access (finance)"
              : value.skus_without_cost > 0
                ? `${formatQty(value.skus_without_cost)} ${value.skus_without_cost === 1 ? "SKU has" : "SKUs have"} no cost yet`
                : "At weighted-average cost, excl. VAT"
          }
          small
        />
      </ul>

      <div className="grid min-w-0 gap-5 xl:grid-cols-[minmax(0,2fr)_minmax(20rem,1fr)]">
        <div className="flex min-w-0 flex-col gap-5">
          <Attention o={o} branch={branch} />
          <RecentMovements branch={branch} />
        </div>
        <aside className="flex min-w-0 flex-col gap-5">
          <Transfers o={o} />
          <Activity o={o} branch={branch} />
          <LedgerCheck branchIds={branch ? [branch] : o.stock_branch_ids} />
        </aside>
      </div>
    </>
  );
}

type KpiLink =
  | {
      to: "/inventory/stock";
      search: { branch?: string; status?: "in_stock" | "below_reorder" | "out_of_stock" };
    }
  | { to: "/inventory/batches"; search: { branch?: string; view?: "30" | "quarantine" } };

function Kpi({
  label,
  value,
  note,
  tone,
  title,
  small,
  to,
}: {
  label: string;
  value: string | null;
  note: ReactNode;
  tone?: string;
  title?: string;
  small?: boolean;
  to?: KpiLink;
}) {
  const body = (
    <>
      <span className="text-sm font-semibold">{label}</span>
      <span
        className={clsx(
          "font-extrabold",
          // Money stays whole: one size down on a phone, never cut at the card edge.
          small ? "text-xl break-words sm:py-0.5 sm:text-2xl" : "text-3xl",
          tone ?? "text-ink",
        )}
        title={title}
      >
        {value ?? "—"}
      </span>
      <span className="text-xs text-ink-subtle">{note}</span>
    </>
  );
  const cls = "flex h-full min-w-0 flex-col gap-1 bg-white px-4 py-4";
  return (
    <li className="min-w-0">
      {to ? (
        <Link {...to} className={clsx(cls, "transition hover:bg-brand-50")}>
          {body}
        </Link>
      ) : (
        <div className={cls}>{body}</div>
      )}
    </li>
  );
}

function Panel({
  title,
  icon: Icon,
  action,
  children,
}: {
  title: string;
  icon: LucideIcon;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-label={title} className="glass min-w-0 px-4 py-4 sm:px-5">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <h2 className="flex items-center gap-2 text-lg font-bold">
          <Icon aria-hidden className="size-5 text-brand-600" /> {title}
        </h2>
        {action}
      </div>
      {children}
    </section>
  );
}

function Attention({ o, branch }: { o: Overview; branch?: string }) {
  const access = useCatalogueAccess();
  const s = o.stock;
  const items: Array<{
    key: string;
    icon: LucideIcon;
    tone: string;
    text: string;
    link: ReactNode;
  }> = [];
  if ((s.expired_batches ?? 0) > 0)
    items.push({
      key: "expired",
      icon: PackageX,
      tone: "text-danger",
      text: `${formatQty(s.expired_batches!)} expired ${s.expired_batches === 1 ? "batch is" : "batches are"} still on hand. Write off or return to supplier.`,
      link: access.batches && (
        <Link to="/inventory/batches" search={{ branch, view: "expired" }} className="link">
          Review
        </Link>
      ),
    });
  if ((s.expiring_within_30_days ?? 0) > 0)
    items.push({
      key: "30",
      icon: CalendarClock,
      tone: "text-danger",
      text: `${formatQty(s.expiring_within_30_days!)} ${s.expiring_within_30_days === 1 ? "batch expires" : "batches expire"} within 30 days. Sell first or move to a busier branch.`,
      link: access.batches && (
        <Link to="/inventory/batches" search={{ branch, view: "30" }} className="link">
          See batches
        </Link>
      ),
    });
  if (s.out_of_stock > 0)
    items.push({
      key: "out",
      icon: AlertTriangle,
      tone: "text-danger",
      text: `${formatQty(s.out_of_stock)} ${s.out_of_stock === 1 ? "product is" : "products are"} out of stock.`,
      link: (
        <Link to="/inventory/stock" search={{ branch, status: "out_of_stock" }} className="link">
          See products
        </Link>
      ),
    });
  if (s.below_reorder > 0)
    items.push({
      key: "low",
      icon: AlertTriangle,
      tone: "text-warning",
      text: `${formatQty(s.below_reorder)} ${s.below_reorder === 1 ? "product is" : "products are"} below the reorder level.`,
      link: (
        <Link to="/inventory/stock" search={{ branch, status: "below_reorder" }} className="link">
          See products
        </Link>
      ),
    });
  if ((s.quarantine_batches ?? 0) > 0)
    items.push({
      key: "quarantine",
      icon: ShieldAlert,
      tone: "text-warning",
      text: `${formatQty(s.quarantine_batches!)} ${s.quarantine_batches === 1 ? "batch waits" : "batches wait"} in quarantine for a quality decision.`,
      link: (
        <Link to="/procurement/quarantine" className="link">
          Quarantine queue
        </Link>
      ),
    });

  return (
    <Panel title="Needs attention" icon={AlertTriangle}>
      {items.length === 0 ? (
        <p className="flex items-center gap-2 text-sm text-success">
          <CheckCircle2 aria-hidden className="size-5" /> Nothing needs attention right now.
        </p>
      ) : (
        <ul className="divide-y divide-line/70">
          {items.map((i) => (
            <li key={i.key} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2.5">
              <i.icon aria-hidden className={clsx("size-5 shrink-0", i.tone)} />
              <span className="min-w-0 flex-[1_1_16rem] text-ink">{i.text}</span>
              {i.link && <span className="text-sm font-semibold">{i.link}</span>}
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

function RecentMovements({ branch }: { branch?: string }) {
  const me = useCurrentMe();
  const readable = branchesWith(me, "inventory.stock.read");
  const site = pickBranch(readable, branch);
  const siteName = readable.find((b) => b.id === site)?.name;
  const recent = useRecentPostings(site);
  return (
    <Panel
      title={`Latest movements${siteName ? ` · ${siteName}` : ""}`}
      icon={ArrowLeftRight}
      action={
        <Link
          to="/inventory/movements"
          search={{ branch: site ?? undefined }}
          className="link text-sm"
        >
          All movements →
        </Link>
      }
    >
      {recent.isPending ? (
        <Loading />
      ) : recent.error ? (
        <ErrorNotice error={recent.error} />
      ) : recent.data.items.length === 0 ? (
        <p className="text-sm text-ink-subtle">No stock has moved here yet.</p>
      ) : (
        <ul className="divide-y divide-line/70">
          {recent.data.items.map((p) => (
            <li key={p.id} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2.5">
              <span className="w-16 shrink-0 font-bold text-ink">{postingRef(p.site_seq)}</span>
              <span className={clsx("chip shrink-0 px-2.5 py-0.5 text-xs", KIND_TONE[p.kind])}>
                {KIND_LABEL[p.kind]}
              </span>
              <span className="min-w-0 flex-[1_1_12rem] truncate text-sm text-ink">
                {p.skus.map((s) => s.label).join(", ")}
                {p.sku_count > p.skus.length && ` +${p.sku_count - p.skus.length} more`}
              </span>
              <time dateTime={p.posted_at} className="text-xs text-ink-subtle">
                {formatDateTime(p.posted_at)} · {p.posted_by_name}
              </time>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

function Transfers({ o }: { o: Overview }) {
  const t = o.transfers;
  const rows: Array<[string, number, "submitted" | "approved" | "dispatched"]> = [
    ["Waiting for approval", t.awaiting_approval, "submitted"],
    ["Approved, not sent", t.awaiting_dispatch, "approved"],
    ["On the way in", t.in_transit_in, "dispatched"],
    ["On the way out", t.in_transit_out, "dispatched"],
  ];
  return (
    <Panel
      title="Transfers"
      icon={Truck}
      action={
        <Link to="/inventory/transfers" className="link text-sm">
          All transfers →
        </Link>
      }
    >
      <ul className="grid grid-cols-2 gap-2">
        {rows.map(([label, n, status]) => (
          <li key={label}>
            <Link
              to="/inventory/transfers"
              search={{ status }}
              className="flex flex-col rounded-control border border-line bg-white px-3 py-2.5 transition hover:bg-brand-50"
            >
              <span
                className={clsx("text-2xl font-extrabold", n > 0 ? "text-brand-700" : "text-ink")}
              >
                {formatQty(n)}
              </span>
              <span className="text-xs text-ink-subtle">{label}</span>
            </Link>
          </li>
        ))}
      </ul>
    </Panel>
  );
}

function Activity({ o, branch }: { o: Overview; branch?: string }) {
  const access = useCatalogueAccess();
  return (
    <Panel title="Activity" icon={SlidersHorizontal}>
      <dl className="grid grid-cols-[1fr_auto] gap-y-2 text-sm">
        <dt>Postings in the last 7 days</dt>
        <dd className="text-right font-bold text-ink">{formatQty(o.postings_last_7_days)}</dd>
        <dt>Adjustments in the last 30 days</dt>
        <dd className="text-right font-bold text-ink">{formatQty(o.adjustments_last_30_days)}</dd>
      </dl>
      <div className="mt-3 flex flex-wrap gap-2">
        <Link to="/inventory/adjustments" search={{ branch }} className="btn btn-outline">
          <SlidersHorizontal aria-hidden className="size-4" /> Adjustments
        </Link>
        {access.stock && (
          <Link to="/inventory/lookup" className="btn btn-outline">
            <ScanLine aria-hidden className="size-4" /> Lookup
          </Link>
        )}
      </div>
    </Panel>
  );
}

/** Balances checked against the ledger, per branch in scope. */
function LedgerCheck({ branchIds }: { branchIds: string[] }) {
  const me = useCurrentMe();
  const names = new Map(me.branches.map((b) => [b.branch.id, b.branch.name]));
  return (
    <Panel title="Ledger check" icon={CheckCircle2}>
      <ul className="divide-y divide-line/70">
        {branchIds.map((id) => (
          <LedgerRow key={id} branchId={id} name={names.get(id) ?? "Branch"} />
        ))}
      </ul>
      <p className="mt-2 text-xs text-ink-subtle">
        Every balance is compared with the sum of its postings.
      </p>
    </Panel>
  );
}

function LedgerRow({ branchId, name }: { branchId: string; name: string }) {
  const r = useReconciliation(branchId);
  return (
    <li className="flex items-center justify-between gap-3 py-2 text-sm">
      <span className="font-semibold text-ink">{name}</span>
      {r.isPending ? (
        <span className="text-ink-subtle">Checking…</span>
      ) : r.error ? (
        <span className="text-danger">Could not check</span>
      ) : r.data.balanced ? (
        <span className="chip bg-success-50 px-2.5 py-0.5 text-xs text-success">Balanced</span>
      ) : (
        <span className="chip bg-danger-50 px-2.5 py-0.5 text-xs text-danger">
          {formatQty(r.data.differences.length)} differences · report it
        </span>
      )}
    </li>
  );
}
