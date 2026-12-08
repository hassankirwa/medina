//! Small telesales pieces: the direction arrow, the outcome chip and the callback status chip.

import clsx from "clsx";
import { PhoneIncoming, PhoneOutgoing } from "lucide-react";
import type { CallDirection, CallOutcome, CallbackStatus } from "./api";
import { DIRECTION_LABEL, OUTCOME_LABEL } from "./telesales";

export function CallDirectionIcon({ direction }: { direction: CallDirection }) {
  const Icon = direction === "inbound" ? PhoneIncoming : PhoneOutgoing;
  return (
    <span className="inline-flex items-center gap-1 text-sm text-ink-subtle">
      <Icon aria-hidden className="size-4" />
      <span className="sr-only">{direction === "inbound" ? "Incoming" : "Outgoing"}</span>
    </span>
  );
}

export function DirectionLabel({ direction }: { direction: CallDirection }) {
  return (
    <span className="inline-flex items-center gap-1.5">
      <CallDirectionIcon direction={direction} />
      {DIRECTION_LABEL[direction]}
    </span>
  );
}

const OUTCOME_TONE: Partial<Record<CallOutcome, string>> = {
  order_taken: "bg-success-50 text-success",
  callback_scheduled: "bg-brand-50 text-brand-700",
  no_answer: "bg-warning-50 text-warning",
  complaint: "bg-danger-50 text-danger",
};

export function OutcomeLabel({ outcome }: { outcome: CallOutcome }) {
  return (
    <span
      className={clsx(
        "chip shrink-0 px-2.5 py-0.5 text-xs",
        OUTCOME_TONE[outcome] ?? "bg-line/60 text-ink-muted",
      )}
    >
      {OUTCOME_LABEL[outcome]}
    </span>
  );
}

const CALLBACK_LABEL: Record<CallbackStatus, string> = {
  open: "Open",
  in_progress: "In progress",
  completed: "Completed",
  cancelled: "Cancelled",
};

export function CallbackStatusPill({ status }: { status: CallbackStatus }) {
  return (
    <span
      className={clsx(
        "chip shrink-0 px-2.5 py-0.5 text-xs",
        status === "completed"
          ? "bg-success-50 text-success"
          : status === "cancelled"
            ? "bg-line/60 text-ink-muted"
            : "bg-brand-50 text-brand-700",
      )}
    >
      {CALLBACK_LABEL[status]}
    </span>
  );
}
