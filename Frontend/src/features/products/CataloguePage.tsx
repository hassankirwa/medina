//! Catalogue management (Appendix A.5, F2.2): one list per record type with a
//! status filter and cursor paging. Catalogue editors only.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronRight, Inbox, Plus } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { StatusScreen } from "../../components/StatusScreen";
import { useCatalogueList, type Collection, type RecordStatus } from "./api";
import { COLLECTIONS, collectionInfo, formatDateTime, recordTitle, STATUS_LABEL } from "./labels";
import { Loading, NoAccess, ProductsShell, StatusBadge } from "./ProductsShell";
import { useCatalogueAccess } from "./access";

const STATUSES: Array<RecordStatus | "all"> = ["all", "draft", "in_review", "approved", "inactive"];

export function CataloguePage({
  collection,
  status,
}: {
  collection: Collection;
  status?: RecordStatus;
}) {
  const access = useCatalogueAccess();
  const navigate = useNavigate();
  const info = collectionInfo(collection) ?? COLLECTIONS[0]!;

  if (!access.catalogueEditor) {
    return (
      <ProductsShell tab="catalogue" crumbs={[{ label: "Catalogue" }]}>
        <NoAccess what="catalogue management" />
      </ProductsShell>
    );
  }

  const go = (c: Collection, s?: RecordStatus) =>
    void navigate({
      to: "/products/catalogue",
      search: { collection: c, status: s },
      replace: true,
    });

  return (
    <ProductsShell tab="catalogue" crumbs={[{ label: "Catalogue" }]}>
      <div className="mx-auto max-w-6xl">
        <div className="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
          <div>
            <h1 className="text-3xl font-extrabold tracking-tight">Catalogue</h1>
            <p className="mt-1">Every record is drafted by one person and approved by another.</p>
          </div>
          {access.draft && collection === "products" && (
            <Link to="/products/new" className="btn btn-primary">
              <Plus aria-hidden className="size-5" /> New product
            </Link>
          )}
          {access.draft && collection !== "products" && (
            <Link
              to="/products/catalogue/$collection/new"
              params={{ collection }}
              className="btn btn-primary"
            >
              <Plus aria-hidden className="size-5" /> New {info.singular}
            </Link>
          )}
        </div>

        <div className="mt-6 grid gap-6 lg:grid-cols-[13rem_1fr]">
          {/* Record types: a sidebar on desktop, a select on phone and tablet. */}
          <nav aria-label="Record types" className="hidden lg:block">
            <ul className="glass space-y-1 p-2">
              {COLLECTIONS.map((c) => (
                <li key={c.id}>
                  <button
                    type="button"
                    aria-current={c.id === collection ? "page" : undefined}
                    onClick={() => go(c.id, status)}
                    className={clsx(
                      "flex min-h-11 w-full items-center justify-between rounded-xl px-3 text-left font-semibold transition",
                      c.id === collection
                        ? "bg-brand-50 text-brand-700"
                        : "text-ink-muted hover:bg-brand-50/60",
                    )}
                  >
                    {c.label}
                    {c.packaging && (
                      <span className="text-xs font-normal text-ink-subtle">packaging</span>
                    )}
                  </button>
                </li>
              ))}
            </ul>
          </nav>
          <div className="min-w-0">
            <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <label className="lg:hidden">
                <span className="sr-only">Record type</span>
                <select
                  aria-label="Record type"
                  className="min-h-11 w-full rounded-control border border-line bg-white px-3 font-semibold text-ink sm:w-56"
                  value={collection}
                  onChange={(e) => go(e.target.value as Collection, status)}
                >
                  {COLLECTIONS.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.label}
                    </option>
                  ))}
                </select>
              </label>
              <div role="radiogroup" aria-label="Status" className="flex flex-wrap gap-1.5">
                {STATUSES.map((s) => {
                  const active = (status ?? "all") === s;
                  return (
                    <button
                      key={s}
                      type="button"
                      role="radio"
                      aria-checked={active}
                      onClick={() => go(collection, s === "all" ? undefined : s)}
                      className={clsx(
                        "chip min-h-9 border transition",
                        active
                          ? "border-brand-600 bg-brand-600 text-white"
                          : "border-line bg-white/80 text-ink-muted hover:border-brand-400",
                      )}
                    >
                      {s === "all" ? "All" : STATUS_LABEL[s]}
                    </button>
                  );
                })}
              </div>
            </div>
            <RecordList
              key={`${collection}-${status ?? "all"}`}
              collection={collection}
              status={status}
            />
          </div>
        </div>
      </div>
    </ProductsShell>
  );
}

function RecordList({ collection, status }: { collection: Collection; status?: RecordStatus }) {
  const [pages, setPages] = useState<Array<string | undefined>>([undefined]);
  return (
    <ul aria-label="Records" className="glass mt-4 divide-y divide-line overflow-hidden">
      {pages.map((after, i) => (
        <RecordPage
          key={after ?? "first"}
          collection={collection}
          status={status}
          after={after}
          last={i === pages.length - 1}
          onMore={(next) => setPages((p) => [...p, next])}
        />
      ))}
    </ul>
  );
}

function RecordPage({
  collection,
  status,
  after,
  last,
  onMore,
}: {
  collection: Collection;
  status?: RecordStatus;
  after?: string;
  last: boolean;
  onMore: (next: string) => void;
}) {
  const page = useCatalogueList(collection, { status, after, limit: 25 });
  if (page.isPending)
    return (
      <li>
        <Loading />
      </li>
    );
  if (page.error)
    return (
      <li className="p-4">
        <ErrorNotice error={page.error} />
      </li>
    );
  if (!after && page.data.items.length === 0) {
    return (
      <li className="px-6 py-8">
        <StatusScreen icon={Inbox} title="Nothing here">
          <p>
            No {collectionInfo(collection)?.label.toLowerCase()}
            {status ? ` with status “${STATUS_LABEL[status]}”` : ""}.
          </p>
        </StatusScreen>
      </li>
    );
  }
  return (
    <>
      {page.data.items.map((r) => (
        <li key={r.id}>
          <Link
            to="/products/catalogue/$collection/$recordId"
            params={{ collection, recordId: r.id }}
            className="flex min-h-16 items-center gap-3 px-4 py-3 transition hover:bg-brand-50/60 sm:px-5"
          >
            <span className="min-w-0 flex-1">
              <span className="block truncate font-semibold text-ink">{recordTitle(r)}</span>
              <span className="block text-xs text-ink-subtle">
                v{r.version} · updated {formatDateTime(r.updated_at)}
              </span>
            </span>
            <StatusBadge status={r.status} />
            <ChevronRight aria-hidden className="size-5 shrink-0 text-ink-subtle" />
          </Link>
        </li>
      ))}
      {last && page.data.next_cursor && (
        <li className="flex justify-center p-3">
          <button
            type="button"
            className="btn btn-outline"
            onClick={() => onMore(page.data.next_cursor as string)}
          >
            Show more
          </button>
        </li>
      )}
    </>
  );
}
