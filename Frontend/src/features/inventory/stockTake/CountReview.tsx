//! Reviewing a submitted count: expected against counted with the difference (and its value
//! for cost readers), lines that moved since they were counted or would cut into reserved
//! stock, each line's history; send lines back for a blind recount, approve with a reason
//! for every difference, cancel, or lift the freeze. A posted or cancelled count shows the
//! same table read-only, as the variance report.

import clsx from "clsx";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  RotateCcw,
  Snowflake,
  XCircle,
} from "lucide-react";
import { Fragment, useState } from "react";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { formatQty } from "../../products/labels";
import { formatKes } from "../../products/priceMath";
import { formatDate } from "../../products/stockLabels";
import { useApproveCount, useReasonStep, useRecount, type CountLine, type StockCount } from "./api";
import {
  COUNT_ERROR,
  approveBody,
  hasVariance,
  missingReasons,
  reasonErrors,
  recountedBySame,
  reviewLines,
  reviewTotals,
  type CountActions,
  type ReviewFilter,
  enteredText,
} from "./labels";
import { LineHistory, LineInfo, ReasonDialog, Variance } from "./parts";

const FILTERS: Array<[ReviewFilter, string]> = [
  ["all", "All lines"],
  ["variance", "Differences only"],
  ["moved", "Moved since counted"],
  ["reserved", "Short of reserved stock"],
];

export function CountReview({ c, can }: { c: StockCount; can: CountActions }) {
  const [filter, setFilter] = useState<ReviewFilter>("all");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const totals = reviewTotals(c.lines);
  const lines = reviewLines(c.lines, filter);
  const toggle = (id: string) =>
    setSelected((s) => {
      const n = new Set(s);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });

  return (
    <div className="flex flex-col gap-4">
      <ReviewActions
        c={c}
        can={can}
        selected={c.lines.filter((l) => selected.has(l.id))}
        onRecounted={() => setSelected(new Set())}
        reservedLines={totals.reserved}
      />
      <section aria-labelledby="review-heading" className="flex flex-col gap-3">
        <div className="glass flex flex-col gap-3 px-4 py-4 sm:px-5">
          <h2 id="review-heading" className="text-xl font-bold">
            Differences
          </h2>
          <ul aria-label="Review figures" className="flex flex-wrap gap-2 text-sm">
            <li className="chip border border-line bg-white text-ink">
              {formatQty(totals.variances)} of {formatQty(c.lines.length)} lines differ
            </li>
            <li className="chip bg-success-50 text-success">+{formatQty(totals.over)} over</li>
            <li className="chip bg-danger-50 text-danger">−{formatQty(totals.short)} short</li>
            {totals.value != null && (
              <li className="chip border border-line bg-white text-ink">
                Net value {formatKes(totals.value)}
              </li>
            )}
            {totals.moved > 0 && (
              <li className="chip bg-info-50 text-brand-700">
                {formatQty(totals.moved)} moved since counted
              </li>
            )}
            {totals.reserved > 0 && (
              <li className="chip bg-warning-50 text-warning">
                {formatQty(totals.reserved)} short of reserved stock
              </li>
            )}
          </ul>
          <div role="group" aria-label="Show lines" className="flex flex-wrap gap-2">
            {FILTERS.map(([f, label]) => (
              <button
                key={f}
                type="button"
                aria-pressed={filter === f}
                onClick={() => setFilter(f)}
                className={clsx(
                  "chip min-h-11 px-4 text-sm",
                  filter === f
                    ? "bg-brand-600 text-white"
                    : "border border-line bg-white text-ink hover:bg-brand-50",
                )}
              >
                {label}
              </button>
            ))}
          </div>
        </div>
        {lines.length === 0 ? (
          <p className="glass px-5 py-6 text-center">No line matches this filter.</p>
        ) : (
          <VarianceTable
            c={c}
            lines={lines}
            selectable={can.decide && !can.reviewBlocked}
            selected={selected}
            onToggle={toggle}
          />
        )}
      </section>
    </div>
  );
}

