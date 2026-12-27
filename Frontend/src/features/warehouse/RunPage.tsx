//! One delivery run (designs D2 and D4, BD-49): its stops in delivery order, dispatched once
//! the vehicle leaves, then each stop's outcome recorded at a desk when the driver is back:
//! delivered (who signed, the date), partly delivered (per line: delivered, refused, damaged;
//! the rest comes back to staging) or not delivered (why). The signed delivery note or a photo
//! is kept with the stop (PDF or JPEG, at most 5 MB).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { ArrowDown, ArrowUp, Download, Pencil, Trash2, Truck, Upload, X } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import {
  useCancelRun,
  useDispatchRun,
  useDownloadScan,
  useReplaceRun,
  useRun,
  useStopOutcome,
  useStopScan,
  useWarehouseOrder,
  type DeliveryRun,
  type FailureReason,
  type RunStop,
  type StopStatus,
} from "./api";
import { DriverLinkPanel, RunCashPanel } from "./RunMoney";
import { DispatchShell } from "./shells";
import {
  FAILURE_REASON_LABEL,
  FAILURE_REASONS,
  orderReference,
  RUN_STATUS_LABEL,
  RUN_STATUS_TONE,
  runReference,
  STOP_STATUS_LABEL,
  STOP_STATUS_TONE,
  WAREHOUSE_ERROR,
  warehouseAccess,
} from "./warehouse";

const input =
  "min-h-11 rounded-control border border-line bg-white px-3 font-normal outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200";

export function RunPage({ id }: { id: string }) {
  const run = useRun(id);
  const ref = run.data ? runReference(run.data.number) : "Run";
  return (
    <DispatchShell
      tab="runs"
      crumbs={[{ label: "Delivery runs", to: "/dispatch/runs" }, { label: ref }]}
    >
      <div className="mx-auto flex max-w-5xl flex-col gap-5">
        {run.isPending ? (
          <Loading />
        ) : run.error ? (
          <ErrorNotice error={run.error} friendly={WAREHOUSE_ERROR} />
        ) : (
          <Run run={run.data} />
        )}
      </div>
    </DispatchShell>
  );
}

function Run({ run: r }: { run: DeliveryRun }) {
  const access = warehouseAccess(useCurrentMe());
  const may = access.dispatch(r.site_id);
  const dispatch = useDispatchRun(r.id);
  const dispatchKey = useIdempotencyKey();
  const pending = r.stops.filter((s) => s.status === "pending").length;
  return (
    <>
      <header className="glass flex flex-col gap-3 px-5 py-5 sm:flex-row sm:items-start sm:justify-between sm:px-7">
        <div>
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              {runReference(r.number)}
            </h1>
            <span
              className={clsx("chip px-2.5 py-0.5 text-xs", RUN_STATUS_TONE[r.status])}
              data-testid="run-status"
            >
              {RUN_STATUS_LABEL[r.status]}
            </span>
          </div>
          <p className="mt-1">
            {[
              formatDate(r.run_date),
              r.route_name,
              r.vehicle,
              r.driver ? `driver ${r.driver}` : null,
              `${r.stops.length} stop${r.stops.length === 1 ? "" : "s"}`,
            ]
              .filter(Boolean)
              .join(" · ")}
          </p>
          <p className="text-sm text-ink-subtle">
            Planned by {r.created_by_name}
            {r.dispatched_at &&
              ` · dispatched ${formatDate(r.dispatched_at)} by ${r.dispatched_by_name ?? "—"}`}
            {r.status === "dispatched" && pending > 0 && ` · ${pending} without outcome`}
          </p>
        </div>
        {may && r.status === "planned" && (
          <button
            type="button"
            className="btn btn-primary"
            disabled={dispatch.isPending}
            onClick={() =>
              dispatch.mutate(
                { expected_version: r.version, key: dispatchKey.key() },
                {
                  onSuccess: () => dispatchKey.renew(),
                  onError: (e) => {
                    if (e.status >= 400 && e.status < 500) dispatchKey.renew();
                  },
                },
              )
            }
          >
            <Truck aria-hidden className="size-4" />{" "}
            {dispatch.isPending ? "Dispatching…" : "Dispatch: vehicle left"}
          </button>
        )}
      </header>
      {dispatch.error && <ErrorNotice error={dispatch.error} friendly={WAREHOUSE_ERROR} />}
      {may && r.status === "planned" && <PlannedRunTools key={r.version} run={r} />}
      {may && <DriverLinkPanel run={r} />}
      <RunCashPanel run={r} />
      <ol className="flex flex-col gap-3">
        {r.stops.map((s) => (
          <Stop key={s.stop_no} run={r} stop={s} may={may} />
        ))}
      </ol>
    </>
  );
}

