//! One price agreement (design S5b; plan `sales-customers` phase 3, BD-52): the customer, the
//! selling site and the period, a Draft → Submitted → Approved → Active track, the prices in
//! force with the branch list price beside them, and the open request's proposed prices.
//! Minimum, margin and the check are finance only (BD-43). The open request is decided here
//! with the price change approval (override tick and reason under the minimum, four eyes).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { AlertTriangle, Check, FilePlus2, XCircle } from "lucide-react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { useCurrentMe } from "../me/MeContext";
import { formatDateTime } from "../products/labels";
import { PriceChangeDecisionPanel } from "../products/PriceChangePage";
import { usePriceChange } from "../products/pricingApi";
import {
  CHANGE_STATUS_LABEL,
  CHANGE_STATUS_TONE,
  priceChangeNumber,
} from "../products/pricingLabels";
import { MarginText } from "../products/pricingParts";
import { formatMoney } from "../products/pricingMath";
import { Loading, NoAccess } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { AgreementStatusPill } from "./AgreementsPage";
import { CustomersShell } from "./CustomersShell";
import {
  AGREEMENT_ERROR,
  agreementAccess,
  agreementStep,
  type Agreement,
  type AgreementLine,
  type AgreementPendingLine,
  type AgreementStep,
} from "./agreements";
import { useAgreement } from "./agreementsApi";

const SELF = "You created this. Another approver must decide.";

export function AgreementPage({ id }: { id: string }) {
  const me = useCurrentMe();
  const access = agreementAccess(me);
  const agreement = useAgreement(id, access.read);
  const crumbs = [
    { label: "Price agreements", to: "/customers/agreements" },
    { label: agreement.data?.number ?? "Agreement" },
  ];
  return (
    <CustomersShell tab="agreements" crumbs={crumbs}>
      {!access.read ? (
        <NoAccess what="price agreements" />
      ) : agreement.isPending ? (
        <Loading />
      ) : agreement.error ? (
        <div className="glass mx-auto max-w-xl space-y-4 px-6 py-6">
          <h1 className="text-xl font-bold">
            {agreement.error.status === 404
              ? "Agreement not found"
              : "Couldn't load this agreement"}
          </h1>
          <ErrorNotice error={agreement.error} friendly={AGREEMENT_ERROR} />
          <Link to="/customers/agreements" className="btn btn-outline">
            Back to price agreements
          </Link>
        </div>
      ) : (
        <AgreementView agreement={agreement.data} />
      )}
    </CustomersShell>
  );
}

function AgreementView({ agreement: a }: { agreement: Agreement }) {
  const access = agreementAccess(useCurrentMe());
  const open = a.changes.find((c) => c.id === a.open_change_id) ?? null;
  const canAmend =
    access.manage && !a.open_change_id && (a.status === "active" || a.status === "scheduled");
  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5">
      <header className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-3">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              {a.number} ·{" "}
              <Link
                to="/customers/$customerId"
                params={{ customerId: a.customer_id }}
                search={{ tab: "pricing" }}
                className="text-ink hover:text-brand-700"
              >
                {a.customer_name}
              </Link>
            </h1>
            <AgreementStatusPill agreement={a} />
          </div>
          <p className="mt-1 text-ink-subtle">
            Effective {formatDate(a.valid_from)} – {formatDate(a.valid_to)} · Sold at{" "}
            <span className="font-semibold text-ink">{a.branch.name}</span> · {a.customer_code}
          </p>
        </div>
        {canAmend && (
          <Link
            to="/customers/agreements/$agreementId/amend"
            params={{ agreementId: a.id }}
            className="btn btn-outline"
          >
            <FilePlus2 aria-hidden className="size-5" /> Propose amendment
          </Link>
        )}
      </header>

      <StepTrack agreement={a} openStatus={open?.status} />

      <section aria-labelledby="prices-heading" className="glass px-5 py-5 sm:px-7">
        <h2 id="prices-heading" className="text-xl font-bold">
          Agreed prices
        </h2>
        {a.lines.length === 0 ? (
          <p className="mt-2 text-ink-subtle">
            No prices in force yet. They apply once the first request is approved.
          </p>
        ) : (
          <LinesTable
            caption={`Agreed prices at ${a.branch.name}`}
            siteName={a.branch.name}
            cost={access.cost}
            rows={a.lines.map((l) => ({
              key: `${l.sku.sku_id}:${l.unit_code}`,
              line: l,
              price: l.agreed_price,
            }))}
          />
        )}
        {!access.cost && (
          <p className="mt-3 text-sm text-ink-subtle">
            Prices apply whatever the customer&apos;s price level. Minimum and margin are for
            finance.
          </p>
        )}
      </section>

      {access.cost && a.open_change_id && <OpenRequest agreement={a} changeId={a.open_change_id} />}
      {!access.cost && a.open_change_id && (
        <p role="note" className="glass px-5 py-4 text-sm">
          {a.open_change_number != null ? priceChangeNumber(a.open_change_number) : "A request"}{" "}
          {a.open_amendment ? "proposes new prices" : "sets these prices"} and is waiting for
          finance.
        </p>
      )}

      {access.cost && a.changes.length > 0 && <Requests agreement={a} />}
    </div>
  );
}

