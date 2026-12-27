//! One refund (plan `finance-revision` section 8): what is asked, who did each step, and the
//! step the signed-in person may take next.

import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, TextField, inputClass } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { FinanceShell } from "../FinanceShell";
import { amount, financeAccess } from "../finance";
import { useFinanceJournals } from "../api";
import { Badge, Problem, ReasonDialog } from "../dailyClose/parts";
import { useProblems } from "../dailyClose/problems";
import { cents, METHOD_LABEL, isMethod } from "../receipts/payments";
import {
  accountText,
  REFUND_ERROR,
  REFUND_METHOD,
  REFUND_STATUS,
  refundSteps,
  useMoveRefund,
  useRefund,
  useRefundAccounts,
  waitingFor,
  type Refund,
  type RefundLine,
  type RefundMove,
} from "./api";

export function RefundPage({ id }: { id: string }) {
  const refund = useRefund(id);
  return (
    <FinanceShell
      tab="refunds"
      refunds
      crumbs={[
        { label: "Refunds", to: "/finance/refunds" },
        { label: refund.data?.code ?? "Refund" },
      ]}
    >
      <div className="mx-auto flex max-w-3xl flex-col gap-4">
        {refund.isPending ? (
          <Loading />
        ) : refund.error ? (
          <ErrorNotice error={refund.error} friendly={REFUND_ERROR} />
        ) : (
          <Detail r={refund.data} />
        )}
      </div>
    </FinanceShell>
  );
}

function Detail({ r }: { r: Refund }) {
  return (
    <>
      <header className="flex flex-col gap-1">
        <div className="flex flex-wrap items-center gap-3">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            KES {amount(r.amount)} to {r.customer_name}
          </h1>
          <Badge of={REFUND_STATUS} value={r.status} />
        </div>
        <p className="text-sm text-ink-subtle">
          {r.code} · {r.branch_name}
        </p>
      </header>
      <Facts r={r} />
      <NextStep key={r.version} r={r} />
      <History r={r} />
    </>
  );
}

function Facts({ r }: { r: Refund }) {
  const reads = financeAccess(useCurrentMe()).read;
  const paidBy = isMethod(r.source_method) ? METHOD_LABEL[r.source_method] : null;
  const source = [
    r.source_document,
    formatDate(r.source_date),
    [paidBy, r.source_reference].filter(Boolean).join(" "),
  ]
    .filter(Boolean)
    .join(" · ");
  const facts: Array<[string, string]> = [
    ["Reason", r.reason],
    [
      "Send by",
      r.method === "cash"
        ? `Cash, at ${r.branch_name}`
        : `${REFUND_METHOD[r.method]}${r.account ? ` · ${accountText(r.account)}` : ""}`,
    ],
  ];
  if (r.method_reason) facts.push(["Not the way they paid because", r.method_reason]);
  if (r.unpaid_reason) facts.push(["Not used on unpaid invoices because", r.unpaid_reason]);
  if (r.journal_name) facts.push(["Leaves from", r.journal_name]);
  if (r.reference) facts.push(["Code or reference", r.reference]);
  if (r.received_by) facts.push(["Cash taken by", r.received_by]);
  if (cents(r.charge) !== 0n) facts.push(["Charge", `KES ${amount(r.charge)}`]);
  const unchecked = !!r.account && !r.account.checked_at;
  const open = r.status === "requested" || r.status === "prepared" || r.status === "approved";
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5 text-sm" aria-label="The refund">
      <dl className="grid gap-x-6 gap-y-2 sm:grid-cols-[minmax(9rem,auto)_1fr]">
        <dt className="text-ink-subtle">Gives back</dt>
        <dd className="font-semibold break-words">
          {reads && r.payment_id ? (
            <Link to="/finance/payments" search={{ payment: r.payment_id }}>
              {source}
            </Link>
          ) : (
            source
          )}
        </dd>
        {facts.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-ink-subtle">{k}</dt>
            <dd className="font-semibold break-words">{v}</dd>
          </div>
        ))}
      </dl>
      {open && cents(r.unpaid_now) > 0n && (
        <p className="rounded-control bg-warning-50 px-4 py-2 font-semibold">
          The customer owes KES {amount(r.unpaid_now)} on unpaid invoices.
        </p>
      )}
      {open && unchecked && (
        <p className="rounded-control bg-warning-50 px-4 py-2">
          Nobody has checked this number or account yet. Check it on{" "}
          <Link
            to="/customers/$customerId"
            params={{ customerId: r.customer_id }}
            search={{ tab: "credit" }}
            className="font-semibold underline"
          >
            the customer&apos;s page
          </Link>
          .
        </p>
      )}
      {reads && r.entry_id && (
        <Link
          to="/finance/journals/$entryId"
          params={{ entryId: r.entry_id }}
          className="self-start font-semibold underline"
        >
          Open the accounting entry
        </Link>
      )}
    </section>
  );
}

