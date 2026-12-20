//! Purchase orders: the list, the draft form, and the order page with its steps
//! (submit → approve or return → record as sent → receive → close).

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import {
  Download,
  FileText,
  Inbox,
  Mail,
  MessageCircle,
  PackageCheck,
  Pencil,
  Plus,
  Search,
  Send,
  Trash2,
} from "lucide-react";
import { useState, type FormEvent, type ReactNode } from "react";
import { ApiError } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, SelectField, TextField, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { selectableBranches } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import { Facts, Loading } from "../products/ProductsShell";
import { useProcurementAccess } from "./access";
import {
  useAllSupplierItems,
  useCreateOrder,
  useDownloadOrderPdf,
  useOrder,
  useOrderDocument,
  useOrderEmails,
  useOrders,
  useOrderStep,
  useReceipts,
  useSupplier,
  useSuppliers,
  useUpdateOrder,
  whatsappRecipients,
  type IssueMethod,
  type Order,
  type OrderEmail,
  type OrderFilter,
  type OrderLineBody,
  type OrderRecipient,
  type OrderStatus,
  type OrderStep,
  type SupplierOffer,
} from "./api";
import {
  DOCUMENTED,
  ISSUE_METHOD_LABEL,
  ORDER_STATUSES,
  ORDER_STATUS_LABEL,
  ORDER_STATUS_TONE,
  RECEIPT_STATUS_LABEL,
  RECEIPT_STATUS_TONE,
  RECEIVABLE,
  day,
  money,
  orderNumber,
  qty,
  receiptNumber,
} from "./labels";
import { Chip, ProcurementShell } from "./ProcurementShell";
import { SupplierItemPicker } from "./SupplierItemPicker";

export function OrderStatusBadge({ status }: { status: OrderStatus }) {
  return <Chip tone={ORDER_STATUS_TONE[status]}>{ORDER_STATUS_LABEL[status]}</Chip>;
}

function useBranchName() {
  const me = useCurrentMe();
  return (id: string) => me.branches.find((b) => b.branch.id === id)?.branch.name ?? "Other branch";
}

// ---------------------------------------------------------------- list

export function OrdersPage({
  q,
  status,
  supplier,
}: {
  q?: string;
  status?: OrderStatus;
  supplier?: string;
}) {
  const access = useProcurementAccess();
  const navigate = useNavigate();
  const [text, setText] = useState(q ?? "");
  const filterSupplier = useSupplier(supplier);
  const go = (next: { q?: string; status?: OrderStatus; supplier?: string }) =>
    void navigate({
      to: "/procurement",
      search: { q: next.q || undefined, status: next.status, supplier: next.supplier },
      replace: true,
    });

  return (
    <ProcurementShell tab="orders" crumbs={[{ label: "Purchase orders" }]}>
      <div className="mx-auto max-w-5xl">
        <div className="mb-4 flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold text-ink">Purchase orders</h1>
            <p className="text-ink-muted">
              Drafted by procurement, approved by a second person, then sent to the supplier.
            </p>
          </div>
          {access.draft && (
            <Link to="/procurement/orders/new" className="btn btn-primary gap-2">
              <Plus aria-hidden className="size-5" /> New order
            </Link>
          )}
        </div>
        <form
          role="search"
          className="flex flex-col gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            go({ q: text.trim(), status, supplier });
          }}
        >
          <label className="relative">
            <span className="sr-only">Search purchase orders</span>
            <Search
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
            />
            <input
              className={`${inputClass} pl-9`}
              value={text}
              placeholder="Order number or supplier"
              onChange={(e) => {
                setText(e.target.value);
                go({ q: e.target.value.trim(), status, supplier });
              }}
            />
          </label>
          <div role="radiogroup" aria-label="Order status" className="flex flex-wrap gap-1.5">
            {([undefined, ...ORDER_STATUSES] as Array<OrderStatus | undefined>).map((s) => (
              <button
                key={s ?? "all"}
                type="button"
                role="radio"
                aria-checked={status === s}
                onClick={() => go({ q, status: s, supplier })}
                className={clsx(
                  "chip min-h-9 border transition",
                  status === s
                    ? "border-brand-600 bg-brand-600 text-white"
                    : "border-line bg-white/80 text-ink-muted hover:border-brand-400",
                )}
              >
                {s ? ORDER_STATUS_LABEL[s] : "All"}
              </button>
            ))}
          </div>
          {supplier && (
            <p className="flex flex-wrap items-center gap-2 text-sm text-ink-muted">
              Supplier: <strong>{filterSupplier.data?.name ?? "…"}</strong>
              <button
                type="button"
                className="btn btn-ghost min-h-9 text-sm"
                onClick={() => go({ q, status })}
              >
                Show all suppliers
              </button>
            </p>
          )}
        </form>
        <OrderList
          key={`${q ?? ""}-${status ?? ""}-${supplier ?? ""}`}
          filter={{ q, status, supplier_id: supplier }}
        />
      </div>
    </ProcurementShell>
  );
}