// ---------------------------------------------------------------- step track

const STEPS: Array<{ step: AgreementStep; label: string }> = [
  { step: "draft", label: "Draft" },
  { step: "submitted", label: "Submitted" },
  { step: "approved", label: "Approved" },
  { step: "active", label: "Active" },
];

function StepTrack({
  agreement: a,
  openStatus,
}: {
  agreement: Agreement;
  openStatus: Agreement["changes"][number]["status"] | undefined;
}) {
  const at = agreementStep(a, openStatus);
  const atIndex = STEPS.findIndex((s) => s.step === at);
  const stopped = !a.open_change_id && a.status === "not_approved";
  const open = a.changes.find((c) => c.id === a.open_change_id);
  const note = (step: AgreementStep): string | null => {
    if (step === "draft" && open)
      return `${open.created_by_name ?? "Someone"} · ${formatDate(open.created_at.slice(0, 10))}`;
    if (step === "submitted" && at === "submitted") return "Waiting for an approver";
    if (step === "active" && (a.status === "scheduled" || a.status === "expired"))
      return a.status === "scheduled"
        ? `From ${formatDate(a.valid_from)}`
        : `Ended ${formatDate(a.valid_to)}`;
    return null;
  };
  return (
    <section aria-label="Progress" className="glass px-5 py-4 sm:px-7">
      <ol aria-label="Steps" className="flex flex-wrap items-start gap-y-3">
        {STEPS.map((s, i) => {
          const state =
            stopped && s.step === "approved"
              ? "stopped"
              : i < atIndex || (at === "active" && i === atIndex)
                ? "done"
                : i === atIndex
                  ? "current"
                  : "todo";
          const extra = note(s.step);
          return (
            <li
              key={s.step}
              aria-current={state === "current" ? "step" : undefined}
              className="flex w-32 flex-col items-center gap-1.5 text-center"
            >
              <span
                className={clsx(
                  "grid size-8 place-items-center rounded-full text-sm font-bold",
                  state === "done" && "bg-brand-600 text-white",
                  state === "current" && "bg-brand-600 text-white ring-4 ring-brand-200",
                  state === "todo" && "border-2 border-line bg-white text-ink-subtle",
                  state === "stopped" && "bg-danger-50 text-danger",
                )}
              >
                {state === "done" ? (
                  <Check aria-hidden className="size-4" />
                ) : state === "stopped" ? (
                  <XCircle aria-hidden className="size-4" />
                ) : (
                  i + 1
                )}
              </span>
              <span
                className={clsx(
                  "text-xs",
                  state === "current"
                    ? "font-bold text-brand-700"
                    : "font-semibold text-ink-subtle",
                )}
              >
                {stopped && s.step === "approved" ? "Not approved" : s.label}
              </span>
              {extra && <span className="text-xs text-ink-subtle">{extra}</span>}
            </li>
          );
        })}
      </ol>
    </section>
  );
}

// ---------------------------------------------------------------- prices

interface Row {
  key: string;
  line: AgreementLine | AgreementPendingLine;
  price: string;
  current?: string | null;
}

