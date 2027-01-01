//! Mock supplier list imports for mock mode and tests: a CSV checked row by row (example row,
//! code and name twice, supplier already in Medina, days and Yes/No), kept as a run and applied
//! once. The rules follow the backend's `supplier_import`; contacts and codes are read simply.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { nameKey, parseCsv } from "./customers";
import { personas } from "./personas";
import { addMockSupplier, mockSuppliers } from "./procurement";

type Run = Schemas["SupplierImportDto"];
type Row = Schemas["SupplierImportRowDto"];

const COLUMNS: Array<[string, string]> = [
  ["code", "Supplier code"],
  ["name", "Supplier name"],
  ["contact_name", "Contact person"],
  ["contact_role", "Contact's job"],
  ["phone", "Phone"],
  ["email", "Email"],
  ["payment_terms_days", "Days to pay"],
  ["active", "Still buying from them?"],
];

let runs: Run[] = [];
/** Run id → the file's content, standing in for its SHA-256. */
let files = new Map<string, string>();

export function resetSupplierImports(): void {
  runs = [];
  files = new Map();
}

const now = () => new Date().toISOString();
const squash = (s: string) => s.toLowerCase().replace(/[^a-z0-9]/g, "");

function fail(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
) {
  return HttpResponse.json({ code, message, request_id: "mock", details: { fields } }, { status });
}

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}
const has = (me: Me | null, perm: string) => !!me?.organization_permissions.includes(perm);
const canStage = (me: Me | null) =>
  has(me, "imports.stage") && has(me, "procurement.supplier.manage");
const canApply = (me: Me | null) => has(me, "imports.approve");

const days = (raw: string): number | null | undefined => {
  if (!raw) return null;
  if (/^cash$/i.test(raw)) return 0;
  const m = /^(?:net )?(\d+)(?: days?)?$/i.exec(raw);
  return m && Number(m[1]) <= 365 ? Number(m[1]) : undefined;
};

function checkRows(rows: Array<Pick<Row, "row" | "values">>): Row[] {
  const known = mockSuppliers();
  const codes = new Map<string, number>();
  const names = new Map<string, number>();
  return rows.map(({ row, values }) => {
    const out: Row = {
      row,
      values,
      status: "ok",
      errors: [],
      notes: [],
      candidates: [],
      same_as_row: null,
      existing: null,
      outcome: null,
    };
    const code = (values.code ?? "").toUpperCase();
    if (code === "EXAMPLE") {
      out.errors.push({
        field: "code",
        message: "this is the example row: delete it from the file",
      });
      return { ...out, status: "error" };
    }
    if (!values.name) out.errors.push({ field: "name", message: "is required" });
    if (days(values.payment_terms_days ?? "") === undefined)
      out.errors.push({
        field: "payment_terms_days",
        message: "must be a number of days, such as 90, or 0 to pay at once",
      });
    if (!/^(yes|no|)$/i.test(values.active ?? ""))
      out.errors.push({ field: "active", message: "must be Yes or No" });
    if (/^no$/i.test(values.active ?? ""))
      out.notes.push("not bought from any more: loaded as inactive");
    if (!code) out.notes.push("no code: one is given when the file is loaded");
    else {
      const first = codes.get(code);
      if (first !== undefined)
        out.errors.push({ field: "code", message: `row ${first} has the same code` });
      else codes.set(code, row);
      const s = known.find((x) => x.code.toUpperCase() === code);
      if (s) out.existing = { id: s.id, code: s.code, name: s.name };
    }
    if (out.errors.length > 0) out.status = "error";
    else if (out.existing) out.status = "existing";
    else {
      const key = nameKey(values.name ?? "");
      out.same_as_row = names.get(key) ?? null;
      if (!names.has(key)) names.set(key, row);
      out.candidates = known
        .filter((s) => nameKey(s.name) === key)
        .map((s) => ({ id: s.id, code: s.code, name: s.name }));
      if (out.same_as_row !== null || out.candidates.length > 0) out.status = "duplicate";
    }
    return out;
  });
}

function countsOf(rows: Row[]): Run["counts"] {
  const n = (st: Row["status"]) => rows.filter((r) => r.status === st).length;
  return {
    total: rows.length,
    ok: n("ok"),
    duplicate: n("duplicate"),
    existing: n("existing"),
    error: n("error"),
    created: null,
    skipped: null,
  };
}

function nextCode(taken: Set<string>): string {
  const used = [...taken].map((c) => Number(/^SUP-(\d+)$/.exec(c)?.[1] ?? 0));
  return `SUP-${String(Math.max(0, ...used) + 1).padStart(4, "0")}`;
}

function create(row: Row, taken: Set<string>): NonNullable<Row["outcome"]> {
  const v = row.values;
  const code = v.code?.toUpperCase() || nextCode(taken);
  taken.add(code);
  const s = addMockSupplier({
    code,
    name: v.name ?? "",
    payment_terms_days: days(v.payment_terms_days ?? "") ?? null,
    active: !/^no$/i.test(v.active ?? ""),
    contacts:
      v.phone || v.email || v.contact_name
        ? [
            {
              name: v.contact_name ?? v.name ?? "",
              role: v.contact_role ?? null,
              phone: v.phone ?? null,
              email: v.email ?? null,
            },
          ]
        : [],
  });
  return { kind: "created", supplier_id: s.id, supplier_code: s.code, reason: null };
}

