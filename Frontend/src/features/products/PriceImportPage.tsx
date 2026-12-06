//! Products → Price lists → Import & export (/products/price-lists/import?branch=), design
//! screen B2 (BD-45). Four steps: export a list (or the blank template), upload the edited
//! file and match its columns, check every row, and draft one price change request from the
//! rows that change a price. Importing never changes a live price: the draft is submitted and
//! a second person approves it. Costs are never read from a file.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Check, Download, FileUp } from "lucide-react";
import { useMemo, useState, type FormEvent, type ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { ApiError } from "../../api/client";
import { useIdempotencyKey } from "../../lib/idempotency";
import {
  IMPORT_FIELDS,
  useCheckPriceImport,
  useCreateImportedChange,
  useDownloadPriceTemplate,
  useExportPriceList,
  usePriceList,
  saveFile,
  type ColumnChoice,
  type ImportField,
  type PriceChange,
  type PriceFileFormat,
  type PriceImportCheck,
  type PriceImportRow,
  type PriceLevel,
} from "./pricingApi";
import {
  LEVEL_LABEL,
  LEVELS,
  PRICING_ERROR,
  priceChangeNumber,
  usePricingAccess,
} from "./pricingLabels";
import { errorReport, kindOf, type Kind } from "./priceImport";
import { formatMoney, formatPercent } from "./pricingMath";
import { Loading, NoAccess, ProductsShell } from "./ProductsShell";
import { formatDate, localToday } from "./stockLabels";

const CRUMBS = [
  { label: "Price lists", to: "/products/price-lists" },
  { label: "Import & export" },
];

export interface PriceImportSearch {
  /** The list to export first: a branch's id. */
  branch?: string;
}

type Step = 1 | 2 | 3 | 4;

const STEPS: Array<{ step: Step; label: string; sub: string }> = [
  { step: 1, label: "Export or template", sub: "Start from live prices" },
  { step: 2, label: "Upload & match", sub: "Excel or CSV" },
  { step: 3, label: "Check rows", sub: "Rules applied to each row" },
  { step: 4, label: "Create request", sub: "Second person approves" },
];

export function PriceImportPage({ branch }: PriceImportSearch) {
  const access = usePricingAccess();
  const [step, setStep] = useState<Step>(1);
  const [checked, setChecked] = useState<{ file: File; result: PriceImportCheck } | null>(null);
  const [created, setCreated] = useState<PriceChange | null>(null);
  if (!access.prices) {
    return (
      <ProductsShell tab="prices" crumbs={CRUMBS}>
        <NoAccess what="price lists" />
      </ProductsShell>
    );
  }
  const reachable = (s: Step) =>
    s === 1 ||
    (access.manage && s === 2 && !created) ||
    (s === 3 && !!checked && !created) ||
    (s === 4 && !!created);
  const restart = () => {
    setChecked(null);
    setCreated(null);
    setStep(2);
  };
  return (
    <ProductsShell tab="prices" crumbs={CRUMBS}>
      <div className="mx-auto flex max-w-6xl flex-col gap-6">
        <header className="flex flex-col gap-2 sm:flex-row sm:items-end sm:justify-between">
          <div className="min-w-0">
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Import &amp; export price lists
            </h1>
            <p className="mt-1">
              {access.manage
                ? "Export a list, change the new_price column in Excel, and import it back as one draft price change request."
                : "Export what a branch sells at today, as Excel or CSV."}
            </p>
          </div>
          <span className="chip w-fit shrink-0 bg-brand-50 px-2.5 py-0.5 text-xs text-brand-700">
            Excel (.xlsx) or CSV
          </span>
        </header>
        {access.manage && (
          <nav aria-label="Steps">
            <ol className="grid grid-cols-2 gap-2 lg:grid-cols-4">
              {STEPS.map((s) => {
                const on = s.step === step;
                const done = s.step < step;
                return (
                  <li key={s.step}>
                    <button
                      type="button"
                      disabled={!reachable(s.step)}
                      aria-current={on ? "step" : undefined}
                      onClick={() => setStep(s.step)}
                      className={clsx(
                        "flex w-full items-center gap-3 rounded-card px-3 py-2.5 text-left disabled:cursor-not-allowed disabled:opacity-60",
                        on
                          ? "border-2 border-brand-600 bg-brand-50 text-brand-700"
                          : "border border-line bg-white/80 text-ink",
                      )}
                    >
                      <span
                        className={clsx(
                          "grid size-8 shrink-0 place-items-center rounded-full text-sm font-bold",
                          on || done ? "bg-brand-600 text-white" : "bg-surface text-ink-subtle",
                        )}
                      >
                        {done ? <Check aria-label="Done" className="size-4" /> : s.step}
                      </span>
                      <span className="min-w-0">
                        <span className="block text-sm font-bold">{s.label}</span>
                        <span className="block text-xs">{s.sub}</span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ol>
          </nav>
        )}
        {step === 1 && (
          <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
            <ExportCard branch={branch} />
            <TemplateCard />
            {access.manage && (
              <div className="flex justify-end lg:col-span-2">
                <button type="button" className="btn btn-primary" onClick={() => setStep(2)}>
                  Next: upload a file
                </button>
              </div>
            )}
          </div>
        )}
        {step === 2 && access.manage && (
          <UploadStep
            checked={checked}
            onChecked={(file, result) => {
              setChecked({ file, result });
            }}
            onNext={() => setStep(3)}
          />
        )}
        {step === 3 && checked && (
          <CheckStep
            checked={checked}
            onFix={() => setStep(2)}
            onCreated={(c) => {
              setCreated(c);
              setStep(4);
            }}
          />
        )}
        {step === 4 && created && checked && (
          <CreatedStep change={created} fileName={checked.file.name} onAgain={restart} />
        )}
      </div>
    </ProductsShell>
  );
}

// ------------------------------------------------------------------ step 1

const ORG = "ORG";

function ExportCard({ branch }: { branch?: string }) {
  const access = usePricingAccess();
  const list = usePriceList({ limit: 1 });
  const sites = (list.data?.sites ?? []).filter((s) => !s.is_main_warehouse);
  const [picked, setPicked] = useState<string | null>(null);
  const [level, setLevel] = useState<PriceLevel | "">("");
  const [format, setFormat] = useState<PriceFileFormat>("xlsx");
  const exporter = useExportPriceList();
  const options = [
    ...(access.cost ? [{ value: ORG, label: "Organization list (ORG)" }] : []),
    ...sites.map((s) => ({ value: s.branch_id, label: `${s.name} (${s.code})` })),
  ];
  const chosen =
    picked ??
    (branch && options.some((o) => o.value === branch) ? branch : (options[0]?.value ?? ""));
  const name =
    chosen === ORG ? "organization" : (sites.find((s) => s.branch_id === chosen)?.name ?? "");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!chosen) return;
    exporter.mutate({
      branch_id: chosen === ORG ? undefined : chosen,
      level: level || undefined,
      format,
    });
  };
  return (
    <form
      onSubmit={submit}
      aria-labelledby="export-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="export-heading" className="text-xl font-bold">
        Export a price list
      </h2>
      <p className="text-sm">
        Start from what sells today, change the new_price column, then import it back.
      </p>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} />
      ) : options.length === 0 ? (
        <p>No list you can export: you read no branch prices.</p>
      ) : (
        <>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <SelectField label="List" value={chosen} onChange={setPicked} options={options} />
            <SelectField
              label="Price levels"
              value={level}
              onChange={(v) => setLevel(v as PriceLevel | "")}
              options={[
                { value: "", label: "Wholesale and retail" },
                ...LEVELS.map((l) => ({ value: l, label: LEVEL_LABEL[l] })),
              ]}
            />
          </div>
          <FormatChoice value={format} onChange={setFormat} name="export-format" />
          <p className="text-xs text-ink-subtle">
            {access.cost
              ? "Your file includes cost, minimum price, markup and margin. Those columns are read-only and never imported."
              : "Your file holds selling prices only."}
          </p>
          {exporter.error && <ErrorNotice error={exporter.error} />}
          {exporter.isSuccess && (
            <p role="status" className="text-sm text-success">
              Saved {exporter.data}.
            </p>
          )}
          <div className="flex justify-end">
            <button type="submit" className="btn btn-primary" disabled={exporter.isPending}>
              {exporter.isPending ? (
                <Spinner className="size-5" />
              ) : (
                <Download aria-hidden className="size-5" />
              )}
              Export {name} prices
            </button>
          </div>
        </>
      )}
    </form>
  );
}

