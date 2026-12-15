//! Order entry (plan `sales-module-unified` phases 2–3, designs U2, U3, U4; O2 before it): one
//! page for every way an order arrives. Its header follows the mode (orderEntry `entryMode`):
//! - an incoming call (U2): the green call bar, "New sales order", "Phone · Incoming call", the
//!   call reference, who created it and the salesperson, and the customer strip with the
//!   available credit;
//! - a callback or other outgoing call (U3): the call bar, "Callback order", the callback's
//!   reason ("Callback completed when call outcome is saved");
//! - an email or WhatsApp order typed in by hand (U4), and walk-in or other orders: the
//!   provenance card (customer, subject, reference, customer PO, attachment, received by,
//!   entered by, salesperson).
//! The body is the same: "Find medicines" (FindMedicines) and "Current order" (CurrentOrder).
//! "Save draft" writes the draft and stays (the order number appears); attachments picked
//! before the first save are uploaded once the draft exists. "Review order" saves and opens the
//! review (O3). One Idempotency-Key per intent; a stale edit says so. No discounts (BD-47).

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import {
  FileText,
  Info,
  Mail,
  MessageCircle,
  Paperclip,
  Phone,
  PhoneOutgoing,
  UserRound,
  type LucideIcon,
} from "lucide-react";
import { useState, type ReactNode } from "react";
import type { ApiError } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCustomer, type Customer } from "../customers/api";
import { CustomerPicker } from "../customers/CustomerPicker";
import { LEVEL_LABEL } from "../customers/labels";
import { useCurrentMe } from "../me/MeContext";
import { formatKes } from "../products/priceMath";
import { Loading, NoAccess } from "../products/ProductsShell";
import { localToday } from "../products/stockLabels";
import { useCall, useCallbackRecord, useDesk, type CallRecord } from "../telesales/api";
import { CallBar } from "../telesales/CallBar";
import { telesalesAccess } from "../telesales/telesales";
import {
  useCreateOrder,
  useMembers,
  useReplaceOrder,
  useSalesOrder,
  useSalesOrders,
  useUploadAttachment,
  useViewAttachment,
  type OrderChannel,
  type SalesOrder,
} from "./api";
import { CurrentOrder } from "./CurrentOrder";
import { FindMedicines, type AddedSku, type PickedProduct } from "./FindMedicines";
import {
  attachmentProblem,
  entryChip,
  entryMode,
  entryTitle,
  people,
  type EntryMode,
  type Person,
} from "./orderEntry";
import {
  apiOrderErrors,
  CHANNEL_LABEL,
  CHANNELS,
  checkOrder,
  emptyForm,
  formFromOrder,
  hasErrors,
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
import { initials } from "./orderView";
import { ChannelIcon, OrderStaleNotice } from "./parts";
import { SalesShell } from "./SalesShell";

export interface NewOrderSearch {
  channel?: OrderChannel;
  customer?: string;
  /** The call the order is taken in: its bar stays on top (U2, U3). */
  call?: string;
}

/** What a save leaves for the page it reopens as (the edit page). */
interface Notice {
  saved?: boolean;
  upload?: string[];
}
const notices = new Map<string, Notice>();
const takeNotice = (id?: string): Notice => {
  if (!id) return {};
  const n = notices.get(id) ?? {};
  notices.delete(id);
  return n;
};

export function NewOrderPage({ channel, customer, call }: NewOrderSearch) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const site = access.createSites[0]?.id ?? "";
  // A new order opened from a customer page or a call starts with that customer.
  const prefill = useCustomer(customer ?? "");
  // On a live call the crumb names the page as its title does ("New sales order", "Callback order").
  const opened = useCall(call ?? "");
  const live = opened.data?.status === "in_progress" ? opened.data : null;
  const label = live
    ? entryTitle(entryMode(channel ?? "phone", live), {
        channel: channel ?? "phone",
        callback: Boolean(live.callback_id),
      })
    : channel === "walk_in"
      ? "Walk-in sale"
      : "New order";
  const tab = call ? "desk" : "orders";
  if (!access.createSites.length)
    return (
      <SalesShell tab={tab} crumbs={[{ label }]}>
        <NoAccess what="new orders" />
      </SalesShell>
    );
  if (customer && prefill.isPending)
    return (
      <SalesShell tab={tab} crumbs={[{ label }]}>
        <Loading />
      </SalesShell>
    );
  const c = prefill.data;
  return (
    <SalesShell tab={tab} crumbs={[{ label }]}>
      <OrderFormView
        callId={call}
        initial={{
          ...emptyForm(site, channel),
          customer: c ? { id: c.id, code: c.code, name: c.name, status: c.status } : null,
        }}
      />
    </SalesShell>
  );
}

