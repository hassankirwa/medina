//! Close the day (plan `finance-revision` F5), phone and desktop: count the cash without
//! seeing what Medina expects, then explain what differs; the head of branch approves by
//! closing. Cash taken to the bank is recorded here too.

import { useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, TextField } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime } from "../../products/labels";
import { Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { FinanceShell } from "../FinanceShell";
import { amount } from "../finance";
import {
  ACCOUNT_STATE,
  DAY_ERROR,
  DAY_STATUS,
  dayBranches,
  firstBranch,
  useBankCash,
  useCountCash,
  useDayStep,
  useDayView,
  useRecentDays,
  type AccountDay,
  type BranchDay,
  type DayView,
} from "./api";
import { Area, Badge, Problem, ReasonDialog } from "./parts";
import { useProblems } from "./problems";
import { TransferList } from "./Transfers";

export function CloseDayPage({ branch, day }: { branch?: string; day?: string }) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const mine = dayBranches(me);
  // Finance and the director open any branch's day from the reconciliation page.
  const branches =
    mine.length > 0 ? mine : me.branches.map((b) => ({ id: b.branch.id, name: b.branch.name }));
  const chosen = branch ?? firstBranch(me, branches);
  const today = localToday();
  const view = useDayView(chosen, day);
  const go = (to: { branch?: string; day?: string }) =>
    void navigate({ to: "/finance/close-day", search: { branch: chosen, day, ...to } });
  return (
    <FinanceShell tab="closeday" counter crumbs={[{ label: "Close the day" }]}>
      <div className="mx-auto flex max-w-3xl flex-col gap-4">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Close the day</h1>
          <p className="mt-1">Count the cash first. Medina then shows what it expected.</p>
        </header>
        <div className="grid gap-3 sm:grid-cols-2">
          <SelectField
            label="Branch"
            value={chosen ?? ""}
            onChange={(b) => go({ branch: b })}
            options={
              branches.some((b) => b.id === chosen) || !view.data
                ? branches.map((b) => ({ value: b.id, label: b.name }))
                : [
                    { value: view.data.branch_id, label: view.data.branch_name },
                    ...branches.map((b) => ({ value: b.id, label: b.name })),
                  ]
            }
          />
          <label className="flex flex-col gap-1.5 text-sm font-semibold">
            Day
            <input
              type="date"
              max={today}
              className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
              value={day ?? today}
              onChange={(e) => go({ day: e.target.value || undefined })}
            />
          </label>
        </div>
        {!chosen ? (
          <p className="glass px-5 py-4">You have no branch to close.</p>
        ) : view.isPending ? (
          <Loading />
        ) : view.error ? (
          <ErrorNotice error={view.error} friendly={DAY_ERROR} />
        ) : (
          <>
            <Day key={`${chosen}-${view.data.day}`} view={view.data} />
            {view.data.can_count && <Banking view={view.data} />}
            <Banked branch={chosen} />
            <Recent branch={chosen} onOpen={(d) => go({ day: d })} />
          </>
        )}
      </div>
    </FinanceShell>
  );
}

function Day({ view }: { view: DayView }) {
  const [again, setAgain] = useState(false);
  const day = view.record;
  return (
    <section
      className="glass flex flex-col gap-4 px-5 py-5"
      aria-label={`${view.branch_name}, ${formatDate(view.day)}`}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-lg font-bold">
          {view.branch_name}, {formatDate(view.day)}
        </h2>
        <Badge of={DAY_STATUS} value={day?.status ?? "not_counted"} />
      </div>
      {day ? (
        <>
          <Cash day={day} />
          {view.can_count &&
            (again ? (
              <Count view={view} again onDone={() => setAgain(false)} />
            ) : (
              <button
                type="button"
                className="btn btn-outline self-start"
                onClick={() => setAgain(true)}
              >
                Count again
              </button>
            ))}
          <Accounts view={view} />
          {day.status === "counted" && (view.can_count || view.can_close) && (
            <Notes key={day.version} view={view} day={day} />
          )}
          <Close view={view} day={day} />
        </>
      ) : view.can_count ? (
        <Count view={view} />
      ) : (
        <p>The branch hasn&apos;t counted its cash for this day.</p>
      )}
    </section>
  );
}

