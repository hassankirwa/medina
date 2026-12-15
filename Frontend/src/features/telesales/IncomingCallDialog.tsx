//! Incoming call (design U1's popup), simulated: calls are logged by hand until the telephony
//! webhook arrives (BD-15). The agent types or picks the caller's number; the customer is found
//! by that number ("Existing customer matched") or chosen ("Unknown number"). Decline closes;
//! "Answer & open order" logs an incoming call and opens a new phone order in it (U2).

import * as RadixDialog from "@radix-ui/react-dialog";
import { useNavigate } from "@tanstack/react-router";
import { CircleCheck, CircleHelp, Info, MapPin, Phone, PhoneOff, UserRound, X } from "lucide-react";
import { useId, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCustomer, useCustomers, type CustomerSummary } from "../customers/api";
import { CustomerPicker } from "../customers/CustomerPicker";
import { useCurrentMe } from "../me/MeContext";
import { displayPhone, samePhone } from "../sales/orderEntry";
import { salesAccess } from "../sales/orders";
import { initials } from "../sales/orderView";
import { useStartCall } from "./api";
import { CALL_ERROR } from "./telesales";

/** Enough digits to look a number up (07XX XXX XXX has 10). */
const lookable = (phone: string) => phone.replace(/\D/g, "").length >= 9;