function LinesTable({
  caption,
  siteName,
  cost,
  rows,
  showCurrent = false,
}: {
  caption: string;
  siteName: string;
  cost: boolean;
  rows: Row[];
  showCurrent?: boolean;
}) {
  const th = "px-3 py-2";
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[40rem] border-collapse text-sm">
        <caption className="sr-only">{caption}</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            <th scope="col" className={th}>
              Product
            </th>
            <th scope="col" className={th}>
              Unit
            </th>
            {showCurrent && (
              <th scope="col" className={clsx(th, "text-right")}>
                Agreed now
              </th>
            )}
            <th scope="col" className={clsx(th, "text-right")}>
              {showCurrent ? "Proposed" : "Agreed price"}
            </th>
            <th scope="col" className={clsx(th, "text-right")}>
              Branch list ({siteName})
            </th>
            {cost && (
              <>
                <th scope="col" className={clsx(th, "text-right")}>
                  Minimum
                </th>
                <th scope="col" className={clsx(th, "text-right")}>
                  Margin
                </th>
                <th scope="col" className={th}>
                  Check
                </th>
              </>
            )}
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {rows.map(({ key, line: l, price, current }) => {
            const f = l.figures;
            return (
              <tr key={key} className="align-top">
                <td className="px-3 py-2.5">
                  <span className="font-semibold">{l.sku.product_label}</span>
                  <span className="block text-xs text-ink-subtle">
                    {l.sku.sku_label} · {l.sku.stock_code}
                  </span>
                </td>
                <td className="px-3 py-2.5">
                  {l.unit_code}
                  {l.base_quantity > 1 && (
                    <span className="text-ink-subtle"> of {l.base_quantity}</span>
                  )}
                </td>
                {showCurrent && (
                  <td className="px-3 py-2.5 text-right text-ink-subtle tabular-nums">
                    {current ? `KES ${formatMoney(current)}` : "New"}
                  </td>
                )}
                <td className="px-3 py-2.5 text-right font-bold tabular-nums">
                  KES {formatMoney(price)}
                </td>
                <td className="px-3 py-2.5 text-right tabular-nums">
                  {l.list_price ? `KES ${formatMoney(l.list_price)}` : "—"}
                </td>
                {cost && (
                  <>
                    <td className="px-3 py-2.5 text-right tabular-nums">
                      {f?.minimum_price ? `KES ${formatMoney(f.minimum_price)}` : "—"}
                    </td>
                    <td className="px-3 py-2.5 text-right tabular-nums">
                      <MarginText margin={f?.margin_percent} flagged={!!f?.margin_flagged} />
                    </td>
                    <td className="px-3 py-2.5">
                      {f?.below_minimum ? (
                        <span className="chip bg-danger-50 px-2.5 py-0.5 text-xs text-danger">
                          Below minimum
                        </span>
                      ) : f?.below_minimum === false ? (
                        <span className="chip bg-success-50 px-2.5 py-0.5 text-xs text-success">
                          OK
                        </span>
                      ) : (
                        <span className="text-xs text-ink-subtle">No cost yet</span>
                      )}
                    </td>
                  </>
                )}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

// ---------------------------------------------------------------- the open request

function OpenRequest({ agreement: a, changeId }: { agreement: Agreement; changeId: string }) {
  const change = usePriceChange(changeId);
  const below = a.pending_lines.filter((l) => l.figures?.below_minimum);
  const current = new Map(a.lines.map((l) => [`${l.sku.sku_id}:${l.unit_code}`, l.agreed_price]));
  const number = a.open_change_number != null ? priceChangeNumber(a.open_change_number) : "";
  return (
    <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-[minmax(0,1fr)_22rem]">
      <section aria-labelledby="proposed-heading" className="glass min-w-0 px-5 py-5 sm:px-7">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <h2 id="proposed-heading" className="text-xl font-bold">
            {a.open_amendment ? "Proposed amendment" : "Proposed prices"}
          </h2>
          <Link
            to="/products/price-changes/$priceChangeId"
            params={{ priceChangeId: changeId }}
            className="text-sm font-semibold"
          >
            {number}
          </Link>
        </div>
        {change.data && (
          <p className="mt-1 text-sm text-ink-subtle">
            From {formatDate(change.data.effective_from)} · “{change.data.reason}”
          </p>
        )}
        <LinesTable
          caption="Proposed prices"
          siteName={a.branch.name}
          cost
          showCurrent={a.open_amendment}
          rows={a.pending_lines.map((l) => {
            const key = `${l.sku.sku_id}:${l.unit_code}`;
            return { key, line: l, price: l.proposed_price, current: current.get(key) ?? null };
          })}
        />
        {below.length > 0 && (
          <p
            role="note"
            className="mt-3 flex items-start gap-2 rounded-control bg-warning-50 px-3 py-2 text-sm font-semibold text-warning"
          >
            <AlertTriangle aria-hidden className="mt-0.5 size-4 shrink-0" />
            {below.length === 1 ? "1 line is" : `${below.length} lines are`} below the branch
            minimum. The approver must tick “override” and give a reason.
          </p>
        )}
      </section>
      <div className="flex min-w-0 flex-col gap-5">
        {change.isPending ? (
          <Loading />
        ) : change.error ? (
          <ErrorNotice error={change.error} friendly={AGREEMENT_ERROR} />
        ) : (
          <PriceChangeDecisionPanel change={change.data} selfReason={SELF} />
        )}
      </div>
    </div>
  );
}

function Requests({ agreement: a }: { agreement: Agreement }) {
  return (
    <section aria-labelledby="requests-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="requests-heading" className="text-xl font-bold">
        Requests
      </h2>
      <ul className="mt-3 flex flex-col divide-y divide-line">
        {a.changes.map((c) => (
          <li key={c.id} className="flex flex-wrap items-center justify-between gap-2 py-2.5">
            <div className="min-w-0">
              <Link
                to="/products/price-changes/$priceChangeId"
                params={{ priceChangeId: c.id }}
                className="font-semibold"
              >
                {priceChangeNumber(c.number)}
              </Link>{" "}
              <span className="text-sm text-ink-subtle">
                · {c.line_count} {c.line_count === 1 ? "price" : "prices"} from{" "}
                {formatDate(c.effective_from)} · {c.created_by_name ?? "someone"},{" "}
                {formatDateTime(c.created_at)}
              </span>
              <p className="text-sm break-words">{c.reason}</p>
              {c.below_minimum_overridden && (
                <p className="text-xs font-semibold text-warning">
                  Approved below the minimum markup (override)
                </p>
              )}
            </div>
            <span className={clsx("chip px-2.5 py-0.5 text-xs", CHANGE_STATUS_TONE[c.status])}>
              {CHANGE_STATUS_LABEL[c.status]}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
