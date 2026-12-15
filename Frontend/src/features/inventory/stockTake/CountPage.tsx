//! One stock count (/inventory/stock-take/:id): what it covers, how far counting has got and
//! the freeze. While counting, counters work the sheet; a submitted count opens as the review
//! for reviewers (and waits, blind, for counters); a posted or cancelled count is a read-only
//! variance report.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Snowflake, XCircle } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime, formatQty } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { InventoryShell } from "../InventoryShell";
import { useReasonStep, useStockCount, type StockCount } from "./api";
import { CountSheet } from "./CountSheet";
import { CountReport, CountReview, CountStepDialogs } from "./CountReview";
import {
  COUNT_ERROR,
  COUNT_STATUS_LABEL,
  COUNT_STATUS_TONE,
  countActions,
  progress,
  type CountActions,
} from "./labels";

const CRUMB = { label: "Stock take", to: "/inventory/stock-take" };

export function CountPage({ id }: { id: string }) {
  const c = useStockCount(id);
  return (
    <InventoryShell tab="stocktake" crumbs={[CRUMB, { label: c.data?.reference ?? "Count" }]}>
      {c.isPending ? (
        <Loading />
      ) : c.error ? (
        <ErrorNotice error={c.error} className="mx-auto max-w-xl" friendly={COUNT_ERROR} />
      ) : (
        <CountView c={c.data} />
      )}
    </InventoryShell>
  );
}

function CountView({ c }: { c: StockCount }) {
  const me = useCurrentMe();
  const can = countActions(c, me);
  return (
    <div className="flex flex-col gap-5">
      <header className="flex flex-col gap-2">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Stock count {c.reference}
          </h1>
          <span className={clsx("chip px-2.5 py-0.5 text-xs", COUNT_STATUS_TONE[c.status])}>
            {COUNT_STATUS_LABEL[c.status]}
          </span>
          {c.frozen && (
            <span className="chip bg-info-50 px-2.5 py-0.5 text-xs text-brand-700">
              <Snowflake aria-hidden className="size-3" /> Frozen
            </span>
          )}
        </div>
        <Facts c={c} />
      </header>

      {c.frozen && (
        <p
          role="note"
          className="flex items-start gap-2 rounded-control border border-brand-200 bg-info-50 px-4 py-3 text-sm text-brand-700"
        >
          <Snowflake aria-hidden className="mt-0.5 size-4 shrink-0" />
          <span>
            <span className="font-semibold">This stock is frozen while it is counted.</span>{" "}
            Picking, goods received, transfers and adjustments for it wait until the count is
            approved or cancelled. Customers can still order it.
          </span>
        </p>
      )}
      {c.freeze_lifted_at && (
        <p className="rounded-control bg-line/40 px-4 py-3 text-sm">
          Freeze lifted by {c.freeze_lifted_by_name ?? "a reviewer"} on{" "}
          {formatDateTime(c.freeze_lifted_at)}
          {c.freeze_lift_reason ? `: ${c.freeze_lift_reason}` : "."}
        </p>
      )}

      <ProgressBar c={c} />
      <Body c={c} can={can} />
    </div>
  );
}

function Facts({ c }: { c: StockCount }) {
  const where = c.all_locations
    ? "Every location"
    : c.locations.map((l) => `${l.code} ${l.name}`).join(", ");
  const what = c.all_skus ? "every product" : c.skus.map((s) => s.label).join(", ");
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm sm:gap-x-6">
      <dt className="font-semibold text-ink-subtle">Branch</dt>
      <dd>{c.branch_name}</dd>
      <dt className="font-semibold text-ink-subtle">Counting</dt>
      <dd className="break-words">
        {where}, {what}
      </dd>
      <dt className="font-semibold text-ink-subtle">Started</dt>
      <dd>
        {formatDateTime(c.created_at)} by {c.created_by_name}
      </dd>
      {c.note && (
        <>
          <dt className="font-semibold text-ink-subtle">Note</dt>
          <dd className="break-words">{c.note}</dd>
        </>
      )}
    </dl>
  );
}