function Count({
  view,
  again = false,
  onDone,
}: {
  view: DayView;
  again?: boolean;
  onDone?: () => void;
}) {
  const count = useCountCash();
  const idem = useIdempotencyKey();
  const [counted, setCounted] = useState("");
  const [reason, setReason] = useState("");
  const { fields } = useProblems(count.error);
  return (
    <form
      className="flex flex-col gap-3"
      noValidate
      aria-label="Count the cash"
      onSubmit={(e) => {
        e.preventDefault();
        count.mutate(
          {
            body: {
              branch_id: view.branch_id,
              day: view.day,
              counted: counted.replace(/,/g, "").trim(),
              reason: again ? reason : null,
            },
            idem: idem.key(),
          },
          { onSuccess: () => onDone?.(), onSettled: idem.renew },
        );
      }}
    >
      <TextField
        label="Cash in the till, KES"
        value={counted}
        onChange={setCounted}
        inputMode="decimal"
        placeholder="0.00"
        hint="Count notes and coins, then type the total"
        error={fields.counted}
      />
      {again && (
        <Area
          label="Why are you counting again?"
          value={reason}
          onChange={setReason}
          error={fields.reason}
        />
      )}
      <Problem error={count.error} shown={again ? ["counted", "reason"] : ["counted"]} />
      <button
        type="submit"
        className="btn btn-primary"
        disabled={count.isPending || counted.trim() === "" || (again && reason.trim() === "")}
      >
        Save the count
      </button>
    </form>
  );
}

function Row({ label, value, strong }: { label: string; value: string; strong?: boolean }) {
  return (
    <div
      className={clsx(
        "flex justify-between gap-3",
        strong && "border-t border-line pt-1 font-bold",
      )}
    >
      <dt>{label}</dt>
      <dd className="tabular-nums">{amount(value)}</dd>
    </div>
  );
}

/** A figure that is taken off: "300.00" → "-300.00"; zero stays zero. */
const less = (v: string) => (Number(v) === 0 ? v : v.startsWith("-") ? v.slice(1) : `-${v}`);

function Cash({ day }: { day: BranchDay }) {
  const c = day.cash;
  const zero = Number(day.difference) === 0;
  const short = day.difference.startsWith("-");
  return (
    <div className="flex flex-col gap-3">
      <dl className="flex flex-col gap-1 text-sm">
        <Row label="In the till at the start" value={c.opening} />
        <Row label="Received from customers" value={c.received} />
        <Row label="Given back to customers" value={less(c.returned)} />
        <Row label="Taken to the bank" value={less(c.banked)} />
        {Number(c.other) !== 0 && <Row label="Other" value={c.other} />}
        <Row label="Expected" value={c.expected} strong />
        <Row label="Counted" value={day.counted} strong />
      </dl>
      <p
        data-testid="cash-difference"
        className={clsx(
          "rounded-control px-3 py-2 font-bold",
          zero ? "bg-success-50 text-success" : "bg-danger-50 text-danger",
        )}
      >
        {zero
          ? "The cash agrees"
          : `KES ${amount(day.difference.replace("-", ""))} ${short ? "short" : "over"}`}
      </p>
      {day.difference_reason && <p className="text-sm">Reason: {day.difference_reason}</p>}
      <p className="text-sm text-ink-subtle">
        Counted by {day.counted_by_name}, {formatDateTime(day.counted_at)}
      </p>
      {day.counts.length > 1 && (
        <details className="text-sm">
          <summary className="cursor-pointer font-semibold">All {day.counts.length} counts</summary>
          <ul className="mt-1 flex flex-col gap-1">
            {day.counts.map((k) => (
              <li key={k.counted_at}>
                KES {amount(k.counted)}, {k.counted_by_name}, {formatDateTime(k.counted_at)}
                {k.reason && `: ${k.reason}`}
              </li>
            ))}
          </ul>
        </details>
      )}
    </div>
  );
}