function OrderList({ filter }: { filter: OrderFilter }) {
  const [pages, setPages] = useState<Array<string | undefined>>([undefined]);
  return (
    <ul aria-label="Purchase orders" className="glass mt-4 divide-y divide-line overflow-hidden">
      {pages.map((after, i) => (
        <OrderListPage
          key={after ?? "first"}
          filter={{ ...filter, after }}
          first={i === 0}
          last={i === pages.length - 1}
          onMore={(next) => setPages((p) => [...p, next])}
        />
      ))}
    </ul>
  );
}

function OrderListPage({
  filter,
  first,
  last,
  onMore,
}: {
  filter: OrderFilter;
  first: boolean;
  last: boolean;
  onMore: (next: string) => void;
}) {
  const page = useOrders(filter);
  const branchName = useBranchName();
  if (page.isPending)
    return (
      <li>
        <Loading />
      </li>
    );
  if (page.error)
    return (
      <li className="p-4">
        <ErrorNotice error={page.error} />
      </li>
    );
  if (first && page.data.items.length === 0)
    return (
      <li className="px-6 py-8">
        <StatusScreen icon={Inbox} title="No purchase orders">
          <p>Nothing matches this view.</p>
        </StatusScreen>
      </li>
    );
  return (
    <>
      {page.data.items.map((o) => (
        <li key={o.id}>
          <Link
            to="/procurement/orders/$orderId"
            params={{ orderId: o.id }}
            className="flex min-h-16 flex-wrap items-center gap-x-3 gap-y-1 px-4 py-3 transition hover:bg-brand-50/60 sm:px-5"
          >
            <FileText aria-hidden className="size-5 shrink-0 text-brand-600" />
            <span className="min-w-0 flex-1">
              <span className="block font-semibold text-ink">
                {orderNumber(o.number)} · {o.supplier_name}
              </span>
              <span className="block text-sm text-ink-subtle">
                {branchName(o.branch_id)} · {o.lines.length} item{o.lines.length === 1 ? "" : "s"}
                {o.total != null && ` · ${money(o.total)}`}
                {o.expected_on && ` · expected ${day(o.expected_on)}`}
              </span>
            </span>
            <OrderStatusBadge status={o.status} />
          </Link>
        </li>
      ))}
      {last && page.data.next_cursor && (
        <li className="flex justify-center p-3">
          <button
            type="button"
            className="btn btn-outline"
            onClick={() => onMore(page.data.next_cursor as string)}
          >
            Show more
          </button>
        </li>
      )}
    </>
  );
}

// ---------------------------------------------------------------- form

interface LineDraft {
  /** Supplier item id; its SKU and unit go to the API. */
  item: string;
  quantity: string;
  price: string;
}

const blankLine = (): LineDraft => ({ item: "", quantity: "", price: "" });

export function NewOrderPage() {
  return <OrderForm />;
}

export function EditOrderPage({ orderId }: { orderId: string }) {
  const order = useOrder(orderId);
  if (order.isPending)
    return (
      <ProcurementShell tab="orders">
        <Loading />
      </ProcurementShell>
    );
  if (order.error)
    return (
      <ProcurementShell tab="orders">
        <ErrorNotice error={order.error} />
      </ProcurementShell>
    );
  return <OrderForm order={order.data} />;
}