function ProgressBar({ c }: { c: StockCount }) {
  const pct = progress(c);
  return (
    <section aria-label="Progress" className="glass flex flex-col gap-2 px-5 py-4 sm:px-7">
      <p className="flex flex-wrap items-baseline justify-between gap-2">
        <span>
          <span className="text-2xl font-extrabold text-ink">{formatQty(c.counted_count)}</span> of{" "}
          {formatQty(c.line_count)} lines counted
        </span>
        <span className="text-sm text-ink-subtle">{pct}%</span>
      </p>
      <span
        role="progressbar"
        aria-label="Lines counted"
        aria-valuenow={pct}
        aria-valuemin={0}
        aria-valuemax={100}
        className="h-2 overflow-hidden rounded-full bg-line"
      >
        <span className="block h-full bg-brand-600" style={{ width: `${pct}%` }} />
      </span>
    </section>
  );
}

function Body({ c, can }: { c: StockCount; can: CountActions }) {
  if (c.status === "counting") {
    return (
      <>
        {(can.cancel || can.liftFreeze) && <OpenActions c={c} can={can} />}
        {!can.count && (
          <p className="text-sm">
            Counters at {c.branch_name} are counting. You can follow progress here.
          </p>
        )}
        <CountSheet c={c} editable={can.count} />
      </>
    );
  }
  if (c.status === "submitted") {
    if (can.review) return <CountReview c={c} can={can} />;
    return (
      <>
        <p className="glass px-5 py-4 text-sm">
          Submitted by {c.submitted_by_name ?? "a counter"}
          {c.submitted_at ? ` on ${formatDateTime(c.submitted_at)}` : ""}. A reviewer now checks the
          differences. Lines sent back for recount will show here as not counted.
        </p>
        {(can.cancel || can.liftFreeze) && <OpenActions c={c} can={can} />}
        <CountSheet c={c} editable={false} />
      </>
    );
  }
  return (
    <>
      <Closed c={c} />
      <CountReport c={c} />
    </>
  );
}

/** Cancel and lift the freeze while counting (reviewers). */
function OpenActions({ c, can }: { c: StockCount; can: CountActions }) {
  const step = useReasonStep(c.id);
  const key = useIdempotencyKey();
  const [dialog, setDialog] = useState<"cancel" | "lift" | null>(null);
  return (
    <section aria-label="Count actions" className="flex flex-wrap gap-2">
      {can.liftFreeze && (
        <button type="button" className="btn btn-outline" onClick={() => setDialog("lift")}>
          <Snowflake aria-hidden className="size-5" /> Lift freeze
        </button>
      )}
      {can.cancel && (
        <button
          type="button"
          className="btn btn-danger-outline"
          onClick={() => setDialog("cancel")}
        >
          <XCircle aria-hidden className="size-5" /> Cancel count
        </button>
      )}
      <CountStepDialogs
        c={c}
        dialog={dialog}
        setDialog={setDialog}
        step={step}
        run={(s, reason) =>
          step.mutate(
            { step: s, expected_version: c.version, reason, key: key.key() },
            {
              onSuccess: () => {
                key.renew();
                setDialog(null);
              },
              onError: (e) => e.status >= 400 && e.status < 500 && key.renew(),
            },
          )
        }
      />
    </section>
  );
}

function Closed({ c }: { c: StockCount }) {
  if (c.status === "cancelled") {
    return (
      <p className="glass px-5 py-4 text-sm">
        Cancelled by {c.cancelled_by_name ?? "a reviewer"}
        {c.cancelled_at ? ` on ${formatDateTime(c.cancelled_at)}` : ""}
        {c.cancel_reason ? `: ${c.cancel_reason}` : "."} Nothing was posted.
      </p>
    );
  }
  return (
    <div className="glass flex flex-col gap-2 px-5 py-4 text-sm sm:flex-row sm:items-center sm:justify-between">
      <p>
        Approved by {c.approved_by_name ?? "a reviewer"}
        {c.approved_at ? ` on ${formatDateTime(c.approved_at)}` : ""}.{" "}
        {c.posting_ids.length > 0
          ? "The differences were posted to stock."
          : "Every count matched, so nothing changed in stock."}{" "}
        A posted count can&apos;t be undone: a new count corrects it.
      </p>
      {c.posting_ids.length > 0 && (
        <Link
          to="/inventory/movements"
          search={{ branch: c.branch_id, kind: "count" }}
          className="link shrink-0"
        >
          See the stock movements →
        </Link>
      )}
    </div>
  );
}
