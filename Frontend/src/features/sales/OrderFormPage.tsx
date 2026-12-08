//! New order and edit draft (designs O2, walk-in O2w): channel and its reference, customer
//! (the shared picker), delivery address or collect at the branch, selling branch, requested
//! delivery date, and the lines: item, sale unit, whole quantity, what to do if short, and a
//! price typed by hand with its reason (every hand price needs approval). The availability
//! panel (X2) follows the line in focus. "Save draft" writes the draft; "Review & confirm" saves
//! it and opens the review (O3). One Idempotency-Key per intent; a stale edit says so.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Plus, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField, TextField } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCustomer } from "../customers/api";
import { useCustomerPrices } from "../customers/agreementsApi";
import { CustomerChip } from "../customers/CustomerChip";
import { CustomerPicker } from "../customers/CustomerPicker";
import { useCurrentMe } from "../me/MeContext";
import { SkuSearch } from "../procurement/SkuPicker";
import { useCall } from "../telesales/api";
import { formatKes } from "../products/priceMath";
import { Loading, NoAccess } from "../products/ProductsShell";
import { localToday } from "../products/stockLabels";
import {
  useCreateOrder,
  useReplaceOrder,
  useSalesOrder,
  type OrderChannel,
  type SalesOrder,
} from "./api";
import { AvailabilityPanel } from "./AvailabilityPanel";
import {
  apiOrderErrors,
  CHANNELS,
  checkOrder,
  emptyForm,
  formFromOrder,
  hasErrors,
  lineAmount,
  newLine,
  ORDER_ERROR,
  orderBody,
  parseQuantity,
  salesAccess,
  SOURCE_LABEL,
  type LineForm,
  type OrderErrors,
  type OrderForm,
} from "./orders";
import { ChannelIcon, OrderStaleNotice } from "./parts";
import { SalesShell } from "./SalesShell";

export interface NewOrderSearch {
  channel?: OrderChannel;
  customer?: string;
  /** The telesales call the order is taken in (T2): shown with a way back to it. */
  call?: string;
}

export function NewOrderPage({ channel, customer, call }: NewOrderSearch) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const site = access.createSites[0]?.id ?? "";
  // A new order opened from a customer page starts with that customer.
  const prefill = useCustomer(customer ?? "");
  const label = channel === "walk_in" ? "Walk-in sale" : "New order";
  if (!access.createSites.length)
    return (
      <SalesShell crumbs={[{ label }]}>
        <NoAccess what="new orders" />
      </SalesShell>
    );
  if (customer && prefill.isPending)
    return (
      <SalesShell crumbs={[{ label }]}>
        <Loading />
      </SalesShell>
    );
  const c = prefill.data;
  return (
    <SalesShell crumbs={[{ label }]}>
      {call && <OnCall callId={call} />}
      <OrderFormView
        initial={{
          ...emptyForm(site, channel),
          customer: c ? { id: c.id, code: c.code, name: c.name, status: c.status } : null,
        }}
      />
    </SalesShell>
  );
}

/** The call this order is taken in, with the way back to it (T2). */
function OnCall({ callId }: { callId: string }) {
  const call = useCall(callId);
  if (!call.data || call.data.status !== "in_progress") return null;
  return (
    <div
      role="status"
      className="glass mx-auto mb-5 flex max-w-6xl flex-wrap items-center justify-between gap-3 border-l-4 border-brand-500 px-5 py-3"
    >
      <p className="font-semibold">
        On call {call.data.reference} with {call.data.customer_name}
      </p>
      <Link to="/telesales/calls/$callId" params={{ callId }} className="btn btn-outline">
        Back to the call
      </Link>
    </div>
  );
}

export function EditOrderPage({ id }: { id: string }) {
  const order = useSalesOrder(id);
  return (
    <SalesShell crumbs={[{ label: order.data?.reference ?? "Order" }, { label: "Edit" }]}>
      {order.isPending ? (
        <Loading />
      ) : order.error ? (
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <ErrorNotice error={order.error} friendly={ORDER_ERROR} />
          <Link to="/sales/orders" className="btn btn-outline">
            Back to orders
          </Link>
        </div>
      ) : order.data.status !== "draft" ? (
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <h1 className="text-xl font-bold">This order can&apos;t be edited</h1>
          <p>
            Only a draft is edited. After confirmation, cancel what is left with a reason and make a
            new order if needed.
          </p>
          <Link to="/sales/orders/$orderId" params={{ orderId: id }} className="btn btn-outline">
            Back to {order.data.reference}
          </Link>
        </div>
      ) : (
        <OrderFormView
          key={order.data.version}
          initial={formFromOrder(order.data)}
          order={order.data}
          onReload={() => void order.refetch()}
        />
      )}
    </SalesShell>
  );
}

