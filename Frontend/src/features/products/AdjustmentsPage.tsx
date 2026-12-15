//! Recent stock adjustments at a branch (/inventory/adjustments?branch=), newest first,
//! with reversal for people who may post adjustments there. New adjustments start
//! from a product, so the page offers a product search.

import { Link, useNavigate } from "@tanstack/react-router";
import { ClipboardList, Search } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass, SelectField } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import { useProductSearch, searchable } from "./api";
import { useAdjustmentPostings } from "./adjustApi";
import { Loading, NoAccess } from "./ProductsShell";
import { InventoryShell } from "../inventory/InventoryShell";
import { AdjustmentRow } from "./RecentAdjustments";
import { branchesWith, canAt, pickBranch } from "./stockAdjust";

const PAGE = 20;

export function AdjustmentsPage({ branch: wanted }: { branch?: string }) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const readable = branchesWith(me, "inventory.stock.read");
  const branchId = pickBranch(readable, wanted);
  const [limit, setLimit] = useState(PAGE);
  const postings = useAdjustmentPostings(branchId, limit);
  const branch = readable.find((b) => b.id === branchId);
  const canAdjust = canAt(me, branchId, "inventory.adjust.post");

  if (readable.length === 0) {
    return (
      <InventoryShell tab="adjustments" crumbs={[{ label: "Stock adjustments" }]}>
        <NoAccess what="stock adjustments" />
      </InventoryShell>
    );
  }

  const items = postings.data?.items ?? [];
  return (
    <InventoryShell tab="adjustments" crumbs={[{ label: "Stock adjustments" }]}>
      <div className="space-y-6">
        <header className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Stock adjustments
            </h1>
            <p className="mt-1">
              Damage, expiry, losses and count corrections posted at {branch?.name ?? "the branch"}.
            </p>
          </div>
          {readable.length > 1 && (
            <SelectField
              label="Branch"
              className="sm:w-64"
              value={branchId ?? ""}
              options={readable.map((b) => ({ value: b.id, label: b.name }))}
              onChange={(v) => {
                setLimit(PAGE);
                void navigate({ to: "/inventory/adjustments", search: { branch: v } });
              }}
            />
          )}
        </header>

        {canAdjust && <StartAdjustment branchId={branchId} />}

        <section aria-labelledby="recent-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="recent-heading" className="flex items-center gap-2 text-xl font-bold">
            <ClipboardList aria-hidden className="size-5 text-brand-600" /> Recent adjustments
          </h2>
          {postings.isPending ? (
            <Loading />
          ) : postings.error ? (
            <ErrorNotice error={postings.error} className="mt-3" />
          ) : items.length === 0 ? (
            <p className="mt-3">No adjustments posted at {branch?.name ?? "this branch"} yet.</p>
          ) : (
            <>
              <ul aria-label="Adjustments" className="mt-2 divide-y divide-line">
                {items.map((p) => (
                  <AdjustmentRow key={p.id} posting={p} expandable />
                ))}
              </ul>
              {postings.data?.next_before != null && limit < 200 && (
                <button
                  type="button"
                  className="btn btn-outline mt-3 w-full sm:w-auto"
                  disabled={postings.isFetching}
                  onClick={() => setLimit((l) => Math.min(200, l + PAGE))}
                >
                  {postings.isFetching ? "Loading…" : "Show older"}
                </button>
              )}
            </>
          )}
        </section>
      </div>
    </InventoryShell>
  );
}

/** Find the product first: an adjustment is always about one product's batch. */
function StartAdjustment({ branchId }: { branchId: string | null }) {
  const [q, setQ] = useState("");
  const results = useProductSearch(q, branchId);
  const hits = results.data?.items ?? [];
  return (
    <section aria-labelledby="new-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="new-heading" className="text-xl font-bold">
        New adjustment
      </h2>
      <p className="mt-1 text-sm">Find the product, then choose the batch.</p>
      <div className="relative mt-3">
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
        />
        <input
          type="search"
          aria-label="Find a product to adjust"
          className={`${inputClass} pl-9`}
          placeholder="Name or stock code"
          value={q}
          onChange={(e) => setQ(e.target.value)}
        />
      </div>
      {searchable(q) &&
        (results.isPending ? (
          <Loading label="Searching…" />
        ) : results.error ? (
          <ErrorNotice error={results.error} className="mt-3" />
        ) : hits.length === 0 ? (
          <p className="mt-3 text-sm">No approved product matches.</p>
        ) : (
          <ul aria-label="Products to adjust" className="mt-3 divide-y divide-line">
            {hits.slice(0, 8).map((h) => (
              <li key={h.product_id}>
                <Link
                  to="/inventory/p/$productId/adjust"
                  params={{ productId: h.product_id }}
                  search={{ branch: branchId ?? undefined }}
                  className="flex min-h-11 items-center justify-between gap-3 py-2 font-semibold text-ink hover:text-brand-700"
                >
                  <span className="min-w-0 break-words">{h.display_label}</span>
                  <span className="shrink-0 text-sm text-brand-600">Adjust →</span>
                </Link>
              </li>
            ))}
          </ul>
        ))}
    </section>
  );
}
