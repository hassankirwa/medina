//! One stock transfer (/inventory/transfers/:id; design screen D): route and step
//! track, the lines with their batches, finance's values (value at main cost, the
//! internal transfer charge, value at transfer price) or a warehouse view without
//! values, the no-cost block, and the next action for this reader: submit or
//! withdraw, approve or reject, dispatch from picked batches, receive with short and
//! damaged quantities, or settle a short as found or lost.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import {
  AlertTriangle,
  Check,
  CheckCircle2,
  PackageCheck,
  Send,
  Truck,
  Undo2,
  XCircle,
} from "lucide-react";
import { Fragment, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { formatExpiry } from "../products/batches";
import { formatDateTime } from "../products/labels";
import { formatMoney } from "../products/pricingMath";
import { Loading } from "../products/ProductsShell";
import { InventoryShell } from "../inventory/InventoryShell";
import {
  useDispatchTransfer,
  useReceiveTransfer,
  useResolveTransfer,
  useStepTransfer,
  useTransfer,
  type ResolutionKind,
  type Transfer,
  type TransferStep,
} from "./api";
import {
  STATUS_LABEL,
  STATUS_TONE,
  TRANSFER_ERROR,
  internalCharge,
  mainUnitCost,
  markupOf,
  pickProblem,
  receiptProblem,
  shortOf,
  suggestPicks,
  transferActions,
  transferSteps,
  type Arrival,
  type PlannedPick,
} from "./labels";

const CRUMB = { label: "Transfers", to: "/inventory/transfers" };

export function TransferPage({ id }: { id: string }) {
  const t = useTransfer(id);
  const crumbs = [CRUMB, { label: t.data?.reference ?? "Transfer" }];
  return (
    <InventoryShell tab="transfers" crumbs={crumbs}>
      {t.isPending ? (
        <Loading />
      ) : t.error ? (
        <ErrorNotice error={t.error} className="mx-auto max-w-xl" friendly={TRANSFER_ERROR} />
      ) : (
        <TransferView t={t.data} />
      )}
    </InventoryShell>
  );
}

function TransferView({ t }: { t: Transfer }) {
  const me = useCurrentMe();
  const can = transferActions(t, me);
  return (
    <div className="flex flex-col gap-5">
      <header className="flex flex-wrap items-center gap-2">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
          Stock transfer {t.reference}
        </h1>
        <span className={clsx("chip px-2.5 py-0.5 text-xs", STATUS_TONE[t.status])}>
          {STATUS_LABEL[t.status]}
        </span>
        {t.open_short > 0 && (
          <span className="chip bg-danger-50 px-2.5 py-0.5 text-xs text-danger">
            {t.open_short} short, not settled
          </span>
        )}
        <span className="chip ml-auto bg-brand-100 px-2.5 py-0.5 text-xs text-brand-700">
          Internal transfer · not a sale
        </span>
      </header>

      <Route t={t} />

      <div className="flex flex-wrap items-start gap-5">
        <div className="flex min-w-0 flex-[999_1_40rem] flex-col gap-5">
          <Lines t={t} />
          {can.dispatch && <Dispatch t={t} />}
          {can.receive && <Receive t={t} />}
          {can.resolve && <Resolve t={t} />}
          {t.resolutions.length > 0 && <Resolutions t={t} />}
        </div>
        <aside className="flex min-w-0 flex-[1_1_20rem] flex-col gap-5">
          <NextStep t={t} />
          {t.costs_visible && <SidesRecord t={t} />}
          <History t={t} />
        </aside>
      </div>
    </div>
  );
}

function Route({ t }: { t: Transfer }) {
  const steps = transferSteps(t);
  return (
    <section
      aria-label="Route"
      className="glass flex flex-wrap items-center gap-6 px-5 py-4 sm:px-7"
    >
      <div className="flex min-w-0 flex-[1_1_24rem] flex-wrap items-center gap-4">
        <div>
          <p className="text-xs font-semibold text-ink-subtle">From</p>
          <p className="font-bold">
            {t.from_branch.name} ({t.from_branch.code})
          </p>
        </div>
        <span aria-label="to" className="text-xl text-brand-600">
          →
        </span>
        <div>
          <p className="text-xs font-semibold text-ink-subtle">To</p>
          <p className="font-bold">
            {t.to_branch.name} ({t.to_branch.code})
          </p>
        </div>
        {t.note && (
          <div className="min-w-0">
            <p className="text-xs font-semibold text-ink-subtle">Note</p>
            <p className="break-words">{t.note}</p>
          </div>
        )}
      </div>
      <ol aria-label="Steps" className="flex flex-wrap items-start">
        {steps.map((s, i) => (
          <li
            key={s.label}
            aria-current={s.state === "current" ? "step" : undefined}
            className="flex w-24 flex-col items-center gap-1.5 text-center"
          >
            <span
              className={clsx(
                "grid size-8 place-items-center rounded-full text-sm font-bold",
                s.state === "done" && "bg-brand-600 text-white",
                s.state === "current" && "bg-brand-600 text-white ring-4 ring-brand-200",
                s.state === "todo" && "border-2 border-line bg-white text-ink-subtle",
                s.state === "stopped" && "bg-danger-50 text-danger",
              )}
            >
              {s.state === "done" ? (
                <Check aria-hidden className="size-4" />
              ) : s.state === "stopped" ? (
                <XCircle aria-hidden className="size-4" />
              ) : (
                i + 1
              )}
            </span>
            <span
              className={clsx(
                "text-xs",
                s.state === "current"
                  ? "font-bold text-brand-700"
                  : "font-semibold text-ink-subtle",
              )}
            >
              {s.label}
            </span>
          </li>
        ))}
      </ol>
    </section>
  );
}

function Lines({ t }: { t: Transfer }) {
  const fin = t.costs_visible;
  const sent = t.status === "dispatched" || t.status === "received";
  const received = t.status === "received";
  const missing = t.lines.filter((l) => l.cost_missing);
  const markup = markupOf(t);
  const units = t.lines.reduce((a, l) => a + (sent ? l.dispatched : l.quantity), 0);
  return (
    <section
      aria-labelledby="lines-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="lines-heading" className="text-xl font-bold">
          Lines
        </h2>
        {fin && markup && (
          <span className="chip border border-line bg-white px-3 py-1 text-xs text-ink">
            {markup}% transfer markup · from pricing settings
          </span>
        )}
      </div>
      <div className="overflow-x-auto rounded-control border border-line">
        <table className="w-full min-w-[44rem] border-collapse text-sm">
          <caption className="sr-only">Products on this transfer</caption>
          <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
            <tr>
              <th scope="col" className="px-3 py-2">
                Product
              </th>
              <th scope="col" className="px-3 py-2">
                Batch
              </th>
              <th scope="col" className="px-3 py-2 text-right">
                Asked
              </th>
              {sent && (
                <th scope="col" className="px-3 py-2 text-right">
                  Sent
                </th>
              )}
              {received && (
                <th scope="col" className="px-3 py-2 text-right">
                  Received
                </th>
              )}
              {fin && (
                <th scope="col" className="px-3 py-2 text-right">
                  Main unit cost
                </th>
              )}
              {fin && (
                <th scope="col" className="px-3 py-2 text-right">
                  Transfer price / unit
                </th>
              )}
              {fin && (
                <th scope="col" className="px-3 py-2 text-right">
                  Line value
                </th>
              )}
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {t.lines.map((l) => {
              const got = l.picks.reduce((a, p) => a + (p.received_quantity ?? 0), 0);
              const damaged = l.picks.reduce((a, p) => a + (p.damaged_quantity ?? 0), 0);
              const short = l.picks.reduce((a, p) => a + p.open_short, 0);
              return (
                <Fragment key={l.line_no}>
                  <tr className={clsx(l.cost_missing && "bg-danger-50/60")}>
                    <td className="px-3 py-2.5">
                      <p className="font-semibold">{l.sku_label}</p>
                      <p className="text-xs text-ink-subtle">{l.stock_code}</p>
                    </td>
                    <td className="px-3 py-2.5 text-xs">
                      {l.picks.length === 0
                        ? "Picked at dispatch"
                        : l.picks.map((p) => (
                            <p key={p.pick_no} className="whitespace-nowrap">
                              <span className="font-mono">{p.lot_number}</span> · exp{" "}
                              {formatExpiry(p.expires_on, p.expiry_precision)} · {p.quantity}
                            </p>
                          ))}
                    </td>
                    <td className="px-3 py-2.5 text-right tabular-nums">
                      {l.quantity} {l.unit_code}
                    </td>
                    {sent && (
                      <td className="px-3 py-2.5 text-right tabular-nums">{l.dispatched}</td>
                    )}
                    {received && (
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {got}
                        {damaged > 0 && (
                          <span className="block text-xs text-warning">{damaged} damaged</span>
                        )}
                        {short > 0 && (
                          <span className="block text-xs text-danger">{short} short</span>
                        )}
                      </td>
                    )}
                    {fin && (
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {formatMoney(mainUnitCost(l))}
                      </td>
                    )}
                    {fin && (
                      <td className="px-3 py-2.5 text-right font-semibold tabular-nums">
                        {formatMoney(l.transfer_price)}
                      </td>
                    )}
                    {fin && (
                      <td className="px-3 py-2.5 text-right font-semibold tabular-nums">
                        {formatMoney(l.value)}
                      </td>
                    )}
                  </tr>
                  {l.cost_missing && (
                    <tr>
                      <td
                        colSpan={99}
                        className="bg-danger-50 px-3 py-2 text-xs font-semibold text-danger"
                      >
                        <AlertTriangle aria-hidden className="mr-1 inline size-4" />
                        No cost recorded for {l.sku_label}: no transfer price, so it can&apos;t be
                        dispatched until finance records a cost.
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      </div>

      {fin ? (
        <div className="flex justify-end">
          <dl aria-label="Totals" className="flex w-full max-w-md flex-col gap-2">
            <div className="flex justify-between gap-4">
              <dt>Value at main cost</dt>
              <dd className="font-bold tabular-nums">KES {formatMoney(t.total_cost_value)}</dd>
            </div>
            <div className="flex justify-between gap-4">
              <dt>Internal transfer charge{markup ? ` (${markup}%)` : ""}</dt>
              <dd className="font-bold tabular-nums">KES {formatMoney(internalCharge(t))}</dd>
            </div>
            <div className="flex justify-between gap-4 rounded-control bg-brand-100 px-3 py-2 text-lg">
              <dt className="font-bold">Value at transfer price</dt>
              <dd className="font-bold tabular-nums">KES {formatMoney(t.total_value)}</dd>
            </div>
            <p className="text-xs text-ink-subtle">
              {t.prices_fixed
                ? "Prices fixed at dispatch. "
                : "At today's cost: dispatch fixes the prices. "}
              The charge counts toward branch profitability and is left out of company stock value.
            </p>
            {missing.length > 0 && (
              <p className="text-xs text-ink-subtle">
                Totals leave out {missing.map((l) => l.sku_label).join(", ")} until a cost is
                recorded.
              </p>
            )}
          </dl>
        </div>
      ) : (
        <p className="flex flex-wrap justify-between gap-2 text-sm">
          <span>
            <b>{units}</b> units on this transfer
          </span>
          <span className="text-ink-subtle">
            Cost and transfer values are visible to finance and approvers only.
          </span>
        </p>
      )}
    </section>
  );
}

/** The aside: where the transfer is and the step buttons for this reader. */
function NextStep({ t }: { t: Transfer }) {
  const me = useCurrentMe();
  const can = transferActions(t, me);
  const step = useStepTransfer(t.id);
  const key = useIdempotencyKey();
  const [comment, setComment] = useState("");
  const [error, setError] = useState<string | null>(null);
  const blocked = t.lines.some((l) => l.cost_missing);

  const run = (s: TransferStep) => {
    const text = comment.trim();
    if ((s === "reject" || s === "cancel") && !text) {
      setError(s === "reject" ? "Say why you reject it." : "Say why it is cancelled.");
      return;
    }
    setError(null);
    step.mutate(
      { step: s, expected_version: t.version, comment: text, key: key.key() },
      {
        onSuccess: () => {
          key.renew();
          setComment("");
        },
        onError: (err) => err.status >= 400 && err.status < 500 && key.renew(),
      },
    );
  };
  const busy = (s: TransferStep) => step.isPending && step.variables?.step === s;
  const needsComment = can.decide || can.withdraw || can.cancelApproved;

  const note: Record<Transfer["status"], string> = {
    draft: `Draft by ${t.created_by_name}. Submit it for the main warehouse to approve.`,
    submitted: `Submitted by ${t.submitted_by_name ?? t.created_by_name}. Waiting for approval at ${t.from_branch.name}.`,
    approved: blocked
      ? "Dispatch is blocked: a line has no cost. Finance records the cost, or the line is removed and sent later."
      : `Approved by ${t.decided_by_name ?? "the main warehouse"}. Stock leaves ${t.from_branch.name} on dispatch, and the transfer prices are fixed then.`,
    dispatched: `In transit since ${t.dispatched_at ? formatDateTime(t.dispatched_at) : "dispatch"}. ${t.to_branch.name} confirms quantities on arrival.`,
    received:
      t.open_short > 0
        ? `Received with ${t.open_short} short. The main warehouse settles it as found or lost.`
        : `Received at ${t.to_branch.name}${t.received_at ? ` ${formatDateTime(t.received_at)}` : ""}. The branch cost for these lines now includes the transfer price.`,
    rejected: `Rejected by ${t.decided_by_name ?? "the main warehouse"}${t.decision_comment ? `: ${t.decision_comment}` : "."}`,
    cancelled: `Cancelled by ${t.cancelled_by_name ?? "someone"}${t.cancel_reason ? `: ${t.cancel_reason}` : "."}`,
  };

  return (
    <section aria-labelledby="next-heading" className="glass flex flex-col gap-3 px-5 py-5">
      <h2 id="next-heading" className="text-xl font-bold">
        {STATUS_LABEL[t.status]}
      </h2>
      {t.status === "approved" && blocked ? (
        <p
          role="note"
          className="rounded-control border border-danger/30 bg-danger-50 px-3 py-2 text-sm font-semibold text-danger"
        >
          {note.approved}
        </p>
      ) : (
        <p className="text-sm">{note[t.status]}</p>
      )}
      {can.decideBlocked && (
        <p className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          {can.decideBlocked}
        </p>
      )}
      {needsComment && (
        <Field
          label="Comment"
          hint="Required to reject, withdraw or cancel."
          error={error ?? undefined}
        >
          {(p) => (
            <textarea
              {...p}
              maxLength={1000}
              className={`${inputClass} min-h-16 py-2`}
              value={comment}
              onChange={(e) => setComment(e.target.value)}
            />
          )}
        </Field>
      )}
      <div className="flex flex-col gap-2">
        {can.submit && (
          <button
            type="button"
            className="btn btn-primary w-full"
            disabled={step.isPending}
            onClick={() => run("submit")}
          >
            {busy("submit") ? (
              <Spinner className="size-5" />
            ) : (
              <Send aria-hidden className="size-5" />
            )}
            Submit for approval
          </button>
        )}
        {can.decide && (
          <>
            <button
              type="button"
              className="btn btn-primary w-full"
              disabled={step.isPending || !!can.decideBlocked}
              onClick={() => run("approve")}
            >
              {busy("approve") ? (
                <Spinner className="size-5" />
              ) : (
                <CheckCircle2 aria-hidden className="size-5" />
              )}
              Approve transfer
            </button>
            <button
              type="button"
              className="btn btn-danger-outline w-full"
              disabled={step.isPending || !!can.decideBlocked}
              onClick={() => run("reject")}
            >
              {busy("reject") ? (
                <Spinner className="size-5" />
              ) : (
                <Undo2 aria-hidden className="size-5" />
              )}
              Reject
            </button>
          </>
        )}
        {(can.withdraw || can.cancelApproved) && (
          <button
            type="button"
            className="btn btn-danger-outline w-full"
            disabled={step.isPending}
            onClick={() => run("cancel")}
          >
            {busy("cancel") ? (
              <Spinner className="size-5" />
            ) : (
              <XCircle aria-hidden className="size-5" />
            )}
            {can.withdraw ? "Withdraw request" : "Cancel transfer"}
          </button>
        )}
      </div>
      <ErrorNotice error={step.error} friendly={TRANSFER_ERROR} />
    </section>
  );
}

/** Pick batches, soonest expiry first, and dispatch into transit. */
function Dispatch({ t }: { t: Transfer }) {
  const dispatch = useDispatchTransfer(t.id);
  const key = useIdempotencyKey();
  const [picks, setPicks] = useState<PlannedPick[]>(() =>
    t.lines.flatMap((l) => suggestPicks(l, t.available_stock)),
  );
  const [problem, setProblem] = useState<string | null>(null);
  const blocked = t.lines.some((l) => l.cost_missing);

  const send = () => {
    const p = pickProblem(t.lines, picks);
    setProblem(p);
    if (p) return;
    dispatch.mutate(
      {
        expected_version: t.version,
        key: key.key(),
        picks: picks
          .filter((x) => x.quantity > 0)
          .map((x) => ({
            line_no: x.line_no,
            batch_id: x.batch_id,
            location_id: x.location_id,
            quantity: x.quantity,
          })),
      },
      { onError: (err) => err.status >= 400 && err.status < 500 && key.renew() },
    );
  };

  return (
    <section
      aria-labelledby="dispatch-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="dispatch-heading" className="flex items-center gap-2 text-xl font-bold">
        <Truck aria-hidden className="size-5 text-brand-600" /> Dispatch from {t.from_branch.name}
      </h2>
      <p className="text-sm">
        Batches are suggested soonest expiry first. Change the quantities if you pick from other
        batches.
      </p>
      {t.lines.map((l) => {
        const mine = picks.filter((p) => p.line_no === l.line_no);
        const picked = mine.reduce((a, p) => a + p.quantity, 0);
        return (
          <div key={l.line_no} className="flex flex-col gap-2">
            <p className="font-semibold">
              {l.sku_label}{" "}
              <span className="text-sm font-normal text-ink-subtle">
                · {picked} of {l.quantity} {l.unit_code} picked
              </span>
            </p>
            {mine.length === 0 ? (
              <p className="text-sm text-danger">No stock to pick at {t.from_branch.name}.</p>
            ) : (
              <ul className="divide-y divide-line rounded-control border border-line">
                {mine.map((p) => (
                  <li
                    key={`${p.batch_id}:${p.location_id}`}
                    className="flex flex-wrap items-center gap-3 px-3 py-2"
                  >
                    <span className="min-w-0 flex-1 text-sm">
                      <span className="font-mono">{p.lot_number}</span> · {p.location_code} · exp{" "}
                      {formatExpiry(p.expires_on, p.expiry_precision)} · {p.available} {l.unit_code}{" "}
                      available
                    </span>
                    <input
                      inputMode="numeric"
                      aria-label={`${l.unit_code} from batch ${p.lot_number}`}
                      className={`${inputClass} w-24`}
                      value={String(p.quantity)}
                      onChange={(e) => {
                        const n = Number(e.target.value.replace(/\D/g, "") || "0");
                        setPicks((ps) =>
                          ps.map((x) =>
                            x.line_no === p.line_no &&
                            x.batch_id === p.batch_id &&
                            x.location_id === p.location_id
                              ? { ...x, quantity: n }
                              : x,
                          ),
                        );
                      }}
                    />
                  </li>
                ))}
              </ul>
            )}
          </div>
        );
      })}
      {problem && (
        <p role="alert" className="rounded-control bg-danger-50 px-3 py-2 text-sm text-danger">
          {problem}
        </p>
      )}
      <ErrorNotice error={dispatch.error} friendly={TRANSFER_ERROR} />
      <div className="flex justify-end">
        <button
          type="button"
          className="btn btn-primary"
          disabled={blocked || dispatch.isPending}
          aria-describedby={blocked ? "lines-heading" : undefined}
          onClick={send}
        >
          {dispatch.isPending ? (
            <Spinner className="size-5" />
          ) : (
            <Truck aria-hidden className="size-5" />
          )}
          Dispatch
        </button>
      </div>
    </section>
  );
}

/** Count what arrived per batch: received into stock, damaged set aside, the rest short. */
function Receive({ t }: { t: Transfer }) {
  const receive = useReceiveTransfer(t.id);
  const key = useIdempotencyKey();
  const [location, setLocation] = useState(t.receiving_locations[0]?.id ?? "");
  const [arrivals, setArrivals] = useState<Arrival[]>(() =>
    t.lines.flatMap((l) =>
      l.picks.map((p) => ({
        line_no: l.line_no,
        pick_no: p.pick_no,
        sent: p.quantity,
        received: p.quantity,
        damaged: 0,
      })),
    ),
  );
  const [problem, setProblem] = useState<string | null>(null);
  const set = (a: Arrival, patch: Partial<Arrival>) =>
    setArrivals((as) =>
      as.map((x) => (x.line_no === a.line_no && x.pick_no === a.pick_no ? { ...x, ...patch } : x)),
    );
  const num = (v: string) => Number(v.replace(/\D/g, "") || "0");

  const send = () => {
    const p = receiptProblem(arrivals);
    setProblem(p);
    if (p) return;
    receive.mutate(
      {
        expected_version: t.version,
        key: key.key(),
        location_id: location || null,
        picks: arrivals.map(({ line_no, pick_no, received, damaged }) => ({
          line_no,
          pick_no,
          received,
          damaged,
        })),
      },
      { onError: (err) => err.status >= 400 && err.status < 500 && key.renew() },
    );
  };

  return (
    <section
      aria-labelledby="receive-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="receive-heading" className="flex items-center gap-2 text-xl font-bold">
        <PackageCheck aria-hidden className="size-5 text-brand-600" /> Confirm received at{" "}
        {t.to_branch.name}
      </h2>
      <p className="text-sm">
        Count each batch as it arrives. What is neither received nor damaged is recorded as short
        and stays visible until the main warehouse settles it.
      </p>
      {t.receiving_locations.length > 1 && (
        <SelectField
          label="Put away at"
          className="sm:w-72"
          value={location}
          options={t.receiving_locations.map((l) => ({
            value: l.id,
            label: `${l.code} · ${l.name}`,
          }))}
          onChange={setLocation}
        />
      )}
      <ul className="divide-y divide-line rounded-control border border-line">
        {arrivals.map((a) => {
          const l = t.lines.find((x) => x.line_no === a.line_no)!;
          const p = l.picks.find((x) => x.pick_no === a.pick_no)!;
          const short = shortOf(a);
          return (
            <li
              key={`${a.line_no}:${a.pick_no}`}
              className="flex flex-wrap items-end gap-3 px-3 py-3"
            >
              <div className="min-w-0 flex-[1_1_14rem]">
                <p className="font-semibold">{l.sku_label}</p>
                <p className="text-xs text-ink-subtle">
                  Batch <span className="font-mono">{p.lot_number}</span> · {a.sent} {l.unit_code}{" "}
                  sent
                </p>
              </div>
              <Field label="Received" className="w-24">
                {(f) => (
                  <input
                    {...f}
                    inputMode="numeric"
                    aria-label={`Received of batch ${p.lot_number}`}
                    className={inputClass}
                    value={String(a.received)}
                    onChange={(e) => set(a, { received: num(e.target.value) })}
                  />
                )}
              </Field>
              <Field label="Damaged" className="w-24">
                {(f) => (
                  <input
                    {...f}
                    inputMode="numeric"
                    aria-label={`Damaged of batch ${p.lot_number}`}
                    className={inputClass}
                    value={String(a.damaged)}
                    onChange={(e) => set(a, { damaged: num(e.target.value) })}
                  />
                )}
              </Field>
              <p
                className={clsx(
                  "min-w-20 pb-2.5 text-sm font-semibold",
                  short > 0 ? "text-danger" : "text-ink-subtle",
                )}
              >
                Short: {short}
              </p>
            </li>
          );
        })}
      </ul>
      {problem && (
        <p role="alert" className="rounded-control bg-danger-50 px-3 py-2 text-sm text-danger">
          {problem}
        </p>
      )}
      <ErrorNotice error={receive.error} friendly={TRANSFER_ERROR} />
      <div className="flex justify-end">
        <button
          type="button"
          className="btn btn-primary"
          disabled={receive.isPending}
          onClick={send}
        >
          {receive.isPending ? (
            <Spinner className="size-5" />
          ) : (
            <PackageCheck aria-hidden className="size-5" />
          )}
          Confirm received
        </button>
      </div>
    </section>
  );
}

/** Settle a short batch: found (it arrives late) or lost (written off from transit). */
function Resolve({ t }: { t: Transfer }) {
  const resolve = useResolveTransfer(t.id);
  const key = useIdempotencyKey();
  const open = t.lines.flatMap((l) =>
    l.picks.filter((p) => p.open_short > 0).map((p) => ({ l, p })),
  );
  const [target, setTarget] = useState(open[0] ? `${open[0].l.line_no}:${open[0].p.pick_no}` : "");
  const [kind, setKind] = useState<ResolutionKind>("found");
  const [quantity, setQuantity] = useState(String(open[0]?.p.open_short ?? 1));
  const [reason, setReason] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const chosen = open.find(({ l, p }) => `${l.line_no}:${p.pick_no}` === target);

  const send = () => {
    const n = Number(quantity);
    if (!chosen) return;
    if (!Number.isInteger(n) || n < 1 || n > chosen.p.open_short)
      return setProblem(`Enter 1 to ${chosen.p.open_short}.`);
    if (!reason.trim()) return setProblem("Say what happened.");
    setProblem(null);
    resolve.mutate(
      {
        expected_version: t.version,
        key: key.key(),
        line_no: chosen.l.line_no,
        pick_no: chosen.p.pick_no,
        kind,
        quantity: n,
        reason: reason.trim(),
      },
      {
        onSuccess: () => {
          key.renew();
          setReason("");
        },
        onError: (err) => err.status >= 400 && err.status < 500 && key.renew(),
      },
    );
  };

  return (
    <section
      aria-labelledby="resolve-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="resolve-heading" className="text-xl font-bold">
        Settle the short quantity
      </h2>
      <div className="flex flex-wrap items-end gap-3">
        {open.length > 1 && (
          <SelectField
            label="Batch"
            className="sm:w-72"
            value={target}
            options={open.map(({ l, p }) => ({
              value: `${l.line_no}:${p.pick_no}`,
              label: `${l.sku_label} · ${p.lot_number} · ${p.open_short} short`,
            }))}
            onChange={setTarget}
          />
        )}
        <SelectField
          label="Outcome"
          className="w-56"
          value={kind}
          options={[
            { value: "found", label: "Found: arrives at the branch" },
            { value: "lost", label: "Lost: written off" },
          ]}
          onChange={(v) => setKind(v as ResolutionKind)}
        />
        <Field label="Quantity" className="w-24">
          {(f) => (
            <input
              {...f}
              inputMode="numeric"
              className={inputClass}
              value={quantity}
              onChange={(e) => setQuantity(e.target.value.replace(/\D/g, ""))}
            />
          )}
        </Field>
      </div>
      <Field label="What happened">
        {(f) => (
          <textarea
            {...f}
            maxLength={1000}
            className={`${inputClass} min-h-16 py-2`}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
          />
        )}
      </Field>
      {problem && (
        <p role="alert" className="rounded-control bg-danger-50 px-3 py-2 text-sm text-danger">
          {problem}
        </p>
      )}
      <ErrorNotice error={resolve.error} friendly={TRANSFER_ERROR} />
      <div className="flex justify-end">
        <button
          type="button"
          className="btn btn-primary"
          disabled={resolve.isPending}
          onClick={send}
        >
          {resolve.isPending && <Spinner className="size-5" />}
          Record outcome
        </button>
      </div>
    </section>
  );
}

function Resolutions({ t }: { t: Transfer }) {
  return (
    <section aria-labelledby="settled-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="settled-heading" className="text-xl font-bold">
        Short quantities settled
      </h2>
      <ul className="mt-2 divide-y divide-line text-sm">
        {t.resolutions.map((r) => {
          const l = t.lines.find((x) => x.line_no === r.line_no);
          return (
            <li key={r.id} className="py-2">
              <span className="font-semibold">
                {r.kind === "found" ? "Found" : "Lost"}: {r.quantity} {l?.unit_code}
              </span>{" "}
              of {l?.sku_label} · {r.reason} · {r.resolved_by_name}, {formatDateTime(r.resolved_at)}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** Finance: what the branch records against what company stock keeps. */
function SidesRecord({ t }: { t: Transfer }) {
  const priced = t.lines.filter((l) => l.transfer_price);
  if (priced.length === 0) return null;
  const markup = markupOf(t);
  return (
    <section aria-labelledby="sides-heading" className="glass flex flex-col gap-2 px-5 py-5">
      <h2 id="sides-heading" className="text-xl font-bold">
        What each side records
      </h2>
      <dl className="flex flex-col gap-2 text-sm">
        {priced.map((l) => (
          <div key={l.line_no} className="flex flex-col gap-1">
            <div className="flex justify-between gap-3">
              <dt>
                {t.to_branch.name} cost · {l.sku_label}
              </dt>
              <dd className="font-bold whitespace-nowrap">
                {formatMoney(l.transfer_price)} / {l.unit_code}
              </dd>
            </div>
            <div className="flex justify-between gap-3">
              <dt>Company stock value · {l.sku_label}</dt>
              <dd className="font-bold whitespace-nowrap">
                {formatMoney(mainUnitCost(l))} / {l.unit_code}
              </dd>
            </div>
          </div>
        ))}
      </dl>
      <p className="text-xs text-ink-subtle">
        The branch pays the transfer price, so its margins include the
        {markup ? ` ${markup}%` : ""} charge. Company figures keep the main warehouse&apos;s cost.
      </p>
    </section>
  );
}

function History({ t }: { t: Transfer }) {
  const rows: Array<[string, string | null | undefined, string | null | undefined]> = [
    ["Requested", t.created_by_name, t.created_at],
    ["Submitted", t.submitted_by_name, t.submitted_at],
    [t.status === "rejected" ? "Rejected" : "Approved", t.decided_by_name, t.decided_at],
    ["Dispatched", t.dispatched_by_name, t.dispatched_at],
    [
      `Received${t.receiving_location_code ? ` into ${t.receiving_location_code}` : ""}`,
      t.received_by_name,
      t.received_at,
    ],
    ["Cancelled", t.cancelled_by_name, t.cancelled_at],
  ];
  return (
    <section aria-labelledby="history-heading" className="glass px-5 py-5">
      <h2 id="history-heading" className="text-xl font-bold">
        History
      </h2>
      <ol className="mt-2 flex flex-col gap-2 text-sm">
        {rows
          .filter(([, , at]) => !!at)
          .map(([what, who, at]) => (
            <li key={what}>
              <span className="font-semibold">{what}</span> · {who} · {formatDateTime(at!)}
            </li>
          ))}
      </ol>
      <p className="mt-3 text-xs text-ink-subtle">
        <Link to="/inventory/transfers">All transfers</Link>
      </p>
    </section>
  );
}
