//! Find a stock item (SKU) by typing, then choose one of its purchase units.
//! Uses the catalogue search and the SKU's approved units.

import { Search } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { SelectField, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { unitFactor } from "./quantities";
import { useAllRecords, useProductSearch, searchable, type SkuUom } from "../products/api";

export interface PickedSku {
  id: string;
  label: string;
  stockCode: string;
}

export function SkuSearch({ onPick }: { onPick: (sku: PickedSku) => void }) {
  const [q, setQ] = useState("");
  const results = useProductSearch(q, null);
  const skus =
    results.data?.items.flatMap((hit) =>
      hit.skus.map((s) => ({ id: s.id, label: s.display_label, stockCode: s.stock_code })),
    ) ?? [];
  return (
    <div className="flex flex-col gap-2">
      <label className="flex flex-col gap-1.5">
        <span className="text-sm font-semibold text-ink">Find a stock item</span>
        <span className="relative">
          <Search
            aria-hidden
            className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
          />
          <input
            className={`${inputClass} pl-9`}
            value={q}
            placeholder="Name, brand or stock code"
            onChange={(e) => setQ(e.target.value)}
          />
        </span>
      </label>
      {results.isFetching && (
        <p role="status" className="flex items-center gap-2 text-sm text-ink-subtle">
          <Spinner className="size-4" /> Searching…
        </p>
      )}
      <ErrorNotice error={results.error} />
      {searchable(q) && results.data && skus.length === 0 && !results.isFetching && (
        <p className="text-sm text-ink-subtle">No approved stock item matches.</p>
      )}
      {skus.length > 0 && (
        <ul
          aria-label="Matching stock items"
          className="max-h-60 divide-y divide-line overflow-y-auto rounded-control border border-line bg-white"
        >
          {skus.map((s) => (
            <li key={s.id}>
              <button
                type="button"
                onClick={() => onPick(s)}
                className="flex min-h-11 w-full flex-col items-start px-3 py-2 text-left hover:bg-brand-50"
              >
                <span className="font-semibold text-ink">{s.label}</span>
                <span className="text-xs text-ink-subtle">{s.stockCode}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** The SKU's approved units that can be bought. */
export function UnitSelect({
  skuId,
  value,
  onChange,
  error,
}: {
  skuId: string;
  value: string;
  onChange: (unit: string) => void;
  error?: string;
}) {
  const units = useAllRecords<SkuUom>("uoms", { parent_id: skuId, status: "approved" });
  if (units.isPending)
    return (
      <p role="status" className="flex items-center gap-2 text-sm text-ink-subtle">
        <Spinner className="size-4" /> Loading units…
      </p>
    );
  if (units.error) return <ErrorNotice error={units.error} />;
  const buyable = units.data.filter((u) => u.can_purchase);
  if (buyable.length === 0)
    return (
      <p className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
        This item has no approved unit that can be bought. A catalogue steward must add one first.
      </p>
    );
  return (
    <SelectField
      label="Unit bought"
      value={value}
      onChange={onChange}
      error={error}
      placeholder="Choose…"
      options={buyable.map((u) => ({
        value: u.unit_code,
        label: `${u.unit_code} (${unitFactor(u)})`,
      }))}
    />
  );
}
