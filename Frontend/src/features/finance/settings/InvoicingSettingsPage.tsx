//! Finance → Settings → Invoicing (design A4 additions; plan `finance` phase 7.8): the default
//! tax code for a product with none of its own, VAT rounding, when deliveries are invoiced,
//! whether eTIMS is on, and the products taxed otherwise. Governed: finance proposes, the
//! director approves (ADR 0007). Picking several products and one code sets them in bulk.

import { Trash2 } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, inputClass } from "../../../components/Form";
import { Loading } from "../../products/ProductsShell";
import { useAllRecords, useCatalogueList, type Product } from "../../products/api";
import { FINANCE_ERROR } from "../finance";
import { useFinanceSettings, type InvoicingValue } from "./api";
import {
  GovernedSetting,
  type Errors,
  type SettingScreen,
  type ValueEditor,
} from "./GovernedSetting";
import { SettingsFrame } from "./SettingsFrame";

const ROUNDING_LABEL: Record<InvoicingValue["rounding"], string> = {
  per_line: "Per line",
  per_invoice: "Per invoice",
};
const TIMING_LABEL: Record<InvoicingValue["invoice_timing"], string> = {
  per_delivery: "Each delivery",
  per_order_complete: "When the order is complete",
};

function useProductNames() {
  const products = useAllRecords<Product>("products");
  return (id: string) => products.data?.find((p) => p.id === id)?.display_label ?? "Product";
}