function Accounts({ view }: { view: DayView }) {
  const row = (label: string, a: AccountDay, stated?: string | null, why?: string | null) => (
    <li className="flex flex-col gap-1 border-t border-line pt-2 text-sm">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="font-semibold">{label}</span>
        <Badge of={ACCOUNT_STATE} value={a.state} />
      </div>
      <span>
        In Medina KES {amount(a.recorded)}
        {a.statement != null
          ? ` · on the statement KES ${amount(a.statement)}`
          : stated != null
            ? ` · on the till's phone KES ${amount(stated)}`
            : ""}
      </span>
      {why && <span>Explained: {why}</span>}
    </li>
  );
  return (
    <ul className="flex flex-col gap-2" aria-label="M-Pesa and Gulf">
      {row("M-Pesa till", view.till, view.record?.till_stated, view.record?.till_explanation)}
      {row("Gulf account", view.gulf, null, view.record?.gulf_explanation)}
    </ul>
  );
}

function Notes({ view, day }: { view: DayView; day: BranchDay }) {
  const save = useDayStep();
  const idem = useIdempotencyKey();
  const [reason, setReason] = useState(day.difference_reason ?? "");
  const [stated, setStated] = useState(day.till_stated ?? "");
  const [till, setTill] = useState(day.till_explanation ?? "");
  const [gulf, setGulf] = useState(day.gulf_explanation ?? "");
  const { fields } = useProblems(save.error);
  const short = Number(day.difference) !== 0;
  const typesTill = view.till.statement == null && Number(view.till.recorded) !== 0;
  const tillWrong = view.till.state !== "agrees";
  const gulfWrong = view.gulf.state === "differs";
  if (!short && !typesTill && !tillWrong && !gulfWrong) return null;
  const changed = (now: string, was: string | null | undefined) =>
    now.trim() !== "" && now.trim() !== (was ?? "") ? now.trim() : null;
  const notes = {
    difference_reason: changed(reason, day.difference_reason),
    till_stated: changed(stated.replace(/,/g, ""), day.till_stated),
    till_explanation: changed(till, day.till_explanation),
    gulf_explanation: changed(gulf, day.gulf_explanation),
  };
  return (
    <form
      className="flex flex-col gap-3 border-t border-line pt-3"
      noValidate
      aria-label="Explain the day"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate(
          { day, move: { step: "notes", notes }, idem: idem.key() },
          { onSettled: idem.renew },
        );
      }}
    >
      {short && (
        <Area
          label="Why is the cash different?"
          value={reason}
          onChange={setReason}
          error={fields.difference_reason}
        />
      )}
      {typesTill && (
        <TextField
          label="M-Pesa received today on the till's phone, KES"
          value={stated}
          onChange={setStated}
          inputMode="decimal"
          error={fields.till_stated}
        />
      )}
      {tillWrong && (
        <Area
          label="Explain the M-Pesa till"
          value={till}
          onChange={setTill}
          error={fields.till_explanation}
          hint="Only if the two amounts can't be made to agree"
        />
      )}
      {gulfWrong && (
        <Area
          label="Explain the Gulf account"
          value={gulf}
          onChange={setGulf}
          error={fields.gulf_explanation}
        />
      )}
      <Problem
        error={save.error}
        shown={["difference_reason", "till_stated", "till_explanation", "gulf_explanation"]}
      />
      <button
        type="submit"
        className="btn btn-outline self-start"
        disabled={save.isPending || Object.values(notes).every((n) => n === null)}
      >
        Save
      </button>
    </form>
  );
}