function OrderForm({ order }: { order?: Order }) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const access = useProcurementAccess();
  const branches = selectableBranches(me);
  const create = useCreateOrder();
  const update = useUpdateOrder(order?.id ?? "");
  const idem = useIdempotencyKey();
  const [supplierId, setSupplierId] = useState(order?.supplier_id ?? "");
  // Only the main warehouse buys from suppliers; branches are supplied by transfer.
  const mainWarehouse = branches.find((b) => b.kind === "main_warehouse");
  const branchId = order?.branch_id ?? mainWarehouse?.id ?? "";
  const [expected, setExpected] = useState(order?.expected_on ?? "");
  const [notes, setNotes] = useState(order?.notes ?? "");
  const [lines, setLines] = useState<LineDraft[]>(
    order
      ? order.lines.map((l) => ({
          item: l.supplier_item_id,
          quantity: String(l.quantity),
          price: l.unit_price ?? "",
        }))
      : [blankLine()],
  );
  const suppliers = useSuppliers({ active: true, blocked: false, limit: 200 });
  const items = useAllSupplierItems(supplierId || null);
  const active = items.data?.filter((i) => i.active) ?? [];
  const mutation = order ? update : create;
  const errors = mutation.error instanceof ApiError ? fieldErrors(mutation.error.fields) : {};

  const body = (): OrderLineBody[] =>
    lines
      .filter((l) => l.item)
      .map((l) => {
        const it = active.find((i) => i.id === l.item);
        return {
          sku_id: it?.sku_id ?? "",
          unit_code: it?.unit_code ?? "",
          quantity: Number(l.quantity || 0),
          unit_price: l.price.trim() || null,
        };
      });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const done = (o: Order) =>
      void navigate({ to: "/procurement/orders/$orderId", params: { orderId: o.id } });
    if (order) {
      update.mutate(
        {
          expected_version: order.version,
          expected_on: expected || null,
          notes: notes.trim() || null,
          lines: body(),
        },
        { onSuccess: done },
      );
    } else {
      create.mutate(
        {
          key: idem.key(),
          body: {
            supplier_id: supplierId,
            branch_id: branchId,
            expected_on: expected || null,
            notes: notes.trim() || null,
            lines: body(),
          },
        },
        {
          onSuccess: (o) => {
            idem.renew();
            done(o);
          },
          onError: (err) => {
            if (err.status >= 400 && err.status < 500) idem.renew();
          },
        },
      );
    }
  };

  // Switching keeps only the item found: the other items belong to the old supplier.
  const [switching, setSwitching] = useState<{ offer: SupplierOffer; drops: number } | null>(null);
  const [switched, setSwitched] = useState("");
  const switchTo = (o: SupplierOffer) => {
    setSupplierId(o.item.supplier_id);
    setLines([{ ...blankLine(), item: o.item.id }]);
    setSwitching(null);
    setSwitched(`Supplier changed to ${o.supplier_name}.`);
  };

  const title = order ? `Edit ${orderNumber(order.number)}` : "New purchase order";
  const setLine = (i: number, patch: Partial<LineDraft>) =>
    setLines((ls) => ls.map((l, j) => (j === i ? { ...l, ...patch } : l)));

  return (
    <ProcurementShell
      tab="orders"
      crumbs={[{ label: "Purchase orders", to: "/procurement" }, { label: title }]}
    >
      {!access.draft ? (
        <p className="glass mx-auto max-w-lg p-6 text-center">
          Only procurement can draft purchase orders.
        </p>
      ) : (
        <form onSubmit={submit} className="mx-auto flex max-w-4xl flex-col gap-6">
          <h1 className="text-2xl font-bold text-ink">{title}</h1>
          <section className="glass grid gap-4 p-5 sm:grid-cols-2 sm:p-7">
            {order ? (
              <Facts rows={[["Supplier", order.supplier_name]]} />
            ) : (
              <SelectField
                label="Supplier"
                value={supplierId}
                onChange={(v) => {
                  setSupplierId(v);
                  setLines([blankLine()]);
                  setSwitched("");
                }}
                placeholder={suppliers.isPending ? "Loading…" : "Choose a supplier"}
                options={(suppliers.data?.items ?? []).map((s) => ({
                  value: s.id,
                  label: `${s.name} (${s.code})`,
                }))}
                error={errors.supplier_id}
                hint="Blocked and inactive suppliers are not listed."
              />
            )}
            {order ? (
              <Facts
                rows={[["Deliver to", branches.find((b) => b.id === order.branch_id)?.name ?? "—"]]}
              />
            ) : (
              <div>
                <Facts rows={[["Deliver to", mainWarehouse?.name ?? "—"]]} />
                <p
                  className={`mt-2 text-sm ${mainWarehouse && !errors.branch_id ? "text-ink-subtle" : "text-danger"}`}
                >
                  {errors.branch_id ??
                    (mainWarehouse
                      ? "Only the main warehouse buys from suppliers; branches are supplied by transfer."
                      : "You have no access to the main warehouse, which raises all purchase orders.")}
                </p>
              </div>
            )}
            <Field label="Expected delivery (optional)" error={errors.expected_on}>
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={expected}
                  onChange={(e) => setExpected(e.target.value)}
                />
              )}
            </Field>
            <TextField
              label="Notes (optional)"
              value={notes}
              onChange={setNotes}
              error={errors.notes}
            />
          </section>

          <section className="glass p-5 sm:p-7" aria-labelledby="lines-h">
            <h2 id="lines-h" className="mb-1 text-lg font-bold text-ink">
              Items
            </h2>
            <p className="mb-4 text-sm text-ink-muted">
              Only items set up for this supplier can be ordered. Price is per unit bought, before
              tax.
            </p>
            <p role="status" className={switched ? "mb-3 text-sm text-success" : "sr-only"}>
              {switched}
            </p>
            {!supplierId && <p className="text-ink-subtle">Choose a supplier first.</p>}
            {supplierId && items.isPending && <Loading label="Loading the supplier's items…" />}
            <ErrorNotice error={items.error} />
            {supplierId && items.data && active.length === 0 && (
              <p className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
                No items are set up for this supplier yet. Add them on the supplier&apos;s page.
              </p>
            )}
            {supplierId && active.length > 0 && (
              <ol className="flex flex-col gap-3">
                {lines.map((l, i) => {
                  const it = active.find((x) => x.id === l.item);
                  return (
                    <li
                      key={i}
                      className="grid gap-3 rounded-control border border-line bg-white/70 p-3 sm:grid-cols-[1fr_8rem_9rem_auto] sm:items-end"
                    >
                      <SupplierItemPicker
                        label={`Item ${i + 1}`}
                        items={active}
                        value={l.item}
                        onChange={(v) => setLine(i, { item: v })}
                        onSwitch={
                          order
                            ? undefined
                            : (o) => {
                                const drops = lines.filter((x) => x.item).length;
                                if (drops === 0) switchTo(o);
                                else setSwitching({ offer: o, drops });
                              }
                        }
                        error={errors[`lines[${i}].sku_id`] ?? errors[`lines[${i}].unit_code`]}
                      />
                      <TextField
                        label={it ? `Quantity (${it.unit_code})` : "Quantity"}
                        value={l.quantity}
                        onChange={(v) => setLine(i, { quantity: v })}
                        inputMode="numeric"
                        error={errors[`lines[${i}].quantity`]}
                      />
                      <TextField
                        label="Unit price (KES)"
                        value={l.price}
                        onChange={(v) => setLine(i, { price: v })}
                        inputMode="decimal"
                        error={errors[`lines[${i}].unit_price`]}
                      />
                      <button
                        type="button"
                        aria-label={`Remove item ${i + 1}`}
                        className="btn btn-ghost min-h-11 text-danger"
                        disabled={lines.length === 1}
                        onClick={() => setLines((ls) => ls.filter((_, j) => j !== i))}
                      >
                        <Trash2 aria-hidden className="size-4" />
                      </button>
                    </li>
                  );
                })}
              </ol>
            )}
            {supplierId && active.length > 0 && (
              <button
                type="button"
                className="btn btn-outline mt-3 gap-2"
                onClick={() => setLines((ls) => [...ls, blankLine()])}
              >
                <Plus aria-hidden className="size-4" /> Add item
              </button>
            )}
            {errors.lines && <p className="mt-2 text-sm text-danger">{errors.lines}</p>}
          </section>

          {switching && (
            <Dialog
              open
              onOpenChange={(o) => !o && setSwitching(null)}
              title={`Switch to ${switching.offer.supplier_name}?`}
              description={`An order goes to one supplier, so ${switching.drops === 1 ? "the item" : `the ${switching.drops} items`} already chosen will be removed.`}
            >
              <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={() => setSwitching(null)}
                >
                  Keep this supplier
                </button>
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() => switchTo(switching.offer)}
                >
                  Switch supplier
                </button>
              </div>
            </Dialog>
          )}
          <ErrorNotice error={mutation.error} />
          <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
            <Link
              to={order ? "/procurement/orders/$orderId" : "/procurement"}
              params={order ? { orderId: order.id } : undefined}
              className="btn btn-outline"
            >
              Cancel
            </Link>
            <button
              type="submit"
              className="btn btn-primary gap-2"
              disabled={
                mutation.isPending || !supplierId || !branchId || !lines.some((l) => l.item)
              }
            >
              {mutation.isPending && <Spinner className="size-4" />} Save draft
            </button>
          </div>
        </form>
      )}
    </ProcurementShell>
  );
}