export function EditOrderPage({ id, call }: { id: string; call?: string }) {
  const order = useSalesOrder(id);
  return (
    <SalesShell
      tab={call ? "desk" : "orders"}
      crumbs={[{ label: order.data?.reference ?? "Order" }, { label: "Edit" }]}
    >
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
            new order if needed; the delivery can still be changed on the order.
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
          callId={call}
          onReload={() => void order.refetch()}
        />
      )}
    </SalesShell>
  );
}

function OrderFormView({
  initial,
  order,
  callId,
  onReload,
}: {
  initial: OrderForm;
  order?: SalesOrder;
  callId?: string;
  onReload?: () => void;
}) {
  const me = useCurrentMe();
  const access = salesAccess(me);
  const tele = telesalesAccess(me);
  const navigate = useNavigate();
  const today = localToday();
  const [notice] = useState(() => takeNotice(order?.id));
  const [form, setForm] = useState<OrderForm>(initial);
  const [errors, setErrors] = useState<OrderErrors>({});
  const [picked, setPicked] = useState<PickedProduct | null>(null);
  const [openLines, setOpenLines] = useState<Set<string>>(new Set());
  const [files, setFiles] = useState<File[]>([]);
  const [fileErrors, setFileErrors] = useState<string[]>(notice.upload ?? []);
  const create = useCreateOrder();
  const replace = useReplaceOrder(order?.id ?? "");
  const upload = useUploadAttachment();
  const idem = useIdempotencyKey();
  const saving = create.isPending || replace.isPending || upload.isPending;
  const failed = order ? replace.error : create.error;
  const stale = failed?.code === "VERSION_CONFLICT";
  const set = (patch: Partial<OrderForm>) => setForm((f) => ({ ...f, ...patch }));

  // The call: the one the page was opened with, else the agent's call in progress with this
  // customer (after a save, on the review and back).
  const opened = useCall(callId ?? "");
  const desk = useDesk(tele.sites[0]?.id, tele.any && !callId);
  const deskCall = desk.data?.open_call;
  const live: CallRecord | null =
    opened.data ??
    (deskCall && deskCall.customer_id === form.customer?.id ? deskCall : null) ??
    null;
  const call = live?.status === "in_progress" ? live : null;
  const mode = entryMode(form.channel, call);
  const callback = useCallbackRecord(call?.callback_id);

  const customer = useCustomer(form.customer?.id ?? "");
  const addresses = form.customer ? (customer.data?.addresses ?? []) : [];
  const members = useMembers(me.organization_permissions.includes("identity.user.read"));
  const seen = useSalesOrders({ limit: 100 }, access.read && !call);
  const team = people(
    { id: me.user_id, name: me.display_name },
    members.data,
    (seen.data?.items ?? []).map((o) => ({ id: o.salesperson_id, name: o.salesperson_name })),
    [
      { id: order?.received_by, name: order?.received_by_name },
      { id: order?.salesperson_id, name: order?.salesperson_name },
    ],
  );
  const nameOf = (id: string) => team.find((p) => p.id === id)?.name;
  const salesperson = form.salesperson_id
    ? (nameOf(form.salesperson_id) ?? order?.salesperson_name ?? "—")
    : me.display_name;
  const createdBy = order?.created_by_name ?? me.display_name;

  const updateLine = (key: string, patch: Partial<LineForm>) =>
    setForm((f) => ({ ...f, lines: f.lines.map((l) => (l.key === key ? { ...l, ...patch } : l)) }));
  const addLine = (sku: AddedSku, unit: string, qty: number) => {
    setErrors((e) => ({ ...e, lines: undefined }));
    setForm((f) => {
      const same = f.lines.find((l) => l.sku_id === sku.id && l.unit_code === unit);
      if (same)
        return {
          ...f,
          lines: f.lines.map((l) =>
            l === same ? { ...l, quantity: String((parseQuantity(l.quantity) ?? 0) + qty) } : l,
          ),
        };
      return {
        ...f,
        lines: [...f.lines, { ...newLine(sku), unit_code: unit, quantity: String(qty) }],
      };
    });
  };

  const pickFiles = (list: FileList | null) => {
    const chosen = [...(list ?? [])];
    const problems = chosen.map(attachmentProblem).filter((p): p is string => !!p);
    const good = chosen.filter((f) => !attachmentProblem(f));
    setFileErrors(problems);
    if (!good.length) return;
    if (order)
      for (const file of good)
        upload.mutate(
          { orderId: order.id, file },
          { onError: (e) => setFileErrors((x) => [...x, `${file.name}: ${e.message}`]) },
        );
    else setFiles((f) => [...f, ...good]);
  };

  const save = (then: "stay" | "review") => {
    const found = checkOrder(form, today);
    if (then === "review" && form.lines.length === 0)
      found.lines = "Add at least one line to review.";
    setErrors(found);
    if (hasErrors(found)) return;
    // A call's order carries the call reference ("Phone · Call desk" on the order).
    const sent =
      call && !form.source_reference.trim() ? { ...form, source_reference: call.reference } : form;
    const onSuccess = async (o: SalesOrder) => {
      idem.renew();
      const upFailed: string[] = [];
      for (const file of files) {
        try {
          await upload.mutateAsync({ orderId: o.id, file });
        } catch (e) {
          upFailed.push(`${file.name}: ${(e as ApiError).message}`);
        }
      }
      setFiles([]);
      if (then === "review" && !upFailed.length)
        return void navigate({ to: "/sales/orders/$orderId/review", params: { orderId: o.id } });
      notices.set(o.id, { saved: true, upload: upFailed });
      void navigate({
        to: "/sales/orders/$orderId/edit",
        params: { orderId: o.id },
        search: call ? { call: call.id } : {},
        replace: true,
      });
    };
    const onError = (err: ApiError) => {
      if (err.status >= 400 && err.status < 500) idem.renew();
      setErrors(apiOrderErrors(err.fields, form.lines));
    };
    if (order)
      replace.mutate(
        { body: orderBody(sent, order.version), key: idem.key() },
        { onSuccess: (o) => void onSuccess(o), onError },
      );
    else
      create.mutate(
        { body: orderBody(sent), key: idem.key() },
        { onSuccess: (o) => void onSuccess(o), onError },
      );
  };

  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        save("review");
      }}
      noValidate
    >
      {call && <CallBar call={call} orderId={order?.id} />}

      {mode === "incoming" || mode === "callback" ? (
        <CallHeader
          mode={mode}
          call={call!}
          reason={callback.data?.reason ?? null}
          createdBy={createdBy}
          salesperson={salesperson}
          customer={customer.data}
          customerName={form.customer?.name ?? call!.customer_name}
        />
      ) : (
        <ManualHeader
          mode={mode}
          form={form}
          order={order}
          errors={errors}
          customer={customer.data}
          team={team}
          createdBy={createdBy}
          pending={files}
          onChange={set}
          onPickFiles={pickFiles}
        />
      )}

      {notice.saved && order && !stale && (
        <p
          role="status"
          className="rounded-control bg-success-50 px-4 py-2.5 font-semibold text-success"
        >
          Draft {order.reference} saved.
        </p>
      )}
      {fileErrors.length > 0 && (
        <div role="alert" className="rounded-control bg-danger-50 px-4 py-2.5 text-sm text-danger">
          {fileErrors.map((m) => (
            <p key={m}>{m}</p>
          ))}
        </div>
      )}
      {errors.provenance && (
        <p role="alert" className="rounded-control bg-danger-50 px-4 py-2.5 text-sm text-danger">
          {errors.provenance}
        </p>
      )}
      {stale && onReload && <OrderStaleNotice onReload={onReload} error={failed ?? undefined} />}
      {failed && !stale && !failed.fields.length && (
        <ErrorNotice error={failed} friendly={ORDER_ERROR} />
      )}
      {form.customer && form.customer.status !== "active" && (
        <p
          role="alert"
          className="rounded-control bg-warning-50 px-4 py-2.5 text-sm font-semibold text-warning"
        >
          {form.customer.status === "blocked"
            ? "This customer is blocked: no new orders."
            : "This customer is on hold: you can save a draft, but it can't be confirmed."}
        </p>
      )}

      <div className="grid grid-cols-[minmax(0,1fr)] gap-4 lg:grid-cols-[minmax(0,1.6fr)_minmax(22rem,1fr)]">
        <FindMedicines
          customerId={form.customer?.id ?? null}
          siteId={form.site_id}
          locations={me.branches.filter((b) => b.branch.active).map((b) => b.branch)}
          selected={picked}
          onSelect={setPicked}
          onAdd={addLine}
        />
        <CurrentOrder
          form={form}
          order={order}
          errors={errors}
          sites={access.createSites}
          addresses={addresses}
          today={today}
          saving={saving}
          open={openLines}
          onToggle={(key) =>
            setOpenLines((s) => {
              const next = new Set(s);
              if (next.has(key)) next.delete(key);
              else next.add(key);
              return next;
            })
          }
          onLine={updateLine}
          onRemove={(key) =>
            setForm((f) => ({ ...f, lines: f.lines.filter((x) => x.key !== key) }))
          }
          onFocusLine={(l) => setPicked({ skuId: l.sku_id, label: l.sku_label })}
          onChange={set}
          onSaveDraft={() => save("stay")}
        />
      </div>
      {!order && (
        <p className="text-right text-sm">
          <Link to="/sales/orders" className="link">
            Leave without saving
          </Link>
        </p>
      )}
    </form>
  );
}

