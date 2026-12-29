//! Mock customers (plan `sales-customers` phase 1) for mock mode and tests. Synthetic data
//! only (the sales designs' customers). It applies the rules the screens depend on: reading
//! needs `customers.read` at one branch; creating and editing need `customers.manage` at the
//! home branch (any branch for the walk-in account); hold and release `customers.hold` there;
//! block and unblock `customers.block`; a reason for every status change; `expected_version`
//! on edits; and POSSIBLE_DUPLICATE (same name without legal words, same phone, same KRA PIN)
//! until `confirm_not_duplicate`. Seeds CUS-00001 to CUS-00142; new ones start at CUS-00143.
//! The hub (plan `customer-hub` H1): the summary, licence expiry (Coast Care's expires in 20
//! days), contacts one at a time with their ids kept, and documents (PDF, JPEG or PNG by their
//! first bytes, 10 MiB, removed by the uploader or a super administrator).

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { normalizePhone, validKraPin } from "../features/customers/customerForm";
import { fromMicro, toMicro } from "../features/products/priceMath";
import { branches, personas } from "./personas";
import { activeAgreementCount } from "./pricing";
import type { TaskSource } from "./taskSource";

/** Stored credit placeholder; reads replace it with `creditOf` (phase 2). */
const CASH_ONLY: Schemas["CreditSummaryDto"] = {
  credit_limit: null,
  balance: null,
  balance_as_of: null,
  balance_from_ledger: false,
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

type Doc = Schemas["CustomerDocumentDto"] & { customer_id: string; bytes: Uint8Array };

interface State {
  customers: Customer[];
  documents: Doc[];
  routes: Route[];
  events: AuditEvent[];
  next: number;
  keys: Map<string, Result>;
  imports: ImportRun[];
  /** Run id → the file's content, standing in for its SHA-256. */
  hashes: Map<string, string>;
  /** `customer_status_changes`: who or which credit rule changed a status, oldest first. */
  statusChanges: StatusChange[];
}

type StatusChange = Schemas["StatusChangeDto"] & { customer_id: string };

const T0 = "2026-03-04T08:00:00Z";
const user = (id: string) => `00000000-0000-4000-8000-0000000000${id}`;
let seq = 0;
const nextId = () => `c0000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;
let db: State | null = null;

export function resetCustomers(): void {
  db = null;
  creditDb = null;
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
    id: nextId(),
    receives_statements: purpose === "accounts" && is_primary,
    receives_invoices: purpose === "accounts" && is_primary,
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
    document_style: "branded",
    status: "active",
    status_reason: null,
    status_source: "person",
    kra_pin: null,
    ppb_licence: null,
    ppb_licence_expires_on: null,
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
      ppb_licence_expires_on: addDays(todayIso(), 20),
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
      // The credit rules held it (plan `finance` phase 8): the cheque came back on 09 Dec.
      status: "on_hold",
      status_reason: LAKEVIEW_HOLD,
      status_source: "credit_rule",
      contacts: [contact("Otieno Ochieng", "orders", "0733 000 131", true)],
      addresses: [addr("Shop", "Oginga Odinga Street", "Kisumu", "K1", ["wed"], true)],
    }),
    base(156, "Neema Mini Mart", "retail_outlet", branches.mombasa, "retail", "cash", {
      document_style: "plain",
    }),
    base(142, "Jamii Dispensary", "clinic", branches.kisumu, "retail", "days14", {
      status: "blocked",
      status_reason: "Collections: account handed over",
      contacts: [contact("Akinyi Were", "owner", "0744 000 142", true)],
      addresses: [addr("Dispensary", "Kondele roundabout", "Kisumu", "K2", ["mon"], true)],
    }),
  ];
  const events: AuditEvent[] = customers.map((c) => event(c.id, "customer.created", user("a5")));
  const lakeview = customers.find((c) => c.code === code(131))!;
  db = {
    customers,
    documents: [],
    routes,
    events,
    next: 143,
    keys: new Map(),
    imports: [],
    hashes: new Map(),
    statusChanges: [
      {
        customer_id: lakeview.id,
        from_status: "active",
        to_status: "on_hold",
        source: "credit_rule",
        by: "service:credit-rules",
        reason: "Auto-hold: used 112.0% of the limit (rule > 110%)",
        changed_at: "2026-08-30T03:00:00Z",
      },
      {
        customer_id: lakeview.id,
        from_status: "on_hold",
        to_status: "active",
        source: "person",
        by: "Joyce Otieno",
        reason: "Paid 20,000.00 by bank transfer; back under the limit",
        changed_at: "2026-09-02T09:40:00Z",
      },
      {
        customer_id: lakeview.id,
        from_status: "active",
        to_status: "on_hold",
        source: "credit_rule",
        by: "service:credit-rules",
        reason: LAKEVIEW_HOLD,
        changed_at: "2026-12-10T03:00:00Z",
      },
    ],
  };
  return db;
}

/** The hold Lakeview's bounced cheque fired (credit rule `bounced_cheque`). */
export const LAKEVIEW_HOLD =
  "Auto-hold: cheque RCP-2026-00003 (9,500.00) bounced on 09 Dec 2026 (rule: within 90 days)";

/** A customer's status changes, newest first (the credit profile's hold history). */
export function mockStatusChanges(customerId: string): Schemas["StatusChangeDto"][] {
  return state()
    .statusChanges.filter((x) => x.customer_id === customerId)
    .map(({ customer_id: _, ...x }) => x)
    .reverse();
}

/** The whole customer record, for the sales orders mock; null if unknown. */
export function customerRecord(id: string): Customer | null {
  return state().customers.find((x) => x.id === id) ?? null;
}

/** A customer as the pricing mock needs it (agreements, customer prices); null if unknown. */
export function customerForPricing(id: string): {
  id: string;
  code: string;
  name: string;
  price_level: Schemas["PriceLevelDto"];
  home_branch_id: string | null;
} | null {
  const c = state().customers.find((x) => x.id === id);
  return c
    ? {
        id: c.id,
        code: c.code,
        name: c.name,
        price_level: c.price_level,
        home_branch_id: c.home_branch_id ?? null,
      }
    : null;
}

/** Every customer, for the statement matching mock (codes, phones, names). */
export function mockCustomers(): Customer[] {
  return state().customers;
}

/** A customer for the finance mocks (payments, opening invoices), by id or code. */
export function mockCustomer(idOrCode: string): Customer | undefined {
  const key = idOrCode.trim().toUpperCase();
  return state().customers.find(
    (x) => x.id === idOrCode || x.code === key || x.legacy_code?.toUpperCase() === key,
  );
}

// ------------------------------------------------------------------- helpers

const code = (n: number) => `CUS-${String(n).padStart(5, "0")}`;
const now = () => new Date().toISOString();
function addDays(date: string, n: number): string {
  const d = new Date(`${date}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}
