//! Callback dialogs (design T3): schedule, reschedule, complete (with what came of it and,
//! when needed, the next callback) and cancel. One Idempotency-Key per intent; a stale version
//! says so.

import { useState } from "react";
import { CustomerPicker } from "../customers/CustomerPicker";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CheckboxField, Field, inputClass, TextField } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import {
  useCancelCallback,
  useChangeCallback,
  useCompleteCallback,
  useCreateCallback,
  type Callback,
} from "./api";
import {
  CALL_ERROR,
  checkCallback,
  defaultCallback,
  dueAt,
  type CallbackErrors,
  type CallbackForm,
} from "./telesales";

function localParts(iso: string): { date: string; time: string } {
  const d = new Date(iso);
  const two = (n: number) => String(n).padStart(2, "0");
  return {
    date: `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`,
    time: `${two(d.getHours())}:${two(d.getMinutes())}`,
  };
}

function WhenFields({
  form,
  errors,
  onChange,
  prefix = "",
}: {
  form: CallbackForm;
  errors: CallbackErrors;
  onChange: (patch: Partial<CallbackForm>) => void;
  prefix?: string;
}) {
  return (
    <>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label={`${prefix}Date`} error={errors.date}>
          {(p) => (
            <input
              {...p}
              type="date"
              className={inputClass}
              value={form.date}
              onChange={(e) => onChange({ date: e.target.value })}
            />
          )}
        </Field>
        <Field label={`${prefix}Time`}>
          {(p) => (
            <input
              {...p}
              type="time"
              className={inputClass}
              value={form.time}
              onChange={(e) => onChange({ time: e.target.value })}
            />
          )}
        </Field>
      </div>
      <TextField
        label={`${prefix}Reason`}
        value={form.reason}
        error={errors.reason}
        placeholder="Backorder update, price list, order status…"
        onChange={(v) => onChange({ reason: v })}
      />
    </>
  );
}

export function ScheduleCallbackDialog({
  open,
  onOpenChange,
  customer,
  siteId,
  callId,
  purpose,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Left out on the call desk: the agent finds the customer in the dialog. */
  customer?: { id: string; name: string };
  siteId: string;
  callId?: string;
  /** A collections callback (finance phase 8.8); sales when left out. */
  purpose?: "sales" | "collections";
}) {
  const [form, setForm] = useState<CallbackForm>({
    ...defaultCallback(),
    reason: "",
    assignee_id: "",
  });
  const [errors, setErrors] = useState<CallbackErrors>({});
  const [chosen, setChosen] = useState<{ id: string; name: string } | null>(null);
  const [customerError, setCustomerError] = useState<string>();
  const who = customer ?? chosen;
  const create = useCreateCallback();
  const idem = useIdempotencyKey();
  const submit = () => {
    const found = checkCallback(form);
    setErrors(found);
    setCustomerError(who ? undefined : "Choose the customer.");
    if (Object.keys(found).length || !who) return;
    create.mutate(
      {
        key: idem.key(),
        body: {
          site_id: siteId,
          customer_id: who.id,
          due_at: dueAt(form.date, form.time) ?? "",
          reason: form.reason.trim(),
          ...(callId ? { call_id: callId } : {}),
          ...(purpose ? { purpose } : {}),
        },
      },
      {
        onSuccess: () => {
          idem.renew();
          onOpenChange(false);
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) idem.renew();
        },
      },
    );
  };
  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title="Schedule callback"
      description={`${who?.name ?? "A customer"} · assigned to you`}
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
        noValidate
      >
        {!customer && (
          <CustomerPicker
            value={null}
            error={customerError}
            onChange={(c) => {
              setChosen(c ? { id: c.id, name: c.name } : null);
              if (c) setCustomerError(undefined);
            }}
          />
        )}
        {!customer && chosen && (
          <p className="text-sm">
            Customer: <span className="font-semibold text-ink">{chosen.name}</span>
          </p>
        )}
        <WhenFields
          form={form}
          errors={errors}
          onChange={(p) => setForm((f) => ({ ...f, ...p }))}
        />
        <ErrorNotice error={create.error} friendly={CALL_ERROR} />
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-outline" onClick={() => onOpenChange(false)}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={create.isPending}>
            Schedule
          </button>
        </div>
      </form>
    </Dialog>
  );
}