function History({ r }: { r: Refund }) {
  const steps: Array<[string, string | null | undefined, string | null | undefined, string?]> = [
    ["Asked for", r.requested_by_name, r.requested_at],
    ["Prepared", r.prepared_by_name, r.prepared_at, r.prepare_note ?? undefined],
    ["Approved", r.approved_by_name, r.approved_at, r.approval_note ?? undefined],
    [
      r.method === "cash" ? "Handed over" : "Sent",
      r.paid_by_name,
      r.paid_at,
      r.paid_on ? `on ${formatDate(r.paid_on)}` : undefined,
    ],
    [
      r.status === "withdrawn" ? "Withdrawn" : "Refused",
      r.closed_by_name,
      r.closed_at,
      r.close_reason ?? undefined,
    ],
    ["Came back", r.returned_by_name, r.returned_at, r.return_reason ?? undefined],
  ];
  return (
    <section className="glass flex flex-col gap-2 px-5 py-5 text-sm" aria-label="What happened">
      <h2 className="text-lg font-bold">What happened</h2>
      <ol className="flex flex-col gap-1">
        {steps.map(
          ([what, who, when, note]) =>
            when && (
              <li key={what}>
                <span className="font-semibold">{what}</span> by {who}, {formatDateTime(when)}
                {note && `: ${note}`}
              </li>
            ),
        )}
      </ol>
      {r.status === "returned" && <p>The money is on the customer&apos;s account again.</p>}
    </section>
  );
}

const lineText = (l: RefundLine) => `${formatDate(l.date)}, reference ${l.reference}`;

type Asking = "reject" | "withdraw" | "return" | "unmatch";

const ASK: Record<Asking, { title: string; description: string; action: string }> = {
  reject: {
    title: "Refuse this refund",
    description: "The money stays on the customer's account.",
    action: "Refuse it",
  },
  withdraw: {
    title: "Withdraw this refund",
    description: "The money stays on the customer's account.",
    action: "Withdraw it",
  },
  return: {
    title: "The money came back",
    description:
      "Use this when M-Pesa or the bank failed it, or the customer brought cash back. The money goes on the customer's account again.",
    action: "Record that it came back",
  },
  unmatch: {
    title: "This line is something else",
    description: "The statement line is open again for finance to match.",
    action: "Undo the match",
  },
};

