//! Finance → Bills → Supplier ageing (design P4; plan `finance` phase 4.4): what Medina owes
//! each supplier on posted bills, by days past due on a date; and a check of one supplier's
//! statement: their balance against Medina's, the difference, and the open items behind it.

import { useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, SelectField, inputClass } from "../../../components/Form";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDate, localToday } from "../../products/stockLabels";
import { amount } from "../finance";
import { FinanceShell } from "../FinanceShell";
import { PayablesNav } from "./PayablesNav";
import { AGEING_BANDS, RUN_ERROR, ageingTotals, runAccess, sign, statementAmount } from "./runs";
import { useAgeing, useStatementCheck, type AgeingRow } from "./runsApi";

export interface AgeingSearch {
  as_of?: string;
  supplier?: string;
}

const DATE = /^\d{4}-\d{2}-\d{2}$/;
/** A zero shows as a dash, as the design does. */
const cell = (v: string) => (sign(v) === 0 ? "—" : amount(v));

export function SupplierAgeingPage(search: AgeingSearch) {
  const access = runAccess(useCurrentMe());
  const navigate = useNavigate();
  const asOf = search.as_of && DATE.test(search.as_of) ? search.as_of : localToday();
  const ageing = useAgeing(asOf, access.read);
  const rows = ageing.data?.rows ?? [];
  const go = (next: AgeingSearch) =>
    void navigate({
      to: "/finance/payables/ageing",
      search: { ...search, ...next },
      replace: true,
    });

  return (
    <FinanceShell tab="bills" crumbs={[{ label: "Supplier ageing" }]}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <PayablesNav current="ageing" />
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Supplier ageing &amp; statement check
          </h1>
          <p className="mt-1 max-w-3xl text-ink-subtle">
            Posted bills still owed, by days past their due date. A payment not yet matched to a
            bill lowers the supplier&apos;s balance.
          </p>
        </header>

        <section
          aria-labelledby="ageing-heading"
          className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
        >
          <div className="flex flex-wrap items-end justify-between gap-3">
            <h2 id="ageing-heading" className="text-xl font-bold">
              What Medina owes by age
            </h2>
            <Field label="As of" className="w-48">
              {(p) => (
                <input
                  {...p}
                  type="date"
                  className={inputClass}
                  value={asOf}
                  onChange={(e) => go({ as_of: e.target.value || undefined })}
                />
              )}
            </Field>
          </div>
          {ageing.isPending ? (
            <Loading />
          ) : ageing.error ? (
            <ErrorNotice error={ageing.error} friendly={RUN_ERROR} />
          ) : rows.length === 0 ? (
            <p>Nothing is owed to any supplier on posted bills.</p>
          ) : (
            <AgeingTable rows={rows} asOf={asOf} />
          )}
        </section>

        <StatementCheck
          suppliers={rows}
          supplier={search.supplier ?? ""}
          onSupplier={(id) => go({ supplier: id || undefined })}
        />
      </div>
    </FinanceShell>
  );
}

function AgeingTable({ rows, asOf }: { rows: AgeingRow[]; asOf: string }) {
  const totals = ageingTotals(rows);
  const anyUnallocated = sign(totals.unallocated) !== 0;
  const th = "px-3 py-2 text-right";
  const num = "px-3 py-2.5 text-right tabular-nums";
  return (
    <div className="overflow-x-auto rounded-control border border-line">
      <table className="w-full min-w-[44rem] border-collapse text-sm">
        <caption className="sr-only">
          Supplier ageing as of {formatDate(asOf)}, in days past due
        </caption>
        <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
          <tr>
            <th scope="col" className="px-3 py-2 text-left">
              Supplier
            </th>
            {AGEING_BANDS.map(([, label]) => (
              <th key={label} scope="col" className={th}>
                {label}
              </th>
            ))}
            {anyUnallocated && (
              <th scope="col" className={th}>
                Unallocated
              </th>
            )}
            <th scope="col" className={th}>
              Owed (KES)
            </th>
          </tr>
        </thead>
        <tbody className="divide-y divide-line">
          {rows.map((r) => (
            <tr key={r.supplier_id}>
              <th scope="row" className="px-3 py-2.5 text-left font-semibold">
                {r.supplier_name}
              </th>
              {AGEING_BANDS.map(([band]) => (
                <td
                  key={band}
                  className={clsx(
                    num,
                    band !== "not_due" && sign(r[band]) !== 0 && "font-semibold text-warning",
                  )}
                >
                  {cell(r[band])}
                </td>
              ))}
              {anyUnallocated && <td className={num}>{cell(r.unallocated)}</td>}
              <td className={clsx(num, "font-bold")}>{amount(r.balance)}</td>
            </tr>
          ))}
        </tbody>
        <tfoot className="border-t-2 border-line bg-brand-50/40 font-bold">
          <tr>
            <th scope="row" className="px-3 py-2.5 text-left">
              Total
            </th>
            {AGEING_BANDS.map(([band]) => (
              <td key={band} className={num}>
                {cell(totals[band])}
              </td>
            ))}
            {anyUnallocated && <td className={num}>{cell(totals.unallocated)}</td>}
            <td className={num}>{amount(totals.balance)}</td>
          </tr>
        </tfoot>
      </table>
    </div>
  );
}

