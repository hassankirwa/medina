//! Found stock: a lot or product on the shelf that is not on the sheet. The counter picks the
//! location, the product (search), the lot (one already on this count, or a new lot with its
//! expiry), the state it is in and how many; it becomes a counted line.

import { Search } from "lucide-react";
import { useState } from "react";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass, SelectField } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import type { Schemas } from "../../../api/client";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { searchable, useProductSearch } from "../../products/api";
import { Loading } from "../../products/ProductsShell";
import { useAddFoundLine, type StockCount } from "./api";
import { COUNT_ERROR, parseCount } from "./labels";
import { UnitSelect } from "./parts";

type Bucket = Schemas["StockBucketDto"];

interface PickedSku {
  id: string;
  label: string;
  stock_code: string;
  base_unit: string;
}

const BUCKETS: Array<[Bucket, string]> = [
  ["available", "Good to sell"],
  ["damaged", "Damaged"],
  ["expired", "Expired"],
];

export function FoundStockDialog({
  c,
  lot: scanned,
  onClose,
  onAdded,
}: {
  c: StockCount;
  lot?: string;
  onClose: () => void;
  onAdded: () => void;
}) {
  const add = useAddFoundLine(c.id);
  const key = useIdempotencyKey();
  const [locationId, setLocationId] = useState(c.locations[0]?.id ?? "");
  const [sku, setSku] = useState<PickedSku | null>(null);
  const [lot, setLot] = useState(scanned ?? "");
  const [expiry, setExpiry] = useState("");
  const [bucket, setBucket] = useState<Bucket>("available");
  const [qty, setQty] = useState("");
  const [unit, setUnit] = useState("");
  const [problem, setProblem] = useState<string | null>(null);

  // Lots of this product already on the count: choosing one keeps its recorded expiry.
  const known = sku
    ? [
        ...new Map(
          c.lines
            .filter((l) => l.sku_id === sku.id && l.batch_id)
            .map((l) => [l.lot_number, l] as const),
        ).values(),
      ]
    : [];
  const knownLot = known.find((l) => l.lot_number.toUpperCase() === lot.trim().toUpperCase());

  const save = () => {
    if (!locationId) return setProblem("Choose where you found it.");
    if (!sku) return setProblem("Find the product first.");
    if (!lot.trim()) return setProblem("Enter the lot number printed on the pack.");
    if (!knownLot && !/^\d{4}-\d{2}(-\d{2})?$/.test(expiry))
      return setProblem("Enter the expiry date printed on the pack.");
    const n = parseCount(qty);
    if (n == null) return setProblem("Enter how many you found, as a whole number.");
    setProblem(null);
    add.mutate(
      {
        key: key.key(),
        body: {
          location_id: locationId,
          sku_id: sku.id,
          ...(knownLot
            ? { batch_id: knownLot.batch_id }
            : { lot_number: lot.trim().toUpperCase(), expiry }),
          bucket,
          quantity: n,
          unit: unit || sku.base_unit,
        },
      },
      {
        onSuccess: () => {
          key.renew();
          onAdded();
        },
        onError: (e) => e.status >= 400 && e.status < 500 && key.renew(),
      },
    );
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Add found stock"
      description="Stock you found that is not on the sheet. It is added as a counted line."
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        {c.locations.length > 1 ? (
          <SelectField
            label="Where you found it"
            value={locationId}
            options={c.locations.map((l) => ({ value: l.id, label: `${l.code} · ${l.name}` }))}
            onChange={setLocationId}
          />
        ) : (
          <p className="text-sm">
            <span className="font-semibold">Where:</span> {c.locations[0]?.code} ·{" "}
            {c.locations[0]?.name}
          </p>
        )}
        <SkuPicker
          c={c}
          sku={sku}
          onPick={(s) => {
            setSku(s);
            setUnit(s?.base_unit ?? "");
          }}
        />
        {sku && (
          <>
            <Field
              label="Lot number"
              hint={
                knownLot
                  ? `Already on this count, expires ${knownLot.expires_on}.`
                  : known.length > 0
                    ? `On this count: ${known.map((l) => l.lot_number).join(", ")}. Or type a new lot.`
                    : "As printed on the pack."
              }
            >
              {(p) => (
                <input
                  {...p}
                  className={inputClass}
                  autoComplete="off"
                  value={lot}
                  onChange={(e) => setLot(e.target.value)}
                />
              )}
            </Field>
            {!knownLot && (
              <Field label="Expiry date" hint="Month and year, as printed on the pack.">
                {(p) => (
                  <input
                    {...p}
                    type="month"
                    className={inputClass}
                    value={expiry}
                    onChange={(e) => setExpiry(e.target.value)}
                  />
                )}
              </Field>
            )}
            <SelectField
              label="State"
              value={bucket}
              options={BUCKETS.map(([value, label]) => ({ value, label }))}
              onChange={(v) => setBucket(v as Bucket)}
            />
            <div className="grid gap-3 sm:grid-cols-2">
              <Field label="Quantity found">
                {(p) => (
                  <input
                    {...p}
                    inputMode="numeric"
                    className={`${inputClass} text-right tabular-nums`}
                    value={qty}
                    onChange={(e) => setQty(e.target.value.replace(/[^\d]/g, ""))}
                  />
                )}
              </Field>
              <UnitSelect
                label="Unit"
                skuId={sku.id}
                baseUnit={sku.base_unit}
                value={unit || sku.base_unit}
                onChange={setUnit}
              />
            </div>
          </>
        )}
        {problem && (
          <p role="alert" className="text-sm text-danger">
            {problem}
          </p>
        )}
        <ErrorNotice error={add.error} friendly={COUNT_ERROR} />
        <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back
          </button>
          <button type="submit" className="btn btn-primary" disabled={add.isPending}>
            {add.isPending && <Spinner className="size-5" />}
            Add to count
          </button>
        </div>
      </form>
    </Dialog>
  );
}

