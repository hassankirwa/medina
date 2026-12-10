//! Mock opening invoice files (plan `finance` phase 5.1/5.3; BD-59). Like the API: finance
//! (`finance.manage`) checks a file of invoices still open in the old system; the director
//! (`finance.approve`, never whoever checked it) approves it or sends it back with a reason;
//! finance applies an approved file (never whoever approved it), posting one opening invoice
//! per ready row. An invoice number is brought in once. Mock mode reads CSV only. Seeded: the
//! applied November file (the ledger mock's opening invoices), a Mombasa file approved and
//! waiting to be applied, and a Kisumu file waiting for the director. Every name, code and
//! amount is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomer, parseCsv } from "./customers";
import { postOpeningInvoice } from "./financePayments";
import { branches, personas } from "./personas";

type Import = Schemas["OpeningImportDto"];
type Row = Schemas["OpeningInvoiceRowDto"];
type FieldErr = { field: string; message: string };

interface State {
  imports: Import[];
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
}

let state: State;

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;
const FIELDS = [
  "customer_code",
  "invoice_number",
  "invoice_date",
  "due_date",
  "amount_owed",
  "branch_code",
] as const;
const ALIASES: Record<string, string[]> = {
  customer_code: ["customer", "customerno", "account", "accountcode", "accountno"],
  invoice_number: ["invoice", "invoiceno", "invno", "documentno", "docno"],
  invoice_date: ["date", "invdate", "documentdate"],
  due_date: ["due", "duedate"],
  amount_owed: ["amount", "balance", "balancedue", "outstanding", "owed"],
  branch_code: ["branch", "site"],
};
const TERMS_DAYS: Record<string, number> = {
  cash: 0,
  days7: 7,
  days14: 14,
  days30: 30,
  days60: 60,
};
const MONEY = /^\d{1,12}(\.\d{1,2})?$/;
const DATE = /^\d{4}-\d{2}-\d{2}$/;
const squash = (h: string) => h.toLowerCase().replace(/[^a-z0-9]/g, "");
const key = (n: string) => n.trim().toUpperCase();