function StatementCheck({
  suppliers,
  supplier,
  onSupplier,
}: {
  suppliers: AgeingRow[];
  supplier: string;
  onSupplier: (id: string) => void;
}) {
  const [typed, setTyped] = useState("");
  const balance = statementAmount(typed);
  const check = useStatementCheck(supplier || null, balance ?? "");
  const c = check.data;
  const diff = c?.difference ?? null;

  return (
    <section
      aria-labelledby="statement-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="statement-heading" className="text-xl font-bold">
        Check against a supplier statement
      </h2>
      <div className="grid gap-4 sm:grid-cols-2">
        <SelectField
          label="Supplier"
          value={supplier}
          placeholder="Choose…"
          options={suppliers.map((s) => ({ value: s.supplier_id, label: s.supplier_name }))}
          onChange={onSupplier}
        />
        <Field
          label="Their statement balance"
          hint="As printed on their statement, e.g. 266,350.00."
          error={balance === null ? "Type an amount such as 266,350.00." : undefined}
        >
          {(p) => (
            <input
              {...p}
              inputMode="decimal"
              className={inputClass}
              value={typed}
              onChange={(e) => setTyped(e.target.value)}
            />
          )}
        </Field>
      </div>
      {!supplier ? (
        <p className="text-sm text-ink-subtle">Choose a supplier with something owed.</p>
      ) : check.isPending ? (
        <Loading />
      ) : check.error ? (
        <ErrorNotice error={check.error} friendly={RUN_ERROR} />
      ) : (
        c && (
          <>
            <dl className="grid max-w-md grid-cols-[1fr_auto] gap-x-6 gap-y-1">
              <dt className="text-ink-subtle">Medina owes (posted bills)</dt>
              <dd className="text-right font-bold tabular-nums">KES {amount(c.our_balance)}</dd>
              {c.statement_balance != null && (
                <>
                  <dt className="text-ink-subtle">Supplier says</dt>
                  <dd className="text-right font-bold tabular-nums">
                    KES {amount(c.statement_balance)}
                  </dd>
                  <dt className="text-ink-subtle">Difference</dt>
                  <dd
                    className={clsx(
                      "text-right font-bold tabular-nums",
                      diff != null && sign(diff) !== 0 ? "text-danger" : "text-success",
                    )}
                  >
                    KES {amount(diff)}
                  </dd>
                </>
              )}
            </dl>
            {diff != null && (
              <p className="text-sm">
                {sign(diff) === 0
                  ? "Their statement agrees with Medina's books."
                  : sign(diff) > 0
                    ? "The supplier claims more than Medina has posted: look for invoices not yet entered or bills not yet posted."
                    : "Medina has posted more than the supplier claims: look for payments or credit notes they have recorded."}
              </p>
            )}
            {c.items.length === 0 ? (
              <p>No open items on Payables for this supplier.</p>
            ) : (
              <div className="overflow-x-auto rounded-control border border-line">
                <table className="w-full min-w-[36rem] border-collapse text-sm">
                  <caption className="sr-only">Open items, oldest first</caption>
                  <thead className="bg-brand-50/60 text-xs font-semibold text-ink-subtle">
                    <tr className="text-left">
                      <th scope="col" className="px-3 py-2">
                        Open item
                      </th>
                      <th scope="col" className="px-3 py-2">
                        Date
                      </th>
                      <th scope="col" className="px-3 py-2">
                        Due
                      </th>
                      <th scope="col" className="px-3 py-2 text-right">
                        Still open (KES)
                      </th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-line">
                    {c.items.map((i) => (
                      <tr key={i.entry_id}>
                        <td className="px-3 py-2.5">
                          {i.kind === "bill" ? (
                            <>
                              {i.reference ?? i.entry_code}
                              {i.supplier_invoice && ` · invoice ${i.supplier_invoice}`}
                            </>
                          ) : (
                            <>
                              Payment {i.entry_code}
                              {i.reference ? ` · ${i.reference}` : ""}
                            </>
                          )}
                        </td>
                        <td className="px-3 py-2.5 whitespace-nowrap">
                          {formatDate(i.entry_date)}
                        </td>
                        <td className="px-3 py-2.5 whitespace-nowrap">
                          {i.due_date ? formatDate(i.due_date) : "—"}
                        </td>
                        <td className="px-3 py-2.5 text-right tabular-nums">
                          {i.kind === "bill" ? "" : "−"}
                          {amount(i.balance_due)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </>
        )
      )}
    </section>
  );
}
