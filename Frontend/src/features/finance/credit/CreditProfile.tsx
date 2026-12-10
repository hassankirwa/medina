//! Credit profile (design F10b, replacing CR2's placeholders; plan `finance` phase 8.7): for a
//! customer on the ledger, exposure, payment behaviour over 12 months, the credit rules with
//! what each finds now, the suggested limit (a suggestion only: a change goes through a limit
//! request), the release form for a hold, and the hold history with who or which rule changed
//! it. Shown on the customer's Credit tab and as Finance → Credit control's drill-down.
//! Status changes go through the Customers command only (one writer, BD-56).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Bot, History, ShieldAlert, Sparkles, TrendingUp } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useSetCustomerStatus, useCustomer, type Customer } from "../../customers/api";
import { kes, creditAccess } from "../../customers/credit";
import { LimitRequestDialog } from "../../customers/CustomerCredit";
import { CUSTOMER_ERROR, customerAccess } from "../../customers/labels";
import { StaleNotice } from "../../customers/StaleNotice";
import { AutoHoldBadge } from "../../customers/CustomerChip";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDate } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { CreditNav } from "./CreditNav";
import { useCreditChanged, useCreditProfile } from "./creditApi";
import {
  CREDIT_ERROR,
  PROMISE_STATUS_LABEL,
  PROMISE_STATUS_TONE,
  RULE_LABEL,
  RULE_STATE_LABEL,
  RULE_STATE_TONE,
  SOURCE_LABEL,
  STATUS_WORD,
  creditControlAccess,
  isAutoHold,
  ruleStates,
  suggestionText,
  type CreditProfile,
} from "./creditControl";

const METHOD: Record<string, string> = {
  mpesa: "M-Pesa",
  bank_transfer: "Bank transfer",
  cheque: "Cheque",
  cash: "Cash",
};

/** The panel on the customer's Credit tab and the drill-down page. */
export function CreditProfilePanel({ customer: c }: { customer: Customer }) {
  const me = useCurrentMe();
  const profile = useCreditProfile(c.id);
  const credit = creditAccess(me);
  const [requesting, setRequesting] = useState<string | null>(null);

  if (profile.isPending) return <Loading label="Loading the credit profile…" />;
  if (profile.error) return <ErrorNotice error={profile.error} friendly={CREDIT_ERROR} />;
  const p = profile.data;
  const s = p.suggestion;
  const suggested = s?.kind === "limit" && s.amount ? s.amount : null;
  const canRequest =
    credit.manage &&
    !c.credit.pending_limit_request &&
    c.customer_type !== "walk_in" &&
    suggested != null &&
    suggested !== (c.credit.credit_limit ?? null);

  return (
    <div className="flex flex-col gap-5">
      {isAutoHold(p) && <AutoHoldNotice profile={p} />}
      <div className="grid gap-5 lg:grid-cols-2">
        <Exposure profile={p} />
        <Behaviour profile={p} />
      </div>
      <Rules profile={p} />
      <section aria-labelledby="suggested-heading" className="glass px-5 py-5 sm:px-7">
        <div className="flex flex-wrap items-start justify-between gap-3">
          <h2 id="suggested-heading" className="flex items-center gap-2 text-xl font-bold">
            <Sparkles aria-hidden className="size-5 text-brand-600" /> Suggested limit
          </h2>
          {canRequest && (
            <button
              type="button"
              className="btn btn-outline"
              onClick={() => setRequesting(suggested)}
            >
              Request limit change
            </button>
          )}
        </div>
        {suggested && (
          <p className="mt-2 text-2xl font-extrabold tabular-nums" data-testid="suggested-limit">
            {kes(suggested)}
          </p>
        )}
        <p className="mt-1 text-sm">{suggestionText(s)}</p>
        <p className="mt-1 text-sm text-ink-subtle">
          Suggestion only; the current limit{" "}
          {c.credit.credit_limit ? kes(c.credit.credit_limit) : "(cash only)"} stays until someone
          requests a change and a director approves it.
        </p>
      </section>
      {p.status === "on_hold" && customerAccess(me).hold(c.home_branch_id ?? null) && (
        <ReleaseForm customer={c} profile={p} />
      )}
      <HoldHistory profile={p} />
      {requesting && (
        <LimitRequestDialog
          customer={c}
          initial={{
            requested_limit: requesting,
            reason: `Suggested limit from the credit profile (${p.as_of}): ${suggestionText(s)}`,
          }}
          onClose={() => setRequesting(null)}
        />
      )}
    </div>
  );
}

