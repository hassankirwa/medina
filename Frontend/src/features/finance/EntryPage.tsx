//! Finance → Journals → one entry (design J2; plan `finance` phase 2): its lines with what each
//! receivable or payable line still has due, the matches on each line (undone ones kept as
//! history), and the links between an entry and its reversal. Finance may reverse an entry
//! that is not reversed and is not itself a reversal, with a date and a reason. A write-off's
//! entry is reversed from the write-off, which re-opens the invoices; the page links there.

import { Link, useNavigate } from "@tanstack/react-router";
import { ArrowLeftRight, CheckCircle2, RotateCcw, Undo2 } from "lucide-react";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Facts, Loading } from "../products/ProductsShell";
import { formatDate, localToday } from "../products/stockLabels";
import { useEntry, useReverseEntry } from "./api";
import { FINANCE_ERROR, amount, financeAccess, sourceLabel, type Entry } from "./finance";
import { FinanceShell } from "./FinanceShell";
import { EntryStatusPill } from "./JournalsPage";

const DATE_TIME = new Intl.DateTimeFormat("en-GB", {
  day: "2-digit",
  month: "short",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  timeZone: "Africa/Nairobi",
});

function when(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : DATE_TIME.format(d);
}

export function EntryPage({ entryId }: { entryId: string }) {
  const access = financeAccess(useCurrentMe());
  const entry = useEntry(entryId, access.read);
  return (
    <FinanceShell
      tab="journals"
      crumbs={[
        { label: "Journals", to: "/finance/journals" },
        { label: entry.data?.code ?? "Entry" },
      ]}
    >
      {entry.isPending ? (
        <Loading />
      ) : entry.error ? (
        <ErrorNotice error={entry.error} friendly={FINANCE_ERROR} />
      ) : (
        <EntryView entry={entry.data} canReverse={access.manage} />
      )}
    </FinanceShell>
  );
}

