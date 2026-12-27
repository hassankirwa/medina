//! One refill task (warehouse plan Phase 5, 11.5). Open: the released stock it can come from,
//! earliest expiry first; take from the earliest lot, or say why not. When the bins are in
//! different halls the refill goes into the goods lift first, then from the lift to the bin.

import clsx from "clsx";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { TextField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import {
  PUT_AWAY_ERROR,
  TASK_STATUS,
  TASK_TONE,
  putAwayAccess,
  useTaskAction,
  useWarehouseTask,
  type RefillSource,
  type WarehouseTask,
} from "./putAwayApi";
import { beep } from "./scanApi";
import { WarehouseShell } from "./shells";

export function TaskPage({ id }: { id: string }) {
  const access = putAwayAccess(useCurrentMe());
  const task = useWarehouseTask(id);
  return (
    <WarehouseShell
      tab="tasks"
      crumbs={[{ label: "Tasks", to: "/warehouse/tasks" }, { label: "Refill" }]}
      allow={access.sites.length > 0}
    >
      {task.isPending && <Loading />}
      {task.error && <ErrorNotice error={task.error} friendly={PUT_AWAY_ERROR} />}
      {task.data && <TaskBody t={task.data} />}
    </WarehouseShell>
  );
}

function TaskBody({ t }: { t: WarehouseTask }) {
  const action = useTaskAction(t.id);
  const idem = useIdempotencyKey();
  const [cancelOpen, setCancelOpen] = useState(false);

  const place = () =>
    action.mutate(
      { action: "place", body: { expected_version: t.version }, idem: idem.key() },
      {
        onSuccess: () => {
          beep(true);
          idem.renew();
        },
        onError: () => beep(false),
      },
    );

  return (
    <div className="flex flex-col gap-5">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h1 className="text-2xl font-bold">
            Refill <span className="font-mono">{t.to_code}</span>
          </h1>
          <p className="text-ink-muted">
            {t.product_name} · {t.quantity} {t.base_unit} to fill the bin · raised by{" "}
            {t.created_by_name ?? "Medina"}
          </p>
        </div>
        <span
          data-testid="task-status"
          className={clsx("chip px-3 py-1 text-sm", TASK_TONE[t.status])}
        >
          {TASK_STATUS[t.status] ?? t.status}
        </span>
      </header>

      {t.status === "open" && (
        <TakeForm t={t} action={action} onCancel={() => setCancelOpen(true)} />
      )}

      {t.status === "in_lift" && (
        <section aria-label="In the lift" className="glass flex flex-col gap-3 p-4 sm:p-5">
          <p>
            {t.moved_quantity} {t.base_unit} of lot{" "}
            <span className="font-mono">{t.lot_number}</span> are in the lift{" "}
            <span className="font-mono">{t.lift_code}</span>.
          </p>
          <button
            type="button"
            className="btn btn-primary min-h-14 text-lg"
            onClick={place}
            disabled={action.isPending}
          >
            {action.isPending ? <Spinner className="size-5" /> : `Take from lift to ${t.to_code}`}
          </button>
          <ErrorNotice error={action.error} friendly={PUT_AWAY_ERROR} />
        </section>
      )}

      {(t.status === "done" || t.status === "cancelled") && <Outcome t={t} />}

      <CancelDialog t={t} open={cancelOpen} onOpenChange={setCancelOpen} />
    </div>
  );
}

function TakeForm({
  t,
  action,
  onCancel,
}: {
  t: WarehouseTask;
  action: ReturnType<typeof useTaskAction>;
  onCancel: () => void;
}) {
  const idem = useIdempotencyKey();
  const [chosen, setChosen] = useState<RefillSource | null>(t.sources[0] ?? null);
  const cap = (s: RefillSource | null) => String(Math.min(t.quantity, s?.quantity ?? t.quantity));
  const [quantity, setQuantity] = useState(cap(t.sources[0] ?? null));
  const [reason, setReason] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const earliest = t.sources[0];
  const later = !!chosen && !!earliest && chosen.expires_on > earliest.expires_on;
  const lotOrder = action.error?.code === "LOT_ORDER";

  const take = () => {
    setProblem(null);
    if (!chosen) {
      setProblem("Choose where to take it from.");
      return;
    }
    const q = Number(quantity);
    if (!Number.isInteger(q) || q < 1 || q > chosen.quantity) {
      setProblem(`How many: a whole number from 1 to ${chosen.quantity}.`);
      return;
    }
    action.mutate(
      {
        action: "take",
        body: {
          expected_version: t.version,
          from_location_id: chosen.location_id,
          batch_id: chosen.batch_id,
          quantity: q,
          lot_reason: reason.trim() || null,
        },
        idem: idem.key(),
      },
      {
        onSuccess: () => {
          beep(true);
          idem.renew();
        },
        onError: () => {
          beep(false);
          idem.renew();
        },
      },
    );
  };

  return (
    <section aria-label="Take the refill" className="glass flex flex-col gap-4 p-4 sm:p-5">
      <h2 className="text-lg font-bold">Take it from</h2>
      {t.sources.length === 0 && (
        <p className="text-ink-muted">No released stock of this product is waiting anywhere.</p>
      )}
      <ul aria-label="Where to take it from" className="flex flex-col gap-2">
        {t.sources.map((s, i) => {
          const on = chosen?.location_id === s.location_id && chosen.batch_id === s.batch_id;
          return (
            <li key={`${s.location_id}:${s.batch_id}`}>
              <button
                type="button"
                aria-pressed={on}
                onClick={() => {
                  setChosen(s);
                  setQuantity(cap(s));
                  action.reset();
                }}
                className={clsx(
                  "flex min-h-14 w-full flex-wrap items-center justify-between gap-2 rounded-control border-2 px-4 py-2 text-left",
                  on ? "border-brand-500 bg-brand-50" : "border-line bg-white",
                  i === 0 && !on && "border-success",
                )}
              >
                <span>
                  <span className="font-mono font-bold">{s.location_code}</span> · lot{" "}
                  <span className="font-mono">{s.lot_number}</span>
                  {i === 0 && (
                    <span className="chip ml-2 bg-success-50 px-2 py-0.5 text-xs text-success">
                      Earliest expiry
                    </span>
                  )}
                </span>
                <span className="text-sm text-ink-muted">
                  expires {formatDate(s.expires_on)} · {s.quantity} {t.base_unit}
                </span>
              </button>
            </li>
          );
        })}
      </ul>
      {chosen && (
        <TextField
          label={`How many (${t.base_unit})`}
          value={quantity}
          onChange={setQuantity}
          inputMode="numeric"
          hint={`Up to ${chosen.quantity} here`}
        />
      )}
      {(later || lotOrder) && (
        <TextField
          label="Why not the earliest lot?"
          value={reason}
          onChange={setReason}
          required
          placeholder="For example: the earliest lot is blocked behind a pallet"
        />
      )}
      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          className="btn btn-primary min-h-14 flex-1 text-lg"
          onClick={take}
          disabled={action.isPending || !chosen}
        >
          {action.isPending ? <Spinner className="size-5" /> : "Take"}
        </button>
        <button type="button" className="btn btn-secondary min-h-14" onClick={onCancel}>
          Cancel task
        </button>
      </div>
      <div aria-live="assertive">
        {problem && <p className="text-danger">{problem}</p>}
        <ErrorNotice error={action.error} friendly={PUT_AWAY_ERROR} />
      </div>
    </section>
  );
}

function Outcome({ t }: { t: WarehouseTask }) {
  const done = t.status === "done";
  return (
    <section
      role="status"
      className={clsx(
        "rounded-card border-2 p-4",
        done ? "border-success bg-success-50" : "border-line bg-surface",
      )}
    >
      <p className={clsx("text-xl font-bold", done ? "text-success" : "text-ink")}>
        {done ? `Refilled ${t.to_code}` : "Cancelled"}
      </p>
      {done && (
        <p className="mt-1">
          {t.moved_quantity} {t.base_unit} of lot <span className="font-mono">{t.lot_number}</span>{" "}
          from <span className="font-mono">{t.from_code}</span>
        </p>
      )}
      {t.lot_reason && <p className="text-sm">Not the earliest lot: {t.lot_reason}</p>}
      {t.cancel_reason && <p className="mt-1">Why: {t.cancel_reason}</p>}
      {t.done_by_name && (
        <p className="text-sm text-ink-muted">
          By {t.done_by_name}
          {t.done_at ? ` · ${formatDate(t.done_at)}` : ""}
        </p>
      )}
    </section>
  );
}

function CancelDialog({
  t,
  open,
  onOpenChange,
}: {
  t: WarehouseTask;
  open: boolean;
  onOpenChange: (o: boolean) => void;
}) {
  const action = useTaskAction(t.id);
  const idem = useIdempotencyKey();
  const [reason, setReason] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const save = () => {
    if (!reason.trim()) {
      setProblem("Say why the task is cancelled.");
      return;
    }
    action.mutate(
      {
        action: "cancel",
        body: { expected_version: t.version, reason: reason.trim() },
        idem: idem.key(),
      },
      {
        onSuccess: () => {
          idem.renew();
          onOpenChange(false);
        },
        onError: () => idem.renew(),
      },
    );
  };
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="Cancel this refill">
      <div className="flex flex-col gap-4">
        <TextField
          label="Why cancel?"
          value={reason}
          onChange={setReason}
          error={problem ?? undefined}
        />
        <ErrorNotice error={action.error} friendly={PUT_AWAY_ERROR} />
        <button
          type="button"
          className="btn btn-primary min-h-12"
          onClick={save}
          disabled={action.isPending}
        >
          Cancel the task
        </button>
      </div>
    </Dialog>
  );
}
