//! User Administration → Import employees (/users/import?run=), working as the supplier import
//! does: upload the employee list, read every row's check, tick the rows that give wide access
//! or repeat a name, then invite. Someone who has access is never changed. Each
//! invited person is emailed a link to choose a password (Users shows how that went).

import { Link, useNavigate } from "@tanstack/react-router";
import { ErrorNotice } from "../../components/ErrorNotice";
import {
  ImportRowItem,
  ImportRuns,
  ImportRunView,
  ImportUpload,
  type ImportWords,
} from "../../components/ListImport";
import { AppShell } from "../../layout/AppShell";
import { effectivePermissions } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import { Loading, NoAccess } from "../products/ProductsShell";
import {
  useApplyEmployeeImport,
  useCheckEmployeeImport,
  useDownloadEmployeeTemplate,
  useEmployeeImport,
  useEmployeeImports,
  type EmployeeImportRow,
} from "./importApi";

export interface EmployeeImportSearch {
  /** The run on screen. */
  run?: string;
}

const WORDS: ImportWords = {
  one: "person",
  many: "people",
  existing: "Left out",
  phones: false,
  errors: {
    FILE_ALREADY_IMPORTED: "This file was already imported. Nobody was invited.",
    ALREADY_MEMBER: "Someone in this file was invited just now. Nobody was invited; try again.",
  },
  confirm: { status: "Needs your tick", filter: "Need your tick", tick: "This is right: invite" },
  verb: { act: "Invite", done: "invited" },
  leftOut: "Rows with errors, rows not ticked and people who have access already are left out.",
};

const joining = (r: EmployeeImportRow) => /^yes$/i.test(r.values.training?.trim() ?? "");

export function EmployeeImportPage({ run }: EmployeeImportSearch) {
  const may = effectivePermissions(useCurrentMe()).has("identity.user.manage");
  const runs = useEmployeeImports(may);
  return (
    <AppShell
      crumbs={[
        { label: "Workspace", to: "/workspace" },
        { label: "User Administration", to: "/users" },
        { label: "Import employees" },
      ]}
    >
      {may ? (
        <div className="mx-auto flex max-w-6xl flex-col gap-6">
          <header className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Import employees</h1>
            <p className="mt-1 max-w-2xl text-ink-subtle">
              Invite people from a list, each with a role and a branch. Every row is checked first;
              nobody is invited until you say so, and nobody&apos;s access is changed. Where login
              emails are set up, each person is then emailed a link to choose their own password;{" "}
              <Link to="/users" className="link">
                Users
              </Link>{" "}
              shows whether it went out.
            </p>
          </header>
          <Upload />
          {run && <Run id={run} />}
          <ImportRuns
            runs={runs}
            current={run}
            created="Invited"
            link={(r) => (
              <Link to="/users/import" search={{ run: r.id }} className="link">
                {r.file_name}
              </Link>
            )}
          />
        </div>
      ) : (
        <NoAccess what="Employee import" />
      )}
    </AppShell>
  );
}

function Upload() {
  const navigate = useNavigate();
  return (
    <ImportUpload
      words={{ ...WORDS, one: "employee" }}
      template={useDownloadEmployeeTemplate()}
      check={useCheckEmployeeImport()}
      onChecked={(id) => void navigate({ to: "/users/import", search: { run: id } })}
    />
  );
}

function Run({ id }: { id: string }) {
  const run = useEmployeeImport(id);
  const apply = useApplyEmployeeImport();
  if (run.isPending) return <Loading />;
  if (run.error) return <ErrorNotice error={run.error} friendly={WORDS.errors} />;
  // A new run starts with nothing ticked and no filter.
  return (
    <ImportRunView
      key={run.data.id}
      words={WORDS}
      run={run.data}
      canApply
      apply={apply}
      only={{ label: "Joining the January training", test: joining }}
      row={(r, tick) => (
        <ImportRowItem
          key={r.row}
          words={WORDS}
          r={r}
          tick={tick}
          detail={[
            r.values.email,
            r.values.role,
            r.values.branch,
            r.values.job_title,
            r.values.department,
            r.values.phone,
          ]
            .filter(Boolean)
            .join(" · ")}
          created={
            r.outcome?.kind === "created" && (
              <span className="text-sm font-semibold text-success">Invited</span>
            )
          }
          why={r.confirm}
          note={r.outcome ? undefined : r.left_out}
        />
      )}
    />
  );
}
