//! Catalogue import home (Appendix A.5 "Import: upload"): stage a file and see past
//! runs. The same file again opens the run it made the first time.

import { Link, useNavigate } from "@tanstack/react-router";
import { ChevronRight, Download, FileUp, Shapes } from "lucide-react";
import { useRef, useState, type FormEvent } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { useCurrentMe } from "../me/MeContext";
import { useCatalogueAccess } from "./access";
import {
  useDownloadProductTemplate,
  useFormMappings,
  useImportRuns,
  useStageFile,
  type ImportKind,
} from "./importApi";
import { KIND_LABEL, RUN_STATUS_LABEL } from "./importLabels";
import { formatDateTime, formatQty } from "./labels";
import { Loading, NoAccess, ProductsShell } from "./ProductsShell";

export function ImportPage() {
  const access = useCatalogueAccess();
  return (
    <ProductsShell tab="import" crumbs={[{ label: "Import" }]}>
      {access.importStage || access.importApprove ? (
        <ImportHome />
      ) : (
        <NoAccess what="catalogue import" />
      )}
    </ProductsShell>
  );
}

function ImportHome() {
  const access = useCatalogueAccess();
  return (
    <div className="mx-auto max-w-5xl space-y-6">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
        <div>
          <h1 className="text-3xl font-extrabold tracking-tight">Import</h1>
          <p className="mt-1">
            Bring products in from a file as catalogue drafts. Nothing is guessed: rows with missing
            or vague details stay in review.
          </p>
        </div>
        {access.importStage && access.importApprove && <MappingsToApprove />}
      </div>
      {access.importStage && <UploadCard />}
      <Runs />
    </div>
  );
}

/** Dosage-form mappings are proposed from the file that needs them. Here they only show to
 *  someone who has one to approve; nobody approves their own. */
function MappingsToApprove() {
  const me = useCurrentMe();
  const proposed = useFormMappings("proposed");
  const count = proposed.data?.filter((m) => m.created_by !== me.user_id).length ?? 0;
  if (count === 0) return null;
  return (
    <Link to="/products/import/mappings" className="btn btn-outline">
      <Shapes aria-hidden className="size-5" /> Dosage-form mappings to approve ({formatQty(count)})
    </Link>
  );
}

const UPLOAD_TITLE: Record<ImportKind, string> = {
  product_template: "Upload the product template",
  catalogue_list: "Upload a product list",
  manufacturer_list: "Upload a manufacturer list",
};

/** The lists kept out of the way: most files are the template. */
const OTHER_KINDS: { kind: ImportKind; about: string }[] = [
  { kind: "catalogue_list", about: "medicine names only, without item codes, packs or suppliers" },
  { kind: "manufacturer_list", about: "codes and names of manufacturers" },
];

/** What a file of each kind must look like. */
const KIND_HINT: Record<ImportKind, string> = {
  product_template:
    "The filled-in product template, Excel or CSV, up to 10 MB: one row for each product and pack. It is checked as soon as you upload it. Load the supplier list first, so each item finds its main supplier. Prices and VAT stay with the file; they are not loaded yet.",
  catalogue_list:
    "A CSV with a header row (save Excel files as “CSV UTF-8” first), up to 20 MB, with the columns Product, Generic name, Strength value, Strength unit and Dosage form; an ATC code column is optional.",
  manufacturer_list:
    "A CSV with a header row (save Excel files as “CSV UTF-8” first), up to 20 MB, with a code and a name for each manufacturer.",
};