const cents = (v: string) => {
  const [i = "0", f = ""] = v.split(".");
  return BigInt(i || "0") * 100n + BigInt((f + "00").slice(0, 2));
};
const text = (c: bigint) => `${c / 100n}.${String(c % 100n).padStart(2, "0")}`;
const today = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};
const plusDays = (date: string, days: number) => {
  const d = new Date(`${date}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + days);
  return d.toISOString().slice(0, 10);
};

function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-0000000e${state.seq.toString(16).padStart(4, "0")}`;
}

/** Invoice numbers already brought in: every ready row of an applied file. */
function imported(): Set<string> {
  return new Set(
    state.imports
      .filter((f) => f.status === "applied")
      .flatMap((f) => f.rows.filter((r) => r.checked).map((r) => key(r.checked!.invoice_number))),
  );
}

/** Checks rows as the API does: customer, number once, dates, amount, branch. */
function checkRows(values: Array<Record<string, string>>): Row[] {
  const done = imported();
  const seen = new Map<string, number>();
  return values.map((v, i) => {
    const row = i + 2;
    const errors: FieldErr[] = [];
    const e = (field: string, message: string) => errors.push({ field, message });
    const customer = v.customer_code ? mockCustomer(v.customer_code) : undefined;
    if (!v.customer_code) e("customer_code", "is empty");
    else if (!customer) e("customer_code", `no customer has the code ${v.customer_code.trim()}`);
    const number = v.invoice_number?.trim();
    if (!number) e("invoice_number", "is empty");
    else if (done.has(key(number))) e("invoice_number", `${number} was brought in already`);
    else if (seen.has(key(number)))
      e("invoice_number", `${number} is already in row ${seen.get(key(number))}`);
    else seen.set(key(number), row);
    const date = v.invoice_date?.trim();
    if (!date) e("invoice_date", "is empty");
    else if (!DATE.test(date)) e("invoice_date", `"${date}" is not a date such as 2026-11-14`);
    else if (date > today()) e("invoice_date", "is after today");
    let due = v.due_date?.trim();
    if (due && !DATE.test(due)) e("due_date", `"${due}" is not a date such as 2026-12-14`);
    else if (due && date && due < date) e("due_date", "is before the invoice date");
    if (!due && date && customer) due = plusDays(date, TERMS_DAYS[customer.payment_terms] ?? 30);
    const amount = v.amount_owed?.replace(/,/g, "").trim();
    if (!amount) e("amount_owed", "is empty");
    else if (!MONEY.test(amount) || cents(amount) <= 0n)
      e("amount_owed", "must be more than 0, with at most 2 decimals");
    const branchCode = v.branch_code?.trim().toUpperCase();
    const branch = branchCode
      ? Object.values(branches).find((b) => b.code === branchCode)
      : Object.values(branches).find((b) => b.id === customer?.home_branch_id);
    if (branchCode && !branch) e("branch_code", `no branch has the code ${branchCode}`);
    else if (!branch && customer) e("branch_code", "the customer has no home branch: give one");
    const ok = errors.length === 0;
    return {
      row,
      values: v,
      status: ok ? "ok" : "error",
      errors,
      customer_id: customer?.id ?? null,
      customer_code: customer?.code ?? null,
      customer_name: customer?.name ?? null,
      checked: ok
        ? {
            invoice_number: number!,
            invoice_date: date!,
            due_date: due!,
            amount: text(cents(amount!)),
            branch_id: branch!.id,
            branch_name: branch!.name,
          }
        : null,
    };
  });
}

function build(p: {
  fileName: string;
  values: Array<Record<string, string>>;
  header: string[];
  by: Me;
  at: string;
}): Import {
  const rows = checkRows(p.values);
  const ok = rows.filter((r) => r.status === "ok");
  return {
    id: nextId(),
    file_name: p.fileName,
    sheet: null,
    status: "checked",
    columns: p.header.map((h) => ({
      file_column: h,
      field: fieldOf(h),
      sample: p.values[0]?.[fieldOf(h) ?? ""] ?? "",
    })),
    rows,
    total_rows: rows.length,
    ok_rows: ok.length,
    error_rows: rows.length - ok.length,
    applied_rows: null,
    total: text(ok.reduce((t, r) => t + cents(r.checked!.amount), 0n)),
    checked_by_id: p.by.user_id,
    checked_by_name: p.by.display_name,
    checked_at: p.at,
    approved_by_id: null,
    approved_by_name: null,
    approved_at: null,
    decision_comment: null,
    rejected_by_name: null,
    rejected_at: null,
    applied_by_name: null,
    applied_at: null,
    version: 1,
  };
}

function fieldOf(header: string): string | null {
  const h = squash(header);
  return (
    FIELDS.find((f) => squash(f) === h) ??
    FIELDS.find((f) => (ALIASES[f] ?? []).includes(h)) ??
    null
  );
}

const SEED_HEADER = [...FIELDS];
const rowOf = (
  customer_code: string,
  invoice_number: string,
  invoice_date: string,
  due_date: string,
  amount_owed: string,
  branch_code = "",
) =>
  Object.fromEntries(
    Object.entries({
      customer_code,
      invoice_number,
      invoice_date,
      due_date,
      amount_owed,
      branch_code,
    }).filter(([, v]) => v !== ""),
  );

export function resetFinanceOpening(): void {
  state = { imports: [], keys: new Map(), seq: 0 };
  const finance = meOf("finance");
  const director = meOf("director");
  // Applied: the invoices the ledger mock already holds.
  const applied = build({
    fileName: "open-invoices-2026-11-30.csv",
    header: SEED_HEADER,
    by: finance,
    at: "2026-11-30T15:00:00Z",
    values: [
      rowOf("CUS-00131", "INV-0160", "2026-11-20", "2026-12-20", "9500.00", "KSM"),
      rowOf("CUS-00118", "INV-0231", "2026-12-05", "2027-01-04", "7900.60", "MSA"),
      rowOf("CUS-00118", "INV-0168", "2026-09-27", "2026-10-27", "12400.00"),
      rowOf("CUS-00118", "INV-0197", "2026-11-21", "2026-12-21", "11400.00"),
      rowOf("CUS-00118", "INV-0205", "2026-11-25", "2026-12-25", "26000.00"),
      rowOf("CUS-00087", "INV-0236", "2026-12-01", "2026-12-31", "11600.00"),
    ],
  });
  Object.assign(applied, {
    status: "applied",
    approved_by_id: director.user_id,
    approved_by_name: director.display_name,
    approved_at: "2026-12-01T08:10:00Z",
    applied_by_name: finance.display_name,
    applied_at: "2026-12-01T09:00:00Z",
    applied_rows: applied.ok_rows,
    version: 3,
  });
  state.imports.push(applied);
  // Approved, waiting for finance to apply it.
  const mombasa = build({
    fileName: "mombasa-open-invoices.csv",
    header: SEED_HEADER,
    by: finance,
    at: "2026-12-07T10:00:00Z",
    values: [
      rowOf("CUS-00118", "INV-0214", "2026-12-03", "2027-01-02", "45000.00", "MSA"),
      rowOf("CUS-00118", "INV-0168", "2026-09-27", "2026-10-27", "12400.00", "MSA"),
    ],
  });
  Object.assign(mombasa, {
    status: "approved",
    approved_by_id: director.user_id,
    approved_by_name: director.display_name,
    approved_at: "2026-12-08T09:30:00Z",
    decision_comment: "Agrees with the old system's Mombasa debtors list.",
    version: 2,
  });
  state.imports.push(mombasa);
  // Checked, waiting for the director.
  state.imports.push(
    build({
      fileName: "kisumu-open-invoices.csv",
      header: SEED_HEADER,
      by: finance,
      at: "2026-12-08T16:20:00Z",
      values: [
        rowOf("CUS-00131", "INV-0142", "2026-10-30", "", "4200.00", "KSM"),
        rowOf("CUS-00087", "INV-0219", "2026-11-28", "2026-12-28", "6350.00"),
        rowOf("CUS-09999", "INV-0221", "2026-11-29", "2026-12-29", "1800.00"),
      ],
    }),
  );
}
resetFinanceOpening();

// ---- requests ----

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function err(status: number, code: string, message: string, fields?: FieldErr[]) {
  return {
    status,
    body: { code, message, request_id: "mock-opening", details: fields ? { fields } : {} },
  };
}
const json = (r: { status: number; body: unknown }) =>
  HttpResponse.json(r.body as object, { status: r.status });
const has = (me: Me, p: string) => me.organization_permissions.includes(p);
const reads = (me: Me) =>
  has(me, "finance.read") || has(me, "finance.manage") || has(me, "finance.approve");
const summary = (f: Import): Import => ({ ...f, columns: [], rows: [] });

export const financeOpeningHandlers = [
  http.get("*/api/v1/finance/opening-imports/template", ({ request }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    if (!has(me, "finance.manage")) return json(err(403, "FORBIDDEN", "You need finance.manage."));
    const csv = `${FIELDS.join(",")}\nCUS-00001,OLD-INV-0001,2026-11-14,2026-12-14,12500.00,MAIN\n`;
    return new HttpResponse(csv, {
      headers: {
        "Content-Type": "text/csv; charset=utf-8",
        "Content-Disposition": 'attachment; filename="opening-invoices-template.csv"',
      },
    });
  }),

  http.get("*/api/v1/finance/opening-imports", ({ request }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    if (!reads(me)) return json(err(403, "FORBIDDEN", "You need finance.read."));
    const items = [...state.imports]
      .sort((a, b) => b.checked_at.localeCompare(a.checked_at))
      .map(summary);
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/finance/opening-imports", async ({ request }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    if (!has(me, "finance.manage")) return json(err(403, "FORBIDDEN", "You need finance.manage."));
    const name = new URL(request.url).searchParams.get("file_name") ?? "";
    const invalid = (field: string, message: string) =>
      json(err(422, "VALIDATION_FAILED", "The file can't be read.", [{ field, message }]));
    if (!/\.(csv|xlsx|xls)$/i.test(name))
      return invalid("file_name", "must end in .xlsx, .xls or .csv");
    if (!/\.csv$/i.test(name)) return invalid("file", "mock mode reads CSV files only");
    const cells = parseCsv(await request.text()).filter((r) => r.some((c) => c.trim() !== ""));
    if (cells.length < 2) return invalid("file", "has no rows under the header");
    const [header = [], ...data] = cells;
    for (const required of ["customer_code", "invoice_number", "invoice_date", "amount_owed"])
      if (!header.some((h) => fieldOf(h) === required))
        return invalid(
          `columns.${required}`,
          `no column of the file is "${required}": use the template's column names`,
        );
    const values = data.map((r) =>
      Object.fromEntries(
        header
          .map((h, i) => [fieldOf(h), r[i]?.trim() ?? ""] as const)
          .filter((x): x is [string, string] => !!x[0] && x[1] !== ""),
      ),
    );
    const f = build({ fileName: name, values, header, by: me, at: new Date().toISOString() });
    state.imports.push(f);
    return HttpResponse.json(f, { status: 201 });
  }),

  http.get("*/api/v1/finance/opening-imports/:id", ({ request, params }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    if (!reads(me)) return json(err(403, "FORBIDDEN", "You need finance.read."));
    const f = state.imports.find((x) => x.id === params.id);
    return f ? HttpResponse.json(f) : json(err(404, "NOT_FOUND", "opening import not found"));
  }),

  http.post("*/api/v1/finance/opening-imports/:id/:step", async ({ request, params }) => {
    const me = who(request);
    if (!me) return json(err(401, "UNAUTHENTICATED", "Sign in again."));
    const k = request.headers.get("Idempotency-Key");
    if (!k) return json(err(400, "IDEMPOTENCY_KEY_REQUIRED", "Idempotency-Key is required"));
    const seen = state.keys.get(k);
    if (seen) return json(seen);
    const body = (await request.json()) as Schemas["OpeningImportStepRequest"];
    const r = step(me, String(params.id), String(params.step), body);
    if (r.status < 500) state.keys.set(k, r);
    return json(r);
  }),
];

function step(
  me: Me,
  id: string,
  s: string,
  body: Schemas["OpeningImportStepRequest"],
): { status: number; body: unknown } {
  const f = state.imports.find((x) => x.id === id);
  if (!f) return err(404, "NOT_FOUND", "opening import not found");
  const now = new Date().toISOString();
  if (s === "approve" || s === "reject") {
    if (!has(me, "finance.approve")) return err(403, "FORBIDDEN", "You need finance.approve.");
    const comment = body.comment?.trim() || null;
    if (s === "reject" && !comment)
      return err(422, "VALIDATION_FAILED", "Say why.", [
        { field: "comment", message: "say why the file is sent back" },
      ]);
    if (f.status !== "checked")
      return err(409, "INVALID_STATE", `the file is ${f.status}: it can't be decided again`);
    if (f.checked_by_id === me.user_id)
      return err(403, "SELF_APPROVAL", "you checked this file: someone else decides it");
    if (f.version !== body.expected_version)
      return err(409, "VERSION_CONFLICT", "the file changed since you read it");
    if (s === "approve" && f.ok_rows === 0)
      return err(409, "NOTHING_TO_APPLY", "no row of the file can be brought in");
    if (s === "approve")
      Object.assign(f, {
        status: "approved",
        approved_by_id: me.user_id,
        approved_by_name: me.display_name,
        approved_at: now,
        decision_comment: comment,
      });
    else
      Object.assign(f, {
        status: "rejected",
        rejected_by_name: me.display_name,
        rejected_at: now,
        decision_comment: comment,
      });
    f.version += 1;
    return { status: 200, body: f };
  }
  if (s !== "apply") return err(404, "NOT_FOUND", "no such step");
  if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "You need finance.manage.");
  if (f.status === "checked")
    return err(409, "IMPORT_NEEDS_APPROVAL", "the director approves the file before it is applied");
  if (f.status !== "approved")
    return err(409, "INVALID_STATE", `the file is ${f.status}: it can't be applied`);
  if (f.approved_by_id === me.user_id)
    return err(403, "SELF_APPROVAL", "you approved this file: someone else applies it");
  if (f.version !== body.expected_version)
    return err(409, "VERSION_CONFLICT", "the file changed since you read it");
  const done = imported();
  const twice = f.rows.find((r) => r.checked && done.has(key(r.checked.invoice_number)));
  if (twice)
    return err(
      409,
      "INVOICE_ALREADY_IMPORTED",
      `${twice.checked!.invoice_number} was brought in already: check the file again`,
    );
  const ready = f.rows.filter((r) => r.checked);
  for (const r of ready)
    postOpeningInvoice({
      customerCode: r.customer_code!,
      number: r.checked!.invoice_number,
      date: r.checked!.invoice_date,
      due: r.checked!.due_date,
      amount: r.checked!.amount,
      branchId: r.checked!.branch_id,
      by: me,
      at: now,
    });
  Object.assign(f, {
    status: "applied",
    applied_by_name: me.display_name,
    applied_at: now,
    applied_rows: ready.length,
  });
  f.version += 1;
  return { status: 200, body: f };
}
