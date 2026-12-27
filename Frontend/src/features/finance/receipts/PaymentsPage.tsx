//! Finance → Payments (design F6; plan `finance` phase 5.3): every receipt newest first with
//! its customer, method and reference, amount, what is allocated and what is on account. A
//! drawer opens one payment: the invoices it is matched to, the entry it posted (Accounting
//! panel), and finance's two corrections: re-allocate (unmatch, then match again) and reverse
//! (a reason, a mirror entry; the invoices it paid open again, as for a bounced cheque).

import * as RadixDialog from "@radix-ui/react-dialog";
import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ExternalLink, Plus, Receipt, RotateCcw, Shuffle, X } from "lucide-react";
import { useMemo, useState, type FormEvent } from "react";
import { ApiError, type Schemas } from "../../../api/client";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { formatDate, localToday } from "../../products/stockLabels";
import { useEntry } from "../api";
import { amount, type Entry } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { AccountingPanel, PaymentPill, ReceiptsNav } from "./parts";
import {
  METHODS,
  METHOD_LABEL,
  PAYMENT_ERROR,
  PAYMENT_STATUSES,
  PAYMENT_STATUS_LABEL,
  allocationsOf,
  checkAllocation,
  cents,
  paymentAccess,
  plus,
  type PreviewLine,
} from "./payments";
import {
  useCustomerOpen,
  usePayment,
  usePayments,
  useReallocatePayment,
  useReversePayment,
  type OpenInvoice,
  type Payment,
  type PaymentMethod,
  type PaymentStatus,
} from "./paymentsApi";

export interface PaymentsSearch {
  search?: string;
  method?: PaymentMethod;
  status?: PaymentStatus;
  branch?: string;
  from?: string;
  to?: string;
  after?: string;
  /** The payment open in the drawer. */
  payment?: string;
}

export function PaymentsPage(search: PaymentsSearch) {
  const me = useCurrentMe();
  const access = paymentAccess(me);
  const navigate = useNavigate();
  const [q, setQ] = useState(search.search ?? "");
  const list = usePayments(
    {
      search: search.search,
      method: search.method,
      status: search.status,
      branch_id: search.branch,
      from: search.from,
      to: search.to,
      after: search.after,
    },
    access.read,
  );
  const go = (next: Partial<PaymentsSearch>) =>
    void navigate({ to: "/finance/payments", search: { ...search, ...next }, replace: true });
  const items = list.data?.items ?? [];
  const filtered = !!(
    search.search ||
    search.method ||
    search.status ||
    search.branch ||
    search.from ||
    search.to
  );

  return (
    <FinanceShell tab="payments" crumbs={[{ label: "Payments" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <ReceiptsNav current="payments" />
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Payments</h1>
            <p className="mt-1 max-w-3xl text-ink-subtle">
              Money received from customers, newest first. Each payment is matched to invoices; what
              is left stays on account.
            </p>
          </div>
          {access.manage && (
            <Link to="/finance/payments/new" className="btn btn-primary">
              <Plus aria-hidden className="size-5" /> Record payment
            </Link>
          )}
        </header>

        <form
          role="search"
          className="glass grid gap-3 px-5 py-4 sm:grid-cols-2 sm:px-7 lg:grid-cols-6"
          onSubmit={(e) => {
            e.preventDefault();
            go({ search: q.trim() || undefined, after: undefined });
          }}
        >
          <Field label="Search" className="lg:col-span-2">
            {(p) => (
              <input
                {...p}
                type="search"
                className={inputClass}
                placeholder="Receipt, reference or customer"
                value={q}
                onChange={(e) => setQ(e.target.value)}
                onBlur={() => go({ search: q.trim() || undefined, after: undefined })}
              />
            )}
          </Field>
          <SelectField
            label="Method"
            value={search.method ?? ""}
            placeholder="All methods"
            options={METHODS.map((m) => ({ value: m, label: METHOD_LABEL[m] }))}
            onChange={(v) =>
              go({ method: (v || undefined) as PaymentMethod | undefined, after: undefined })
            }
          />
          <SelectField
            label="Status"
            value={search.status ?? ""}
            placeholder="All statuses"
            options={PAYMENT_STATUSES.map((s) => ({ value: s, label: PAYMENT_STATUS_LABEL[s] }))}
            onChange={(v) =>
              go({ status: (v || undefined) as PaymentStatus | undefined, after: undefined })
            }
          />
          <SelectField
            label="Branch"
            value={search.branch ?? ""}
            placeholder="All branches"
            options={me.branches.map((b) => ({ value: b.branch.id, label: b.branch.name }))}
            onChange={(v) => go({ branch: v || undefined, after: undefined })}
          />
          <div className="grid grid-cols-2 gap-2">
            <Field label="From">
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={search.from ?? ""}
                  onChange={(e) => go({ from: e.target.value || undefined, after: undefined })}
                />
              )}
            </Field>
            <Field label="To">
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={search.to ?? ""}
                  onChange={(e) => go({ to: e.target.value || undefined, after: undefined })}
                />
              )}
            </Field>
          </div>
        </form>

        <section aria-labelledby="payments-heading" className="glass px-5 py-5 sm:px-7">
          <h2 id="payments-heading" className="flex items-center gap-2 text-xl font-bold">
            <Receipt aria-hidden className="size-5 text-brand-600" /> Receipts
          </h2>
          {list.isPending ? (
            <Loading />
          ) : list.error ? (
            <ErrorNotice error={list.error} className="mt-3" friendly={PAYMENT_ERROR} />
          ) : items.length === 0 ? (
            <p className="mt-3">
              {filtered ? "No payments match these filters." : "No payments recorded yet."}
            </p>
          ) : (
            <>
              <PaymentTable items={items} search={search} />
              {(search.after || list.data?.next_cursor) && (
                <nav aria-label="Pages" className="mt-4 flex flex-wrap gap-2">
                  {search.after && (
                    <button
                      type="button"
                      className="btn btn-outline"
                      onClick={() => go({ after: undefined })}
                    >
                      Newest payments
                    </button>
                  )}
                  {list.data?.next_cursor && (
                    <button
                      type="button"
                      className="btn btn-outline"
                      onClick={() => go({ after: list.data.next_cursor ?? undefined })}
                    >
                      Older payments
                    </button>
                  )}
                </nav>
              )}
            </>
          )}
        </section>
      </div>
      {search.payment && (
        <PaymentDrawer
          key={search.payment}
          id={search.payment}
          onClose={() => go({ payment: undefined })}
        />
      )}
    </FinanceShell>
  );
}

