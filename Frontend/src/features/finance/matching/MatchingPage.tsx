//! Finance → Payments → M-Pesa matching and Bank matching (plan `finance` phase 6; designs F7,
//! F8). Finance imports the statement into its journal; every new line is matched where the
//! statement says who paid: a customer's code becomes their payment at once, a contact's phone
//! or a customer's name is suggested, money out naming a customer's cheque is suggested as a
//! bounce. Lines imported before are skipped. Finance confirms a suggestion, matches a line to
//! a customer by hand (oldest invoice first; re-allocate it from Payments), confirms a bounce,
//! or sets a line aside with a reason. The director and the auditor read.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, FileUp, Plus, RotateCcw, Ban, Trash2, UserCheck } from "lucide-react";
import { useMemo, useState, type FormEvent } from "react";
import { ApiError } from "../../../api/client";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { formatDate } from "../../products/stockLabels";
import { useFinanceJournals } from "../api";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { Pill } from "../payables/Pill";
import { CustomerPicker, type PickedCustomer } from "../receipts/CustomerPicker";
import { ReceiptsNav } from "../receipts/parts";
import { paymentAccess } from "../receipts/payments";
import {
  MATCHING_ERROR,
  QUEUES,
  QUEUE_LABEL,
  REASON_LABEL,
  SOURCE_LABEL,
  STATUS_TONE,
  checkSplit,
  lineActions,
  partlyMatched,
  payer,
  queueCounts,
  statementJournals,
  type Queue,
} from "./matching";
import {
  useBounceLine,
  useImportStatement,
  useMatchLine,
  useSetAside,
  useSplitLine,
  useStatementImports,
  useStatementLines,
  type StatementImport,
  type StatementLine,
  type StatementSource,
} from "./matchingApi";

export interface MatchingSearch {
  journal?: string;
  queue?: Queue;
}

const INTRO: Record<StatementSource, string> = {
  mpesa:
    "Import the paybill statement from the M-Pesa portal. A line whose account number is a customer's code becomes their payment at once; a payer whose phone is a customer contact is suggested.",
  bank: "Import the bank statement (CSV or Excel). A customer code in the details becomes their payment at once; a customer's name is suggested; a returned cheque is suggested as a bounce.",
};

export function MatchingPage({
  source,
  journal,
  queue,
}: MatchingSearch & { source: StatementSource }) {
  const access = paymentAccess(useCurrentMe());
  const journals = useFinanceJournals(access.read);
  const choices = statementJournals(journals.data ?? [], source);
  const current = choices.find((j) => j.id === journal) ?? choices[0];
  const [shown, setShown] = useState<Queue>(queue ?? "suggested");
  const title = `${SOURCE_LABEL[source]} matching`;
  return (
    <FinanceShell
      tab="payments"
      crumbs={[{ label: "Payments", to: "/finance/payments" }, { label: title }]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <ReceiptsNav current={source} />
        <header className="min-w-0">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">{title}</h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">{INTRO[source]}</p>
        </header>
        {journals.isPending ? (
          <Loading />
        ) : journals.error ? (
          <ErrorNotice error={journals.error} friendly={MATCHING_ERROR} />
        ) : !current ? (
          <p className="glass px-5 py-5 text-ink-subtle">
            No {SOURCE_LABEL[source]} journal is set up. Finance adds it under Settings → Journals.
          </p>
        ) : (
          <>
            {choices.length > 1 && (
              <nav aria-label="Journals" className="flex flex-wrap gap-2">
                {choices.map((j) => (
                  <Link
                    key={j.id}
                    to={source === "mpesa" ? "/finance/matching/mpesa" : "/finance/matching/bank"}
                    search={{ journal: j.id }}
                    aria-current={j.id === current.id ? "page" : undefined}
                    className={clsx(
                      "chip border px-3 py-1.5",
                      j.id === current.id
                        ? "border-brand-600 bg-brand-50 text-brand-700"
                        : "border-line bg-white text-ink",
                    )}
                  >
                    {j.name}
                  </Link>
                ))}
              </nav>
            )}
            {access.manage && (
              <Upload key={current.id} journalId={current.id} name={current.name} />
            )}
            <Lines journalId={current.id} shown={shown} onShow={setShown} manage={access.manage} />
            <Imports journalId={current.id} />
          </>
        )}
      </div>
    </FinanceShell>
  );
}

function Upload({ journalId, name }: { journalId: string; name: string }) {
  const importing = useImportStatement();
  const [picked, setPicked] = useState<File | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (picked) importing.mutate({ journalId, file: picked });
  };
  return (
    <section
      aria-labelledby="import-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="min-w-0">
        <h2 id="import-heading" className="text-xl font-bold">
          Import a statement into {name}
        </h2>
        <p className="mt-1 text-sm text-ink-subtle">
          CSV or Excel, as the portal exports it. Lines already imported are skipped, so overlapping
          statements are fine.
        </p>
      </div>
      <form onSubmit={submit} className="flex flex-wrap items-end gap-3">
        <label className="min-w-0 flex-1 basis-72">
          <span className="mb-1.5 block text-sm font-semibold text-ink">Statement file</span>
          <input
            type="file"
            accept=".csv,.xlsx,.xls"
            className="min-h-11 w-full min-w-0 rounded-control border border-dashed border-brand-300 bg-white/80 px-3 py-2 text-sm file:mr-3 file:rounded-full file:border-0 file:bg-brand-50 file:px-3 file:py-1.5 file:font-semibold file:text-brand-700"
            onChange={(e) => {
              setPicked(e.target.files?.[0] ?? null);
              importing.reset();
            }}
          />
        </label>
        <button type="submit" className="btn btn-primary" disabled={!picked || importing.isPending}>
          {importing.isPending ? <Spinner /> : <FileUp aria-hidden className="size-4" />} Import
        </button>
      </form>
      {importing.error && <ErrorNotice error={importing.error} friendly={MATCHING_ERROR} />}
      {importing.data && <Imported file={importing.data} />}
    </section>
  );
}