/** The posted or cancelled count as a read-only variance report. */
export function CountReport({ c }: { c: StockCount }) {
  const lines = reviewLines(c.lines, "all");
  const totals = reviewTotals(c.lines);
  return (
    <section aria-labelledby="report-heading" className="flex flex-col gap-3">
      <div className="glass flex flex-col gap-3 px-4 py-4 sm:px-5">
        <h2 id="report-heading" className="text-xl font-bold">
          {c.status === "posted" ? "Variance report" : "Count sheet"}
        </h2>
        {!c.blind && c.status === "posted" && (
          <ul aria-label="Report figures" className="flex flex-wrap gap-2 text-sm">
            <li className="chip border border-line bg-white text-ink">
              {formatQty(totals.variances)} of {formatQty(c.lines.length)} lines differed
            </li>
            <li className="chip bg-success-50 text-success">+{formatQty(totals.over)} over</li>
            <li className="chip bg-danger-50 text-danger">−{formatQty(totals.short)} short</li>
            {totals.value != null && (
              <li className="chip border border-line bg-white text-ink">
                Net value {formatKes(totals.value)}
              </li>
            )}
          </ul>
        )}
      </div>
      <VarianceTable
        c={c}
        lines={lines}
        selectable={false}
        selected={new Set()}
        onToggle={() => {}}
      />
    </section>
  );
}

function Flags({ l }: { l: CountLine }) {
  const flags: Array<[string, string]> = [];
  if (l.moved_since_counted) flags.push(["Moved since counted", "bg-info-50 text-brand-700"]);
  if ((l.reserved_shortfall ?? 0) > 0)
    flags.push([
      `${formatQty(l.reserved_shortfall!)} short of reserved`,
      "bg-warning-50 text-warning",
    ]);
  if (recountedBySame(l))
    flags.push(["Recounted by the same person", "bg-warning-50 text-warning"]);
  if (flags.length === 0) return null;
  return (
    <span className="flex flex-wrap gap-1">
      {flags.map(([text, tone]) => (
        <span key={text} className={clsx("chip px-2 py-0.5 text-xs whitespace-nowrap", tone)}>
          {text}
        </span>
      ))}
    </span>
  );
}

