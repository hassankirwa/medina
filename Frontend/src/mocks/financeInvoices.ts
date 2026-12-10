//! Mock sales invoices (plan `finance` phase 7.7; designs F1–F3): deliveries ready to invoice,
//! drafting them, bulk and single issue (each on its own, one refusal never stops the others),
//! cancelling a draft, the PDF, and share links to the invoice contact. Like the API: reading
//! needs finance.read, .manage or .approve (a credit note raiser reads their sites' invoices,
//! one site at a time); writing needs finance.manage. Seeded: an issued branded invoice part
//! paid (Coast Care), an issued plain one (Neema Mini Mart), a draft (Uhuru Clinic), a draft that
//! refuses to issue until opening invoices are imported (Jamii Dispensary), and deliveries
//! waiting. Prices and rates are made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomer } from "./customers";
import { branches, personas } from "./personas";

type Invoice = Schemas["InvoiceDto"];
type Line = Schemas["InvoiceLineDto"];
type Ready = Schemas["ReadyDeliveryDto"];
type FieldErr = { field: string; message: string };

interface State {
  invoices: Invoice[];
  ready: Ready[];
  /** Customers still waiting for their opening invoices (Q4). */
  noOpening: Set<string>;
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
  number: number;
}

let state: State;

const today = () => new Date().toISOString().slice(0, 10);
const addDays = (d: string, n: number) =>
  new Date(Date.parse(`${d}T00:00:00Z`) + n * 86_400_000).toISOString().slice(0, 10);
const userOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;

function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-00000071${state.seq.toString(16).padStart(4, "0")}`;
}

const toCents = (v: string) => Math.round(Number(v) * 100);
const money = (c: number) => (c / 100).toFixed(2);

function line(
  no: number,
  product: string,
  quantity: number,
  price: string,
  tax: "S16" | "Z0" = "S16",
): Line {
  const net = toCents(price) * quantity;
  const vat = tax === "S16" ? Math.round(net * 0.16) : 0;
  return {
    line_no: no,
    delivery_id: nextId(),
    order_line_no: no,
    sku_id: nextId(),
    product_id: `00000000-0000-4000-8000-0000000f${String(product.length).padStart(4, "0")}`,
    product_name: product,
    unit_code: "BOX",
    quantity,
    unit_price: price,
    tax_code: tax,
    tax_kind: tax === "S16" ? "vat_standard" : "vat_zero",
    tax_rate: tax === "S16" ? "16" : "0",
    net: money(net),
    vat: money(vat),
    gross: money(net + vat),
  };
}

function totals(lines: Line[]) {
  const net = lines.reduce((n, l) => n + toCents(l.net), 0);
  const vat = lines.reduce((n, l) => n + toCents(l.vat), 0);
  return { net: money(net), vat: money(vat), gross: money(net + vat) };
}

const CONTACTS: Record<string, { name: string; email: string; phone: string }> = {
  "CUS-00156": { name: "Neema Achieng", email: "neema@minimart.example", phone: "+254700000156" },
  "CUS-00118": {
    name: "Accounts desk",
    email: "accounts@coastcare.example",
    phone: "+254700000118",
  },
};

function share(
  i: Pick<
    Invoice,
    "customer_code" | "customer_name" | "code" | "gross" | "due_date" | "document_style"
  >,
) {
  const c = CONTACTS[i.customer_code];
  if (!c)
    return {
      recipient_name: null,
      email: null,
      phone: null,
      email_link: null,
      whatsapp_link: null,
    };
  const number = i.code ?? "Draft invoice";
  const from = i.document_style === "branded" ? " from MEDINA (mock)" : "";
  const subject = `Invoice ${number}${from}`;
  const body = `Dear ${i.customer_name}, please find invoice ${number} for KES ${i.gross}, due ${i.due_date}.`;
  return {
    recipient_name: c.name,
    email: c.email,
    phone: c.phone,
    email_link: `mailto:${c.email}?subject=${encodeURIComponent(subject)}&body=${encodeURIComponent(body)}`,
    whatsapp_link: `https://wa.me/${c.phone.replace("+", "")}?text=${encodeURIComponent(`${subject}. ${body}`)}`,
  };
}

