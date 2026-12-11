//! VAT bad-debt relief on a posted write-off (finance gaps G4). Finance asks for the VAT back on
//! one ground (the invoices are old enough, or the customer is insolvent with evidence); the
//! director approves (never the maker), posting Dr 2215 / Cr 6100; finance then records KRA's
//! answer: refunded into a bank or M-Pesa journal, or refused (the relief is reversed).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { CheckCircle2, Receipt, XCircle } from "lucide-react";
import { useState } from "react";
import type { Schemas } from "../../../api/client";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { formatDate } from "../../products/stockLabels";
import { useFinanceJournals } from "../api";
import { amount } from "../finance";
import { Pill } from "../payables/Pill";
import { useRequestRelief, useStepRelief, type VatRelief } from "./creditApi";
import {
  CREDIT_ERROR,
  RELIEF_GROUND_LABEL,
  RELIEF_STATUS_LABEL,
  RELIEF_STATUS_TONE,
  creditControlAccess,
  reliefLive,
  type WriteOff,
} from "./creditControl";

const num = "px-3 py-2 text-right tabular-nums whitespace-nowrap";

export function VatReliefPanel({ w }: { w: WriteOff }) {
  const access = creditControlAccess(useCurrentMe());
  const live = w.relief.some((r) => reliefLive(r.status));
  if (w.status !== "posted" && w.relief.length === 0) return null;
  return (
    <section
      aria-labelledby="relief-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="relief-heading" className="text-xl font-bold">
        VAT relief
      </h2>
      <p className="text-sm text-ink-subtle">
        The write-off took the full amount to bad debts. The VAT in it can be claimed back from KRA
        once the invoices are old enough or the customer is insolvent.
      </p>
      {w.relief.map((r) => (
        <Claim key={r.id} w={w} r={r} />
      ))}
      {access.writeOff && w.status === "posted" && !live && <RequestForm w={w} />}
    </section>
  );
}

