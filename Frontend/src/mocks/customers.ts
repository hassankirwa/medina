//! Mock customers (plan `sales-customers` phase 1) for mock mode and tests. Synthetic data
//! only (the sales designs' customers). It applies the rules the screens depend on: reading
//! needs `customers.read` at one branch; creating and editing need `customers.manage` at the
//! home branch (any branch for the walk-in account); hold and release `customers.hold` there;
//! block and unblock `customers.block`; a reason for every status change; `expected_version`
//! on edits; and POSSIBLE_DUPLICATE (same name without legal words, same phone, same KRA PIN)
//! until `confirm_not_duplicate`. Seeds CUS-00001 to CUS-00142; new ones start at CUS-00143.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { normalizePhone, validKraPin } from "../features/customers/customerForm";
import { branches, personas } from "./personas";

/** Credit summary of a customer without a limit or balance (mock credit arrives with the credit screens). */
const CASH_ONLY: Schemas["CreditSummaryDto"] = {
  credit_limit: null,
  balance: null,
  balance_as_of: null,
  open_orders: "0.00",
  used: "0.00",
  available: null,
  overdue: "0.00",
  over_limit: false,
  used_percent: null,
  pending_limit_request: null,
  ageing: null,
};

type Customer = Schemas["CustomerDto"];
type Request_ = Schemas["CustomerRequest"];
type Status = Schemas["CustomerStatusDto"];
type Route = Schemas["DeliveryRouteDto"];
type AuditEvent = Schemas["AuditEventDto"];
type Candidate = Schemas["DuplicateCandidateDto"];
type ImportRun = Schemas["CustomerImportDto"];
type ImportRow = Schemas["CustomerImportRowDto"];

interface State {
  customers: Customer[];
  routes: Route[];
  events: AuditEvent[];
  next: number;
  keys: Map<string, Result>;
  imports: ImportRun[];
  /** Run id → the file's content, standing in for its SHA-256. */
  hashes: Map<string, string>;
}

