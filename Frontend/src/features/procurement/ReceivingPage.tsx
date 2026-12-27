//! Goods receiving: the receipts list with the orders waiting for delivery, the
//! receiving stepper (Items → Review → Post; built for a phone at the dock), and
//! the receipt page. Posting puts everything into quarantine until a verifier
//! releases it.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, Inbox, PackageCheck, Plus, Trash2, Truck } from "lucide-react";
import { useState, type ReactNode } from "react";
import { ApiError } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CheckboxField, Field, SelectField, TextField, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { workingBranch } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import { Facts, Loading } from "../products/ProductsShell";
import { useProcurementAccess } from "./access";
import {
  useCreateReceipt,
  useDecisions,
  useLocations,
  useOrder,
  useOrders,
  usePostReceipt,
  useReceipt,
  useReceipts,
  useUpdateReceipt,
  type Order,
  type Receipt,
  type ReceiptLineBody,
} from "./api";
import {
  RECEIPT_STATUS_LABEL,
  RECEIPT_STATUS_TONE,
  day,
  expiry,
  orderNumber,
  qty,
  receiptNumber,
  today,
} from "./labels";
import { OrderStatusBadge } from "./OrdersPage";
import { Chip, ProcurementShell, SoonButton } from "./ProcurementShell";
import { awaiting, baseUnits } from "./quantities";
import { DraftReceiving, PostedReceiving } from "./ReceivingQa";
import { LandedCosts } from "./LandedCosts";

// ---------------------------------------------------------------- list