function Claim({ w, r }: { w: WriteOff; r: VatRelief }) {
  const me = useCurrentMe();
  const access = creditControlAccess(me);
  const mine = r.requested_by === me.user_id;
  return (
    <article
      aria-label={`VAT relief ${r.code ?? "request"}`}
      className="flex flex-col gap-3 rounded-control border border-line px-4 py-3"
    >
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-semibold">{r.code ?? "Relief request"}</span>
        <Pill tone={RELIEF_STATUS_TONE[r.status]}>{RELIEF_STATUS_LABEL[r.status]}</Pill>
        <span className="text-sm tabular-nums">VAT KES {amount(r.amount)}</span>
      </div>
      <p className="text-sm">
        {RELIEF_GROUND_LABEL[r.ground]}
        {r.note ? ` · ${r.note}` : ""} · asked by {r.requested_by_name},{" "}
        {formatDateTime(r.requested_at)}
        {r.decided_by_name && r.decided_at && (
          <>
            {" "}
            · {r.status === "withdrawn" ? "withdrawn" : "decided"} by {r.decided_by_name},{" "}
            {formatDateTime(r.decided_at)}
            {r.decision_comment ? `: ${r.decision_comment}` : ""}
          </>
        )}
        {r.outcome_by_name && r.outcome_at && (
          <>
            {" "}
            · KRA&apos;s answer recorded by {r.outcome_by_name}, {formatDateTime(r.outcome_at)}
            {r.outcome_note ? `: ${r.outcome_note}` : ""}
          </>
        )}
      </p>
      <div className="relative overflow-x-auto rounded-control border border-line">
        <table className="w-full min-w-[34rem] text-sm">
          <caption className="sr-only">VAT per invoice</caption>
          <thead className="bg-surface text-left text-xs text-ink-subtle">
            <tr>
              <th scope="col" className="px-3 py-2">
                Invoice
              </th>
              <th scope="col" className="px-3 py-2">
                Dated
              </th>
              <th scope="col" className={num}>
                Gross
              </th>
              <th scope="col" className={num}>
                VAT
              </th>
              <th scope="col" className={num}>
                Written off
              </th>
              <th scope="col" className={num}>
                VAT relieved
              </th>
            </tr>
          </thead>
          <tbody>
            {r.lines.map((l) => (
              <tr key={l.document} className="border-t border-line">
                <th scope="row" className="px-3 py-2 text-left font-semibold">
                  {l.document}
                </th>
                <td className="px-3 py-2">{formatDate(l.invoice_date)}</td>
                <td className={num}>{amount(l.invoice_gross)}</td>
                <td className={num}>{amount(l.invoice_vat)}</td>
                <td className={num}>{amount(l.written_off)}</td>
                <td className={num}>{amount(l.vat)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="text-sm">
        {r.entry_id ? (
          <Link
            to="/finance/journals/$entryId"
            params={{ entryId: r.entry_id }}
            className="font-semibold"
          >
            Relief entry
          </Link>
        ) : (
          "On approval"
        )}
        : Dr 2215 VAT bad-debt relief / Cr 6100 Bad debts, KES {amount(r.amount)}, in Adjustments
        (ADJ).
        {r.outcome_entry_id && (
          <>
            {" "}
            <Link
              to="/finance/journals/$entryId"
              params={{ entryId: r.outcome_entry_id }}
              className="font-semibold"
            >
              {r.status === "refunded" ? "Refund entry" : "Reversal of the relief"}
            </Link>
            .
          </>
        )}
      </p>
      {r.status === "requested" && (access.approve || mine) && (
        <Decide w={w} r={r} mine={mine} manage={access.writeOff} />
      )}
      {r.status === "claimed" && access.writeOff && <Outcome w={w} r={r} />}
    </article>
  );
}

function RequestForm({ w }: { w: WriteOff }) {
  const ask = useRequestRelief(w.id);
  const idem = useIdempotencyKey();
  const [ground, setGround] = useState<Schemas["ReliefGroundDto"]>("insolvency");
  const [note, setNote] = useState("");
  const [missing, setMissing] = useState(false);
  return (
    <form
      aria-label="Claim VAT relief"
      className="flex flex-col gap-3"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        if (ground === "insolvency" && !note.trim()) return setMissing(true);
        ask.mutate(
          { ground, note, key: idem.key() },
          {
            onSuccess: () => {
              idem.renew();
              setNote("");
            },
            onError: (err) => err.status >= 400 && err.status < 500 && idem.renew(),
          },
        );
      }}
    >
      <div className="grid gap-3 sm:grid-cols-2">
        <SelectField
          label="Ground"
          value={ground}
          options={(["insolvency", "age"] as const).map((g) => ({
            value: g,
            label: RELIEF_GROUND_LABEL[g],
          }))}
          onChange={(g) => {
            setGround(g as Schemas["ReliefGroundDto"]);
            idem.renew();
          }}
          hint="Old enough: every invoice older than the years in the credit control setting."
        />
        <Field
          label={ground === "insolvency" ? "What shows it (required)" : "Note"}
          error={missing ? "Say what shows the customer is insolvent." : undefined}
          hint={
            ground === "insolvency"
              ? "Such as a gazette notice. Attach the paper under Evidence."
              : undefined
          }
        >
          {(p) => (
            <input
              {...p}
              className={inputClass}
              maxLength={1000}
              value={note}
              onChange={(e) => {
                setNote(e.target.value);
                setMissing(false);
                idem.renew();
              }}
            />
          )}
        </Field>
      </div>
      <ErrorNotice error={ask.error} friendly={CREDIT_ERROR} />
      <div>
        <button type="submit" className="btn btn-primary" disabled={ask.isPending}>
          {ask.isPending ? <Spinner /> : <Receipt aria-hidden className="size-4" />} Ask the
          director to claim VAT relief
        </button>
      </div>
    </form>
  );
}

function Decide({
  w,
  r,
  mine,
  manage,
}: {
  w: WriteOff;
  r: VatRelief;
  mine: boolean;
  manage: boolean;
}) {
  const access = creditControlAccess(useCurrentMe());
  const step = useStepRelief(w.id);
  const keys = {
    approve: useIdempotencyKey(),
    reject: useIdempotencyKey(),
    withdraw: useIdempotencyKey(),
  };
  const [comment, setComment] = useState("");
  const [missing, setMissing] = useState(false);
  const go = (s: "approve" | "reject" | "withdraw") => {
    if (s === "reject" && !comment.trim()) return setMissing(true);
    step.mutate(
      { id: r.id, step: s, expected_version: r.version, comment, key: keys[s].key() },
      {
        onSuccess: () => keys[s].renew(),
        onError: (err) => err.status >= 400 && err.status < 500 && keys[s].renew(),
      },
    );
  };
  return (
    <div role="region" aria-label="Relief decision" className="flex flex-col gap-3">
      {mine && (
        <p className="text-sm text-ink-subtle">You asked for this. Another approver must decide.</p>
      )}
      {access.approve && !mine && (
        <Field label="Comment" error={missing ? "Say why you reject it." : undefined}>
          {(p) => (
            <textarea
              {...p}
              maxLength={1000}
              className={clsx(inputClass, "min-h-20 py-2")}
              value={comment}
              onChange={(e) => {
                setComment(e.target.value);
                setMissing(false);
                // A different comment is a different request: a retry after a failure must
                // not reuse the key the old comment was sent under.
                keys.approve.renew();
                keys.reject.renew();
                keys.withdraw.renew();
              }}
            />
          )}
        </Field>
      )}
      <ErrorNotice error={step.error} friendly={CREDIT_ERROR} />
      <div className="flex flex-col gap-2 sm:flex-row sm:justify-end">
        {(mine || manage) && (
          <button
            type="button"
            className="btn btn-danger-outline"
            disabled={step.isPending}
            onClick={() => go("withdraw")}
          >
            <XCircle aria-hidden className="size-5" /> Withdraw
          </button>
        )}
        {access.approve && (
          <>
            <button
              type="button"
              className="btn btn-outline"
              disabled={step.isPending || mine}
              onClick={() => go("reject")}
            >
              Reject
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={step.isPending || mine}
              onClick={() => go("approve")}
            >
              {step.isPending ? <Spinner /> : <CheckCircle2 aria-hidden className="size-5" />}{" "}
              Approve &amp; post relief
            </button>
          </>
        )}
      </div>
    </div>
  );
}

function Outcome({ w, r }: { w: WriteOff; r: VatRelief }) {
  const step = useStepRelief(w.id);
  const journals = useFinanceJournals();
  const money = (journals.data ?? []).filter(
    (j) => j.active && (j.kind === "bank" || j.kind === "mpesa"),
  );
  const keys = { refunded: useIdempotencyKey(), refused: useIdempotencyKey() };
  const [journal, setJournal] = useState("");
  const [date, setDate] = useState("");
  const [note, setNote] = useState("");
  const [missing, setMissing] = useState(false);
  const go = (s: "refunded" | "refused") => {
    if (s === "refused" && !note.trim()) return setMissing(true);
    step.mutate(
      {
        id: r.id,
        step: s,
        expected_version: r.version,
        comment: note,
        date,
        journal_id: s === "refunded" ? journal : undefined,
        key: keys[s].key(),
      },
      {
        onSuccess: () => keys[s].renew(),
        onError: (err) => err.status >= 400 && err.status < 500 && keys[s].renew(),
      },
    );
  };
  return (
    <div role="region" aria-label="KRA's answer" className="flex flex-col gap-3">
      <div className="grid gap-3 sm:grid-cols-3">
        <SelectField
          label="Refund paid into"
          value={journal}
          placeholder="The bank journal"
          options={money.map((j) => ({ value: j.id, label: `${j.name} (${j.code})` }))}
          onChange={(j) => {
            setJournal(j);
            keys.refunded.renew();
            keys.refused.renew();
          }}
        />
        <Field label="Date">
          {(p) => (
            <input
              {...p}
              type="date"
              className={inputClass}
              value={date}
              onChange={(e) => {
                setDate(e.target.value);
                keys.refunded.renew();
                keys.refused.renew();
              }}
            />
          )}
        </Field>
        <Field
          label="KRA's answer"
          error={missing ? "Say what KRA said when it refused." : undefined}
        >
          {(p) => (
            <input
              {...p}
              className={inputClass}
              maxLength={500}
              value={note}
              onChange={(e) => {
                setNote(e.target.value);
                setMissing(false);
                keys.refunded.renew();
                keys.refused.renew();
              }}
            />
          )}
        </Field>
      </div>
      <ErrorNotice error={step.error} friendly={CREDIT_ERROR} />
      <div className="flex flex-col gap-2 sm:flex-row sm:justify-end">
        <button
          type="button"
          className="btn btn-danger-outline"
          disabled={step.isPending}
          onClick={() => go("refused")}
        >
          KRA refused
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={step.isPending}
          onClick={() => go("refunded")}
        >
          {step.isPending ? <Spinner /> : <CheckCircle2 aria-hidden className="size-5" />} KRA
          refunded it
        </button>
      </div>
    </div>
  );
}