function make(
  code: string,
  orderNumber: number,
  site: keyof typeof branches,
  lines: Line[],
  status: Invoice["status"],
  date: string,
  paidCents = 0,
): Invoice {
  const c = mockCustomer(code)!;
  const t = totals(lines);
  const issued = status === "issued";
  const number = issued ? `INV-${String(++state.number).padStart(5, "0")}` : null;
  const inv: Invoice = {
    id: nextId(),
    status,
    code: number,
    order_id: nextId(),
    order_number: orderNumber,
    stop_id: null,
    customer_id: c.id,
    customer_code: c.code,
    customer_name: c.name,
    customer_kra_pin: c.kra_pin ?? null,
    document_style: c.document_style,
    site_id: branches[site].id,
    site_name: branches[site].name,
    invoice_date: date,
    due_date: addDays(date, 30),
    rounding: "per_line",
    ...t,
    balance_due: issued ? money(toCents(t.gross) - paidCents) : null,
    entry_id: issued ? nextId() : null,
    entry_code: issued ? `SJ-${String(state.number).padStart(5, "0")}` : null,
    seller_name: "Synthetic Remedies Limited",
    seller_kra_pin: "P051999888K",
    etims: { enabled: true, invoice_no: null, cu_serial: null, qr: null, signed_at: null },
    share: {
      recipient_name: null,
      email: null,
      phone: null,
      email_link: null,
      whatsapp_link: null,
    },
    created_by: userOf("finance").user_id,
    created_at: `${date}T07:00:00Z`,
    issued_at: issued ? `${date}T09:00:00Z` : null,
    cancel_reason: null,
    version: issued ? 2 : 1,
    lines,
  };
  inv.share = share(inv);
  return inv;
}

export function resetFinanceInvoices(): void {
  state = { invoices: [], ready: [], noOpening: new Set(), keys: new Map(), seq: 0, number: 0 };
  const d = today();
  state.invoices.push(
    make(
      "CUS-00118",
      41,
      "mombasa",
      [
        line(1, "Amoxicillin 500 mg caps 100s", 5, "320.00"),
        line(2, "ORS sachets 50s", 2, "180.00", "Z0"),
      ],
      "issued",
      addDays(d, -12),
      120_000,
    ),
    make(
      "CUS-00156",
      42,
      "mombasa",
      [line(1, "Paracetamol 500 mg tabs 100s", 4, "95.00")],
      "issued",
      addDays(d, -5),
    ),
    make(
      "CUS-00087",
      43,
      "main",
      [line(1, "Surgical gloves M 100s", 3, "650.00")],
      "draft",
      addDays(d, -1),
    ),
    make(
      "CUS-00142",
      44,
      "kisumu",
      [line(1, "Cotrimoxazole 960 mg tabs 100s", 2, "410.00")],
      "draft",
      addDays(d, -1),
    ),
  );
  state.noOpening.add(mockCustomer("CUS-00142")!.id);
  const uhuru = mockCustomer("CUS-00087")!;
  const neema = mockCustomer("CUS-00156")!;
  state.ready.push(
    {
      delivery_id: nextId(),
      order_id: nextId(),
      order_number: 45,
      order_line_no: 1,
      delivered_on: addDays(d, -2),
      stop_id: null,
      customer_id: uhuru.id,
      customer_name: uhuru.name,
      site_id: branches.main.id,
      site_name: branches.main.name,
      sku_id: nextId(),
      product_name: "Metformin 500 mg tabs 100s",
      unit_code: "BOX",
      quantity: 6,
      unit_price: "240.00",
      order_complete: true,
    },
    {
      delivery_id: nextId(),
      order_id: nextId(),
      order_number: 46,
      order_line_no: 1,
      delivered_on: addDays(d, -1),
      stop_id: null,
      customer_id: neema.id,
      customer_name: neema.name,
      site_id: branches.mombasa.id,
      site_name: branches.mombasa.name,
      sku_id: nextId(),
      product_name: "Ibuprofen 400 mg tabs 100s",
      unit_code: "BOX",
      quantity: 3,
      unit_price: "150.00",
      order_complete: true,
    },
  );
}

resetFinanceInvoices();

/** The seeded part-paid invoice (Coast Care), which the credit note seed credits. */
export function seededCreditInvoice(): string {
  return state.invoices.find((i) => i.customer_code === "CUS-00118")!.id;
}

/** An invoice for the credit note mock. */
export function mockInvoice(id: string): Invoice | undefined {
  return state.invoices.find((i) => i.id === id);
}

/** A posted credit note settles what is due first; the rest stays on account. */
export function applyCredit(
  id: string,
  grossCents: number,
): { applied: string; on_account: string } {
  const i = state.invoices.find((x) => x.id === id)!;
  const due = toCents(i.balance_due ?? "0");
  const applied = Math.min(due, grossCents);
  i.balance_due = money(due - applied);
  return { applied: money(applied), on_account: money(grossCents - applied) };
}

// ---------- requests ----------

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const has = (me: Me, p: string) => me.organization_permissions.includes(p);
export const readsFinance = (me: Me) =>
  has(me, "finance.read") || has(me, "finance.manage") || has(me, "finance.approve");
