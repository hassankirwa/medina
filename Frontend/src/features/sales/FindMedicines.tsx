//! "Find medicines" on order entry (designs U2–U4): search by brand, ingredient or product code,
//! narrowed by form, strength and location, available only; matches tagged "Exact brand" and
//! alternatives (same ingredients and strengths) tagged "Alternative" with "Confirm alternative
//! with customer". Each row shows the pack, the location's stock and this customer's price in
//! the order unit, and adds a quantity to the order (an alternative is chosen first). The chosen
//! product's details and its stock at every location follow (X2 before it); stock is rechecked
//! when the order is confirmed.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { ArrowRight, Info, Minus, Package, Plus, RefreshCw, Search, X } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Spinner } from "../../components/Spinner";
import { useCustomerPrices } from "../customers/agreementsApi";
import { formatKes } from "../products/priceMath";
import { useSkuStock } from "../products/stockApi";
import { useMedicineSearch, type DosageForm, type SearchHit } from "./api";
import { inUnits, packLabel, step, unitCount } from "./orderEntry";

export interface AddedSku {
  id: string;
  label: string;
  baseUnit?: string;
}

export interface PickedProduct {
  skuId: string;
  label: string;
  stockCode?: string;
  hit?: SearchHit;
}

const FORMS: DosageForm[] = [
  "tablet",
  "capsule",
  "syrup",
  "suspension",
  "solution",
  "injection",
  "cream",
  "ointment",
  "drops",
  "inhaler",
  "powder",
];
const formName = (f: string | null | undefined, plural = true) => {
  if (!f) return "—";
  const w = f.charAt(0).toUpperCase() + f.slice(1);
  return plural && !/s$/.test(w) ? `${w}s` : w;
};
const ingredients = (h: SearchHit) =>
  h.generic_names.map((n) => n.replace(/\s*\(synthetic\)/i, "")).join(" + ");

const control =
  "min-h-11 min-w-0 rounded-control border border-line bg-white px-3 font-medium text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200";

