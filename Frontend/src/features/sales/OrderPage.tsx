//! Order detail (plan `sales-module-unified` phase 1, designs U5 "Order confirmed" and U6
//! "Allocated"; replaces O4's layout). Left: the title by status with the order number and the
//! channel chip, the customer strip, the stepper (Confirmed → Awaiting allocation | Allocated →
//! Picking → Dispatched → Delivered; a banner instead before confirmation or once cancelled),
//! the order items and total, and the delivery (source warehouse → customer). "View order"
//! opens the fulfilment detail: each line's reserved, backordered, cancelled, picked,
//! dispatched and delivered units, the batches held, and per-line cancel. Right: the status
//! summary with every action the status allows (edit, review & confirm, approval, extend the
//! hold, edit the delivery address until the order is on a delivery run, hand over, cancel),
//! source & provenance (reference, subject, customer PO, salesperson, the files
//! kept with the order and its calls), and the event history from the audit log. The agent's
//! call in progress with this customer stays on top (OpenCallBar). No discounts (BD-47); no
//! via-branch delivery.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import {
  ArrowLeft,
  ArrowRight,
  Ban,
  Briefcase,
  Check,
  CircleCheck,
  Clock,
  Download,
  FileText,
  HandCoins,
  Info,
  MapPin,
  MessageCircle,
  Package,
  Paperclip,
  Pencil,
  Phone,
  ReceiptText,
  ShieldCheck,
  Truck,
  UserRound,
  Users,
  Warehouse,
  XCircle,
  type LucideIcon,
} from "lucide-react";
import { useState, type ReactNode } from "react";
import type { ApiError } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCustomer } from "../customers/api";
import { OrderBalancePanel } from "../finance/balanceHolds/BalancePanel";
import { TakePaymentPanel } from "../finance/takePayment/TakePaymentPanel";
import { invoiceAccess } from "../finance/invoices/invoices";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Loading } from "../products/ProductsShell";
import { formatDate, localToday } from "../products/stockLabels";
import { OpenCallBar } from "../telesales/CallBar";
import { CallDirectionIcon, OutcomeLabel } from "../telesales/parts";
import { formatTime } from "../telesales/telesales";
import { useHandOver } from "../warehouse/api";
import { WAREHOUSE_ERROR, warehouseAccess } from "../warehouse/warehouse";
import {
  useCancelOrder,
  useChangeDelivery,
  useExtendHold,
  useOrderEvents,
  useSalesOrder,
  useViewAttachment,
  type OrderLine,
  type SalesOrder,
} from "./api";
import { usePlainDocuments } from "./documentStyle";
import { eventItems, mayChangeDelivery } from "./orderEntry";
import {
  activity,
  holdTime,
  openUnits,
  ORDER_ERROR,
  pending,
  PRICE_SOURCE_LABEL,
  salesAccess,
  stamp,
  whatsappLink,
  whatsappText,
} from "./orders";
import {
  channelEntry,
  initials,
  ORDER_TITLE,
  orderProgress,
  reachOf,
  type Progress,
  type Tone,
} from "./orderView";
import { ChannelChip, OrderStaleNotice, ReasonDialog } from "./parts";
import { SalesShell } from "./SalesShell";
import { salesTabs } from "./salesTabs";

export function OrderPage({
  id,
  cancel,
  delivery,
}: {
  id: string;
  cancel?: boolean;
  delivery?: boolean;
}) {
  const order = useSalesOrder(id);
  return (
    <SalesShell
      tab="orders"
      crumbs={[
        { label: "Sales orders", to: "/sales/orders" },
        { label: order.data?.reference ?? "Order" },
      ]}
    >
      {order.isPending ? (
        <Loading />
      ) : order.error ? (
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <h1 className="text-xl font-bold">
            {order.error.status === 404 ? "Order not found" : "Couldn't load this order"}
          </h1>
          <ErrorNotice error={order.error} friendly={ORDER_ERROR} />
          <Link to="/sales/orders" className="btn btn-outline">
            Back to Sales orders
          </Link>
        </div>
      ) : (
        <OrderView
          order={order.data}
          askCancel={!!cancel}
          askDelivery={!!delivery}
          onReload={() => void order.refetch()}
        />
      )}
    </SalesShell>
  );
}

type Cancelling = { line: OrderLine | null };

const TONE_BOX: Record<Tone, string> = {
  success: "bg-success-50 text-success",
  info: "bg-info-50 text-brand-700",
  warning: "bg-warning-50 text-warning",
  danger: "bg-danger-50 text-danger",
  muted: "bg-line/50 text-ink-muted",
};

const TITLE_ICON: Record<SalesOrder["status"], { icon: LucideIcon; className: string }> = {
  draft: { icon: Pencil, className: "bg-line/70 text-ink-muted" },
  awaiting_approval: { icon: Clock, className: "bg-warning-50 text-warning" },
  confirmed: { icon: Check, className: "bg-success text-white" },
  picking: { icon: Package, className: "bg-brand-600 text-white" },
  packed: { icon: Package, className: "bg-brand-600 text-white" },
  dispatched: { icon: Truck, className: "bg-brand-600 text-white" },
  partly_delivered: { icon: Truck, className: "bg-warning text-white" },
  delivered: { icon: Check, className: "bg-success text-white" },
  cancelled: { icon: XCircle, className: "bg-danger-50 text-danger" },
};