function AutoHoldNotice({ profile: p }: { profile: CreditProfile }) {
  const fired = p.history.find((h) => h.source === "credit_rule" && h.to_status === "on_hold");
  const others = (p.rules?.holds ?? []).slice(1);
  return (
    <section
      aria-label="Auto-hold"
      className="flex items-start gap-3 rounded-card border border-danger/30 bg-danger-50 px-5 py-4"
    >
      <ShieldAlert aria-hidden className="mt-0.5 size-5 shrink-0 text-danger" />
      <div className="min-w-0 text-sm">
        <p className="font-bold text-danger">
          Auto-hold fired{fired ? ` · ${formatDateTime(fired.changed_at)}` : ""}
        </p>
        <p className="mt-1 text-ink">{p.status_reason ?? fired?.reason}</p>
        {others.length > 0 && (
          <p className="mt-1 text-ink-subtle">
            Also true now: {others.map((f) => f.text).join("; ")}.
          </p>
        )}
      </div>
    </section>
  );
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex flex-wrap justify-between gap-x-4 gap-y-1 py-1.5 text-sm">
      <dt className="text-ink-subtle">{label}</dt>
      <dd className="text-right font-semibold tabular-nums">{children}</dd>
    </div>
  );
}

function Exposure({ profile: p }: { profile: CreditProfile }) {
  const x = p.exposure;
  return (
    <section aria-labelledby="exposure-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="exposure-heading" className="flex items-center gap-2 text-xl font-bold">
        <TrendingUp aria-hidden className="size-5 text-brand-600" /> Exposure
      </h2>
      <dl className="mt-3 divide-y divide-line">
        <Row label="Balance">{kes(x.balance ?? "0.00")}</Row>
        <Row label="Open orders">{amount(x.open_orders)}</Row>
        <Row label="Used">
          {amount(x.used)}
          {x.credit_limit ? ` of ${amount(x.credit_limit)}` : " · cash only"}
          {x.used_percent ? ` · ${x.used_percent}%` : ""}
        </Row>
        <Row label="Overdue">
          <span className={x.overdue !== "0.00" ? "text-warning" : undefined}>
            {kes(x.overdue)}
          </span>
        </Row>
      </dl>
      <p className="mt-2 text-xs text-ink-subtle">
        From posted invoices&apos; balance due on {formatDate(p.as_of)}.
      </p>
    </section>
  );
}

function Behaviour({ profile: p }: { profile: CreditProfile }) {
  const b = p.behaviour;
  const last = b.last_payment;
  return (
    <section aria-labelledby="behaviour-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="behaviour-heading" className="text-xl font-bold">
        Payment behaviour
      </h2>
      <dl className="mt-3 divide-y divide-line">
        <Row label="Average days to pay">
          {b.average_days_to_pay != null ? `${b.average_days_to_pay} days` : "—"}
          {b.terms_days != null ? ` · terms ${b.terms_days}` : " · cash"}
        </Row>
        <Row label={`Paid late (${b.months_of_history} months)`}>
          {b.paid_late} of {b.invoices_due} invoices
        </Row>
        <Row label="Invoiced (12 months)">{amount(b.invoiced)}</Row>
        <Row label="Oldest overdue">
          {b.oldest_overdue
            ? `${b.oldest_overdue.document} · ${b.oldest_overdue.days} days · ${amount(b.oldest_overdue.balance_due)}`
            : "—"}
        </Row>
        <Row label="Last payment">
          {last ? (
            <>
              {METHOD[last.method] ?? last.method} {amount(last.amount)} · {formatDate(last.date)}
              {last.bounced_at && (
                <span className="block text-danger">bounced {formatDate(last.bounced_at)}</span>
              )}
            </>
          ) : (
            "—"
          )}
        </Row>
        <Row label="Promise to pay">
          {b.promise ? (
            <span className="inline-flex flex-wrap items-center justify-end gap-2">
              {amount(b.promise.amount)} by {formatDate(b.promise.due_on)}
              <Pill tone={PROMISE_STATUS_TONE[b.promise.status]}>
                {PROMISE_STATUS_LABEL[b.promise.status]}
              </Pill>
            </span>
          ) : (
            "—"
          )}
        </Row>
      </dl>
    </section>
  );
}

