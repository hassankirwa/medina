//! "Current order" on order entry (designs U2–U4): the lines with their pack, price × quantity,
//! a stepper and remove; each line's options (unit, what to do if short, a hand-typed price
//! that needs approval); Subtotal and Total (no discounts, BD-47), "Estimate · tax/delivery
//! confirmed at review"; the source warehouse, the delivery (one of the customer's addresses
//! or collect, straight from the source warehouse, editable after confirmation), the requested
//! date and a note; Review order and Save draft.

import { useQueries } from "@tanstack/react-query";
import clsx from "clsx";
import { ChevronDown, Info, X } from "lucide-react";
import { useEffect } from "react";
import { Field, inputClass, SelectField, TextField } from "../../components/Form";
import { customerPricesQuery } from "../customers/agreementsApi";
import { formatKes } from "../products/priceMath";
import type { SalesOrder } from "./api";
import { Stepper } from "./FindMedicines";
import { orderTotals, packLabel } from "./orderEntry";
import {
  lineAmount,
  parseQuantity,
  type LineForm,
  type OrderErrors,
  type OrderForm,
} from "./orders";

type Prices = {
  units: Array<{
    unit_code: string;
    unit_name: string;
    base_quantity: number;
    price?: string | null;
    source_label?: string | null;
  }>;
};

