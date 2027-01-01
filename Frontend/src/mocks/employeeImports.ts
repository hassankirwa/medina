//! Mock employee list imports for mock mode and tests: a CSV checked row by row (example row,
//! role, branch, email, wide access, people who have access), kept as a run and applied once.
//! The rules follow the backend's `employee_import`.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { nameKey, parseCsv } from "./customers";
import { branches, personas } from "./personas";

type Run = Schemas["EmployeeImportDto"];
type Row = Schemas["EmployeeImportRowDto"];

const COLUMNS: Array<[string, string]> = [
  ["name", "Full name"],
  ["email", "Email"],
  ["phone", "Phone"],
  ["department", "Department"],
  ["job_title", "Job title"],
  ["branch", "Branch"],
  ["role", "Role in the system"],
  ["training", "Joining the January training?"],
];

let runs: Run[] = [];
/** Run id → the file's content, standing in for its SHA-256. */
let files = new Map<string, string>();

export function resetEmployeeImports(): void {
  runs = [];
  files = new Map();
  invited = new Map();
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
const manages = (me: Me | null) => has(me, "identity.user.manage");

/** Emails given access by an import, beside the personas. */
let invited = new Map<string, string>();
/** The people an import invited, as the Users list shows them. */
export const importedPeople = () => [...invited].map(([email, name]) => ({ email, name }));

const ROLES = [
  "Telesales agent",
  "Sales clerk",
  "Sales supervisor",
  "Procurement officer",
  "Receiving clerk",
  "Receiving verifier",
  "Warehouse operator",
  "Branch operator",
  "Head of branch",
  "Finance officer",
  "Director",
  "System administrator",
];
const WIDE = ["Finance officer", "Director", "System administrator"];

function people(): Map<string, string> {
  return new Map([...personas.map((p) => [p.email, p.name] as const), ...invited]);
}

function checkRows(rows: Array<Pick<Row, "row" | "values">>): Row[] {
  const known = people();
  const emails = new Map<string, number>();
  const names = new Map<string, number>();
  return rows.map(({ row, values }) => {
    const out: Row = {
      row,
      values,
      status: "ok",
      errors: [],
      notes: [],
      confirm: [],
      left_out: null,
      outcome: null,
    };
    const { name = "", role = "", branch = "" } = values;
    const email = (values.email ?? "").toLowerCase();
    if (/^example\s*:/i.test(name)) {
      const message = "this is the example row: delete it from the file";
      return { ...out, status: "error", errors: [{ field: "name", message }] };
    }
    if (squash(role) === "doesnotusethesystem")
      return { ...out, status: "existing", left_out: "does not use the system" };
    const given = ROLES.find((r) => squash(r) === squash(role));
    if (!given) out.errors.push({ field: "role", message: `"${role}" is not a role in the list` });
    const all = squash(branch) === "allbranches";
    if (!all && !Object.values(branches).some((b) => squash(b.name) === squash(branch)))
      out.errors.push({ field: "branch", message: `no branch is called "${branch}"` });
    if (!/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(email))
      out.errors.push({ field: "email", message: "must be a valid email address" });
    if (!name) out.errors.push({ field: "name", message: "is required" });
    const first = emails.get(email);
    if (email && first !== undefined)
      out.errors.push({ field: "email", message: `row ${first} has the same email` });
    if (out.errors.length > 0) return { ...out, status: "error" };
    emails.set(email, row);
    if (known.has(email))
      return {
        ...out,
        status: "existing",
        left_out: `${known.get(email)} already has access; it is not changed`,
      };
    if (given && WIDE.includes(given)) out.confirm.push(`${given} reaches the whole company`);
    if (all) out.confirm.push("every branch, including ones opened later");
    for (const [e, n] of known)
      if (nameKey(n) === nameKey(name)) out.confirm.push(`${n} (${e}) has the same name`);
    const same = names.get(nameKey(name));
    if (same !== undefined) out.confirm.push(`row ${same} has the same name`);
    else names.set(nameKey(name), row);
    if (out.confirm.length > 0) out.status = "duplicate";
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

export const employeeImportHandlers = [
  http.get("*/api/v1/employee-imports/template", ({ request }) => {
    if (!manages(who(request))) return fail(403, "FORBIDDEN", "You can't import employees.");
    const text = `${COLUMNS.map(([, h]) => h).join(",")}\r\nEXAMPLE: Jane Example,jane@example.test,0700 000 001,Sales,Telesales,Nairobi,Telesales agent,Yes\r\n`;
    return new HttpResponse(text, {
      headers: {
        "Content-Type": "text/csv; charset=utf-8",
        "Content-Disposition": 'attachment; filename="employee-import-template.csv"',
      },
    });
  }),

  http.get("*/api/v1/employee-imports", ({ request }) => {
    const me = who(request);
    if (!manages(me)) return fail(403, "FORBIDDEN", "You can't see employee imports.");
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

  http.post("*/api/v1/employee-imports", async ({ request }) => {
    const me = who(request);
    if (!me || !manages(me)) return fail(403, "FORBIDDEN", "You can't import employees.");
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
        { field: "columns.name", message: "no column of the file is the employee's name" },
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
      id: `23000000-0000-4000-8000-${String(runs.length + 1).padStart(12, "0")}`,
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

  http.get("*/api/v1/employee-imports/:id", ({ request, params }) => {
    const me = who(request);
    if (!manages(me)) return fail(403, "FORBIDDEN", "You can't see employee imports.");
    const run = runs.find((r) => r.id === params.id);
    return run ? HttpResponse.json(run) : fail(404, "NOT_FOUND", "employee import not found");
  }),

  http.post("*/api/v1/employee-imports/:id/apply", async ({ request, params }) => {
    const me = who(request);
    if (!me || !manages(me)) return fail(403, "FORBIDDEN", "You can't apply imports.");
    if (!request.headers.get("Idempotency-Key"))
      return fail(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
    const run = runs.find((r) => r.id === params.id);
    if (!run) return fail(404, "NOT_FOUND", "employee import not found");
    if (run.status === "applied") return HttpResponse.json(run);
    const other = runs.find((r) => r.status === "applied" && files.get(r.id) === files.get(run.id));
    if (other)
      return fail(
        409,
        "FILE_ALREADY_IMPORTED",
        `this file was already imported (as ${other.file_name}); nothing was created`,
      );
    const body = (await request.json()) as Schemas["ApplyEmployeeImportRequest"];
    const confirmed = new Set(body.confirm_rows ?? []);
    const rows = checkRows(run.rows);
    const creates = (r: Row) =>
      r.status === "ok" || (r.status === "duplicate" && confirmed.has(r.row));
    run.rows = rows.map((r) => ({
      ...r,
      outcome: creates(r)
        ? { kind: "created", user_id: `22000000-0000-4000-8000-${String(r.row).padStart(12, "0")}` }
        : {
            kind: "skipped",
            user_id: null,
            reason:
              r.status === "duplicate"
                ? `not confirmed: ${r.confirm.join("; ")}`
                : (r.left_out ?? "has errors: fix the file and import it again"),
          },
    }));
    for (const r of run.rows)
      if (r.outcome?.kind === "created")
        invited.set((r.values.email ?? "").toLowerCase(), r.values.name ?? "");
    const created = run.rows.filter((r) => r.outcome?.kind === "created").length;
    run.status = "applied";
    run.counts = { ...countsOf(run.rows), created, skipped: run.rows.length - created };
    run.applied_by_name = me.display_name;
    run.applied_at = now();
    return HttpResponse.json(run);
  }),
];