function VarianceTable({
  c,
  lines,
  selectable,
  selected,
  onToggle,
}: {
  c: StockCount;
  lines: CountLine[];
  selectable: boolean;
  selected: Set<string>;
  onToggle: (id: string) => void;
}) {
  const [open, setOpen] = useState<Set<string>>(new Set());
  const flip = (id: string) =>
    setOpen((s) => {
      const n = new Set(s);
      if (n.has(id)) n.delete(id);
      else n.add(id);
      return n;
    });
  const showExpected = lines.some((l) => l.expected_base != null);
  const showValue = lines.some((l) => l.value != null);
  const showReason = c.status === "posted";
  const th = "border-b border-line px-3 py-3 text-left whitespace-nowrap";
  const td = "border-b border-line/70 px-3 py-2.5 align-top";
  const cols =
    5 + Number(selectable) + Number(showExpected) * 2 + Number(showValue) + Number(showReason);

  return (
    <>
      <div className="relative hidden overflow-x-auto rounded-lg border border-line bg-white md:block">
        <table className="w-full min-w-[60rem] border-separate border-spacing-0 text-sm">
          <caption className="sr-only">Count lines: expected, counted and difference</caption>
          <thead className="bg-brand-50 text-xs font-semibold text-ink-muted">
            <tr>
              {selectable && (
                <th scope="col" className={th}>
                  <span className="sr-only">Choose for recount</span>
                </th>
              )}
              <th scope="col" className={clsx(th, "w-full")}>
                Line
              </th>
              {showExpected && (
                <th scope="col" className={clsx(th, "text-right")}>
                  Expected
                </th>
              )}
              <th scope="col" className={clsx(th, "text-right")}>
                Counted
              </th>
              {showExpected && (
                <th scope="col" className={clsx(th, "text-right")}>
                  Difference
                </th>
              )}
              {showValue && (
                <th scope="col" className={clsx(th, "text-right")}>
                  Value
                </th>
              )}
              <th scope="col" className={th}>
                Flags
              </th>
              {showReason && (
                <th scope="col" className={th}>
                  Reason
                </th>
              )}
              <th scope="col" className={th}>
                Counted by
              </th>
              <th scope="col" className={th}>
                <span className="sr-only">History</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {lines.map((l) => (
              <Fragment key={l.id}>
                <tr
                  className={clsx("hover:bg-brand-50/40", selected.has(l.id) && "bg-brand-50/60")}
                >
                  {selectable && (
                    <td className={td}>
                      <input
                        type="checkbox"
                        className="size-5 accent-brand-600"
                        aria-label={`Choose line ${l.line_no} for recount`}
                        checked={selected.has(l.id)}
                        onChange={() => onToggle(l.id)}
                      />
                    </td>
                  )}
                  <td className={td}>
                    <LineInfo l={l} />
                  </td>
                  {showExpected && (
                    <td className={clsx(td, "text-right tabular-nums")}>
                      {l.expected_base == null ? "—" : formatQty(l.expected_base)}
                    </td>
                  )}
                  <td className={clsx(td, "text-right whitespace-nowrap tabular-nums")}>
                    {l.counted_base == null ? "—" : formatQty(l.counted_base)}
                    <span className="block text-xs text-ink-subtle">{l.base_unit}</span>
                  </td>
                  {showExpected && (
                    <td className={clsx(td, "text-right")}>
                      <Variance n={l.variance} />
                    </td>
                  )}
                  {showValue && (
                    <td className={clsx(td, "text-right whitespace-nowrap tabular-nums")}>
                      {l.value == null ? "—" : formatKes(l.value)}
                    </td>
                  )}
                  <td className={td}>
                    <Flags l={l} />
                  </td>
                  {showReason && <td className={td}>{l.reason ?? "—"}</td>}
                  <td className={clsx(td, "whitespace-nowrap")}>{l.counted_by_name ?? "—"}</td>
                  <td className={td}>
                    <button
                      type="button"
                      className="btn btn-ghost min-h-9 px-2 text-xs"
                      aria-expanded={open.has(l.id)}
                      aria-label={`History of line ${l.line_no}`}
                      onClick={() => flip(l.id)}
                    >
                      History
                      <ChevronDown
                        aria-hidden
                        className={clsx("size-4 transition", open.has(l.id) && "rotate-180")}
                      />
                    </button>
                  </td>
                </tr>
                {open.has(l.id) && (
                  <tr>
                    <td colSpan={cols} className="border-b border-line/70 bg-canvas/60 px-6 py-3">
                      <LineHistory l={l} />
                    </td>
                  </tr>
                )}
              </Fragment>
            ))}
          </tbody>
        </table>
      </div>

      <ul aria-label="Count lines" className="flex flex-col gap-2 md:hidden">
        {lines.map((l) => (
          <li
            key={l.id}
            className={clsx(
              "glass flex flex-col gap-2 px-4 py-3",
              selected.has(l.id) && "ring-2 ring-brand-300",
            )}
          >
            <div className="flex items-start gap-3">
              {selectable && (
                <input
                  type="checkbox"
                  className="mt-1 size-5 shrink-0 accent-brand-600"
                  aria-label={`Choose line ${l.line_no} for recount`}
                  checked={selected.has(l.id)}
                  onChange={() => onToggle(l.id)}
                />
              )}
              <LineInfo l={l} />
            </div>
            <dl className="grid grid-cols-3 gap-2 text-sm">
              {showExpected && (
                <div>
                  <dt className="text-xs text-ink-subtle">Expected</dt>
                  <dd className="font-bold">
                    {l.expected_base == null ? "—" : formatQty(l.expected_base)}
                  </dd>
                </div>
              )}
              <div className={clsx(!showExpected && "col-span-3")}>
                <dt className="text-xs text-ink-subtle">Counted</dt>
                <dd className="font-bold">
                  {showExpected
                    ? l.counted_base == null
                      ? "—"
                      : formatQty(l.counted_base)
                    : enteredText(l)}
                </dd>
              </div>
              {showExpected && (
                <div>
                  <dt className="text-xs text-ink-subtle">Difference</dt>
                  <dd>
                    <Variance n={l.variance} />
                  </dd>
                </div>
              )}
            </dl>
            {l.value != null && (
              <p className="text-sm">
                Value <span className="font-semibold">{formatKes(l.value)}</span>
              </p>
            )}
            <Flags l={l} />
            {showReason && l.reason && <p className="text-sm">Reason: {l.reason}</p>}
            <button
              type="button"
              className="btn btn-ghost min-h-9 self-start px-2 text-xs"
              aria-expanded={open.has(l.id)}
              aria-label={`History of line ${l.line_no}`}
              onClick={() => flip(l.id)}
            >
              History
              <ChevronDown aria-hidden className={clsx("size-4", open.has(l.id) && "rotate-180")} />
            </button>
            {open.has(l.id) && <LineHistory l={l} />}
          </li>
        ))}
      </ul>
    </>
  );
}