const daysBetween = (from: string, to: string) =>
  Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);

/** As the API: none, ok, expiring (within 30 days, the expiry day included) or expired. */
export function licenceStatus(
  expires: string | null | undefined,
  today: string,
): Schemas["LicenceStatusDto"] {
  if (!expires) return "none";
  const left = daysBetween(today, expires);
  return left < 0 ? "expired" : left <= 30 ? "expiring" : "ok";
}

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
  before: Customer | null = null,
): { errors: Array<{ field: string; message: string }>; parts?: Partial<Customer> } {
  const errors: Array<{ field: string; message: string }> = [];
  const err = (field: string, message: string) => errors.push({ field, message });
  if (!body.name?.trim()) err("name", "must not be empty");
  if (body.kra_pin?.trim() && !validKraPin(body.kra_pin))
    err("kra_pin", "a KRA PIN is 11 characters: a letter, 9 digits, a letter");
  if (body.customer_type !== "walk_in" && !body.home_branch_id)
    err("home_branch_id", "a customer other than walk-in needs a home branch");
  const expires = body.ppb_licence_expires_on?.trim() || null;
  if (expires && !/^\d{4}-\d{2}-\d{2}$/.test(expires))
    err("ppb_licence_expires_on", "must be a date such as 2027-06-30");
  if ((body.contacts ?? []).length > 200) err("contacts", "a customer has at most 200 contacts");
  const seen = new Set<string>();
  const kept = new Set<string>();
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
    // A stored contact keeps its id; anything else is a new contact.
    const known = !!k.id && !kept.has(k.id) && !!before?.contacts.some((x) => x.id === k.id);
    if (known) kept.add(k.id!);
    return {
      id: known ? k.id! : nextId(),
      name: k.name?.trim() ?? "",
      purpose: k.purpose,
      phone: k.phone?.trim() || null,
      phone_normalized: normalized,
      email: k.email?.trim() || null,
      is_primary: !!k.is_primary,
      receives_statements: !!k.receives_statements,
      receives_invoices: !!k.receives_invoices,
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
      ppb_licence_expires_on: expires,
      home_branch_id: body.customer_type === "walk_in" ? null : (home?.id ?? null),
      home_branch_name: body.customer_type === "walk_in" ? null : (home?.name ?? null),
      price_level: body.price_level,
      payment_terms: body.payment_terms,
      document_style: body.document_style ?? "branded",
      notes: body.notes?.trim() || null,
      legacy_code: body.legacy_code?.trim() || null,
      contacts,
      addresses,
    },
  };
}

const invalid = (errors: Array<{ field: string; message: string }>) =>
  fail(422, "VALIDATION_FAILED", "Check the highlighted fields.", { fields: errors });

function summary(c: Customer, me: Me | null): Schemas["CustomerSummaryDto"] {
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
    credit: creditOf(c, me),
    town: def?.town ?? null,
    route_code: def?.route_code ?? null,
    route_name: def?.route_name ?? null,
    primary_phone: primary?.phone ?? null,
    contacts_count: c.contacts.length,
    ppb_licence_expires_on: c.ppb_licence_expires_on ?? null,
    last_order_at: null,
  };
}

// ------------------------------------------------------------------- hub helpers

type ContactIn = Schemas["ContactChangeRequest"] & { id: string | null };

/** Adds, edits or removes one contact through the whole-customer rules, as the API does:
 * `customers.manage` at the home branch, the current version, field errors without the
 * `contacts[i].` prefix, no duplicate check. */
function changeContact(
  request: Request,
  id: string,
  version: number,
  change: (list: ContactIn[]) => number | null | "missing",
): Result {
  const me = persona(request);
  if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
  const s = state();
  const c = s.customers.find((x) => x.id === id);
  if (!c) return notFound();
  if (!atHome(me, c.home_branch_id, "customers.manage")) return forbidden();
  if (version !== c.version)
    return fail(409, "VERSION_CONFLICT", "the customer changed since you read it");
  const list: ContactIn[] = c.contacts.map((k) => ({
    expected_version: version,
    id: k.id,
    name: k.name,
    purpose: k.purpose,
    phone: k.phone ?? null,
    email: k.email ?? null,
    is_primary: k.is_primary,
    receives_statements: k.receives_statements,
    receives_invoices: k.receives_invoices,
  }));
  const at = change(list);
  if (at === "missing") return fail(404, "NOT_FOUND", "contact not found");
  if (list.length > 200)
    return invalid([{ field: "contacts", message: "a customer has at most 200 contacts" }]);
  const body: Request_ = {
    name: c.name,
    customer_type: c.customer_type,
    kra_pin: c.kra_pin ?? null,
    ppb_licence: c.ppb_licence ?? null,
    ppb_licence_expires_on: c.ppb_licence_expires_on ?? null,
    home_branch_id: c.home_branch_id ?? null,
    price_level: c.price_level,
    payment_terms: c.payment_terms,
    document_style: c.document_style,
    notes: c.notes ?? null,
    legacy_code: c.legacy_code ?? null,
    contacts: list.map(({ expected_version: _v, ...k }) => k),
    addresses: c.addresses.map((a) => ({
      label: a.label,
      address: a.address,
      town: a.town ?? null,
      route_id: a.route_id ?? null,
      delivery_days: a.delivery_days,
      is_default: a.is_default,
    })),
  };
  const { errors, parts } = validate(s, body, c);
  if (!parts) {
    const prefix = at == null ? null : `contacts[${at}].`;
    return invalid(
      errors.map((e) =>
        prefix && e.field.startsWith(prefix) ? { ...e, field: e.field.slice(prefix.length) } : e,
      ),
    );
  }
  c.contacts = parts.contacts!;
  c.version += 1;
  c.updated_at = now();
  s.events.push(event(c.id, "customer.updated", me.user_id));
  return { status: 200, body: { ...c, credit: creditOf(c, me) } };
}