export function IncomingCallDialog({
  siteId,
  numbers,
  onClose,
}: {
  siteId: string;
  /** Numbers to pick from (recent callers). */
  numbers: string[];
  onClose: () => void;
}) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const sales = salesAccess(me);
  const listId = useId();
  const [phone, setPhone] = useState(numbers[0] ?? "");
  const [picked, setPicked] = useState<CustomerSummary | null>(null);
  const found = useCustomers({ q: lookable(phone) ? phone.trim() : undefined, limit: 5 });
  const matches = lookable(phone) ? (found.data?.items ?? []) : [];
  const matched = picked
    ? null
    : (matches.find((c) => samePhone(c.primary_phone, phone)) ?? matches[0] ?? null);
  const customerId = matched?.id ?? picked?.id ?? "";
  const customer = useCustomer(customerId);
  const contacts = customer.data?.contacts ?? [];
  const contact =
    contacts.find((k) => samePhone(k.phone, phone)) ??
    contacts.find((k) => k.is_primary) ??
    contacts[0];
  const town =
    customer.data?.addresses.find((a) => a.is_default)?.town ?? matched?.town ?? picked?.town;
  const name = matched?.name ?? picked?.name ?? "";
  const start = useStartCall();
  const idem = useIdempotencyKey();
  const [error, setError] = useState<string>();

  const answer = () => {
    if (!customerId) return setError("Find the caller first: type the number or choose them.");
    setError(undefined);
    start.mutate(
      {
        key: idem.key(),
        body: {
          site_id: siteId,
          customer_id: customerId,
          direction: "inbound",
          ...(phone.trim() ? { phone: phone.trim() } : {}),
        },
      },
      {
        onSuccess: (c) => {
          idem.renew();
          void navigate(
            sales.create(siteId)
              ? {
                  to: "/sales/orders/new",
                  search: { channel: "phone", customer: customerId, call: c.id },
                }
              : { to: "/telesales/calls/$callId", params: { callId: c.id } },
          );
        },
        onError: (e) => {
          if (e.status >= 400 && e.status < 500) idem.renew();
        },
      },
    );
  };

  const fact = "flex items-center gap-3 text-lg text-ink";
  return (
    <RadixDialog.Root open onOpenChange={(o) => !o && onClose()}>
      <RadixDialog.Portal>
        <RadixDialog.Overlay className="fixed inset-0 z-40 bg-ink/20 backdrop-blur-[1px]" />
        <RadixDialog.Content
          aria-describedby={undefined}
          className="fixed inset-x-0 bottom-0 z-50 max-h-[92dvh] overflow-y-auto rounded-t-3xl bg-white/95 p-4 shadow-card sm:inset-auto sm:top-1/2 sm:left-1/2 sm:w-full sm:max-w-[45rem] sm:-translate-x-1/2 sm:-translate-y-1/2 sm:rounded-3xl sm:p-5"
        >
          <div className="flex items-center gap-4 rounded-2xl bg-gradient-to-r from-brand-50 to-success-50 px-5 py-3.5">
            <Phone aria-hidden className="size-7 shrink-0 text-ink" />
            <span aria-hidden className="h-8 w-px bg-ink/15" />
            <RadixDialog.Title className="min-w-0 flex-1 text-2xl font-bold text-ink">
              Incoming call · logged by hand
            </RadixDialog.Title>
            <RadixDialog.Close className="btn btn-ghost -mr-2 px-2" aria-label="Close">
              <X className="size-5" />
            </RadixDialog.Close>
          </div>

          <form
            className="mt-4 flex flex-col gap-4 px-1"
            noValidate
            onSubmit={(e) => {
              e.preventDefault();
              answer();
            }}
          >
            <label className="flex flex-col gap-1.5">
              <span className="text-sm font-semibold text-ink">Caller&apos;s number</span>
              <input
                className={inputClass}
                inputMode="tel"
                list={listId}
                value={phone}
                placeholder="0712 000 412"
                onChange={(e) => {
                  setPhone(e.target.value);
                  setPicked(null);
                }}
              />
              <datalist id={listId}>
                {numbers.map((n) => (
                  <option key={n} value={n} />
                ))}
              </datalist>
            </label>

            {matched || picked ? (
              <div className="flex flex-col gap-4 sm:flex-row sm:items-start">
                <span
                  aria-hidden
                  className="grid size-20 shrink-0 place-items-center rounded-full bg-brand-100 text-3xl font-extrabold text-brand-700"
                >
                  {initials(name)}
                </span>
                <div className="min-w-0 flex-1 space-y-1.5">
                  <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
                    <p className="text-2xl font-bold text-ink" data-testid="incoming-customer">
                      {name}
                    </p>
                    {matched ? (
                      <span className="chip bg-success-50 px-3 py-1 text-sm text-ink">
                        <CircleCheck aria-hidden className="size-4 text-success" /> Existing
                        customer matched
                      </span>
                    ) : (
                      <button
                        type="button"
                        className="btn btn-ghost px-3 text-sm"
                        onClick={() => setPicked(null)}
                      >
                        Change
                      </button>
                    )}
                  </div>
                  {contact && (
                    <p className={fact}>
                      <UserRound aria-hidden className="size-5 text-ink-muted" /> {contact.name}
                    </p>
                  )}
                  {town && (
                    <p className={fact}>
                      <MapPin aria-hidden className="size-5 text-ink-muted" /> {town}
                    </p>
                  )}
                  {phone.trim() && (
                    <p className={fact}>
                      <Phone aria-hidden className="size-5 text-ink-muted" /> {displayPhone(phone)}
                    </p>
                  )}
                </div>
              </div>
            ) : (
              <div className="flex flex-col gap-3">
                {lookable(phone) && !found.isFetching && (
                  <p className="chip self-start bg-warning-50 px-3 py-1 text-sm text-warning">
                    <CircleHelp aria-hidden className="size-4" /> Unknown number
                  </p>
                )}
                <CustomerPicker
                  value={null}
                  error={error}
                  hint="Not matched by number: find the caller by name, code or contact."
                  onChange={(c) => c && setPicked(c)}
                />
              </div>
            )}

            <div className="grid grid-cols-1 items-center gap-3 border-y border-line py-3 sm:grid-cols-[1fr_auto_1fr]">
              <p className="rounded-control bg-brand-50/70 px-5 py-2.5 text-lg">
                <span className="text-ink-muted">Channel</span>{" "}
                <span className="ml-4 font-bold text-ink">Phone</span>
              </p>
              <span aria-hidden className="hidden h-8 w-px bg-line sm:block" />
              <p className="rounded-control bg-brand-50/70 px-5 py-2.5 text-lg">
                <span className="text-ink-muted">Direction</span>{" "}
                <span className="ml-4 font-bold text-ink">Incoming</span>
              </p>
            </div>
            <p className="flex items-center gap-2 text-ink-muted">
              <Info aria-hidden className="size-5" /> Customer and call reference are filled
              automatically.
            </p>
            {error && (matched || picked) && (
              <p role="alert" className="text-sm text-danger">
                {error}
              </p>
            )}
            <ErrorNotice error={start.error} friendly={CALL_ERROR} />
            <div className="grid gap-3 sm:grid-cols-[2fr_3fr]">
              <button
                type="button"
                className="btn min-h-14 border-2 border-danger bg-white text-lg text-danger hover:bg-danger-50"
                onClick={onClose}
              >
                <PhoneOff aria-hidden className="size-5" /> Decline
              </button>
              <button
                type="submit"
                className="btn btn-primary min-h-14 text-lg"
                disabled={start.isPending}
              >
                <Phone aria-hidden className="size-5" />
                {start.isPending ? "Answering…" : "Answer & open order"}
              </button>
            </div>
          </form>
        </RadixDialog.Content>
      </RadixDialog.Portal>
    </RadixDialog.Root>
  );
}