// ---------------------------------------------------------------- detail

export function OrderPage({ orderId, emailed }: { orderId: string; emailed?: string }) {
  const order = useOrder(orderId);
  const branchName = useBranchName();
  const o = order.data;
  return (
    <ProcurementShell
      tab="orders"
      crumbs={[
        { label: "Purchase orders", to: "/procurement" },
        { label: o ? orderNumber(o.number) : "Order" },
      ]}
    >
      <div className="mx-auto flex max-w-5xl flex-col gap-6">
        {order.isPending && <Loading />}
        <ErrorNotice error={order.error} />
        {emailed && (
          <p role="status" className="rounded-control bg-success-50 px-4 py-3 text-sm text-success">
            <strong>Email sent to {emailed}.</strong>
            {o?.status === "approved" && " Use Record as sent to mark the order sent."}
          </p>
        )}
        {o && (
          <>
            <section className="glass flex flex-col gap-5 p-5 sm:p-7">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0">
                  <h1 className="text-2xl font-bold text-ink">{orderNumber(o.number)}</h1>
                  <p className="text-ink-muted">
                    <Link
                      to="/procurement/suppliers/$supplierId"
                      params={{ supplierId: o.supplier_id }}
                      className="font-semibold text-brand-700 hover:underline"
                    >
                      {o.supplier_name}
                    </Link>{" "}
                    · deliver to {branchName(o.branch_id)}
                  </p>
                </div>
                <OrderStatusBadge status={o.status} />
              </div>
              <Facts
                rows={[
                  ["Expected", o.expected_on ? day(o.expected_on) : null],
                  ["Total", money(o.total)],
                  ["Notes", o.notes],
                  ["Drafted by", `${o.created_by_name}, ${day(o.created_at)}`],
                  ...(o.submitted_by_name
                    ? ([
                        ["Submitted by", `${o.submitted_by_name}, ${day(o.submitted_at)}`],
                      ] as Array<[string, string]>)
                    : []),
                  ...(o.approved_by_name
                    ? ([["Approved by", `${o.approved_by_name}, ${day(o.approved_at)}`]] as Array<
                        [string, string]
                      >)
                    : []),
                  ...(o.issued_by_name
                    ? ([
                        [
                          "Sent",
                          `${o.issue_method ? ISSUE_METHOD_LABEL[o.issue_method] : "Sent"} by ${o.issued_by_name}, ${day(o.issued_at)}${o.issue_reference ? ` (${o.issue_reference})` : ""}`,
                        ],
                      ] as Array<[string, string]>)
                    : []),
                  ...(o.ended_by_name
                    ? ([
                        [
                          ORDER_STATUS_LABEL[o.status],
                          `${o.ended_by_name}, ${day(o.ended_at)}: ${o.end_reason ?? ""}`,
                        ],
                      ] as Array<[string, string]>)
                    : []),
                ]}
              />
              {o.return_comment && o.status === "draft" && (
                <p className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
                  <strong>Returned for changes:</strong> {o.return_comment}
                </p>
              )}
              <OrderActions order={o} />
            </section>
            <OrderLines order={o} />
            <OrderEmails order={o} />
            <OrderReceipts order={o} />
          </>
        )}
      </div>
    </ProcurementShell>
  );
}