function ReviewActions({
  c,
  can,
  selected,
  onRecounted,
  reservedLines,
}: {
  c: StockCount;
  can: CountActions;
  selected: CountLine[];
  onRecounted: () => void;
  reservedLines: number;
}) {
  const recount = useRecount(c.id);
  const step = useReasonStep(c.id);
  const key = useIdempotencyKey();
  const [dialog, setDialog] = useState<"approve" | "cancel" | "lift" | null>(null);
  const blocked = !!can.reviewBlocked;
  const counters = [...new Set(selected.map((l) => l.counted_by_name).filter(Boolean))];

  const runStep = (s: "cancel" | "lift-freeze", reason: string) =>
    step.mutate(
      { step: s, expected_version: c.version, reason, key: key.key() },
      {
        onSuccess: () => {
          key.renew();
          setDialog(null);
        },
        onError: (e) => e.status >= 400 && e.status < 500 && key.renew(),
      },
    );

  return (
    <section
      aria-labelledby="decide-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="decide-heading" className="text-xl font-bold">
        Review
      </h2>
      <p className="text-sm">
        Submitted by {c.submitted_by_name ?? "a counter"}
        {c.submitted_at ? ` on ${formatDate(c.submitted_at.slice(0, 10))}` : ""}. Check the
        differences, send doubtful lines back for a recount, then approve. Approving posts the
        differences to stock.
      </p>
      {can.reviewBlocked && (
        <p className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          {can.reviewBlocked}
        </p>
      )}
      {reservedLines > 0 && (
        <p className="flex items-start gap-2 rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          <AlertTriangle aria-hidden className="mt-0.5 size-4 shrink-0" />
          {reservedLines === 1 ? "One line" : `${reservedLines} lines`} would take stock that is
          reserved for customer orders. Approval is refused until those orders are released or
          moved, or the lines are recounted.
        </p>
      )}
      {selected.length > 0 && counters.length > 0 && (
        <p className="text-sm">
          The chosen lines were counted by {counters.join(" and ")}. If you can, ask someone else to
          recount them: the recount is blind and replaces the first count.
        </p>
      )}
      <ErrorNotice error={recount.error} friendly={COUNT_ERROR} />
      <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">
        {can.decide && (
          <>
            <button
              type="button"
              className="btn btn-primary"
              disabled={blocked}
              onClick={() => setDialog("approve")}
            >
              <CheckCircle2 aria-hidden className="size-5" /> Approve and post
            </button>
            <button
              type="button"
              className="btn btn-outline"
              disabled={blocked || selected.length === 0 || recount.isPending}
              onClick={() =>
                recount.mutate(
                  {
                    expected_version: c.version,
                    line_ids: selected.map((l) => l.id),
                    key: key.key(),
                  },
                  {
                    onSuccess: () => {
                      key.renew();
                      onRecounted();
                    },
                    onError: (e) => e.status >= 400 && e.status < 500 && key.renew(),
                  },
                )
              }
            >
              {recount.isPending ? (
                <Spinner className="size-5" />
              ) : (
                <RotateCcw aria-hidden className="size-5" />
              )}
              Send for recount ({selected.length})
            </button>
          </>
        )}
        {can.liftFreeze && (
          <button type="button" className="btn btn-outline" onClick={() => setDialog("lift")}>
            <Snowflake aria-hidden className="size-5" /> Lift freeze
          </button>
        )}
        {can.cancel && (
          <button
            type="button"
            className="btn btn-danger-outline"
            onClick={() => setDialog("cancel")}
          >
            <XCircle aria-hidden className="size-5" /> Cancel count
          </button>
        )}
      </div>
      {can.decide && !blocked && selected.length === 0 && (
        <p className="text-xs text-ink-subtle">Tick lines in the table to send them for recount.</p>
      )}

      {dialog === "approve" && <ApproveDialog c={c} onClose={() => setDialog(null)} />}
      <CountStepDialogs c={c} dialog={dialog} setDialog={setDialog} step={step} run={runStep} />
    </section>
  );
}