export function CurrentOrder({
  form,
  order,
  errors,
  sites,
  addresses,
  today,
  saving,
  open,
  onToggle,
  onLine,
  onRemove,
  onFocusLine,
  onChange,
  onSaveDraft,
}: {
  form: OrderForm;
  order?: SalesOrder;
  errors: OrderErrors;
  sites: Array<{ id: string; name: string }>;
  addresses: Array<{ label: string; address: string; route_code?: string | null }>;
  today: string;
  saving: boolean;
  /** Lines whose options are showing. */
  open: Set<string>;
  onToggle: (key: string) => void;
  onLine: (key: string, patch: Partial<LineForm>) => void;
  onRemove: (key: string) => void;
  onFocusLine: (line: LineForm) => void;
  onChange: (patch: Partial<OrderForm>) => void;
  onSaveDraft: () => void;
}) {
  const customerId = form.customer?.id ?? "";
  const prices = useQueries({
    queries: form.lines.map((l) => customerPricesQuery(customerId, l.sku_id, form.site_id)),
  });
  const amounts = form.lines.map((l, i) => {
    const unit = (prices[i]?.data as Prices | undefined)?.units.find(
      (u) => u.unit_code === l.unit_code,
    );
    const price = l.override ? l.override_price : (unit?.price ?? null);
    const qty = parseQuantity(l.quantity);
    return qty ? lineAmount(price, qty) : null;
  });
  const totals = orderTotals(amounts);
  const walkIn = form.channel === "walk_in";
  const siteName = sites.find((s) => s.id === form.site_id)?.name ?? "the branch";
  const n = form.lines.length;
  const row = "grid grid-cols-[9.75rem_minmax(0,1fr)] items-center gap-3 whitespace-nowrap";
  return (
    <section
      aria-labelledby="current-heading"
      className="glass flex min-w-0 flex-col gap-3 px-4 py-5 sm:px-5 lg:sticky lg:top-4 lg:self-start"
    >
      <div className="flex items-center justify-between gap-2">
        <h2 id="current-heading" className="text-2xl font-bold">
          Current order · {n} {n === 1 ? "line" : "lines"}
        </h2>
        {order && (
          <span
            className="chip bg-brand-100/80 px-3 py-1 text-sm text-ink"
            data-testid="order-code"
          >
            {order.reference}
          </span>
        )}
      </div>
      {errors.lines && (
        <p role="alert" className="text-sm text-danger">
          {errors.lines}
        </p>
      )}
      {n === 0 ? (
        <p className="rounded-control bg-brand-50/60 px-4 py-6 text-center text-ink-muted">
          Find a medicine and add it here.
        </p>
      ) : (
        <ul aria-label="Order lines" className="flex flex-col divide-y divide-line">
          {form.lines.map((l, i) => (
            <LineCard
              key={l.key}
              line={l}
              first={i === 0}
              prices={prices[i]?.data as Prices | undefined}
              pricing={!!prices[i]?.isPending && !!customerId}
              amount={amounts[i] ?? null}
              error={errors.line?.[l.key]}
              open={open.has(l.key) || !!errors.line?.[l.key]}
              onToggle={() => onToggle(l.key)}
              onChange={(p) => onLine(l.key, p)}
              onRemove={() => onRemove(l.key)}
              onFocus={() => onFocusLine(l)}
            />
          ))}
        </ul>
      )}
      <dl className="flex flex-col gap-1.5 border-t border-line pt-3 text-lg">
        <div className="flex justify-between gap-3">
          <dt>Subtotal</dt>
          <dd className="tabular-nums">{formatKes(totals.subtotal)}</dd>
        </div>
        <div
          className="flex items-baseline justify-between gap-3 rounded-control bg-brand-50/80 px-3 py-2 text-2xl font-extrabold text-ink"
          data-testid="entry-total"
        >
          <dt>Total excl. VAT</dt>
          <dd className="tabular-nums">{formatKes(totals.total)}</dd>
        </div>
      </dl>
      <p className="flex items-center gap-2 text-sm text-ink-muted">
        <Info aria-hidden className="size-4" /> Estimate · VAT is added at review.
      </p>

      <div className="flex flex-col gap-3 border-t border-line pt-3">
        <label className={row}>
          <span className="font-medium text-ink">Source warehouse:</span>
          <select
            className={clsx(inputClass, errors.site && "border-danger")}
            value={form.site_id}
            onChange={(e) => onChange({ site_id: e.target.value })}
          >
            {sites.map((s) => (
              <option key={s.id} value={s.id}>
                {s.name}
              </option>
            ))}
          </select>
        </label>
        {errors.site && <p className="text-sm text-danger">{errors.site}</p>}
        <label className={row}>
          <span className="font-medium text-ink">Delivery:</span>
          <select
            className={clsx(inputClass, errors.delivery && "border-danger")}
            value={walkIn || form.fulfilment === "collect" ? "__collect" : form.delivery_label}
            disabled={walkIn || !form.customer}
            onChange={(e) =>
              e.target.value === "__collect"
                ? onChange({ fulfilment: "collect", delivery_label: "" })
                : onChange({ fulfilment: "delivery", delivery_label: e.target.value })
            }
          >
            {!walkIn && (
              <option value="">
                {form.customer ? "Default address (can change later)" : "Choose the customer first"}
              </option>
            )}
            {addresses.map((a) => (
              <option key={a.label} value={a.label}>
                {a.label} · {a.address}
              </option>
            ))}
            <option value="__collect">Collect at {siteName}</option>
          </select>
        </label>
        {errors.delivery && <p className="text-sm text-danger">{errors.delivery}</p>}
        {!walkIn && (
          <Field label="Requested delivery" error={errors.requested}>
            {(p) => (
              <input
                {...p}
                type="date"
                min={today}
                className={inputClass}
                value={form.requested_delivery_on}
                onChange={(e) => onChange({ requested_delivery_on: e.target.value })}
              />
            )}
          </Field>
        )}
        <TextField
          label="Note (optional)"
          value={form.note}
          onChange={(v) => onChange({ note: v })}
        />
      </div>

      <div className="mt-1 grid grid-cols-2 gap-3">
        <button type="submit" className="btn btn-primary min-h-13 text-lg" disabled={saving}>
          {saving ? "Saving…" : "Review order"}
        </button>
        <button
          type="button"
          className="btn btn-outline min-h-13 border-2 border-brand-600 text-lg text-brand-700"
          disabled={saving}
          onClick={onSaveDraft}
        >
          Save draft
        </button>
      </div>
    </section>
  );
}