function OrderView({
  order: o,
  askCancel,
  askDelivery,
  onReload,
}: {
  order: SalesOrder;
  askCancel: boolean;
  askDelivery: boolean;
  onReload: () => void;
}) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const access = salesAccess(me);
  const { plain } = usePlainDocuments(o.customer_id);
  const draft = o.status === "draft";
  const waiting = o.status === "awaiting_approval";
  const reconfirm = waiting && o.hold_expired;
  const mayWrite = draft ? access.create(o.site.id) : access.confirm(o.site.id);
  const extend = useExtendHold(o.id);
  const cancel = useCancelOrder(o.id);
  const extendKey = useIdempotencyKey();
  const cancelKey = useIdempotencyKey();
  const open = o.lines.some((l) => openUnits(l) > 0);
  const mayCancel = o.status !== "cancelled" && (draft || open) && mayWrite;
  // The Sales orders ⋯ menu's "Cancel order" opens this page with the dialog up.
  const [cancelling, setCancelling] = useState<Cancelling | null>(
    askCancel && mayCancel ? { line: null } : null,
  );
  const [details, setDetails] = useState(false);
  const mayDeliver = mayChangeDelivery(o);
  // The Sales orders ⋯ menu's "Edit delivery address" opens this page with the dialog up.
  const [delivering, setDelivering] = useState(askDelivery && mayDeliver);
  const closeDelivery = () => {
    setDelivering(false);
    if (askDelivery)
      void navigate({ to: "/sales/orders/$orderId", params: { orderId: o.id }, replace: true });
  };
  const error: ApiError | null = extend.error ?? null;
  const toDecide = pending(o);
  const cancelLabel = draft || waiting ? "Cancel order…" : "Cancel remainder…";
  const handOver = useHandOver(o.id);
  const handOverKey = useIdempotencyKey();
  // A collect order goes over the counter (G10): in one step when nothing is picked yet, or
  // from staging once the warehouse has picked and checked it (nothing staged or on the road).
  const mayHandOver =
    o.fulfilment === "collect" &&
    ["confirmed", "picking", "packed"].includes(o.status) &&
    o.lines.every((l) => l.staged_quantity === 0 && l.in_transit_quantity === 0) &&
    o.lines.some((l) => l.reserved_quantity + l.packed_quantity > 0) &&
    warehouseAccess(me).handOver(o.site.id);
  const stale =
    error?.code === "VERSION_CONFLICT" ||
    cancel.error?.code === "VERSION_CONFLICT" ||
    handOver.error?.code === "VERSION_CONFLICT";
  const hasNote = o.lines.some(
    (l) => l.packed_quantity + l.in_transit_quantity + l.delivered_quantity > 0,
  );
  const seesInvoices = invoiceAccess(me).read;
  const progress = orderProgress(o);

  const doHandOver = () =>
    handOver.mutate(
      { expected_version: o.version, key: handOverKey.key() },
      {
        onSuccess: () => handOverKey.renew(),
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) handOverKey.renew();
        },
      },
    );
  const doExtend = () =>
    extend.mutate(
      { expected_version: o.version, key: extendKey.key() },
      {
        onSuccess: () => extendKey.renew(),
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) extendKey.renew();
        },
      },
    );
  const closeCancel = () => {
    cancel.reset();
    setCancelling(null);
    if (askCancel)
      void navigate({ to: "/sales/orders/$orderId", params: { orderId: o.id }, replace: true });
  };
  const doCancel = (reason: string) =>
    cancel.mutate(
      {
        key: cancelKey.key(),
        body: { expected_version: o.version, reason, line_no: cancelling?.line?.line_no ?? null },
      },
      {
        onSuccess: () => {
          cancelKey.renew();
          closeCancel();
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) cancelKey.renew();
          if (e.code === "VERSION_CONFLICT") setCancelling(null);
        },
      },
    );

  const title = TITLE_ICON[o.status];
  const TitleIcon = title.icon;
  const onCancelLine =
    !draft && o.status !== "cancelled" && mayWrite
      ? (line: OrderLine) => setCancelling({ line })
      : undefined;

  return (
    <div className="flex flex-col gap-4">
      <OpenCallBar customerId={o.customer_id} orderId={o.id} />
      {askDelivery && !mayDeliver && (
        <p role="status" className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
          The delivery can&apos;t be changed now: the order is on a delivery run, delivered or
          cancelled.
        </p>
      )}
      <div className="grid grid-cols-[minmax(0,1fr)] gap-5 lg:grid-cols-[minmax(0,1fr)_22rem] xl:grid-cols-[minmax(0,1fr)_25rem]">
        <section
          aria-labelledby="order-title"
          className="glass flex min-w-0 flex-col gap-4 px-4 py-5 sm:px-6"
        >
          <header className="flex flex-wrap items-center gap-x-4 gap-y-2 border-b border-line pb-4">
            <span
              aria-hidden
              className={clsx(
                "grid size-10 shrink-0 place-items-center rounded-full",
                title.className,
              )}
            >
              <TitleIcon className="size-6" strokeWidth={3} />
            </span>
            <h1
              id="order-title"
              className="flex flex-wrap items-center gap-x-4 gap-y-2 text-2xl font-extrabold tracking-tight sm:text-3xl"
            >
              <span>{ORDER_TITLE[o.status]}</span>{" "}
              <span className="rounded-control bg-brand-100/80 px-3 py-1 text-lg font-bold text-ink tabular-nums sm:text-xl">
                {o.reference}
              </span>
            </h1>
            <ChannelChip
              channel={o.channel}
              text={channelEntry(o.channel, o.source_reference)}
              large
            />
          </header>

          <CustomerStrip order={o} />

          {progress.steps ? (
            <Stepper steps={progress.steps} />
          ) : (
            <Banner banner={progress.banner!} />
          )}

          {o.hold_expired && !progress.banner && (
            <p
              role="status"
              className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning"
            >
              {ORDER_ERROR.HOLD_EXPIRED}
            </p>
          )}
          {handOver.error && <ErrorNotice error={handOver.error} friendly={WAREHOUSE_ERROR} />}
          {stale && (
            <OrderStaleNotice onReload={onReload} error={error ?? cancel.error ?? undefined} />
          )}
          {error && !stale && <ErrorNotice error={error} friendly={ORDER_ERROR} />}

          <OrderItems order={o} />
          <Delivery order={o} onEdit={mayDeliver ? () => setDelivering(true) : undefined} />

          <div className="flex flex-col gap-3 sm:flex-row">
            <button
              type="button"
              className="btn btn-primary sm:flex-1"
              aria-expanded={details}
              aria-controls="order-details"
              onClick={() => setDetails((d) => !d)}
            >
              {details ? "Hide order details" : "View order"}
            </button>
            <Link
              to="/sales/orders/$orderId/print"
              params={{ orderId: o.id }}
              className="btn btn-outline sm:flex-1"
            >
              <Download aria-hidden className="size-4" /> Download order summary
            </Link>
            <Link to="/sales/orders" className="btn btn-outline sm:flex-1">
              <ArrowLeft aria-hidden className="size-4" /> Back to Sales orders
            </Link>
          </div>
          {details && (
            <div id="order-details">
              <Lines order={o} onCancelLine={onCancelLine} />
            </div>
          )}
        </section>

        <aside aria-label="Order status and history" className="flex min-w-0 flex-col gap-5">
          <section aria-labelledby="status-heading" className="glass flex flex-col gap-3 px-5 py-5">
            <h2 id="status-heading" className="text-xl font-bold">
              Status summary
            </h2>
            <p
              data-testid="status-summary"
              className={clsx(
                "flex items-center gap-3 rounded-control px-4 py-3.5 text-base font-bold",
                TONE_BOX[progress.summary.tone],
              )}
            >
              <Package aria-hidden className="size-6 shrink-0" />
              {progress.summary.text}
            </p>
            {waiting && !o.hold_expired && o.hold_expires_at && (
              <p className="text-sm">
                Stock held until{" "}
                <span className="font-semibold text-ink">{holdTime(o.hold_expires_at)}</span>
              </p>
            )}
            <div className="flex flex-col gap-2">
              {draft && access.create(o.site.id) && (
                <Link
                  to="/sales/orders/$orderId/edit"
                  params={{ orderId: o.id }}
                  className="btn btn-outline"
                >
                  <Pencil aria-hidden className="size-4" /> Edit draft
                </Link>
              )}
              {((draft && access.create(o.site.id)) ||
                (reconfirm && access.confirm(o.site.id))) && (
                <Link
                  to="/sales/orders/$orderId/review"
                  params={{ orderId: o.id }}
                  className="btn btn-primary"
                >
                  {reconfirm ? "Confirm again" : "Review & confirm"}
                </Link>
              )}
              {waiting && toDecide.length > 0 && !o.hold_expired && (
                <Link
                  to="/sales/orders/$orderId/approval"
                  params={{ orderId: o.id }}
                  className={clsx(
                    "btn",
                    toDecide.some((e) => e.can_decide) ? "btn-primary" : "btn-outline",
                  )}
                >
                  <ShieldCheck aria-hidden className="size-4" /> Approval
                </Link>
              )}
              {waiting && !o.hold_expired && access.confirm(o.site.id) && (
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={doExtend}
                  disabled={extend.isPending}
                >
                  <Clock aria-hidden className="size-4" />
                  {extend.isPending ? "Extending…" : "Extend reservation"}
                </button>
              )}
              {mayDeliver && !draft && (
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={() => setDelivering(true)}
                >
                  <MapPin aria-hidden className="size-4" /> Edit delivery address
                </button>
              )}
              {mayHandOver && (
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={doHandOver}
                  disabled={handOver.isPending}
                >
                  <HandCoins aria-hidden className="size-4" />
                  {handOver.isPending ? "Handing over…" : "Hand over at the counter"}
                </button>
              )}
              {mayCancel && (
                <button
                  type="button"
                  className="btn btn-danger-outline"
                  onClick={() => setCancelling({ line: null })}
                >
                  <Ban aria-hidden className="size-4" /> {cancelLabel}
                </button>
              )}
            </div>
            <div className="flex flex-wrap gap-2 border-t border-line pt-3">
              <a
                href={whatsappLink(whatsappText(o, plain))}
                target="_blank"
                rel="noopener noreferrer"
                className="btn btn-ghost min-h-10 px-3 text-sm"
              >
                <MessageCircle aria-hidden className="size-4" /> Share on WhatsApp
              </a>
              {hasNote && (
                <Link
                  to="/warehouse/orders/$orderId/delivery-note"
                  params={{ orderId: o.id }}
                  className="btn btn-ghost min-h-10 px-3 text-sm"
                >
                  <FileText aria-hidden className="size-4" /> Delivery note
                </Link>
              )}
              {seesInvoices && !draft && (
                <Link
                  to="/finance/invoices"
                  search={{ q: o.reference }}
                  className="btn btn-ghost min-h-10 px-3 text-sm"
                >
                  <ReceiptText aria-hidden className="size-4" /> Invoices
                </Link>
              )}
            </div>
          </section>

          <TakePaymentPanel orderId={o.id} siteId={o.site.id} status={o.status} />
          <OrderBalancePanel orderId={o.id} siteId={o.site.id} status={o.status} />
          <Provenance order={o} />
          <EventHistory order={o} />
        </aside>

        {cancelling && (
          <ReasonDialog
            title={
              cancelling.line
                ? `Cancel what is left of line ${cancelling.line.line_no}`
                : `${cancelLabel.replace("…", "")} ${o.reference}`
            }
            description={
              cancelling.line
                ? `${cancelling.line.sku_label}: ${openUnits(cancelling.line)} ${cancelling.line.unit_code} still open. Reserved stock goes back on the shelf.`
                : draft
                  ? "The draft is kept, marked cancelled."
                  : "Reserved stock goes back on the shelf and waiting lines stop waiting."
            }
            action={cancelling.line ? "Cancel the line" : "Cancel the order"}
            pending={cancel.isPending}
            error={cancel.error}
            onSubmit={doCancel}
            onClose={closeCancel}
          />
        )}
        {delivering && <DeliveryDialog order={o} onClose={closeDelivery} onReload={onReload} />}
      </div>
    </div>
  );
}