/** Changes a planned run (stops, order, date, vehicle, driver) or cancels it with a reason. */
function PlannedRunTools({ run: r }: { run: DeliveryRun }) {
  const replace = useReplaceRun(r.id);
  const replaceKey = useIdempotencyKey();
  const cancel = useCancelRun(r.id);
  const cancelKey = useIdempotencyKey();
  const [editing, setEditing] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [reason, setReason] = useState("");
  const [date, setDate] = useState(r.run_date);
  const [vehicle, setVehicle] = useState(r.vehicle ?? "");
  const [driver, setDriver] = useState(r.driver ?? "");
  const [stops, setStops] = useState<RunStop[]>(r.stops);
  const move = (i: number, by: number) =>
    setStops((xs) => {
      const n = [...xs];
      const j = i + by;
      if (j < 0 || j >= n.length) return xs;
      [n[i], n[j]] = [n[j]!, n[i]!];
      return n;
    });
  const renewOn = (k: { renew: () => void }) => ({
    onSuccess: () => k.renew(),
    onError: (e: { status: number }) => {
      if (e.status >= 400 && e.status < 500) k.renew();
    },
  });
  const save = () =>
    replace.mutate(
      {
        key: replaceKey.key(),
        body: {
          expected_version: r.version,
          site_id: r.site_id,
          route_id: r.route_id ?? null,
          run_date: date,
          vehicle: vehicle.trim() || null,
          driver: driver.trim() || null,
          note: r.note ?? null,
          stops: stops.map((s) =>
            s.order_id ? { order_id: s.order_id } : { transfer_id: s.transfer_id ?? null },
          ),
        },
      },
      { ...renewOn(replaceKey), onSuccess: () => (replaceKey.renew(), setEditing(false)) },
    );
  return (
    <section aria-label="Change the planned run" className="glass flex flex-col gap-3 px-5 py-4">
      <div className="flex flex-wrap gap-2">
        {!editing && (
          <button type="button" className="btn btn-outline" onClick={() => setEditing(true)}>
            <Pencil aria-hidden className="size-4" /> Change run
          </button>
        )}
        {!cancelling && (
          <button
            type="button"
            className="btn btn-danger-outline"
            onClick={() => setCancelling(true)}
          >
            <X aria-hidden className="size-4" /> Cancel run
          </button>
        )}
      </div>
      {editing && (
        <form
          aria-label="Run details and stops"
          className="flex flex-col gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            save();
          }}
        >
          <div className="grid gap-3 sm:grid-cols-3">
            <label className="flex flex-col gap-1 text-sm font-semibold">
              Run date
              <input
                type="date"
                className={input}
                value={date}
                onChange={(e) => setDate(e.target.value)}
              />
            </label>
            <label className="flex flex-col gap-1 text-sm font-semibold">
              Vehicle
              <input
                className={input}
                value={vehicle}
                onChange={(e) => setVehicle(e.target.value)}
              />
            </label>
            <label className="flex flex-col gap-1 text-sm font-semibold">
              Driver
              <input className={input} value={driver} onChange={(e) => setDriver(e.target.value)} />
            </label>
          </div>
          <ol className="flex flex-col divide-y divide-line" aria-label="Stops in order">
            {stops.map((s, i) => (
              <li
                key={s.order_id ?? s.transfer_id ?? s.stop_no}
                data-testid="edit-stop"
                className="flex items-center gap-2 py-2"
              >
                <span className="min-w-0 flex-1">
                  {i + 1}. {s.party} ·{" "}
                  {s.order_number != null
                    ? orderReference(s.order_number)
                    : `TR-${s.transfer_number ?? ""}`}
                </span>
                <button
                  type="button"
                  className="btn btn-ghost min-h-9 px-2"
                  aria-label={`Move ${s.party} up`}
                  disabled={i === 0}
                  onClick={() => move(i, -1)}
                >
                  <ArrowUp aria-hidden className="size-4" />
                </button>
                <button
                  type="button"
                  className="btn btn-ghost min-h-9 px-2"
                  aria-label={`Move ${s.party} down`}
                  disabled={i === stops.length - 1}
                  onClick={() => move(i, 1)}
                >
                  <ArrowDown aria-hidden className="size-4" />
                </button>
                <button
                  type="button"
                  className="btn btn-ghost min-h-9 px-2"
                  aria-label={`Take ${s.party} off the run`}
                  onClick={() => setStops((xs) => xs.filter((_, j) => j !== i))}
                >
                  <Trash2 aria-hidden className="size-4" />
                </button>
              </li>
            ))}
          </ol>
          {stops.length === 0 && (
            <p className="text-sm text-ink-subtle">No stops left: cancel the run instead.</p>
          )}
          <div className="flex flex-wrap gap-2">
            <button
              type="submit"
              className="btn btn-primary"
              disabled={replace.isPending || stops.length === 0}
            >
              {replace.isPending ? "Saving…" : "Save run"}
            </button>
            <button type="button" className="btn btn-outline" onClick={() => setEditing(false)}>
              Keep as it was
            </button>
          </div>
          {replace.error && <ErrorNotice error={replace.error} friendly={WAREHOUSE_ERROR} />}
        </form>
      )}
      {cancelling && (
        <form
          aria-label="Cancel the run"
          className="flex flex-col gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            cancel.mutate(
              { expected_version: r.version, reason: reason.trim(), key: cancelKey.key() },
              renewOn(cancelKey),
            );
          }}
        >
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Why is the run not going out?
            <input
              className={input}
              value={reason}
              maxLength={500}
              onChange={(e) => setReason(e.target.value)}
            />
          </label>
          <p className="text-sm text-ink-subtle">
            Its orders stay packed and can go on another run.
          </p>
          <div className="flex flex-wrap gap-2">
            <button
              type="submit"
              className="btn btn-danger-outline"
              disabled={cancel.isPending || !reason.trim()}
            >
              {cancel.isPending ? "Cancelling…" : "Cancel the run"}
            </button>
            <button type="button" className="btn btn-outline" onClick={() => setCancelling(false)}>
              Keep the run
            </button>
          </div>
          {cancel.error && <ErrorNotice error={cancel.error} friendly={WAREHOUSE_ERROR} />}
        </form>
      )}
    </section>
  );
}

