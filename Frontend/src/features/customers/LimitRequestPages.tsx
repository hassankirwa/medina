//! Credit limit requests (plan `sales-customers` phase 2, designs S4b and CR1 "Limit
//! requests"): the list with a status filter in the URL, and one request with its approval.
//! Finance raises a request; a director decides it, never the requester (SELF_APPROVAL). The
//! requester sees a disabled Approve with the reason, and may withdraw while it waits.
//! Rejecting needs a comment. A stale version shows the reload notice.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, ListChecks, Undo2, X } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useCurrentMe } from "../me/MeContext";
import { formatDateTime } from "../products/labels";
import { Facts, Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { useCustomer } from "./api";
import { CreditShell } from "./CreditControlPage";
import { AgeingTable, RequestStatusPill } from "./CustomerCredit";
import { StaleNotice } from "./CustomerPage";
import {
  CREDIT_ERROR,
  creditAccess,
  kes,
  limitChange,
  REQUEST_STATUS_LABEL,
  REQUEST_STATUSES,
  type LimitRequestStatus,
} from "./credit";
import { STATUS_LABEL } from "./labels";
import {
  useDecideLimit,
  useLimitRequest,
  useLimitRequests,
  type Decision,
  type LimitRequest,
} from "./creditApi";

export interface LimitRequestsSearch {
  status?: LimitRequestStatus;
}

export function LimitRequestsPage({ status = "submitted" }: LimitRequestsSearch) {
  const navigate = useNavigate();
  const list = useLimitRequests({ status });
  const items = list.data?.items ?? [];
  return (
    <CreditShell section="requests" crumbs={[{ label: "Limit requests" }]}>
      <header className="min-w-0">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Limit requests</h1>
        <p className="mt-1 text-ink-subtle">
          Finance asks for a new credit limit with a reason; a director approves or rejects it. The
          current limit stays until then.
        </p>
      </header>
      <div role="group" aria-label="Status" className="flex flex-wrap gap-2">
        {REQUEST_STATUSES.map((s) => (
          <button
            key={s}
            type="button"
            aria-pressed={status === s}
            onClick={() =>
              void navigate({
                to: "/customers/credit/requests",
                search: { status: s === "submitted" ? undefined : s },
                replace: true,
              })
            }
            className={clsx(
              "chip border px-3 py-1.5 font-semibold",
              status === s
                ? "border-brand-600 bg-brand-50 text-brand-700"
                : "border-line bg-white text-ink",
            )}
          >
            {REQUEST_STATUS_LABEL[s]}
          </button>
        ))}
      </div>
      <section aria-labelledby="requests-heading" className="glass px-5 py-5 sm:px-7">
        <h2 id="requests-heading" className="flex items-center gap-2 text-xl font-bold">
          <ListChecks aria-hidden className="size-5 text-brand-600" />{" "}
          {REQUEST_STATUS_LABEL[status]}
        </h2>
        {list.isPending ? (
          <Loading />
        ) : list.error ? (
          <ErrorNotice error={list.error} className="mt-3" friendly={CREDIT_ERROR} />
        ) : items.length === 0 ? (
          <p className="mt-3">No requests here.</p>
        ) : (
          <div className="mt-3 overflow-x-auto rounded-control border border-line">
            <table className="w-full min-w-[48rem] border-collapse text-sm">
              <caption className="sr-only">Limit requests, newest first</caption>
              <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
                <tr>
                  <th className="px-3 py-2">Request</th>
                  <th className="px-3 py-2">Customer</th>
                  <th className="px-3 py-2 text-right">Current → requested</th>
                  <th className="px-3 py-2">Requested by</th>
                  <th className="px-3 py-2">Status</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-line">
                {items.map((r) => (
                  <tr key={r.id} className="hover:bg-brand-50/40">
                    <td className="px-3 py-2.5">
                      <Link
                        to="/customers/credit/requests/$requestId"
                        params={{ requestId: r.id }}
                        className="font-semibold"
                      >
                        {r.code}
                      </Link>
                    </td>
                    <td className="px-3 py-2.5">
                      {r.customer_name}
                      <span className="block text-xs text-ink-subtle">
                        {r.customer_code} · {r.home_branch_name ?? "All branches"}
                      </span>
                    </td>
                    <td className="px-3 py-2.5 text-right tabular-nums">
                      {r.current_limit ? kes(r.current_limit) : "Cash only"} →{" "}
                      {kes(r.requested_limit)}
                      <span className="block text-xs text-ink-subtle">
                        {limitChange(r.current_limit, r.requested_limit)}
                      </span>
                    </td>
                    <td className="px-3 py-2.5">
                      {r.requested_by_name}
                      <span className="block text-xs text-ink-subtle">
                        {formatDateTime(r.requested_at)}
                      </span>
                    </td>
                    <td className="px-3 py-2.5">
                      <RequestStatusPill status={r.status} />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </CreditShell>
  );
}

// ------------------------------------------------------------------- one request (S4b)

export function LimitRequestPage({ id }: { id: string }) {
  const request = useLimitRequest(id);
  if (request.isPending) {
    return (
      <CreditShell section="requests" crumbs={[{ label: "Limit request" }]}>
        <Loading />
      </CreditShell>
    );
  }
  if (request.error) {
    return (
      <CreditShell section="requests" crumbs={[{ label: "Limit request" }]}>
        <div className="glass mx-auto w-full max-w-xl space-y-4 px-6 py-6">
          <h1 className="text-xl font-bold">
            {request.error.status === 404 ? "Request not found" : "Couldn't load this request"}
          </h1>
          <ErrorNotice error={request.error} friendly={CREDIT_ERROR} />
          <Link to="/customers/credit/requests" className="btn btn-outline">
            Back to limit requests
          </Link>
        </div>
      </CreditShell>
    );
  }
  const r = request.data;
  return (
    <CreditShell
      section="requests"
      crumbs={[{ label: "Limit requests", to: "/customers/credit/requests" }, { label: r.code }]}
    >
      <RequestView request={r} onReload={() => void request.refetch()} />
    </CreditShell>
  );
}

function RequestView({ request: r, onReload }: { request: LimitRequest; onReload: () => void }) {
  const me = useCurrentMe();
  const access = creditAccess(me);
  const customer = useCustomer(r.customer_id);
  const mine = r.requested_by_id === me.user_id;
  const open = r.status === "submitted";

  return (
    <>
      <header className="glass flex flex-col gap-3 px-5 py-5 sm:px-7">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Credit limit change · {r.customer_name}
          </h1>
          <RequestStatusPill status={r.status} />
        </div>
        <p>
          {r.code} ·{" "}
          <Link
            to="/customers/$customerId"
            params={{ customerId: r.customer_id }}
            search={{ tab: "credit" }}
            className="link"
          >
            {r.customer_code}
          </Link>{" "}
          · {r.home_branch_name ?? "All branches"}
        </p>
      </header>

      <div className="flex flex-wrap items-start gap-5">
        <section
          aria-labelledby="request-heading"
          className="glass min-w-0 flex-[999_1_32rem] px-5 py-5 sm:px-7"
        >
          <h2 id="request-heading" className="text-xl font-bold">
            Request
          </h2>
          <p className="mt-3 text-lg">
            Current <strong>{r.current_limit ? kes(r.current_limit) : "Cash only"}</strong> →
            Requested <strong>{kes(r.requested_limit)}</strong>{" "}
            <span className="text-ink-subtle">
              {limitChange(r.current_limit, r.requested_limit)}
            </span>
          </p>
          <p className="mt-2 italic">“{r.reason}”</p>
          <p className="mt-2 text-sm text-ink-subtle">
            Requested by {r.requested_by_name}
            {mine && " (you)"}, {formatDateTime(r.requested_at)}
            {r.import_run_id && " · opening limit from a customer import"}
          </p>
          {!open && r.decided_by_name && (
            <p className="mt-3 rounded-control bg-surface px-4 py-3 text-sm">
              {REQUEST_STATUS_LABEL[r.status]} by {r.decided_by_name}
              {r.decided_at && `, ${formatDateTime(r.decided_at)}`}
              {r.decision_comment && <span className="block italic">“{r.decision_comment}”</span>}
            </p>
          )}
        </section>

        <aside className="glass min-w-0 flex-[1_1_20rem] px-5 py-5">
          <h2 className="mb-3 text-lg font-bold">Customer now</h2>
          {customer.isPending ? (
            <Loading />
          ) : customer.error ? (
            <ErrorNotice error={customer.error} />
          ) : (
            <>
              <Facts
                rows={[
                  ["Used", kes(customer.data.credit.used)],
                  [
                    "Balance as of",
                    customer.data.credit.balance_as_of
                      ? formatDate(customer.data.credit.balance_as_of)
                      : "No balance recorded",
                  ],
                  ["Overdue now", kes(customer.data.credit.overdue)],
                  ["Status", STATUS_LABEL[customer.data.status]],
                ]}
              />
              {customer.data.credit.ageing && <AgeingTable ageing={customer.data.credit.ageing} />}
              <p className="mt-3 text-xs text-ink-subtle">
                Order history and payment behaviour arrive with sales orders and the finance module.
              </p>
            </>
          )}
        </aside>
      </div>

      {open && (access.approve || mine) && (
        <Decide request={r} mine={mine} canApprove={access.approve} onReload={onReload} />
      )}
    </>
  );
}

function Decide({
  request: r,
  mine,
  canApprove,
  onReload,
}: {
  request: LimitRequest;
  mine: boolean;
  canApprove: boolean;
  onReload: () => void;
}) {
  const decide = useDecideLimit(r.id);
  const [comment, setComment] = useState("");
  const [missing, setMissing] = useState(false);
  const [doing, setDoing] = useState<Decision | null>(null);
  const stale = decide.error?.code === "VERSION_CONFLICT";

  const send = (decision: Decision) => {
    if (decision === "reject" && !comment.trim()) {
      setMissing(true);
      return;
    }
    setDoing(decision);
    decide.mutate({
      decision,
      body: { expected_version: r.version, comment: comment.trim() || null },
    });
  };

  return (
    <section aria-labelledby="decide-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="decide-heading" className="text-xl font-bold">
        Decision
      </h2>
      <Field
        label="Comment"
        hint="Visible to the requester. Required to reject."
        error={missing ? "Give a reason for rejecting." : undefined}
        className="mt-3"
      >
        {(p) => (
          <textarea
            {...p}
            className={clsx(inputClass, "min-h-20 py-2")}
            value={comment}
            maxLength={1000}
            onChange={(e) => {
              setComment(e.target.value);
              setMissing(false);
            }}
          />
        )}
      </Field>
      <div className="mt-3">
        {stale ? (
          <StaleNotice onReload={onReload} />
        ) : (
          <ErrorNotice error={decide.error} friendly={CREDIT_ERROR} />
        )}
      </div>
      <div className="mt-4 flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-end">
        {mine && (
          <p className="text-sm text-ink-subtle sm:mr-auto">
            You created this. Another approver must decide.
          </p>
        )}
        {mine && (
          <button
            type="button"
            className="btn btn-outline"
            disabled={decide.isPending}
            onClick={() => send("withdraw")}
          >
            {decide.isPending && doing === "withdraw" ? (
              <Spinner />
            ) : (
              <Undo2 aria-hidden className="size-4" />
            )}{" "}
            Withdraw
          </button>
        )}
        {(canApprove || mine) && (
          <>
            <button
              type="button"
              className="btn btn-danger-outline"
              disabled={mine || decide.isPending}
              title={mine ? "You created this. Another approver must decide." : undefined}
              onClick={() => send("reject")}
            >
              {decide.isPending && doing === "reject" ? (
                <Spinner />
              ) : (
                <X aria-hidden className="size-4" />
              )}{" "}
              Reject
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={mine || decide.isPending}
              title={mine ? "You created this. Another approver must decide." : undefined}
              onClick={() => send("approve")}
            >
              {decide.isPending && doing === "approve" ? (
                <Spinner />
              ) : (
                <Check aria-hidden className="size-4" />
              )}{" "}
              Approve
            </button>
          </>
        )}
      </div>
    </section>
  );
}
