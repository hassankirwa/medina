//! The customer page's Calls & callbacks tab (design S2c): open callbacks first, then the calls
//! with this customer, newest first; schedule a callback or start a call from here.

import { Link } from "@tanstack/react-router";
import { CalendarClock, Phone } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { useCalls, useCallbacks } from "./api";
import { ScheduleCallbackDialog } from "./CallbackDialogs";
import { CallbackItem } from "./CallbacksPage";
import { CallTable } from "./CallHistoryPage";
import { telesalesAccess } from "./telesales";

export function CustomerCalls({ customer }: { customer: { id: string; name: string } }) {
  const access = telesalesAccess(useCurrentMe());
  const calls = useCalls({ customer_id: customer.id, limit: 50 });
  const callbacks = useCallbacks({ customer_id: customer.id, limit: 50 });
  const [scheduling, setScheduling] = useState(false);
  return (
    <div className="flex flex-col gap-5">
      <section aria-labelledby="customer-callbacks-heading" className="glass px-5 py-5 sm:px-7">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <h2 id="customer-callbacks-heading" className="text-lg font-bold">
            Callbacks
          </h2>
          <div className="flex flex-wrap gap-2">
            <Link
              to="/telesales"
              search={{ customer: customer.id }}
              className="btn btn-outline px-3"
            >
              <Phone aria-hidden className="size-4" /> Start a call
            </Link>
            {access.sites[0] && (
              <button
                type="button"
                className="btn btn-outline px-3"
                onClick={() => setScheduling(true)}
              >
                <CalendarClock aria-hidden className="size-4" /> Schedule callback
              </button>
            )}
          </div>
        </div>
        {callbacks.isPending ? (
          <Loading />
        ) : callbacks.error ? (
          <ErrorNotice error={callbacks.error} className="mt-3" />
        ) : callbacks.data.length === 0 ? (
          <p className="mt-3">No callbacks.</p>
        ) : (
          <ul className="mt-3 flex flex-col divide-y divide-line">
            {callbacks.data.map((c) => (
              <CallbackItem key={c.id} callback={c} />
            ))}
          </ul>
        )}
      </section>
      <section aria-labelledby="customer-calls-heading" className="glass px-5 py-5 sm:px-7">
        <h2 id="customer-calls-heading" className="text-lg font-bold">
          Calls
        </h2>
        {calls.isPending ? (
          <Loading />
        ) : calls.error ? (
          <ErrorNotice error={calls.error} className="mt-3" />
        ) : calls.data.items.length === 0 ? (
          <p className="mt-3">No calls recorded.</p>
        ) : (
          <div className="mt-3">
            <CallTable rows={calls.data.items} customer={false} />
          </div>
        )}
      </section>
      {scheduling && access.sites[0] && (
        <ScheduleCallbackDialog
          open
          onOpenChange={setScheduling}
          customer={customer}
          siteId={access.sites[0].id}
        />
      )}
    </div>
  );
}