function FormatChoice({
  value,
  onChange,
  name,
}: {
  value: PriceFileFormat;
  onChange: (v: PriceFileFormat) => void;
  name: string;
}) {
  return (
    <fieldset className="flex flex-col gap-2">
      <legend className="mb-1.5 text-sm font-semibold text-ink">File type</legend>
      <div className="flex flex-wrap gap-2">
        {(
          [
            ["xlsx", "Excel (.xlsx)"],
            ["csv", "CSV (UTF-8)"],
          ] as const
        ).map(([v, label]) => (
          <label
            key={v}
            className={clsx(
              "inline-flex min-h-11 cursor-pointer items-center gap-2 rounded-control border px-3.5 text-sm font-semibold",
              value === v
                ? "border-2 border-brand-600 bg-brand-50 text-brand-700"
                : "border-line bg-white text-ink",
            )}
          >
            <input
              type="radio"
              name={name}
              value={v}
              checked={value === v}
              onChange={() => onChange(v)}
              className="size-4 accent-brand-600"
            />
            {label}
          </label>
        ))}
      </div>
    </fieldset>
  );
}

const TEMPLATE_COLUMNS: Array<[string, string, string]> = [
  ["product_code", "Yes", "The stock code, such as SKU-000101."],
  ["branch_code", "Yes", "ORG for the organization list, or a branch code. One list per file."],
  ["price_level", "Yes", "A level and sale unit, such as WHOLESALE_BOX or RETAIL_STRIP."],
  ["new_price", "Yes", "KES excluding VAT, such as 299.00 (not 299,00). Blank leaves it."],
  ["effective_date", "No", "If given, the request's date. Chosen when you upload."],
  ["product_name, cost…", "No", "Read-only. Never imported."],
];