/** PDF, JPEG or PNG from the first bytes, as the API reads them. */
function contentTypeOf(b: Uint8Array): string | null {
  const starts = (sig: number[]) => sig.every((x, i) => b[i] === x);
  if (starts([0x25, 0x50, 0x44, 0x46, 0x2d])) return "application/pdf";
  if (starts([0xff, 0xd8, 0xff])) return "image/jpeg";
  if (starts([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) return "image/png";
  return null;
}

const mayRemove = (me: Me, d: Doc) =>
  d.uploaded_by === me.user_id || (me.roles ?? []).some((r) => r === "super_admin");

function documentDto(d: Doc, me: Me): Schemas["CustomerDocumentDto"] {
  return {
    id: d.id,
    kind: d.kind,
    file_name: d.file_name,
    content_type: d.content_type,
    size_bytes: d.size_bytes,
    note: d.note ?? null,
    uploaded_by: d.uploaded_by,
    uploaded_by_name: d.uploaded_by_name ?? null,
    uploaded_at: d.uploaded_at,
    can_remove: mayRemove(me, d),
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
    const over = url.searchParams.get("over_limit") === "true";
    const licence = url.searchParams.get("licence");
    const t = todayIso();
    const items = state()
      .customers.filter((c) => !branch || c.home_branch_id === branch)
      .filter((c) => !over || creditOf(c, me).over_limit)
      .filter((c) => !type || c.customer_type === type)
      .filter((c) => !route || c.addresses.some((a) => a.route_id === route))
      .filter((c) => !status || c.status === status)
      .filter((c) => !licence || licenceStatus(c.ppb_licence_expires_on, t) === licence)
      .filter(
        (c) =>
          !q ||
          `${c.code} ${c.name}`.toLowerCase().includes(q) ||
          c.contacts.some((k) => k.name.toLowerCase().includes(q)) ||
          (!!digits && c.contacts.some((k) => k.phone_normalized?.includes(digits))),
      )
      .sort((a, b) => a.name.localeCompare(b.name));
    const page = items.slice(0, limit);
    return HttpResponse.json({
      items: page.map((c) => summary(c, me)),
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
      return { status: 201, body: { ...c, credit: creditOf(c, me) } };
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
    return c ? HttpResponse.json({ ...c, credit: creditOf(c, me) }) : reply(notFound());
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
    const { errors, parts } = validate(s, body, c);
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
    return HttpResponse.json({ ...c, credit: creditOf(c, me) });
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
    s.statusChanges.push({
      customer_id: c.id,
      from_status: c.status,
      to_status: body.status,
      source: "person",
      by: me.display_name,
      reason: body.reason.trim(),
      changed_at: now(),
    });
    c.status = body.status;
    c.status_reason = body.status === "active" ? null : body.reason.trim();
    c.status_source = "person";
    c.version += 1;
    c.updated_at = now();
    s.events.push(event(c.id, action, me.user_id, body.reason.trim()));
    return HttpResponse.json({ ...c, credit: creditOf(c, me) });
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

  // ----------------------------------------------------------------- hub (customer-hub H1)

  http.get("*/api/v1/customers/:id/summary", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const s = state();
    const c = s.customers.find((x) => x.id === params.id);
    if (!c) return reply(notFound());
    const t = todayIso();
    const expires = c.ppb_licence_expires_on ?? null;
    const credit = creditOf(c, me);
    return HttpResponse.json({
      id: c.id,
      code: c.code,
      name: c.name,
      customer_type: c.customer_type,
      status: c.status,
      status_reason: c.status_reason ?? null,
      home_branch_id: c.home_branch_id ?? null,
      home_branch_name: c.home_branch_name ?? null,
      price_level: c.price_level,
      payment_terms: c.payment_terms,
      document_style: c.document_style,
      synthetic: c.synthetic,
      version: c.version,
      today: t,
      ppb_licence: c.ppb_licence ?? null,
      ppb_licence_expires_on: expires,
      licence_status: licenceStatus(expires, t),
      licence_days_left: expires ? daysBetween(t, expires) : null,
      balance_source: "recorded",
      credit,
      counts: {
        contacts: c.contacts.length,
        addresses: c.addresses.length,
        documents: s.documents.filter((d) => d.customer_id === c.id).length,
        active_agreements: activeAgreementCount(me, c.id),
        open_limit_request: !!credit.pending_limit_request,
      },
    } satisfies Schemas["CustomerHubSummaryDto"]);
  }),

  http.post("*/api/v1/customers/:id/contacts", async ({ request, params }) => {
    const body = (await request.json()) as Schemas["ContactChangeRequest"];
    return reply(
      changeContact(request, String(params.id), body.expected_version, (list) => {
        list.push({ ...body, id: null });
        return list.length - 1;
      }),
    );
  }),

  http.put("*/api/v1/customers/:id/contacts/:contact", async ({ request, params }) => {
    const body = (await request.json()) as Schemas["ContactChangeRequest"];
    return reply(
      changeContact(request, String(params.id), body.expected_version, (list) => {
        const i = list.findIndex((k) => k.id === params.contact);
        if (i < 0) return "missing";
        list[i] = { ...body, id: String(params.contact) };
        return i;
      }),
    );
  }),

  http.delete("*/api/v1/customers/:id/contacts/:contact", ({ request, params }) => {
    const version = Number(new URL(request.url).searchParams.get("expected_version"));
    return reply(
      changeContact(request, String(params.id), version, (list) => {
        const i = list.findIndex((k) => k.id === params.contact);
        if (i < 0) return "missing";
        list.splice(i, 1);
        return null;
      }),
    );
  }),

  http.get("*/api/v1/customers/:id/documents", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const s = state();
    if (!s.customers.some((x) => x.id === params.id)) return reply(notFound());
    const items = s.documents
      .filter((d) => d.customer_id === params.id)
      .map((d) => documentDto(d, me))
      .reverse();
    return HttpResponse.json({ items } satisfies Schemas["CustomerDocumentList"]);
  }),

  http.post("*/api/v1/customers/:id/documents", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const s = state();
    const c = s.customers.find((x) => x.id === params.id);
    if (!c) return reply(notFound());
    if (!atHome(me, c.home_branch_id, "customers.manage")) return reply(forbidden());
    const url = new URL(request.url);
    const kind = (url.searchParams.get("kind") ?? "other") as Schemas["DocumentKindDto"];
    const rawName = url.searchParams.get("file_name") ?? "";
    const name = rawName.split(/[\\/]/).pop()?.trim() ?? "";
    const note = url.searchParams.get("note")?.trim() || null;
    const bytes = new Uint8Array(await request.arrayBuffer());
    if (bytes.length > 10 * 1024 * 1024)
      return reply(fail(413, "PAYLOAD_TOO_LARGE", "the file is over 10 MiB, or could not be read"));
    const type = contentTypeOf(bytes);
    const errors: Array<{ field: string; message: string }> = [];
    if (bytes.length === 0) errors.push({ field: "file", message: "the file is empty" });
    else if (!type) errors.push({ field: "file", message: "must be a PDF, JPEG or PNG file" });
    if (!name || name.length > 200)
      errors.push({ field: "file_name", message: "must be 1-200 characters" });
    if (errors.length > 0) return reply(invalid(errors));
    const same = s.documents.some(
      (d) =>
        d.customer_id === c.id &&
        d.bytes.length === bytes.length &&
        d.bytes.every((b, i) => b === bytes[i]),
    );
    if (same) return reply(fail(409, "DUPLICATE_DOCUMENT", "this customer already has this file"));
    const doc: Doc = {
      id: nextId(),
      customer_id: c.id,
      kind,
      file_name: name,
      content_type: type!,
      size_bytes: bytes.length,
      note,
      uploaded_by: me.user_id,
      uploaded_by_name: me.display_name,
      uploaded_at: now(),
      can_remove: true,
      bytes,
    };
    s.documents.push(doc);
    s.events.push(event(c.id, "customer.document_added", me.user_id));
    return HttpResponse.json(documentDto(doc, me), { status: 201 });
  }),

  http.get("*/api/v1/customers/:id/documents/:doc/content", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const d = state().documents.find((x) => x.customer_id === params.id && x.id === params.doc);
    if (!d) return reply(fail(404, "NOT_FOUND", "document not found"));
    return new HttpResponse(d.bytes, {
      headers: {
        "Content-Type": d.content_type,
        "Content-Disposition": `attachment; filename="${d.file_name.replace(/[^\w. -]/g, "_")}"`,
      },
    });
  }),

  http.delete("*/api/v1/customers/:id/documents/:doc", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!anywhere(me, "customers.read")) return reply(forbidden());
    const s = state();
    const i = s.documents.findIndex((x) => x.customer_id === params.id && x.id === params.doc);
    if (i < 0) return reply(fail(404, "NOT_FOUND", "document not found"));
    if (!mayRemove(me, s.documents[i]!))
      return reply(
        fail(403, "FORBIDDEN", "only the uploader or a super administrator removes a document"),
      );
    s.documents.splice(i, 1);
    s.events.push(event(String(params.id), "customer.document_removed", me.user_id));
    return new HttpResponse(null, { status: 204 });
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

/** The template's example row, known by its code, is never loaded. */
const EXAMPLE_ROW = "this is the example row: delete it from the file";
const isExample = (code?: string) => (code ?? "").trim().toUpperCase() === "EXAMPLE";

function checkImportRows(s: State, rows: Array<{ row: number; values: Record<string, string> }>) {
  const seenCodes = new Map<string, number>();
  const seenKeys = new Map<string, number>();
  return rows.map(({ row, values }) => {
    const read = isExample(values.legacy_code)
      ? { errors: [{ field: "legacy_code", message: EXAMPLE_ROW }], notes: [], phones: [] }
      : readImportRow(s, values);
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
    const text = `${IMPORT_FIELDS.join(",")}\r\nEXAMPLE,Example Pharmacy,Pharmacy,MSA,Wholesale,30 days,P051234567X,,Jane Example,0700 000 001,orders@example.test,"Links Road, Nyali",Mombasa,M2,"Tue, Fri",100000.00,\r\n`;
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

// ------------------------------------------------------------------- credit (phase 2)
//
// Limits change only through a request a second person approves (SELF_APPROVAL, one open
// request per customer); balances are typed in or uploaded, the latest by as-of date wins;
// the credit summary is worked out on every read, and the age bands show only to holders of
// `customers.credit.manage` or `.approve` (BD-51). Seeds the sales designs' figures.

type LimitRequest = Schemas["CreditLimitRequestDto"];
type Balance = Schemas["CustomerBalanceDto"];
type Upload = Schemas["BalanceUploadDto"];
type UploadRow = Schemas["BalanceUploadRowDto"];

interface Credit {
  limits: Map<string, string | null>;
  balances: Balance[];
  requests: LimitRequest[];
  nextRequest: number;
  uploads: Upload[];
  /** Upload id → the file's content, standing in for its SHA-256. */
  uploadFiles: Map<string, string>;
  /** Request id → who decided it (the DTO carries only the name). */
  deciders: Map<string, string>;
  keys: Map<string, Result>;
}

let creditDb: Credit | null = null;
const FINANCE = user("ab");
const DIRECTOR = user("a2");
const customerId = (n: number) => `c2000000-0000-4000-8000-${String(n).padStart(12, "0")}`;
const ZERO_AGEING: Schemas["AgeingDto"] = {
  not_due: "0.00",
  days_1_30: "0.00",
  days_31_60: "0.00",
  days_61_90: "0.00",
  days_90_plus: "0.00",
};

function credit(): Credit {
  if (creditDb) return creditDb;
  const s = state();
  const c: Credit = {
    limits: new Map(),
    balances: [],
    requests: [],
    nextRequest: 1,
    uploads: [],
    uploadFiles: new Map(),
    deciders: new Map(),
    keys: new Map(),
  };
  creditDb = c;
  const seed = (n: number, limit: string, ageing: Partial<Schemas["AgeingDto"]>) => {
    const cust = s.customers.find((x) => x.id === customerId(n))!;
    const r = newRequest(c, cust, limit, "Account opened", FINANCE, "2026-04-04T09:00:00Z");
    decide(r, "approved", DIRECTOR, null, "2026-04-04T11:00:00Z");
    c.deciders.set(r.id, DIRECTOR);
    c.limits.set(cust.id, limit);
    const bands = { ...ZERO_AGEING, ...ageing };
    c.balances.push(
      balanceRow(cust.id, "2026-12-01", bands, "manual", null, FINANCE, "2026-12-01T16:00:00Z"),
    );
  };
  seed(118, "100000.00", { not_due: "82400.00", days_31_60: "12400.00" });
  seed(131, "50000.00", { not_due: "41200.00", days_1_30: "20000.00" });
  seed(87, "40000.00", { not_due: "7630.00" });
  seed(142, "15000.00", { days_90_plus: "18900.00" });
  const coast = s.customers.find((x) => x.id === customerId(118))!;
  newRequest(
    c,
    coast,
    "130000.00",
    "Second outlet at Mtwapa opens in January.",
    FINANCE,
    "2026-12-07T10:41:00Z",
  );
  return c;
}

const cents = (v: string | null | undefined) => toMicro(v ?? "0") ?? 0n;
const money = (n: bigint) => fromMicro(n, 2);

function balanceRow(
  customer: string,
  asOf: string,
  ageing: Schemas["AgeingDto"],
  source: Schemas["BalanceSourceDto"],
  run: string | null,
  by: string,
  at: string,
  note: string | null = null,
): Balance {
  const total = BAND_KEYS.reduce((t, k) => t + cents(ageing[k]), 0n);
  return {
    id: nextId(),
    customer_id: customer,
    as_of: asOf,
    balance: money(total),
    ageing,
    overdue: money(total - cents(ageing.not_due)),
    source,
    upload_run_id: run,
    note,
    recorded_by_name: nameOf(by),
    recorded_at: at,
  };
}

const BAND_KEYS = ["not_due", "days_1_30", "days_31_60", "days_61_90", "days_90_plus"] as const;

function newRequest(
  c: Credit,
  cust: Customer,
  limit: string,
  reason: string,
  by: string,
  at: string = now(),
  importRun: string | null = null,
): LimitRequest {
  const current = c.limits.get(cust.id) ?? null;
  const r: LimitRequest = {
    id: nextId(),
    code: `CLR-${String(c.nextRequest++).padStart(5, "0")}`,
    customer_id: cust.id,
    customer_code: cust.code,
    customer_name: cust.name,
    home_branch_name: cust.home_branch_name ?? null,
    current_limit: current,
    requested_limit: limit,
    change: money(cents(limit) - cents(current)),
    reason,
    requested_by_id: by,
    requested_by_name: nameOf(by),
    requested_at: at,
    import_run_id: importRun,
    status: "submitted",
    decided_by_name: null,
    decided_at: null,
    decision_comment: null,
    version: 1,
  };
  c.requests.push(r);
  return r;
}

function decide(
  r: LimitRequest,
  status: Schemas["LimitRequestStatusDto"],
  by: string,
  comment: string | null,
  at: string = now(),
) {
  r.status = status;
  r.decided_by_name = nameOf(by);
  r.decided_at = at;
  r.decision_comment = comment;
  r.version += 1;
}

const creditDetail = (me: Me | null) =>
  !!me && (anywhere(me, "customers.credit.manage") || anywhere(me, "customers.credit.approve"));

function latestBalance(c: Credit, customer: string): Balance | null {
  return (
    [...c.balances]
      .filter((b) => b.customer_id === customer)
      .sort((a, b) =>
        a.as_of === b.as_of
          ? b.recorded_at.localeCompare(a.recorded_at)
          : b.as_of.localeCompare(a.as_of),
      )[0] ?? null
  );
}

/** Credit limit requests as My Tasks lists them (mocks/tasks.ts). */
export function creditTaskSources(): TaskSource[] {
  const c = credit();
  const s = state();
  return c.requests.map((r): TaskSource => {
    const cust = s.customers.find((x) => x.id === r.customer_id);
    const decided = r.status === "approved" || r.status === "rejected";
    return {
      task: {
        type: "credit_limit",
        document_id: r.id,
        number: Number(r.code.replace(/\D/g, "")),
        title: `${r.customer_code} ${r.customer_name}`,
        collection: null,
        agreement_id: null,
        agreement_new: false,
        line_no: null,
        requested_by: r.requested_by_name,
        requested_at: r.requested_at,
        branch:
          cust?.home_branch_id && cust.home_branch_name
            ? { id: cust.home_branch_id, name: cust.home_branch_name }
            : null,
        stake: [{ kind: "limit_change", from: r.current_limit ?? null, to: r.requested_limit }],
      },
      waiting: r.status === "submitted",
      makers: [r.requested_by_id],
      permission: "customers.credit.approve",
      checkedAt: null,
      decidedBy: decided ? (c.deciders.get(r.id) ?? null) : null,
      decision: decided ? (r.status as "approved" | "rejected") : null,
      decidedAt: decided ? (r.decided_at ?? null) : null,
    };
  });
}

// Confirmed and awaiting-approval orders not yet invoiced (rule 9); the sales orders mock
// registers itself here so this module needn't import it.
let openOrdersOf: (customerId: string) => string = () => "0.00";
export function openOrdersFrom(source: (customerId: string) => string): void {
  openOrdersOf = source;
}

/** A customer's balance from posted entries, as the finance mocks work it out. */
export interface LedgerBalance {
  as_of: string;
  balance: string;
  overdue: string;
  ageing: Schemas["AgeingDto"];
}

let ledgerBalance: (customerId: string) => LedgerBalance | null = () => null;

/** The finance mocks register how a customer with ledger history gets its balance (BD-33). */
export function setLedgerBalance(fn: (customerId: string) => LedgerBalance | null): void {
  ledgerBalance = fn;
}

/** A customer's credit limit, for the receivables ageing; null: cash only. */
export function mockCreditLimit(customerId: string): string | null {
  return credit().limits.get(customerId) ?? null;
}

/** The credit summary of a customer as `me` may see it. */
export function creditOf(cust: Customer, me: Me | null): Schemas["CreditSummaryDto"] {
  const c = credit();
  const limit = c.limits.get(cust.id) ?? null;
  // On the ledger, posted entries give the balance; recorded ones no longer count.
  const ledger = ledgerBalance(cust.id);
  const bal = ledger ?? latestBalance(c, cust.id);
  const open = cents(openOrdersOf(cust.id));
  const used = cents(bal?.balance) + open;
  const pending = c.requests.find((r) => r.customer_id === cust.id && r.status === "submitted");
  const lim = limit == null ? null : cents(limit);
  return {
    credit_limit: limit,
    balance: bal?.balance ?? null,
    balance_as_of: bal?.as_of ?? null,
    balance_from_ledger: ledger != null,
    open_orders: money(open),
    used: money(used),
    available: lim == null ? null : money(lim - used),
    overdue: bal?.overdue ?? "0.00",
    over_limit: lim != null && used > lim,
    used_percent: lim == null || lim === 0n ? null : (Number((used * 1000n) / lim) / 10).toFixed(1),
    pending_limit_request: pending
      ? { id: pending.id, code: pending.code, requested_limit: pending.requested_limit }
      : null,
    ageing: creditDetail(me) && bal ? bal.ageing : null,
  };
}

const MONEY_RE = /^-?\d{1,12}(\.\d{1,2})?$/;
const todayIso = () => new Date().toISOString().slice(0, 10);

const UPLOAD_FIELDS = [
  "customer_code",
  "balance",
  "not_due",
  "days_1_30",
  "days_31_60",
  "days_61_90",
  "days_90_plus",
  "as_of",
] as const;
const UPLOAD_ALIASES: Record<string, string[]> = {
  customer_code: ["code", "customer", "customerno", "account"],
  balance: ["total", "totalbalance", "amount"],
  not_due: ["current", "notyetdue"],
  days_1_30: ["130", "130days", "days130"],
  days_31_60: ["3160", "3160days", "days3160"],
  days_61_90: ["6190", "6190days", "days6190"],
  days_90_plus: ["90", "90plus", "over90", "90days"],
  as_of: ["asat", "date", "asofdate"],
};

function checkUploadRows(
  rows: Array<{ row: number; values: Record<string, string> }>,
): UploadRow[] {
  const s = state();
  const seen = new Set<string>();
  return rows.map(({ row, values }) => {
    const errors: Array<{ field: string; message: string }> = [];
    const code = values.customer_code?.trim().toUpperCase() ?? "";
    const cust = code ? s.customers.find((x) => x.code === code) : undefined;
    if (!code) errors.push({ field: "customer_code", message: "is required" });
    else if (!cust) errors.push({ field: "customer_code", message: `no customer ${code}` });
    else if (ledgerBalance(cust.id))
      errors.push({
        field: "customer_code",
        message: `${code} is on the ledger: the balance comes from posted entries; record a payment or an invoice`,
      });
    else if (seen.has(code))
      errors.push({ field: "customer_code", message: "appears earlier in the file" });
    if (code) seen.add(code);
    const bands: Record<string, string> = {};
    for (const k of BAND_KEYS) {
      const v = (values[k] ?? "").replace(/[,\s]/g, "");
      if (v && !MONEY_RE.test(v)) errors.push({ field: k, message: "must be an amount" });
      bands[k] = v ? money(cents(v)) : "0.00";
    }
    const total = BAND_KEYS.reduce((t, k) => t + cents(bands[k]), 0n);
    const typed = (values.balance ?? "").replace(/[,\s]/g, "");
    if (typed && !MONEY_RE.test(typed))
      errors.push({ field: "balance", message: "must be an amount" });
    else if (typed && cents(typed) !== total)
      errors.push({
        field: "balance",
        message: `the bands add up to ${money(total)}, not ${money(cents(typed))}`,
      });
    const asOf = values.as_of?.trim() || todayIso();
    if (!/^\d{4}-\d{2}-\d{2}$/.test(asOf))
      errors.push({ field: "as_of", message: "must be a date such as 2026-12-01" });
    else if (asOf > todayIso()) errors.push({ field: "as_of", message: "is in the future" });
    const ok = errors.length === 0;
    return {
      row,
      values,
      customer_code: cust?.code ?? (code || null),
      customer_id: cust?.id ?? null,
      customer_name: cust?.name ?? null,
      status: ok ? "ok" : "error",
      errors,
      checked: ok ? { as_of: asOf, balance: money(total), ...bands } : null,
    };
  });
}

const canManageCredit = (me: Me) => anywhere(me, "customers.credit.manage");
const canApproveCredit = (me: Me) => anywhere(me, "customers.credit.approve");

function withKey(request: Request, run: () => Promise<Result> | Result) {
  return async () => {
    const key = request.headers.get("Idempotency-Key");
    if (!key)
      return reply(fail(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required"));
    const c = credit();
    const prior = c.keys.get(key);
    if (prior) return reply(prior);
    const res = await run();
    if (res.status < 500) c.keys.set(key, res);
    return reply(res);
  };
}

export const customerCreditHandlers = [
  http.get("*/api/v1/customers/credit", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!creditDetail(me)) return reply(forbidden());
    const url = new URL(request.url);
    const branch = url.searchParams.get("branch_id");
    const status = url.searchParams.get("status");
    const over = url.searchParams.get("over_limit") === "true";
    const overdue30 = url.searchParams.get("overdue_30_plus") === "true";
    const items = state()
      .customers.filter((x) => !branch || x.home_branch_id === branch)
      .filter((x) => !status || x.status === status)
      .map((x) => ({ x, cr: creditOf(x, me) }))
      .filter(({ cr }) => !over || cr.over_limit)
      .filter(
        ({ cr }) =>
          !overdue30 ||
          (!!cr.ageing &&
            cents(cr.ageing.days_31_60) +
              cents(cr.ageing.days_61_90) +
              cents(cr.ageing.days_90_plus) >
              0n),
      )
      .sort((a, b) => a.x.name.localeCompare(b.x.name))
      .map(({ x, cr }) => ({
        customer_id: x.id,
        code: x.code,
        name: x.name,
        home_branch_id: x.home_branch_id ?? null,
        home_branch_name: x.home_branch_name ?? null,
        status: x.status,
        status_reason: x.status_reason ?? null,
        credit: cr,
      }));
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/customers/:id/credit-limit-requests", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    return withKey(request, async () => {
      if (!canManageCredit(me)) return forbidden();
      const c = credit();
      const cust = state().customers.find((x) => x.id === params.id);
      if (!cust) return notFound();
      const body = (await request.json()) as Schemas["CreditLimitRequestCreate"];
      const errors: Array<{ field: string; message: string }> = [];
      const v = body.requested_limit?.trim() ?? "";
      if (!MONEY_RE.test(v) || v.startsWith("-"))
        errors.push({ field: "requested_limit", message: "must be an amount, zero or more" });
      else if (cents(v) === cents(c.limits.get(cust.id)) && c.limits.get(cust.id) != null)
        errors.push({ field: "requested_limit", message: "is the current limit" });
      if (!body.reason?.trim()) errors.push({ field: "reason", message: "must not be empty" });
      if (errors.length) return invalid(errors);
      if (c.requests.some((r) => r.customer_id === cust.id && r.status === "submitted"))
        return fail(409, "LIMIT_REQUEST_OPEN", "this customer already has a limit request waiting");
      const r = newRequest(c, cust, money(cents(v)), body.reason.trim(), me.user_id);
      return { status: 201, body: r };
    })();
  }),

  http.get("*/api/v1/credit-limit-requests", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!creditDetail(me)) return reply(forbidden());
    const url = new URL(request.url);
    const status = url.searchParams.get("status");
    const customer = url.searchParams.get("customer_id");
    const items = [...credit().requests]
      .filter((r) => !status || r.status === status)
      .filter((r) => !customer || r.customer_id === customer)
      .sort((a, b) => b.requested_at.localeCompare(a.requested_at));
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.get("*/api/v1/credit-limit-requests/:id", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!creditDetail(me)) return reply(forbidden());
    const r = credit().requests.find((x) => x.id === params.id);
    return r ? HttpResponse.json(r) : reply(fail(404, "NOT_FOUND", "limit request not found"));
  }),

  http.post("*/api/v1/credit-limit-requests/:id/:decision", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const c = credit();
    const r = c.requests.find((x) => x.id === params.id);
    if (!r) return reply(fail(404, "NOT_FOUND", "limit request not found"));
    const decision = params.decision as "approve" | "reject" | "withdraw";
    const body = (await request.json()) as Schemas["CreditLimitDecisionRequest"];
    if (decision === "withdraw") {
      if (r.requested_by_id !== me.user_id) return reply(forbidden());
    } else {
      if (!canApproveCredit(me)) return reply(forbidden());
      if (r.requested_by_id === me.user_id)
        return reply(fail(403, "SELF_APPROVAL", "you raised this request; another person decides"));
    }
    if (body.expected_version !== r.version)
      return reply(fail(409, "VERSION_CONFLICT", "the request changed since you read it"));
    if (r.status !== "submitted")
      return reply(fail(409, "INVALID_STATE", `the request is already ${r.status}`));
    if (decision === "reject" && !body.comment?.trim())
      return reply(invalid([{ field: "comment", message: "is required to reject" }]));
    const status =
      decision === "approve" ? "approved" : decision === "reject" ? "rejected" : "withdrawn";
    decide(r, status, me.user_id, body.comment?.trim() || null);
    credit().deciders.set(r.id, me.user_id);
    if (status === "approved") c.limits.set(r.customer_id, r.requested_limit);
    return HttpResponse.json(r);
  }),

  http.get("*/api/v1/customers/:id/balances", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!creditDetail(me)) return reply(forbidden());
    const items = credit()
      .balances.filter((b) => b.customer_id === params.id)
      .sort((a, b) =>
        a.as_of === b.as_of
          ? b.recorded_at.localeCompare(a.recorded_at)
          : b.as_of.localeCompare(a.as_of),
      );
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/customers/:id/balances", async ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    return withKey(request, async () => {
      if (!canManageCredit(me)) return forbidden();
      const cust = state().customers.find((x) => x.id === params.id);
      if (!cust) return notFound();
      if (ledgerBalance(cust.id))
        return fail(
          409,
          "BALANCE_ON_LEDGER",
          "This customer is on the ledger: the balance comes from posted entries; record a payment or an invoice.",
        );
      const body = (await request.json()) as Schemas["CustomerBalanceRequest"];
      const ageing = { ...ZERO_AGEING };
      const errors: Array<{ field: string; message: string }> = [];
      for (const k of BAND_KEYS) {
        const v = body[k] ?? "0.00";
        if (!MONEY_RE.test(v)) errors.push({ field: k, message: "must be an amount" });
        else ageing[k] = money(cents(v));
      }
      const total = BAND_KEYS.reduce((t, k) => t + cents(ageing[k]), 0n);
      if (cents(body.balance) !== total)
        errors.push({ field: "balance", message: "must equal the sum of the bands" });
      if (!/^\d{4}-\d{2}-\d{2}$/.test(body.as_of) || body.as_of > todayIso())
        errors.push({ field: "as_of", message: "must be today or earlier" });
      if (errors.length) return invalid(errors);
      const row = balanceRow(
        cust.id,
        body.as_of,
        ageing,
        "manual",
        null,
        me.user_id,
        now(),
        body.note ?? null,
      );
      credit().balances.push(row);
      return { status: 201, body: row };
    })();
  }),

  http.get("*/api/v1/balance-uploads/template", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!canManageCredit(me)) return reply(forbidden());
    const text = `${UPLOAD_FIELDS.join(",")}\r\nCUS-00118,94800.00,82400.00,0.00,12400.00,0.00,0.00,2026-12-01\r\n`;
    return new HttpResponse(text, {
      headers: {
        "Content-Type": "text/csv; charset=utf-8",
        "Content-Disposition": 'attachment; filename="customer-balances-template.csv"',
      },
    });
  }),

  http.get("*/api/v1/balance-uploads", ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!creditDetail(me)) return reply(forbidden());
    const items = [...credit().uploads].reverse().map((u) => ({ ...u, columns: [], rows: [] }));
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/balance-uploads", async ({ request }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!canManageCredit(me)) return reply(forbidden());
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
    for (const f of UPLOAD_FIELDS) {
      const free = (i: number) => ![...at.values()].includes(i);
      let i = header.findIndex((h, j) => free(j) && squash(h) === squash(f));
      if (i < 0)
        i = header.findIndex((h, j) => free(j) && (UPLOAD_ALIASES[f] ?? []).includes(squash(h)));
      if (i >= 0) at.set(f, i);
    }
    if (!at.has("customer_code"))
      return reply(
        invalid([{ field: "columns.customer_code", message: "no column is the customer code" }]),
      );
    const c = credit();
    const rows = checkUploadRows(
      data.map((r, i) => ({
        row: i + 2,
        values: Object.fromEntries(
          [...at.entries()]
            .map(([f, j]) => [f, r[j] ?? ""] as const)
            .filter(([, v]) => v.trim() !== ""),
        ) as Record<string, string>,
      })),
    );
    const ok = rows.filter((r) => r.status === "ok").length;
    const run: Upload = {
      id: nextId(),
      file_name: name,
      file_sha256: `mock-${c.uploads.length + 1}`,
      sheet: null,
      status: "checked",
      columns: header.map((h, i) => ({
        file_column: h,
        field: [...at.entries()].find(([, j]) => j === i)?.[0] ?? null,
        sample: data[0]?.[i] ?? "",
      })),
      rows,
      total_rows: rows.length,
      ok_rows: ok,
      error_rows: rows.length - ok,
      checked_by_name: me.display_name,
      checked_at: now(),
      applied_by_name: null,
      applied_at: null,
      applied_rows: null,
    };
    c.uploads.push(run);
    c.uploadFiles.set(run.id, text);
    return HttpResponse.json(run, { status: 201 });
  }),

  http.get("*/api/v1/balance-uploads/:id", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!creditDetail(me)) return reply(forbidden());
    const run = credit().uploads.find((u) => u.id === params.id);
    return run ? HttpResponse.json(run) : reply(fail(404, "NOT_FOUND", "balance upload not found"));
  }),

  http.post("*/api/v1/balance-uploads/:id/apply", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    return withKey(request, () => {
      if (!canManageCredit(me)) return forbidden();
      const c = credit();
      const run = c.uploads.find((u) => u.id === params.id);
      if (!run) return fail(404, "NOT_FOUND", "balance upload not found");
      if (run.status === "applied") return { status: 200, body: run };
      const file = c.uploadFiles.get(run.id);
      const other = c.uploads.find(
        (u) => u.id !== run.id && u.status === "applied" && c.uploadFiles.get(u.id) === file,
      );
      if (other)
        return fail(
          409,
          "FILE_ALREADY_IMPORTED",
          `this file was already applied (as ${other.file_name}); nothing was recorded`,
        );
      run.rows = checkUploadRows(run.rows.map((r) => ({ row: r.row, values: r.values })));
      let applied = 0;
      for (const r of run.rows) {
        if (r.status !== "ok" || !r.checked || !r.customer_id) continue;
        const ch = r.checked;
        c.balances.push(
          balanceRow(
            r.customer_id,
            ch.as_of ?? todayIso(),
            {
              not_due: ch.not_due ?? "0.00",
              days_1_30: ch.days_1_30 ?? "0.00",
              days_31_60: ch.days_31_60 ?? "0.00",
              days_61_90: ch.days_61_90 ?? "0.00",
              days_90_plus: ch.days_90_plus ?? "0.00",
            },
            "upload",
            run.id,
            me.user_id,
            now(),
          ),
        );
        applied++;
      }
      run.status = "applied";
      run.ok_rows = run.rows.filter((r) => r.status === "ok").length;
      run.error_rows = run.rows.length - run.ok_rows;
      run.applied_rows = applied;
      run.applied_by_name = me.display_name;
      run.applied_at = now();
      return { status: 200, body: run };
    })();
  }),

  http.post("*/api/v1/customer-imports/:id/limit-requests", ({ request, params }) => {
    const me = persona(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!canManageCredit(me)) return reply(forbidden());
    const s = state();
    const c = credit();
    const run = s.imports.find((r) => r.id === params.id);
    if (!run) return reply(fail(404, "NOT_FOUND", "customer import not found"));
    const raised: LimitRequest[] = [];
    const skipped: Array<{ customer_code: string; reason: string }> = [];
    for (const row of run.rows) {
      const limit = row.values.credit_limit?.replace(/[,\s]/g, "");
      if (!limit || row.outcome?.kind !== "created" || !row.outcome.customer_id) continue;
      const cust = s.customers.find((x) => x.id === row.outcome?.customer_id);
      if (!cust) continue;
      if (
        c.requests.some(
          (r) =>
            r.customer_id === cust.id && (r.status === "submitted" || r.import_run_id === run.id),
        )
      ) {
        skipped.push({ customer_code: cust.code, reason: "already has a limit request" });
        continue;
      }
      if (c.limits.get(cust.id) != null) {
        skipped.push({ customer_code: cust.code, reason: "already has a credit limit" });
        continue;
      }
      raised.push(
        newRequest(
          c,
          cust,
          money(cents(limit)),
          `Opening limit from import ${run.file_name}`,
          me.user_id,
          now(),
          run.id,
        ),
      );
    }
    return HttpResponse.json({ raised, skipped }, { status: 201 });
  }),
];