export function RescheduleCallbackDialog({
  callback: cb,
  onClose,
}: {
  callback: Callback;
  onClose: () => void;
}) {
  const [form, setForm] = useState<CallbackForm>({
    ...localParts(cb.due_at),
    reason: cb.reason,
    assignee_id: cb.assignee_id,
  });
  const [errors, setErrors] = useState<CallbackErrors>({});
  const change = useChangeCallback(cb.id);
  const idem = useIdempotencyKey();
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Reschedule callback"
      description={cb.customer_name}
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          const found = checkCallback(form);
          setErrors(found);
          if (Object.keys(found).length) return;
          change.mutate(
            {
              key: idem.key(),
              body: {
                expected_version: cb.version,
                due_at: dueAt(form.date, form.time) ?? "",
                reason: form.reason.trim(),
              },
            },
            { onSuccess: onClose, onError: () => idem.renew() },
          );
        }}
        noValidate
      >
        <WhenFields
          form={form}
          errors={errors}
          onChange={(p) => setForm((f) => ({ ...f, ...p }))}
        />
        <ErrorNotice error={change.error} friendly={CALL_ERROR} />
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={change.isPending}>
            Save
          </button>
        </div>
      </form>
    </Dialog>
  );
}

const QUICK_OUTCOMES = ["Order taken", "Callback needed", "No answer", "Enquiry only"];

export function CompleteCallbackDialog({
  callback: cb,
  callId,
  onClose,
}: {
  callback: Callback;
  callId?: string;
  onClose: () => void;
}) {
  const [outcome, setOutcome] = useState("");
  const [outcomeError, setOutcomeError] = useState<string>();
  const [scheduleNext, setScheduleNext] = useState(false);
  const [next, setNext] = useState<CallbackForm>({
    ...defaultCallback(),
    reason: cb.reason,
    assignee_id: "",
  });
  const [nextErrors, setNextErrors] = useState<CallbackErrors>({});
  const complete = useCompleteCallback(cb.id);
  const idem = useIdempotencyKey();
  const submit = () => {
    const missing = outcome.trim() ? undefined : "Say what came of the callback.";
    const found = scheduleNext ? checkCallback(next) : {};
    setOutcomeError(missing);
    setNextErrors(found);
    if (missing || Object.keys(found).length) return;
    complete.mutate(
      {
        key: idem.key(),
        body: {
          expected_version: cb.version,
          outcome: outcome.trim(),
          ...(callId ? { call_id: callId } : {}),
          ...(scheduleNext
            ? {
                next: {
                  due_at: dueAt(next.date, next.time) ?? "",
                  reason: next.reason.trim(),
                },
              }
            : {}),
        },
      },
      { onSuccess: onClose, onError: () => idem.renew() },
    );
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Complete callback"
      description={`${cb.reason} · ${cb.customer_name}`}
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
        noValidate
      >
        <fieldset className="flex flex-wrap gap-2">
          <legend className="mb-1.5 text-sm font-semibold text-ink">Outcome</legend>
          {QUICK_OUTCOMES.map((o) => (
            <button
              key={o}
              type="button"
              aria-pressed={outcome === o}
              className={outcome === o ? "btn btn-primary px-3" : "btn btn-outline px-3"}
              onClick={() => {
                setOutcome(o);
                if (o === "Callback needed") setScheduleNext(true);
              }}
            >
              {o}
            </button>
          ))}
        </fieldset>
        <TextField
          label="Notes"
          value={outcome}
          error={outcomeError}
          placeholder="What the customer said"
          onChange={setOutcome}
        />
        <CheckboxField
          label="Schedule next callback"
          checked={scheduleNext}
          onChange={setScheduleNext}
        />
        {scheduleNext && (
          <WhenFields
            form={next}
            errors={nextErrors}
            prefix="Next "
            onChange={(p) => setNext((f) => ({ ...f, ...p }))}
          />
        )}
        <ErrorNotice error={complete.error} friendly={CALL_ERROR} />
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={complete.isPending}>
            Save outcome
          </button>
        </div>
      </form>
    </Dialog>
  );
}

export function CancelCallbackDialog({
  callback: cb,
  onClose,
}: {
  callback: Callback;
  onClose: () => void;
}) {
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string>();
  const cancel = useCancelCallback(cb.id);
  const idem = useIdempotencyKey();
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Cancel callback"
      description={`${cb.reason} · ${cb.customer_name}`}
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (!reason.trim()) return setError("Say why it is cancelled.");
          setError(undefined);
          cancel.mutate(
            { key: idem.key(), body: { expected_version: cb.version, reason: reason.trim() } },
            { onSuccess: onClose, onError: () => idem.renew() },
          );
        }}
        noValidate
      >
        <TextField label="Reason" value={reason} error={error} onChange={setReason} />
        <ErrorNotice error={cancel.error} friendly={CALL_ERROR} />
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Keep it
          </button>
          <button type="submit" className="btn btn-danger-outline" disabled={cancel.isPending}>
            Cancel callback
          </button>
        </div>
      </form>
    </Dialog>
  );
}