// ------------------------------------------------------------------- headers

const strip = "glass flex flex-wrap items-center gap-x-6 gap-y-2 px-4 py-3 sm:px-6";
const sep = "border-l border-line pl-6";

function Chip({ mode, channel }: { mode: EntryMode; channel: OrderChannel }) {
  const Icon: LucideIcon =
    mode === "callback"
      ? PhoneOutgoing
      : mode === "incoming"
        ? Phone
        : channel === "email"
          ? Mail
          : channel === "whatsapp"
            ? MessageCircle
            : FileText;
  return (
    <span
      className="chip border border-brand-200 bg-brand-100/70 px-4 py-1.5 text-base text-brand-700"
      data-testid="entry-chip"
    >
      <Icon aria-hidden className="size-5" /> {entryChip(mode, channel)}
    </span>
  );
}

function Fact({ label, value }: { label: string; value: ReactNode }) {
  return (
    <p className="text-ink-muted">
      {label}: <span className="font-semibold text-ink">{value}</span>
    </p>
  );
}

/** U2 / U3: title, chip and the call's facts, then the customer strip. */
function CallHeader({
  mode,
  call,
  reason,
  createdBy,
  salesperson,
  customer,
  customerName,
}: {
  mode: "incoming" | "callback";
  call: CallRecord;
  reason: string | null;
  createdBy: string;
  salesperson: string;
  customer?: Customer;
  customerName: string;
}) {
  const town =
    customer?.addresses.find((a) => a.is_default)?.town ??
    customer?.addresses.find((a) => a.town)?.town ??
    null;
  const callLink = (
    <Link
      to="/telesales/calls/$callId"
      params={{ callId: call.id }}
      className="font-bold text-ink hover:text-brand-700"
    >
      {call.reference}
    </Link>
  );
  const title = entryTitle(mode, { channel: "phone", callback: !!call.callback_id });
  return (
    <>
      <header className={strip}>
        <h1 className="text-3xl font-extrabold tracking-tight">{title}</h1>
        <Chip mode={mode} channel="phone" />
        {mode === "incoming" ? (
          <>
            <p className={sep}>
              <span className="text-ink-muted">Call reference:</span> {callLink}
            </p>
            <div className={sep}>
              <Fact label="Created by" value={createdBy} />
            </div>
            <div className={sep}>
              <Fact label="Salesperson" value={salesperson} />
            </div>
          </>
        ) : (
          <>
            {reason && (
              <p className="text-ink">
                <span className="font-semibold">Reason:</span> {reason}
              </p>
            )}
            {call.callback_id && (
              <p className={clsx(sep, "flex items-center gap-2 text-ink-muted")}>
                <Info aria-hidden className="size-5" /> Callback completed when call outcome is
                saved.
              </p>
            )}
          </>
        )}
      </header>
      {mode === "incoming" ? (
        <div className={strip} data-testid="customer-strip">
          <span
            aria-hidden
            className="grid size-11 shrink-0 place-items-center rounded-full bg-brand-100 font-extrabold text-brand-700"
          >
            {initials(customerName)}
          </span>
          <p className="text-xl font-bold text-ink">{customerName}</p>
          <p className={sep}>
            {[town, customer ? `${LEVEL_LABEL[customer.price_level]} pricing` : null]
              .filter(Boolean)
              .join(" · ")}
          </p>
          {customer?.credit.available != null && (
            <p className="ml-auto rounded-control bg-brand-50 px-4 py-1.5">
              Available credit:{" "}
              <span className="font-bold text-ink tabular-nums">
                {formatKes(customer.credit.available)}
              </span>
            </p>
          )}
        </div>
      ) : (
        <div className={clsx(strip, "py-2.5")} data-testid="customer-strip">
          <p>
            <span className="text-ink-muted">Call ref ·</span> {callLink}
          </p>
          <p className={sep}>
            <span className="text-ink-muted">Customer:</span>{" "}
            <span className="font-bold text-ink">{customerName}</span>
            {town && ` · ${town}`}
          </p>
          <div className={sep}>
            <Fact label="Created by" value={createdBy} />
          </div>
          <div className={sep}>
            <Fact label="Salesperson" value={salesperson} />
          </div>
        </div>
      )}
    </>
  );
}

