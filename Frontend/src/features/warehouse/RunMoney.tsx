//! On a delivery run (plan `finance-revision` F4): the driver's private link, to make or
//! stop, with its address to copy; and the run's cash, expected against collected, with a
//! shortage highlighted.

import { Copy, Link2, Link2Off } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CashFigures } from "../finance/takePayment/CashFigures";
import type { DeliveryRun } from "./api";
import { driverUrl, useCancelDriverLink, useCreateDriverLink, useRunCash } from "./runMoneyApi";
import { WAREHOUSE_ERROR } from "./warehouse";

export function DriverLinkPanel({ run }: { run: DeliveryRun }) {
  const create = useCreateDriverLink(run.id);
  const cancel = useCancelDriverLink(run.id);
  const [url, setUrl] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  if (run.status !== "planned" && run.status !== "dispatched") return null;
  return (
    <section
      aria-labelledby="driver-link-h"
      data-testid="driver-link"
      className="glass flex flex-col gap-3 px-5 py-4"
    >
      <h2 id="driver-link-h" className="text-lg font-bold">
        Driver&apos;s page
      </h2>
      <p className="text-sm">
        A private link the driver opens on their phone, with no sign-in: each stop and what to
        collect. A new link stops the old one.
      </p>
      {url && (
        <div className="flex flex-wrap items-center gap-2">
          <code
            className="bg-surface-muted rounded-control px-2 py-1 text-sm break-all"
            data-testid="driver-url"
          >
            {url}
          </code>
          <button
            type="button"
            className="btn btn-outline"
            onClick={() => void navigator.clipboard?.writeText(url).then(() => setCopied(true))}
          >
            <Copy aria-hidden className="size-4" /> {copied ? "Copied" : "Copy link"}
          </button>
        </div>
      )}
      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          className="btn btn-primary"
          disabled={create.isPending}
          onClick={() =>
            create.mutate(undefined, {
              onSuccess: (l) => {
                setUrl(driverUrl(l.path));
                setCopied(false);
              },
            })
          }
        >
          <Link2 aria-hidden className="size-4" />{" "}
          {url ? "Make a new link" : "Make the driver's link"}
        </button>
        <button
          type="button"
          className="btn btn-danger-outline"
          disabled={cancel.isPending}
          onClick={() => cancel.mutate(undefined, { onSuccess: () => setUrl(null) })}
        >
          <Link2Off aria-hidden className="size-4" /> Stop the link
        </button>
      </div>
      {cancel.isSuccess && !url && <p className="text-sm">The link no longer works.</p>}
      {(create.error ?? cancel.error) && (
        <ErrorNotice error={create.error ?? cancel.error} friendly={WAREHOUSE_ERROR} />
      )}
    </section>
  );
}

export function RunCashPanel({ run }: { run: DeliveryRun }) {
  const shown = run.status === "dispatched" || run.status === "completed";
  const cash = useRunCash(run.id, shown);
  if (!shown || cash.isPending || cash.error?.status === 403) return null;
  return (
    <section
      aria-labelledby="run-cash-h"
      data-testid="run-cash"
      className="glass flex flex-col gap-3 px-5 py-4"
    >
      <h2 id="run-cash-h" className="text-lg font-bold">
        Money on this run
      </h2>
      {cash.error ? <ErrorNotice error={cash.error} /> : <CashFigures cash={cash.data} />}
    </section>
  );
}