function Rules({ profile: p }: { profile: CreditProfile }) {
  const states = ruleStates(p.rules);
  return (
    <section aria-labelledby="rules-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="rules-heading" className="flex items-center gap-2 text-xl font-bold">
        <Bot aria-hidden className="size-5 text-brand-600" /> Auto-hold rules
      </h2>
      {p.rules ? (
        <p className="mt-1 text-sm text-ink-subtle">
          Last checked {formatDateTime(p.rules.evaluated_at)}.
          {p.rules.exempt && " This customer is exempt: no rule applies."}
        </p>
      ) : (
        <p className="mt-1 text-sm text-ink-subtle">
          The rules have not run for this customer yet.
        </p>
      )}
      <div className="relative mt-3 overflow-x-auto">
        <table className="w-full min-w-[32rem] border-collapse text-sm">
          <caption className="sr-only">Credit rules and what each finds now</caption>
          <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
            <tr className="text-left">
              <th scope="col" className="px-3 py-2">
                Auto-hold rule
              </th>
              <th scope="col" className="px-3 py-2">
                Now
              </th>
              <th scope="col" className="px-3 py-2">
                <span className="sr-only">State</span>
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {states.map((r) => (
              <tr key={r.rule}>
                <th scope="row" className="px-3 py-2 text-left font-semibold">
                  {RULE_LABEL[r.rule]}
                </th>
                <td className="px-3 py-2">{r.finding?.text ?? "—"}</td>
                <td className="px-3 py-2">
                  <Pill tone={RULE_STATE_TONE[r.state]}>{RULE_STATE_LABEL[r.state]}</Pill>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function ReleaseForm({ customer: c, profile: p }: { customer: Customer; profile: CreditProfile }) {
  const change = useSetCustomerStatus(c.id);
  const changed = useCreditChanged();
  const [reason, setReason] = useState("");
  const [missing, setMissing] = useState(false);
  const stale = change.error?.code === "VERSION_CONFLICT";
  const byRule = p.status_source === "credit_rule";
  return (
    <section aria-labelledby="release-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="release-heading" className="text-xl font-bold">
        Release hold
      </h2>
      <form
        className="mt-3 flex flex-col gap-3"
        onSubmit={(e) => {
          e.preventDefault();
          if (!reason.trim()) {
            setMissing(true);
            return;
          }
          change.mutate(
            { status: "active", reason: reason.trim(), expected_version: c.version },
            {
              onSuccess: () => {
                setReason("");
                changed();
              },
            },
          );
        }}
      >
        <Field
          label="Reason (required)"
          error={missing ? "Give a reason." : undefined}
          hint={
            byRule
              ? "Releasing doesn't clear the rules. Within the grace days only a new fact holds the customer again."
              : undefined
          }
        >
          {(f) => (
            <textarea
              {...f}
              className={clsx(inputClass, "min-h-20 py-2")}
              maxLength={500}
              value={reason}
              onChange={(e) => {
                setReason(e.target.value);
                setMissing(false);
              }}
            />
          )}
        </Field>
        {stale ? (
          <StaleNotice onReload={changed} />
        ) : (
          <ErrorNotice error={change.error} friendly={CUSTOMER_ERROR} />
        )}
        <div className="flex justify-end">
          <button type="submit" className="btn btn-primary" disabled={change.isPending}>
            {change.isPending && <Spinner className="size-5" />} Release hold
          </button>
        </div>
      </form>
    </section>
  );
}

function HoldHistory({ profile: p }: { profile: CreditProfile }) {
  return (
    <section aria-labelledby="hold-history-heading" className="glass px-5 py-5 sm:px-7">
      <h2 id="hold-history-heading" className="flex items-center gap-2 text-xl font-bold">
        <History aria-hidden className="size-5 text-brand-600" /> Hold history
      </h2>
      {p.history.length === 0 ? (
        <p className="mt-2 text-sm text-ink-subtle">No status changes yet.</p>
      ) : (
        <ul aria-label="Hold history" className="mt-3 flex flex-col divide-y divide-line">
          {p.history.map((h, i) => (
            <li key={`${h.changed_at}-${i}`} className="flex flex-col gap-1 py-2 text-sm">
              <div className="flex flex-wrap items-center gap-2">
                <span className="font-semibold">
                  {STATUS_WORD[h.from_status] ?? h.from_status} →{" "}
                  {STATUS_WORD[h.to_status] ?? h.to_status}
                </span>
                <Pill
                  tone={
                    h.source === "credit_rule"
                      ? "bg-violet-50 text-violet-700"
                      : "bg-line/60 text-ink-muted"
                  }
                >
                  {SOURCE_LABEL[h.source] ?? h.source}
                </Pill>
                <span className="text-ink-subtle">
                  {formatDateTime(h.changed_at)} · {h.source === "credit_rule" ? "System" : h.by}
                </span>
              </div>
              <p>{h.reason}</p>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** Finance → Credit control → a customer's credit profile (F10b drill-down). */
export function CreditProfilePage({ customerId }: { customerId: string }) {
  const me = useCurrentMe();
  const access = creditControlAccess(me);
  const customer = useCustomer(customerId, access.read);
  const name = customer.data?.name ?? "Customer";
  return (
    <FinanceShell
      tab="credit"
      crumbs={[{ label: "Credit control", to: "/finance/ageing" }, { label: name }]}
    >
      {!access.read ? (
        <NoAccess what="credit profiles" />
      ) : (
        <div className="mx-auto flex max-w-6xl flex-col gap-5">
          <CreditNav active="profile" />
          {customer.isPending ? (
            <Loading />
          ) : customer.error ? (
            <ErrorNotice error={customer.error} friendly={CREDIT_ERROR} />
          ) : (
            <>
              <header className="flex flex-wrap items-end justify-between gap-3">
                <div className="min-w-0">
                  <div className="flex flex-wrap items-center gap-2">
                    <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
                      {customer.data.name} · credit
                    </h1>
                    <Pill
                      tone={
                        customer.data.status === "active"
                          ? "bg-success-50 text-success"
                          : customer.data.status === "blocked"
                            ? "bg-danger-50 text-danger"
                            : "bg-warning-50 text-warning"
                      }
                    >
                      {STATUS_WORD[customer.data.status]}
                    </Pill>
                    {isAutoHold(customer.data) && <AutoHoldBadge />}
                  </div>
                  <p className="mt-1 text-ink-subtle">
                    {customer.data.code}
                    {customer.data.credit.credit_limit
                      ? ` · Limit ${kes(customer.data.credit.credit_limit)}`
                      : " · Cash only"}
                    {customer.data.home_branch_name ? ` · ${customer.data.home_branch_name}` : ""}
                  </p>
                </div>
                <Link
                  to="/customers/$customerId"
                  params={{ customerId }}
                  search={{ tab: "credit" }}
                  className="btn btn-outline"
                >
                  Open customer
                </Link>
              </header>
              <CreditProfilePanel customer={customer.data} />
            </>
          )}
        </div>
      )}
    </FinanceShell>
  );
}