const small = clsx(inputClass, "min-h-9 py-1 text-sm");

function Row({
  icon: Icon,
  label,
  children,
}: {
  icon: LucideIcon;
  label: string;
  children: ReactNode;
}) {
  return (
    <label className="grid grid-cols-[1.25rem_8.5rem_minmax(0,1fr)] items-center gap-2 text-sm">
      <Icon aria-hidden className="size-4 text-ink-muted" />
      <span className="text-ink">{label}:</span>
      {children}
    </label>
  );
}

/** U4 (and walk-in, other): title, chip, the channel, and the provenance card. */
function ManualHeader({
  mode,
  form,
  order,
  errors,
  customer,
  team,
  createdBy,
  pending,
  onChange,
  onPickFiles,
}: {
  mode: EntryMode;
  form: OrderForm;
  order?: SalesOrder;
  errors: OrderErrors;
  customer?: Customer;
  team: Person[];
  createdBy: string;
  pending: File[];
  onChange: (patch: Partial<OrderForm>) => void;
  onPickFiles: (files: FileList | null) => void;
}) {
  const view = useViewAttachment(order?.id ?? "");
  const town =
    customer?.addresses.find((a) => a.is_default)?.town ??
    customer?.addresses.find((a) => a.town)?.town ??
    null;
  const contact = customer?.contacts.find((k) => k.is_primary) ?? customer?.contacts[0];
  const c = form.channel;
  const refLabel =
    c === "email" ? "Email reference" : c === "whatsapp" ? "Message reference" : SOURCE_LABEL[c];
  const attachments = order?.attachments ?? [];
  return (
    <>
      <header className="flex flex-wrap items-center gap-x-5 gap-y-3 px-1">
        <h1 className="text-3xl font-extrabold tracking-tight">
          {entryTitle(mode, { channel: c, reference: order?.reference })}
        </h1>
        <Chip mode={mode} channel={c} />
        <fieldset className="flex flex-wrap gap-1.5 sm:ml-auto">
          <legend className="sr-only">Channel</legend>
          {CHANNELS.map((ch) => (
            <label
              key={ch}
              className={clsx(
                "inline-flex min-h-10 cursor-pointer items-center gap-1.5 rounded-full border px-3 text-sm font-semibold",
                c === ch ? "border-brand-500 bg-brand-50 text-brand-700" : "border-line bg-white",
              )}
            >
              <input
                type="radio"
                name="channel"
                className="sr-only"
                checked={c === ch}
                onChange={() =>
                  onChange({
                    channel: ch,
                    ...(ch === "walk_in" ? { fulfilment: "collect" as const } : {}),
                  })
                }
              />
              <ChannelIcon channel={ch} />
              {CHANNEL_LABEL[ch]}
            </label>
          ))}
        </fieldset>
      </header>

      <section
        aria-label="Source & provenance"
        className="glass grid grid-cols-[minmax(0,1fr)] gap-x-6 gap-y-4 px-4 py-4 sm:px-6 lg:grid-cols-[minmax(14rem,0.9fr)_minmax(0,1.4fr)_minmax(0,1fr)]"
      >
        <div className="flex min-w-0 items-start gap-4 lg:border-r lg:border-line lg:pr-6">
          {form.customer ? (
            <>
              <span
                aria-hidden
                className="grid size-14 shrink-0 place-items-center rounded-full bg-brand-100 text-xl font-extrabold text-brand-700"
              >
                {initials(form.customer.name)}
              </span>
              <div className="min-w-0">
                <p className="text-xl font-bold text-ink">{form.customer.name}</p>
                <p className="text-ink-muted">
                  {[contact?.name, town].filter(Boolean).join(" · ") || form.customer.code}
                </p>
                <button
                  type="button"
                  className="mt-1 text-sm font-semibold text-brand-700"
                  onClick={() => onChange({ customer: null, delivery_label: "" })}
                >
                  Change customer
                </button>
              </div>
            </>
          ) : (
            <div className="w-full">
              <CustomerPicker
                value={null}
                error={errors.customer}
                onChange={(cu) =>
                  cu &&
                  onChange({
                    customer: { id: cu.id, code: cu.code, name: cu.name, status: cu.status },
                    delivery_label: "",
                  })
                }
              />
            </div>
          )}
        </div>

        <div className="flex min-w-0 flex-col gap-2 lg:border-r lg:border-line lg:pr-6">
          {c === "email" && (
            <Row icon={Mail} label="Email subject">
              <input
                className={small}
                value={form.source_subject}
                onChange={(e) => onChange({ source_subject: e.target.value })}
              />
            </Row>
          )}
          <Row icon={FileText} label={refLabel}>
            <input
              className={small}
              value={form.source_reference}
              onChange={(e) => onChange({ source_reference: e.target.value })}
            />
          </Row>
          <Row icon={FileText} label="Customer PO">
            <input
              className={small}
              value={form.customer_po}
              onChange={(e) => onChange({ customer_po: e.target.value })}
            />
          </Row>
          <div className="grid grid-cols-[1.25rem_8.5rem_minmax(0,1fr)] items-start gap-2 text-sm">
            <Paperclip aria-hidden className="mt-1 size-4 text-ink-muted" />
            <span className="pt-0.5 text-ink">Attachment:</span>
            <div className="flex min-w-0 flex-col gap-1">
              {attachments.map((a) => (
                <p
                  key={a.id}
                  className="flex flex-wrap items-center gap-1"
                  data-testid="attachment"
                >
                  <span className="truncate">{a.file_name}</span> ·{" "}
                  <button
                    type="button"
                    className="font-semibold text-brand-700 underline underline-offset-2"
                    onClick={() => view.mutate(a)}
                  >
                    View
                  </button>
                </p>
              ))}
              {pending.map((f) => (
                <p key={f.name} className="text-ink-muted" data-testid="attachment-pending">
                  {f.name} · uploaded when you save
                </p>
              ))}
              <input
                type="file"
                aria-label="Attachment"
                accept=".pdf,.png,.jpg,.jpeg,.webp,application/pdf,image/png,image/jpeg,image/webp"
                multiple
                className="max-w-full text-sm file:mr-2 file:rounded-full file:border file:border-line file:bg-white file:px-3 file:py-1 file:font-semibold"
                onChange={(e) => {
                  onPickFiles(e.target.files);
                  e.target.value = "";
                }}
              />
              <ErrorNotice error={view.error} />
            </div>
          </div>
        </div>

        <div className="flex min-w-0 flex-col gap-2">
          <Row icon={UserRound} label="Received by">
            <select
              className={small}
              value={form.received_by}
              onChange={(e) => onChange({ received_by: e.target.value })}
            >
              <option value="">—</option>
              {team.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </Row>
          <div className="grid grid-cols-[1.25rem_8.5rem_minmax(0,1fr)] items-center gap-2 text-sm">
            <UserRound aria-hidden className="size-4 text-ink-muted" />
            <span className="text-ink">Entered by:</span>
            <span className="font-medium text-ink">{createdBy}</span>
          </div>
          <Row icon={UserRound} label="Salesperson">
            <select
              className={small}
              value={form.salesperson_id || team[0]?.id || ""}
              onChange={(e) => onChange({ salesperson_id: e.target.value })}
            >
              {team.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          </Row>
        </div>
      </section>
    </>
  );
}