function TemplateCard() {
  const template = useDownloadPriceTemplate();
  return (
    <section
      aria-labelledby="template-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <h2 id="template-heading" className="text-xl font-bold">
        Import columns
      </h2>
      <div className="overflow-x-auto rounded-card border border-line bg-white">
        <table className="w-full text-sm">
          <thead className="bg-surface text-left text-xs text-ink-subtle">
            <tr>
              <th className="px-3 py-2 font-semibold">Column</th>
              <th className="px-3 py-2 font-semibold">Required</th>
              <th className="px-3 py-2 font-semibold">What goes in it</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {TEMPLATE_COLUMNS.map(([c, req, what]) => (
              <tr key={c}>
                <td className="px-3 py-2 font-mono text-xs whitespace-nowrap">{c}</td>
                <td className="px-3 py-2">{req}</td>
                <td className="px-3 py-2">{what}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="text-xs text-ink-subtle">
        Costs are never imported. A branch&apos;s cost is always the main warehouse cost plus the
        transfer markup in pricing settings.
      </p>
      {template.error && <ErrorNotice error={template.error} />}
      <div className="flex flex-wrap justify-end gap-2">
        {(["xlsx", "csv"] as const).map((f) => (
          <button
            key={f}
            type="button"
            className="btn btn-outline"
            disabled={template.isPending}
            onClick={() => template.mutate(f)}
          >
            <Download aria-hidden className="size-5" /> Blank template (.{f})
          </button>
        ))}
      </div>
    </section>
  );
}

// ------------------------------------------------------------------ step 2

const FIELD_HINT: Record<ImportField, string> = {
  product_code: "Stock code",
  branch_code: "ORG or a branch code",
  price_level: "Level and unit",
  new_price: "KES, excluding VAT",
  effective_date: "Optional",
};

function UploadStep({
  checked,
  onChecked,
  onNext,
}: {
  checked: { file: File; result: PriceImportCheck } | null;
  onChecked: (file: File, result: PriceImportCheck) => void;
  onNext: () => void;
}) {
  const check = useCheckPriceImport();
  const [file, setFile] = useState<File | null>(checked?.file ?? null);
  const [date, setDate] = useState(checked?.result.effective_from ?? localToday());
  // The file's column for each field: what the last check matched, changed here.
  const [choice, setChoice] = useState<ColumnChoice>(() => matched(checked?.result));
  const result = checked && checked.file === file ? checked.result : null;
  const missing = check.error instanceof ApiError ? columnErrors(check.error) : {};

  const run = (columns: ColumnChoice, then?: () => void) => {
    if (!file) return;
    check.mutate(
      { file, effective_from: date, columns },
      {
        onSuccess: (r) => {
          onChecked(file, r);
          setChoice(matched(r));
          then?.();
        },
      },
    );
  };
  const read = (e: FormEvent) => {
    e.preventDefault();
    setChoice({});
    run({});
  };
  const fieldOf = (column: string) => IMPORT_FIELDS.find((f) => choice[f] === column) ?? "";
  const setField = (column: string, field: string) => {
    const next: ColumnChoice = {};
    for (const f of IMPORT_FIELDS) if (choice[f] && choice[f] !== column) next[f] = choice[f];
    if (field) next[field as ImportField] = column;
    setChoice(next);
  };
  const changed =
    !!result && IMPORT_FIELDS.some((f) => (choice[f] ?? "") !== (matched(result)[f] ?? ""));

  return (
    <div className="grid grid-cols-1 gap-6 lg:grid-cols-[minmax(0,5fr)_minmax(0,6fr)]">
      <form
        onSubmit={read}
        aria-labelledby="upload-heading"
        className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <h2 id="upload-heading" className="text-xl font-bold">
          Upload file
        </h2>
        <div className="flex flex-col gap-1.5">
          <label htmlFor="price-file" className="text-sm font-semibold text-ink">
            Excel or CSV file
          </label>
          <input
            id="price-file"
            type="file"
            accept=".xlsx,.xls,.csv,text/csv,application/vnd.openxmlformats-officedocument.spreadsheetml.sheet,application/vnd.ms-excel"
            onChange={(e) => {
              setFile(e.target.files?.[0] ?? null);
              check.reset();
            }}
            className="min-h-11 w-full min-w-0 rounded-control border border-dashed border-brand-300 bg-white/80 px-3 py-2 text-sm file:mr-3 file:rounded-full file:border-0 file:bg-brand-50 file:px-3 file:py-1.5 file:font-semibold file:text-brand-700"
          />
          <p className="text-xs text-ink-subtle">.xlsx, .xls or .csv · up to 5,000 rows, 10 MB</p>
        </div>
        <Field
          label="Prices start on"
          hint="The request's effective date. No change is judged against the prices in force then."
          error={
            check.error instanceof ApiError ? fieldError(check.error, "effective_from") : undefined
          }
        >
          {(p) => (
            <input
              {...p}
              type="date"
              required
              min={localToday()}
              className={inputClass}
              value={date}
              onChange={(e) => {
                setDate(e.target.value);
                check.reset();
              }}
            />
          )}
        </Field>
        {check.error && !Object.keys(missing).length && (
          <ErrorNotice error={check.error} friendly={PRICING_ERROR} />
        )}
        {result && (
          <div className="flex items-center gap-3 rounded-card border border-line bg-white px-3.5 py-3">
            <span className="grid size-10 shrink-0 place-items-center rounded-control bg-success-50 text-xs font-extrabold text-success uppercase">
              {result.format}
            </span>
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm font-bold">{result.file_name}</span>
              <span className="block text-xs text-ink-subtle">
                {result.sheet ? `Sheet “${result.sheet}” · ` : ""}
                {result.rows.length} data {result.rows.length === 1 ? "row" : "rows"} ·{" "}
                {result.list ? `list ${listLabel(result)}` : "no list found"}
              </span>
            </span>
            <span className="chip shrink-0 bg-success-50 px-2.5 py-0.5 text-xs text-success">
              Read OK
            </span>
          </div>
        )}
        <div className="flex justify-end">
          <button
            type="submit"
            className={clsx("btn", result ? "btn-outline" : "btn-primary")}
            disabled={!file || !date || check.isPending}
          >
            {check.isPending ? (
              <Spinner className="size-5" />
            ) : (
              <FileUp aria-hidden className="size-5" />
            )}
            {result ? "Read again" : "Read file"}
          </button>
        </div>
      </form>

      <section
        aria-labelledby="match-heading"
        className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <h2 id="match-heading" className="text-xl font-bold">
          Match columns
        </h2>
        {Object.keys(missing).length > 0 ? (
          <MissingColumns
            missing={missing}
            choice={choice}
            onChange={(f, v) => setChoice({ ...choice, [f]: v || undefined })}
            busy={check.isPending}
            onRetry={() => run(choice)}
          />
        ) : !result ? (
          <p className="text-sm text-ink-subtle">
            Columns are matched by name once the file is read: product_code, branch_code,
            price_level, new_price and effective_date, or names like Code, Branch, Level and New
            price.
          </p>
        ) : (
          <>
            <div className="overflow-x-auto rounded-card border border-line bg-white">
              <table className="w-full text-sm">
                <thead className="bg-surface text-left text-xs text-ink-subtle">
                  <tr>
                    <th className="px-3 py-2 font-semibold">Column in your file</th>
                    <th className="px-3 py-2 font-semibold">Field</th>
                    <th className="px-3 py-2 font-semibold">Sample</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {result.columns.map((c, i) => (
                    <tr key={`${i}-${c.file_column}`}>
                      <td className="px-3 py-2 font-semibold">{c.file_column || "(no name)"}</td>
                      <td className="px-3 py-1.5">
                        <select
                          aria-label={`Field for ${c.file_column || `column ${i + 1}`}`}
                          className={clsx(inputClass, "min-h-9 py-1")}
                          value={fieldOf(c.file_column)}
                          disabled={!c.file_column.trim()}
                          onChange={(e) => setField(c.file_column, e.target.value)}
                        >
                          <option value="">Ignored</option>
                          {IMPORT_FIELDS.map((f) => (
                            <option key={f} value={f}>
                              {f}
                            </option>
                          ))}
                        </select>
                      </td>
                      <td className="max-w-40 truncate px-3 py-2 text-ink-subtle">{c.sample}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <p className="text-xs text-ink-subtle">
              Product names and cost columns are ignored: they are read-only.
            </p>
            <div className="flex justify-end">
              <button
                type="button"
                className="btn btn-primary"
                disabled={check.isPending}
                onClick={() => (changed ? run(choice, onNext) : onNext())}
              >
                {check.isPending && <Spinner className="size-5" />}
                Check rows
              </button>
            </div>
          </>
        )}
      </section>
    </div>
  );
}

function MissingColumns({
  missing,
  choice,
  onChange,
  busy,
  onRetry,
}: {
  missing: Partial<Record<ImportField, string>>;
  choice: ColumnChoice;
  onChange: (field: ImportField, column: string) => void;
  busy: boolean;
  onRetry: () => void;
}) {
  return (
    <>
      <p className="text-sm">
        Some fields have no column with a name we know. Type the name of your file&apos;s column for
        each.
      </p>
      {(Object.keys(missing) as ImportField[]).map((f) => (
        <Field key={f} label={`Column for ${f}`} hint={FIELD_HINT[f]} error={missing[f]}>
          {(p) => (
            <input
              {...p}
              className={inputClass}
              value={choice[f] ?? ""}
              onChange={(e) => onChange(f, e.target.value)}
            />
          )}
        </Field>
      ))}
      <div className="flex justify-end">
        <button type="button" className="btn btn-primary" disabled={busy} onClick={onRetry}>
          {busy && <Spinner className="size-5" />}
          Read with these columns
        </button>
      </div>
    </>
  );
}

function matched(result: PriceImportCheck | null | undefined): ColumnChoice {
  const out: ColumnChoice = {};
  for (const c of result?.columns ?? [])
    if (c.field && (IMPORT_FIELDS as readonly string[]).includes(c.field))
      out[c.field as ImportField] = c.file_column;
  return out;
}

function columnErrors(e: ApiError): Partial<Record<ImportField, string>> {
  const out: Partial<Record<ImportField, string>> = {};
  for (const f of e.fields) {
    const m = /^columns\.(\w+)$/.exec(f.field);
    if (m && (IMPORT_FIELDS as readonly string[]).includes(m[1]!))
      out[m[1] as ImportField] = f.message;
  }
  return out;
}

function fieldError(e: ApiError, field: string): string | undefined {
  return e.fields.find((f) => f.field === field)?.message;
}

function listLabel(r: PriceImportCheck): string {
  const b = r.list?.branch;
  return b ? `${b.name} (${b.code})` : "Organization list (ORG)";
}

// ------------------------------------------------------------------ step 3

const KIND: Record<Kind, { label: string; tone: string; tile: string }> = {
  ready: { label: "Ready", tone: "bg-success-50 text-success", tile: "bg-success-50 text-success" },
  flagged: {
    label: "Margin flagged",
    tone: "bg-warning-50 text-warning",
    tile: "bg-warning-50 text-warning",
  },
  below: {
    label: "Below minimum",
    tone: "bg-danger-50 text-danger",
    tile: "bg-danger-50 text-danger",
  },
  no_change: { label: "No change", tone: "bg-surface text-ink", tile: "bg-surface text-ink" },
  error: {
    label: "Error",
    tone: "bg-danger-50 text-danger",
    tile: "border border-danger/40 bg-white text-danger",
  },
};

const SHOWN = 200;

function CheckStep({
  checked,
  onFix,
  onCreated,
}: {
  checked: { file: File; result: PriceImportCheck };
  onFix: () => void;
  onCreated: (c: PriceChange) => void;
}) {
  const access = usePricingAccess();
  const { result } = checked;
  const create = useCreateImportedChange();
  const key = useIdempotencyKey();
  const [reason, setReason] = useState("");
  const [leaveOut, setLeaveOut] = useState(true);
  const [only, setOnly] = useState<Kind | "all">("all");
  const [limit, setLimit] = useState(SHOWN);
  const kinds = useMemo(() => result.rows.map(kindOf), [result]);
  const tally = (k: Kind) => kinds.filter((x) => x === k).length;
  const okRows = result.rows.filter((r) => r.result === "ok");
  const errN = tally("error");
  const sameN = tally("no_change");
  const costs = access.cost && result.rows.some((r) => !!r.figures);
  const shown = result.rows.filter((_, i) => only === "all" || kinds[i] === only);
  const blocked =
    okRows.length === 0 || !result.list || (!leaveOut && errN + sameN > 0) || !reason.trim();
  const createErrors = create.error instanceof ApiError ? create.error.fields : [];

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (blocked) return;
    create.mutate(
      {
        key: key.key(),
        body: {
          branch_id: result.list?.branch?.branch_id ?? null,
          effective_from: result.effective_from,
          reason: reason.trim(),
          lines: okRows.map((r) => ({
            sku_id: r.sku_id!,
            level: r.level!,
            unit_code: r.unit_code!,
            price: r.new_price!,
          })),
        },
      },
      {
        onSuccess: (c) => {
          key.renew();
          onCreated(c);
        },
      },
    );
  };
  const tiles: Kind[] = costs
    ? ["ready", "flagged", "below", "no_change", "error"]
    : ["ready", "no_change", "error"];

  return (
    <form
      onSubmit={submit}
      aria-labelledby="check-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
    >
      <div className="flex flex-col gap-2 sm:flex-row sm:items-start sm:justify-between">
        <div className="min-w-0">
          <h2 id="check-heading" className="text-xl font-bold break-words">
            Check rows · {result.file_name}
          </h2>
          <p className="text-sm">
            {result.list ? listLabel(result) : "No list"} · prices start{" "}
            {formatDate(result.effective_from)}
          </p>
        </div>
        {costs && result.settings && (
          <ul aria-label="From pricing settings" className="flex flex-wrap gap-2 text-xs">
            <li className="chip border border-line bg-white px-2.5 py-1 text-ink">
              {formatPercent(result.settings.min_markup_main_to_branch)} transfer markup
            </li>
            <li className="chip border border-line bg-white px-2.5 py-1 text-ink">
              {formatPercent(result.settings.min_markup_branch_selling)} minimum{" "}
              {result.settings.markup_basis}
            </li>
          </ul>
        )}
      </div>

      <ul aria-label="Row results" className="flex flex-wrap gap-2">
        {tiles.map((k) => (
          <li key={k} className="min-w-32 flex-1">
            <button
              type="button"
              aria-pressed={only === k}
              onClick={() => {
                setOnly(only === k ? "all" : k);
                setLimit(SHOWN);
              }}
              className={clsx(
                "w-full rounded-card px-3.5 py-2.5 text-left",
                KIND[k].tile,
                only === k && "ring-2 ring-brand-600",
              )}
            >
              <span className="block text-2xl font-extrabold">{tally(k)}</span>
              <span className="block text-sm font-semibold">{KIND[k].label}</span>
            </button>
          </li>
        ))}
      </ul>

      {!result.list && (
        <p role="alert" className="rounded-control bg-danger-50 px-4 py-3 text-sm text-danger">
          No row names a list we know: put ORG or a branch code in branch_code.
        </p>
      )}

      <div className="overflow-x-auto rounded-card border border-line bg-white">
        <table className="w-full min-w-[56rem] text-sm">
          <caption className="sr-only">
            Rows of {result.file_name}
            {only !== "all" ? `, ${KIND[only].label.toLowerCase()} only` : ""}
          </caption>
          <thead className="bg-surface text-left text-xs text-ink-subtle">
            <tr>
              <th className="px-3 py-2 font-semibold">Row</th>
              <th className="px-3 py-2 font-semibold">Product</th>
              <th className="px-3 py-2 font-semibold">Level</th>
              <th className="px-3 py-2 text-right font-semibold">Current</th>
              <th className="px-3 py-2 text-right font-semibold">New</th>
              {costs && (
                <>
                  <th className="px-3 py-2 text-right font-semibold">Cost</th>
                  <th className="px-3 py-2 text-right font-semibold">Minimum</th>
                  <th className="px-3 py-2 text-right font-semibold">New margin</th>
                </>
              )}
              <th className="px-3 py-2 font-semibold">Result</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {shown.slice(0, limit).map((r) => (
              <ImportRow key={r.row} row={r} costs={costs} />
            ))}
          </tbody>
        </table>
      </div>
      {shown.length > limit && (
        <button
          type="button"
          className="btn btn-outline w-full sm:w-auto"
          onClick={() => setLimit((l) => l + SHOWN)}
        >
          Show more rows ({shown.length - limit} left)
        </button>
      )}

      <Field
        label="Reason"
        hint="Why these prices change, for the approver and the history."
        error={createErrors.find((f) => f.field === "reason")?.message}
      >
        {(p) => (
          <textarea
            {...p}
            required
            maxLength={1000}
            className={`${inputClass} min-h-20 py-2`}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
          />
        )}
      </Field>

      {create.error && (
        <div className="flex flex-col gap-2">
          <ErrorNotice error={create.error} friendly={PRICING_ERROR} />
          <LineErrors fields={createErrors} rows={okRows} />
        </div>
      )}

      <div className="flex flex-col gap-3 lg:flex-row lg:items-center">
        {errN + sameN > 0 && (
          <label className="flex items-center gap-2 text-sm font-semibold">
            <input
              type="checkbox"
              checked={leaveOut}
              onChange={(e) => setLeaveOut(e.target.checked)}
              className="size-5 accent-brand-600"
            />
            Leave out {errN} {errN === 1 ? "row" : "rows"} with errors and {sameN} with no change
          </label>
        )}
        {errN + sameN > 0 && (
          <button
            type="button"
            className="text-left text-sm font-semibold text-brand-700 hover:underline"
            onClick={() => downloadReport(result)}
          >
            <Download aria-hidden className="mr-1 inline size-4" />
            Download error report (.csv)
          </button>
        )}
        <span className="flex-1" />
        <button type="button" className="btn btn-outline" onClick={onFix}>
          Upload a fixed file
        </button>
        <button type="submit" className="btn btn-primary" disabled={blocked || create.isPending}>
          {create.isPending && <Spinner className="size-5" />}
          Create price change request · {okRows.length} {okRows.length === 1 ? "line" : "lines"}
        </button>
      </div>
      <p className="text-xs text-ink-subtle">
        Importing never changes a live price. Rows become lines on a draft request that a second
        person approves; a line under the minimum needs an override and a written reason at
        approval.
      </p>
    </form>
  );
}

function ImportRow({ row: r, costs }: { row: PriceImportRow; costs: boolean }) {
  const k = kindOf(r);
  const f = r.figures;
  return (
    <tr className={clsx((k === "error" || k === "below") && "bg-danger-50/40")}>
      <td className="px-3 py-2 font-mono text-xs">{r.row}</td>
      <td className="px-3 py-2">
        <span className="block font-semibold">{r.product_label ?? "—"}</span>
        <span className="block font-mono text-xs text-ink-subtle">{r.product_code || "—"}</span>
      </td>
      <td className="px-3 py-2 font-mono text-xs whitespace-nowrap">{r.price_level || "—"}</td>
      <td className="px-3 py-2 text-right whitespace-nowrap">
        {r.current_price ? formatMoney(r.current_price) : "—"}
        {r.current_source && (
          <span className="block text-xs text-ink-subtle">
            {r.current_source === "branch" ? "branch price" : "organization list"}
          </span>
        )}
      </td>
      <td className="px-3 py-2 text-right font-bold whitespace-nowrap">
        {r.new_price ? formatMoney(r.new_price) : r.new_price_text || "—"}
      </td>
      {costs && (
        <>
          <td className="px-3 py-2 text-right whitespace-nowrap">
            {(f?.branch_cost ?? f?.unit_cost) ? formatMoney(f.branch_cost ?? f.unit_cost) : "—"}
          </td>
          <td className="px-3 py-2 text-right whitespace-nowrap">
            {f?.minimum_price ? formatMoney(f.minimum_price) : "—"}
          </td>
          <td
            className={clsx(
              "px-3 py-2 text-right whitespace-nowrap",
              f?.margin_flagged && "font-semibold text-warning",
            )}
          >
            {f?.margin_percent ? formatPercent(f.margin_percent) : "—"}
          </td>
        </>
      )}
      <td className="px-3 py-2">
        <span className={clsx("chip px-2.5 py-0.5 text-xs", KIND[k].tone)}>{KIND[k].label}</span>
        {r.notes.map((n) => (
          <span key={n} className="mt-1 block text-xs text-ink-subtle">
            {n}
          </span>
        ))}
      </td>
    </tr>
  );
}

/** The create call's line errors, by the file row they came from. */
function LineErrors({
  fields,
  rows,
}: {
  fields: Array<{ field: string; message: string }>;
  rows: PriceImportRow[];
}) {
  const items: ReactNode[] = [];
  for (const f of fields) {
    const m = /^lines\[(\d+)\]/.exec(f.field);
    if (!m) continue;
    const r = rows[Number(m[1])];
    items.push(
      <li key={f.field}>
        Row {r?.row ?? "?"} ({r?.product_code} {r?.price_level}): {f.message}
      </li>,
    );
  }
  if (!items.length) return null;
  return <ul className="list-disc pl-5 text-sm text-danger">{items}</ul>;
}

function downloadReport(result: PriceImportCheck) {
  const base = result.file_name.replace(/\.[^.]+$/, "");
  // The byte order mark tells Excel the file is UTF-8.
  const blob = new Blob(["\uFEFF", errorReport(result)], { type: "text/csv;charset=utf-8" });
  saveFile(blob, `${base}-errors.csv`);
}

// ------------------------------------------------------------------ step 4

function CreatedStep({
  change,
  fileName,
  onAgain,
}: {
  change: PriceChange;
  fileName: string;
  onAgain: () => void;
}) {
  const number = priceChangeNumber(change.number);
  const n = change.lines.length;
  return (
    <section
      aria-labelledby="created-heading"
      className="glass flex flex-col items-center gap-3 px-5 py-10 text-center sm:px-7"
    >
      <span className="grid size-16 place-items-center rounded-full bg-success-50 text-success">
        <Check aria-hidden className="size-8" />
      </span>
      <h2 id="created-heading" className="text-2xl font-bold">
        Draft {number} created with {n} {n === 1 ? "line" : "lines"}
      </h2>
      <p className="max-w-xl text-ink-subtle">
        {change.branch ? `${change.branch.name} (${change.branch.code})` : "Organization list"} ·
        from {fileName}. No price has changed yet. Check the draft and submit it; someone other than
        you approves it.
      </p>
      <div className="flex flex-wrap justify-center gap-2">
        <Link
          to="/products/price-changes/$priceChangeId"
          params={{ priceChangeId: change.id }}
          className="btn btn-primary"
        >
          Open {number}
        </Link>
        <Link to="/products/price-lists" className="btn btn-outline">
          Back to price lists
        </Link>
        <button type="button" className="btn btn-outline" onClick={onAgain}>
          Import another file
        </button>
      </div>
    </section>
  );
}