function Imported({ file: f }: { file: StatementImport }) {
  const matched = f.lines.filter((l) => l.status === "matched").length;
  const suggested = f.lines.filter((l) => l.status === "suggested").length;
  return (
    <div role="status" className="rounded-control bg-success-50 px-4 py-3 text-sm text-ink">
      <p className="font-semibold text-success">
        <Check aria-hidden className="mr-1 inline size-4" />
        {f.lines_read} {f.lines_read === 1 ? "line" : "lines"} read: {f.lines_new} new,{" "}
        {f.lines_skipped} already imported.
      </p>
      {f.lines_new > 0 && (
        <p className="mt-1">
          {matched} matched, {suggested} suggested, {f.lines_new - matched - suggested} to match by
          hand.
        </p>
      )}
      {f.unreadable.length > 0 && (
        <details className="mt-1">
          <summary className="cursor-pointer">
            {f.unreadable.length} {f.unreadable.length === 1 ? "row" : "rows"} not read
          </summary>
          <ul className="mt-1 list-disc pl-5">
            {f.unreadable.map((u) => (
              <li key={u.row}>
                Row {u.row}: {u.reason}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}

type Dialogs =
  | { kind: "match"; line: StatementLine }
  | { kind: "set_aside"; line: StatementLine }
  | { kind: "bounce"; line: StatementLine }
  | null;

function Lines({
  journalId,
  shown,
  onShow,
  manage,
}: {
  journalId: string;
  shown: Queue;
  onShow: (q: Queue) => void;
  manage: boolean;
}) {
  const lines = useStatementLines(journalId);
  const [dialog, setDialog] = useState<Dialogs>(null);
  const counts = useMemo(() => queueCounts(lines.data ?? []), [lines.data]);
  if (lines.isPending) return <Loading />;
  if (lines.error) return <ErrorNotice error={lines.error} friendly={MATCHING_ERROR} />;
  const list = lines.data.filter((l) => l.status === shown);
  return (
    <section
      aria-labelledby="lines-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="lines-heading" className="text-xl font-bold">
        Statement lines
      </h2>
      <div role="group" aria-label="Show lines" className="flex flex-wrap gap-2">
        {QUEUES.map((q) => (
          <button
            key={q}
            type="button"
            aria-pressed={shown === q}
            onClick={() => onShow(q)}
            className={clsx(
              "chip border px-2.5 py-1",
              shown === q
                ? "border-brand-600 bg-brand-50 text-brand-700"
                : "border-line bg-white text-ink",
            )}
          >
            {QUEUE_LABEL[q]} <span className="font-bold">{counts[q].count}</span>
          </button>
        ))}
      </div>
      {list.length === 0 ? (
        <p className="text-sm text-ink-subtle">
          {shown === "suggested" || shown === "unmatched"
            ? "Nothing waits here."
            : "No lines here yet."}
        </p>
      ) : (
        <ul className="divide-y divide-line rounded-card border border-line bg-white">
          {list.map((l) => (
            <LineItem key={l.id} line={l} manage={manage} onDialog={setDialog} />
          ))}
        </ul>
      )}
      {dialog?.kind === "match" && (
        <MatchDialog line={dialog.line} onClose={() => setDialog(null)} />
      )}
      {dialog?.kind === "set_aside" && (
        <SetAsideDialog line={dialog.line} onClose={() => setDialog(null)} />
      )}
      {dialog?.kind === "bounce" && (
        <BounceDialog line={dialog.line} onClose={() => setDialog(null)} />
      )}
    </section>
  );
}

function LineItem({
  line: l,
  manage,
  onDialog,
}: {
  line: StatementLine;
  manage: boolean;
  onDialog: (d: Dialogs) => void;
}) {
  const confirm = useMatchLine();
  const intent = useIdempotencyKey();
  const actions = lineActions(l, manage);
  const who = payer(l);
  const out = l.amount.startsWith("-");
  return (
    <li
      className="flex flex-col gap-2 px-4 py-3"
      aria-label={`${l.reference}, KES ${amount(l.amount)}`}
    >
      <div className="flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1">
        <div className="flex min-w-0 flex-wrap items-baseline gap-x-3 gap-y-1">
          <span className="font-mono text-sm font-semibold break-all">{l.reference}</span>
          <span className="text-sm text-ink-subtle">
            {formatDate(l.date)}
            {l.time && ` ${l.time.slice(0, 5)}`}
          </span>
        </div>
        <span className={clsx("font-semibold tabular-nums", out ? "text-danger" : "text-ink")}>
          {out ? "Out " : "In "}KES {amount(l.amount.replace(/^-/, ""))}
        </span>
      </div>
      {(who || l.account_ref || l.details) && (
        <p className="text-sm break-words text-ink-subtle">
          {[
            who,
            l.account_ref && `Account ${l.account_ref}`,
            l.source === "bank" ? l.details : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-2">
        <Pill tone={STATUS_TONE[l.status]}>{QUEUE_LABEL[l.status as Queue]}</Pill>
        {l.customer_id && (
          <Link
            to="/customers/$customerId"
            params={{ customerId: l.customer_id }}
            className="text-sm font-semibold"
          >
            {l.customer_code} {l.customer_name}
          </Link>
        )}
        {l.reason && (
          <span className="text-sm text-ink-subtle">
            {REASON_LABEL[l.reason]}
            {l.confidence != null && l.status === "suggested" && ` · ${l.confidence}% sure`}
          </span>
        )}
        {l.payment_code && l.payment_id && (
          <Link to="/finance/payments" search={{ payment: l.payment_id }} className="text-sm">
            {l.payment_code}
          </Link>
        )}
      </div>
      {(l.parts ?? []).length > 0 && (
        <ul className="flex flex-col gap-1 text-sm" aria-label={`Split of ${l.reference}`}>
          {(l.parts ?? []).map((p) => (
            <li key={p.payment_id} className={clsx(p.undone_at && "text-ink-subtle line-through")}>
              <Link to="/customers/$customerId" params={{ customerId: p.customer_id }}>
                {p.customer_name}
              </Link>{" "}
              KES {amount(p.amount)} ·{" "}
              <Link to="/finance/payments" search={{ payment: p.payment_id }}>
                {p.payment_code}
              </Link>
              {p.undone_at && " (reversed)"}
            </li>
          ))}
          {partlyMatched(l) && (
            <li className="font-semibold">Still open: KES {amount(l.open_amount)}</li>
          )}
        </ul>
      )}
      {l.set_aside_reason && (
        <p className="text-sm">
          Set aside: {l.set_aside_reason}
          {manage && l.status === "set_aside" && (
            <>
              {" · "}
              <Link to="/finance/adjustments/new" search={{ line: l.id }}>
                Make an adjustment
              </Link>
            </>
          )}
        </p>
      )}
      {l.decided_by_name && l.decided_at && (
        <p className="text-xs text-ink-subtle">
          {l.decided_by_name}, {formatDateTime(l.decided_at)}
        </p>
      )}
      {actions.length > 0 && (
        <div className="flex flex-wrap gap-2">
          {actions.includes("confirm") && (
            <button
              type="button"
              className="btn btn-primary"
              disabled={confirm.isPending}
              onClick={() =>
                confirm.mutate(
                  { id: l.id, key: intent.key(), body: { expected_version: l.version } },
                  {
                    onSuccess: () => intent.renew(),
                    onError: (e) => {
                      if (e.status >= 400 && e.status < 500) intent.renew();
                    },
                  },
                )
              }
            >
              {confirm.isPending ? <Spinner /> : <UserCheck aria-hidden className="size-4" />}{" "}
              Confirm {l.customer_name}
            </button>
          )}
          {actions.includes("bounce") && (
            <button
              type="button"
              className="btn btn-danger"
              onClick={() => onDialog({ kind: "bounce", line: l })}
            >
              <RotateCcw aria-hidden className="size-4" /> Confirm bounce
            </button>
          )}
          {actions.includes("match") && (
            <button
              type="button"
              className="btn btn-outline"
              onClick={() => onDialog({ kind: "match", line: l })}
            >
              {partlyMatched(l)
                ? "Split what is open"
                : l.status === "suggested"
                  ? "Another customer"
                  : "Match to a customer"}
            </button>
          )}
          {actions.includes("set_aside") && (
            <button
              type="button"
              className="btn btn-ghost"
              onClick={() => onDialog({ kind: "set_aside", line: l })}
            >
              <Ban aria-hidden className="size-4" /> Set aside
            </button>
          )}
        </div>
      )}
      {confirm.error && <ErrorNotice error={confirm.error} friendly={MATCHING_ERROR} />}
    </li>
  );
}

function describe(l: StatementLine) {
  return `${l.reference} · ${formatDate(l.date)} · KES ${amount(l.amount.replace(/^-/, ""))}${payer(l) ? ` · ${payer(l)}` : ""}`;
}

function MatchDialog({ line: l, onClose }: { line: StatementLine; onClose: () => void }) {
  const match = useMatchLine();
  const split = useSplitLine();
  const intent = useIdempotencyKey();
  const partly = partlyMatched(l);
  const [mode, setMode] = useState<"one" | "split">(partly ? "split" : "one");
  const [customer, setCustomer] = useState<PickedCustomer | null>(null);
  const [missing, setMissing] = useState(false);
  const min = partly ? 1 : 2;
  const blank = (): SplitRowState => ({ key: crypto.randomUUID(), customer: null, amount: "" });
  const [rows, setRows] = useState<SplitRowState[]>(() => Array.from({ length: min }, blank));
  const [tried, setTried] = useState(false);
  const checked = checkSplit(
    rows.map((r) => ({ customerId: r.customer?.id ?? null, amount: r.amount })),
    l.open_amount,
    min,
  );
  const edit = (key: string, change: Partial<SplitRowState>) => {
    setRows((rs) => rs.map((r) => (r.key === key ? { ...r, ...change } : r)));
    intent.renew();
  };
  const error = mode === "one" ? match.error : split.error;
  const done = {
    onSuccess: () => {
      intent.renew();
      onClose();
    },
    onError: (err: ApiError) => {
      if (err.status >= 400 && err.status < 500) intent.renew();
    },
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={mode === "one" ? "Match to a customer" : "Split across customers"}
      description={describe(l)}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          if (mode === "one") {
            if (!customer) {
              setMissing(true);
              return;
            }
            match.mutate(
              {
                id: l.id,
                key: intent.key(),
                body: { expected_version: l.version, customer_id: customer.id },
              },
              done,
            );
            return;
          }
          setTried(true);
          if (checked.errors.length) return;
          split.mutate(
            {
              id: l.id,
              key: intent.key(),
              body: { expected_version: l.version, parts: checked.parts },
            },
            done,
          );
        }}
      >
        {!partly && (
          <div role="radiogroup" aria-label="How the line is paid" className="flex gap-2">
            {(
              [
                ["one", "One customer"],
                ["split", "Split across customers"],
              ] as const
            ).map(([m, label]) => (
              <label
                key={m}
                className={clsx(
                  "btn",
                  mode === m ? "btn-primary" : "btn-outline",
                  "cursor-pointer",
                )}
              >
                <input
                  type="radio"
                  name="mode"
                  className="sr-only"
                  checked={mode === m}
                  onChange={() => {
                    setMode(m);
                    intent.renew();
                  }}
                />
                {label}
              </label>
            ))}
          </div>
        )}
        {mode === "one" ? (
          <>
            <CustomerPicker
              value={customer}
              onChange={(c) => {
                setCustomer(c);
                setMissing(false);
                intent.renew();
              }}
              error={missing ? "Choose who paid." : undefined}
            />
            <p className="rounded-control bg-info-50 px-4 py-3 text-sm text-ink">
              Records the customer's payment in this journal, dated {formatDate(l.date)} with
              reference {l.reference}, matched to their oldest invoices first. Change the allocation
              from Payments afterwards if needed.
            </p>
          </>
        ) : (
          <>
            <ol className="flex flex-col gap-3" aria-label="Parts">
              {rows.map((r, i) => (
                <li
                  key={r.key}
                  className="flex flex-col gap-2 rounded-control border border-line p-3"
                >
                  <CustomerPicker
                    value={r.customer}
                    onChange={(c) => edit(r.key, { customer: c })}
                    label={`Customer ${i + 1}`}
                  />
                  <div className="flex items-end gap-2">
                    <Field label={`Amount ${i + 1} (KES)`}>
                      {(props) => (
                        <input
                          {...props}
                          inputMode="decimal"
                          className={clsx(inputClass, "w-40 tabular-nums")}
                          value={r.amount}
                          onChange={(e) => edit(r.key, { amount: e.target.value })}
                        />
                      )}
                    </Field>
                    {rows.length > min && (
                      <button
                        type="button"
                        className="btn btn-ghost"
                        aria-label={`Remove part ${i + 1}`}
                        onClick={() => {
                          setRows((rs) => rs.filter((x) => x.key !== r.key));
                          intent.renew();
                        }}
                      >
                        <Trash2 aria-hidden className="size-4" />
                      </button>
                    )}
                  </div>
                </li>
              ))}
            </ol>
            <div className="flex flex-wrap items-center justify-between gap-2 text-sm">
              {rows.length < 20 && (
                <button
                  type="button"
                  className="btn btn-outline"
                  onClick={() => setRows((rs) => [...rs, blank()])}
                >
                  <Plus aria-hidden className="size-4" /> Add a customer
                </button>
              )}
              <span className="tabular-nums" aria-live="polite">
                Open KES {amount(l.open_amount)} · left to assign KES {amount(checked.left)}
              </span>
            </div>
            {tried && checked.errors.length > 0 && (
              <ul
                className="rounded-control bg-danger-50 px-4 py-3 text-sm text-danger"
                role="alert"
              >
                {checked.errors.map((e) => (
                  <li key={e}>{e}</li>
                ))}
              </ul>
            )}
            <p className="rounded-control bg-info-50 px-4 py-3 text-sm text-ink">
              Records one payment per customer in this journal, dated {formatDate(l.date)} with
              reference {l.reference}, each matched to that customer's oldest invoices first.
            </p>
          </>
        )}
        {error && !(error instanceof ApiError && error.code === "VALIDATION_FAILED") && (
          <ErrorNotice error={error} friendly={MATCHING_ERROR} />
        )}
        {error instanceof ApiError && error.code === "VALIDATION_FAILED" && (
          <ErrorNotice error={error} />
        )}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={match.isPending || split.isPending}
          >
            {match.isPending || split.isPending ? (
              <Spinner />
            ) : (
              <Check aria-hidden className="size-4" />
            )}{" "}
            {mode === "one" ? "Record payment" : "Record payments"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

interface SplitRowState {
  key: string;
  customer: PickedCustomer | null;
  amount: string;
}

const ASIDE_REASONS = [
  "Bank or M-Pesa charges",
  "Transfer between our accounts",
  "Not a customer payment",
];

function SetAsideDialog({ line: l, onClose }: { line: StatementLine; onClose: () => void }) {
  const aside = useSetAside();
  const [choice, setChoice] = useState("");
  const [other, setOther] = useState("");
  const [missing, setMissing] = useState(false);
  const reason = choice === "other" ? other.trim() : choice;
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Set this line aside"
      description={describe(l)}
    >
      <form
        className="flex flex-col gap-4"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          if (!reason) {
            setMissing(true);
            return;
          }
          aside.mutate({ id: l.id, expected_version: l.version, reason }, { onSuccess: onClose });
        }}
      >
        <SelectField
          label="Why"
          value={choice}
          placeholder="Choose a reason"
          error={missing && choice !== "other" ? "Say why this is no customer's money." : undefined}
          options={[
            ...ASIDE_REASONS.map((r) => ({ value: r, label: r })),
            { value: "other", label: "Something else" },
          ]}
          onChange={(v) => {
            setChoice(v);
            setMissing(false);
          }}
        />
        {choice === "other" && (
          <Field
            label="Reason"
            error={missing ? "Say why this is no customer's money." : undefined}
          >
            {(f) => (
              <textarea
                {...f}
                rows={2}
                maxLength={500}
                className={inputClass}
                value={other}
                onChange={(e) => {
                  setOther(e.target.value);
                  setMissing(false);
                }}
              />
            )}
          </Field>
        )}
        <p className="text-sm text-ink-subtle">
          The line stays on record with the reason. Adjusting the books for it comes with month-end
          close.
        </p>
        {aside.error && <ErrorNotice error={aside.error} friendly={MATCHING_ERROR} />}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={aside.isPending}>
            {aside.isPending ? <Spinner /> : <Ban aria-hidden className="size-4" />} Set aside
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function BounceDialog({ line: l, onClose }: { line: StatementLine; onClose: () => void }) {
  const bounce = useBounceLine();
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Confirm the bounce"
      description={describe(l)}
    >
      <div className="flex flex-col gap-4">
        <p className="rounded-control bg-warning-50 px-4 py-3 text-sm text-warning">
          Reverses {l.payment_code ?? "the cheque payment"} from {l.customer_name}, dated{" "}
          {formatDate(l.date)}. The invoices it paid are owed again; both entries stay on record.
        </p>
        {bounce.error && <ErrorNotice error={bounce.error} friendly={MATCHING_ERROR} />}
        <div className="flex flex-wrap justify-end gap-2">
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-danger"
            disabled={bounce.isPending}
            onClick={() =>
              bounce.mutate({ id: l.id, expected_version: l.version }, { onSuccess: onClose })
            }
          >
            {bounce.isPending ? <Spinner /> : <RotateCcw aria-hidden className="size-4" />} Reverse
            the cheque payment
          </button>
        </div>
      </div>
    </Dialog>
  );
}

function Imports({ journalId }: { journalId: string }) {
  const imports = useStatementImports(journalId);
  if (imports.isPending || imports.error || imports.data.items.length === 0) return null;
  return (
    <section
      aria-labelledby="imports-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="imports-heading" className="text-xl font-bold">
        Statements imported
      </h2>
      <ul className="divide-y divide-line rounded-card border border-line bg-white">
        {imports.data.items.map((i) => (
          <li
            key={i.id}
            className="flex flex-wrap items-baseline justify-between gap-2 px-4 py-3 text-sm"
          >
            <span className="min-w-0 font-semibold break-all">{i.file_name}</span>
            <span className="text-ink-subtle">
              {i.lines_new} new · {i.lines_skipped} already in · {i.imported_by_name},{" "}
              {formatDateTime(i.imported_at)}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}