function reference(p: Payment): string {
  if (!p.reference) return "—";
  return p.cheque_bank ? `${p.reference} · ${p.cheque_bank}` : p.reference;
}

function PaymentTable({ items, search }: { items: Payment[]; search: PaymentsSearch }) {
  const current = search.payment;
  const th = "px-3 py-2";
  return (
    <div className="mt-4 overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[60rem] border-collapse text-sm">
        <caption className="sr-only">Payments, newest first</caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr className="text-left">
            {["Receipt", "Date", "Customer", "Method", "Reference"].map((h) => (
              <th key={h} scope="col" className={th}>
                {h}
              </th>
            ))}
            {["Amount", "Allocated", "On account"].map((h) => (
              <th key={h} scope="col" className={clsx(th, "text-right")}>
                {h}
              </th>
            ))}
            {["Branch", "Recorded by", "Status"].map((h) => (
              <th key={h} scope="col" className={th}>
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {items.map((p) => (
            <tr
              key={p.id}
              className={clsx("align-top hover:bg-brand-50/40", p.id === current && "bg-brand-50")}
            >
              <td className="px-3 py-2.5 whitespace-nowrap">
                <Link
                  to="/finance/payments"
                  search={{ ...search, payment: p.id }}
                  className="font-semibold tabular-nums"
                >
                  {p.code}
                </Link>
              </td>
              <td className="px-3 py-2.5 whitespace-nowrap">{formatDate(p.date)}</td>
              <td className="px-3 py-2.5">{p.customer_name}</td>
              <td className="px-3 py-2.5 whitespace-nowrap">
                {METHOD_LABEL[p.method]}
                {p.at_counter && (
                  <span className="block text-xs text-ink-subtle">at the counter</span>
                )}
              </td>
              <td className="px-3 py-2.5 font-mono text-xs whitespace-nowrap">{reference(p)}</td>
              <td className="px-3 py-2.5 text-right tabular-nums">{amount(p.amount)}</td>
              <td className="px-3 py-2.5 text-right tabular-nums">{amount(p.allocated)}</td>
              <td className="px-3 py-2.5 text-right tabular-nums">
                {cents(p.on_account) > 0n ? amount(p.on_account) : "—"}
              </td>
              <td className="px-3 py-2.5">{p.branch_name}</td>
              <td className="px-3 py-2.5">{p.recorded_by_name}</td>
              <td className="px-3 py-2.5">
                <PaymentPill status={p.status} />
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

// ---- the drawer ----

function PaymentDrawer({ id, onClose }: { id: string; onClose: () => void }) {
  const payment = usePayment(id);
  const title = payment.data ? `${payment.data.code} · ${payment.data.customer_name}` : "Payment";
  return (
    <RadixDialog.Root open onOpenChange={(o) => !o && onClose()}>
      <RadixDialog.Portal>
        <RadixDialog.Overlay className="fixed inset-0 z-40 bg-ink/30 backdrop-blur-[2px]" />
        <RadixDialog.Content
          aria-describedby={undefined}
          className="fixed inset-x-0 bottom-0 z-50 flex max-h-[92dvh] flex-col overflow-y-auto rounded-t-3xl bg-surface shadow-card sm:inset-y-0 sm:right-0 sm:left-auto sm:max-h-none sm:w-full sm:max-w-2xl sm:rounded-none sm:rounded-l-card"
        >
          <div className="sticky top-0 z-10 flex items-start justify-between gap-3 border-b border-line bg-white px-5 py-4">
            <RadixDialog.Title className="min-w-0 text-xl font-bold break-words">
              {title}
            </RadixDialog.Title>
            <RadixDialog.Close className="btn btn-ghost -mr-3 px-3" aria-label="Close">
              <X className="size-5" />
            </RadixDialog.Close>
          </div>
          <div className="flex flex-col gap-4 p-5">
            {payment.isPending ? (
              <Loading />
            ) : payment.error ? (
              <ErrorNotice error={payment.error} friendly={PAYMENT_ERROR} />
            ) : (
              <PaymentDetail key={payment.data.version} payment={payment.data} />
            )}
          </div>
        </RadixDialog.Content>
      </RadixDialog.Portal>
    </RadixDialog.Root>
  );
}

function PaymentDetail({ payment: p }: { payment: Payment }) {
  const access = paymentAccess(useCurrentMe());
  const [dialog, setDialog] = useState<"reallocate" | "reverse" | null>(null);
  const reversed = p.status === "reversed";
  const facts: Array<[string, string]> = [
    ["Customer", `${p.customer_name} · ${p.customer_code}`],
    ["Method", `${METHOD_LABEL[p.method]}${p.reference ? ` · ${reference(p)}` : ""}`],
    ["Date", formatDate(p.date)],
    ["Amount", `KES ${amount(p.amount)}`],
    ...(p.withholding
      ? ([
          [
            "Withholding certificate",
            `${p.withholding.number} · ${formatDate(p.withholding.date)} · KES ${amount(p.withholding.amount)}`,
          ],
        ] as Array<[string, string]>)
      : []),
    ["Allocated", `KES ${amount(p.allocated)}`],
    ["On account", amount(p.on_account)],
    ...(cents(p.refunded) > 0n
      ? ([["Refunded", `KES ${amount(p.refunded)}`]] as Array<[string, string]>)
      : []),
    ["Branch", `${p.branch_name}${p.at_counter ? " · at the counter" : ""}`],
    ["Recorded by", `${p.recorded_by_name}, ${formatDateTime(p.recorded_at)}`],
    ...(p.paid_by ? ([["Paid by", p.paid_by]] as Array<[string, string]>) : []),
    ...(p.note ? ([["Note", p.note]] as Array<[string, string]>) : []),
  ];
  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <PaymentPill status={p.status} />
        <span className="text-sm text-ink-subtle">{p.journal_name}</span>
      </div>
      <dl className="glass grid gap-x-6 gap-y-2 px-5 py-4 text-sm sm:grid-cols-[minmax(9rem,auto)_1fr]">
        {facts.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-ink-subtle">{k}</dt>
            <dd className="font-semibold break-words">{v}</dd>
          </div>
        ))}
      </dl>

      {reversed && (
        <p role="status" className="rounded-control bg-line/50 px-4 py-3 text-sm">
          Reversed by {p.reversed_by_name}
          {p.reversal_kind === "bounced"
            ? " (bounced cheque)"
            : p.reversal_kind === "entered_in_error"
              ? " (entered in error)"
              : ""}
          {p.reversed_at && `, ${formatDateTime(p.reversed_at)}`}: {p.reverse_reason}
          {p.reversal_entry_id && (
            <>
              {" "}
              (
              <Link
                to="/finance/journals/$entryId"
                params={{ entryId: p.reversal_entry_id }}
                className="font-semibold"
              >
                {p.reversal_entry_code}
              </Link>
              )
            </>
          )}
          . The invoices it paid are open again.
        </p>
      )}

      <section aria-labelledby="matched-heading" className="glass px-5 py-4">
        <h3 id="matched-heading" className="text-lg font-bold">
          Matched to
        </h3>
        {p.matches.length === 0 ? (
          <p className="mt-2 text-sm text-ink-subtle">
            {reversed
              ? "Nothing: the payment is reversed."
              : "No invoice yet: the whole payment is on account."}
          </p>
        ) : (
          <table className="mt-2 w-full text-sm">
            <caption className="sr-only">Invoices this payment is matched to</caption>
            <thead className="text-left text-xs text-ink-subtle">
              <tr>
                <th scope="col" className="py-1">
                  Invoice
                </th>
                <th scope="col" className="py-1">
                  Invoice date
                </th>
                <th scope="col" className="py-1 text-right">
                  Amount
                </th>
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {p.matches.map((m) => (
                <tr key={m.id}>
                  <td className="py-1.5 font-semibold">{m.document}</td>
                  <td className="py-1.5">{formatDate(m.invoice_date)}</td>
                  <td className="py-1.5 text-right tabular-nums">{amount(m.amount)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <PostedEntry payment={p} />

      {access.manage && !reversed && (
        <div className="flex flex-col gap-2">
          <div className="flex flex-wrap gap-2">
            <button
              type="button"
              className="btn btn-outline"
              onClick={() => setDialog("reallocate")}
            >
              <Shuffle aria-hidden className="size-4" /> Re-allocate
            </button>
            <button
              type="button"
              className="btn btn-outline text-danger"
              onClick={() => setDialog("reverse")}
            >
              <RotateCcw aria-hidden className="size-4" /> Reverse…
            </button>
          </div>
          <p className="text-xs text-ink-subtle">
            Re-allocate unmatches, then matches again. Reverse needs a reason and posts a mirror
            entry; the invoices it paid open again.
          </p>
        </div>
      )}
      {dialog === "reallocate" && <ReallocateDialog payment={p} onClose={() => setDialog(null)} />}
      {dialog === "reverse" && <ReverseDialog payment={p} onClose={() => setDialog(null)} />}
    </>
  );
}

function PostedEntry({ payment: p }: { payment: Payment }) {
  const entry = useEntry(p.entry_id);
  return (
    <div className="flex flex-col gap-2">
      {entry.isPending ? (
        <Loading />
      ) : entry.error ? (
        <ErrorNotice error={entry.error} friendly={PAYMENT_ERROR} />
      ) : (
        <AccountingPanel
          status={entry.data.status === "reversed" ? "Reversed" : "Posted"}
          facts={[
            ["Entry", entry.data.code],
            ["Posting date", formatDate(entry.data.entry_date)],
            ["Journal", entry.data.journal_name],
          ]}
          lines={entryLines(entry.data)}
        />
      )}
      <Link
        to="/finance/journals/$entryId"
        params={{ entryId: p.entry_id }}
        className="inline-flex items-center gap-1 self-start text-sm font-semibold"
      >
        Open entry {p.entry_code} <ExternalLink aria-hidden className="size-4" />
      </Link>
    </div>
  );
}

function entryLines(e: Entry): PreviewLine[] {
  return e.lines.map((l) => {
    const matched = l.matches.filter((m) => !m.undone_at).length;
    const full = l.balance_due != null && cents(l.balance_due) === 0n;
    return {
      account: `${l.account_code} ${l.account_name}`,
      partner: l.partner_name ?? null,
      note:
        l.balance_due == null
          ? null
          : full
            ? matched > 0
              ? "matched in full"
              : null
            : matched > 0
              ? `${amount(l.balance_due)} still open`
              : "open",
      debit: l.side === "debit" ? l.amount : null,
      credit: l.side === "credit" ? l.amount : null,
    };
  });
}

// ---- re-allocate ----

function ReallocateDialog({ payment: p, onClose }: { payment: Payment; onClose: () => void }) {
  const open = useCustomerOpen(p.customer_id);
  const reallocate = useReallocatePayment();
  const intent = useIdempotencyKey();
  // What was refunded has left: `allocated` never counts it.
  const total = plus(p.allocated, p.on_account);
  // What each invoice could take: what it owes now plus what this payment already pays on it.
  const invoices: OpenInvoice[] = useMemo(() => {
    const list = (open.data?.invoices ?? []).map((i) => ({ ...i }));
    for (const m of p.matches) {
      const i = list.find((x) => x.line_id === m.invoice_line_id);
      if (i) i.balance_due = plus(i.balance_due, m.amount);
      else
        list.push({
          line_id: m.invoice_line_id,
          entry_id: "",
          document: m.document,
          date: m.invoice_date,
          due_date: null,
          amount: m.amount,
          balance_due: m.amount,
        });
    }
    return list;
  }, [open.data, p.matches]);
  const [typed, setTyped] = useState<Record<string, string>>(() =>
    Object.fromEntries(p.matches.map((m) => [m.invoice_line_id, m.amount])),
  );
  const [reason, setReason] = useState("");
  const check = checkAllocation(total, invoices, typed);
  const blocked = check.over || Object.keys(check.errors).length > 0;

  const send = (oldest: boolean) =>
    reallocate.mutate(
      {
        id: p.id,
        key: intent.key(),
        body: {
          expected_version: p.version,
          allocations: oldest ? null : allocationsOf(invoices, typed),
          reason: reason.trim() || null,
        },
      },
      {
        onSuccess: () => {
          intent.renew();
          onClose();
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) intent.renew();
        },
      },
    );

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Re-allocate ${p.code}`}
      description={`KES ${amount(total)} from ${p.customer_name}. Its matches are undone, then made again as set here.`}
    >
      {open.isPending ? (
        <Loading />
      ) : open.error ? (
        <ErrorNotice error={open.error} friendly={PAYMENT_ERROR} />
      ) : (
        <form
          className="flex flex-col gap-4"
          noValidate
          onSubmit={(e: FormEvent) => {
            e.preventDefault();
            if (!blocked) send(false);
          }}
        >
          {invoices.length === 0 ? (
            <p className="text-sm">
              {p.customer_name} has no open invoice: the payment stays on account.
            </p>
          ) : (
            <ul className="flex flex-col divide-y divide-line rounded-control border border-line bg-white">
              {invoices.map((i) => (
                <li
                  key={i.line_id}
                  className="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
                >
                  <span className="min-w-0">
                    <span className="font-semibold">{i.document}</span>
                    <span className="block text-xs text-ink-subtle">
                      can take {amount(i.balance_due)}
                      {i.due_date && ` · due ${formatDate(i.due_date)}`}
                    </span>
                  </span>
                  <span className="flex flex-col items-end">
                    <input
                      aria-label={`Allocate to ${i.document}`}
                      aria-invalid={check.errors[i.line_id] ? true : undefined}
                      inputMode="decimal"
                      className={clsx(inputClass, "w-32 text-right tabular-nums")}
                      value={typed[i.line_id] ?? ""}
                      placeholder="0.00"
                      onChange={(e) => {
                        setTyped({ ...typed, [i.line_id]: e.target.value });
                        intent.renew();
                      }}
                    />
                    {check.errors[i.line_id] && (
                      <span role="alert" className="text-xs text-danger">
                        {check.errors[i.line_id]}
                      </span>
                    )}
                  </span>
                </li>
              ))}
            </ul>
          )}
          <p className="text-sm">
            Allocated <strong className="tabular-nums">{amount(check.allocated)}</strong> · on
            account <strong className="tabular-nums">{amount(check.onAccount)}</strong>
          </p>
          {check.over && (
            <p role="alert" className="text-sm font-semibold text-danger">
              More than the payment (KES {amount(total)}).
            </p>
          )}
          <Field label="Reason" hint="Optional: kept with the undone matches">
            {(p2) => (
              <input
                {...p2}
                className={inputClass}
                value={reason}
                placeholder="Customer says it paid INV-0205 first"
                onChange={(e) => {
                  setReason(e.target.value);
                  intent.renew();
                }}
              />
            )}
          </Field>
          {reallocate.error && <ErrorNotice error={reallocate.error} friendly={PAYMENT_ERROR} />}
          <div className="flex flex-wrap justify-end gap-2">
            <button type="button" className="btn btn-ghost" onClick={onClose}>
              Cancel
            </button>
            <button
              type="button"
              className="btn btn-outline"
              disabled={reallocate.isPending}
              onClick={() => send(true)}
            >
              Oldest first
            </button>
            <button
              type="submit"
              className="btn btn-primary"
              disabled={reallocate.isPending || blocked}
            >
              {reallocate.isPending ? <Spinner /> : <Shuffle aria-hidden className="size-4" />} Save
              allocation
            </button>
          </div>
        </form>
      )}
    </Dialog>
  );
}

// ---- reverse ----

type ReversalKind = Schemas["PaymentReversalKindDto"];

const REVERSAL_KINDS: [ReversalKind, string, string][] = [
  ["bounced", "Bounced", "Returned unpaid by the bank. Counts for the bounced-cheque credit rule."],
  [
    "entered_in_error",
    "Entered in error",
    "Keyed to the wrong customer or amount. Does not count against the customer.",
  ],
];

function ReverseDialog({ payment: p, onClose }: { payment: Payment; onClose: () => void }) {
  const reverse = useReversePayment();
  const intent = useIdempotencyKey();
  const [date, setDate] = useState(localToday());
  const [reason, setReason] = useState("");
  const [missing, setMissing] = useState(false);
  // A cheque says why: only a bounce counts for the bounced-cheque credit rule.
  const cheque = p.method === "cheque";
  const [kind, setKind] = useState<ReversalKind | null>(null);
  const [kindMissing, setKindMissing] = useState(false);
  const errors =
    reverse.error instanceof ApiError && reverse.error.code === "VALIDATION_FAILED"
      ? fieldErrors(reverse.error.fields)
      : {};
  const paid = p.matches.map((m) => m.document).join(", ");
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Reverse ${p.code}`}
      description={`${METHOD_LABEL[p.method]}${p.reference ? ` ${reference(p)}` : ""} · KES ${amount(p.amount)} · ${p.customer_name}`}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          const noReason = !reason.trim();
          const noKind = cheque && !kind;
          setMissing(noReason);
          setKindMissing(noKind);
          if (noReason || noKind) return;
          reverse.mutate(
            {
              id: p.id,
              key: intent.key(),
              body: {
                expected_version: p.version,
                date,
                reason: reason.trim(),
                kind: cheque ? kind : "entered_in_error",
              },
            },
            {
              onSuccess: () => {
                intent.renew();
                onClose();
              },
              onError: (err) => {
                if (err.status >= 400 && err.status < 500) intent.renew();
              },
            },
          );
        }}
      >
        {cheque && (
          <fieldset className="flex flex-col gap-1">
            <legend className="mb-1 font-semibold text-ink">Why is the cheque reversed?</legend>
            {REVERSAL_KINDS.map(([value, label, hint]) => (
              <label
                key={value}
                className="flex min-h-11 cursor-pointer items-start gap-3 rounded-control px-2 py-2 hover:bg-line/40"
              >
                <input
                  type="radio"
                  name="reversal-kind"
                  className="mt-0.5 size-5 accent-brand-600"
                  checked={kind === value}
                  onChange={() => {
                    setKind(value);
                    setKindMissing(false);
                    intent.renew();
                  }}
                />
                <span>
                  <span className="font-semibold text-ink">{label}</span>
                  <span className="block text-sm text-ink-subtle">{hint}</span>
                </span>
              </label>
            ))}
            {(kindMissing || errors.kind) && (
              <p className="text-sm font-semibold text-danger">
                {kindMissing ? "Choose bounced or entered in error." : errors.kind}
              </p>
            )}
          </fieldset>
        )}
        <Field label="Reason" error={missing ? "Say why the payment is reversed." : errors.reason}>
          {(f) => (
            <textarea
              {...f}
              rows={3}
              maxLength={500}
              className={inputClass}
              value={reason}
              placeholder="Bounced cheque, returned unpaid"
              onChange={(e) => {
                setReason(e.target.value);
                setMissing(false);
                intent.renew();
              }}
            />
          )}
        </Field>
        <Field
          label="Date of the reversal"
          hint="In an open month, not before the payment"
          error={errors.date}
        >
          {(f) => (
            <input
              {...f}
              type="date"
              min={p.date}
              max={localToday()}
              className={inputClass}
              value={date}
              onChange={(e) => {
                setDate(e.target.value);
                intent.renew();
              }}
            />
          )}
        </Field>
        <p className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
          {paid
            ? `Unmatches it and re-opens the invoices it paid (${paid}). `
            : "Nothing is matched to it. "}
          Posts a mirror entry; both stay on record.
        </p>
        {reverse.error &&
          !(reverse.error instanceof ApiError && reverse.error.code === "VALIDATION_FAILED") && (
            <ErrorNotice error={reverse.error} friendly={PAYMENT_ERROR} />
          )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-danger" disabled={reverse.isPending}>
            {reverse.isPending ? <Spinner /> : <RotateCcw aria-hidden className="size-4" />} Reverse
            payment
          </button>
        </div>
      </form>
    </Dialog>
  );
}