function NextStep({ r }: { r: Refund }) {
  const me = useCurrentMe();
  const steps = refundSteps(me, r);
  const move = useMoveRefund();
  const idem = useIdempotencyKey();
  const [asking, setAsking] = useState<Asking | null>(null);
  const [back, setBack] = useState(localToday());
  const go = (m: RefundMove, done?: () => void) =>
    move.mutate(
      { refund: r, move: m, idem: idem.key() },
      { onSuccess: done, onSettled: idem.renew },
    );
  const open = (a: Asking) => {
    move.reset();
    setAsking(a);
  };
  const acts = steps.prepare || steps.approve || steps.send;
  const wait = acts || steps.ownStep ? null : waitingFor(r);
  const { fields } = useProblems(move.error);
  return (
    <section className="glass flex flex-col gap-4 px-5 py-5" aria-label="Next step">
      {steps.prepare && <Prepare r={r} pending={move.isPending} fields={fields} go={go} />}
      {steps.approve && <Approve r={r} pending={move.isPending} go={go} />}
      {steps.send && <Send r={r} pending={move.isPending} fields={fields} go={go} />}
      {steps.ownStep && (
        <p>You asked for or prepared this refund, so someone else has to approve it.</p>
      )}
      {wait && <p>{wait}</p>}
      {r.status === "paid" && r.method !== "cash" && <OnStatement r={r} />}
      {!asking && (
        <Problem
          error={move.error}
          shown={["reference", "day", "charge", "received_by", "journal_id", "refund_account_id"]}
          friendly={REFUND_ERROR}
        />
      )}
      <div className="flex flex-wrap gap-2">
        {steps.match &&
          !r.line &&
          r.suggestions.map((l) => (
            <button
              key={l.line_id}
              type="button"
              className="btn btn-outline"
              disabled={move.isPending}
              onClick={() => go({ step: "match", line: l })}
            >
              Confirm {l.reference}
            </button>
          ))}
        {steps.match && r.line && (
          <button type="button" className="btn btn-ghost" onClick={() => open("unmatch")}>
            Wrong line
          </button>
        )}
        {steps.giveBack && (
          <button type="button" className="btn btn-ghost" onClick={() => open("return")}>
            The money came back
          </button>
        )}
        {steps.reject && (
          <button type="button" className="btn btn-ghost" onClick={() => open("reject")}>
            Refuse
          </button>
        )}
        {steps.withdraw && (
          <button type="button" className="btn btn-ghost" onClick={() => open("withdraw")}>
            Withdraw
          </button>
        )}
      </div>
      {asking && (
        <ReasonDialog
          {...ASK[asking]}
          friendly={REFUND_ERROR}
          pending={move.isPending}
          error={move.error}
          onClose={() => setAsking(null)}
          onSave={(reason) =>
            go(
              asking === "return"
                ? { step: "return", day: back, reason }
                : { step: asking, reason },
              () => setAsking(null),
            )
          }
        >
          {asking === "return" && r.method !== "cash" && (
            <Day label="Day it came back" value={back} onChange={setBack} error={fields.day} />
          )}
        </ReasonDialog>
      )}
      {r.status !== "paid" && !acts && !wait && !steps.ownStep && (
        <p className="text-sm text-ink-subtle">This refund is finished.</p>
      )}
      {r.status === "paid" && r.method === "cash" && (
        <p className="text-sm text-ink-subtle">The cash was handed over. Nothing more to do.</p>
      )}
    </section>
  );
}

function OnStatement({ r }: { r: Refund }) {
  if (r.line) return <p data-testid="refund-line">On the statement: {lineText(r.line)}</p>;
  return (
    <div>
      <p>Not on the statement yet. It is matched by itself when the reference and amount agree.</p>
      {r.suggestions.map((l) => (
        <p key={l.line_id}>May be: {lineText(l)}</p>
      ))}
    </div>
  );
}

function Day({
  label,
  value,
  onChange,
  error,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  error?: string;
}) {
  return (
    <Field label={label} error={error}>
      {(p) => (
        <input
          {...p}
          type="date"
          max={localToday()}
          className={inputClass}
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
      )}
    </Field>
  );
}

interface StepProps {
  r: Refund;
  pending: boolean;
  fields?: Record<string, string>;
  go: (m: RefundMove) => void;
}

