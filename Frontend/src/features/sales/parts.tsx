//! Small pieces the order screens share: the status pill, the channel with its icon, the hold
//! time, and the stale-edit notice (design ST).

import clsx from "clsx";
import { Globe, Mail, MessageCircle, Phone, Store, type LucideIcon } from "lucide-react";
import type { ApiError } from "../../api/client";
import type { OrderChannel, OrderStatus } from "./api";
import { CHANNEL_LABEL, STATUS_LABEL, STATUS_TONE } from "./orders";

export function OrderStatusPill({ status, hold }: { status: OrderStatus; hold?: boolean }) {
  return (
    <span className={clsx("chip shrink-0 px-2.5 py-0.5 text-xs", STATUS_TONE[status])}>
      {STATUS_LABEL[status]}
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