function LineCard({
  line: l,
  first,
  prices,
  pricing,
  amount,
  error,
  open,
  onToggle,
  onChange,
  onRemove,
  onFocus,
}: {
  line: LineForm;
  first: boolean;
  prices?: Prices;
  pricing: boolean;
  amount: string | null;
  error?: NonNullable<OrderErrors["line"]>[string];
  open: boolean;
  onToggle: () => void;
  onChange: (patch: Partial<LineForm>) => void;
  onRemove: () => void;
  onFocus: () => void;
}) {
  const units = prices?.units ?? [];
  const unit = units.find((u) => u.unit_code === l.unit_code);
  const only = units.length === 1 ? units[0]?.unit_code : undefined;
  useEffect(() => {
    if (!l.unit_code && only) onChange({ unit_code: only });
  }, [l.unit_code, only, onChange]);
  const qty = parseQuantity(l.quantity);
  const price = l.override ? l.override_price : (unit?.price ?? null);
  const [name, ...rest] = l.sku_label.split(", ");
  return (
    <li
      className={clsx(
        "flex flex-col gap-2 py-3",
        first && "-mx-2 rounded-control bg-brand-50/60 px-2",
      )}
      data-testid="order-line"
    >
      <div className="grid grid-cols-[minmax(0,1fr)_auto_auto] items-start gap-3">
        <div className="min-w-0">
          <button type="button" className="text-left text-lg font-bold text-ink" onClick={onFocus}>
            {name}
          </button>
          <p className="text-sm text-ink-muted">
            {unit && unit.base_quantity > 1
              ? l.base_unit
                ? packLabel(l.base_unit, unit.base_quantity, unit.unit_code).replace(" / ", " per ")
                : `${unit.base_quantity} per ${unit.unit_code}`
              : rest.join(", ") || l.unit_code}
          </p>
          <p className="text-sm text-ink">
            {price ? (
              `${formatKes(price)} × ${l.quantity || "—"}`
            ) : pricing ? (
              "Pricing…"
            ) : l.unit_code ? (
              <span className="font-semibold text-danger">No price for this customer</span>
            ) : (
              "Choose the unit"
            )}
            {l.override && (
              <span className="chip ml-2 bg-warning-50 px-2 py-0.5 text-xs text-warning">
                Hand price
              </span>
            )}
          </p>
        </div>
        <Stepper
          label={`Quantity of ${l.sku_label}`}
          value={l.quantity}
          onChange={(v) => onChange({ quantity: v })}
          invalid={!!error?.quantity}
        />
        <button
          type="button"
          className="grid size-10 place-items-center rounded-full text-danger hover:bg-danger-50"
          aria-label={`Remove ${l.sku_label}`}
          onClick={onRemove}
        >
          <X aria-hidden className="size-6" strokeWidth={2.5} />
        </button>
      </div>
      <div className="flex items-center justify-between gap-3">
        <button
          type="button"
          className="inline-flex items-center gap-1 text-sm font-semibold text-brand-700"
          aria-expanded={open}
          onClick={onToggle}
        >
          Options
          <ChevronDown aria-hidden className={clsx("size-4 transition", open && "rotate-180")} />
        </button>
        <p className="text-lg font-bold text-ink tabular-nums">
          {qty && amount ? formatKes(amount) : "—"}
        </p>
      </div>
      {error?.quantity && <p className="text-sm text-danger">{error.quantity}</p>}
      {open && (
        <div className="flex flex-col gap-3 rounded-control border border-line bg-white/70 p-3">
          <div className="grid gap-3 sm:grid-cols-2">
            <SelectField
              label={`Unit for ${l.sku_label}`}
              value={l.unit_code}
              error={error?.unit}
              placeholder={pricing ? "Loading…" : "Choose…"}
              options={units.map((u) => ({ value: u.unit_code, label: u.unit_name }))}
              onChange={(v) => onChange({ unit_code: v })}
            />
            <SelectField
              label={`If ${l.sku_label} is short`}
              value={l.if_short}
              options={[
                { value: "backorder", label: "Backorder" },
                { value: "cancel", label: "Cancel the rest" },
              ]}
              onChange={(v) => onChange({ if_short: v as LineForm["if_short"] })}
            />
          </div>
          {unit?.price && (
            <p className="text-sm">
              List price <span className="font-semibold">{formatKes(unit.price)}</span> ·{" "}
              {unit.source_label}
            </p>
          )}
          <label className="flex min-h-11 items-center gap-2 text-sm font-semibold">
            <input
              type="checkbox"
              className="size-4 accent-brand-600"
              checked={l.override}
              onChange={(e) => onChange({ override: e.target.checked })}
            />
            Type a price (needs approval)
          </label>
          {l.override && (
            <div className="grid gap-3">
              <Field label={`Price for ${l.sku_label} (KES)`} error={error?.price}>
                {(p) => (
                  <input
                    {...p}
                    inputMode="decimal"
                    className={inputClass}
                    value={l.override_price}
                    onChange={(e) => onChange({ override_price: e.target.value })}
                  />
                )}
              </Field>
              <TextField
                label={`Reason for the price of ${l.sku_label}`}
                value={l.override_reason}
                error={error?.reason}
                onChange={(v) => onChange({ override_reason: v })}
                hint="The approver reads this."
              />
            </div>
          )}
        </div>
      )}
    </li>
  );
}