function UploadCard() {
  const navigate = useNavigate();
  const stage = useStageFile();
  const template = useDownloadProductTemplate();
  const input = useRef<HTMLInputElement>(null);
  const [kind, setKind] = useState<ImportKind>("product_template");
  const [file, setFile] = useState<File | null>(null);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!file) return;
    stage.mutate(
      { file, kind },
      {
        onSuccess: ({ run, existing }) =>
          void navigate({
            to: "/products/import/$runId",
            params: { runId: run.id },
            search: existing ? { existing: true } : {},
          }),
      },
    );
  };
  const isTemplate = kind === "product_template";
  const choose = (next: ImportKind) => {
    setKind(next);
    // The file chosen for one kind may not be one the other takes.
    setFile(null);
    if (input.current) input.current.value = "";
    stage.reset();
  };
  return (
    <form onSubmit={submit} className="glass px-5 py-6 sm:px-8">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <h2 className="text-xl font-bold">{UPLOAD_TITLE[kind]}</h2>
        {isTemplate ? (
          <button
            type="button"
            className="btn btn-outline"
            disabled={template.isPending}
            onClick={() => template.mutate()}
          >
            <Download aria-hidden className="size-4" /> Download template
          </button>
        ) : (
          <button
            type="button"
            className="btn btn-outline"
            onClick={() => choose("product_template")}
          >
            Back to the product template
          </button>
        )}
      </div>
      <p className="mt-1 text-sm">{KIND_HINT[kind]}</p>
      {template.error && <ErrorNotice error={template.error} className="mt-4" />}
      <div className="mt-5 flex flex-col gap-1.5">
        <label htmlFor="import-file" className="text-sm font-semibold text-ink">
          {isTemplate ? "Excel or CSV file" : "CSV file"}
        </label>
        <input
          id="import-file"
          ref={input}
          type="file"
          accept={isTemplate ? ".xlsx,.xls,.csv" : ".csv,text/csv"}
          onChange={(e) => setFile(e.target.files?.[0] ?? null)}
          className="min-h-11 w-full min-w-0 rounded-control border border-dashed border-brand-300 bg-white/80 px-3 py-2 text-sm file:mr-3 file:rounded-full file:border-0 file:bg-brand-50 file:px-3 file:py-1.5 file:font-semibold file:text-brand-700"
        />
      </div>
      {stage.error && <ErrorNotice error={stage.error} className="mt-4" />}
      <div className="mt-5 flex justify-end">
        <button type="submit" className="btn btn-primary" disabled={!file || stage.isPending}>
          {stage.isPending ? (
            <Spinner className="size-5" />
          ) : (
            <FileUp aria-hidden className="size-5" />
          )}
          Upload
        </button>
      </div>
      {isTemplate && (
        <details className="mt-4 border-t border-line pt-4 text-sm">
          <summary className="cursor-pointer font-semibold text-ink">Other file types</summary>
          <ul className="mt-3 space-y-2">
            {OTHER_KINDS.map((o) => (
              <li key={o.kind} className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <button
                  type="button"
                  className="btn btn-outline min-h-10 px-4 text-sm"
                  onClick={() => choose(o.kind)}
                >
                  {KIND_LABEL[o.kind]}
                </button>
                <span>{o.about}</span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </form>
  );
}

function Runs() {
  const runs = useImportRuns();
  return (
    <section aria-labelledby="runs-heading">
      <h2 id="runs-heading" className="mb-3 text-xl font-bold">
        Runs
      </h2>
      {runs.isPending ? (
        <Loading />
      ) : runs.error ? (
        <ErrorNotice error={runs.error} />
      ) : runs.data.items.length === 0 ? (
        <div className="glass px-6 py-8">
          <StatusScreen icon={FileUp} title="No files yet">
            <p>Uploaded files appear here, newest first.</p>
          </StatusScreen>
        </div>
      ) : (
        <ul aria-label="Import runs" className="glass divide-y divide-line overflow-hidden">
          {runs.data.items.map((r) => (
            <li key={r.id}>
              <Link
                to="/products/import/$runId"
                params={{ runId: r.id }}
                className="flex min-h-16 items-center gap-3 px-4 py-3 transition hover:bg-brand-50/60 sm:px-5"
              >
                <span className="min-w-0 flex-1">
                  <span className="block truncate font-semibold text-ink">{r.file_name}</span>
                  <span className="block text-xs text-ink-subtle">
                    {KIND_LABEL[r.kind]} · {formatQty(r.row_count)} rows · uploaded{" "}
                    {formatDateTime(r.created_at)}
                  </span>
                </span>
                <span className="chip shrink-0 bg-brand-50 px-2.5 py-0.5 text-xs text-brand-700">
                  {RUN_STATUS_LABEL[r.status]}
                </span>
                <ChevronRight aria-hidden className="size-5 shrink-0 text-ink-subtle" />
              </Link>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