export function FindMedicines({
  customerId,
  siteId,
  locations,
  selected,
  onSelect,
  onAdd,
}: {
  customerId: string | null;
  /** The source warehouse: prices are this site's. */
  siteId: string;
  locations: Array<{ id: string; name: string }>;
  selected: PickedProduct | null;
  onSelect: (p: PickedProduct) => void;
  onAdd: (sku: AddedSku, unitCode: string, quantity: number) => void;
}) {
  const [q, setQ] = useState("");
  const [form, setForm] = useState<DosageForm | "">("");
  const [strength, setStrength] = useState("");
  const [location, setLocation] = useState<string | null>(null);
  const [availableOnly, setAvailableOnly] = useState(true);
  const branchId = location ?? siteId;
  const branchName = locations.find((l) => l.id === branchId)?.name ?? "Location";
  const results = useMedicineSearch({
    q,
    branchId,
    form: form || undefined,
    strength: strength || undefined,
    availableOnly,
  });
  const hits = q.trim() ? (results.data?.items ?? []) : [];
  const rows = hits.flatMap((hit) => hit.skus.map((sku) => ({ hit, sku })));
  const strengths = [...new Set([strength, ...hits.map((h) => h.strength ?? "")].filter(Boolean))];
  const alternatives = rows.some((r) => r.hit.alternative_of);
  const shortName = branchName.replace(/\s+(HQ|branch|warehouse)$/i, "");
  return (
    <section
      aria-labelledby="find-heading"
      className="glass flex min-w-0 flex-col gap-4 px-4 py-5 sm:px-6"
    >
      <div>
        <h2 id="find-heading" className="text-2xl font-bold">
          Find medicines
        </h2>
        <p>Search by brand, ingredient or product code</p>
      </div>
      <label className="relative flex">
        <span className="sr-only">Search medicines</span>
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-4 size-5 -translate-y-1/2 text-ink"
        />
        <input
          type="text"
          value={q}
          placeholder="Brand, ingredient or product code"
          onChange={(e) => setQ(e.target.value)}
          className={clsx(control, "min-h-12 w-full border-brand-500 pr-12 pl-12 text-lg")}
        />
        {q && (
          <button
            type="button"
            aria-label="Clear the search"
            className="absolute top-1/2 right-2 grid size-9 -translate-y-1/2 place-items-center rounded-full hover:bg-brand-50"
            onClick={() => setQ("")}
          >
            <X aria-hidden className="size-5" />
          </button>
        )}
      </label>
      <div className="flex flex-wrap items-center gap-x-5 gap-y-3">
        <label className="flex items-center gap-2 text-sm font-medium">
          Form:
          <select
            className={clsx(control, "w-36")}
            value={form}
            onChange={(e) => setForm(e.target.value as DosageForm | "")}
          >
            <option value="">Any form</option>
            {FORMS.map((f) => (
              <option key={f} value={f}>
                {formName(f)}
              </option>
            ))}
          </select>
        </label>
        <label className="flex items-center gap-2 text-sm font-medium">
          Strength:
          <select
            className={clsx(control, "w-36")}
            value={strength}
            onChange={(e) => setStrength(e.target.value)}
          >
            <option value="">Any strength</option>
            {strengths.map((s) => (
              <option key={s} value={s}>
                {s}
              </option>
            ))}
          </select>
        </label>
        <label className="flex items-center gap-2 text-sm font-medium">
          Location:
          <select
            className={clsx(control, "w-40")}
            value={branchId}
            onChange={(e) => setLocation(e.target.value)}
          >
            {locations.map((l) => (
              <option key={l.id} value={l.id}>
                {l.name}
              </option>
            ))}
          </select>
        </label>
        <label className="flex min-h-11 items-center gap-2 text-sm font-medium">
          <input
            type="checkbox"
            className="size-5 accent-brand-600"
            checked={availableOnly}
            onChange={(e) => setAvailableOnly(e.target.checked)}
          />
          Available only
        </label>
      </div>

      {!customerId && (
        <p className="text-sm text-ink-subtle">Choose the customer first: prices depend on it.</p>
      )}
      {results.isFetching && q.trim() && (
        <p role="status" className="flex items-center gap-2 text-sm text-ink-subtle">
          <Spinner className="size-4" /> Searching…
        </p>
      )}
      <ErrorNotice error={results.error} />
      {q.trim() && results.data && rows.length === 0 && !results.isFetching && (
        <p className="text-sm text-ink-subtle">
          Nothing matches{availableOnly ? ` with stock at ${branchName}` : ""}.
        </p>
      )}
      {rows.length > 0 && (
        <div className="relative -mx-1 overflow-x-auto px-1">
          <table className="w-full min-w-[44rem] border-collapse text-sm">
            <caption className="sr-only">Matching medicines, then alternatives</caption>
            <thead className="text-left text-ink">
              <tr className="border-b border-line">
                <th scope="col" className="w-10 py-2">
                  <span className="sr-only">Select</span>
                </th>
                <th scope="col" className="py-2 font-semibold">
                  Product
                </th>
                <th scope="col" className="px-2 py-2 font-semibold">
                  Pack
                </th>
                <th scope="col" className="px-2 py-2 font-semibold">
                  Location ({shortName})
                </th>
                <th scope="col" className="px-2 py-2 font-semibold">
                  Customer price
                </th>
                <th scope="col" className="px-2 py-2 font-semibold">
                  Action
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {rows.map(({ hit, sku }) => (
                <ResultRow
                  key={sku.id}
                  hit={hit}
                  sku={sku}
                  many={hit.skus.length > 1}
                  customerId={customerId}
                  siteId={siteId}
                  selected={selected?.skuId === sku.id}
                  onSelect={() =>
                    onSelect({
                      skuId: sku.id,
                      label: sku.display_label,
                      stockCode: sku.stock_code,
                      hit,
                    })
                  }
                  onAdd={onAdd}
                />
              ))}
            </tbody>
          </table>
          {alternatives && (
            <p className="mt-2 flex items-center gap-2 border-t border-line pt-2 text-sm">
              <Info aria-hidden className="size-4 text-ink-muted" /> Confirm alternative with
              customer.
            </p>
          )}
        </div>
      )}

      {selected && (
        <SelectedProduct
          product={selected}
          customerId={customerId}
          siteId={siteId}
          locationId={branchId}
          locationName={shortName}
        />
      )}
    </section>
  );
}