function Prepare({ r, pending, fields = {}, go }: StepProps) {
  const cash = r.method === "cash";
  const accounts = useRefundAccounts(r.customer_id, !cash);
  const journals = useFinanceJournals(true);
  const [account, setAccount] = useState(r.account?.id ?? "");
  const [journal, setJournal] = useState("");
  const [note, setNote] = useState("");
  const usable = (accounts.data ?? []).filter((a) => a.kind === r.method && !a.retired_at);
  const checked = cash || usable.some((a) => a.id === account && a.checked_at);
  // Without a choice the API takes the branch's own account of the refund's kind.
  const from = (journals.data ?? []).filter(
    (j) =>
      j.active &&
      j.branch_id === r.branch_id &&
      (cash ? j.kind === "cash" : j.kind === "mpesa" || j.kind === "bank"),
  );
  return (
    <form
      className="flex flex-col gap-3"
      noValidate
      aria-label="Prepare the refund"
      onSubmit={(e) => {
        e.preventDefault();
        go({
          step: "prepare",
          refund_account_id: cash ? null : account || null,
          journal_id: journal || null,
          note: note.trim() || null,
        });
      }}
    >
      <h2 className="text-lg font-bold">Prepare it</h2>
      {!cash && (
        <SelectField
          label="To"
          value={account}
          onChange={setAccount}
          options={usable.map((a) => ({
            value: a.id,
            label: `${accountText(a)}${a.checked_at ? "" : " (not checked yet)"}`,
          }))}
          hint={checked ? undefined : "It must be checked with the customer first"}
          error={fields.refund_account_id}
        />
      )}
      {from.length > 1 && (
        <SelectField
          label="Leaves from"
          value={journal}
          onChange={setJournal}
          options={from.map((j) => ({ value: j.id, label: j.name }))}
          placeholder="The branch's own account"
          error={fields.journal_id}
        />
      )}
      <TextField
        label="Note for the director"
        value={note}
        onChange={setNote}
        error={fields.note}
      />
      <button type="submit" className="btn btn-primary self-start" disabled={pending || !checked}>
        Send to the director
      </button>
    </form>
  );
}

function Approve({ r, pending, go }: StepProps) {
  const [note, setNote] = useState("");
  return (
    <form
      className="flex flex-col gap-3"
      aria-label="Approve the refund"
      onSubmit={(e) => {
        e.preventDefault();
        go({ step: "approve", note: note.trim() || null });
      }}
    >
      <h2 className="text-lg font-bold">Approve KES {amount(r.amount)}?</h2>
      <TextField label="Note" value={note} onChange={setNote} hint="Leave empty if there is none" />
      <button type="submit" className="btn btn-primary self-start" disabled={pending}>
        Approve
      </button>
    </form>
  );
}

function Send({ r, pending, fields = {}, go }: StepProps) {
  const cash = r.method === "cash";
  const [reference, setReference] = useState("");
  const [day, setDay] = useState(localToday());
  const [charge, setCharge] = useState("");
  const [taker, setTaker] = useState("");
  return (
    <form
      className="grid items-start gap-3 sm:grid-cols-2"
      noValidate
      aria-label={cash ? "Hand over the cash" : "Record that it was sent"}
      onSubmit={(e) => {
        e.preventDefault();
        go(
          cash
            ? { step: "send", received_by: taker.trim() }
            : {
                step: "send",
                reference: reference.trim(),
                day,
                charge: charge.replace(/,/g, "").trim() || null,
              },
        );
      }}
    >
      <h2 className="text-lg font-bold sm:col-span-2">
        {cash ? "Hand over the cash" : "Send it, then record it here"}
      </h2>
      {cash ? (
        <TextField
          label="Who took the cash?"
          value={taker}
          onChange={setTaker}
          error={fields.received_by}
          className="sm:col-span-2"
        />
      ) : (
        <>
          <TextField
            label={r.method === "mpesa" ? "M-Pesa code" : "Bank reference"}
            value={reference}
            onChange={setReference}
            hint="With it, the statement line matches by itself"
            error={fields.reference}
          />
          <Day label="Day it was sent" value={day} onChange={setDay} error={fields.day} />
          <TextField
            label="Charge for sending, KES"
            value={charge}
            onChange={setCharge}
            inputMode="decimal"
            hint="Leave empty if there was none"
            error={fields.charge}
          />
        </>
      )}
      <button
        type="submit"
        className="btn btn-primary self-start sm:col-span-2 sm:justify-self-start"
        disabled={pending || (cash ? !taker.trim() : !reference.trim())}
      >
        {cash ? "The customer has the cash" : "It was sent"}
      </button>
    </form>
  );
}
