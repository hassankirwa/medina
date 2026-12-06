//! Products → Price lists (/products/price-lists?status=&branch=&level=&own=&below=&flagged=):
//! price change requests by status for finance and approvers, and what every site sells
//! at today (design screen B, BD-44). A branch sells at its own approved price where it has
//! one, else at the organization price; the main warehouse sells from the organization list.
//! Finance and approvers also see the branch cost (cost + transfer markup), the branch
//! minimum, markup and margin (BD-43); sales staff see the selling price and its source.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { FileSpreadsheet, Settings2 } from "lucide-react";
import { useState, type ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { formatDateTime } from "./labels";
import {
  usePriceChanges,
  usePriceList,
  type PriceLevel,
  type PriceListRow,
  type PriceSite,
} from "./pricingApi";
import {
  CHANGE_STATUS_TONE,
  CHANGE_TABS,
  type ChangeTab,
  type PriceListsSearch,
  LEVEL_LABEL,
  LEVELS,
  changeStatusLabel,
  priceChangeNumber,
  usePricingAccess,
} from "./pricingLabels";
import { formatMoney, formatPercent, needsOverride } from "./pricingMath";
import { Loading, NoAccess, ProductsShell } from "./ProductsShell";
import { formatDate } from "./stockLabels";

export function PriceListsPage(search: PriceListsSearch) {
  const { status } = search;
  const access = usePricingAccess();
  if (!access.prices) {
    return (
      <ProductsShell tab="prices" crumbs={[{ label: "Price lists" }]}>
        <NoAccess what="price lists" />
      </ProductsShell>
    );
  }
  return (
    <ProductsShell tab="prices" crumbs={[{ label: "Price lists" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-6">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Price lists</h1>
            <p className="mt-1">
              Selling prices per sale unit, excluding VAT. A price changes only through an approved
              price change request.
            </p>
          </div>
          <div className="flex shrink-0 flex-wrap gap-2">
            <Link
              to="/products/price-lists/import"
              search={search.branch ? { branch: search.branch } : {}}
              className="btn btn-outline"
            >
              <FileSpreadsheet aria-hidden className="size-5" /> Import &amp; export
            </Link>
            {access.changes && (
              <Link to="/products/price-lists/settings" className="btn btn-outline">
                <Settings2 aria-hidden className="size-5" /> Pricing settings
              </Link>
            )}
          </div>
        </header>
        {access.changes && <PriceChanges tab={status ?? "submitted"} search={search} />}
        <BranchPriceList search={search} />
      </div>
    </ProductsShell>
  );
}

const PAGE = 20;

function PriceChanges({ tab, search }: { tab: ChangeTab; search: PriceListsSearch }) {
  const [limit, setLimit] = useState(PAGE);
  const changes = usePriceChanges({ ...(tab === "all" ? {} : { status: tab }), limit });
  const items = changes.data?.items ?? [];
  const label = CHANGE_TABS.find((t) => t.tab === tab)?.label ?? "";
  return (
    <section
      aria-labelledby="changes-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-col gap-1">
        <h2 id="changes-heading" className="text-xl font-bold">
          Price changes
        </h2>
        <p className="text-sm">
          New requests start from a product&apos;s page, from a row below (Set branch price or
          Change list price), or from an edited export under Import &amp; export.
        </p>
      </div>
      <nav aria-label="Price change status" className="min-w-0">
        <ul className="flex gap-1.5 overflow-x-auto pb-1">
          {CHANGE_TABS.map((t) => (
            <li key={t.tab} className="shrink-0">
              <Link
                to="/products/price-lists"
                search={{ ...search, status: t.tab === "submitted" ? undefined : t.tab }}
                replace
                aria-current={t.tab === tab ? "page" : undefined}
                className={clsx(
                  "inline-flex min-h-9 items-center rounded-full px-3.5 text-sm font-semibold whitespace-nowrap",
                  t.tab === tab
                    ? "bg-brand-600 text-white"
                    : "bg-white/70 text-ink hover:text-brand-700",
                )}
              >
                {t.label}
              </Link>
            </li>
          ))}
        </ul>
      </nav>
      {changes.isPending ? (
        <Loading />
      ) : changes.error ? (
        <ErrorNotice error={changes.error} />
      ) : items.length === 0 ? (
        <p>
          {tab === "all" ? "No price change requests yet." : `Nothing in ${label.toLowerCase()}.`}
        </p>
      ) : (
        <>
          <ul aria-label="Price change requests" className="flex flex-col divide-y divide-line">
            {items.map((c) => (
              <li key={c.id}>
                <Link
                  to="/products/price-changes/$priceChangeId"
                  params={{ priceChangeId: c.id }}
                  className="grid gap-1 py-3 text-ink hover:text-brand-700 sm:grid-cols-[7rem_minmax(0,1fr)_auto] sm:items-center sm:gap-4"
                >
                  <span className="font-bold">{priceChangeNumber(c.number)}</span>
                  <span className="min-w-0">
                    <span className="block font-semibold break-words">
                      {c.product_label ?? `${c.sku_count} products · imported`}
                    </span>
                    <span className="block text-sm text-ink-subtle">
                      {c.branch ? `${c.branch.name} only` : "Organization list"} ·{" "}
                      {c.stock_code ? `${c.stock_code} · ` : ""}
                      {c.line_count} {c.line_count === 1 ? "price" : "prices"} · effective{" "}
                      {formatDate(c.effective_from)} · by {c.created_by_name},{" "}
                      {formatDateTime(c.created_at)}
                    </span>
                  </span>
                  <span
                    className={clsx(
                      "chip w-fit px-2.5 py-0.5 text-xs",
                      CHANGE_STATUS_TONE[c.status],
                    )}
                  >
                    {changeStatusLabel(c, changes.data?.as_of ?? c.effective_from)}
                  </span>
                </Link>
              </li>
            ))}
          </ul>
          {changes.data?.next_before != null && limit < 200 && (
            <button
              type="button"
              className="btn btn-outline w-full sm:w-auto"
              disabled={changes.isFetching}
              onClick={() => setLimit((l) => Math.min(200, l + PAGE))}
            >
              {changes.isFetching ? "Loading…" : "Show older"}
            </button>
          )}
        </>
      )}
    </section>
  );
}

const LIST_PAGE = 50;

/** A setting's percentage without trailing zeros: "2%", "12.5%". */
function settingPercent(v: string | null | undefined): string {
  return formatPercent(v, { places: 2 }).replace(/\.?0+%$/, "%");
}

/** "Mombasa branch (MSA)". */
function siteLabel(b: PriceSite): string {
  return `${b.name} (${b.code})`;
}

function BranchPriceList({ search }: { search: PriceListsSearch }) {
  const access = usePricingAccess();
  const [limit, setLimit] = useState(LIST_PAGE);
  const level: PriceLevel = search.level ?? "wholesale";
  const list = usePriceList({
    branch_id: search.branch,
    level,
    branch_only: search.own || undefined,
    below_minimum: (access.cost && search.below) || undefined,
    margin_flagged: (access.cost && search.flagged) || undefined,
    limit,
  });
  const page = list.data;
  const sites = page?.sites ?? [];
  const site = sites.find((s) => s.branch_id === search.branch);
  const settings = page?.settings;
  const to = (patch: Partial<PriceListsSearch>) => ({ ...search, ...patch });
  const filters: Array<{ key: "own" | "below" | "flagged"; label: string; count: number }> = [
    { key: "own", label: "Branch prices only", count: page?.counts.branch_prices ?? 0 },
  ];
  if (access.cost) {
    filters.push(
      { key: "below", label: "Below minimum", count: page?.counts.below_minimum ?? 0 },
      { key: "flagged", label: "Margin flagged", count: page?.counts.margin_flagged ?? 0 },
    );
  }
  const filtered = !!(search.own || search.below || search.flagged);
  const noOwnPrices =
    !!site && !site.is_main_warehouse && search.own && !search.below && !search.flagged;

  return (
    <section aria-labelledby="list-heading" className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
      <div className="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
        <div className="flex min-w-0 flex-col gap-1">
          <h2 id="list-heading" className="text-xl font-bold">
            Prices by branch
          </h2>
          <p className="text-sm">
            Each branch sells from the organization price list unless it has its own approved branch
            price. All amounts in KES, excluding VAT.
          </p>
        </div>
        <span
          className={clsx(
            "chip w-fit shrink-0 px-2.5 py-0.5 text-xs",
            access.cost ? "bg-brand-50 text-brand-700" : "bg-warning-50 text-warning",
          )}
        >
          {access.cost ? "Finance & approver view" : "Sales view · cost hidden"}
        </span>
      </div>
      {access.cost && settings && (
        <ul aria-label="From pricing settings" className="flex flex-wrap gap-2 text-xs">
          <SettingChip>
            {settingPercent(settings.min_markup_main_to_branch)} transfer markup
          </SettingChip>
          <SettingChip>
            {settingPercent(settings.min_markup_branch_selling)} minimum branch{" "}
            {settings.markup_basis}
          </SettingChip>
          <SettingChip>
            Margin under {settingPercent(settings.margin_flag_below)} flagged
          </SettingChip>
        </ul>
      )}
      <div className="flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between">
        <Segmented label="Branch">
          <SegmentLink active={!search.branch} search={to({ branch: undefined })}>
            All branches
          </SegmentLink>
          {sites.map((s) => (
            <SegmentLink
              key={s.branch_id}
              active={search.branch === s.branch_id}
              search={to({ branch: s.branch_id })}
            >
              {s.name}
            </SegmentLink>
          ))}
        </Segmented>
        <Segmented label="Price level">
          {LEVELS.map((l) => (
            <SegmentLink
              key={l}
              active={level === l}
              search={to({ level: l === "wholesale" ? undefined : l })}
            >
              {LEVEL_LABEL[l]}
            </SegmentLink>
          ))}
        </Segmented>
      </div>
      <ul aria-label="Filters" className="flex flex-wrap gap-2">
        {filters.map((f) => {
          const on = !!search[f.key];
          return (
            <li key={f.key}>
              <Link
                to="/products/price-lists"
                search={to({ [f.key]: on ? undefined : true })}
                replace
                aria-pressed={on}
                className={clsx(
                  "inline-flex min-h-10 items-center gap-1.5 rounded-full border px-3.5 text-sm font-semibold",
                  on
                    ? "border-brand-600 bg-brand-50 text-brand-700"
                    : "border-line bg-white text-ink hover:text-brand-700",
                )}
              >
                {f.label} <span className="font-normal text-ink-subtle">({f.count})</span>
              </Link>
            </li>
          );
        })}
      </ul>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} />
      ) : !page || page.items.length === 0 ? (
        <div className="rounded-card border border-dashed border-line bg-white/60 px-5 py-6 text-center">
          <p className="font-semibold">
            {noOwnPrices
              ? `${site!.name} uses the organization price list for every product`
              : filtered
                ? "No prices match these filters"
                : "No approved prices yet"}
          </p>
          <p className="mt-1 text-sm text-ink-subtle">
            {noOwnPrices
              ? `No branch prices are set at ${LEVEL_LABEL[level].toLowerCase()}. ${site!.name} sells every product at the organization price until a branch price is approved.`
              : filtered
                ? "Clear a filter or pick another branch."
                : "A price appears here once its price change request is approved."}
          </p>
        </div>
      ) : (
        <>
          {access.cost ? (
            <FinanceRows
              rows={page.items}
              manage={access.manage}
              settingsMinimum={settings?.min_markup_branch_selling}
            />
          ) : (
            <SalesRows rows={page.items} level={level} />
          )}
          <p className="text-sm text-ink-subtle">
            {page.items.length} of {page.total} {page.total === 1 ? "price" : "prices"} ·{" "}
            {LEVEL_LABEL[level].toLowerCase()} · as of {formatDate(page.as_of)}
            {!access.cost && " · cost, markup and margin are visible to finance and approvers only"}
          </p>
          {page.next_offset != null && limit < 200 && (
            <button
              type="button"
              className="btn btn-outline w-full sm:w-auto"
              disabled={list.isFetching}
              onClick={() => setLimit((l) => Math.min(200, l + LIST_PAGE))}
            >
              {list.isFetching ? "Loading…" : "Show more"}
            </button>
          )}
        </>
      )}
    </section>
  );
}

function SettingChip({ children }: { children: ReactNode }) {
  return (
    <li className="chip bg-white/80 px-2.5 py-1 text-ink-subtle">
      <span className="font-semibold text-ink">{children}</span> · from pricing settings
    </li>
  );
}

function Segmented({ label, children }: { label: string; children: ReactNode }) {
  return (
    <nav aria-label={label} className="min-w-0">
      <ul className="flex w-fit max-w-full gap-1 overflow-x-auto rounded-control bg-white/70 p-1">
        {children}
      </ul>
    </nav>
  );
}

function SegmentLink({
  active,
  search,
  children,
}: {
  active: boolean;
  search: PriceListsSearch;
  children: ReactNode;
}) {
  return (
    <li className="shrink-0">
      <Link
        to="/products/price-lists"
        search={search}
        replace
        aria-current={active ? "true" : undefined}
        className={clsx(
          "inline-flex min-h-9 items-center rounded-control px-3.5 text-sm font-semibold whitespace-nowrap",
          active ? "bg-brand-600 text-white" : "text-ink hover:text-brand-700",
        )}
      >
        {children}
      </Link>
    </li>
  );
}

function ProductCell({ r }: { r: PriceListRow }) {
  return (
    <Link
      to="/products/p/$productId"
      params={{ productId: r.product_id }}
      search={{ tab: "pricing" }}
      className="min-w-0 font-semibold break-words text-ink hover:text-brand-700"
    >
      {r.product_label}
      <span className="block text-xs font-normal text-ink-subtle">
        {r.stock_code} · per {r.unit_code}
      </span>
    </Link>
  );
}

function SourceChip({ r }: { r: PriceListRow }) {
  return (
    <span
      className={clsx(
        "chip w-fit px-2.5 py-0.5 text-xs whitespace-nowrap",
        r.source === "branch" ? "bg-brand-600 text-white" : "bg-brand-50 text-brand-700",
      )}
      title={`${priceChangeNumber(r.price_change_number)}, from ${formatDate(r.effective_from)}`}
    >
      {r.source === "branch" ? "Branch price" : "Organization list"}
    </span>
  );
}

const FINANCE_COLS =
  "lg:grid-cols-[minmax(0,1.6fr)_minmax(0,1.1fr)_repeat(6,minmax(4.5rem,0.8fr))_minmax(6.5rem,0.9fr)_minmax(7.5rem,1fr)]";

function FinanceRows({
  rows,
  manage,
  settingsMinimum,
}: {
  rows: PriceListRow[];
  manage: boolean;
  settingsMinimum?: string;
}) {
  return (
    <>
      <div
        aria-hidden
        className={clsx(
          "hidden gap-3 rounded-control bg-brand-50/70 px-3 py-2 text-xs font-semibold text-ink-subtle lg:grid",
          FINANCE_COLS,
        )}
      >
        <span>Product</span>
        <span>Branch</span>
        <span className="text-right">Organization price</span>
        <span className="text-right">Branch price</span>
        <span className="text-right">Branch cost</span>
        <span className="text-right">
          Minimum{settingsMinimum ? ` (+${settingPercent(settingsMinimum)})` : ""}
        </span>
        <span className="text-right">Markup</span>
        <span className="text-right">Margin</span>
        <span>Source</span>
        <span>Action</span>
      </div>
      <ul
        aria-label="Prices by branch"
        className="flex flex-col gap-2 lg:gap-0 lg:divide-y lg:divide-line"
      >
        {rows.map((r) => {
          const f = r.figures;
          const below = !!f && needsOverride(f);
          const main = r.branch.is_main_warehouse;
          return (
            <li
              key={`${r.sku_id}-${r.unit_code}-${r.branch.branch_id}`}
              className={clsx(
                "grid grid-cols-2 gap-x-3 gap-y-2 rounded-control border border-line px-3 py-3 lg:items-center lg:rounded-none lg:border-0",
                FINANCE_COLS,
                below ? "bg-danger-50/60" : "bg-white/70 lg:bg-transparent",
              )}
            >
              <div className="col-span-2 lg:col-span-1">
                <ProductCell r={r} />
              </div>
              <Cell label="Branch" left>
                {siteLabel(r.branch)}
              </Cell>
              <Cell label="Organization price">{formatMoney(r.organization_price)}</Cell>
              <Cell label="Branch price">
                {r.source === "branch" ? (
                  <span className="font-semibold">{formatMoney(r.price)}</span>
                ) : (
                  "—"
                )}
              </Cell>
              <Cell label="Branch cost">
                {formatMoney(main ? f?.unit_cost : f?.branch_cost)}
                <span className="block text-xs text-ink-subtle">
                  {main ? "main cost" : "transfer price"}
                </span>
              </Cell>
              <Cell label="Minimum">{formatMoney(f?.minimum_price)}</Cell>
              <Cell label="Markup">{formatPercent(f?.markup_percent, { places: 2 })}</Cell>
              <Cell label="Margin">
                <Margin v={f?.margin_percent} flagged={f?.margin_flagged} below={below} />
              </Cell>
              <div className="col-span-2 flex flex-col gap-1 lg:col-span-1">
                <SourceChip r={r} />
                {below && (
                  <span className="text-xs font-semibold text-danger">
                    {f?.minimum_price ? "Below minimum" : "No cost to check"}
                  </span>
                )}
              </div>
              <div className="col-span-2 lg:col-span-1">
                {manage && (
                  <Link
                    to="/products/p/$productId/price-change/new"
                    params={{ productId: r.product_id }}
                    search={{ sku: r.sku_id, branch: main ? undefined : r.branch.branch_id }}
                    className="btn btn-outline min-h-9 w-full px-3 text-sm lg:w-auto"
                  >
                    {main ? "Change list price" : "Set branch price"}
                  </Link>
                )}
              </div>
            </li>
          );
        })}
      </ul>
    </>
  );
}

const SALES_COLS = "sm:grid-cols-[minmax(0,2fr)_minmax(0,1.3fr)_minmax(6rem,1fr)_minmax(8rem,1fr)]";

function SalesRows({ rows, level }: { rows: PriceListRow[]; level: PriceLevel }) {
  return (
    <>
      <div
        aria-hidden
        className={clsx(
          "hidden gap-3 rounded-control bg-brand-50/70 px-3 py-2 text-xs font-semibold text-ink-subtle sm:grid",
          SALES_COLS,
        )}
      >
        <span>Product</span>
        <span>Branch</span>
        <span className="text-right">Selling price · {LEVEL_LABEL[level].toLowerCase()}</span>
        <span>Source</span>
      </div>
      <ul
        aria-label="Prices by branch"
        className="flex flex-col gap-2 sm:gap-0 sm:divide-y sm:divide-line"
      >
        {rows.map((r) => (
          <li
            key={`${r.sku_id}-${r.unit_code}-${r.branch.branch_id}`}
            className={clsx(
              "grid grid-cols-2 gap-x-3 gap-y-2 rounded-control border border-line bg-white/70 px-3 py-3 sm:items-center sm:rounded-none sm:border-0 sm:bg-transparent",
              SALES_COLS,
            )}
          >
            <div className="col-span-2 sm:col-span-1">
              <ProductCell r={r} />
            </div>
            <Cell label="Branch" left>
              {siteLabel(r.branch)}
            </Cell>
            <Cell label="Selling price">
              <span className="font-semibold">{formatMoney(r.price)}</span>
            </Cell>
            <div>
              <SourceChip r={r} />
            </div>
          </li>
        ))}
      </ul>
    </>
  );
}

function Margin({
  v,
  flagged,
  below,
}: {
  v?: string | null;
  flagged?: boolean | null;
  below?: boolean;
}) {
  return (
    <span
      className={clsx(
        below ? "font-semibold text-danger" : flagged && "font-semibold text-warning",
      )}
    >
      {formatPercent(v, { places: 2 })}
      {flagged && <span className="sr-only"> (below the margin flag)</span>}
    </span>
  );
}

function Cell({ label, left, children }: { label: string; left?: boolean; children: ReactNode }) {
  return (
    <div className={clsx("flex flex-col text-sm tabular-nums", !left && "lg:text-right")}>
      <span className="text-xs font-semibold text-ink-subtle lg:hidden">{label}</span>
      <span>{children}</span>
    </div>
  );
}