export function ReceiptsPage({ status }: { status?: Receipt["status"] }) {
  const me = useCurrentMe();
  const access = useProcurementAccess();
  const navigate = useNavigate();
  const branch = workingBranch(me);
  const waiting = useOrders(
    { branch_id: branch?.id, status: "issued", limit: 50 },
    !!branch && access.receive,
  );
  const partly = useOrders(
    { branch_id: branch?.id, status: "partially_received", limit: 50 },
    !!branch && access.receive,
  );
  const toReceive = [...(partly.data?.items ?? []), ...(waiting.data?.items ?? [])];

  return (
    <ProcurementShell tab="receipts" crumbs={[{ label: "Goods receipts" }]}>
      <div className="mx-auto flex max-w-4xl flex-col gap-6">
        <div>
          <h1 className="text-2xl font-bold text-ink">Goods receipts</h1>
          <p className="text-ink-muted">
            What arrived{branch ? ` at ${branch.name}` : ""}, with batch and expiry. Posted goods
            wait in quarantine until a verifier releases them.
          </p>
        </div>

        {access.receive && branch && (
          <section className="glass p-5 sm:p-7" aria-labelledby="to-receive-h">
            <h2
              id="to-receive-h"
              className="mb-3 flex items-center gap-2 text-lg font-bold text-ink"
            >
              <Truck aria-hidden className="size-5 text-brand-600" /> Expected deliveries
            </h2>
            {(waiting.isPending || partly.isPending) && <Loading />}
            <ErrorNotice error={waiting.error ?? partly.error} />
            {waiting.data && partly.data && toReceive.length === 0 && (
              <p className="text-ink-subtle">No order is waiting for delivery here.</p>
            )}
            {toReceive.length > 0 && (
              <ul aria-label="Orders to receive" className="divide-y divide-line">
                {toReceive.map((o) => (
                  <li
                    key={o.id}
                    className="flex flex-col gap-2 py-3 sm:flex-row sm:items-center sm:gap-3"
                  >
                    <span className="min-w-0 flex-1">
                      <Link
                        to="/procurement/orders/$orderId"
                        params={{ orderId: o.id }}
                        className="block font-semibold text-ink hover:text-brand-700"
                      >
                        {orderNumber(o.number)} · {o.supplier_name}
                      </Link>
                      <span className="block text-sm text-ink-subtle">
                        {o.lines.filter((l) => l.outstanding_quantity > 0).length} item(s) to come
                        {o.expected_on && ` · expected ${day(o.expected_on)}`}
                      </span>
                    </span>
                    <span className="flex items-center justify-between gap-3">
                      <OrderStatusBadge status={o.status} />
                      <Link
                        to="/procurement/receipts/new"
                        search={{ order: o.id }}
                        className="btn btn-primary gap-2"
                      >
                        <PackageCheck aria-hidden className="size-4" /> Receive
                      </Link>
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </section>
        )}
        {access.receive && !branch && (
          <p className="glass p-5 text-ink-muted">Choose a working branch to receive goods.</p>
        )}

        <section aria-labelledby="receipts-h">
          <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
            <h2 id="receipts-h" className="text-lg font-bold text-ink">
              Receipts
            </h2>
            <div role="radiogroup" aria-label="Receipt status" className="flex flex-wrap gap-1.5">
              {([undefined, "draft", "posted"] as Array<Receipt["status"] | undefined>).map((s) => (
                <button
                  key={s ?? "all"}
                  type="button"
                  role="radio"
                  aria-checked={status === s}
                  onClick={() =>
                    void navigate({
                      to: "/procurement/receipts",
                      search: { status: s },
                      replace: true,
                    })
                  }
                  className={clsx(
                    "chip min-h-9 border transition",
                    status === s
                      ? "border-brand-600 bg-brand-600 text-white"
                      : "border-line bg-white/80 text-ink-muted hover:border-brand-400",
                  )}
                >
                  {s ? RECEIPT_STATUS_LABEL[s] : "All"}
                </button>
              ))}
            </div>
          </div>
          <ReceiptList key={status ?? "all"} status={status} branchId={branch?.id} />
        </section>
      </div>
    </ProcurementShell>
  );
}

function ReceiptList({ status, branchId }: { status?: Receipt["status"]; branchId?: string }) {
  const [pages, setPages] = useState<Array<string | undefined>>([undefined]);
  return (
    <ul aria-label="Goods receipts" className="glass divide-y divide-line overflow-hidden">
      {pages.map((after, i) => (
        <ReceiptListPage
          key={after ?? "first"}
          status={status}
          branchId={branchId}
          after={after}
          first={i === 0}
          last={i === pages.length - 1}
          onMore={(next) => setPages((p) => [...p, next])}
        />
      ))}
    </ul>
  );
}

function ReceiptListPage({
  status,
  branchId,
  after,
  first,
  last,
  onMore,
}: {
  status?: Receipt["status"];
  branchId?: string;
  after?: string;
  first: boolean;
  last: boolean;
  onMore: (next: string) => void;
}) {
  const page = useReceipts({ status, branch_id: branchId, after });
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
        <StatusScreen icon={Inbox} title="No goods receipts">
          <p>Nothing has been received in this view yet.</p>
        </StatusScreen>
      </li>
    );
  return (
    <>
      {page.data.items.map((r) => (
        <li key={r.id}>
          <Link
            to="/procurement/receipts/$receiptId"
            params={{ receiptId: r.id }}
            className="flex min-h-16 items-center gap-3 px-4 py-3 transition hover:bg-brand-50/60 sm:px-5"
          >
            <PackageCheck aria-hidden className="size-5 shrink-0 text-brand-600" />
            <span className="min-w-0 flex-1">
              <span className="block font-semibold text-ink">
                {receiptNumber(r.number)} · {r.supplier_name}
              </span>
              <span className="block text-sm text-ink-subtle">
                {orderNumber(r.purchase_order_number)} · {day(r.received_on)} · {r.location_name}
                {awaiting(r) > 0 && ` · ${qty(awaiting(r))} base units in quarantine`}
              </span>
            </span>
            <Chip tone={RECEIPT_STATUS_TONE[r.status]}>{RECEIPT_STATUS_LABEL[r.status]}</Chip>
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

// ---------------------------------------------------------------- stepper

interface BatchDraft {
  quantity: string;
  bonus: string;
  lot: string;
  expiry: string;
  /** The pack shows a full date, not only a month. */
  exactDay: boolean;
}

interface Header {
  document: string;
  receivedOn: string;
  locationId: string;
  notes: string;
}

const blankBatch = (): BatchDraft => ({
  quantity: "",
  bonus: "",
  lot: "",
  expiry: "",
  exactDay: false,
});

const STEPS = ["Items", "Review", "Post"] as const;

export function NewReceiptPage({ orderId }: { orderId?: string }) {
  const order = useOrder(orderId);
  if (!orderId)
    return (
      <ProcurementShell tab="receipts">
        <p className="glass mx-auto max-w-lg p-6 text-center">
          Start from an order: open{" "}
          <Link to="/procurement/receipts" className="font-semibold text-brand-700">
            Goods receipts
          </Link>{" "}
          and choose Receive.
        </p>
      </ProcurementShell>
    );
  if (order.isPending)
    return (
      <ProcurementShell tab="receipts">
        <Loading />
      </ProcurementShell>
    );
  if (order.error)
    return (
      <ProcurementShell tab="receipts">
        <ErrorNotice error={order.error} />
      </ProcurementShell>
    );
  return <ReceiveStepper order={order.data} />;
}

export function EditReceiptPage({ receiptId }: { receiptId: string }) {
  const receipt = useReceipt(receiptId);
  const order = useOrder(receipt.data?.purchase_order_id);
  if (receipt.isPending || (receipt.data && order.isPending))
    return (
      <ProcurementShell tab="receipts">
        <Loading />
      </ProcurementShell>
    );
  if (receipt.error || order.error || !order.data || !receipt.data)
    return (
      <ProcurementShell tab="receipts">
        <ErrorNotice error={receipt.error ?? order.error} />
      </ProcurementShell>
    );
  return <ReceiveStepper order={order.data} receipt={receipt.data} />;
}

function initialBatches(order: Order, receipt?: Receipt): Record<number, BatchDraft[]> {
  const out: Record<number, BatchDraft[]> = {};
  for (const l of order.lines) out[l.line_no] = [];
  for (const l of receipt?.lines ?? []) {
    (out[l.order_line_no] ??= []).push({
      quantity: String(l.quantity),
      bonus: l.bonus_quantity ? String(l.bonus_quantity) : "",
      lot: l.lot_number,
      expiry: l.expiry_precision === "month" ? l.expires_on.slice(0, 7) : l.expires_on,
      exactDay: l.expiry_precision !== "month",
    });
  }
  for (const l of order.lines) if (out[l.line_no]?.length === 0) out[l.line_no] = [blankBatch()];
  return out;
}

function ReceiveStepper({ order, receipt }: { order: Order; receipt?: Receipt }) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const access = useProcurementAccess();
  const locations = useLocations(order.branch_id);
  const create = useCreateReceipt();
  const update = useUpdateReceipt();
  const post = usePostReceipt();
  const createKey = useIdempotencyKey();
  const postKey = useIdempotencyKey();
  const [step, setStep] = useState(0);
  const [saved, setSaved] = useState<Receipt | undefined>(receipt);
  const [header, setHeader] = useState<Header>({
    document: receipt?.supplier_document ?? "",
    receivedOn: receipt?.received_on ?? today(),
    locationId: receipt?.location_id ?? "",
    notes: receipt?.notes ?? "",
  });
  const [batches, setBatches] = useState(() => initialBatches(order, receipt));
  const [local, setLocal] = useState<string | null>(null);

  const usable = (locations.data ?? []).filter(
    (l) => l.active && (l.location_type === "warehouse" || l.location_type === "store"),
  );
  const locationId = header.locationId || usable[0]?.id || "";
  const location = locations.data?.find((l) => l.id === locationId);
  const lines = order.lines.filter(
    (l) => l.outstanding_quantity > 0 || (batches[l.line_no] ?? []).some((b) => b.lot),
  );
  const saving = create.isPending || update.isPending;
  const mutationError = create.error ?? update.error;
  const errors = mutationError instanceof ApiError ? fieldErrors(mutationError.fields) : {};

  const body = (): ReceiptLineBody[] =>
    order.lines.flatMap((l) =>
      (batches[l.line_no] ?? [])
        .filter((b) => Number(b.quantity || 0) > 0 || Number(b.bonus || 0) > 0)
        .map((b) => ({
          order_line_no: l.line_no,
          quantity: Number(b.quantity || 0),
          bonus_quantity: Number(b.bonus || 0),
          lot_number: b.lot.trim(),
          expiry: b.expiry,
        })),
    );

  const check = (): string | null => {
    if (!header.document.trim()) return "Enter the supplier's delivery note or invoice number.";
    if (!locationId) return "Choose where the goods are put away.";
    const sent = body();
    if (sent.length === 0) return "Enter what arrived for at least one item.";
    for (const l of order.lines) {
      const total = (batches[l.line_no] ?? []).reduce((n, b) => n + Number(b.quantity || 0), 0);
      if (total > l.outstanding_quantity)
        return `${l.sku_label}: ${qty(total)} received but only ${qty(l.outstanding_quantity)} ${l.unit_code} are still to come. Record extra free goods as bonus.`;
    }
    if (sent.some((b) => !b.lot_number)) return "Every batch needs its lot number.";
    if (sent.some((b) => !/^\d{4}-\d{2}(-\d{2})?$/.test(b.expiry)))
      return "Every batch needs its expiry date.";
    return null;
  };

  const toReview = () => {
    const problem = check();
    setLocal(problem);
    if (!problem) setStep(1);
  };

  /** Save the draft (create or update), then show the Post step. */
  const save = (then: "post" | "leave") => {
    const common = {
      supplier_document: header.document.trim(),
      received_on: header.receivedOn,
      location_id: locationId,
      notes: header.notes.trim() || null,
      lines: body(),
    };
    const done = (r: Receipt) => {
      setSaved(r);
      if (then === "post") setStep(2);
      else void navigate({ to: "/procurement/receipts/$receiptId", params: { receiptId: r.id } });
    };
    if (saved) {
      update.mutate(
        { id: saved.id, body: { expected_version: saved.version, ...common } },
        { onSuccess: done },
      );
    } else {
      create.mutate(
        { key: createKey.key(), body: { purchase_order_id: order.id, ...common } },
        {
          onSuccess: (r) => {
            createKey.renew();
            done(r);
          },
          onError: (err) => {
            if (err.status >= 400 && err.status < 500) createKey.renew();
          },
        },
      );
    }
  };

  const doPost = () => {
    if (!saved) return;
    post.mutate(
      { id: saved.id, key: postKey.key() },
      {
        onSuccess: (r) => {
          postKey.renew();
          void navigate({ to: "/procurement/receipts/$receiptId", params: { receiptId: r.id } });
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) postKey.renew();
        },
      },
    );
  };

  const setBatch = (lineNo: number, i: number, patch: Partial<BatchDraft>) =>
    setBatches((all) => ({
      ...all,
      [lineNo]: (all[lineNo] ?? []).map((b, j) => (j === i ? { ...b, ...patch } : b)),
    }));

  const title = saved
    ? `Receive ${receiptNumber(saved.number)}`
    : `Receive ${orderNumber(order.number)}`;
  const notHere = me.working_branch_id !== order.branch_id;

  return (
    <ProcurementShell
      tab="receipts"
      crumbs={[{ label: "Goods receipts", to: "/procurement/receipts" }, { label: title }]}
    >
      {!access.receive || notHere ? (
        <p className="glass mx-auto max-w-lg p-6 text-center">
          {notHere
            ? "These goods are for another branch. Switch your working branch to receive them."
            : "Only receiving staff can record goods receipts."}
        </p>
      ) : (
        <div className="mx-auto flex max-w-3xl flex-col gap-5">
          <div>
            <h1 className="text-2xl font-bold text-ink">{title}</h1>
            <p className="text-ink-muted">
              {order.supplier_name}
              {saved && ` · ${orderNumber(order.number)}`}
            </p>
          </div>
          <Stepper step={step} />

          {step === 0 && (
            <>
              <section className="glass grid gap-4 p-5 sm:grid-cols-2 sm:p-6" aria-label="Delivery">
                <TextField
                  label="Delivery note or invoice number"
                  value={header.document}
                  onChange={(v) => setHeader({ ...header, document: v })}
                  error={errors.supplier_document}
                  required
                />
                <Field label="Received on" error={errors.received_on}>
                  {(p) => (
                    <input
                      {...p}
                      type="date"
                      className={inputClass}
                      value={header.receivedOn}
                      max={today()}
                      onChange={(e) => setHeader({ ...header, receivedOn: e.target.value })}
                    />
                  )}
                </Field>
                {locations.isPending ? (
                  <Loading label="Loading locations…" />
                ) : (
                  <SelectField
                    label="Put away at"
                    value={locationId}
                    onChange={(v) => setHeader({ ...header, locationId: v })}
                    options={usable.map((l) => ({ value: l.id, label: `${l.name} (${l.code})` }))}
                    placeholder={usable.length === 0 ? "No location set up" : undefined}
                    error={errors.location_id}
                  />
                )}
                <TextField
                  label="Notes (optional)"
                  value={header.notes}
                  onChange={(v) => setHeader({ ...header, notes: v })}
                />
                <ErrorNotice error={locations.error} className="sm:col-span-2" />
              </section>

              <ol aria-label="Items to receive" className="flex flex-col gap-4">
                {lines.map((l) => (
                  <li key={l.line_no} className="glass p-5 sm:p-6">
                    <div className="mb-3 flex flex-wrap items-baseline justify-between gap-2">
                      <h2 className="font-bold text-ink">{l.sku_label}</h2>
                      <p className="text-sm text-ink-muted">
                        {qty(l.outstanding_quantity)} {l.unit_code} still to come
                      </p>
                    </div>
                    <div className="flex flex-col gap-4">
                      {(batches[l.line_no] ?? []).map((b, i) => (
                        <BatchFields
                          key={i}
                          label={`${l.sku_label}, batch ${i + 1}`}
                          unit={l.unit_code}
                          batch={b}
                          onChange={(patch) => setBatch(l.line_no, i, patch)}
                          onRemove={
                            (batches[l.line_no] ?? []).length > 1
                              ? () =>
                                  setBatches((all) => ({
                                    ...all,
                                    [l.line_no]: (all[l.line_no] ?? []).filter((_, j) => j !== i),
                                  }))
                              : undefined
                          }
                        />
                      ))}
                      <button
                        type="button"
                        className="btn btn-ghost gap-2 self-start"
                        onClick={() =>
                          setBatches((all) => ({
                            ...all,
                            [l.line_no]: [...(all[l.line_no] ?? []), blankBatch()],
                          }))
                        }
                      >
                        <Plus aria-hidden className="size-4" /> Another batch
                      </button>
                    </div>
                  </li>
                ))}
              </ol>
              <div className="flex flex-wrap items-center gap-2">
                <SoonButton hint="Photos of damaged goods and delivery notes come later">
                  Add photos
                </SoonButton>
              </div>
              {local && (
                <p
                  role="alert"
                  className="rounded-control bg-danger-50 px-4 py-3 text-sm text-danger"
                >
                  {local}
                </p>
              )}
              <StepButtons>
                <Link to="/procurement/receipts" className="btn btn-outline">
                  Cancel
                </Link>
                <button type="button" className="btn btn-primary" onClick={toReview}>
                  Review
                </button>
              </StepButtons>
            </>
          )}

          {step === 1 && (
            <>
              <section className="glass flex flex-col gap-4 p-5 sm:p-6" aria-label="Review">
                <Facts
                  rows={[
                    ["Delivery note", header.document],
                    ["Received on", day(header.receivedOn)],
                    ["Put away at", location ? `${location.name} (${location.code})` : "—"],
                    ["Notes", header.notes || null],
                  ]}
                />
                <ReviewTable order={order} lines={body()} />
              </section>
              <ErrorNotice error={mutationError} />
              <StepButtons>
                <button type="button" className="btn btn-outline" onClick={() => setStep(0)}>
                  Back
                </button>
                <button
                  type="button"
                  className="btn btn-outline gap-2"
                  disabled={saving}
                  onClick={() => save("leave")}
                >
                  Save as draft
                </button>
                <button
                  type="button"
                  className="btn btn-primary gap-2"
                  disabled={saving}
                  onClick={() => save("post")}
                >
                  {saving && <Spinner className="size-4" />} Continue
                </button>
              </StepButtons>
            </>
          )}

          {step === 2 && saved && (
            <>
              <section className="glass flex flex-col gap-3 p-5 sm:p-6">
                <h2 className="text-lg font-bold text-ink">Post {receiptNumber(saved.number)}?</h2>
                <p>
                  Posting adds <strong>{qty(baseUnits(order, saved))} base units</strong> to stock
                  at {saved.location_name}, <strong>in quarantine</strong>. Nobody can sell them
                  until a verifier checks and releases them.
                </p>
                <p className="text-sm text-ink-muted">
                  A posted receipt cannot be edited. The draft is saved if you stop here.
                </p>
              </section>
              <ErrorNotice error={post.error} />
              <StepButtons>
                <button type="button" className="btn btn-outline" onClick={() => setStep(0)}>
                  Change items
                </button>
                <button
                  type="button"
                  className="btn btn-primary gap-2"
                  disabled={post.isPending}
                  onClick={doPost}
                >
                  {post.isPending && <Spinner className="size-4" />} Post to quarantine
                </button>
              </StepButtons>
            </>
          )}
        </div>
      )}
    </ProcurementShell>
  );
}

function Stepper({ step }: { step: number }) {
  return (
    <ol aria-label="Steps" className="grid grid-cols-3 gap-2">
      {STEPS.map((label, i) => (
        <li
          key={label}
          aria-current={i === step ? "step" : undefined}
          className={clsx(
            "flex items-center gap-2 rounded-full px-3 py-2 text-sm font-semibold",
            i === step
              ? "bg-gradient-to-b from-brand-500 to-brand-700 text-white"
              : i < step
                ? "bg-success-50 text-success"
                : "bg-white/70 text-ink-subtle",
          )}
        >
          <span className="grid size-6 shrink-0 place-items-center rounded-full bg-white/30 text-xs">
            {i < step ? <Check aria-hidden className="size-4" /> : i + 1}
          </span>
          {label}
        </li>
      ))}
    </ol>
  );
}

function StepButtons({ children }: { children: ReactNode }) {
  return (
    <div className="sticky bottom-0 z-10 -mx-4 flex flex-col-reverse gap-2 border-t border-line bg-white/95 px-4 py-3 backdrop-blur sm:static sm:mx-0 sm:flex-row sm:justify-end sm:border-0 sm:bg-transparent sm:p-0">
      {children}
    </div>
  );
}

function BatchFields({
  label,
  unit,
  batch,
  onChange,
  onRemove,
}: {
  label: string;
  unit: string;
  batch: BatchDraft;
  onChange: (patch: Partial<BatchDraft>) => void;
  onRemove?: () => void;
}) {
  return (
    <fieldset className="grid gap-3 rounded-control border border-line bg-white/70 p-3 sm:grid-cols-2">
      <legend className="sr-only">{label}</legend>
      <TextField
        label={`Received (${unit})`}
        value={batch.quantity}
        onChange={(v) => onChange({ quantity: v })}
        inputMode="numeric"
      />
      <TextField
        label={`Free / bonus (${unit})`}
        value={batch.bonus}
        onChange={(v) => onChange({ bonus: v })}
        inputMode="numeric"
      />
      <TextField label="Lot number" value={batch.lot} onChange={(v) => onChange({ lot: v })} />
      <div className="flex flex-col gap-1">
        <ExpiryField
          value={batch.expiry}
          exactDay={batch.exactDay}
          onChange={(expiry) => onChange({ expiry })}
        />
        <CheckboxField
          label="Pack shows the day"
          checked={batch.exactDay}
          onChange={(v) => onChange({ exactDay: v, expiry: "" })}
        />
      </div>
      {onRemove && (
        <button
          type="button"
          className="btn btn-ghost gap-2 justify-self-start text-danger sm:col-span-2"
          onClick={onRemove}
        >
          <Trash2 aria-hidden className="size-4" /> Remove batch
        </button>
      )}
    </fieldset>
  );
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const selectClass = `${inputClass} px-2`;

/** Expiry as dropdowns (month and year, and the day when the pack shows it), so it
 *  works the same on every phone and browser; the browser's month input does not.
 *  The value is `YYYY-MM` or `YYYY-MM-DD`, with empty parts until chosen. */
function ExpiryField({
  value,
  exactDay,
  onChange,
}: {
  value: string;
  exactDay: boolean;
  onChange: (v: string) => void;
}) {
  const [year = "", month = "", day = ""] = value.split("-");
  const first = new Date().getFullYear() - 1;
  const years = Array.from({ length: 12 }, (_, i) => String(first + i));
  const days = month && year ? new Date(Number(year), Number(month), 0).getDate() : 31;
  const set = (y: string, m: string, d: string) =>
    onChange(exactDay ? `${y}-${m}-${d}` : `${y}-${m}`);
  return (
    <fieldset className="flex flex-col gap-1.5">
      <legend className="mb-1.5 text-sm font-semibold text-ink">Expiry</legend>
      <div className="flex gap-2">
        {exactDay && (
          <select
            aria-label="Expiry day"
            className={selectClass}
            value={day}
            onChange={(e) => set(year, month, e.target.value)}
          >
            <option value="">Day</option>
            {Array.from({ length: days }, (_, i) => String(i + 1).padStart(2, "0")).map((d) => (
              <option key={d} value={d}>
                {Number(d)}
              </option>
            ))}
          </select>
        )}
        <select
          aria-label="Expiry month"
          className={selectClass}
          value={month}
          onChange={(e) => set(year, e.target.value, day)}
        >
          <option value="">Month</option>
          {MONTHS.map((name, i) => {
            const m = String(i + 1).padStart(2, "0");
            return (
              <option key={m} value={m}>
                {name}
              </option>
            );
          })}
        </select>
        <select
          aria-label="Expiry year"
          className={selectClass}
          value={year}
          onChange={(e) => set(e.target.value, month, day)}
        >
          <option value="">Year</option>
          {years.map((y) => (
            <option key={y} value={y}>
              {y}
            </option>
          ))}
        </select>
      </div>
    </fieldset>
  );
}

function ReviewTable({ order, lines }: { order: Order; lines: ReceiptLineBody[] }) {
  return (
    <div className="overflow-x-auto">
      <table aria-label="What arrived" className="w-full min-w-[30rem] text-left text-sm">
        <thead className="text-ink-subtle">
          <tr>
            <th className="py-2 pr-3 font-semibold">Item</th>
            <th className="px-3 py-2 font-semibold">Lot</th>
            <th className="px-3 py-2 font-semibold">Expiry</th>
            <th className="py-2 pl-3 text-right font-semibold">Received</th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {lines.map((b, i) => {
            const l = order.lines.find((x) => x.line_no === b.order_line_no);
            return (
              <tr key={i}>
                <td className="py-2 pr-3 font-semibold text-ink">{l?.sku_label}</td>
                <td className="px-3 py-2">{b.lot_number}</td>
                <td className="px-3 py-2">{expiry(b.expiry)}</td>
                <td className="py-2 pl-3 text-right whitespace-nowrap">
                  {qty(b.quantity ?? 0)} {l?.unit_code}
                  {(b.bonus_quantity ?? 0) > 0 && ` + ${qty(b.bonus_quantity ?? 0)} free`}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

// ---------------------------------------------------------------- detail

export function ReceiptPage({ receiptId }: { receiptId: string }) {
  const me = useCurrentMe();
  const access = useProcurementAccess();
  const receipt = useReceipt(receiptId);
  const decisions = useDecisions(receipt.data?.status === "posted" ? receiptId : null);
  const post = usePostReceipt();
  const postKey = useIdempotencyKey();
  const r = receipt.data;
  const canAct = access.receive && r && me.working_branch_id === r.branch_id;

  return (
    <ProcurementShell
      tab="receipts"
      crumbs={[
        { label: "Goods receipts", to: "/procurement/receipts" },
        { label: r ? receiptNumber(r.number) : "Receipt" },
      ]}
    >
      <div className="mx-auto flex max-w-4xl flex-col gap-6">
        {receipt.isPending && <Loading />}
        <ErrorNotice error={receipt.error} />
        {r && (
          <>
            <section className="glass flex flex-col gap-5 p-5 sm:p-7">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div>
                  <h1 className="text-2xl font-bold text-ink">{receiptNumber(r.number)}</h1>
                  <p className="text-ink-muted">
                    {r.supplier_name} ·{" "}
                    <Link
                      to="/procurement/orders/$orderId"
                      params={{ orderId: r.purchase_order_id }}
                      className="font-semibold text-brand-700 hover:underline"
                    >
                      {orderNumber(r.purchase_order_number)}
                    </Link>
                  </p>
                </div>
                <Chip tone={RECEIPT_STATUS_TONE[r.status]}>{RECEIPT_STATUS_LABEL[r.status]}</Chip>
              </div>
              <Facts
                rows={[
                  ["Delivery note", r.supplier_document],
                  ["Received on", day(r.received_on)],
                  ["Put away at", `${r.location_name} (${r.location_code})`],
                  ["Recorded by", r.created_by_name],
                  ["Posted", r.posted_by_name ? `${r.posted_by_name}, ${day(r.posted_at)}` : null],
                  ["Notes", r.notes],
                ]}
              />
              {r.status === "posted" && awaiting(r) > 0 && (
                <p className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
                  {qty(awaiting(r))} base units are in quarantine, waiting for a verifier.
                  {access.release && (
                    <>
                      {" "}
                      <Link to="/procurement/quarantine" className="font-semibold underline">
                        Open the quarantine queue
                      </Link>
                    </>
                  )}
                </p>
              )}
              {r.status === "draft" && canAct && (
                <div className="flex flex-wrap gap-2">
                  <Link
                    to="/procurement/receipts/$receiptId/edit"
                    params={{ receiptId: r.id }}
                    className="btn btn-outline"
                  >
                    Edit
                  </Link>
                  <button
                    type="button"
                    className="btn btn-primary gap-2"
                    disabled={post.isPending}
                    onClick={() =>
                      post.mutate(
                        { id: r.id, key: postKey.key() },
                        {
                          onSuccess: () => postKey.renew(),
                          onError: (err) => {
                            if (err.status >= 400 && err.status < 500) postKey.renew();
                          },
                        },
                      )
                    }
                  >
                    {post.isPending && <Spinner className="size-4" />} Post to quarantine
                  </button>
                </div>
              )}
              <ErrorNotice error={post.error} />
            </section>

            <section className="glass overflow-hidden" aria-labelledby="receipt-lines-h">
              <h2 id="receipt-lines-h" className="px-5 pt-5 text-lg font-bold text-ink sm:px-7">
                Items and batches
              </h2>
              <div className="overflow-x-auto px-2 pb-4 sm:px-4">
                <table
                  aria-label="Receipt lines"
                  className="w-full min-w-[40rem] text-left text-sm"
                >
                  <thead className="text-ink-subtle">
                    <tr>
                      <th className="px-3 py-2 font-semibold">Item</th>
                      <th className="px-3 py-2 font-semibold">Lot · expiry</th>
                      <th className="px-3 py-2 text-right font-semibold">Received</th>
                      {r.status === "posted" && (
                        <>
                          <th className="px-3 py-2 text-right font-semibold">Released</th>
                          <th className="px-3 py-2 text-right font-semibold">Held</th>
                          <th className="px-3 py-2 text-right font-semibold">Waiting</th>
                        </>
                      )}
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-line">
                    {r.lines.map((l) => (
                      <tr key={l.line_no}>
                        <td className="px-3 py-2.5">
                          <span className="block font-semibold text-ink">{l.sku_label}</span>
                          <span className="text-xs text-ink-subtle">{l.stock_code}</span>
                        </td>
                        <td className="px-3 py-2.5">
                          {l.lot_number} · {expiry(l.expires_on, l.expiry_precision)}
                        </td>
                        <td className="px-3 py-2.5 text-right whitespace-nowrap">
                          {qty(l.quantity)} {l.unit_code}
                          {l.bonus_quantity > 0 && ` + ${qty(l.bonus_quantity)} free`}
                        </td>
                        {r.status === "posted" && (
                          <>
                            <td className="px-3 py-2.5 text-right">
                              {qty(l.released_base_quantity)}
                            </td>
                            <td className="px-3 py-2.5 text-right">{qty(l.held_base_quantity)}</td>
                            <td className="px-3 py-2.5 text-right">
                              {qty(l.undecided_base_quantity)}
                            </td>
                          </>
                        )}
                      </tr>
                    ))}
                  </tbody>
                </table>
                {r.status === "posted" && (
                  <p className="px-3 pt-2 text-xs text-ink-subtle">
                    Released, held and waiting are in base units (tablets, bottles…).
                  </p>
                )}
              </div>
            </section>

            <LandedCosts receipt={r} canEdit={!!canAct} />

            {r.status === "draft" ? (
              <DraftReceiving receipt={r} />
            ) : (
              <PostedReceiving receipt={r} />
            )}

            {decisions.data && decisions.data.length > 0 && (
              <section className="glass p-5 sm:p-7" aria-labelledby="decisions-h">
                <h2 id="decisions-h" className="mb-3 text-lg font-bold text-ink">
                  Quality decisions
                </h2>
                <ul className="divide-y divide-line">
                  {decisions.data.map((d) => {
                    const line = r.lines.find((l) => l.line_no === d.receipt_line_no);
                    return (
                      <li key={d.id} className="py-2.5">
                        <span className="font-semibold text-ink">
                          {d.outcome === "release"
                            ? "Released"
                            : d.outcome === "reject"
                              ? "Rejected"
                              : `Held as ${d.bucket}`}{" "}
                          {qty(d.quantity)} {d.unit_code}
                        </span>{" "}
                        <span className="text-ink-muted">
                          of {line?.sku_label ?? `line ${d.receipt_line_no}`}
                        </span>
                        <span className="block text-sm text-ink-subtle">
                          {d.decided_by_name}, {day(d.decided_at)}
                          {d.reason && ` · ${d.reason}`}
                        </span>
                      </li>
                    );
                  })}
                </ul>
              </section>
            )}
          </>
        )}
      </div>
    </ProcurementShell>
  );
}