export const supplierImportHandlers = [
  http.get("*/api/v1/supplier-imports/template", ({ request }) => {
    if (!canStage(who(request))) return fail(403, "FORBIDDEN", "You can't import suppliers.");
    const text = `${COLUMNS.map(([, h]) => h).join(",")}\r\nEXAMPLE,Example Supplier Ltd,John Example,Sales representative,0700 000 003,orders@example.test,90,Yes\r\n`;
    return new HttpResponse(text, {
      headers: {
        "Content-Type": "text/csv; charset=utf-8",
        "Content-Disposition": 'attachment; filename="supplier-import-template.csv"',
      },
    });
  }),

  http.get("*/api/v1/supplier-imports", ({ request }) => {
    const me = who(request);
    if (!canStage(me) && !canApply(me))
      return fail(403, "FORBIDDEN", "You can't see supplier imports.");
    const items = [...runs].reverse().map((r) => ({
      id: r.id,
      file_name: r.file_name,
      status: r.status,
      counts: r.counts,
      checked_by_name: r.checked_by_name,
      checked_at: r.checked_at,
      applied_by_name: r.applied_by_name,
      applied_at: r.applied_at,
    }));
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/supplier-imports", async ({ request }) => {
    const me = who(request);
    if (!me || !canStage(me)) return fail(403, "FORBIDDEN", "You can't import suppliers.");
    const file_name = new URL(request.url).searchParams.get("file_name") ?? "";
    if (!/\.csv$/i.test(file_name))
      return fail(422, "VALIDATION_FAILED", "Check the file.", [
        { field: "file", message: "mock mode reads CSV files only" },
      ]);
    const text = await request.text();
    const [header = [], ...data] = parseCsv(text);
    const fields = header.map(
      (h) => COLUMNS.find(([f, name]) => [f, name].some((x) => squash(x) === squash(h)))?.[0],
    );
    if (!fields.includes("name"))
      return fail(422, "VALIDATION_FAILED", "Check the file.", [
        { field: "columns.name", message: "no column of the file is the supplier's name" },
      ]);
    const rows = checkRows(
      data.map((cells, i) => ({
        row: i + 2,
        values: Object.fromEntries(
          fields.flatMap((f, j) => (f && cells[j] ? [[f, cells[j]] as const] : [])),
        ),
      })),
    );
    const run: Run = {
      id: `21000000-0000-4000-8000-${String(runs.length + 1).padStart(12, "0")}`,
      file_name,
      sheet: null,
      status: "checked",
      columns: header.map((h, i) => ({
        file_column: h,
        field: fields[i] ?? null,
        sample: data[0]?.[i] ?? "",
      })),
      rows,
      counts: countsOf(rows),
      checked_by_name: me.display_name,
      checked_at: now(),
      applied_by_name: null,
      applied_at: null,
    };
    runs.push(run);
    files.set(run.id, text);
    return HttpResponse.json(run, { status: 201 });
  }),

  http.get("*/api/v1/supplier-imports/:id", ({ request, params }) => {
    const me = who(request);
    if (!canStage(me) && !canApply(me))
      return fail(403, "FORBIDDEN", "You can't see supplier imports.");
    const run = runs.find((r) => r.id === params.id);
    return run ? HttpResponse.json(run) : fail(404, "NOT_FOUND", "supplier import not found");
  }),

  http.post("*/api/v1/supplier-imports/:id/apply", async ({ request, params }) => {
    const me = who(request);
    if (!me || !canApply(me)) return fail(403, "FORBIDDEN", "You can't apply imports.");
    if (!request.headers.get("Idempotency-Key"))
      return fail(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
    const run = runs.find((r) => r.id === params.id);
    if (!run) return fail(404, "NOT_FOUND", "supplier import not found");
    if (run.status === "applied") return HttpResponse.json(run);
    const other = runs.find((r) => r.status === "applied" && files.get(r.id) === files.get(run.id));
    if (other)
      return fail(
        409,
        "FILE_ALREADY_IMPORTED",
        `this file was already imported (as ${other.file_name}); nothing was created`,
      );
    const body = (await request.json()) as Schemas["ApplySupplierImportRequest"];
    const confirmed = new Set(body.confirm_rows ?? []);
    const rows = checkRows(run.rows);
    const creates = (r: Row) =>
      r.status === "ok" || (r.status === "duplicate" && confirmed.has(r.row));
    // Every code in use, and those the file uses, before any is given.
    const taken = new Set([
      ...mockSuppliers().map((s) => s.code),
      ...rows.filter(creates).flatMap((r) => (r.values.code ? [r.values.code.toUpperCase()] : [])),
    ]);
    run.rows = rows.map((r) => ({
      ...r,
      outcome: creates(r)
        ? create(r, taken)
        : {
            kind: "skipped",
            supplier_id: null,
            supplier_code: null,
            reason:
              r.status === "duplicate"
                ? "possible duplicate, not confirmed as a different supplier"
                : r.status === "existing"
                  ? `already in Medina as ${r.existing?.code}; changes are not imported`
                  : "has errors: fix the file and import it again",
          },
    }));
    const created = run.rows.filter((r) => r.outcome?.kind === "created").length;
    run.status = "applied";
    run.counts = { ...countsOf(run.rows), created, skipped: run.rows.length - created };
    run.applied_by_name = me.display_name;
    run.applied_at = now();
    return HttpResponse.json(run);
  }),
];