function Close({ view, day }: { view: DayView; day: BranchDay }) {
  const step = useDayStep();
  const idem = useIdempotencyKey();
  const [reopening, setReopening] = useState(false);
  if (day.status === "closed")
    return (
      <div className="flex flex-col gap-2 border-t border-line pt-3">
        <p className="font-semibold">
          Closed by {day.closed_by_name}
          {day.closed_at && `, ${formatDateTime(day.closed_at)}`}
        </p>
        {view.can_close && view.last_closed === view.day && (
          <button
            type="button"
            className="btn btn-outline self-start"
            onClick={() => setReopening(true)}
          >
            Reopen the day
          </button>
        )}
        {reopening && (
          <ReasonDialog
            title="Reopen the day"
            description="The cash is counted again, and any difference posted is taken back."
            action="Reopen"
            pending={step.isPending}
            error={step.error}
            onClose={() => setReopening(false)}
            onSave={(reason) =>
              step.mutate(
                { day, move: { step: "reopen", reason }, idem: idem.key() },
                { onSuccess: () => setReopening(false), onSettled: idem.renew },
              )
            }
          />
        )}
      </div>
    );
  // Who may not close still sees what is left, except that it needs someone else.
  const left = view.blockers.filter((b) => view.can_close || b.code !== "SAME_PERSON");
  return (
    <div className="flex flex-col gap-3 border-t border-line pt-3">
      {left.length > 0 && (
        <ul aria-label="Before closing" className="list-disc pl-5 text-sm text-danger">
          {left.map((b) => (
            <li key={b.code}>{DAY_ERROR[b.code] ?? b.message}</li>
          ))}
        </ul>
      )}
      {view.can_close ? (
        <button
          type="button"
          className="btn btn-primary"
          disabled={step.isPending || left.length > 0}
          onClick={() =>
            step.mutate(
              { day, move: { step: "close" }, idem: idem.key() },
              { onSettled: idem.renew },
            )
          }
        >
          {Number(day.difference) === 0 ? "Close the day" : "Approve the difference and close"}
        </button>
      ) : (
        <p className="text-sm">The head of branch closes the day.</p>
      )}
      <Problem error={step.error} />
    </div>
  );
}

function Banking({ view }: { view: DayView }) {
  const bank = useBankCash();
  const idem = useIdempotencyKey();
  const [sum, setSum] = useState("");
  const [slip, setSlip] = useState("");
  const { fields } = useProblems(bank.error);
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-label="Cash taken to the bank">
      <h2 className="text-lg font-bold">Cash taken to the bank</h2>
      <form
        className="grid items-start gap-3 sm:grid-cols-2"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          bank.mutate(
            {
              body: {
                branch_id: view.branch_id,
                day: view.day,
                amount: sum.replace(/,/g, "").trim(),
                reference: slip,
              },
              idem: idem.key(),
            },
            {
              onSuccess: () => {
                setSum("");
                setSlip("");
              },
              onSettled: idem.renew,
            },
          );
        }}
      >
        <TextField
          label="Amount banked, KES"
          value={sum}
          onChange={setSum}
          inputMode="decimal"
          error={fields.amount}
        />
        <TextField
          label="Deposit slip number"
          value={slip}
          onChange={setSlip}
          error={fields.reference}
        />
        <div className="flex flex-col gap-3 sm:col-span-2">
          <Problem error={bank.error} shown={["amount", "reference"]} />
          <button
            type="submit"
            className="btn btn-outline self-start"
            disabled={bank.isPending || !sum.trim() || !slip.trim()}
          >
            Record it
          </button>
        </div>
      </form>
    </section>
  );
}

function Banked({ branch }: { branch: string }) {
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-label="Money on its way">
      <h2 className="text-lg font-bold">Money on its way</h2>
      <TransferList branch={branch} open empty="Nothing is on its way to the bank." />
    </section>
  );
}

function Recent({ branch, onOpen }: { branch: string; onOpen: (day: string) => void }) {
  const recent = useRecentDays(branch);
  if (!recent.data || recent.data.length === 0) return null;
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-label="Recent days">
      <h2 className="text-lg font-bold">Recent days</h2>
      <ul className="flex flex-col gap-1 text-sm">
        {recent.data.slice(0, 14).map((d) => (
          <li key={d.id}>
            <button
              type="button"
              className="flex min-h-11 w-full flex-wrap items-center justify-between gap-2 rounded-control px-2 text-left hover:bg-brand-50"
              onClick={() => onOpen(d.day)}
            >
              <span className="font-semibold">{formatDate(d.day)}</span>
              {d.status !== "reopened" && Number(d.difference) !== 0 && (
                <span>difference KES {amount(d.difference)}</span>
              )}
              <Badge of={DAY_STATUS} value={d.status} />
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}