export const raisesAt = (me: Me, site: string) =>
  me.branches.some(
    (b) => b.branch.id === site && b.permissions.includes("finance.credit_note.raise"),
  );

function problem(status: number, code: string, message: string, fields: FieldErr[] = []) {
  return { status, body: { code, message, request_id: "mock-invoices", details: { fields } } };
}

export function err(status: number, code: string, message: string, fields: FieldErr[] = []) {
  return HttpResponse.json(problem(status, code, message, fields).body, { status });
}

function idempotent(key: string | null, run: () => { status: number; body: unknown }) {
  if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
  const prior = state.keys.get(key);
  const res = prior ?? run();
  if (!prior && res.status < 500) state.keys.set(key, res);
  return HttpResponse.json(res.body as object, { status: res.status });
}

function summary(i: Invoice): Schemas["InvoiceSummaryDto"] {
  return {
    id: i.id,
    status: i.status,
    code: i.code,
    order_id: i.order_id,
    order_number: i.order_number,
    customer_id: i.customer_id,
    customer_code: i.customer_code,
    customer_name: i.customer_name,
    document_style: i.document_style,
    site_id: i.site_id,
    site_name: i.site_name,
    invoice_date: i.invoice_date,
    due_date: i.due_date,
    net: i.net,
    vat: i.vat,
    gross: i.gross,
    balance_due: i.balance_due,
    line_count: i.lines.length,
    version: i.version,
  };
}

function issueOne(me: Me, id: string, version: number) {
  const i = state.invoices.find((x) => x.id === id);
  if (!i) return problem(404, "NOT_FOUND", "no such invoice");
  if (i.status !== "draft") return problem(409, "INVALID_STATE", "only a draft is issued");
  if (i.version !== version) return problem(409, "VERSION_CONFLICT", "the invoice changed");
  if (state.noOpening.has(i.customer_id))
    return problem(
      409,
      "OPENING_INVOICES_REQUIRED",
      "the customer's opening invoices must be imported before their first invoice",
    );
  i.status = "issued";
  i.code = `INV-${String(++state.number).padStart(5, "0")}`;
  i.invoice_date = today();
  i.due_date = addDays(i.invoice_date, 30);
  i.issued_at = new Date().toISOString();
  i.balance_due = i.gross;
  i.entry_id = nextId();
  i.entry_code = `SJ-${String(state.number).padStart(5, "0")}`;
  i.version += 1;
  i.share = share(i);
  void me;
  return { status: 200, body: i };
}

const PDF = (i: Invoice) =>
  new Blob(
    [
      `%PDF-1.4\n% mock invoice ${i.code ?? "draft"} for ${
        i.document_style === "plain" ? "a plain customer" : i.customer_name
      }\n%%EOF\n`,
    ],
    { type: "application/pdf" },
  );

const BASE = "*/api/v1/finance/invoices";