/** Cancel and lift-freeze dialogs, shared by the review and the counting view. */
export function CountStepDialogs({
  c,
  dialog,
  setDialog,
  step,
  run,
}: {
  c: StockCount;
  dialog: string | null;
  setDialog: (d: null) => void;
  step: ReturnType<typeof useReasonStep>;
  run: (s: "cancel" | "lift-freeze", reason: string) => void;
}) {
  return (
    <>
      <ReasonDialog
        open={dialog === "cancel"}
        onOpenChange={(o) => !o && setDialog(null)}
        title={`Cancel ${c.reference}`}
        description="Nothing is posted and the counts are kept for the record. A frozen count unfreezes."
        label="Why cancel it?"
        action="Cancel count"
        danger
        pending={step.isPending}
        error={step.variables?.step === "cancel" ? step.error : null}
        onConfirm={(r) => run("cancel", r)}
      />
      <ReasonDialog
        open={dialog === "lift"}
        onOpenChange={(o) => !o && setDialog(null)}
        title="Lift the freeze"
        description="Picking, receiving, transfers and adjustments can move this stock again. Counting carries on."
        label="Why lift it now?"
        action="Lift freeze"
        pending={step.isPending}
        error={step.variables?.step === "lift-freeze" ? step.error : null}
        onConfirm={(r) => run("lift-freeze", r)}
      />
    </>
  );
}

function ApproveDialog({ c, onClose }: { c: StockCount; onClose: () => void }) {
  const approve = useApproveCount(c.id);
  const key = useIdempotencyKey();
  const [all, setAll] = useState("");
  const [overrides, setOverrides] = useState<Record<string, string>>({});
  const [problem, setProblem] = useState<string | null>(null);
  const variances = c.lines.filter(hasVariance).sort((a, b) => a.line_no - b.line_no);
  const apiErrors = reasonErrors(approve.error?.fields ?? []);
  const missing = new Set(missingReasons(c.lines, all, overrides).map((l) => l.line_no));

  const submit = () => {
    if (missing.size > 0 && variances.length > 0)
      return setProblem(
        "Every line with a difference needs a reason. Give one reason for all, or one per line.",
      );
    setProblem(null);
    approve.mutate(
      { expected_version: c.version, ...approveBody(c.lines, all, overrides), key: key.key() },
      {
        onSuccess: () => {
          key.renew();
          onClose();
        },
        onError: (e) => e.status >= 400 && e.status < 500 && key.renew(),
      },
    );
  };

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Approve ${c.reference}`}
      description={
        variances.length === 0
          ? "Every count matches. Approving closes the count; nothing changes in stock."
          : `${variances.length} ${variances.length === 1 ? "line differs" : "lines differ"}. Approving posts the differences to stock. A posted count can't be undone: a new count corrects it.`
      }
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        {variances.length > 0 && (
          <>
            <Field
              label="Reason for all differences"
              hint="Used for every line below that has no reason of its own."
            >
              {(p) => (
                <textarea
                  {...p}
                  maxLength={500}
                  className={`${inputClass} min-h-16 py-2`}
                  value={all}
                  onChange={(e) => setAll(e.target.value)}
                />
              )}
            </Field>
            <ul aria-label="Reasons by line" className="flex flex-col gap-3">
              {variances.map((l) => {
                const error =
                  apiErrors[l.line_no] ??
                  (problem && missing.has(l.line_no) ? "Needs a reason." : undefined);
                return (
                  <li key={l.id} className="rounded-control border border-line px-3 py-2">
                    <p className="text-sm">
                      <span className="font-semibold">Line {l.line_no}</span> · {l.sku_label} · lot{" "}
                      {l.lot_number} · <Variance n={l.variance} unit={l.base_unit} />
                    </p>
                    <Field label={`Reason for line ${l.line_no}`} error={error} className="mt-1">
                      {(p) => (
                        <input
                          {...p}
                          maxLength={500}
                          className={inputClass}
                          placeholder={all.trim() || "Why it differs"}
                          value={overrides[l.id] ?? ""}
                          onChange={(e) => setOverrides((o) => ({ ...o, [l.id]: e.target.value }))}
                        />
                      )}
                    </Field>
                  </li>
                );
              })}
            </ul>
          </>
        )}
        {problem && (
          <p role="alert" className="text-sm text-danger">
            {problem}
          </p>
        )}
        <ErrorNotice error={approve.error} friendly={COUNT_ERROR} />
        <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back
          </button>
          <button type="submit" className="btn btn-primary" disabled={approve.isPending}>
            {approve.isPending && <Spinner className="size-5" />}
            Approve and post
          </button>
        </div>
      </form>
    </Dialog>
  );
}
