//! The driver's page (plan `finance-revision` F4, BD-64): opened from a private link with no
//! sign-in, read-only, refreshed every 5 seconds. Each stop in order with what to collect, or
//! PAID, or on credit. No phone numbers, balances or costs. Once the link is stopped or the
//! run is finished, it says the link no longer works.

import clsx from "clsx";
import { Link2Off, Truck } from "lucide-react";
import { StatusScreen } from "../../components/StatusScreen";
import { AuthLayout } from "../../layout/AuthLayout";
import { amount } from "../finance/finance";
import { Loading } from "../products/ProductsShell";
import { useDriverRun, type DriverStop } from "../warehouse/runMoneyApi";

const STOP_STATUS: Record<string, string> = {
  pending: "To deliver",
  delivered: "Delivered",
  partly_delivered: "Partly delivered",
  failed: "Not delivered",
};

function Payment({ stop: s }: { stop: DriverStop }) {
  if (s.payment === "paid")
    return (
      <span className="rounded-full bg-success-50 px-3 py-1 font-bold text-success">PAID</span>
    );
  if (s.payment === "collect")
    return (
      <span className="rounded-full bg-warning-50 px-3 py-1 font-bold">
        Collect KES {amount(s.to_collect)}
      </span>
    );
  if (s.payment === "on_credit")
    return (
      <span className="rounded-full bg-info-50 px-3 py-1 font-semibold">
        On credit: collect nothing
      </span>
    );
  return (
    <span className="bg-surface-muted rounded-full px-3 py-1">On account: collect nothing</span>
  );
}

export function DriverPage({ token }: { token: string }) {
  const run = useDriverRun(token);
  if (run.error?.status === 404 || (run.error && !run.data))
    return (
      <AuthLayout>
        <StatusScreen
          icon={Link2Off}
          title={run.error.status === 404 ? "This link no longer works" : "Medina can't be reached"}
        >
          <p>
            {run.error.status === 404
              ? "The run is finished or the link was stopped. Ask the branch for a new link."
              : "Medina can't be reached. Check your connection; the page tries again by itself."}
          </p>
        </StatusScreen>
      </AuthLayout>
    );
  if (!run.data) return <Loading />;
  const r = run.data;
  return (
    <main className="mx-auto flex min-h-screen max-w-xl flex-col gap-4 px-4 py-6">
      <header className="glass flex flex-col gap-1 px-5 py-4">
        <h1 className="flex items-center gap-2 text-2xl font-extrabold">
          <Truck aria-hidden className="size-6" /> {r.run_code}
        </h1>
        <p>{[r.branch_name, r.run_date, r.vehicle, r.driver].filter(Boolean).join(" · ")}</p>
      </header>
      <ol className="flex flex-col gap-3" aria-label="Stops">
        {r.stops.map((s) => (
          <li
            key={s.stop_no}
            data-testid="driver-stop"
            className={clsx(
              "glass flex flex-col gap-2 px-5 py-4",
              s.status !== "pending" && "opacity-70",
            )}
          >
            <div className="flex items-start justify-between gap-3">
              <p className="text-lg font-bold">
                {s.stop_no}. {s.customer_name}
              </p>
              <span className="text-sm text-ink-subtle">{STOP_STATUS[s.status] ?? s.status}</span>
            </div>
            {s.address && <p className="text-sm">{s.address}</p>}
            {s.order_number != null && (
              <p className="text-sm text-ink-subtle">
                Order SO-{String(s.order_number).padStart(5, "0")}
              </p>
            )}
            <div>
              <Payment stop={s} />
            </div>
          </li>
        ))}
      </ol>
      <p className="text-center text-xs text-ink-subtle">This page refreshes by itself.</p>
    </main>
  );
}
