//! Money moved between Medina's own accounts: what is on its way, its statement lines, and
//! finance's form for till or bank money. Never a sale or a customer's payment.

import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, TextField } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDate } from "../../products/stockLabels";
import { Loading } from "../../products/ProductsShell";
import { useFinanceJournals } from "../api";
import { amount, financeAccess } from "../finance";
import {
  DAY_ERROR,
  TRANSFER_STATUS,
  useMoveMoney,
  useTransfers,
  useTransferStep,
  type MoneyTransfer,
  type TransferLine,
} from "./api";
import { Badge, Problem, ReasonDialog } from "./parts";
import { useProblems } from "./problems";

const lineText = (l: TransferLine) =>
  `${l.side === "in" ? "arrived" : "left"} ${formatDate(l.date)}, reference ${l.reference}`;

export function TransferList({
  branch,
  open,
  empty,
}: {
  branch?: string;
  open: boolean;
  empty: string;
}) {
  const list = useTransfers(branch, open);
  if (list.isPending) return <Loading />;
  if (list.error) return <ErrorNotice error={list.error} friendly={DAY_ERROR} />;
  if (list.data.length === 0) return <p className="text-sm text-ink-subtle">{empty}</p>;
  return (
    <ul className="flex flex-col gap-3">
      {list.data.map((t) => (
        <Transfer key={t.id} t={t} />
      ))}
    </ul>
  );
}

function Transfer({ t }: { t: MoneyTransfer }) {
  const me = useCurrentMe();
  const manage = financeAccess(me).manage;
  const head = me.branches.some(
    (b) => b.branch.id === t.branch_id && b.permissions.includes("finance.till.close"),
  );
  const step = useTransferStep();
  const idem = useIdempotencyKey();
  const [asking, setAsking] = useState<"cancel" | TransferLine | null>(null);
  const cancels =
    t.status === "in_transit" && t.lines.length === 0 && (manage || (head && t.kind === "banking"));
  return (
    <li data-testid="transfer" className="flex flex-col gap-1 border-t border-line pt-2 text-sm">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-bold">KES {amount(t.amount)}</span>
        <Badge of={TRANSFER_STATUS} value={t.status} />
        <span className="text-ink-subtle">{t.code}</span>
      </div>
      <span>
        {t.from_name} to {t.to_name}, {formatDate(t.sent_on)}
        {t.reference && `, ${t.kind === "banking" ? "slip" : "reference"} ${t.reference}`}
        {Number(t.charge) !== 0 && `, charge KES ${amount(t.charge)}`}
      </span>
      {t.lines.map((l) => (
        <span key={l.line_id} className="flex flex-wrap items-center gap-2">
          On the statement: {lineText(l)}
          {manage && (
            <button type="button" className="btn btn-ghost" onClick={() => setAsking(l)}>
              Wrong line
            </button>
          )}
        </span>
      ))}
      {t.suggestions.map((l) => (
        <span key={l.line_id} className="flex flex-wrap items-center gap-2">
          May be: {lineText(l)}
          {manage && (
            <button
              type="button"
              className="btn btn-outline"
              disabled={step.isPending}
              aria-label={`Confirm ${l.reference} for ${t.code}`}
              onClick={() =>
                step.mutate(
                  { transfer: t, move: { step: "match", line: l }, idem: idem.key() },
                  { onSettled: idem.renew },
                )
              }
            >
              Confirm
            </button>
          )}
        </span>
      ))}
      {cancels && (
        <button
          type="button"
          className="btn btn-ghost self-start"
          onClick={() => setAsking("cancel")}
        >
          Cancel this
        </button>
      )}
      {!asking && <Problem error={step.error} />}
      {asking && (
        <ReasonDialog
          title={asking === "cancel" ? `Cancel ${t.code}` : "This line is something else"}
          description={
            asking === "cancel"
              ? "The money goes back to the account it left."
              : "The statement line is open again for finance to match."
          }
          action={asking === "cancel" ? "Cancel the transfer" : "Undo the match"}
          pending={step.isPending}
          error={step.error}
          onClose={() => setAsking(null)}
          onSave={(reason) =>
            step.mutate(
              {
                transfer: t,
                move:
                  asking === "cancel"
                    ? { step: "cancel", reason }
                    : { step: "unmatch", line: asking, reason },
                idem: idem.key(),
              },
              { onSuccess: () => setAsking(null), onSettled: idem.renew },
            )
          }
        />
      )}
    </li>
  );
}

const BLANK = { from: "", to: "", amount: "", charge: "", reference: "" };

/** Till or bank money finance moved: recorded once. */
export function MoveMoney() {
  const journals = useFinanceJournals(true);
  const move = useMoveMoney();
  const idem = useIdempotencyKey();
  const [f, setF] = useState(BLANK);
  const { fields } = useProblems(move.error);
  const accounts = (journals.data ?? [])
    .filter((j) => j.active && (j.kind === "mpesa" || j.kind === "bank"))
    .map((j) => ({ value: j.id, label: j.name }));
  const set = (k: keyof typeof BLANK) => (v: string) => setF((was) => ({ ...was, [k]: v }));
  return (
    <form
      className="grid items-start gap-3 sm:grid-cols-2"
      noValidate
      aria-label="Record money moved"
      onSubmit={(e) => {
        e.preventDefault();
        move.mutate(
          {
            body: {
              from_journal_id: f.from,
              to_journal_id: f.to,
              amount: f.amount.replace(/,/g, "").trim(),
              charge: f.charge.replace(/,/g, "").trim() || null,
              reference: f.reference.trim() || null,
            },
            idem: idem.key(),
          },
          { onSuccess: () => setF(BLANK), onSettled: idem.renew },
        );
      }}
    >
      <SelectField
        label="From"
        value={f.from}
        onChange={set("from")}
        options={accounts}
        placeholder="Choose…"
        error={fields.from_journal_id}
      />
      <SelectField
        label="To"
        value={f.to}
        onChange={set("to")}
        options={accounts.filter((a) => a.value !== f.from)}
        placeholder="Choose…"
        error={fields.to_journal_id}
      />
      <TextField
        label="Amount that arrives, KES"
        value={f.amount}
        onChange={set("amount")}
        inputMode="decimal"
        error={fields.amount}
      />
      <TextField
        label="Charge on top, KES"
        value={f.charge}
        onChange={set("charge")}
        inputMode="decimal"
        hint="Leave empty if there was none"
        error={fields.charge}
      />
      <TextField
        label="M-Pesa or bank reference"
        value={f.reference}
        onChange={set("reference")}
        hint="With it, the statement lines match by themselves"
        error={fields.reference}
        className="sm:col-span-2"
      />
      <div className="flex flex-col gap-3 sm:col-span-2">
        <Problem
          error={move.error}
          shown={["from_journal_id", "to_journal_id", "amount", "charge", "reference"]}
        />
        <button
          type="submit"
          className="btn btn-primary self-start"
          disabled={move.isPending || !f.from || !f.to || !f.amount.trim()}
        >
          Record it
        </button>
      </div>
    </form>
  );
}
