//! Finance → Month end → New manual adjustment (plan `finance` phase 9; design J3): lines of
//! debits and credits with a live Difference; "Send for approval" is enabled only at 0.00.
//! The ledger's own rules run when it is sent (active accounts, a customer on receivables
//! lines, a supplier on payables lines, the month open), then the director approves and
//! finance posts it to the Adjustments journal. Opened from a statement line set aside, it
//! starts with that line's money account and amount.

import { useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Plus, Send, Trash2 } from "lucide-react";
import { useState } from "react";
import { ApiError, type Schemas } from "../../../api/client";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, inputClass } from "../../../components/Form";
import { fieldErrors } from "../../../components/fieldErrors";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { useSuppliers } from "../../procurement/api";
import { Loading, NoAccess } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { useFinanceAccounts } from "../api";
import { amount, type FinanceAccount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { CustomerPicker } from "../receipts/CustomerPicker";
import { cents } from "../receipts/payments";
import {
  CLOSE_ERROR,
  adjustmentBody,
  canSend,
  closeAccess,
  emptyLine,
  lineProblem,
  linesFromStatement,
  notBalanced,
  totals,
  type DraftLine,
} from "./close";
import { useCreateAdjustment, useStatementLine } from "./closeApi";
import { CloseNav } from "./CloseNav";

export interface NewAdjustmentSearch {
  /** A statement line set aside: the adjustment starts from it. */
  line?: string;
}

export function NewAdjustmentPage({ line }: NewAdjustmentSearch) {
  const me = useCurrentMe();
  const access = closeAccess(me);
  return (
    <FinanceShell
      tab="close"
      crumbs={[
        { label: "Month end", to: "/finance/close" },
        { label: "Adjustments", to: "/finance/adjustments" },
        { label: "New" },
      ]}
    >
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <CloseNav current="adjustments" />
        {access.manage ? <Start lineId={line} /> : <NoAccess what="Manual adjustments" />}
      </div>
    </FinanceShell>
  );
}

/** Loads the accounts and the statement line, so the form starts from them. */
function Start({ lineId }: { lineId?: string }) {
  const accounts = useFinanceAccounts();
  const statement = useStatementLine(lineId);
  if (accounts.isPending || (lineId && statement.isPending)) return <Loading />;
  if (accounts.error) return <ErrorNotice error={accounts.error} friendly={CLOSE_ERROR} />;
  if (statement.error) return <ErrorNotice error={statement.error} friendly={CLOSE_ERROR} />;
  return <Form accounts={accounts.data} statement={statement.data} />;
}

function Form({
  accounts,
  statement,
}: {
  accounts: FinanceAccount[];
  statement: Schemas["StatementFileLineDto"] | undefined;
}) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const suppliers = useSuppliers({ active: true, limit: 100 });
  const create = useCreateAdjustment();
  const idem = useIdempotencyKey();
  const branches = me.branches.filter((b) => b.branch.active).map((b) => b.branch);
  const active = accounts.filter((a) => a.active);
  const kindOf = (id: string) => active.find((a) => a.id === id)?.kind;
  // A set-aside line starts it: its date, reference and reason, money account and amount.
  const money = statement && active.find((a) => a.kind === statement.source);
  const [branchId, setBranchId] = useState(branches.length === 1 ? branches[0]!.id : "");
  const [date, setDate] = useState(statement?.date ?? localToday());
  const [description, setDescription] = useState(
    statement
      ? `${statement.reference}${statement.set_aside_reason ? `: ${statement.set_aside_reason}` : ""} (${statement.journal_name} statement)`
      : "",
  );
  const [lines, setLines] = useState<DraftLine[]>(
    statement && money
      ? linesFromStatement(statement.amount, money.id)
      : [emptyLine(), emptyLine()],
  );
  const [tried, setTried] = useState(false);

  const t = totals(lines);
  const balanced = cents(t.difference) === 0n;
  const ready = canSend(lines, kindOf, description, branchId);
  const errors =
    create.error instanceof ApiError && create.error.code === "VALIDATION_FAILED"
      ? fieldErrors(create.error.fields)
      : {};
  const change = (i: number, patch: Partial<DraftLine>) =>
    setLines((ls) => ls.map((l, j) => (j === i ? { ...l, ...patch } : l)));

  return (
    <form
      className="flex flex-col gap-5"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        setTried(true);
        if (!ready) return;
        create.mutate(
          {
            key: idem.key(),
            body: {
              branch_id: branchId,
              date,
              description: description.trim(),
              statement_line_id: statement?.id ?? null,
              lines: adjustmentBody(lines, kindOf),
            },
          },
          {
            onSuccess: (a) => {
              idem.renew();
              void navigate({
                to: "/finance/adjustments/$adjustmentId",
                params: { adjustmentId: a.id },
              });
            },
          },
        );
      }}
    >
      <header className="min-w-0">
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
          New manual adjustment
        </h1>
        <p className="mt-1 max-w-3xl text-ink-subtle">
          Debits must equal credits. The director approves it, then finance posts it to the
          Adjustments journal.
        </p>
        {statement && (
          <p className="mt-2 text-sm">
            From statement line <span className="font-mono">{statement.reference}</span>,{" "}
            {formatDate(statement.date)}, KES {amount(statement.amount)}
          </p>
        )}
      </header>

      <section className="glass grid gap-4 px-5 py-5 sm:grid-cols-3 sm:px-7">
        <SelectField
          label="Branch"
          value={branchId}
          placeholder="Choose…"
          options={branches.map((b) => ({ value: b.id, label: b.name }))}
          onChange={setBranchId}
          error={errors.branch_id ?? (tried && !branchId ? "Choose the branch" : undefined)}
        />
        <Field label="Date" hint="Not in the future; its month must be open" error={errors.date}>
          {(f) => (
            <input
              {...f}
              type="date"
              max={localToday()}
              className={inputClass}
              value={date}
              onChange={(e) => setDate(e.target.value)}
            />
          )}
        </Field>
        <Field
          label="Description"
          className="sm:col-span-3"
          error={
            errors.description ??
            (tried && !description.trim() ? "Say what this adjusts" : undefined)
          }
        >
          {(f) => (
            <input
              {...f}
              className={inputClass}
              maxLength={500}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          )}
        </Field>
      </section>

      <section
        aria-labelledby="lines-heading"
        className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <h2 id="lines-heading" className="text-xl font-bold">
          Lines
        </h2>
        <ol className="flex flex-col gap-3">
          {lines.map((l, i) => {
            const kind = kindOf(l.account_id);
            const problem = lineProblem(l, kind);
            return (
              <li
                key={i}
                aria-label={`Line ${i + 1}`}
                className="grid gap-3 rounded-card border border-line bg-white px-4 py-3 sm:grid-cols-6"
              >
                <SelectField
                  label={`Account, line ${i + 1}`}
                  className="sm:col-span-2"
                  value={l.account_id}
                  placeholder="Choose…"
                  options={active.map((a) => ({ value: a.id, label: `${a.code} ${a.name}` }))}
                  onChange={(v) => change(i, { account_id: v })}
                />
                <Field label={`Debit, line ${i + 1}`}>
                  {(f) => (
                    <input
                      {...f}
                      inputMode="decimal"
                      className={clsx(inputClass, "text-right tabular-nums")}
                      value={l.debit}
                      onChange={(e) => change(i, { debit: e.target.value })}
                    />
                  )}
                </Field>
                <Field label={`Credit, line ${i + 1}`}>
                  {(f) => (
                    <input
                      {...f}
                      inputMode="decimal"
                      className={clsx(inputClass, "text-right tabular-nums")}
                      value={l.credit}
                      onChange={(e) => change(i, { credit: e.target.value })}
                    />
                  )}
                </Field>
                <Field label={`Note, line ${i + 1}`} className="sm:col-span-2">
                  {(f) => (
                    <input
                      {...f}
                      className={inputClass}
                      maxLength={200}
                      value={l.description}
                      onChange={(e) => change(i, { description: e.target.value })}
                    />
                  )}
                </Field>
                {kind === "receivable" && (
                  <div className="sm:col-span-6">
                    <CustomerPicker
                      value={l.customer ? { ...l.customer, code: "", home_branch_id: null } : null}
                      onChange={(c) =>
                        change(i, { customer: c ? { id: c.id, name: c.name } : null })
                      }
                    />
                  </div>
                )}
                {kind === "payable" && (
                  <SelectField
                    label={`Supplier, line ${i + 1}`}
                    className="sm:col-span-3"
                    value={l.supplier_id}
                    placeholder={suppliers.isPending ? "Loading…" : "Choose…"}
                    options={(suppliers.data?.items ?? []).map((s) => ({
                      value: s.id,
                      label: s.name,
                    }))}
                    onChange={(v) => change(i, { supplier_id: v })}
                  />
                )}
                <div className="flex flex-wrap items-center justify-between gap-2 sm:col-span-6">
                  <p
                    className={clsx(
                      "text-sm",
                      tried && problem ? "text-danger" : "text-ink-subtle",
                    )}
                  >
                    {problem ?? "Ready"}
                  </p>
                  {lines.length > 2 && (
                    <button
                      type="button"
                      className="btn btn-ghost"
                      onClick={() => setLines((ls) => ls.filter((_, j) => j !== i))}
                    >
                      <Trash2 aria-hidden className="size-4" /> Remove line {i + 1}
                    </button>
                  )}
                </div>
              </li>
            );
          })}
        </ol>
        <div>
          <button
            type="button"
            className="btn btn-outline"
            disabled={lines.length >= 200}
            onClick={() => setLines((ls) => [...ls, emptyLine()])}
          >
            <Plus aria-hidden className="size-4" /> Add a line
          </button>
        </div>
        <dl
          aria-label="Totals"
          className="grid grid-cols-3 gap-3 rounded-card border border-line bg-white px-4 py-3 text-sm"
        >
          <div>
            <dt className="text-ink-subtle">Debits</dt>
            <dd className="font-semibold tabular-nums">KES {amount(t.debits)}</dd>
          </div>
          <div>
            <dt className="text-ink-subtle">Credits</dt>
            <dd className="font-semibold tabular-nums">KES {amount(t.credits)}</dd>
          </div>
          <div>
            <dt className="text-ink-subtle">Difference</dt>
            <dd
              data-testid="difference"
              className={clsx("font-bold tabular-nums", balanced ? "text-success" : "text-danger")}
            >
              {amount(t.difference)}
            </dd>
          </div>
        </dl>
        {!balanced && (
          <p role="status" className="text-sm text-danger">
            {notBalanced(t)}
          </p>
        )}
        {errors.lines && <p className="text-sm text-danger">{errors.lines}</p>}
      </section>

      {create.error &&
        !(create.error instanceof ApiError && create.error.code === "VALIDATION_FAILED") && (
          <ErrorNotice error={create.error} friendly={CLOSE_ERROR} />
        )}
      <div className="flex flex-wrap justify-end gap-2">
        <button
          type="button"
          className="btn btn-ghost"
          onClick={() =>
            void navigate({ to: "/finance/adjustments", search: { status: undefined } })
          }
        >
          Cancel
        </button>
        <button type="submit" className="btn btn-primary" disabled={!ready || create.isPending}>
          {create.isPending ? <Spinner /> : <Send aria-hidden className="size-4" />} Send for
          approval
        </button>
      </div>
    </form>
  );
}