function ResultRow({
  hit,
  sku,
  many,
  customerId,
  siteId,
  selected,
  onSelect,
  onAdd,
}: {
  hit: SearchHit;
  sku: SearchHit["skus"][number];
  many: boolean;
  customerId: string | null;
  siteId: string;
  selected: boolean;
  onSelect: () => void;
  onAdd: (sku: AddedSku, unitCode: string, quantity: number) => void;
}) {
  const prices = useCustomerPrices(customerId ?? "", customerId ? sku.id : null, siteId);
  const units = [...(prices.data?.units ?? [])].sort((a, b) => b.base_quantity - a.base_quantity);
  const unit = units.find((u) => u.price) ?? units[0];
  const per = unit?.base_quantity ?? 1;
  const [qty, setQty] = useState("1");
  const alternative = !!hit.alternative_of;
  const name = hit.display_label;
  const stock = sku.stock?.available_to_promise ?? null;
  const add = () =>
    unit &&
    onAdd(
      { id: sku.id, label: sku.display_label, baseUnit: sku.base_unit },
      unit.unit_code,
      Number(qty) || 1,
    );
  return (
    <tr
      data-testid="medicine-row"
      className={clsx("align-middle", selected && "bg-brand-50/80")}
      onClick={(e) => {
        if (!(e.target as HTMLElement).closest("button, input, a")) onSelect();
      }}
    >
      <td className="py-2.5 pl-2">
        <input
          type="radio"
          name="picked-medicine"
          aria-label={`Select ${name}`}
          className="size-5 accent-brand-600"
          checked={selected}
          onChange={onSelect}
        />
      </td>
      <td className="py-2.5 pr-2">
        <p className="flex flex-wrap items-center gap-2">
          <span className="text-base font-bold text-ink">{name}</span>
          {alternative ? (
            <span className="chip bg-brand-100 px-2 py-0.5 text-xs text-brand-700">
              Alternative
            </span>
          ) : hit.brand_name ? (
            <span className="chip bg-brand-100 px-2 py-0.5 text-xs text-brand-700">
              Exact brand
            </span>
          ) : null}
        </p>
        <p className="text-ink-muted">
          {[ingredients(hit), formName(hit.dosage_form)].filter(Boolean).join(" · ")}
          {many && ` · ${sku.display_label}`}
        </p>
      </td>
      <td className="px-2 py-2.5 whitespace-nowrap">
        {unit ? packLabel(sku.base_unit, per, unit.unit_code) : sku.base_unit}
      </td>
      <td className="px-2 py-2.5 whitespace-nowrap">
        {stock == null ? "—" : unitCount(inUnits(stock, per), unit?.unit_code ?? sku.base_unit)}
      </td>
      <td className="px-2 py-2.5 font-bold whitespace-nowrap text-ink tabular-nums">
        {unit?.price ? formatKes(unit.price) : customerId && !prices.isPending ? "No price" : "—"}
      </td>
      <td className="px-2 py-2.5">
        {alternative && !selected ? (
          <button
            type="button"
            className="btn btn-outline min-h-10 px-4"
            aria-label={`Choose ${name}`}
            onClick={onSelect}
          >
            Choose
          </button>
        ) : (
          <div className="flex items-center gap-2">
            <Stepper label={`Quantity to add of ${name}`} value={qty} onChange={setQty} compact />
            <button
              type="button"
              className="btn btn-primary min-h-10 px-4"
              aria-label={`Add ${name}`}
              disabled={!customerId || !unit}
              onClick={add}
            >
              Add
            </button>
          </div>
        )}
      </td>
    </tr>
  );
}

/** − [n] +: whole units. */
export function Stepper({
  label,
  value,
  onChange,
  compact,
  invalid,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  compact?: boolean;
  invalid?: boolean;
}) {
  const btn = "grid w-8 place-items-center text-ink hover:bg-brand-50 disabled:opacity-40";
  return (
    <span
      className={clsx(
        "inline-flex h-10 shrink-0 items-stretch overflow-hidden rounded-control border bg-white",
        invalid ? "border-danger" : "border-line",
      )}
    >
      <button
        type="button"
        className={btn}
        aria-label={`Fewer: ${label}`}
        onClick={() => onChange(step(value, -1))}
      >
        <Minus aria-hidden className="size-4" />
      </button>
      <input
        aria-label={label}
        inputMode="numeric"
        value={value}
        onChange={(e) => onChange(e.target.value)}
        className={clsx(
          "border-x border-line text-center font-semibold tabular-nums outline-none focus:bg-brand-50",
          compact ? "w-11" : "w-14",
        )}
      />
      <button
        type="button"
        className={btn}
        aria-label={`More: ${label}`}
        onClick={() => onChange(step(value, 1))}
      >
        <Plus aria-hidden className="size-4" />
      </button>
    </span>
  );
}

function since(updatedAt: number): string {
  const s = Math.floor((Date.now() - updatedAt) / 1000);
  return s < 60 ? "Updated just now" : `Updated ${Math.floor(s / 60)} min ago`;
}

