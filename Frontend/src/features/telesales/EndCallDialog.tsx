//! Ending a call (designs T2, U2, U3): the outcome, notes and the order taken in it. A callback
//! call also completes its callback with the same outcome ("Callback completed when call outcome
//! is saved"). Used by the call page and by the call bar on order entry.

import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { useSalesOrders } from "../sales/api";
import { salesAccess, STATUS_LABEL } from "../sales/orders";
import {
  useCallbackRecord,
  useCompleteCallback,
  useEndCall,
  type CallOutcome,
  type CallRecord,
} from "./api";
import { CALL_ERROR, OUTCOME_LABEL, OUTCOMES } from "./telesales";

export function EndCallDialog({
  call: c,
  orderId,
  onClose,
  onEnded,
}: {
  call: CallRecord;
  /** The order on screen: offered first. */
  orderId?: string;
  onClose: () => void;
  onEnded?: (call: CallRecord) => void;
}) {
  const me = useCurrentMe();
  const sales = salesAccess(me);
  const orders = useSalesOrders({ customer_id: c.customer_id, mine: true, limit: 20 }, sales.read);
  // Orders this agent wrote for the customer since the call started, and the one on screen.
  const taken = (orders.data?.items ?? []).filter(
    (o) =>
      o.id === orderId ||
      new Date(o.created_at).getTime() >= new Date(c.started_at).getTime() - 60_000,
  );
  const [outcome, setOutcome] = useState<CallOutcome | "">(
    orderId || taken.length ? "order_taken" : "",
  );
  const [order, setOrder] = useState(orderId ?? "");
  const [notes, setNotes] = useState("");
  const [errors, setErrors] = useState<{ outcome?: string; order?: string }>({});
  const end = useEndCall(c.id);
  const callback = useCallbackRecord(c.callback_id);
  const openCallback =
    callback.data && (callback.data.status === "open" || callback.data.status === "in_progress")
      ? callback.data
      : null;
  const complete = useCompleteCallback(c.callback_id ?? "");
  const idem = useIdempotencyKey();
  const completeKey = useIdempotencyKey();
  const chosenOrder = order || (taken.length === 1 ? (taken[0]?.id ?? "") : "");
  const finish = (ended: CallRecord) => {
    onEnded?.(ended);
    onClose();
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="End call"
      description={`${c.reference} · ${c.customer_name}`}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          const found: typeof errors = {};
          if (!outcome) found.outcome = "Choose how the call ended.";
          if (outcome === "order_taken" && !chosenOrder) found.order = "Choose the order taken.";
          setErrors(found);
          if (Object.keys(found).length || !outcome) return;
          end.mutate(
            {
              key: idem.key(),
              body: {
                expected_version: c.version,
                outcome,
                ...(notes.trim() ? { notes: notes.trim() } : {}),
                ...(chosenOrder ? { order_id: chosenOrder } : {}),
              },
            },
            {
              onSuccess: (ended) => {
                if (!openCallback) return finish(ended);
                complete.mutate(
                  {
                    key: completeKey.key(),
                    body: {
                      expected_version: openCallback.version,
                      outcome: OUTCOME_LABEL[outcome],
                      call_id: c.id,
                    },
                  },
                  // The call is ended either way; the callback can be completed from its list.
                  { onSettled: () => finish(ended) },
                );
              },
              onError: () => idem.renew(),
            },
          );
        }}
      >
        <SelectField
          label="Outcome"
          value={outcome}
          error={errors.outcome}
          placeholder="Choose…"
          options={OUTCOMES.map((o) => ({ value: o, label: OUTCOME_LABEL[o] }))}
          onChange={(v) => setOutcome(v as CallOutcome)}
        />
        {sales.read && (
          <SelectField
            label={outcome === "order_taken" ? "Order taken" : "Linked order (optional)"}
            value={chosenOrder}
            error={errors.order}
            placeholder={taken.length ? "Choose…" : "No order written in this call"}
            options={taken.map((o) => ({
              value: o.id,
              label: `${o.reference} · ${STATUS_LABEL[o.status]}`,
            }))}
            onChange={setOrder}
          />
        )}
        <Field label="Notes (optional)">
          {(p) => (
            <textarea
              {...p}
              rows={3}
              className={inputClass}
              value={notes}
              onChange={(e) => setNotes(e.target.value)}
            />
          )}
        </Field>
        {openCallback && (
          <p className="rounded-control bg-brand-50 px-3 py-2 text-sm text-brand-700">
            The callback “{openCallback.reason}” is completed with this outcome.
          </p>
        )}
        <p className="text-sm text-ink-subtle">The duration is counted from the start to now.</p>
        <ErrorNotice error={end.error} friendly={CALL_ERROR} />
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back to the call
          </button>
          <button
            type="submit"
            className="btn btn-danger"
            disabled={end.isPending || complete.isPending}
          >
            End call
          </button>
        </div>
      </form>
    </Dialog>
  );
}
