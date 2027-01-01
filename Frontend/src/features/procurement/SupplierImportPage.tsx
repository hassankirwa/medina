//! Suppliers → Import (/procurement/suppliers/import?run=), working as the customer import does:
//! download the template, upload a supplier list, read every row's check, tick the possible
//! duplicates that are different suppliers, then apply. A supplier already in Medina is never
//! changed; a row without a code is given one. The buyer checks a file and someone with import
//! approval applies it; an approver without Procurement opens the page from its link.

import { Link, useNavigate } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import {
  ImportRowItem,
  ImportRuns,
  ImportRunView,
  ImportUpload,
  type ImportWords,
  type RowTick,
} from "../../components/ListImport";
import { Loading, NoAccess } from "../products/ProductsShell";
import { useProcurementAccess } from "./access";
import {
  useApplySupplierImport,
  useCheckSupplierImport,
  useDownloadSupplierTemplate,
  useSupplierImport,
  useSupplierImports,
  type SupplierImportRow,
} from "./importApi";
import { ProcurementShell } from "./ProcurementShell";

export interface SupplierImportSearch {
  /** The run on screen. */
  run?: string;
}

const WORDS: ImportWords = {
  one: "supplier",
  many: "suppliers",
  existing: "Already in Medina",
  errors: {
    FILE_ALREADY_IMPORTED: "This file was already imported. Nothing was created.",
    DUPLICATE_CODE:
      "Someone added a supplier with one of these codes just now. Nothing was created; try again.",
  },
};

export function SupplierImportPage({ run }: SupplierImportSearch) {
  const access = useProcurementAccess();
  const may = access.importStage || access.importApply;
  const runs = useSupplierImports(may);
  return (
    <ProcurementShell
      tab="suppliers"
      crumbs={[{ label: "Suppliers", to: "/procurement/suppliers" }, { label: "Import" }]}
      allow={access.importApply}
    >
      {may ? (
        <div className="mx-auto flex max-w-6xl flex-col gap-6">
          <header className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Import suppliers</h1>
            <p className="mt-1 max-w-2xl text-ink-subtle">
              Bring an existing supplier list into Medina. Every row is checked first; nothing is
              created until the check is applied. Suppliers already in Medina are not changed, and a
              row without a code is given one.
            </p>
          </header>
          {access.importStage && <Upload />}
          {run && <Run id={run} canApply={access.importApply} />}
          <ImportRuns
            runs={runs}
            current={run}
            link={(r) => (
              <Link to="/procurement/suppliers/import" search={{ run: r.id }} className="link">
                {r.file_name}
              </Link>
            )}
          />
        </div>
      ) : (
        <NoAccess what="Supplier import" />
      )}
    </ProcurementShell>
  );
}

function Upload() {
  const navigate = useNavigate();
  return (
    <ImportUpload
      words={WORDS}
      template={useDownloadSupplierTemplate()}
      check={useCheckSupplierImport()}
      onChecked={(id) =>
        void navigate({ to: "/procurement/suppliers/import", search: { run: id } })
      }
    />
  );
}

function Run({ id, canApply }: { id: string; canApply: boolean }) {
  const run = useSupplierImport(id);
  const apply = useApplySupplierImport();
  if (run.isPending) return <Loading />;
  if (run.error) return <ErrorNotice error={run.error} friendly={WORDS.errors} />;
  // A new run starts with nothing ticked and no filter.
  return (
    <ImportRunView
      key={run.data.id}
      words={WORDS}
      run={run.data}
      canApply={canApply}
      apply={apply}
      row={(r, tick) => <RowItem key={r.row} r={r} tick={tick} />}
    />
  );
}

/** The supplier's page, or its name alone for an approver who cannot open Procurement. */
function SupplierLink({ id, children }: { id: string; children: ReactNode }) {
  const { read } = useProcurementAccess();
  return read ? (
    <Link to="/procurement/suppliers/$supplierId" params={{ supplierId: id }} className="link">
      {children}
    </Link>
  ) : (
    <span className="font-semibold">{children}</span>
  );
}

function RowItem({ r, tick }: { r: SupplierImportRow; tick: RowTick }) {
  const v = r.values;
  return (
    <ImportRowItem
      words={WORDS}
      r={r}
      tick={tick}
      detail={[v.code, v.contact_name, v.phone, v.email].filter(Boolean).join(" · ")}
      created={
        r.outcome?.kind === "created" &&
        r.outcome.supplier_id && (
          <span className="text-sm">
            <SupplierLink id={r.outcome.supplier_id}>
              Created {r.outcome.supplier_code}
            </SupplierLink>
          </span>
        )
      }
      existing={
        r.existing && (
          <>
            Code {r.existing.code} is already{" "}
            <SupplierLink id={r.existing.id}>{r.existing.name}</SupplierLink>
          </>
        )
      }
      candidates={r.candidates.map((c) => (
        <>
          <SupplierLink id={c.id}>
            {c.code} {c.name}
          </SupplierLink>{" "}
          <span className="text-ink-subtle">(same name)</span>
        </>
      ))}
    />
  );
}
