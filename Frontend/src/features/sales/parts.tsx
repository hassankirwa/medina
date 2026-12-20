//! Small pieces the order screens share: the status pill, the channel with its icon, the
//! stale-edit notice (design ST) and the dialog that asks why before cancelling.

import clsx from "clsx";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Globe, Mail, MessageCircle, Phone, Store, type LucideIcon } from "lucide-react";
import type { ApiError } from "../../api/client";
import type { OrderChannel, OrderStatus } from "./api";
import { CHANNEL_LABEL, ORDER_ERROR, STATUS_LABEL, STATUS_TONE } from "./orders";

export function OrderStatusPill({
  status,
  hold,
  payment,
}: {
  status: OrderStatus;
  hold?: boolean;
  /** Held only until finance confirms a pay-first customer has paid (orders `awaitingPayment`). */
  payment?: boolean;
}) {
  return (
    <span className={clsx("chip shrink-0 px-2.5 py-0.5 text-xs", STATUS_TONE[status])}>
      {payment ? "Awaiting payment" : STATUS_LABEL[status]}
      {hold ? " · hold ran out" : ""}
    </span>
  );
}

const CHANNEL_ICON: Record<OrderChannel, LucideIcon> = {
  phone: Phone,
  whatsapp: MessageCircle,
  email: Mail,
  walk_in: Store,
  other: Globe,
};

export function ChannelLabel({ channel }: { channel: OrderChannel }) {
  const Icon = CHANNEL_ICON[channel];
  return (
    <span className="inline-flex items-center gap-1.5 whitespace-nowrap">
      <Icon aria-hidden className="size-4 text-brand-600" /> {CHANNEL_LABEL[channel]}
    </span>
  );
}

const CHANNEL_TONE: Record<OrderChannel, string> = {
  phone: "bg-brand-50 text-brand-700",
  whatsapp: "bg-success-50 text-success",
  email: "bg-info-50 text-brand-700",
  walk_in: "bg-warning-50 text-warning",
  other: "bg-line/60 text-ink-muted",
};

/** The channel as a pill with its icon (unified designs: "WhatsApp · Manual entry"); `text`
 *  replaces the plain channel name; `large` is the detail header's outlined chip. */
export function ChannelChip({
  channel,
  text,
  large = false,
}: {
  channel: OrderChannel;
  text?: string;
  large?: boolean;
}) {
  const Icon = CHANNEL_ICON[channel];
  return (
    <span
      className={clsx(
        "chip shrink-0 whitespace-nowrap",
        large
          ? "border border-line bg-white px-3.5 py-1.5 text-sm text-ink"
          : clsx("px-2.5 py-0.5 text-xs", CHANNEL_TONE[channel]),
      )}
    >
      <Icon
        aria-hidden
        className={clsx(
          large ? "size-5" : "size-3.5",
          large && channel === "whatsapp" && "text-success",
          large && channel !== "whatsapp" && "text-brand-600",
        )}
      />{" "}
      {text ?? CHANNEL_LABEL[channel]}
    </span>
  );
}

export function ChannelIcon({ channel, className }: { channel: OrderChannel; className?: string }) {
  const Icon = CHANNEL_ICON[channel];
  return <Icon aria-hidden className={className ?? "size-4"} />;
}

/** Design ST "stale edit": someone changed the order first. */
export function OrderStaleNotice({ onReload, error }: { onReload: () => void; error?: ApiError }) {
  return (
    <div
      role="alert"
      className="flex flex-col gap-2 rounded-control bg-warning-50 px-4 py-3 text-sm text-warning sm:flex-row sm:items-center sm:justify-between"
    >
      <p className="font-semibold">
        Someone changed this order. Reload to see their changes.
        {error?.requestId && (
          <span className="block text-xs font-normal text-ink-subtle">
            request {error.requestId}
          </span>
        )}
      </p>
      <button type="button" className="btn btn-outline shrink-0" onClick={onReload}>
        Reload
      </button>
    </div>
  );
}

/** Asks for the reason before a cancel; the reason is kept on the order or line. */
export function ReasonDialog({
  title,
  description,
  action,
  pending,
  error,
  onSubmit,
  onClose,
}: {
  title: string;
  description: string;
  action: string;
  pending: boolean;
  error: ApiError | null;
  onSubmit: (reason: string) => void;
  onClose: () => void;
}) {
  const [reason, setReason] = useState("");
  const [missing, setMissing] = useState(false);
  const fieldError =
    (missing && "Say why.") || error?.fields.find((f) => f.field === "reason")?.message;
  return (
    <Dialog
      open
      onOpenChange={(open) => !open && onClose()}
      title={title}
      description={description}
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (!reason.trim()) return setMissing(true);
          setMissing(false);
          onSubmit(reason.trim());
        }}
      >
        <div className="flex flex-col gap-1.5">
          <label htmlFor="cancel-reason" className="text-sm font-semibold text-ink">
            Reason
          </label>
          <textarea
            id="cancel-reason"
            rows={3}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
            aria-invalid={fieldError ? true : undefined}
            aria-describedby={fieldError ? "cancel-reason-err" : undefined}
            className="w-full rounded-control border border-line bg-white px-3 py-2 text-ink outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200 aria-[invalid=true]:border-danger"
          />
          {fieldError && (
            <p id="cancel-reason-err" role="alert" className="text-sm text-danger">
              {fieldError}
            </p>
          )}
        </div>
        {error && !error.fields.length && <ErrorNotice error={error} friendly={ORDER_ERROR} />}
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Keep it
          </button>
          <button type="submit" className="btn btn-danger-outline" disabled={pending}>
            {pending ? "Cancelling…" : action}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