function Stop({ run, stop: s, may }: { run: DeliveryRun; stop: RunStop; may: boolean }) {
  const [open, setOpen] = useState(false);
  const scan = useStopScan(run.id);
  const download = useDownloadScan(run.id);
  const [fileError, setFileError] = useState<string | null>(null);
  const label =
    s.order_number != null ? orderReference(s.order_number) : `TR-${s.transfer_number ?? ""}`;
  const canRecord = may && run.status === "dispatched" && s.status === "pending";
  const recorded = s.status !== "pending";
  return (
    <li data-testid="stop" className="glass flex flex-col gap-3 px-5 py-4 sm:px-6">
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <p className="font-semibold">
            {s.stop_no}. {s.party}
          </p>
          <p className="text-sm text-ink-subtle">
            {s.order_id ? (
              <Link to="/sales/orders/$orderId" params={{ orderId: s.order_id }} className="link">
                {label}
              </Link>
            ) : (
              label
            )}
            {[s.delivery_address, s.delivery_town].filter(Boolean).length > 0 &&
              ` · ${[s.delivery_address, s.delivery_town].filter(Boolean).join(", ")}`}
          </p>
          {recorded && (
            <p className="mt-1 text-sm" data-testid="stop-outcome">
              {s.status === "failed"
                ? `${s.failure_reason ? FAILURE_REASON_LABEL[s.failure_reason] : "Not delivered"}${s.reason ? `: ${s.reason}` : ""}`
                : `Received by ${s.received_by ?? "—"}${s.delivered_on ? ` on ${formatDate(s.delivered_on)}` : ""}${s.reason ? ` · ${s.reason}` : ""}`}
              {s.recorded_by_name && ` · recorded by ${s.recorded_by_name}`}
            </p>
          )}
        </div>
        <span className={clsx("chip px-2.5 py-0.5 text-xs", STOP_STATUS_TONE[s.status])}>
          {STOP_STATUS_LABEL[s.status]}
        </span>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        {s.order_id && (
          <Link
            to="/warehouse/orders/$orderId/delivery-note"
            params={{ orderId: s.order_id }}
            className="btn btn-ghost min-h-9 px-3 text-sm"
          >
            Delivery note
          </Link>
        )}
        {canRecord && !open && (
          <button
            type="button"
            className="btn btn-outline min-h-9 px-3 text-sm"
            onClick={() => setOpen(true)}
          >
            Record outcome
          </button>
        )}
        {may && recorded && (
          <label className="btn btn-ghost min-h-9 cursor-pointer px-3 text-sm">
            <Upload aria-hidden className="size-4" />
            {scan.isPending
              ? "Uploading…"
              : s.has_scan
                ? "Replace the signed note"
                : "Keep the signed note"}
            <input
              type="file"
              accept="application/pdf,image/jpeg"
              className="sr-only"
              aria-label={`Signed note for stop ${s.stop_no}`}
              onChange={(e) => {
                const file = e.target.files?.[0];
                e.target.value = "";
                if (!file) return;
                if (file.size > 5 * 1024 * 1024) return setFileError("The file is over 5 MB.");
                setFileError(null);
                scan.mutate({ stopNo: s.stop_no, file });
              }}
            />
          </label>
        )}
        {s.has_scan && (
          <button
            type="button"
            className="btn btn-ghost min-h-9 px-3 text-sm"
            onClick={() =>
              download.mutate({
                stopNo: s.stop_no,
                name: `${runReference(run.number)}-stop-${s.stop_no}`,
              })
            }
          >
            <Download aria-hidden className="size-4" /> Signed note
          </button>
        )}
      </div>
      {fileError && <p className="text-sm text-danger">{fileError}</p>}
      {scan.error && <ErrorNotice error={scan.error} friendly={WAREHOUSE_ERROR} />}
      {download.error && <ErrorNotice error={download.error} friendly={WAREHOUSE_ERROR} />}
      {recorded && s.lines.length > 0 && <StopLines stop={s} />}
      {open && canRecord && <OutcomeForm run={run} stop={s} onDone={() => setOpen(false)} />}
    </li>
  );
}