function InvoicingView({ value: v }: { value: InvoicingValue }) {
  const name = useProductNames();
  const products = v.products ?? [];
  return (
    <div className="flex flex-col gap-3 text-sm">
      <dl className="grid gap-x-6 gap-y-2 sm:grid-cols-2">
        <Row label="Default tax code" value={v.default_tax_code} mono />
        <Row label="VAT rounding" value={ROUNDING_LABEL[v.rounding]} />
        <Row label="Invoice" value={TIMING_LABEL[v.invoice_timing]} />
        <Row label="eTIMS" value={v.etims_enabled ? "On" : "Off"} />
      </dl>
      {products.length > 0 && (
        <div>
          <p className="font-semibold">Products taxed otherwise ({products.length})</p>
          <ul className="mt-1 flex flex-col divide-y divide-line">
            {products.map((p) => (
              <li key={p.product_id} className="flex justify-between gap-3 py-1">
                <span>{name(p.product_id)}</span>
                <span className="font-mono">{p.tax_code}</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  );
}

function Row({ label, value, mono }: { label: string; value: string; mono?: boolean }) {
  return (
    <div className="flex gap-2">
      <dt className="text-ink-subtle">{label}</dt>
      <dd className={mono ? "font-mono font-semibold" : "font-semibold"}>{value}</dd>
    </div>
  );
}

function InvoicingEditor({ value: v, onChange, errors }: ValueEditor<"invoicing">) {
  const tax = useFinanceSettings("tax");
  const name = useProductNames();
  const [q, setQ] = useState("");
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [code, setCode] = useState("");
  const found = useCatalogueList(
    "products",
    { q: q.trim() || undefined, limit: 20 },
    q.trim() !== "",
  );
  if (tax.isPending) return <Loading label="Loading tax codes…" />;
  if (tax.error) return <ErrorNotice error={tax.error} friendly={FINANCE_ERROR} />;
  const codes = (tax.data.effective?.value.codes ?? []).map((c) => ({
    value: c.code,
    label: `${c.code} · ${c.name}`,
  }));
  const products = v.products ?? [];
  const set = (next: Partial<InvoicingValue>) => onChange({ ...v, ...next });
  const apply = () => {
    const rest = products.filter((p) => !picked.has(p.product_id));
    set({
      products: [...rest, ...[...picked].map((id) => ({ product_id: id, tax_code: code }))],
    });
    setPicked(new Set());
  };
  const results = (found.data?.items ?? []) as Product[];

  return (
    <div className="flex flex-col gap-5">
      {codes.length === 0 && (
        <p role="alert" className="text-sm text-danger">
          No tax codes are approved yet. Approve tax codes first.
        </p>
      )}
      <div className="grid gap-4 sm:grid-cols-2">
        <SelectField
          label="Default tax code"
          hint="For any product without a code of its own"
          value={v.default_tax_code}
          onChange={(x) => set({ default_tax_code: x })}
          options={codes}
          error={errors["value.default_tax_code"]}
        />
        <SelectField
          label="VAT rounding"
          value={v.rounding}
          onChange={(x) => set({ rounding: x as InvoicingValue["rounding"] })}
          options={Object.entries(ROUNDING_LABEL).map(([value, label]) => ({ value, label }))}
        />
        <SelectField
          label="Invoice deliveries"
          value={v.invoice_timing}
          onChange={(x) => set({ invoice_timing: x as InvoicingValue["invoice_timing"] })}
          options={Object.entries(TIMING_LABEL).map(([value, label]) => ({ value, label }))}
        />
        <label className="flex min-h-11 items-center gap-2 self-end font-medium">
          <input
            type="checkbox"
            className="size-5"
            checked={v.etims_enabled}
            onChange={(e) => set({ etims_enabled: e.target.checked })}
          />
          eTIMS on (invoices show the eTIMS block)
        </label>
      </div>

      <fieldset className="flex flex-col gap-3">
        <legend className="mb-1 font-semibold">Products taxed otherwise</legend>
        {errors["value.products"] && (
          <p role="alert" className="text-sm text-danger">
            {errors["value.products"]}
          </p>
        )}
        {products.length > 0 && (
          <ul className="flex flex-col divide-y divide-line text-sm">
            {products.map((p, i) => {
              const err =
                errors[`value.products[${i}].tax_code`] ??
                errors[`value.products[${i}].product_id`];
              return (
                <li
                  key={p.product_id}
                  className="flex flex-wrap items-center justify-between gap-2 py-1.5"
                >
                  <span>{name(p.product_id)}</span>
                  <span className="flex items-center gap-2">
                    <span className="font-mono">{p.tax_code}</span>
                    <button
                      type="button"
                      className="btn btn-ghost"
                      aria-label={`Remove ${name(p.product_id)}`}
                      onClick={() =>
                        set({ products: products.filter((x) => x.product_id !== p.product_id) })
                      }
                    >
                      <Trash2 aria-hidden className="size-4" />
                    </button>
                  </span>
                  {err && <span className="w-full text-danger">{err}</span>}
                </li>
              );
            })}
          </ul>
        )}
        <div className="flex flex-col gap-2 rounded-control border border-line bg-white px-3 py-3">
          <label className="text-sm font-semibold" htmlFor="override-search">
            Find products
          </label>
          <input
            id="override-search"
            type="search"
            className={inputClass}
            placeholder="Product name"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
          {results.length > 0 && (
            <ul className="flex max-h-56 flex-col overflow-y-auto text-sm">
              {results.map((p) => (
                <li key={p.id}>
                  <label className="flex min-h-9 items-center gap-2">
                    <input
                      type="checkbox"
                      className="size-4"
                      checked={picked.has(p.id)}
                      onChange={() =>
                        setPicked((s) => {
                          const n = new Set(s);
                          if (n.has(p.id)) n.delete(p.id);
                          else n.add(p.id);
                          return n;
                        })
                      }
                    />
                    {p.display_label}
                  </label>
                </li>
              ))}
            </ul>
          )}
          <div className="flex flex-wrap items-end gap-2">
            <SelectField
              label="Tax code for the ticked products"
              value={code}
              onChange={setCode}
              options={codes}
              placeholder="Choose a code"
            />
            <button
              type="button"
              className="btn btn-outline"
              disabled={picked.size === 0 || !code}
              onClick={apply}
            >
              Set {picked.size || ""} product{picked.size === 1 ? "" : "s"}
            </button>
          </div>
        </div>
      </fieldset>
    </div>
  );
}

function validate(v: InvoicingValue): Errors {
  const e: Errors = {};
  if (!v.default_tax_code) e["value.default_tax_code"] = "Choose the default tax code.";
  return e;
}

const SCREEN: SettingScreen<"invoicing"> = {
  kind: "invoicing",
  what: "invoicing settings",
  View: InvoicingView,
  summary: (v) =>
    `Default ${v.default_tax_code}, ${ROUNDING_LABEL[v.rounding].toLowerCase()} rounding, ${TIMING_LABEL[
      v.invoice_timing
    ].toLowerCase()}, eTIMS ${v.etims_enabled ? "on" : "off"}${
      v.products?.length
        ? `, ${v.products.length} product override${v.products.length === 1 ? "" : "s"}`
        : ""
    }`,
  Editor: InvoicingEditor,
  start: {
    default_tax_code: "",
    rounding: "per_line",
    invoice_timing: "per_delivery",
    etims_enabled: false,
    products: [],
  },
  validate,
  noneYet:
    "Invoices can't be drafted until these are approved. Finance proposes them; the director approves them.",
};

export function InvoicingSettingsPage() {
  return (
    <SettingsFrame
      page="invoicing"
      title="Invoicing"
      intro="How invoices are made: the default tax code and the products taxed otherwise, VAT rounding, when deliveries are invoiced, and eTIMS. They change only through a proposal someone else approves."
    >
      <GovernedSetting screen={SCREEN} />
    </SettingsFrame>
  );
}