function EntryView({ entry, canReverse }: { entry: Entry; canReverse: boolean }) {
  const [reversing, setReversing] = useState(false);
  const debits = entry.lines.filter((l) => l.side === "debit");
  const credits = entry.lines.filter((l) => l.side === "credit");
  // A write-off is reversed from the write-off: it re-opens the invoices and records why.
  const writeOff = entry.source.kind === "write_off";
  const reversible = canReverse && !writeOff && !entry.reversed_by && !entry.reverses;
  const matched = entry.lines.filter((l) => l.matches.length > 0);
  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5">
      <header className="flex flex-wrap items-end justify-between gap-3">
        <div className="min-w-0">
          <h1 className="flex flex-wrap items-center gap-3 text-2xl font-extrabold tracking-tight tabular-nums sm:text-3xl">
            {entry.code} <EntryStatusPill status={entry.status} />
          </h1>
          <p className="mt-1 text-ink-subtle">
            {entry.journal_name} · {sourceLabel(entry)} · KES {amount(entry.total)}
          </p>
          {reversible && (
            <p className="mt-1 text-sm text-ink-subtle">
              Posted entries can't be edited. Reverse it instead.
            </p>
          )}
        </div>
        {reversible && (
          <button type="button" className="btn btn-outline" onClick={() => setReversing(true)}>
            <RotateCcw aria-hidden className="size-5" /> Reverse…
          </button>
        )}
        {canReverse && writeOff && !entry.reversed_by && (
          <Link
            to="/finance/write-offs/$writeOffId"
            params={{ writeOffId: entry.source.id }}
            className="btn btn-outline"
          >
            <RotateCcw aria-hidden className="size-5" /> Reverse from the write-off
          </Link>
        )}
      </header>

      <div className="grid gap-5 lg:grid-cols-[minmax(0,2fr)_minmax(0,1fr)]">
        <div className="flex min-w-0 flex-col gap-5">
          <section aria-labelledby="lines-heading" className="glass px-5 py-5 sm:px-7">
            <h2 id="lines-heading" className="text-xl font-bold">
              Lines
            </h2>
            <div className="mt-4 overflow-x-auto rounded-control border border-line">
              <table className="w-full min-w-[46rem] border-collapse text-sm">
                <caption className="sr-only">Lines of {entry.code}</caption>
                <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
                  <tr className="text-left">
                    <th scope="col" className="px-3 py-2">
                      Account
                    </th>
                    <th scope="col" className="px-3 py-2">
                      Customer / supplier
                    </th>
                    <th scope="col" className="px-3 py-2">
                      Description
                    </th>
                    <th scope="col" className="px-3 py-2">
                      Tax
                    </th>
                    <th scope="col" className="px-3 py-2 text-right">
                      Debit
                    </th>
                    <th scope="col" className="px-3 py-2 text-right">
                      Credit
                    </th>
                    <th scope="col" className="px-3 py-2 text-right">
                      Balance due
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {entry.lines.map((l) => (
                    <tr key={l.id} className="align-top">
                      <td className="px-3 py-2.5">
                        <span className="font-semibold tabular-nums">{l.account_code}</span>
                        <span className="block text-xs text-ink-subtle">{l.account_name}</span>
                      </td>
                      <td className="px-3 py-2.5">{l.partner_name ?? "—"}</td>
                      <td className="px-3 py-2.5">
                        {l.description ?? "—"}
                        {l.due_date && (
                          <span className="block text-xs text-ink-subtle">
                            Due {formatDate(l.due_date)}
                          </span>
                        )}
                      </td>
                      <td className="px-3 py-2.5">{l.tax_code ?? "—"}</td>
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {l.side === "debit" ? amount(l.amount) : ""}
                      </td>
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {l.side === "credit" ? amount(l.amount) : ""}
                      </td>
                      <td className="px-3 py-2.5 text-right tabular-nums">
                        {l.balance_due == null ? "—" : amount(l.balance_due)}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <p className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1 text-sm">
              <span className="flex items-center gap-1.5 font-semibold text-success">
                <CheckCircle2 aria-hidden className="size-4" /> Balanced
              </span>
              <span className="tabular-nums">
                Debit KES {amount(entry.total)} ({debits.length})
              </span>
              <span className="tabular-nums">
                Credit KES {amount(entry.total)} ({credits.length})
              </span>
            </p>
          </section>

          <section aria-labelledby="matches-heading" className="glass px-5 py-5 sm:px-7">
            <h2 id="matches-heading" className="flex items-center gap-2 text-xl font-bold">
              <ArrowLeftRight aria-hidden className="size-5 text-brand-600" /> Matches
            </h2>
            {matched.length === 0 ? (
              <p className="mt-3 text-ink-subtle">Nothing is matched to this entry&apos;s lines.</p>
            ) : (
              <div className="mt-4 overflow-x-auto rounded-control border border-line">
                <table className="w-full min-w-[38rem] border-collapse text-sm">
                  <caption className="sr-only">Matches for each line</caption>
                  <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
                    <tr className="text-left">
                      <th scope="col" className="px-3 py-2">
                        Line
                      </th>
                      <th scope="col" className="px-3 py-2">
                        Matched to
                      </th>
                      <th scope="col" className="px-3 py-2 text-right">
                        Amount
                      </th>
                      <th scope="col" className="px-3 py-2">
                        When
                      </th>
                      <th scope="col" className="px-3 py-2">
                        Now
                      </th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-line">
                    {matched.flatMap((l) =>
                      l.matches.map((m) => (
                        <tr key={`${l.id}-${m.id}`} className="align-top">
                          <td className="px-3 py-2.5">
                            {l.account_code}
                            {l.partner_name ? ` · ${l.partner_name}` : ""}
                          </td>
                          <td className="px-3 py-2.5">
                            <Link
                              to="/finance/journals/$entryId"
                              params={{ entryId: m.other_entry_id }}
                              className="font-semibold tabular-nums"
                            >
                              {m.other_entry_code}
                            </Link>
                          </td>
                          <td className="px-3 py-2.5 text-right tabular-nums">
                            {amount(m.amount)}
                          </td>
                          <td className="px-3 py-2.5 whitespace-nowrap">
                            {formatDate(m.matched_at.slice(0, 10))}
                          </td>
                          <td className="px-3 py-2.5">
                            {m.undone_at ? (
                              <span className="flex items-start gap-1.5 text-ink-subtle">
                                <Undo2 aria-hidden className="mt-0.5 size-4 shrink-0" />
                                Unmatched {formatDate(m.undone_at.slice(0, 10))}
                                {m.undo_reason ? `: ${m.undo_reason}` : ""}
                              </span>
                            ) : (
                              "Matched"
                            )}
                          </td>
                        </tr>
                      )),
                    )}
                  </tbody>
                </table>
              </div>
            )}
          </section>
        </div>

        <aside className="flex min-w-0 flex-col gap-5">
          {(entry.reversed_by || entry.reverses) && (
            <section aria-labelledby="reversal-heading" className="glass px-5 py-5">
              <h2 id="reversal-heading" className="text-lg font-bold">
                Reversal
              </h2>
              {entry.reversed_by && (
                <div className="mt-2 space-y-1">
                  <p>
                    Reversed by{" "}
                    <Link
                      to="/finance/journals/$entryId"
                      params={{ entryId: entry.reversed_by.id }}
                      className="font-semibold tabular-nums"
                    >
                      {entry.reversed_by.code}
                    </Link>{" "}
                    · {formatDate(entry.reversed_by.entry_date)}
                  </p>
                  {entry.reversed_by.reason && (
                    <p className="text-sm text-ink-subtle">Reason: {entry.reversed_by.reason}</p>
                  )}
                </div>
              )}
              {entry.reverses && (
                <div className="mt-2 space-y-1">
                  <p>
                    Reverses{" "}
                    <Link
                      to="/finance/journals/$entryId"
                      params={{ entryId: entry.reverses.id }}
                      className="font-semibold tabular-nums"
                    >
                      {entry.reverses.code}
                    </Link>{" "}
                    · {formatDate(entry.reverses.entry_date)}
                  </p>
                  <p className="text-sm text-ink-subtle">
                    The same lines with debit and credit swapped.
                  </p>
                  {entry.reverses.reason && (
                    <p className="text-sm text-ink-subtle">Reason: {entry.reverses.reason}</p>
                  )}
                </div>
              )}
            </section>
          )}

          <section aria-labelledby="header-heading" className="glass px-5 py-5">
            <h2 id="header-heading" className="mb-3 text-lg font-bold">
              Header
            </h2>
            <Facts
              rows={[
                ["Entry", entry.code],
                ["Date", formatDate(entry.entry_date)],
                ["Journal", entry.journal_name],
                ["Branch", entry.branch_name],
                ["Source document", sourceLabel(entry)],
                ...(entry.description
                  ? ([["Description", entry.description]] as Array<[string, string]>)
                  : []),
                ["Posted by", `${entry.posted_by_name} · ${when(entry.posted_at)}`],
                ["Approved by", entry.approved_by_name ?? "— (not needed)"],
              ]}
            />
          </section>

          {canReverse && !reversible && (
            <p className="px-1 text-sm text-ink-subtle">
              {entry.reversed_by
                ? "Already reversed: no further actions."
                : writeOff
                  ? "A write-off is reversed from the write-off, which re-opens its invoices."
                  : "A reversal is not reversed. Post a new entry if it was wrong."}
            </p>
          )}
        </aside>
      </div>

      {reversing && <ReverseDialog entry={entry} open={reversing} onOpenChange={setReversing} />}
    </div>
  );
}

function ReverseDialog({
  entry,
  open,
  onOpenChange,
}: {
  entry: Entry;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const navigate = useNavigate();
  const reverse = useReverseEntry(entry.id);
  const intent = useIdempotencyKey();
  const [date, setDate] = useState(localToday());
  const [reason, setReason] = useState("");
  const [missing, setMissing] = useState(false);
  const errors =
    reverse.error instanceof ApiError && reverse.error.code === "VALIDATION_FAILED"
      ? fieldErrors(reverse.error.fields)
      : {};

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!reason.trim()) {
      setMissing(true);
      return;
    }
    reverse.mutate(
      { body: { entry_date: date, reason: reason.trim() }, key: intent.key() },
      {
        onSuccess: (reversal) => {
          intent.renew();
          onOpenChange(false);
          void navigate({ to: "/finance/journals/$entryId", params: { entryId: reversal.id } });
        },
      },
    );
  };

  return (
    <Dialog
      open={open}
      onOpenChange={onOpenChange}
      title={`Reverse ${entry.code}`}
      description="Posts the same lines with debit and credit swapped. Both entries stay on record."
    >
      <form className="flex flex-col gap-4" onSubmit={submit} noValidate>
        <Field label="Date of the reversal" hint="In an open month" error={errors.entry_date}>
          {(p) => (
            <input
              {...p}
              type="date"
              className={inputClass}
              value={date}
              onChange={(e) => {
                setDate(e.target.value);
                intent.renew();
              }}
            />
          )}
        </Field>
        <Field label="Reason" error={missing ? "Say why the entry is reversed." : errors.reason}>
          {(p) => (
            <textarea
              {...p}
              rows={3}
              maxLength={500}
              className={inputClass}
              value={reason}
              placeholder="Bounced cheque, returned unpaid by the bank"
              onChange={(e) => {
                setReason(e.target.value);
                setMissing(false);
                intent.renew();
              }}
            />
          )}
        </Field>
        {reverse.error &&
          !(reverse.error instanceof ApiError && reverse.error.code === "VALIDATION_FAILED") && (
            <ErrorNotice error={reverse.error} friendly={FINANCE_ERROR} />
          )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={() => onOpenChange(false)}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={reverse.isPending}>
            <RotateCcw aria-hidden className="size-5" />
            {reverse.isPending ? "Reversing…" : "Reverse entry"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