/** Edit delivery address: one of the customer's addresses or collect at the source warehouse,
 *  and the requested date (until the order is on a delivery run). */
function DeliveryDialog({
  order: o,
  onClose,
  onReload,
}: {
  order: SalesOrder;
  onClose: () => void;
  onReload: () => void;
}) {
  const customer = useCustomer(o.customer_id);
  const addresses = customer.data?.addresses ?? [];
  const change = useChangeDelivery(o.id);
  const idem = useIdempotencyKey();
  const [choice, setChoice] = useState(
    o.fulfilment === "collect" ? "__collect" : (o.delivery?.label ?? ""),
  );
  const [date, setDate] = useState(o.requested_delivery_on ?? "");
  const [error, setError] = useState<string>();
  const stale = change.error?.code === "VERSION_CONFLICT";
  const submit = () => {
    if (!choice) return setError("Choose an address or collect.");
    setError(undefined);
    const collect = choice === "__collect";
    change.mutate(
      {
        key: idem.key(),
        body: {
          expected_version: o.version,
          fulfilment: collect ? "collect" : "delivery",
          delivery_label: collect ? null : choice,
          requested_delivery_on: collect ? null : date || null,
        },
      },
      {
        onSuccess: () => {
          idem.renew();
          onClose();
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) idem.renew();
        },
      },
    );
  };
  return (
    <Dialog
      open
      onOpenChange={(v) => !v && onClose()}
      title="Edit delivery address"
      description={`${o.reference} · ${o.customer_name}`}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <Field label="Deliver to" error={error}>
          {(p) => (
            <select
              {...p}
              className={inputClass}
              value={choice}
              onChange={(e) => setChoice(e.target.value)}
            >
              <option value="">{customer.isPending ? "Loading…" : "Choose…"}</option>
              {addresses.map((a) => (
                <option key={a.label} value={a.label}>
                  {a.label} · {a.address}
                </option>
              ))}
              <option value="__collect">Collect at {o.site.name}</option>
            </select>
          )}
        </Field>
        {choice !== "__collect" && (
          <Field label="Requested delivery (optional)">
            {(p) => (
              <input
                {...p}
                type="date"
                min={localToday()}
                className={inputClass}
                value={date}
                onChange={(e) => setDate(e.target.value)}
              />
            )}
          </Field>
        )}
        {stale ? (
          <OrderStaleNotice
            onReload={() => {
              onReload();
              onClose();
            }}
            error={change.error ?? undefined}
          />
        ) : (
          <ErrorNotice error={change.error} friendly={ORDER_ERROR} />
        )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Close
          </button>
          <button type="submit" className="btn btn-primary" disabled={change.isPending}>
            {change.isPending ? "Saving…" : "Save delivery"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

/** Avatar initials, name, the contact to speak to, and the town (designs U5/U6). */
function CustomerStrip({ order: o }: { order: SalesOrder }) {
  const me = useCurrentMe();
  const customer = useCustomer(o.customer_id);
  const reach = customer.data ? reachOf(customer.data.contacts) : null;
  const town =
    o.delivery?.town ??
    customer.data?.addresses.find((a) => a.is_default)?.town ??
    customer.data?.addresses.find((a) => a.town)?.town ??
    null;
  const name = salesTabs(me).customers ? (
    <Link
      to="/sales/customers/$customerId"
      params={{ customerId: o.customer_id }}
      className="hover:text-brand-700"
    >
      {o.customer_name}
    </Link>
  ) : (
    o.customer_name
  );
  return (
    <div className="flex flex-wrap items-center gap-x-5 gap-y-2">
      <span
        aria-hidden
        className="grid size-14 shrink-0 place-items-center rounded-full bg-brand-100 text-xl font-extrabold text-brand-700"
      >
        {initials(o.customer_name)}
      </span>
      <p className="min-w-0 text-xl font-bold text-ink">
        {name}
        <span className="block text-xs font-medium text-ink-subtle">{o.customer_code}</span>
      </p>
      {reach?.name && (
        <p className="flex items-center gap-2 border-l border-line pl-5 text-ink">
          <UserRound aria-hidden className="size-5 text-ink-muted" />
          <span className="sr-only">Contact:</span> {reach.name}
        </p>
      )}
      {town && (
        <p className="flex items-center gap-2 border-l border-line pl-5 text-ink">
          <MapPin aria-hidden className="size-5 text-ink-muted" />
          <span className="sr-only">Town:</span> {town}
        </p>
      )}
    </div>
  );
}

function Stepper({ steps }: { steps: NonNullable<Progress["steps"]> }) {
  return (
    <ol
      aria-label="Order progress"
      className="inset-card grid grid-cols-5 px-2 py-4 text-center text-xs sm:text-sm"
    >
      {steps.map((s, i) => (
        <li
          key={s.key}
          aria-current={s.state === "current" ? "step" : undefined}
          className="relative flex flex-col items-center gap-2"
        >
          {i > 0 && (
            <span
              aria-hidden
              className={clsx(
                "absolute top-3.5 right-1/2 h-0.5 w-full -translate-x-4",
                s.state === "todo" ? "bg-line" : "bg-success",
              )}
            />
          )}
          <span
            aria-hidden
            className={clsx(
              "relative z-10 grid size-7 place-items-center rounded-full",
              s.state === "done" && "bg-success text-white",
              s.state === "current" && "border-[3px] border-brand-600 bg-white",
              s.state === "todo" && "border-2 border-line bg-white",
            )}
          >
            {s.state === "done" && <Check className="size-4" strokeWidth={3} />}
            {s.state === "current" && <span className="size-3 rounded-full bg-brand-600" />}
          </span>
          <span
            className={clsx(
              "px-1 leading-tight",
              s.state === "current"
                ? "font-bold text-brand-700"
                : s.state === "done"
                  ? "font-semibold text-ink"
                  : "text-ink-muted",
            )}
          >
            {s.label}
            <span className="sr-only">
              {s.state === "done" ? " (done)" : s.state === "current" ? " (now)" : ""}
            </span>
          </span>
        </li>
      ))}
    </ol>
  );
}

function Banner({ banner }: { banner: NonNullable<Progress["banner"]> }) {
  const Icon = banner.tone === "danger" ? XCircle : banner.tone === "warning" ? Clock : Info;
  return (
    <div
      role="status"
      className={clsx("flex items-start gap-3 rounded-control px-4 py-3", TONE_BOX[banner.tone])}
    >
      <Icon aria-hidden className="mt-0.5 size-5 shrink-0" />
      <p>
        <span className="block font-bold">{banner.title}</span>
        <span className="text-sm">{banner.text}</span>
      </p>
    </div>
  );
}

/** "box of 100" from the line's unit and its base units; "box" when it is the base unit. */
const pack = (l: OrderLine) => (l.per_unit > 1 ? `${l.unit_code} of ${l.per_unit}` : l.unit_code);
/** "10 boxes", "1 box", "5 bottles". */
const plural = (n: number, unit: string) =>
  n === 1 ? `${n} ${unit}` : `${n} ${unit}${/(x|s|ch|sh)$/.test(unit) ? "es" : "s"}`;
const money = (v: string | null | undefined) => (v ? formatKes(v).replace(/^KES\s*/, "") : "—");

/** Designs U5/U6 "Order items": #, product, pack, quantity, unit price and line total. */
function OrderItems({ order: o }: { order: SalesOrder }) {
  const draft = o.status === "draft";
  const th = "px-3 py-2.5 font-semibold";
  return (
    <section aria-labelledby="items-heading" className="inset-card min-w-0 px-3 pt-3 pb-3 sm:px-4">
      <h2 id="items-heading" className="px-1 text-xl font-bold">
        Order items
      </h2>
      <div className="relative mt-2 overflow-x-auto rounded-control border border-line bg-white">
        <table className="w-full min-w-[40rem] border-collapse text-sm">
          <caption className="sr-only">The order's lines with their prices</caption>
          <thead className="bg-brand-50/70 text-left text-ink">
            <tr>
              <th scope="col" className={clsx(th, "w-10 text-center")}>
                #
              </th>
              <th scope="col" className={th}>
                Product
              </th>
              <th scope="col" className={th}>
                Pack
              </th>
              <th scope="col" className={clsx(th, "text-right")}>
                Quantity
              </th>
              <th scope="col" className={clsx(th, "text-right")}>
                Unit price (KES)
              </th>
              <th scope="col" className={clsx(th, "text-right")}>
                Line total (KES)
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {o.lines.map((l, i) => {
              const pl = o.preview?.lines.find((x) => x.line_no === l.line_no);
              const price = draft ? pl?.unit_price : l.unit_price;
              const total = draft ? pl?.line_total : l.line_total;
              const notes = [
                l.backordered_quantity > 0 && `${l.backordered_quantity} waiting for stock`,
                l.cancelled_quantity > 0 && `${l.cancelled_quantity} cancelled`,
              ].filter(Boolean);
              return (
                <tr key={l.line_no} data-testid="order-item">
                  <td className="px-3 py-3 text-center tabular-nums">{i + 1}</td>
                  <td className="px-3 py-3">
                    <span className="font-bold text-ink">{l.sku_label}</span>
                    <span className="block text-xs text-ink-subtle">{l.stock_code}</span>
                  </td>
                  <td className="px-3 py-3 whitespace-nowrap">{pack(l)}</td>
                  <td className="px-3 py-3 text-right whitespace-nowrap tabular-nums">
                    {plural(l.quantity, l.unit_code)}
                    {notes.length > 0 && (
                      <span className="block text-xs font-semibold text-warning">
                        {notes.join(" · ")}
                      </span>
                    )}
                  </td>
                  <td className="px-3 py-3 text-right tabular-nums">{money(price)}</td>
                  <td className="px-3 py-3 text-right font-semibold text-ink tabular-nums">
                    {money(total)}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <dl className="mt-3 grid grid-cols-[1fr_auto] items-baseline gap-x-6 gap-y-1 rounded-control bg-brand-50/80 px-4 py-3 text-right text-ink tabular-nums">
        <dt>Subtotal</dt>
        <dd>{formatKes(o.total)}</dd>
        <dt>VAT</dt>
        <dd data-testid="order-vat">{formatKes(o.vat)}</dd>
        <dt className="font-semibold">Total incl. VAT</dt>
        <dd className="text-2xl font-extrabold" data-testid="order-total">
          {formatKes(o.total_with_vat)}
        </dd>
      </dl>
      {draft && (
        <p className="mt-2 flex items-center gap-2 px-1 text-sm text-ink-subtle">
          <Info aria-hidden className="size-4" /> Estimate at today&apos;s prices: prices are frozen
          when the order is confirmed.
        </p>
      )}
    </section>
  );
}

/** Straight from the source warehouse to the customer (no via-branch delivery), or collected. */
function Delivery({ order: o, onEdit }: { order: SalesOrder; onEdit?: () => void }) {
  const collect = o.fulfilment === "collect";
  const node = (Icon: LucideIcon, text: ReactNode) => (
    <span className="flex items-center gap-2 font-medium text-ink">
      <Icon aria-hidden className="size-5 shrink-0 text-ink-muted" /> {text}
    </span>
  );
  return (
    <section aria-labelledby="delivery-heading" className="inset-card px-4 py-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="delivery-heading" className="text-xl font-bold">
          Delivery
        </h2>
        {onEdit && o.status !== "draft" && (
          <button type="button" className="btn btn-ghost min-h-9 px-3 text-sm" onClick={onEdit}>
            <Pencil aria-hidden className="size-4" /> Change
          </button>
        )}
      </div>
      <div className="mt-2 flex flex-col gap-3 md:flex-row md:items-stretch">
        <p className="flex flex-1 flex-wrap items-center gap-x-4 gap-y-2 rounded-control border border-line bg-white px-4 py-3">
          {node(Warehouse, o.site.name)}
          <ArrowRight aria-hidden className="size-5 text-ink-muted" />
          {node(
            Users,
            collect
              ? "Customer collects"
              : o.delivery
                ? `Customer · ${o.delivery.label}`
                : "Customer",
          )}
        </p>
        <p className="flex items-center gap-2 rounded-control border border-line bg-white px-4 py-3">
          {node(Truck, collect ? `Collect at ${o.site.name}` : "Medina transport")}
        </p>
      </div>
      {(o.delivery?.address || o.requested_delivery_on) && !collect && (
        <p className="mt-2 text-sm">
          {o.delivery?.address}
          {o.delivery?.address && o.requested_delivery_on ? " · " : ""}
          {o.requested_delivery_on && `Requested for ${formatDate(o.requested_delivery_on)}`}
        </p>
      )}
    </section>
  );
}

/** Where the order came from and who handled it: the reference, email subject, customer PO,
 *  who received it, entered it and is credited with it, who confirmed and approved it, the
 *  files kept with it and its calls. Only fields the order has are shown. */
function Provenance({ order: o }: { order: SalesOrder }) {
  const view = useViewAttachment(o.id);
  const approvedBy = [
    ...new Set(
      o.exceptions
        .filter((e) => e.status === "approved" && e.decided_by_name)
        .map((e) => e.decided_by_name!),
    ),
  ];
  const opt = (on: unknown, row: { icon: LucideIcon; label: string; value: ReactNode }) =>
    on ? [row] : [];
  const rows: Array<{ icon: LucideIcon; label: string; value: ReactNode }> = [
    {
      icon: o.channel === "whatsapp" ? MessageCircle : FileText,
      label: o.source_reference ? "Reference" : "Channel",
      value: o.source_reference ?? channelEntry(o.channel, null),
    },
    ...opt(o.source_subject, { icon: FileText, label: "Subject", value: o.source_subject }),
    ...opt(o.customer_po, { icon: FileText, label: "Customer PO", value: o.customer_po }),
    ...opt(o.salesperson_name, {
      icon: Briefcase,
      label: "Salesperson",
      value: o.salesperson_name,
    }),
    ...opt(o.confirmed_by_name, {
      icon: CircleCheck,
      label: "Confirmed by",
      value: o.confirmed_by_name,
    }),
    ...opt(approvedBy.length, {
      icon: ShieldCheck,
      label: "Approved by",
      value: approvedBy.join(", "),
    }),
    { icon: Warehouse, label: "Source warehouse", value: o.site.name },
    ...opt(o.note, { icon: Info, label: "Note", value: o.note }),
  ];
  const files = o.attachments ?? [];
  const calls = o.calls ?? [];
  return (
    <section aria-labelledby="provenance-heading" className="glass flex flex-col gap-3 px-5 py-5">
      <h2 id="provenance-heading" className="text-xl font-bold">
        Source &amp; provenance
      </h2>
      <ul className="inset-card divide-y divide-line px-3" data-testid="provenance">
        <li className="flex items-center gap-3 py-2.5">
          <ChannelChip channel={o.channel} />
        </li>
        {rows.map(({ icon: Icon, label, value }) => (
          <li key={label} className="flex items-start gap-3 py-2.5">
            <Icon aria-hidden className="mt-0.5 size-5 shrink-0 text-ink-muted" />
            <p className="min-w-0 text-ink">
              <span className="text-ink-muted">{label}</span> {value}
            </p>
          </li>
        ))}
        {files.map((a) => (
          <li key={a.id} className="flex items-start gap-3 py-2.5" data-testid="attachment">
            <Paperclip aria-hidden className="mt-0.5 size-5 shrink-0 text-ink-muted" />
            <p className="min-w-0 text-ink">
              <span className="text-ink-muted">Attachment</span>{" "}
              <span className="break-all">{a.file_name}</span> ·{" "}
              <button
                type="button"
                className="font-semibold text-brand-700 underline underline-offset-2"
                aria-label={`View ${a.file_name}`}
                onClick={() => view.mutate(a)}
              >
                View
              </button>
            </p>
          </li>
        ))}
        {calls.map((c) => (
          <li key={c.id} className="flex items-start gap-3 py-2.5" data-testid="order-call">
            <Phone aria-hidden className="mt-0.5 size-5 shrink-0 text-ink-muted" />
            <div className="min-w-0 text-ink">
              <p className="flex flex-wrap items-center gap-2">
                <span className="text-ink-muted">Call</span>
                <Link
                  to="/telesales/calls/$callId"
                  params={{ callId: c.id }}
                  className="font-semibold hover:text-brand-700"
                >
                  {c.reference}
                </Link>
                <CallDirectionIcon direction={c.direction} />
                {c.outcome && <OutcomeLabel outcome={c.outcome} />}
              </p>
              <p className="text-sm text-ink-muted">
                {c.agent_name} · {formatDate(c.started_at)} {formatTime(c.started_at)}
                {c.callback_reason && ` · Callback: ${c.callback_reason}`}
              </p>
            </div>
          </li>
        ))}
      </ul>
      <ErrorNotice error={view.error} />
    </section>
  );
}

/** The order's history from the audit log, oldest first; what the order records while it
 *  loads or if the log can't be read. */
function EventHistory({ order }: { order: SalesOrder }) {
  const events = useOrderEvents(order.id, order.version);
  const items =
    events.data && events.data.length
      ? eventItems(events.data, order.exceptions)
      : [...activity(order)].reverse();
  return (
    <section aria-labelledby="events-heading" className="glass flex flex-col gap-3 px-5 py-5">
      <h2 id="events-heading" className="text-xl font-bold">
        Event history
      </h2>
      <ol className="inset-card flex flex-col px-4 py-2" data-testid="activity">
        {items.map((a, i) => {
          const last = i === items.length - 1;
          return (
            <li key={i} className="relative flex gap-3 py-2.5">
              {!last && (
                <span
                  aria-hidden
                  className="absolute top-6 bottom-0 left-[0.4rem] w-0.5 bg-success/40"
                />
              )}
              <span
                aria-hidden
                className={clsx(
                  "relative mt-1.5 size-3.5 shrink-0 rounded-full",
                  last ? "border-2 border-success bg-white" : "bg-success",
                )}
              />
              <p className="min-w-0 text-sm">
                <span className="font-semibold text-ink">{a.text}</span>
                {a.detail && <span className="block text-ink-muted">“{a.detail}”</span>}
                <time dateTime={a.at} className="block text-ink-subtle tabular-nums">
                  {stamp(a.at)}
                </time>
              </p>
            </li>
          );
        })}
      </ol>
    </section>
  );
}

/** "AMX-2406 · exp 30 Jun 2027 · 10": the batches held for a line, in the line's unit. */
function batchText(l: OrderLine): string[] {
  return l.batches.map((b) => {
    const per = l.per_unit || 1;
    const qty =
      b.base_quantity % per === 0
        ? `${b.base_quantity / per}`
        : `${b.base_quantity} base unit${b.base_quantity === 1 ? "" : "s"}`;
    return `${b.lot_number} · exp ${formatDate(b.expires_on)} · ${qty}`;
  });
}

/** "View order": each line's quantities through fulfilment, the price source, the batches
 *  held, and per-line cancel. */
export function Lines({
  order: o,
  onCancelLine,
}: {
  order: SalesOrder;
  onCancelLine?: (line: OrderLine) => void;
}) {
  const draft = o.status === "draft";
  const fulfilled = o.lines.some(
    (l) => l.picked_quantity + l.in_transit_quantity + l.delivered_quantity > 0,
  );
  const th = "px-3 py-2 font-semibold";
  return (
    <section aria-labelledby="lines-heading" className="inset-card min-w-0 px-3 py-3 sm:px-4">
      <h2 id="lines-heading" className="px-1 text-lg font-bold">
        Order details
      </h2>
      <div className="relative mt-2 overflow-x-auto rounded-control border border-line bg-white">
        <table className="w-full min-w-[56rem] border-collapse text-sm">
          <caption className="sr-only">The order's lines and their quantities</caption>
          <thead className="bg-brand-50/70 text-left text-ink">
            <tr>
              <th scope="col" className={th}>
                Line
              </th>
              <th scope="col" className={th}>
                Price · source
              </th>
              <th scope="col" className={clsx(th, "text-right")}>
                Ordered
              </th>
              <th scope="col" className={clsx(th, "text-right")}>
                Reserved
              </th>
              <th scope="col" className={clsx(th, "text-right")}>
                Backordered
              </th>
              <th scope="col" className={clsx(th, "text-right")}>
                Cancelled
              </th>
              {fulfilled && (
                <>
                  <th scope="col" className={clsx(th, "text-right")}>
                    Picked
                  </th>
                  <th scope="col" className={clsx(th, "text-right")}>
                    Dispatched
                  </th>
                  <th scope="col" className={clsx(th, "text-right")}>
                    Delivered
                  </th>
                </>
              )}
              <th scope="col" className={th}>
                {fulfilled ? "Batches" : "Batches reserved"}
              </th>
              {onCancelLine && (
                <th scope="col" className={th}>
                  <span className="sr-only">Actions</span>
                </th>
              )}
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {o.lines.map((l) => {
              const pl = o.preview?.lines.find((x) => x.line_no === l.line_no);
              const price = draft ? pl?.unit_price : l.unit_price;
              const source = draft ? (l.override_price ? "override" : pl?.source) : l.price_source;
              const batches = batchText(l);
              return (
                <tr key={l.line_no} data-testid="detail-line">
                  <td className="px-3 py-2.5">
                    {l.sku_label} · {l.unit_code}
                    <span className="block text-xs text-ink-subtle">{l.stock_code}</span>
                    {l.cancel_reason && (
                      <span className="block text-xs text-ink-subtle">
                        Cancelled: {l.cancel_reason}
                      </span>
                    )}
                  </td>
                  <td className="px-3 py-2.5 whitespace-nowrap">
                    {price ? formatKes(price) : "—"}
                    {source && (
                      <span className="block text-xs text-ink-subtle">
                        {PRICE_SOURCE_LABEL[source] ?? source}
                      </span>
                    )}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">
                    {l.quantity} {l.unit_code}
                  </td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{l.reserved_quantity}</td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{l.backordered_quantity}</td>
                  <td className="px-3 py-2.5 text-right tabular-nums">{l.cancelled_quantity}</td>
                  {fulfilled && (
                    <>
                      <td className="px-3 py-2.5 text-right tabular-nums">{l.picked_quantity}</td>
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {l.in_transit_quantity + l.delivered_quantity}
                      </td>
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {l.delivered_quantity}
                      </td>
                    </>
                  )}
                  <td className="px-3 py-2.5 text-xs">
                    {batches.length
                      ? batches.map((b) => (
                          <span key={b} className="block">
                            {b}
                          </span>
                        ))
                      : "—"}
                  </td>
                  {onCancelLine && (
                    <td className="px-3 py-2.5 text-right">
                      {openUnits(l) > 0 && (
                        <button
                          type="button"
                          className="btn btn-ghost min-h-9 px-3 text-sm"
                          onClick={() => onCancelLine(l)}
                          aria-label={`Cancel the rest of line ${l.line_no}`}
                        >
                          Cancel…
                        </button>
                      )}
                    </td>
                  )}
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <p className="mt-2 px-1 text-xs text-ink-subtle">
        {draft
          ? "Edit is available in draft only. Prices are today's until the order is confirmed."
          : "A confirmed line is never edited: cancel what is left with a reason and make a new order if needed."}
      </p>
    </section>
  );
}
