//! A product's stock (Inventory → product): stock by branch with reorder status and rules,
//! batches in pick (FEFO) order, and stock movements. Moved from the product detail page
//! (plan `inventory-module`); the product detail keeps a summary card linking here.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCatalogueAccess } from "../products/access";
import type { Sku } from "../products/api";
import { formatDateTime, formatQty } from "../products/labels";
import { Panel, Td, Th, tableBox, thead } from "../products/panels";
import { Loading } from "../products/ProductsShell";
import { ReorderRuleDialog } from "../products/ReorderRuleDialog";
import {
  useSkuMovements,
  useSkuStock,
  type BatchStock,
  type BranchStock,
} from "../products/stockApi";
import {
  BRANCH_STOCK_TONE,
  EXPIRY_TEXT_TONE,
  batchRowKey,
  branchStockLabel,
  daysLeftLabel,
  expiryBand,
  fefoOrder,
  formatDate,
  movementTitle,
  movementTone,
  pickLabel,
  signedQty,
  topUpQuantity,
} from "../products/stockLabels";

// ------------------------------------------------------- stock by branch

export function StockByBranch({ skus, pending }: { skus: Sku[]; pending: boolean }) {
  const access = useCatalogueAccess();
  return (
    <Panel title="Stock by branch">
      {!access.stock ? (
        <p className="text-sm text-ink-subtle">
          Stock figures need stock access at a branch. Ask your administrator if you need it.
        </p>
      ) : pending ? (
        <Loading />
      ) : skus.length === 0 ? (
        <p className="text-sm text-ink-subtle">
          No approved SKU yet, so nothing can be stocked. A catalogue editor adds one under
          Catalogue records.
        </p>
      ) : (
        <div className="flex flex-col gap-4">
          {skus.map((s) => (
            <SkuStockTable key={s.id} sku={s} titled={skus.length > 1} />
          ))}
          <p className="text-xs text-ink-subtle">
            Sellable is available stock of batches not expired. Reserved stock arrives with sales
            orders.
          </p>
        </div>
      )}
    </Panel>
  );
}