/** Search the catalogue for the pack; a count of chosen products offers only those. */
function SkuPicker({
  c,
  sku,
  onPick,
}: {
  c: StockCount;
  sku: PickedSku | null;
  onPick: (s: PickedSku | null) => void;
}) {
  const [q, setQ] = useState("");
  const results = useProductSearch(q, c.branch_id);
  const allowed = new Set(c.skus.map((s) => s.sku_id));
  const hits = (searchable(q) ? (results.data?.items ?? []) : []).flatMap((h) =>
    h.skus.filter((s) => c.all_skus || allowed.has(s.id)),
  );
  if (sku) {
    return (
      <div className="flex flex-col gap-1">
        <p className="text-sm font-semibold text-ink">Product</p>
        <p className="flex flex-wrap items-center justify-between gap-2 rounded-control border border-line px-3 py-2">
          <span className="min-w-0 break-words">
            <span className="font-semibold">{sku.label}</span>{" "}
            <span className="text-xs text-ink-subtle">{sku.stock_code}</span>
          </span>
          <button type="button" className="link text-sm" onClick={() => onPick(null)}>
            Change
          </button>
        </p>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-2">
      <label htmlFor="found-product" className="text-sm font-semibold text-ink">
        Product
      </label>
      <span className="relative">
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
        />
        <input
          id="found-product"
          type="search"
          className={`${inputClass} pl-9`}
          placeholder="Name or stock code"
          value={q}
          onChange={(e) => setQ(e.target.value)}
        />
      </span>
      {!c.all_skus && (
        <p className="text-xs text-ink-subtle">Only the products this count covers.</p>
      )}
      {searchable(q) &&
        (results.isPending ? (
          <Loading label="Searching…" />
        ) : hits.length === 0 ? (
          <p className="text-sm">No product on this count matches.</p>
        ) : (
          <ul aria-label="Matching packs" className="divide-y divide-line">
            {hits.slice(0, 8).map((s) => (
              <li key={s.id}>
                <button
                  type="button"
                  className="flex min-h-11 w-full flex-col py-2 text-left hover:bg-brand-50"
                  onClick={() =>
                    onPick({
                      id: s.id,
                      label: s.display_label,
                      stock_code: s.stock_code,
                      base_unit: s.base_unit,
                    })
                  }
                >
                  <span className="font-semibold text-ink">{s.display_label}</span>
                  <span className="text-xs text-ink-subtle">{s.stock_code}</span>
                </button>
              </li>
            ))}
          </ul>
        ))}
    </div>
  );
}