function OrderFormView({
  initial,
  order,
  onReload,
}: {
  initial: OrderForm;
  order?: SalesOrder;
  onReload?: () => void;
}) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const navigate = useNavigate();
  const today = localToday();
  const [form, setForm] = useState<OrderForm>(initial);
  const [errors, setErrors] = useState<OrderErrors>({});
  const [focus, setFocus] = useState<string | null>(initial.lines[0]?.key ?? null);
  const [picking, setPicking] = useState(false);
  const create = useCreateOrder();
  const replace = useReplaceOrder(order?.id ?? "");
  const idem = useIdempotencyKey();
  const saving = create.isPending || replace.isPending;
  const failed = order ? replace.error : create.error;
  const stale = failed?.code === "VERSION_CONFLICT";
  const set = (patch: Partial<OrderForm>) => setForm((f) => ({ ...f, ...patch }));

  const customer = useCustomer(form.customer?.id ?? "");
  const addresses = form.customer ? (customer.data?.addresses ?? []) : [];
  const walkIn = form.channel === "walk_in";
  const focused = form.lines.find((l) => l.key === focus) ?? null;

  const updateLine = (key: string, patch: Partial<LineForm>) =>
    setForm((f) => ({ ...f, lines: f.lines.map((l) => (l.key === key ? { ...l, ...patch } : l)) }));

  const save = (then: "detail" | "review") => {
    const found = checkOrder(form, today);
    if (then === "review" && form.lines.length === 0)
      found.lines = "Add at least one line to review.";
    setErrors(found);
    if (hasErrors(found)) return;
    const onSuccess = (o: SalesOrder) => {
      idem.renew();
      void navigate(
        then === "review"
          ? { to: "/sales/orders/$orderId/review", params: { orderId: o.id } }
          : { to: "/sales/orders/$orderId", params: { orderId: o.id } },
      );
    };
    const onError = (err: {
      status: number;
      fields: Array<{ field: string; message: string }>;
    }) => {
      if (err.status >= 400 && err.status < 500) idem.renew();
      setErrors(apiOrderErrors(err.fields, form.lines));
    };
    if (order)
      replace.mutate(
        { body: orderBody(form, order.version), key: idem.key() },
        { onSuccess, onError },
      );
    else create.mutate({ body: orderBody(form), key: idem.key() }, { onSuccess, onError });
  };

  return (
    <form
      className="mx-auto flex max-w-6xl flex-col gap-5"
      onSubmit={(e) => {
        e.preventDefault();
        save("review");
      }}
      noValidate
    >
      <header>
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
          {order ? `Edit ${order.reference}` : walkIn ? "Walk-in sale" : "New order"}
        </h1>
        <p className="mt-1">
          {order
            ? "A draft: prices and stock are checked again when you review it."
            : "Saved as a draft until you review and confirm it."}
        </p>
      </header>

      {stale && onReload && <OrderStaleNotice onReload={onReload} error={failed ?? undefined} />}
      {failed && !stale && !failed.fields.length && (
        <ErrorNotice error={failed} friendly={ORDER_ERROR} />
      )}

      <section
        aria-labelledby="channel-heading"
        className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <h2 id="channel-heading" className="text-lg font-bold">
          Channel &amp; source
        </h2>
        <fieldset className="flex flex-wrap gap-2">
          <legend className="sr-only">Channel</legend>
          {CHANNELS.map((c) => (
            <label
              key={c}
              className={clsx(
                "inline-flex min-h-11 cursor-pointer items-center gap-2 rounded-control border px-3 font-semibold",
                form.channel === c
                  ? "border-brand-500 bg-brand-50 text-brand-700"
                  : "border-line bg-white",
              )}
            >
              <input
                type="radio"
                name="channel"
                className="sr-only"
                checked={form.channel === c}
                onChange={() =>
                  set({
                    channel: c,
                    ...(c === "walk_in" ? { fulfilment: "collect" as const } : {}),
                  })
                }
              />
              <ChannelIcon channel={c} />
              {c === "walk_in"
                ? "Walk-in"
                : c === "whatsapp"
                  ? "WhatsApp"
                  : c.charAt(0).toUpperCase() + c.slice(1)}
            </label>
          ))}
        </fieldset>
        <TextField
          label={SOURCE_LABEL[form.channel]}
          value={form.source_reference}
          onChange={(v) => set({ source_reference: v })}
          hint="Recorded on the order; no message or call is linked automatically."
        />
      </section>

      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-[minmax(0,1fr)_20rem]">
        <div className="flex min-w-0 flex-col gap-5">
          <section
            aria-labelledby="customer-heading"
            className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
          >
            <h2 id="customer-heading" className="text-lg font-bold">
              Customer &amp; delivery
            </h2>
            {form.customer ? (
              <div className="flex flex-col gap-1.5">
                <span className="text-sm font-semibold text-ink">Customer</span>
                <div className="flex min-h-11 flex-wrap items-center gap-3">
                  <CustomerChip customer={form.customer} link={false} />
                  <button
                    type="button"
                    className="btn btn-ghost px-3"
                    onClick={() => set({ customer: null, delivery_label: "" })}
                  >
                    Change
                  </button>
                </div>
              </div>
            ) : (
              <CustomerPicker
                value={null}
                error={errors.customer}
                onChange={(c) =>
                  c &&
                  set({
                    customer: { id: c.id, code: c.code, name: c.name, status: c.status },
                    delivery_label: "",
                  })
                }
              />
            )}
            {form.customer && form.customer.status !== "active" && (
              <p
                role="alert"
                className="rounded-control bg-warning-50 px-3 py-2 text-sm font-semibold text-warning"
              >
                {form.customer.status === "blocked"
                  ? "This customer is blocked: no new orders."
                  : "This customer is on hold: you can save a draft, but it can't be confirmed."}
              </p>
            )}
            <div className="grid gap-4 sm:grid-cols-2">
              <SelectField
                label="Selling branch"
                value={form.site_id}
                error={errors.site}
                options={access.createSites.map((s) => ({ value: s.id, label: s.name }))}
                onChange={(v) => set({ site_id: v })}
                hint="Stock is reserved here; other branches are information only."
              />
              {walkIn ? (
                <p className="self-end text-sm text-ink-subtle">Collect at the branch counter.</p>
              ) : (
                <SelectField
                  label="Deliver to"
                  value={form.fulfilment === "collect" ? "__collect" : form.delivery_label}
                  error={errors.delivery}
                  placeholder={form.customer ? "Default address" : "Choose the customer first"}
                  options={[
                    ...addresses.map((a) => ({
                      value: a.label,
                      label: `${a.label} · ${a.address}${a.route_code ? ` (${a.route_code})` : ""}`,
                    })),
                    { value: "__collect", label: "Collect at branch" },
                  ]}
                  onChange={(v) =>
                    v === "__collect"
                      ? set({ fulfilment: "collect", delivery_label: "" })
                      : set({ fulfilment: "delivery", delivery_label: v })
                  }
                />
              )}
              {!walkIn && (
                <Field label="Requested delivery" error={errors.requested}>
                  {(p) => (
                    <input
                      {...p}
                      type="date"
                      min={today}
                      className={inputClass}
                      value={form.requested_delivery_on}
                      onChange={(e) => set({ requested_delivery_on: e.target.value })}
                    />
                  )}
                </Field>
              )}
              <TextField
                label="Note (optional)"
                value={form.note}
                onChange={(v) => set({ note: v })}
              />
            </div>
          </section>

          <section
            aria-labelledby="lines-heading"
            className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
          >
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 id="lines-heading" className="text-lg font-bold">
                Lines
              </h2>
              {!picking && (
                <button
                  type="button"
                  className="btn btn-outline"
                  disabled={!form.customer}
                  onClick={() => setPicking(true)}
                >
                  <Plus aria-hidden className="size-5" /> Add product
                </button>
              )}
            </div>
            {!form.customer && (
              <p className="text-sm text-ink-subtle">
                Choose the customer first: prices depend on it.
              </p>
            )}
            {picking && (
              <div className="rounded-control border border-line bg-white/60 p-3">
                <SkuSearch
                  onPick={(sku) => {
                    const l = newLine(sku);
                    setForm((f) => ({ ...f, lines: [...f.lines, l] }));
                    setFocus(l.key);
                    setPicking(false);
                  }}
                />
                <button
                  type="button"
                  className="btn btn-outline mt-2"
                  onClick={() => setPicking(false)}
                >
                  Cancel
                </button>
              </div>
            )}
            {errors.lines && (
              <p role="alert" className="text-sm text-danger">
                {errors.lines}
              </p>
            )}
            {form.lines.length > 0 && (
              <ul aria-label="Order lines" className="flex flex-col divide-y divide-line">
                {form.lines.map((l) => (
                  <LineRow
                    key={l.key}
                    line={l}
                    customerId={form.customer?.id ?? null}
                    siteId={form.site_id}
                    focused={l.key === focus}
                    error={errors.line?.[l.key]}
                    onFocus={() => setFocus(l.key)}
                    onChange={(patch) => updateLine(l.key, patch)}
                    onRemove={() =>
                      setForm((f) => ({ ...f, lines: f.lines.filter((x) => x.key !== l.key) }))
                    }
                  />
                ))}
              </ul>
            )}
            <LinesTotal form={form} />
          </section>
        </div>

        <div className="lg:sticky lg:top-4 lg:self-start">
          <AvailabilityPanel
            customerId={form.customer?.id ?? null}
            siteId={form.site_id}
            skuId={focused?.sku_id ?? null}
            skuLabel={focused?.sku_label}
            unitCode={focused?.unit_code}
          />
        </div>
      </div>

      <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
        <Link
          to={order ? "/sales/orders/$orderId" : "/sales/orders"}
          params={order ? { orderId: order.id } : {}}
          className="btn btn-ghost"
        >
          Cancel
        </Link>
        <button
          type="button"
          className="btn btn-outline"
          disabled={saving}
          onClick={() => save("detail")}
        >
          Save draft
        </button>
        <button type="submit" className="btn btn-primary" disabled={saving}>
          {saving ? "Saving…" : "Review & confirm →"}
        </button>
      </div>
    </form>
  );
}