function SkuStockTable({ sku, titled }: { sku: Sku; titled: boolean }) {
  const stock = useSkuStock(sku.id);
  const [editing, setEditing] = useState<BranchStock | null>(null);
  if (stock.isPending) return <Loading />;
  if (stock.error) return <ErrorNotice error={stock.error} />;
  const { branches, total } = stock.data;
  const anyRuleManager = branches.some((b) => b.can_manage_rule);
  const updated = new Date(stock.dataUpdatedAt).toISOString();
  return (
    <div className="flex flex-col gap-2">
      <p className="flex flex-wrap items-center gap-x-3 text-sm">
        {titled && <span className="font-semibold text-ink">{sku.display_label}</span>}
        <span>
          In {sku.base_unit} · {sku.stock_code}
        </span>
        <span className="text-success">● Read {formatDateTime(updated)}</span>
      </p>
      <div className={tableBox}>
        <table className="w-full min-w-[48rem] border-collapse text-sm">
          <caption className="sr-only">Stock of {sku.display_label} by branch</caption>
          <thead className={thead}>
            <tr>
              <Th>Branch</Th>
              <Th right>On hand</Th>
              <Th right>Not sellable</Th>
              <Th right>Sellable</Th>
              <Th right>Reserved</Th>
              <Th right>Available to sell</Th>
              <Th right>Reorder at</Th>
              <Th right>Max</Th>
              <Th>Status</Th>
              {anyRuleManager && <Th>Rule</Th>}
            </tr>
          </thead>
          <tbody>
            {branches.map((b) => {
              const q = b.quantities;
              const top = topUpQuantity(b);
              return (
                <tr key={b.branch_id} className="border-b border-line/70 last:border-0">
                  <Td className="font-semibold text-ink">{b.branch_name}</Td>
                  <Td right>{formatQty(q.on_hand)}</Td>
                  <Td right>{formatQty(q.on_hand - q.usable)}</Td>
                  <Td right>{formatQty(q.usable)}</Td>
                  <Td right>{formatQty(q.reserved)}</Td>
                  <Td right className="font-bold text-ink">
                    {formatQty(q.available_to_promise)}
                  </Td>
                  <Td right>{b.reorder_rule ? formatQty(b.reorder_rule.reorder_at) : "—"}</Td>
                  <Td right>{b.reorder_rule ? formatQty(b.reorder_rule.max) : "—"}</Td>
                  <Td>
                    <span
                      className={clsx("chip px-2.5 py-0.5 text-xs", BRANCH_STOCK_TONE[b.status])}
                    >
                      {branchStockLabel(b)}
                      {top != null && ` · top up ${formatQty(top)}`}
                    </span>
                  </Td>
                  {anyRuleManager && (
                    <Td>
                      {b.can_manage_rule && (
                        <button
                          type="button"
                          className="link text-sm"
                          onClick={() => setEditing(b)}
                          aria-label={`${b.reorder_rule ? "Change" : "Set"} reorder rule at ${b.branch_name}`}
                        >
                          {b.reorder_rule ? "Change" : "Set rule"}
                        </button>
                      )}
                    </Td>
                  )}
                </tr>
              );
            })}
          </tbody>
          {branches.length > 1 && (
            <tfoot className="bg-brand-50/40 font-semibold text-ink">
              <tr>
                <Td>All my branches</Td>
                <Td right>{formatQty(total.on_hand)}</Td>
                <Td right>{formatQty(total.on_hand - total.usable)}</Td>
                <Td right>{formatQty(total.usable)}</Td>
                <Td right>{formatQty(total.reserved)}</Td>
                <Td right>{formatQty(total.available_to_promise)}</Td>
                <Td> </Td>
                <Td> </Td>
                <Td> </Td>
                {anyRuleManager && <Td> </Td>}
              </tr>
            </tfoot>
          )}
        </table>
      </div>
      {editing && (
        <ReorderRuleDialog
          key={editing.branch_id}
          open
          onOpenChange={(o) => !o && setEditing(null)}
          skuId={sku.id}
          skuLabel={sku.display_label}
          baseUnit={sku.base_unit}
          row={editing}
        />
      )}
    </div>
  );
}

// ---------------------------------------------------------------- batches