function StopLines({ stop: s }: { stop: RunStop }) {
  return (
    <table className="w-full text-sm">
      <thead className="text-left text-xs text-ink-subtle">
        <tr>
          <th className="py-1 pr-3">Line</th>
          <th className="py-1 pr-3 text-right">Delivered</th>
          <th className="py-1 pr-3 text-right">Refused</th>
          <th className="py-1 pr-3 text-right">Damaged</th>
          <th className="py-1 text-right">Back to staging</th>
        </tr>
      </thead>
      <tbody className="tabular-nums">
        {s.lines.map((l) => (
          <tr key={l.line_no}>
            <td className="py-1 pr-3">{l.line_no}</td>
            <td className="py-1 pr-3 text-right">{l.delivered}</td>
            <td className="py-1 pr-3 text-right">{l.refused}</td>
            <td className="py-1 pr-3 text-right">{l.damaged}</td>
            <td className="py-1 text-right">{l.returned}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

const COUNT_LABEL = { delivered: "Delivered", refused: "Refused", damaged: "Damaged" } as const;

type Counts = Record<number, { delivered: string; refused: string; damaged: string }>;

function OutcomeForm({
  run,
  stop: s,
  onDone,
}: {
  run: DeliveryRun;
  stop: RunStop;
  onDone: () => void;
}) {
  const outcome = useStopOutcome(run.id);
  const idem = useIdempotencyKey();
  const order = useWarehouseOrder(s.order_id ?? "");
  const [status, setStatus] = useState<Exclude<StopStatus, "pending">>("delivered");
  const [receivedBy, setReceivedBy] = useState("");
  const [on, setOn] = useState(run.run_date);
  const [failure, setFailure] = useState<FailureReason>("closed");
  const [reason, setReason] = useState("");
  const [counts, setCounts] = useState<Counts>({});
  const [missing, setMissing] = useState<string | null>(null);
  const [method, setMethod] = useState<"cash" | "mpesa">("cash");
  const [collected, setCollected] = useState("");
  const [code, setCode] = useState("");
  const onTheRoad = (order.data?.lines ?? []).filter((l) => l.in_transit > 0);

  const submit = () => {
    if (status !== "failed" && !receivedBy.trim()) return setMissing("Say who signed for it.");
    if (
      (status === "partly_delivered" || (status === "failed" && failure === "other")) &&
      !reason.trim()
    )
      return setMissing("Say why.");
    const n = (v: string | undefined) => Math.max(0, Math.trunc(Number(v) || 0));
    const lines =
      status === "partly_delivered"
        ? onTheRoad.map((l) => ({
            line_no: l.line_no,
            delivered: n(counts[l.line_no]?.delivered),
            refused: n(counts[l.line_no]?.refused),
            damaged: n(counts[l.line_no]?.damaged),
          }))
        : undefined;
    if (
      lines?.some((l, i) => l.delivered + l.refused + l.damaged > (onTheRoad[i]?.in_transit ?? 0))
    )
      return setMissing("A line adds up to more than went out.");
    if (status !== "failed" && collected.trim() && method === "mpesa" && !code.trim())
      return setMissing("Type the M-Pesa code the customer showed.");
    setMissing(null);
    outcome.mutate(
      {
        stopNo: s.stop_no,
        key: idem.key(),
        body: {
          expected_version: run.version,
          status,
          received_by: status === "failed" ? null : receivedBy.trim(),
          delivered_on: status === "failed" ? null : on,
          failure_reason: status === "failed" ? failure : null,
          reason: reason.trim() || null,
          ...(lines ? { lines } : {}),
          collected:
            status !== "failed" && collected.trim()
              ? {
                  method,
                  amount: collected.trim(),
                  code: method === "mpesa" ? code.trim() : null,
                }
              : null,
        },
      },
      {
        onSuccess: () => {
          idem.renew();
          onDone();
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) idem.renew();
        },
      },
    );
  };

  return (
    <form
      aria-label={`Outcome of stop ${s.stop_no}`}
      className="flex flex-col gap-3 rounded-card border border-line bg-white/70 px-4 py-4"
      onSubmit={(e) => {
        e.preventDefault();
        submit();
      }}
    >
      <fieldset className="flex flex-wrap gap-4">
        <legend className="mb-1 text-sm font-semibold">What happened</legend>
        {(["delivered", "partly_delivered", "failed"] as const).map((v) => (
          <label key={v} className="flex items-center gap-2">
            <input
              type="radio"
              name={`status-${s.stop_no}`}
              checked={status === v}
              onChange={() => setStatus(v)}
            />
            {STOP_STATUS_LABEL[v]}
          </label>
        ))}
      </fieldset>
      {status !== "failed" ? (
        <div className="grid gap-3 sm:grid-cols-2">
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Received by
            <input
              className={input}
              value={receivedBy}
              onChange={(e) => setReceivedBy(e.target.value)}
            />
          </label>
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Delivered on
            <input
              type="date"
              className={input}
              value={on}
              onChange={(e) => setOn(e.target.value)}
            />
          </label>
        </div>
      ) : (
        <label className="flex flex-col gap-1 text-sm font-semibold">
          Why not delivered
          <select
            className={input}
            value={failure}
            onChange={(e) => setFailure(e.target.value as FailureReason)}
          >
            {FAILURE_REASONS.map((f) => (
              <option key={f} value={f}>
                {FAILURE_REASON_LABEL[f]}
              </option>
            ))}
          </select>
        </label>
      )}
      {status !== "failed" && (
        <fieldset className="grid gap-3 sm:grid-cols-3">
          <legend className="mb-1 text-sm font-semibold">
            Collected by the driver (leave empty if nothing)
          </legend>
          <div className="flex items-center gap-4">
            {(["cash", "mpesa"] as const).map((m) => (
              <label key={m} className="flex items-center gap-2">
                <input
                  type="radio"
                  name={`method-${s.stop_no}`}
                  checked={method === m}
                  onChange={() => setMethod(m)}
                />
                {m === "cash" ? "Cash" : "M-Pesa"}
              </label>
            ))}
          </div>
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Amount collected (KES)
            <input
              className={input}
              inputMode="decimal"
              value={collected}
              onChange={(e) => setCollected(e.target.value)}
            />
          </label>
          {method === "mpesa" && (
            <label className="flex flex-col gap-1 text-sm font-semibold">
              M-Pesa code
              <input className={input} value={code} onChange={(e) => setCode(e.target.value)} />
            </label>
          )}
        </fieldset>
      )}
      {status === "partly_delivered" && (
        <div className="flex flex-col gap-2">
          <p className="text-sm">
            Per line: what the customer kept, refused and found damaged. The rest comes back to
            staging.
          </p>
          {order.isPending ? (
            <Loading />
          ) : (
            onTheRoad.map((l) => (
              <div
                key={l.line_no}
                data-testid="outcome-line"
                className="grid grid-cols-[minmax(0,1fr)] gap-2 sm:grid-cols-[minmax(0,2fr)_repeat(3,minmax(0,1fr))]"
              >
                <span className="self-center text-sm">
                  {l.line_no}. {l.sku_label} · {l.in_transit} {l.unit_code} went out
                </span>
                {(["delivered", "refused", "damaged"] as const).map((k) => (
                  <input
                    key={k}
                    type="number"
                    min={0}
                    max={l.in_transit}
                    className={input}
                    aria-label={`${COUNT_LABEL[k]} on line ${l.line_no}`}
                    placeholder={k}
                    value={counts[l.line_no]?.[k] ?? ""}
                    onChange={(e) =>
                      setCounts((c) => ({
                        ...c,
                        [l.line_no]: {
                          delivered: "",
                          refused: "",
                          damaged: "",
                          ...c[l.line_no],
                          [k]: e.target.value,
                        },
                      }))
                    }
                  />
                ))}
              </div>
            ))
          )}
        </div>
      )}
      <label className="flex flex-col gap-1 text-sm font-semibold">
        {status === "delivered" ? "Note (optional)" : "Reason"}
        <input className={input} value={reason} onChange={(e) => setReason(e.target.value)} />
      </label>
      {missing && <p className="text-sm text-danger">{missing}</p>}
      {outcome.error && <ErrorNotice error={outcome.error} friendly={WAREHOUSE_ERROR} />}
      <div className="flex flex-wrap gap-2">
        <button type="submit" className="btn btn-primary" disabled={outcome.isPending}>
          {outcome.isPending ? "Saving…" : "Save the outcome"}
        </button>
        <button type="button" className="btn btn-ghost" onClick={onDone}>
          Cancel
        </button>
      </div>
    </form>
  );
}
