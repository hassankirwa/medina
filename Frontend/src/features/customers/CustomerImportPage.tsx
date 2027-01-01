//! Customers → Import (/customers/import?run=), plan `sales-customers` phase 1b, in the
//! pattern of the price import (B2). Download the template, upload a customer list (.xlsx,
//! .xls or .csv), read every row's check (ready, possible duplicate, already imported,
//! error), tick the possible duplicates that are different customers, then apply: the ready
//! and ticked rows become customers in one go. Errors and rows already imported are never
//! applied; a credit limit in the file is kept on the row and never set. Past runs below.

import { Link, useNavigate } from "@tanstack/react-router";
import { ErrorNotice } from "../../components/ErrorNotice";
import {
  ImportRowItem,
  ImportRuns,
  ImportRunView,
  ImportUpload,
  type ImportWords,
  type RowTick,
} from "../../components/ListImport";
import { Spinner } from "../../components/Spinner";
import { useCurrentMe } from "../me/MeContext";
import { Loading, NoAccess } from "../products/ProductsShell";
import { CustomersShell } from "./CustomersShell";
import { creditAccess } from "./credit";
import { useRaiseImportLimits } from "./creditApi";
import {
  useApplyCustomerImport,
  useCheckCustomerImport,
  useCustomerImport,
  useCustomerImports,
  useDownloadCustomerTemplate,
  type CustomerImport,
  type CustomerImportRow,
} from "./importApi";
import { CUSTOMER_ERROR, customerAccess, DUPLICATE_REASON } from "./labels";

export interface CustomerImportSearch {
  /** The run on screen. */
  run?: string;
}

const WORDS: ImportWords = {
  one: "customer",
  many: "customers",
  existing: "Already imported",
  errors: {
    ...CUSTOMER_ERROR,
    FILE_ALREADY_IMPORTED: "This file was already imported. Nothing was created.",
  },
};

export function CustomerImportPage({ run }: CustomerImportSearch) {
  const me = useCurrentMe();
  const access = customerAccess(me);
  const credit = creditAccess(me);
  const may = access.importStage || access.importApply;
  const runs = useCustomerImports(may);
  return (
    <CustomersShell tab="import" crumbs={[{ label: "Import" }]}>
      {may ? (
        <div className="mx-auto flex max-w-6xl flex-col gap-6">
          <header className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Import customers</h1>
            <p className="mt-1 max-w-2xl text-ink-subtle">
              Bring an existing customer list into Medina. Every row is checked first; nothing is
              created until the check is applied. Changes to customers already imported are not
              applied, and credit limits are kept for credit control, never set.
            </p>
          </header>
          {access.importStage && <Upload />}
          {run && <Run id={run} canApply={access.importApply} canRaise={credit.manage} />}
          <ImportRuns
            runs={runs}
            current={run}
            link={(r) => (
              <Link to="/customers/import" search={{ run: r.id }} className="link">
                {r.file_name}
              </Link>
            )}
          />
        </div>
      ) : (
        <NoAccess what="Customer import" />
      )}
    </CustomersShell>
  );
}

function Upload() {
  const navigate = useNavigate();
  return (
    <ImportUpload
      words={WORDS}
      template={useDownloadCustomerTemplate()}
      check={useCheckCustomerImport()}
      onChecked={(id) => void navigate({ to: "/customers/import", search: { run: id } })}
    />
  );
}

function Run({ id, canApply, canRaise }: { id: string; canApply: boolean; canRaise: boolean }) {
  const run = useCustomerImport(id);
  const apply = useApplyCustomerImport();
  if (run.isPending) return <Loading />;
  if (run.error) return <ErrorNotice error={run.error} friendly={WORDS.errors} />;
  // A new run starts with nothing ticked and no filter.
  return (
    <>
      <ImportRunView
        key={run.data.id}
        words={WORDS}
        run={run.data}
        canApply={canApply}
        apply={apply}
        row={(r, tick) => <RowItem key={r.row} r={r} tick={tick} />}
      />
      {canRaise && run.data.status === "applied" && withLimits(run.data) > 0 && (
        <RaiseLimits key={`limits-${run.data.id}`} run={run.data} />
      )}
    </>
  );
}

/** Customers this run created whose file row carried a credit limit. */
function withLimits(run: CustomerImport): number {
  return run.rows.filter((r) => r.outcome?.kind === "created" && r.values.credit_limit?.trim())
    .length;
}

/** Phase 2: the opening limits an import kept become requests a director decides. */
function RaiseLimits({ run }: { run: CustomerImport }) {
  const raise = useRaiseImportLimits(run.id);
  const n = withLimits(run);
  const done = raise.data;
  return (
    <section
      aria-labelledby="limits-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="limits-heading" className="text-xl font-bold">
        Credit limits from this file
      </h2>
      <p className="text-sm text-ink-subtle">
        {n} {n === 1 ? "customer" : "customers"} created by this import had a credit limit in the
        file. Raise a limit request for each; a director approves them. Limits are never set
        directly.
      </p>
      {done ? (
        <div role="status" className="space-y-2 text-sm">
          <p className="font-semibold text-success">
            {done.raised.length} {done.raised.length === 1 ? "request" : "requests"} raised.
          </p>
          {done.raised.length > 0 && (
            <Link to="/customers/credit/requests" className="link">
              Open limit requests
            </Link>
          )}
          {done.skipped.length > 0 && (
            <ul className="list-disc pl-5 text-ink-subtle">
              {done.skipped.map((s) => (
                <li key={s.customer_code}>
                  {s.customer_code}: {s.reason}
                </li>
              ))}
            </ul>
          )}
        </div>
      ) : (
        <div className="flex flex-col items-start gap-2">
          <ErrorNotice error={raise.error} friendly={WORDS.errors} />
          <button
            type="button"
            className="btn btn-primary"
            disabled={raise.isPending}
            onClick={() => raise.mutate()}
          >
            {raise.isPending ? <Spinner /> : null} Raise limit requests
          </button>
        </div>
      )}
    </section>
  );
}

function RowItem({ r, tick }: { r: CustomerImportRow; tick: RowTick }) {
  const v = r.values;
  return (
    <ImportRowItem
      words={WORDS}
      r={r}
      tick={tick}
      detail={[v.legacy_code, v.customer_type, v.home_branch_code, v.phone, v.town]
        .filter(Boolean)
        .join(" · ")}
      created={
        r.outcome?.kind === "created" &&
        r.outcome.customer_id && (
          <Link
            to="/customers/$customerId"
            params={{ customerId: r.outcome.customer_id }}
            className="link text-sm"
          >
            Created {r.outcome.customer_code}
          </Link>
        )
      }
      existing={
        r.existing && (
          <>
            Legacy code {r.existing.legacy_code} is already{" "}
            <Link
              to="/customers/$customerId"
              params={{ customerId: r.existing.id }}
              className="link"
            >
              {r.existing.code} {r.existing.name}
            </Link>
          </>
        )
      }
      candidates={r.candidates.map((c) => (
        <>
          <Link to="/customers/$customerId" params={{ customerId: c.id }} className="link">
            {c.code} {c.name}
          </Link>{" "}
          <span className="text-ink-subtle">
            ({c.reasons.map((x) => DUPLICATE_REASON[x] ?? x).join(", ")})
          </span>
        </>
      ))}
    />
  );
}