export const financeInvoiceHandlers = [
  http.get(`${BASE}/ready-to-invoice`, ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!readsFinance(me)) return err(403, "FORBIDDEN", "finance.read is required");
    const q = new URL(request.url).searchParams;
    const site = q.get("site_id");
    const customer = q.get("customer_id");
    const from = q.get("from");
    const to = q.get("to");
    return HttpResponse.json(
      state.ready.filter(
        (d) =>
          (!site || d.site_id === site) &&
          (!customer || d.customer_id === customer) &&
          (!from || d.delivered_on >= from) &&
          (!to || d.delivered_on <= to),
      ),
    );
  }),

  http.post(`${BASE}/generate`, ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "finance.manage is required");
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const groups = new Map<string, Ready[]>();
      for (const d of state.ready) groups.set(d.order_id, [...(groups.get(d.order_id) ?? []), d]);
      const ids: string[] = [];
      for (const ds of groups.values()) {
        const first = ds[0]!;
        const c = mockCustomer(first.customer_id)!;
        const site = (Object.keys(branches) as Array<keyof typeof branches>).find(
          (k) => branches[k].id === first.site_id,
        )!;
        const inv = make(
          c.code,
          first.order_number,
          site,
          ds.map((d, n) => ({
            ...line(n + 1, d.product_name, d.quantity, d.unit_price),
            delivery_id: d.delivery_id,
          })),
          "draft",
          today(),
        );
        inv.order_id = first.order_id;
        state.invoices.push(inv);
        ids.push(inv.id);
      }
      state.ready = [];
      return { status: 200, body: { invoice_ids: ids } };
    });
  }),

  http.post(`${BASE}/issue`, async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "finance.manage is required");
    const body = (await request.json()) as {
      invoices: Array<{ id: string; expected_version: number }>;
    };
    return idempotent(request.headers.get("Idempotency-Key"), () => ({
      status: 200,
      body: {
        results: body.invoices.map(({ id, expected_version }) => {
          const r = issueOne(me, id, expected_version);
          const ok = r.status === 200;
          const inv = ok ? (r.body as Invoice) : null;
          const e = ok ? null : (r.body as { code: string; message: string });
          return {
            id,
            issued: ok,
            code: inv?.code ?? null,
            version: inv?.version ?? null,
            error: e ? { code: e.code, message: e.message } : null,
          };
        }),
      },
    }));
  }),

  http.get(BASE, ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const q = new URL(request.url).searchParams;
    const site = q.get("site_id");
    if (!readsFinance(me)) {
      if (!me.branches.some((b) => b.permissions.includes("finance.credit_note.raise")))
        return err(403, "FORBIDDEN", "finance.read is required");
      if (!site)
        return err(422, "VALIDATION_FAILED", "request validation failed", [
          { field: "site_id", message: "is required: choose one of your sites" },
        ]);
      if (!raisesAt(me, site)) return err(403, "FORBIDDEN", "not at that site");
    }
    const status = q.get("status");
    const customer = q.get("customer_id");
    const from = q.get("from");
    const to = q.get("to");
    const text = (q.get("q") ?? "").trim().toLowerCase();
    const items = state.invoices
      .filter(
        (i) =>
          (!status || i.status === status) &&
          (!site || i.site_id === site) &&
          (!customer || i.customer_id === customer) &&
          (!from || i.invoice_date >= from) &&
          (!to || i.invoice_date <= to) &&
          (!text ||
            (i.code ?? "").toLowerCase().includes(text) ||
            `so-${String(i.order_number).padStart(5, "0")}`.includes(text) ||
            i.customer_name.toLowerCase().includes(text) ||
            i.customer_code.toLowerCase().includes(text)),
      )
      .sort((a, b) => b.created_at.localeCompare(a.created_at) || b.id.localeCompare(a.id))
      .map(summary);
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.get(`${BASE}/:id/pdf`, ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const i = state.invoices.find((x) => x.id === params.id);
    if (!i) return err(404, "NOT_FOUND", "no such invoice");
    if (!readsFinance(me) && !raisesAt(me, i.site_id)) return err(403, "FORBIDDEN", "no access");
    return new HttpResponse(PDF(i), {
      headers: {
        "Content-Type": "application/pdf",
        "Content-Disposition": `attachment; filename="${i.code ?? "draft-invoice"}.pdf"`,
      },
    });
  }),

  http.get(`${BASE}/:id`, ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const i = state.invoices.find((x) => x.id === params.id);
    if (!i) return err(404, "NOT_FOUND", "no such invoice");
    if (!readsFinance(me) && !raisesAt(me, i.site_id)) return err(403, "FORBIDDEN", "no access");
    return HttpResponse.json(i);
  }),

  http.post(`${BASE}/:id/issue`, async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "finance.manage is required");
    const body = (await request.json()) as { expected_version: number };
    return idempotent(request.headers.get("Idempotency-Key"), () =>
      issueOne(me, String(params.id), body.expected_version),
    );
  }),

  http.post(`${BASE}/:id/cancel`, async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "finance.manage is required");
    const body = (await request.json()) as { expected_version: number; reason: string };
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      const i = state.invoices.find((x) => x.id === params.id);
      if (!i) return problem(404, "NOT_FOUND", "no such invoice");
      if (i.status !== "draft") return problem(409, "INVALID_STATE", "only a draft is cancelled");
      if (i.version !== body.expected_version)
        return problem(409, "VERSION_CONFLICT", "the invoice changed");
      if (!body.reason?.trim())
        return problem(422, "VALIDATION_FAILED", "request validation failed", [
          { field: "reason", message: "is required" },
        ]);
      i.status = "cancelled";
      i.cancel_reason = body.reason.trim();
      i.version += 1;
      // Its deliveries wait again.
      for (const l of i.lines)
        state.ready.push({
          delivery_id: l.delivery_id,
          order_id: i.order_id,
          order_number: i.order_number,
          order_line_no: l.order_line_no,
          delivered_on: i.invoice_date,
          stop_id: null,
          customer_id: i.customer_id,
          customer_name: i.customer_name,
          site_id: i.site_id,
          site_name: i.site_name,
          sku_id: l.sku_id,
          product_name: l.product_name,
          unit_code: l.unit_code,
          quantity: l.quantity,
          unit_price: l.unit_price,
          order_complete: true,
        });
      return { status: 200, body: i };
    });
  }),
];
