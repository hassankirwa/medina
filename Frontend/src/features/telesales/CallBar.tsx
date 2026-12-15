//! The green call bar on order entry (designs U2, U3): the direction, "Connected · contact", the
//! number, the running time, Mute and Hold (on screen only: calls are logged by hand, BD-15) and
//! End call, which asks for the outcome and links the order (EndCallDialog). `OpenCallBar`
//! shows the agent's call in progress with this customer on the review and order pages, so the
//! call can be ended once the order is confirmed.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Clock, Mic, MicOff, Pause, Phone, PhoneOff, PhoneOutgoing, Play } from "lucide-react";
import { useEffect, useState } from "react";
import { useCustomer } from "../customers/api";
import { useCurrentMe } from "../me/MeContext";
import { callClock, displayPhone, samePhone } from "../sales/orderEntry";
import { useDesk, type CallRecord } from "./api";
import { EndCallDialog } from "./EndCallDialog";
import { elapsed, telesalesAccess } from "./telesales";

function Timer({ since }: { since: string }) {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const t = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(t);
  }, []);
  return (
    <span className="tabular-nums" aria-label="Call time" data-testid="call-timer">
      {callClock(elapsed(since, now))}
    </span>
  );
}

/** The contact on the line: the one whose number rang, else the primary, else the customer. */
function useCallContact(c: Pick<CallRecord, "customer_id" | "customer_name" | "phone">) {
  const customer = useCustomer(c.customer_id);
  const contacts = customer.data?.contacts ?? [];
  const match = contacts.find((k) => samePhone(k.phone, c.phone));
  const primary = contacts.find((k) => k.is_primary) ?? contacts[0];
  return {
    name: match?.name ?? primary?.name ?? c.customer_name,
    phone: c.phone ?? match?.phone ?? primary?.phone ?? null,
  };
}

export function CallBar({
  call: c,
  orderId,
  onEnded,
}: {
  call: CallRecord;
  orderId?: string;
  onEnded?: (call: CallRecord) => void;
}) {
  const me = useCurrentMe();
  const contact = useCallContact(c);
  const [muted, setMuted] = useState(false);
  const [held, setHeld] = useState(false);
  const [ending, setEnding] = useState(false);
  const live = c.status === "in_progress";
  if (!live) return null;
  const Icon = c.direction === "inbound" ? Phone : PhoneOutgoing;
  const toggle = "btn min-h-10 rounded-full border border-line bg-white px-4 text-sm text-ink";
  return (
    <section
      aria-label="Call in progress"
      className="flex flex-wrap items-center justify-between gap-3 rounded-panel border border-success/20 bg-success-50/90 px-4 py-2.5 shadow-panel sm:px-5"
    >
      <div className="flex min-w-0 flex-wrap items-center gap-x-4 gap-y-1 text-ink">
        <Icon aria-hidden className="size-6 shrink-0 text-ink" />
        <p className="flex items-center gap-2 text-lg font-bold">
          <span aria-hidden className="size-3 rounded-full bg-success" />
          {held ? "On hold" : "Connected"} · {contact.name}
        </p>
        {contact.phone && (
          <p className="border-l border-ink/15 pl-4 text-lg font-medium tabular-nums">
            {displayPhone(contact.phone)}
          </p>
        )}
        <p className="flex items-center gap-2 border-l border-ink/15 pl-4 text-lg font-medium">
          <Clock aria-hidden className="size-5" />
          <Timer since={c.started_at} />
        </p>
        <Link
          to="/telesales/calls/$callId"
          params={{ callId: c.id }}
          className="text-sm font-semibold text-ink-muted underline-offset-2 hover:underline"
        >
          {c.reference}
        </Link>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <button
          type="button"
          className={clsx(toggle, muted && "border-brand-500 bg-brand-50 text-brand-700")}
          aria-pressed={muted}
          onClick={() => setMuted((m) => !m)}
          title="On screen only: calls are logged by hand"
        >
          {muted ? (
            <MicOff aria-hidden className="size-4" />
          ) : (
            <Mic aria-hidden className="size-4" />
          )}
          {muted ? "Unmute" : "Mute"}
        </button>
        <button
          type="button"
          className={clsx(toggle, held && "border-brand-500 bg-brand-50 text-brand-700")}
          aria-pressed={held}
          onClick={() => setHeld((h) => !h)}
          title="On screen only: calls are logged by hand"
        >
          {held ? (
            <Play aria-hidden className="size-4" />
          ) : (
            <Pause aria-hidden className="size-4" />
          )}
          {held ? "Resume" : "Hold"}
        </button>
        {c.agent_id === me.user_id && (
          <button
            type="button"
            className="btn btn-danger min-h-10 rounded-full px-4 text-sm"
            onClick={() => setEnding(true)}
          >
            <PhoneOff aria-hidden className="size-4" /> End call
          </button>
        )}
      </div>
      {ending && (
        <EndCallDialog
          call={c}
          orderId={orderId}
          onClose={() => setEnding(false)}
          onEnded={onEnded}
        />
      )}
    </section>
  );
}

/** The agent's call in progress with this customer, if any (review and order pages). */
export function OpenCallBar({ customerId, orderId }: { customerId: string; orderId?: string }) {
  const me = useCurrentMe();
  const access = telesalesAccess(me);
  if (!access.any) return null;
  return <OpenCall customerId={customerId} orderId={orderId} siteId={access.sites[0]?.id} />;
}

function OpenCall({
  customerId,
  orderId,
  siteId,
}: {
  customerId: string;
  orderId?: string;
  siteId?: string;
}) {
  const desk = useDesk(siteId);
  const open = desk.data?.open_call;
  if (!open || open.customer_id !== customerId) return null;
  return <CallBar call={open} orderId={orderId} />;
}