function OrderLines({ order }: { order: Order }) {
  const showReceived = !["draft", "submitted", "approved"].includes(order.status);
  return (
    <section className="glass overflow-hidden" aria-labelledby="order-lines-h">
      <h2 id="order-lines-h" className="px-5 pt-5 text-lg font-bold text-ink sm:px-7">
        Items
      </h2>
      <div className="overflow-x-auto px-2 pb-4 sm:px-4">
        <table aria-label="Order items" className="w-full min-w-[36rem] text-left text-sm">
          <thead className="text-ink-subtle">
            <tr>
              <th className="px-3 py-2 font-semibold">Item</th>
              <th className="px-3 py-2 text-right font-semibold">Ordered</th>
              {showReceived && <th className="px-3 py-2 text-right font-semibold">Received</th>}
              {showReceived && <th className="px-3 py-2 text-right font-semibold">To come</th>}
              <th className="px-3 py-2 text-right font-semibold">Unit price</th>
              <th className="px-3 py-2 text-right font-semibold">Line total</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {order.lines.map((l) => (
              <tr key={l.line_no}>
                <td className="px-3 py-2.5">
                  <span className="block font-semibold text-ink">{l.sku_label}</span>
                  <span className="text-xs text-ink-subtle">{l.stock_code}</span>
                </td>
                <td className="px-3 py-2.5 text-right whitespace-nowrap">
                  {qty(l.quantity)} {l.unit_code}
                </td>
                {showReceived && (
                  <td className="px-3 py-2.5 text-right">{qty(l.received_quantity)}</td>
                )}
                {showReceived && (
                  <td className="px-3 py-2.5 text-right">{qty(l.outstanding_quantity)}</td>
                )}
                <td className="px-3 py-2.5 text-right whitespace-nowrap">{money(l.unit_price)}</td>
                <td className="px-3 py-2.5 text-right whitespace-nowrap">{money(l.line_total)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

/** Emails sent with the order's PDF, newest first; failures show the mail server's reason. */
function OrderEmails({ order }: { order: Order }) {
  const emails = useOrderEmails(order.id, DOCUMENTED.includes(order.status));
  if (!emails.data || emails.data.length === 0) return null;
  return (
    <section className="glass p-5 sm:p-7" aria-labelledby="order-emails-h">
      <h2 id="order-emails-h" className="mb-3 text-lg font-bold text-ink">
        Emails
      </h2>
      <ul aria-label="Emails" className="divide-y divide-line">
        {emails.data.map((e) => (
          <EmailRow key={e.id} email={e} />
        ))}
      </ul>
    </section>
  );
}

function EmailRow({ email: e }: { email: OrderEmail }) {
  const when = new Date(e.sent_at).toLocaleString("en-KE", {
    dateStyle: "medium",
    timeStyle: "short",
  });
  return (
    <li className="flex flex-col gap-1 py-3 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <span className="min-w-0 flex-1 font-semibold break-words text-ink">{e.subject}</span>
        <Chip
          tone={e.status === "sent" ? "bg-success-50 text-success" : "bg-danger-50 text-danger"}
        >
          {e.status === "sent" ? "Sent" : "Failed"}
        </Chip>
      </div>
      <p className="break-words text-ink-muted">
        To {e.to.join(", ")}
        {e.cc.length > 0 && ` · Cc ${e.cc.join(", ")}`}
      </p>
      <p className="text-xs text-ink-subtle">
        {when} by {e.sent_by_name} · {e.attachment_filename}
      </p>
      {e.error && <p className="text-xs break-words text-danger">{e.error}</p>}
    </li>
  );
}

function OrderReceipts({ order }: { order: Order }) {
  const receipts = useReceipts(
    { purchase_order_id: order.id, limit: 50 },
    !["draft", "submitted", "approved", "cancelled"].includes(order.status),
  );
  if (!receipts.data || receipts.data.items.length === 0) return null;
  return (
    <section className="glass p-5 sm:p-7" aria-labelledby="order-receipts-h">
      <h2 id="order-receipts-h" className="mb-3 text-lg font-bold text-ink">
        Goods receipts
      </h2>
      <ul className="divide-y divide-line">
        {receipts.data.items.map((r) => (
          <li key={r.id}>
            <Link
              to="/procurement/receipts/$receiptId"
              params={{ receiptId: r.id }}
              className="flex min-h-12 items-center gap-3 py-2 hover:text-brand-700"
            >
              <span className="flex-1">
                <span className="font-semibold">{receiptNumber(r.number)}</span>
                <span className="text-sm text-ink-subtle">
                  {" "}
                  · {day(r.received_on)} · delivery note {r.supplier_document}
                </span>
              </span>
              <Chip tone={RECEIPT_STATUS_TONE[r.status]}>{RECEIPT_STATUS_LABEL[r.status]}</Chip>
            </Link>
          </li>
        ))}
      </ul>
    </section>
  );
}

type StepDialog = "return" | "issue" | "cancel" | "close" | null;

function OrderActions({ order }: { order: Order }) {
  const me = useCurrentMe();
  const access = useProcurementAccess();
  const step = useOrderStep(order.id);
  const idem = useIdempotencyKey();
  const [dialog, setDialog] = useState<StepDialog>(null);
  const isMaker = [order.created_by, order.submitted_by, order.updated_by].includes(me.user_id);
  const atBranch = me.working_branch_id === order.branch_id;
  const documented = DOCUMENTED.includes(order.status) && access.read;
  const doc = useOrderDocument(order.id, documented);
  const pdf = useDownloadOrderPdf();

  const take = (s: OrderStep, body: Parameters<typeof step.mutate>[0]["body"] = {}) =>
    step.mutate(
      { step: s, body, key: idem.key() },
      {
        onSuccess: () => {
          idem.renew();
          setDialog(null);
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
        },
      },
    );

  const s = order.status;
  const buttons: ReactNode[] = [];
  if (s === "draft" && access.draft) {
    buttons.push(
      <Link
        key="edit"
        to="/procurement/orders/$orderId/edit"
        params={{ orderId: order.id }}
        className="btn btn-outline gap-2"
      >
        <Pencil aria-hidden className="size-4" /> Edit
      </Link>,
      <button
        key="submit"
        type="button"
        className="btn btn-primary gap-2"
        disabled={step.isPending}
        onClick={() => take("submit")}
      >
        {step.isPending && <Spinner className="size-4" />} Submit for approval
      </button>,
    );
  }
  if (s === "submitted" && access.approve) {
    buttons.push(
      <button
        key="approve"
        type="button"
        className="btn btn-primary gap-2"
        disabled={step.isPending || isMaker}
        onClick={() => take("approve")}
      >
        {step.isPending && <Spinner className="size-4" />} Approve
      </button>,
      <button
        key="return"
        type="button"
        className="btn btn-outline"
        disabled={step.isPending || isMaker}
        onClick={() => setDialog("return")}
      >
        Return for changes
      </button>,
    );
  }
  if (s === "approved" && access.draft) {
    buttons.push(
      <button
        key="issue"
        type="button"
        className="btn btn-primary gap-2"
        onClick={() => setDialog("issue")}
      >
        <Send aria-hidden className="size-4" /> Record as sent
      </button>,
    );
  }
  if (documented) {
    buttons.push(
      <Link
        key="document"
        to="/procurement/orders/$orderId/document"
        params={{ orderId: order.id }}
        className="btn btn-outline gap-2"
      >
        <FileText aria-hidden className="size-4" /> View document
      </Link>,
      <button
        key="pdf"
        type="button"
        className="btn btn-outline gap-2"
        disabled={pdf.isPending}
        onClick={() => pdf.mutate({ id: order.id, number: order.number })}
      >
        {pdf.isPending ? (
          <Spinner className="size-4" />
        ) : (
          <Download aria-hidden className="size-4" />
        )}{" "}
        Download PDF
      </button>,
      <WhatsAppButton key="whatsapp" recipients={whatsappRecipients(doc.data)} />,
    );
    if (access.draft)
      buttons.push(
        <Link
          key="email"
          to="/procurement/orders/$orderId/email"
          params={{ orderId: order.id }}
          className="btn btn-outline gap-2"
        >
          <Mail aria-hidden className="size-4" /> Email
        </Link>,
      );
  }
  if (RECEIVABLE.includes(s) && access.receive && atBranch) {
    buttons.push(
      <Link
        key="receive"
        to="/procurement/receipts/new"
        search={{ order: order.id }}
        className="btn btn-primary gap-2"
      >
        <PackageCheck aria-hidden className="size-4" /> Receive goods
      </Link>,
    );
  }
  if (RECEIVABLE.includes(s) && access.draft) {
    buttons.push(
      <button
        key="close"
        type="button"
        className="btn btn-outline"
        onClick={() => setDialog("close")}
      >
        Close order
      </button>,
    );
  }
  if (["draft", "submitted", "approved"].includes(s) && access.draft) {
    buttons.push(
      <button
        key="cancel"
        type="button"
        className="btn btn-danger-outline"
        onClick={() => setDialog("cancel")}
      >
        Cancel order
      </button>,
    );
  }

  return (
    <>
      {s === "submitted" && access.approve && isMaker && (
        <p className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
          You drafted, edited or submitted this order, so another approver must approve it.
        </p>
      )}
      {s === "submitted" && !access.approve && (
        <p className="text-sm text-ink-muted">Waiting for an approver.</p>
      )}
      {RECEIVABLE.includes(s) && access.receive && !atBranch && (
        <p className="text-sm text-ink-muted">
          Switch your working branch to the delivery branch to receive these goods.
        </p>
      )}
      {buttons.length > 0 && <div className="flex flex-wrap gap-2">{buttons}</div>}
      {documented && (
        <p className="text-sm text-ink-muted">
          WhatsApp opens a chat with the supplier. Download the PDF and attach it in WhatsApp.
        </p>
      )}
      {!dialog && <ErrorNotice error={step.error} />}
      <ErrorNotice error={pdf.error} />
      {dialog === "issue" && (
        <IssueDialog
          pending={step.isPending}
          error={step.error}
          onClose={() => setDialog(null)}
          onIssue={(method, reference) => take("issue", { method, reference: reference || null })}
        />
      )}
      {(dialog === "return" || dialog === "cancel" || dialog === "close") && (
        <ReasonDialog
          kind={dialog}
          pending={step.isPending}
          error={step.error}
          onClose={() => setDialog(null)}
          onConfirm={(reason) => take(dialog, { reason })}
        />
      )}
    </>
  );
}

/** Opens WhatsApp with the message to a supplier contact; with several phones, asks which. */
function WhatsAppButton({ recipients }: { recipients: OrderRecipient[] }) {
  const [choosing, setChoosing] = useState(false);
  const [only] = recipients;
  if (!only?.whatsapp_link)
    return (
      <button
        type="button"
        disabled
        title="No supplier contact has a phone number"
        className="btn btn-outline cursor-not-allowed gap-2 opacity-60"
      >
        <MessageCircle aria-hidden className="size-4" /> WhatsApp
      </button>
    );
  if (recipients.length === 1)
    return (
      <a
        href={only.whatsapp_link}
        target="_blank"
        rel="noopener noreferrer"
        className="btn btn-outline gap-2"
        title={`Message ${only.name} on WhatsApp`}
      >
        <MessageCircle aria-hidden className="size-4" /> WhatsApp
      </a>
    );
  return (
    <>
      <button type="button" className="btn btn-outline gap-2" onClick={() => setChoosing(true)}>
        <MessageCircle aria-hidden className="size-4" /> WhatsApp
      </button>
      {choosing && (
        <Dialog
          open
          onOpenChange={(o) => !o && setChoosing(false)}
          title="Send on WhatsApp"
          description="Choose who to message. Download the PDF and attach it in WhatsApp."
        >
          <ul className="flex flex-col gap-2" aria-label="Supplier contacts">
            {recipients.map((r) => (
              <li key={`${r.name}-${r.phone}`}>
                <a
                  href={r.whatsapp_link ?? undefined}
                  target="_blank"
                  rel="noopener noreferrer"
                  className="btn btn-outline w-full justify-between gap-2"
                  onClick={() => setChoosing(false)}
                >
                  <span>
                    {r.name}
                    {r.role && <span className="text-ink-subtle"> · {r.role}</span>}
                  </span>
                  <span className="text-sm text-ink-muted">{r.phone}</span>
                </a>
              </li>
            ))}
          </ul>
        </Dialog>
      )}
    </>
  );
}

const REASON_TEXT = {
  return: {
    title: "Return for changes",
    description: "The order goes back to draft. Say what to change.",
    label: "What should change?",
    button: "Return order",
  },
  cancel: {
    title: "Cancel this order",
    description: "A cancelled order cannot be reopened.",
    label: "Why is it cancelled?",
    button: "Cancel order",
  },
  close: {
    title: "Close this order",
    description: "Nothing more will be received against it. Goods already received stay in stock.",
    label: "Why close it now?",
    button: "Close order",
  },
} as const;

function ReasonDialog({
  kind,
  pending,
  error,
  onClose,
  onConfirm,
}: {
  kind: "return" | "cancel" | "close";
  pending: boolean;
  error: unknown;
  onClose: () => void;
  onConfirm: (reason: string) => void;
}) {
  const t = REASON_TEXT[kind];
  const [reason, setReason] = useState("");
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={t.title} description={t.description}>
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          onConfirm(reason.trim());
        }}
      >
        <Field label={t.label}>
          {(p) => (
            <textarea
              {...p}
              required
              rows={3}
              maxLength={500}
              className={`${inputClass} py-2`}
              value={reason}
              onChange={(e) => setReason(e.target.value)}
            />
          )}
        </Field>
        <ErrorNotice error={error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back
          </button>
          <button
            type="submit"
            className={clsx("btn gap-2", kind === "return" ? "btn-primary" : "btn-danger-outline")}
            disabled={pending || reason.trim() === ""}
          >
            {pending && <Spinner className="size-4" />} {t.button}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function IssueDialog({
  pending,
  error,
  onClose,
  onIssue,
}: {
  pending: boolean;
  error: unknown;
  onClose: () => void;
  onIssue: (method: IssueMethod, reference: string) => void;
}) {
  const [method, setMethod] = useState<IssueMethod>("email");
  const [reference, setReference] = useState("");
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Record as sent"
      description="Medina does not send the order itself. Send it as you do today (WhatsApp included), then record how it went."
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          onIssue(method, reference.trim());
        }}
      >
        <SelectField
          label="How was it sent?"
          value={method}
          onChange={(v) => setMethod(v as IssueMethod)}
          options={(Object.keys(ISSUE_METHOD_LABEL) as IssueMethod[]).map((m) => ({
            value: m,
            label: ISSUE_METHOD_LABEL[m],
          }))}
        />
        <TextField
          label="Reference (optional)"
          value={reference}
          onChange={setReference}
          placeholder="Email subject, call note or portal number"
        />
        <ErrorNotice error={error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back
          </button>
          <button type="submit" className="btn btn-primary gap-2" disabled={pending}>
            {pending && <Spinner className="size-4" />} Record as sent
          </button>
        </div>
      </form>
    </Dialog>
  );
}