const T0 = "2026-03-04T08:00:00Z";
const user = (id: string) => `00000000-0000-4000-8000-0000000000${id}`;
let seq = 0;
const nextId = () => `c0000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;
let db: State | null = null;

export function resetCustomers(): void {
  db = null;
  seq = 0;
}

function seedRoutes(): Route[] {
  const r = (branch: string, code: string, name: string): Route => ({
    id: `c1000000-0000-4000-8000-${String(code.charCodeAt(0)).padStart(10, "0")}${code.slice(1).padStart(2, "0")}`,
    branch_id: branch,
    code,
    name,
    active: true,
  });
  return [
    r(branches.main.id, "N1", "CBD"),
    r(branches.main.id, "N3", "Eastlands"),
    r(branches.mombasa.id, "M1", "Town"),
    r(branches.mombasa.id, "M2", "Nyali"),
    r(branches.mombasa.id, "M4", "North Coast"),
    r(branches.kisumu.id, "K1", "Town"),
    r(branches.kisumu.id, "K2", "Kondele"),
  ];
}

function state(): State {
  if (db) return db;
  const routes = seedRoutes();
  const route = (code: string) => routes.find((x) => x.code === code)!;
  const addr = (
    label: string,
    address: string,
    town: string,
    code: string | null,
    days: Schemas["WeekdayDto"][],
    is_default: boolean,
  ): Schemas["CustomerAddressDto"] => ({
    label,
    address,
    town,
    route_id: code ? route(code).id : null,
    route_code: code,
    route_name: code ? route(code).name : null,
    delivery_days: days,
    is_default,
  });
  const contact = (
    name: string,
    purpose: Schemas["ContactPurposeDto"],
    phone: string | null,
    is_primary: boolean,
    email: string | null = null,
  ): Schemas["CustomerContactDto"] => ({
    name,
    purpose,
    phone,
    phone_normalized: phone ? normalizePhone(phone) : null,
    email,
    is_primary,
  });
  const base = (
    n: number,
    name: string,
    type: Schemas["CustomerTypeDto"],
    home: (typeof branches)[keyof typeof branches] | null,
    level: Schemas["PriceLevelDto"],
    terms: Schemas["PaymentTermsDto"],
    extra: Partial<Customer> = {},
  ): Customer => ({
    id: `c2000000-0000-4000-8000-${String(n).padStart(12, "0")}`,
    code: code(n),
    name,
    customer_type: type,
    home_branch_id: home?.id ?? null,
    home_branch_name: home?.name ?? null,
    price_level: level,
    payment_terms: terms,
    status: "active",
    status_reason: null,
    kra_pin: null,
    ppb_licence: null,
    notes: null,
    legacy_code: null,
    contacts: [],
    addresses: [],
    synthetic: true,
    credit: CASH_ONLY,
    created_at: T0,
    updated_at: T0,
    version: 1,
    ...extra,
  });
  const customers: Customer[] = [
    base(1, "Cash walk-in", "walk_in", null, "retail", "cash"),
    base(87, "Uhuru Clinic", "clinic", branches.main, "retail", "days30", {
      contacts: [contact("Dr. Wanjiru Kamau", "orders", "0722 000 087", true)],
      addresses: [addr("Clinic", "Jogoo Road, Eastlands", "Nairobi", "N3", ["mon", "thu"], true)],
    }),
    base(118, "Coast Care Pharmacy", "pharmacy", branches.mombasa, "wholesale", "days30", {
      kra_pin: "P051234567X",
      ppb_licence: "PPB/RP/0118",
      notes: "Prefers deliveries before 11:00. Ask for Juma at the back door.",
      contacts: [
        contact("Amina Hassan", "orders", "0712 000 412", true, "orders@coastcare.example"),
        contact("Salim Omar", "accounts", "0712 000 018", true, "accounts@coastcare.example"),
        contact("Juma Bakari", "deliveries", "0712 000 557", true),
        contact("Rehema Ali", "orders", "0712 000 230", false),
      ],
      addresses: [
        addr("Main shop", "Links Road, Nyali", "Mombasa", "M2", ["tue", "fri"], true),
        addr("Mtwapa outlet", "Malindi Road, Mtwapa", "Mtwapa", "M4", ["thu"], false),
      ],
    }),
    base(131, "Lakeview Chemists", "pharmacy", branches.kisumu, "wholesale", "days30", {
      status: "on_hold",
      status_reason: "Over limit and an invoice 61–90 days overdue",
      contacts: [contact("Otieno Ochieng", "orders", "0733 000 131", true)],
      addresses: [addr("Shop", "Oginga Odinga Street", "Kisumu", "K1", ["wed"], true)],
    }),
    base(142, "Jamii Dispensary", "clinic", branches.kisumu, "retail", "days14", {
      status: "blocked",
      status_reason: "Collections: account handed over",
      contacts: [contact("Akinyi Were", "owner", "0744 000 142", true)],
      addresses: [addr("Dispensary", "Kondele roundabout", "Kisumu", "K2", ["mon"], true)],
    }),
  ];
  const events: AuditEvent[] = customers.map((c) => event(c.id, "customer.created", user("a5")));
  db = { customers, routes, events, next: 143, keys: new Map(), imports: [], hashes: new Map() };
  return db;
}

// ------------------------------------------------------------------- helpers

const code = (n: number) => `CUS-${String(n).padStart(5, "0")}`;
const now = () => new Date().toISOString();

function event(
  objectId: string,
  action: string,
  actor: string,
  reason: string | null = null,
): AuditEvent {
  return {
    id: nextId(),
    action,
    actor_type: "user",
    actor_user_id: actor,
    actor_label: nameOf(actor),
    changes: {},
    object_id: objectId,
    object_type: "customer",
    occurred_at: now(),
    reason,
    request_id: null,
    session_id: null,
  };
}

function persona(request: Request): Me | null {
  const token = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === token);
  return p && !("error" in p.me) ? p.me : null;
}

function nameOf(id: string): string {
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === id);
  return p && !("error" in p.me) ? p.me.display_name : "Medina user";
}

const anywhere = (me: Me, perm: string) =>
  me.organization_permissions.includes(perm) ||
  me.branches.some((b) => b.permissions.includes(perm));

/** At the home branch; a walk-in account (no home) at any branch. */
function atHome(me: Me, home: string | null | undefined, perm: string): boolean {
  if (me.organization_permissions.includes(perm)) return true;
  if (!home) return anywhere(me, perm);
  return me.branches.some((b) => b.branch.id === home && b.permissions.includes(perm));
}

type Result = { status: number; body: unknown };

function fail(
  status: number,
  errCode: string,
  message: string,
  details: Record<string, unknown> = {},
): Result {
  return { status, body: { code: errCode, message, request_id: "mock-customers", details } };
}
const forbidden = () => fail(403, "FORBIDDEN", "Your roles don't allow this.");
const notFound = () => fail(404, "NOT_FOUND", "customer not found");
const reply = (r: Result) => HttpResponse.json(r.body as object, { status: r.status });

const LEGAL = new Set(["the", "ltd", "limited", "co", "company", "plc", "llc", "inc"]);
export function nameKey(name: string): string {
  return name
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter((w) => w && !LEGAL.has(w))
    .join(" ");
}

function duplicates(
  s: State,
  probe: { name?: string | null; kra_pin?: string | null; phones?: string[] },
  exclude: string | null,
): Candidate[] {
  const key = probe.name ? nameKey(probe.name) : "";
  const pin = probe.kra_pin?.trim().toUpperCase() || null;
  const phones = new Set(
    (probe.phones ?? []).map((p) => normalizePhone(p)).filter((p): p is string => !!p),
  );
  const out: Candidate[] = [];
  for (const c of s.customers) {
    if (c.id === exclude) continue;
    const reasons: Candidate["reasons"] = [];
    if (key && nameKey(c.name) === key) reasons.push("same_name");
    if (c.contacts.some((k) => k.phone_normalized && phones.has(k.phone_normalized)))
      reasons.push("same_phone");
    if (pin && c.kra_pin === pin) reasons.push("same_kra_pin");
    if (reasons.length > 0)
      out.push({
        id: c.id,
        code: c.code,
        name: c.name,
        home_branch_name: c.home_branch_name ?? null,
        status: c.status,
        reasons,
      });
  }
  return out.slice(0, 10);
}

/** Field errors the API gives, with its paths; or the record's parts. */
function validate(
  s: State,
  body: Request_,
): { errors: Array<{ field: string; message: string }>; parts?: Partial<Customer> } {
  const errors: Array<{ field: string; message: string }> = [];
  const err = (field: string, message: string) => errors.push({ field, message });
  if (!body.name?.trim()) err("name", "must not be empty");
  if (body.kra_pin?.trim() && !validKraPin(body.kra_pin))
    err("kra_pin", "a KRA PIN is 11 characters: a letter, 9 digits, a letter");
  if (body.customer_type !== "walk_in" && !body.home_branch_id)
    err("home_branch_id", "a customer other than walk-in needs a home branch");
  const seen = new Set<string>();
  const contacts = (body.contacts ?? []).map((k, i) => {
    if (!k.name?.trim()) err(`contacts[${i}].name`, "must not be empty");
    const normalized = k.phone?.trim() ? normalizePhone(k.phone) : null;
    if (k.phone?.trim() && !normalized)
      err(
        `contacts[${i}].phone`,
        "must be a Kenyan phone number: +254 7XX XXX XXX or 07XX XXX XXX",
      );
    if (k.is_primary) {
      if (seen.has(k.purpose))
        err(`contacts[${i}].is_primary`, "another contact is already primary for this purpose");
      seen.add(k.purpose);
    }
    return {
      name: k.name?.trim() ?? "",
      purpose: k.purpose,
      phone: k.phone?.trim() || null,
      phone_normalized: normalized,
      email: k.email?.trim() || null,
      is_primary: !!k.is_primary,
    };
  });
  const list = body.addresses ?? [];
  const defaults = list.filter((a) => a.is_default).length;
  if (defaults > 1) err("addresses.is_default", "only one address can be the default");
  const addresses = list.map((a, i) => {
    if (!a.label?.trim()) err(`addresses[${i}].label`, "must not be empty");
    if (!a.address?.trim()) err(`addresses[${i}].address`, "must not be empty");
    const r = a.route_id ? s.routes.find((x) => x.id === a.route_id) : undefined;
    return {
      label: a.label?.trim() ?? "",
      address: a.address?.trim() ?? "",
      town: a.town?.trim() || null,
      route_id: r?.id ?? null,
      route_code: r?.code ?? null,
      route_name: r?.name ?? null,
      delivery_days: a.delivery_days ?? [],
      is_default: defaults === 0 ? i === 0 : !!a.is_default,
    };
  });
  if (errors.length > 0) return { errors };
  const home = Object.values(branches).find((b) => b.id === body.home_branch_id);
  return {
    errors,
    parts: {
      name: body.name.trim(),
      customer_type: body.customer_type,
      kra_pin: body.kra_pin?.trim().toUpperCase() || null,
      ppb_licence: body.ppb_licence?.trim() || null,
      home_branch_id: body.customer_type === "walk_in" ? null : (home?.id ?? null),
      home_branch_name: body.customer_type === "walk_in" ? null : (home?.name ?? null),
      price_level: body.price_level,
      payment_terms: body.payment_terms,
      notes: body.notes?.trim() || null,
      legacy_code: body.legacy_code?.trim() || null,
      contacts,
      addresses,
    },
  };
}

const invalid = (errors: Array<{ field: string; message: string }>) =>
  fail(422, "VALIDATION_FAILED", "Check the highlighted fields.", { fields: errors });

function summary(c: Customer): Schemas["CustomerSummaryDto"] {
  const def = c.addresses.find((a) => a.is_default);
  const primary =
    c.contacts.find((k) => k.purpose === "orders" && k.is_primary && k.phone) ??
    c.contacts.find((k) => k.phone);
  return {
    id: c.id,
    code: c.code,
    name: c.name,
    customer_type: c.customer_type,
    home_branch_id: c.home_branch_id ?? null,
    home_branch_name: c.home_branch_name ?? null,
    price_level: c.price_level,
    payment_terms: c.payment_terms,
    status: c.status,
    status_reason: c.status_reason ?? null,
    synthetic: c.synthetic,
    credit: c.credit,
    town: def?.town ?? null,
    route_code: def?.route_code ?? null,
    route_name: def?.route_name ?? null,
    primary_phone: primary?.phone ?? null,
    contacts_count: c.contacts.length,
    last_order_at: null,
  };
}

/** Digits of a phone search in the national form, or null (mirrors the API). */
function phoneSearch(raw: string): string | null {
  const t = raw.trim().replace(/^\+/, "");
  if (!t || !/^[\d .\-()]+$/.test(t)) return null;
  let d = t.replace(/\D/g, "");
  if (d.startsWith("254")) d = d.slice(3);
  else if (d.startsWith("0")) d = d.slice(1);
  return d.length >= 4 ? d : null;
}

// ------------------------------------------------------------------- handlers

export const customerHandlers = [
  http.get("*/api/v1/customers", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const url = new URL(request.url);
    const q = url.searchParams.get("q")?.trim().toLowerCase() ?? "";
    const branch = url.searchParams.get("branch_id");
    const type = url.searchParams.get("customer_type");
    const route = url.searchParams.get("route_id");
    const status = url.searchParams.get("status");
    const limit = Number(url.searchParams.get("limit") ?? 50);
    const digits = phoneSearch(q);
    const items = state()
      .customers.filter((c) => !branch || c.home_branch_id === branch)
      .filter((c) => !type || c.customer_type === type)
      .filter((c) => !route || c.addresses.some((a) => a.route_id === route))
      .filter((c) => !status || c.status === status)
      .filter(
        (c) =>
          !q ||
          `${c.code} ${c.name}`.toLowerCase().includes(q) ||
          (!!digits && c.contacts.some((k) => k.phone_normalized?.includes(digits))),
      )
      .sort((a, b) => a.name.localeCompare(b.name));
    const page = items.slice(0, limit);
    return HttpResponse.json({
      items: page.map(summary),
      next_cursor: items.length > limit ? (page[page.length - 1]?.id ?? null) : null,
    });
  }),

  http.post("*/api/v1/customers/duplicates", async ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const body = (await request.json()) as Schemas["DuplicateCheckRequest"];
    return HttpResponse.json({ items: duplicates(state(), body, body.customer_id ?? null) });
  }),

  http.post("*/api/v1/customers", async ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const key = request.headers.get("Idempotency-Key");
    if (!key)
      return reply(fail(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required"));
    const s = state();
    const prior = s.keys.get(key);
    if (prior) return reply(prior);
    const body = (await request.json()) as Request_;
    const run = (): Result => {
      const home = body.customer_type === "walk_in" ? null : body.home_branch_id;
      if (!atHome(me, home, "customers.manage")) return forbidden();
      const { errors, parts } = validate(s, body);
      if (!parts) return invalid(errors);
      if (!body.confirm_not_duplicate) {
        const found = duplicates(
          s,
          {
            name: parts.name,
            kra_pin: parts.kra_pin,
            phones: (parts.contacts ?? []).map((k) => k.phone ?? "").filter(Boolean),
          },
          null,
        );
        if (found.length > 0)
          return fail(
            409,
            "POSSIBLE_DUPLICATE",
            `${found.length} other customer(s) may be the same business; check them, or confirm this is a different customer`,
            { candidates: found },
          );
      }
      const n = s.next++;
      const c: Customer = {
        id: nextId(),
        code: code(n),
        status: "active",
        status_reason: null,
        synthetic: true,
        created_at: now(),
        updated_at: now(),
        version: 1,
        ...(parts as Omit<
          Customer,
          "id" | "code" | "status" | "synthetic" | "created_at" | "updated_at" | "version"
        >),
      };
      s.customers.push(c);
      s.events.push(event(c.id, "customer.created", me.user_id));
      return { status: 201, body: c };
    };
    const res = run();
    if (res.status < 500) s.keys.set(key, res);
    return reply(res);
  }),

  http.get("*/api/v1/customers/:id", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const c = state().customers.find((x) => x.id === params.id);
    return c ? HttpResponse.json(c) : reply(notFound());
  }),

  http.put("*/api/v1/customers/:id", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const s = state();
    const c = s.customers.find((x) => x.id === params.id);
    if (!c) return reply(notFound());
    const body = (await request.json()) as Request_;
    const home = body.customer_type === "walk_in" ? null : body.home_branch_id;
    if (!atHome(me, c.home_branch_id, "customers.manage") || !atHome(me, home, "customers.manage"))
      return reply(forbidden());
    if (body.expected_version == null)
      return reply(invalid([{ field: "expected_version", message: "required on an edit" }]));
    if (body.expected_version !== c.version)
      return reply(fail(409, "VERSION_CONFLICT", "the customer changed since you read it"));
    const { errors, parts } = validate(s, body);
    if (!parts) return reply(invalid(errors));
    if (!body.confirm_not_duplicate) {
      const found = duplicates(
        s,
        {
          name: parts.name,
          kra_pin: parts.kra_pin,
          phones: (parts.contacts ?? []).map((k) => k.phone ?? "").filter(Boolean),
        },
        c.id,
      );
      if (found.length > 0)
        return reply(
          fail(409, "POSSIBLE_DUPLICATE", "other customers may be the same business", {
            candidates: found,
          }),
        );
    }
    Object.assign(c, parts, { version: c.version + 1, updated_at: now() });
    s.events.push(event(c.id, "customer.updated", me.user_id));
    return HttpResponse.json(c);
  }),

  http.post("*/api/v1/customers/:id/status", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const s = state();
    const c = s.customers.find((x) => x.id === params.id);
    if (!c) return reply(notFound());
    const body = (await request.json()) as {
      status: Status;
      reason: string;
      expected_version: number;
    };
    const blocking = body.status === "blocked" || c.status === "blocked";
    const allowed = blocking
      ? anywhere(me, "customers.block")
      : atHome(me, c.home_branch_id, "customers.hold");
    if (!allowed) return reply(forbidden());
    if (!body.reason?.trim())
      return reply(invalid([{ field: "reason", message: "must not be empty" }]));
    if (body.expected_version !== c.version)
      return reply(fail(409, "VERSION_CONFLICT", "the customer changed since you read it"));
    if (body.status === c.status)
      return reply(fail(409, "INVALID_STATE", `the customer is already ${body.status}`));
    const action =
      body.status === "blocked"
        ? "customer.blocked"
        : c.status === "blocked"
          ? "customer.unblocked"
          : body.status === "on_hold"
            ? "customer.held"
            : "customer.released";
    c.status = body.status;
    c.status_reason = body.status === "active" ? null : body.reason.trim();
    c.version += 1;
    c.updated_at = now();
    s.events.push(event(c.id, action, me.user_id, body.reason.trim()));
    return HttpResponse.json(c);
  }),

  http.get("*/api/v1/customers/:id/history", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const s = state();
    if (!s.customers.some((x) => x.id === params.id)) return reply(notFound());
    const items = s.events.filter((e) => e.object_id === params.id).reverse();
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.get("*/api/v1/delivery-routes", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const branch = new URL(request.url).searchParams.get("branch_id");
    const items = state()
      .routes.filter((r) => !branch || r.branch_id === branch)
      .sort((a, b) => a.code.localeCompare(b.code));
    return HttpResponse.json({ items });
  }),
];

// ------------------------------------------------------------------- import (phase 1b)

const IMPORT_FIELDS = [
  "legacy_code",
  "name",
  "customer_type",
  "home_branch_code",
  "price_level",
  "payment_terms",
  "kra_pin",
  "ppb_licence",
  "contact_name",
  "phone",
  "email",
  "address",
  "town",
  "route_code",
  "delivery_days",
  "credit_limit",
  "notes",
] as const;

const ALIASES: Record<string, string[]> = {
  legacy_code: ["legacycode", "oldcode", "customercode", "accountcode", "code", "custcode"],
  name: ["name", "customername", "customer", "businessname", "accountname"],
  customer_type: ["customertype", "type", "category"],
  home_branch_code: ["homebranchcode", "homebranch", "branch", "branchcode"],
  price_level: ["pricelevel", "level", "pricelist"],
  payment_terms: ["paymentterms", "terms", "creditdays", "creditterms"],
  kra_pin: ["krapin", "pin", "taxpin"],
  ppb_licence: ["ppblicence", "ppblicense", "ppb", "licence", "license"],
  contact_name: ["contactname", "contact", "contactperson"],
  phone: ["phone", "phones", "telephone", "mobile", "tel", "phonenumber"],
  email: ["email", "emailaddress"],
  address: ["address", "physicaladdress", "street"],
  town: ["town", "city", "location"],
  route_code: ["routecode", "route"],
  delivery_days: ["deliverydays", "days"],
  credit_limit: ["creditlimit", "limit"],
  notes: ["notes", "remarks", "comment", "comments"],
};

const squash = (h: string) => h.toLowerCase().replace(/[^a-z0-9]/g, "");

/** CSV rows as cells (quoted cells, doubled quotes), blank rows dropped. */
export function parseCsv(text: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let quoted = false;
  const t = text.replace(/^\uFEFF/, "");
  for (let i = 0; i < t.length; i++) {
    const ch = t[i];
    if (quoted) {
      if (ch === '"' && t[i + 1] === '"') {
        cell += '"';
        i++;
      } else if (ch === '"') quoted = false;
      else cell += ch;
    } else if (ch === '"') quoted = true;
    else if (ch === ",") {
      row.push(cell.trim());
      cell = "";
    } else if (ch === "\n" || ch === "\r") {
      if (ch === "\r" && t[i + 1] === "\n") i++;
      row.push(cell.trim());
      rows.push(row);
      row = [];
      cell = "";
    } else cell += ch;
  }
  if (cell || row.length) {
    row.push(cell.trim());
    rows.push(row);
  }
  return rows.filter((r) => r.some((c) => c !== ""));
}

function parseType(raw: string): Schemas["CustomerTypeDto"] | null {
  const s = squash(raw);
  if (["pharmacy", "chemist", "retailpharmacy"].includes(s)) return "pharmacy";
  if (["clinic", "dispensary", "medicalcentre", "medicalcenter", "healthcentre"].includes(s))
    return "clinic";
  if (s === "hospital") return "hospital";
  if (["walkin", "cash", "cashcustomer", "counter"].includes(s)) return "walk_in";
  return null;
}

function parseTerms(raw: string): Schemas["PaymentTermsDto"] | null {
  const s = squash(raw);
  if (["cash", "cod", "0", "0days", "cashondelivery"].includes(s)) return "cash";
  const digits = s.replace(/[^0-9]/g, "");
  const rest = s.replace(/[0-9]/g, "");
  if (!["", "days", "day", "net", "netdays", "d"].includes(rest)) return null;
  return (
    ({ "7": "days7", "14": "days14", "30": "days30", "60": "days60" } as const)[digits as "7"] ??
    null
  );
}

function parseLimit(raw: string): string | null | "bad" {
  const c = raw.replace(/^KES/i, "").replace(/[,\s]/g, "");
  if (!c || /^[0.]+$/.test(c)) return null;
  if (!/^\d+(\.\d{1,2})?$/.test(c)) return "bad";
  return Number(c).toFixed(2);
}

const DAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] as const;

/** What a row of values reads as: the request it would send, its errors and notes. */
function readImportRow(
  s: State,
  v: Record<string, string>,
): { body?: Request_; errors: ImportRow["errors"]; notes: string[]; phones: string[] } {
  const errors: ImportRow["errors"] = [];
  const notes: string[] = [];
  const err = (field: string, message: string) => errors.push({ field, message });
  const get = (f: string) => (v[f] ?? "").trim();
  if (!get("name")) err("name", "must not be empty");
  const type = get("customer_type") ? parseType(get("customer_type")) : null;
  if (!get("customer_type")) err("customer_type", "choose pharmacy, clinic, hospital or walk-in");
  else if (!type) err("customer_type", "must be pharmacy, clinic, hospital or walk-in");
  const code = get("home_branch_code");
  const home = code
    ? Object.values(branches).find(
        (b) =>
          b.code.toLowerCase() === code.toLowerCase() ||
          b.name.toLowerCase() === code.toLowerCase(),
      )
    : undefined;
  if (code && !home) err("home_branch_code", "no branch has this code");
  if (!code && type && type !== "walk_in")
    err("home_branch_code", "choose the customer's home branch");
  let level: Schemas["PriceLevelDto"] = "wholesale";
  if (!get("price_level")) notes.push("no price level: wholesale");
  else if (squash(get("price_level")) === "retail") level = "retail";
  else if (squash(get("price_level")) !== "wholesale")
    err("price_level", "must be wholesale or retail");
  let terms: Schemas["PaymentTermsDto"] = "cash";
  if (!get("payment_terms")) notes.push("no payment terms: cash");
  else {
    const t = parseTerms(get("payment_terms"));
    if (t) terms = t;
    else err("payment_terms", "must be cash, 7, 14, 30 or 60 days");
  }
  const route = get("route_code")
    ? s.routes.find((r) => r.code.toLowerCase() === get("route_code").toLowerCase())
    : undefined;
  if (get("route_code") && !route) err("route_code", "no route has this code");
  else if (route && home && route.branch_id !== home.id)
    err("route_code", "is a route of another branch");
  const days = get("delivery_days")
    ? get("delivery_days")
        .split(/[,;/ ]+/)
        .filter(Boolean)
        .map((d) => d.slice(0, 3).toLowerCase())
    : [];
  if (days.some((d) => !DAYS.includes(d as (typeof DAYS)[number])))
    err("delivery_days", "must be days such as Tue, Fri");
  const limit = parseLimit(get("credit_limit"));
  if (limit === "bad") err("credit_limit", "must be an amount such as 100000.00");
  else if (limit)
    notes.push(`credit limit ${limit} kept for a limit request once credit control exists`);
  if (get("kra_pin") && !validKraPin(get("kra_pin")))
    err("kra_pin", "a KRA PIN is 11 characters: a letter, 9 digits, a letter");
  const phones = get("phone")
    .split(/[;/|]/)
    .map((p) => p.trim())
    .filter(Boolean);
  for (const p of phones)
    if (!normalizePhone(p))
      err("phone", "must be a Kenyan phone number: +254 7XX XXX XXX or 07XX XXX XXX");
  if (route && !get("address") && !get("town"))
    err("address", "a route needs an address or a town");
  if (errors.length > 0 || !type) return { errors, notes, phones };
  const contactName = get("contact_name") || get("name");
  const email = get("email") || null;
  const contacts: Request_["contacts"] = phones.map((p, i) => ({
    name: contactName,
    purpose: "orders",
    phone: p,
    email: i === 0 ? email : null,
    is_primary: i === 0,
  }));
  if (contacts.length === 0 && email)
    contacts.push({ name: contactName, purpose: "orders", phone: null, email, is_primary: true });
  const address = get("address") || get("town");
  const body: Request_ = {
    name: get("name"),
    customer_type: type,
    home_branch_id: type === "walk_in" ? null : (home?.id ?? null),
    price_level: level,
    payment_terms: terms,
    kra_pin: get("kra_pin") || null,
    ppb_licence: get("ppb_licence") || null,
    notes: get("notes") || null,
    legacy_code: get("legacy_code") || null,
    contacts,
    addresses: address
      ? [
          {
            label: "Main",
            address,
            town: get("town") || null,
            route_id: route?.id ?? null,
            delivery_days: days as Schemas["WeekdayDto"][],
            is_default: true,
          },
        ]
      : [],
  };
  return { body, errors, notes, phones };
}

function checkImportRows(s: State, rows: Array<{ row: number; values: Record<string, string> }>) {
  const seenCodes = new Map<string, number>();
  const seenKeys = new Map<string, number>();
  return rows.map(({ row, values }) => {
    const read = readImportRow(s, values);
    const out: ImportRow = {
      row,
      values,
      status: "ok",
      errors: read.errors,
      notes: read.notes,
      candidates: [],
      same_as_row: null,
      existing: null,
      outcome: null,
    };
    const legacy = (values.legacy_code ?? "").trim().toLowerCase();
    if (legacy) {
      const first = seenCodes.get(legacy);
      if (first !== undefined)
        out.errors.push({ field: "legacy_code", message: `row ${first} has the same legacy code` });
      else seenCodes.set(legacy, row);
      const c = s.customers.find((x) => x.legacy_code?.toLowerCase() === legacy);
      if (c) out.existing = { id: c.id, code: c.code, name: c.name, legacy_code: c.legacy_code! };
    }
    if (out.errors.length > 0) out.status = "error";
    else if (out.existing) out.status = "existing";
    else if (read.body) {
      const keys = [
        `name:${nameKey(read.body.name)}`,
        ...read.phones.map((p) => `phone:${normalizePhone(p)}`),
        ...(read.body.kra_pin ? [`pin:${read.body.kra_pin.toUpperCase()}`] : []),
      ];
      out.same_as_row = keys.map((k) => seenKeys.get(k)).find((n) => n !== undefined) ?? null;
      for (const k of keys) if (!seenKeys.has(k)) seenKeys.set(k, row);
      out.candidates = duplicates(
        s,
        { name: read.body.name, kra_pin: read.body.kra_pin, phones: read.phones },
        null,
      );
      if (out.same_as_row !== null || out.candidates.length > 0) out.status = "duplicate";
    }
    return { row: out, body: read.body };
  });
}

function countsOf(rows: ImportRow[]): ImportRun["counts"] {
  const n = (st: ImportRow["status"]) => rows.filter((r) => r.status === st).length;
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

const canStage = (me: Me) => anywhere(me, "imports.stage") && anywhere(me, "customers.manage");
const canApply = (me: Me) => anywhere(me, "imports.approve");

function addCustomer(s: State, body: Request_, actor: string): Customer {
  const { parts } = validate(s, body);
  const n = s.next++;
  const c: Customer = {
    id: nextId(),
    code: code(n),
    status: "active",
    status_reason: null,
    synthetic: true,
    created_at: now(),
    updated_at: now(),
    version: 1,
    ...(parts as Omit<
      Customer,
      "id" | "code" | "status" | "synthetic" | "created_at" | "updated_at" | "version"
    >),
  };
  s.customers.push(c);
  s.events.push(event(c.id, "customer.created", actor));
  return c;
}

export const customerImportHandlers = [
  http.get("*/api/v1/customer-imports/template", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!canStage(me)) return reply(forbidden());
    const text = `${IMPORT_FIELDS.join(",")}\r\nC0001,Example Pharmacy,Pharmacy,MSA,Wholesale,30 days,P051234567X,,Jane Example,0700 000 001,orders@example.test,"Links Road, Nyali",Mombasa,M2,"Tue, Fri",100000.00,\r\n`;
    return new HttpResponse(text, {
      headers: {
        "Content-Type": "text/csv; charset=utf-8",
        "Content-Disposition": 'attachment; filename="customer-import-template.csv"',
      },
    });
  }),

  http.get("*/api/v1/customer-imports", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!canStage(me) && !canApply(me)) return reply(forbidden());
    const items = [...state().imports].reverse().map((r) => ({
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

  http.post("*/api/v1/customer-imports", async ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!canStage(me)) return reply(forbidden());
    const name = new URL(request.url).searchParams.get("file_name") ?? "";
    if (!/\.(csv|xlsx|xls)$/i.test(name))
      return reply(invalid([{ field: "file_name", message: "must end in .xlsx, .xls or .csv" }]));
    if (!/\.csv$/i.test(name))
      return reply(invalid([{ field: "file", message: "mock mode reads CSV files only" }]));
    const text = await request.text();
    const cells = parseCsv(text);
    if (cells.length === 0) return reply(invalid([{ field: "file", message: "is empty" }]));
    const [header = [], ...data] = cells;
    const at = new Map<string, number>();
    for (const f of IMPORT_FIELDS) {
      const free = (i: number) => ![...at.values()].includes(i);
      let i = header.findIndex((h, j) => free(j) && squash(h) === squash(f));
      if (i < 0) i = header.findIndex((h, j) => free(j) && (ALIASES[f] ?? []).includes(squash(h)));
      if (i >= 0) at.set(f, i);
    }
    if (!at.has("name"))
      return reply(
        invalid([
          {
            field: "columns.name",
            message: `no column of the file is the customer's name; name one "name" (${header.map((h) => `"${h}"`).join(", ")} found)`,
          },
        ]),
      );
    const s = state();
    const rows = data.map((r, i) => ({
      row: i + 2,
      values: Object.fromEntries(
        [...at.entries()]
          .map(([f, j]) => [f, r[j] ?? ""] as const)
          .filter(([, v]) => v.trim() !== ""),
      ) as Record<string, string>,
    }));
    const checked = checkImportRows(s, rows).map((x) => x.row);
    const run: ImportRun = {
      id: nextId(),
      file_name: name,
      sheet: null,
      status: "checked",
      columns: header.map((h, i) => ({
        file_column: h,
        field: [...at.entries()].find(([, j]) => j === i)?.[0] ?? null,
        sample: data[0]?.[i] ?? "",
      })),
      rows: checked,
      counts: countsOf(checked),
      checked_by_name: me.display_name,
      checked_at: now(),
      applied_by_name: null,
      applied_at: null,
    };
    s.imports.push(run);
    s.hashes.set(run.id, text);
    return HttpResponse.json(run, { status: 201 });
  }),

  http.get("*/api/v1/customer-imports/:id", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!canStage(me) && !canApply(me)) return reply(forbidden());
    const run = state().imports.find((r) => r.id === params.id);
    return run
      ? HttpResponse.json(run)
      : reply(fail(404, "NOT_FOUND", "customer import not found"));
  }),

  http.post("*/api/v1/customer-imports/:id/apply", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const key = request.headers.get("Idempotency-Key");
    if (!key)
      return reply(fail(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required"));
    if (!canApply(me)) return reply(forbidden());
    const s = state();
    const prior = s.keys.get(key);
    if (prior) return reply(prior);
    const run = s.imports.find((r) => r.id === params.id);
    if (!run) return reply(fail(404, "NOT_FOUND", "customer import not found"));
    if (run.status === "applied") return HttpResponse.json(run);
    const body = (await request.json()) as { confirm_rows?: number[] };
    const confirm = new Set(body.confirm_rows ?? []);
    const unknown = [...confirm].filter(
      (n) => !run.rows.some((r) => r.row === n && r.status === "duplicate"),
    );
    if (unknown.length > 0)
      return reply(
        invalid([
          {
            field: "confirm_rows",
            message: `rows ${unknown.join(", ")} are not possible duplicates of this run`,
          },
        ]),
      );
    const hash = s.hashes.get(run.id);
    const other = s.imports.find(
      (r) => r.id !== run.id && r.status === "applied" && s.hashes.get(r.id) === hash,
    );
    if (other)
      return reply(
        fail(
          409,
          "FILE_ALREADY_IMPORTED",
          `this file was already imported (as ${other.file_name}); nothing was created`,
        ),
      );
    const rechecked = checkImportRows(
      s,
      run.rows.map((r) => ({ row: r.row, values: r.values })),
    );
    let created = 0;
    run.rows = rechecked.map(({ row, body: request }) => {
      const create =
        request && (row.status === "ok" || (row.status === "duplicate" && confirm.has(row.row)));
      if (create) {
        const c = addCustomer(s, request, me.user_id);
        created++;
        return {
          ...row,
          outcome: { kind: "created", customer_id: c.id, customer_code: c.code, reason: null },
        };
      }
      const reason =
        row.status === "duplicate"
          ? "possible duplicate, not confirmed as a different customer"
          : row.status === "existing"
            ? `already imported as ${row.existing?.code}; changes are not imported`
            : "has errors: fix the file and import it again";
      return {
        ...row,
        outcome: { kind: "skipped", customer_id: null, customer_code: null, reason },
      };
    });
    run.status = "applied";
    run.counts = { ...countsOf(run.rows), created, skipped: run.rows.length - created };
    run.applied_by_name = me.display_name;
    run.applied_at = now();
    const res: Result = { status: 200, body: run };
    s.keys.set(key, res);
    return reply(res);
  }),
];

/** Bumps a customer's version as if someone else saved it (tests of the stale-edit notice). */
export function touchCustomer(customerCode: string): void {
  const c = state().customers.find((x) => x.code === customerCode);
  if (c) c.version += 1;
}