function LineRow({
  line: l,
  customerId,
  siteId,
  focused,
  error,
  onFocus,
  onChange,
  onRemove,
}: {
  line: LineForm;
  customerId: string | null;
  siteId: string;
  focused: boolean;
  error?: NonNullable<OrderErrors["line"]>[string];
  onFocus: () => void;
  onChange: (patch: Partial<LineForm>) => void;
  onRemove: () => void;
}) {
  const prices = useCustomerPrices(customerId ?? "", customerId ? l.sku_id : null, siteId);
  const units = prices.data?.units ?? [];
  const unit = units.find((u) => u.unit_code === l.unit_code);
  const only = units.length === 1 ? units[0]?.unit_code : undefined;
  useEffect(() => {
    if (!l.unit_code && only) onChange({ unit_code: only });
  }, [l.unit_code, only, onChange]);
  const price = l.override ? l.override_price : (unit?.price ?? null);
  const qty = parseQuantity(l.quantity);
  const amount = qty ? lineAmount(price, qty) : null;
  return (
    <li
      className={clsx(
        "flex flex-col gap-3 py-3",
        focused && "-mx-2 rounded-control bg-brand-50/40 px-2",
      )}
      onFocusCapture={onFocus}
      data-testid="order-line"
    >
      <div className="flex items-start justify-between gap-3">
        <button
          type="button"
          className="min-w-0 text-left font-semibold break-words"
          onClick={onFocus}
        >
          {l.sku_label}
        </button>
        <button
          type="button"
          className="btn btn-ghost -mt-1 px-2"
          aria-label={`Remove ${l.sku_label}`}
          onClick={onRemove}
        >
          <Trash2 aria-hidden className="size-5" />
        </button>
      </div>
      <div className="grid gap-3 sm:grid-cols-[10rem_8rem_minmax(0,1fr)_9rem]">
        <SelectField
          label={`Unit for ${l.sku_label}`}
          value={l.unit_code}
          error={error?.unit}
          placeholder={prices.isPending ? "Loading…" : "Choose…"}
          options={units.map((u) => ({ value: u.unit_code, label: u.unit_name }))}
          onChange={(v) => onChange({ unit_code: v })}
        />
        <Field label={`Quantity of ${l.sku_label}`} error={error?.quantity}>
          {(p) => (
            <input
              {...p}
              inputMode="numeric"
              className={inputClass}
              value={l.quantity}
              onChange={(e) => onChange({ quantity: e.target.value })}
            />
          )}
        </Field>
        <div className="flex flex-col gap-1.5">
          <span className="text-sm font-semibold text-ink">Price</span>
          <p className="min-h-11 content-center text-sm">
            {unit?.price ? (
              <>
                <span
                  className={clsx(
                    "font-semibold tabular-nums",
                    l.override && "text-ink-subtle line-through",
                  )}
                >
                  {formatKes(unit.price)}
                </span>{" "}
                · {unit.source_label}
              </>
            ) : l.unit_code && !prices.isPending ? (
              <span className="font-semibold text-danger">No price for this customer</span>
            ) : (
              "—"
            )}
          </p>
        </div>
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
        <div className="grid gap-3 sm:grid-cols-[10rem_minmax(0,1fr)]">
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
      <p className="text-right text-sm tabular-nums">
        Amount <span className="font-bold">{amount ? formatKes(amount) : "—"}</span>
      </p>
    </li>
  );
}

/** The count; the total is worked out on the review from the server's prices. */
function LinesTotal({ form }: { form: OrderForm }) {
  return form.lines.length > 0 ? (
    <p className="border-t border-line pt-3 text-right text-sm text-ink-subtle">
      {form.lines.length} {form.lines.length === 1 ? "line" : "lines"} · the review shows the total
      at today&apos;s prices
    </p>
  ) : null;
}