function SelectedProduct({
  product: p,
  customerId,
  siteId,
  locationId,
  locationName,
}: {
  product: PickedProduct;
  customerId: string | null;
  siteId: string;
  locationId: string;
  locationName: string;
}) {
  const stock = useSkuStock(p.skuId);
  const prices = useCustomerPrices(customerId ?? "", customerId ? p.skuId : null, siteId);
  const units = [...(prices.data?.units ?? [])].sort((a, b) => b.base_quantity - a.base_quantity);
  const unit = units.find((u) => u.price) ?? units[0];
  const per = unit?.base_quantity ?? 1;
  const unitCode = unit?.unit_code ?? p.hit?.skus.find((s) => s.id === p.skuId)?.base_unit ?? "";
  const baseUnit = p.hit?.skus.find((s) => s.id === p.skuId)?.base_unit ?? "unit";
  const name = p.hit?.display_label ?? p.label;
  const branches = stock.data?.branches ?? [];
  const here = branches.find((b) => b.branch_id === locationId);
  const th = "px-3 py-1.5 font-semibold";
  return (
    <div className="flex flex-col gap-3 border-t border-line pt-4" data-testid="selected-product">
      <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
        <h3 className="text-2xl font-bold text-ink">{name}</h3>
        {p.stockCode && (
          <span className="chip bg-brand-100/80 px-3 py-1 text-sm text-ink">{p.stockCode}</span>
        )}
        {p.hit && (
          <Link
            to="/products/p/$productId"
            params={{ productId: p.hit.product_id }}
            target="_blank"
            className="inline-flex items-center gap-1.5 font-semibold text-brand-700 underline underline-offset-2"
          >
            Product details <ArrowRight aria-hidden className="size-4" />
          </Link>
        )}
      </div>
      {p.hit && (
        <dl className="flex flex-wrap gap-x-6 gap-y-1 border-b border-line pb-3 text-sm">
          {[
            ["Ingredient", ingredients(p.hit) || "—"],
            ["Form", formName(p.hit.dosage_form)],
            ["Pack", unit ? packLabel(baseUnit, per, unit.unit_code) : baseUnit],
            ["Order unit", unit?.unit_name ?? unit?.unit_code ?? "—"],
          ].map(([k, v]) => (
            <div key={k} className="flex gap-1.5">
              <dt className="font-semibold text-ink">{k}:</dt>
              <dd>{v}</dd>
            </div>
          ))}
        </dl>
      )}
      <div className="flex flex-wrap items-center gap-3">
        <h3 className="text-xl font-bold text-ink">Stock availability</h3>
        {stock.data && (
          <span className="flex items-center gap-2 text-sm">
            <span aria-hidden className="size-2.5 rounded-full bg-success" />
            {since(stock.dataUpdatedAt)}
          </span>
        )}
        <button
          type="button"
          aria-label="Refresh stock"
          className="grid size-9 place-items-center rounded-full text-brand-700 hover:bg-brand-50"
          onClick={() => void stock.refetch()}
        >
          <RefreshCw aria-hidden className={clsx("size-5", stock.isFetching && "animate-spin")} />
        </button>
      </div>
      {stock.isPending ? (
        <p role="status" className="flex items-center gap-2 text-sm">
          <Spinner className="size-4" /> Loading stock…
        </p>
      ) : stock.error ? (
        <p className="text-sm text-ink-subtle">Stock isn&apos;t visible to you here.</p>
      ) : (
        <div className="inset-card relative overflow-x-auto">
          <table className="w-full min-w-[28rem] border-collapse text-sm" data-testid="stock-table">
            <caption className="sr-only">Stock by location, in {unitCode || "units"}</caption>
            <thead className="bg-brand-50/70 text-left text-ink">
              <tr>
                <th scope="col" className={th}>
                  Location
                </th>
                <th scope="col" className={clsx(th, "text-right")}>
                  On hand
                </th>
                <th scope="col" className={clsx(th, "text-right")}>
                  Reserved
                </th>
                <th scope="col" className={clsx(th, "text-right")}>
                  Available
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {branches.length === 0 ? (
                <tr>
                  <td colSpan={4} className="px-3 py-2 text-ink-subtle">
                    No stock anywhere.
                  </td>
                </tr>
              ) : (
                branches.map((b) => (
                  <tr key={b.branch_id}>
                    <td className="px-3 py-1.5">{b.branch_name}</td>
                    <td className="px-3 py-1.5 text-right tabular-nums">
                      {inUnits(b.quantities.on_hand, per)}
                    </td>
                    <td className="px-3 py-1.5 text-right tabular-nums">
                      {inUnits(b.quantities.reserved, per)}
                    </td>
                    <td className="px-3 py-1.5 text-right font-bold text-ink tabular-nums">
                      {inUnits(b.quantities.available_to_promise, per)}
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
        </div>
      )}
      <p
        className="flex flex-wrap items-center gap-x-4 gap-y-1 rounded-control bg-brand-50/70 px-4 py-2.5 text-sm"
        data-testid="selected-footer"
      >
        <Package aria-hidden className="size-5 text-ink-muted" />
        <span className="font-bold text-ink">Selected product: {name}</span>
        <span className="border-l border-line pl-4">
          {locationName} available:{" "}
          <span className="font-semibold text-ink">
            {unitCount(
              inUnits(here?.quantities.available_to_promise ?? 0, per),
              unitCode || baseUnit,
            )}
          </span>
        </span>
        <span className="flex items-center gap-1.5 border-l border-line pl-4">
          <Info aria-hidden className="size-4" /> Rechecked on confirmation.
        </span>
      </p>
    </div>
  );
}