export function Batches({
  skus,
  rows,
  error,
  pending,
  limit,
}: {
  productId: string;
  skus: Sku[];
  rows: BatchStock[] | null;
  error: unknown;
  pending: boolean;
  limit?: number;
}) {
  const access = useCatalogueAccess();
  const can = access.stock && access.batches;
  const order = rows ? fefoOrder(rows) : new Map();
  const shown = rows && limit ? rows.slice(0, limit) : (rows ?? []);
  return (
    <Panel
      title="Batches"
      action={
        can && (
          <Link to="/inventory/batches" className="link text-sm">
            All batches &amp; expiry →
          </Link>
        )
      }
    >
      {!can ? (
        <p className="text-sm text-ink-subtle">Batches need stock and batch access at a branch.</p>
      ) : skus.length === 0 ? (
        <p className="text-sm text-ink-subtle">No approved SKU, so no batches.</p>
      ) : error ? (
        <ErrorNotice error={error} />
      ) : pending || !rows ? (
        <Loading />
      ) : rows.length === 0 ? (
        <p className="text-sm text-ink-subtle">No batch of this product is in stock.</p>
      ) : (
        <>
          <div className={tableBox}>
            <table className="w-full min-w-[44rem] border-collapse text-sm">
              <caption className="sr-only">Batches in pick order</caption>
              <thead className={thead}>
                <tr>
                  <Th>Batch</Th>
                  {skus.length > 1 && <Th>Pack</Th>}
                  <Th>Location</Th>
                  <Th right>Qty</Th>
                  <Th>Received</Th>
                  <Th>Expiry</Th>
                  <Th>Pick order</Th>
                </tr>
              </thead>
              <tbody>
                {shown.map((b) => {
                  const pick = order.get(batchRowKey(b));
                  const band = expiryBand(b.days_left);
                  return (
                    <tr key={batchRowKey(b)} className="border-b border-line/70 last:border-0">
                      <Td className="font-mono">{b.lot_number}</Td>
                      {skus.length > 1 && <Td>{b.stock_code}</Td>}
                      <Td>
                        {b.branch_name} · <span className="text-ink-subtle">{b.location_code}</span>
                      </Td>
                      <Td right>
                        <span className="font-semibold text-ink">
                          {formatQty(b.quantities.on_hand)}
                        </span>{" "}
                        <span className="text-xs text-ink-subtle">{b.base_unit}</span>
                        {b.quantities.reserved > 0 && (
                          <span className="block text-xs text-ink-subtle">
                            {formatQty(b.quantities.reserved)} reserved
                          </span>
                        )}
                      </Td>
                      <Td>{b.first_received_at ? formatDate(b.first_received_at) : "—"}</Td>
                      <Td className={EXPIRY_TEXT_TONE[band]}>
                        {formatDate(b.expires_on, b.expiry_precision)}
                        <span className="block text-xs font-normal text-ink-subtle">
                          {daysLeftLabel(b.days_left)}
                        </span>
                      </Td>
                      <Td>
                        <span
                          className={clsx(
                            "chip px-2.5 py-0.5 text-xs",
                            pick?.kind === "pick" && pick.rank === 1
                              ? "bg-brand-100 text-brand-700"
                              : pick?.kind === "pick"
                                ? "bg-line/60 text-ink-muted"
                                : pick?.kind === "expired"
                                  ? "bg-danger-50 text-danger"
                                  : "bg-warning-50 text-warning",
                          )}
                        >
                          {pickLabel(pick)}
                        </span>
                      </Td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <p className="mt-2 text-xs text-ink-subtle">
            Pick order is per branch, soonest expiry first.
            {limit && rows.length > limit ? ` Showing ${limit} of ${rows.length} rows.` : ""}{" "}
            Supplier per batch is not shown yet.
          </p>
        </>
      )}
    </Panel>
  );
}

// -------------------------------------------------------------- movements

export function Movements({ skus, full }: { skus: Sku[]; full: boolean }) {
  const access = useCatalogueAccess();
  const [skuId, setSkuId] = useState<string | null>(null);
  const sku = skus.find((s) => s.id === skuId) ?? skus[0];
  return (
    <Panel
      title={full ? "Stock movements" : "Recent stock movements"}
      action={
        !full &&
        access.stock &&
        sku && (
          <Link to="/inventory/movements" search={{ sku: sku.id }} className="link text-sm">
            All movements →
          </Link>
        )
      }
    >
      {!access.stock ? (
        <p className="text-sm text-ink-subtle">Movements need stock access at a branch.</p>
      ) : !sku ? (
        <p className="text-sm text-ink-subtle">No approved SKU, so no movements.</p>
      ) : (
        <>
          {skus.length > 1 && (
            <label className="mb-3 flex flex-wrap items-center gap-2 text-sm">
              <span className="font-semibold text-ink">Pack</span>
              <select
                className="min-h-10 rounded-control border border-line bg-white px-3 text-ink"
                value={sku.id}
                onChange={(e) => setSkuId(e.target.value)}
              >
                {skus.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.stock_code} · {s.presentation}
                  </option>
                ))}
              </select>
            </label>
          )}
          <MovementList key={sku.id} sku={sku} full={full} />
        </>
      )}
    </Panel>
  );
}

function MovementList({ sku, full }: { sku: Sku; full: boolean }) {
  const moves = useSkuMovements(sku.id, true, full ? 25 : 5);
  if (moves.isPending) return <Loading />;
  if (moves.error) return <ErrorNotice error={moves.error} />;
  const items = moves.data.pages.flatMap((p) => p.items);
  if (items.length === 0)
    return <p className="text-sm text-ink-subtle">No stock has moved for this pack yet.</p>;
  return (
    <>
      <ul aria-label="Movements" className="divide-y divide-line/70">
        {items.map((m) => (
          <li key={m.posting_id} className="flex flex-wrap items-center gap-x-4 gap-y-1 py-2.5">
            <span
              className={clsx(
                "chip min-w-14 justify-center px-2.5 py-0.5 text-xs",
                movementTone(m),
              )}
            >
              {signedQty(m.net_quantity)}
            </span>
            <div className="min-w-0 flex-[1_1_14rem]">
              <p className="font-semibold text-ink">{movementTitle(m)}</p>
              <p className="text-xs">
                {m.posted_by_name} · {m.branch_code}
                {m.reverses_posting_id && " · reversal"}
              </p>
            </div>
            <time dateTime={m.posted_at} className="text-sm text-ink-subtle">
              {formatDateTime(m.posted_at)}
            </time>
          </li>
        ))}
      </ul>
      {full && moves.hasNextPage && (
        <div className="mt-3 flex justify-center">
          <button
            type="button"
            className="btn btn-outline"
            disabled={moves.isFetchingNextPage}
            onClick={() => void moves.fetchNextPage()}
          >
            Show older movements
          </button>
        </div>
      )}
      <p className="mt-2 text-xs text-ink-subtle">Quantities in {sku.base_unit}.</p>
    </>
  );
}

// ------------------------------------------------------------ stock card

/**
 * The product detail's stock summary: available to sell and status per branch, with the
 * way into Inventory for batches, movements and reorder rules.
 */
export function StockCard({
  productId,
  skus,
  pending,
}: {
  productId: string;
  skus: Sku[];
  pending: boolean;
}) {
  const access = useCatalogueAccess();
  return (
    <Panel
      title="Stock"
      action={
        access.stock &&
        skus.length > 0 && (
          <Link to="/inventory/p/$productId" params={{ productId }} className="link text-sm">
            View stock in Inventory →
          </Link>
        )
      }
    >
      {!access.stock ? (
        <p className="text-sm text-ink-subtle">Stock figures need stock access at a branch.</p>
      ) : pending ? (
        <Loading />
      ) : skus.length === 0 ? (
        <p className="text-sm text-ink-subtle">No approved SKU yet, so nothing can be stocked.</p>
      ) : (
        <div className="flex flex-col gap-3">
          {skus.map((s) => (
            <SkuStockSummary key={s.id} sku={s} titled={skus.length > 1} />
          ))}
        </div>
      )}
    </Panel>
  );
}

function SkuStockSummary({ sku, titled }: { sku: Sku; titled: boolean }) {
  const stock = useSkuStock(sku.id);
  if (stock.isPending) return <Loading />;
  if (stock.error) return <ErrorNotice error={stock.error} />;
  return (
    <div>
      {titled && <p className="mb-1 text-sm font-semibold text-ink">{sku.display_label}</p>}
      <ul aria-label={`Stock of ${sku.display_label}`} className="divide-y divide-line/70">
        {stock.data.branches.map((b) => (
          <li key={b.branch_id} className="flex flex-wrap items-center gap-x-3 gap-y-1 py-2">
            <span className="min-w-0 flex-1 font-semibold text-ink">{b.branch_name}</span>
            <span className="text-sm">
              <span className="font-bold text-ink">
                {formatQty(b.quantities.available_to_promise)}
              </span>{" "}
              {sku.base_unit} to sell
            </span>
            <span className={clsx("chip px-2.5 py-0.5 text-xs", BRANCH_STOCK_TONE[b.status])}>
              {branchStockLabel(b)}
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
