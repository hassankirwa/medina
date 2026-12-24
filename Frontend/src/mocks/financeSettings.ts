//! Mock finance settings (plan `finance` phase 3; designs A3, A4; ADR 0007): the account mapping
//! and tax codes as governed proposals. Like the API: reading needs finance.read, .manage or
//! .approve; drafting, editing, submitting and withdrawing need finance.manage; deciding needs
//! finance.approve and is never done by a maker; one proposal under way per key; approval is
//! in force at once. The account mapping starts with an approved sample; tax starts empty, so
//! nothing taxes a document until someone approves codes. Every code and rate is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { ACCOUNTS } from "./finance";
import { branches, personas } from "./personas";

type Kind = "accounts" | "tax" | "invoicing" | "documents" | "credit-control" | "payment-accounts";
type Status = Schemas["ProposalStatusDto"];
type Mapping = Schemas["AccountMappingDto"];
type Tax = Schemas["TaxSettingsValueDto"];
type Invoicing = Schemas["InvoicingValueDto"];
type Documents = Schemas["DocumentDetailsValueDto"];
type CreditControl = Schemas["CreditControlValueDto"];
type FieldErr = { field: string; message: string };

interface Proposal {
  id: string;
  number: number;
  status: Status;
  value: Mapping | Tax | Invoicing | Documents | CreditControl | PaymentAccounts;
  comment: string;
  version: number;
  created_by: string;
  created_at: string;
  updated_by: string;
  updated_at: string;
  submitted_by: string | null;
  submitted_at: string | null;
  decided_by: string | null;
  decided_at: string | null;
  decision_comment: string | null;
  effective_from: string | null;
  replaces_id: string | null;
}

interface State {
  proposals: Record<Kind, Proposal[]>;
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
}

let state: State;

/** The API's sample (`CreditControl::sample`). */
const CREDIT_SAMPLE: CreditControl = {
  overdue: { mode: "hold", days: 60, ignore_under: "1000.00" },
  over_limit: { mode: "hold", percent: 110 },
  bounced_cheque: { mode: "hold", days: 90 },
  broken_promise: { mode: "warn" },
  exempt: [],
  release_when_clear: true,
  run_at: "06:00",
  release_grace_days: 7,
  write_off_vat: "gross",
  relief_years: 3,
  suggested_limit: { months: 12, cover: "1.2", round_to: "10000.00", slow_days: 15, min_months: 3 },
};

const userOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;

export function resetFinanceSettings(): void {
  const finance = userOf("finance").user_id;
  const director = userOf("director").user_id;
  state = {
    proposals: {
      accounts: [],
      tax: [],
      invoicing: [],
      documents: [],
      "credit-control": [],
      "payment-accounts": [],
    },
    keys: new Map(),
    seq: 0,
  };
  state.proposals.accounts.push({
    id: nextId(),
    number: 1,
    status: "approved",
    value: {
      accounts: [
        { account_code: "1010", package_code: "1010-MPESA" },
        { account_code: "1020", package_code: "1020" },
        { account_code: "1100", package_code: "1200" },
        { account_code: "2100", package_code: "2100" },
        { account_code: "2200", package_code: "2310" },
        { account_code: "4000", package_code: "4000" },
      ],
    },
    comment: "Sample codes, to be confirmed by the accountant",
    version: 3,
    created_by: finance,
    created_at: "2026-12-02T08:00:00Z",
    updated_by: finance,
    updated_at: "2026-12-02T08:00:00Z",
    submitted_by: finance,
    submitted_at: "2026-12-02T08:05:00Z",
    decided_by: director,
    decided_at: "2026-12-02T11:30:00Z",
    decision_comment: null,
    effective_from: "2026-12-02T11:30:00Z",
    replaces_id: null,
  });
  // Sample tax codes, approved so a supplier bill can be entered in the demo (plan `finance`
  // phase 4.2). Every rate is made up until the accountant confirms them.
  state.proposals.tax.push({
    id: nextId(),
    number: 1,
    status: "approved",
    value: {
      codes: [
        {
          code: "S16",
          name: "VAT standard",
          kind: "vat_standard",
          rates: [{ rate: "16", valid_from: "2021-01-01" }],
          account_code: "2200",
          input_account_code: "1300",
        },
        {
          code: "Z0",
          name: "Zero-rated",
          kind: "vat_zero",
          rates: [{ rate: "0", valid_from: "2021-01-01" }],
          account_code: "2200",
        },
        { code: "EX", name: "Exempt", kind: "vat_exempt", rates: [] },
      ],
      kra_pin: null,
      registered_name: null,
    },
    comment: "Sample rates, to be confirmed by the accountant",
    version: 3,
    created_by: finance,
    created_at: "2026-12-02T08:10:00Z",
    updated_by: finance,
    updated_at: "2026-12-02T08:10:00Z",
    submitted_by: finance,
    submitted_at: "2026-12-02T08:15:00Z",
    decided_by: director,
    decided_at: "2026-12-02T11:35:00Z",
    decision_comment: null,
    effective_from: "2026-12-02T11:35:00Z",
    replaces_id: null,
  });
  // Invoicing defaults (plan `finance` phase 7; BD-05 "best practice for now").
  state.proposals.invoicing.push(
    approvedSample(
      finance,
      director,
      {
        default_tax_code: "S16",
        rounding: "per_line",
        invoice_timing: "per_delivery",
        etims_enabled: true,
        products: [],
      },
      "Provisional defaults until go-live",
    ),
  );
  // Credit control (plan `finance` phase 8; Q1, Q2, Q4): the sample defaults, approved as the
  // dev seed does, so the rules run in the demo.
  state.proposals["credit-control"].push(
    approvedSample(
      finance,
      director,
      // The demo claims VAT relief on write-offs (the API's sample writes off the gross only).
      { ...CREDIT_SAMPLE, write_off_vat: "claim_relief" },
      "Sample thresholds until the director's numbers",
    ),
  );
  // Each branch's till and Gulf account (plan `finance-revision` F1): demo numbers except the
  // Nairobi Gulf account the owner confirmed.
  state.proposals["payment-accounts"].push(
    approvedSample(finance, director, paymentSample(), "Branch tills and Gulf accounts"),
  );
  // What branded documents print under the name. Made up.
  state.proposals.documents.push(
    approvedSample(
      finance,
      director,
      {
        registered_address: "Along ICD Road, opposite Hifadhi House, Nairobi, Kenya",
        phone: "+254 724 553 242 / +254 735 409 421",
        email: "info@medinaremedies.co.ke",
        website: "",
        logo: null,
        brand_color: "#0b4fd1",
        watermark: true,
      },
      "Letterhead details",
    ),
  );
}

function approvedSample(
  by: string,
  director: string,
  value: Invoicing | Documents | CreditControl | PaymentAccounts,
  comment: string,
): Proposal {
  return {
    id: nextId(),
    number: 1,
    status: "approved",
    value,
    comment,
    version: 3,
    created_by: by,
    created_at: "2026-12-03T08:00:00Z",
    updated_by: by,
    updated_at: "2026-12-03T08:00:00Z",
    submitted_by: by,
    submitted_at: "2026-12-03T08:05:00Z",
    decided_by: director,
    decided_at: "2026-12-03T10:00:00Z",
    decision_comment: null,
    effective_from: "2026-12-03T10:00:00Z",
    replaces_id: null,
  };
}

function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-0000000e${state.seq.toString(16).padStart(4, "0")}`;
}

resetFinanceSettings();

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const has = (me: Me, perm: string) => me.organization_permissions.includes(perm);
const reads = (me: Me) =>
  has(me, "finance.read") || has(me, "finance.manage") || has(me, "finance.approve");

function nameOf(id: string | null): string | null {
  if (!id) return null;
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === id);
  return p && !("error" in p.me) ? p.me.display_name : "Medina user";
}

function problem(status: number, code: string, message: string, fields: FieldErr[] = []) {
  return {
    status,
    body: { code, message, request_id: "mock-finance-settings", details: { fields } },
  };
}

function err(status: number, code: string, message: string, fields: FieldErr[] = []) {
  const p = problem(status, code, message, fields);
  return HttpResponse.json(p.body, { status });
}

function idempotent(key: string | null, run: () => { status: number; body: unknown }) {
  if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
  const prior = state.keys.get(key);
  const res = prior ?? run();
  if (!prior && res.status < 500) state.keys.set(key, res);
  return HttpResponse.json(res.body as object, { status: res.status });
}

function dto(p: Proposal) {
  return {
    ...p,
    created_by_name: nameOf(p.created_by)!,
    updated_by_name: nameOf(p.updated_by)!,
    submitted_by_name: nameOf(p.submitted_by),
    decided_by_name: nameOf(p.decided_by),
  };
}

/** The account mapping in force, for the journal export mock; null until one is approved. */
export function effectiveMapping(): Mapping | null {
  return (effective("accounts")?.value as Mapping | undefined) ?? null;
}

/** The tax codes in force, for the supplier bills mock; null until some are approved. */
export function effectiveTax(): Tax | null {
  return (effective("tax")?.value as Tax | undefined) ?? null;
}

const effective = (kind: Kind) =>
  state.proposals[kind]
    .filter((p) => p.status === "approved")
    .sort((a, b) => (b.effective_from ?? "").localeCompare(a.effective_from ?? ""))[0] ?? null;

const isMaker = (p: Proposal, user: string) =>
  p.created_by === user || p.updated_by === user || p.submitted_by === user;

const ACCOUNT_CODE = /^[A-Z0-9][A-Z0-9._-]{0,29}$/;
const PACKAGE_CODE = /^[A-Za-z0-9][A-Za-z0-9._\-/]{0,29}$/;
const PERCENT = /^\d{1,3}(\.\d{1,2})?$/;

function onChart(field: string, code: string | null | undefined, taxOnly: boolean, e: FieldErr[]) {
  if (!code) return;
  const a = ACCOUNTS.find((x) => x.code === code);
  if (!a) e.push({ field, message: "is not one of Medina's accounts" });
  else if (taxOnly && a.kind !== "tax") e.push({ field, message: "must be a tax account" });
}

/** The API's checks, enough to show its field errors on the screens. */

/** The credit control settings in force, for the credit mocks; null until approved. */
export function effectiveCreditControl(): CreditControl | null {
  return (effective("credit-control")?.value as CreditControl | undefined) ?? null;
}

function checkCredit(v: CreditControl | undefined, e: FieldErr[]): CreditControl | null {
  if (!v) {
    e.push({ field: "value", message: "is required" });
    return null;
  }
  const range = (field: string, n: number, lo: number, hi: number) => {
    if (!Number.isInteger(n) || n < lo || n > hi)
      e.push({ field: `value.${field}`, message: `must be ${lo} to ${hi}` });
  };
  range("overdue.days", v.overdue.days, 1, 365);
  range("over_limit.percent", v.over_limit.percent, 50, 500);
  range("bounced_cheque.days", v.bounced_cheque.days, 1, 365);
  range("release_grace_days", v.release_grace_days, 0, 90);
  range("relief_years", v.relief_years ?? 3, 1, 10);
  range("suggested_limit.months", v.suggested_limit.months, 1, 36);
  range("suggested_limit.slow_days", v.suggested_limit.slow_days, 0, 180);
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(v.run_at))
    e.push({ field: "value.run_at", message: 'must be a time such as "06:00"' });
  (v.exempt ?? []).forEach((x, i) => {
    if (!x.reason.trim())
      e.push({ field: `value.exempt[${i}].reason`, message: "say why, in 1-500 characters" });
  });
  return e.length ? null : v;
}

function check(
  kind: Kind,
  value: unknown,
  e: FieldErr[],
): Mapping | Tax | Invoicing | Documents | CreditControl | PaymentAccounts | null {
  if (kind === "credit-control") return checkCredit(value as CreditControl | undefined, e);
  if (kind === "payment-accounts") return checkPayments(value as PaymentAccounts | undefined, e);
  if (kind === "invoicing") {
    const v = value as Invoicing | undefined;
    const codes = effectiveTax()?.codes.map((c) => c.code) ?? [];
    if (!v || !codes.includes(v.default_tax_code))
      e.push({ field: "value.default_tax_code", message: "must be an approved tax code" });
    (v?.products ?? []).forEach((p, i) => {
      if (!codes.includes(p.tax_code))
        e.push({ field: `value.products[${i}].tax_code`, message: "must be an approved tax code" });
    });
    return e.length ? null : (v ?? null);
  }
  if (kind === "documents") {
    const v = (value ?? {}) as Documents;
    const t = (x?: string | null) => (x ?? "").trim();
    if (t(v.email) && !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(t(v.email)))
      e.push({ field: "value.email", message: "must be an email address" });
    if (t(v.phone) && !/^[0-9 +()\-/]{1,40}$/.test(t(v.phone)))
      e.push({ field: "value.phone", message: "must be a phone number" });
    if (v.logo != null) {
      if (!/^data:image\/(png|jpeg|jpg);base64,/.test(v.logo))
        e.push({ field: "value.logo", message: "must be a PNG or JPEG image" });
      else if (Math.floor((v.logo.length - v.logo.indexOf(",") - 1) * 0.75) > 500 * 1024)
        e.push({ field: "value.logo", message: "must be 500 KB or smaller" });
    }
    const color = t(v.brand_color) || "#0b4fd1";
    if (!/^#[0-9a-f]{6}$/i.test(color))
      e.push({
        field: "value.brand_color",
        message: "must be a colour like #0b4fd1 (# and six hex digits)",
      });
    return e.length
      ? null
      : {
          registered_address: t(v.registered_address),
          phone: t(v.phone),
          email: t(v.email),
          website: t(v.website),
          logo: v.logo ?? null,
          brand_color: color.toLowerCase(),
          watermark: v.watermark ?? true,
        };
  }
  if (kind === "accounts") {
    const v = value as Mapping | undefined;
    if (!v?.accounts?.length) {
      e.push({ field: "value.accounts", message: "needs 1 to 500 rows" });
      return null;
    }
    const seen = new Set<string>();
    v.accounts.forEach((a, i) => {
      const at = (f: string) => `value.accounts[${i}].${f}`;
      const code = a.account_code.trim();
      if (!ACCOUNT_CODE.test(code)) e.push({ field: at("account_code"), message: "is invalid" });
      else if (seen.has(code)) e.push({ field: at("account_code"), message: "is mapped twice" });
      else onChart(at("account_code"), code, false, e);
      seen.add(code);
      if (!PACKAGE_CODE.test(a.package_code.trim()))
        e.push({
          field: at("package_code"),
          message: "must be the package's code: letters, digits, . _ - /, at most 30",
        });
    });
    return e.length
      ? null
      : {
          accounts: v.accounts
            .map((a) => ({
              account_code: a.account_code.trim(),
              package_code: a.package_code.trim(),
            }))
            .sort((a, b) => a.account_code.localeCompare(b.account_code)),
        };
  }
  const v = value as Tax | undefined;
  if (!v?.codes?.length) {
    e.push({ field: "value.codes", message: "needs 1 to 500 codes" });
    return null;
  }
  v.codes.forEach((c, i) => {
    const at = (f: string) => `value.codes[${i}].${f}`;
    if (c.kind !== "vat_exempt") {
      if (!c.account_code) e.push({ field: at("account_code"), message: "is required" });
      if (!c.rates.length) e.push({ field: at("rates"), message: "needs 1 to 50 dated rates" });
    }
    c.rates.forEach((r, j) => {
      if (!PERCENT.test(r.rate.trim()))
        e.push({ field: `${at("rates")}[${j}].rate`, message: "must be a percentage" });
    });
    onChart(at("account_code"), c.account_code, true, e);
    onChart(at("input_account_code"), c.input_account_code, true, e);
  });
  if (v.kra_pin && !/^[A-Z]\d{9}[A-Z]$/.test(v.kra_pin.trim().toUpperCase()))
    e.push({ field: "value.kra_pin", message: "must be a letter, 9 digits and a letter" });
  return e.length
    ? null
    : {
        ...v,
        kra_pin: v.kra_pin ? v.kra_pin.trim().toUpperCase() : null,
        registered_name: v.registered_name?.trim() || null,
      };
}

const NEXT: Record<string, Partial<Record<Status, Status>>> = {
  submit: { draft: "submitted" },
  withdraw: { draft: "withdrawn", submitted: "withdrawn" },
  approve: { submitted: "approved" },
  reject: { submitted: "rejected" },
};

function handlers(kind: Kind) {
  const base =
    kind === "documents"
      ? "*/api/v1/settings/organization-documents"
      : kind === "payment-accounts"
        ? "*/api/v1/settings/branch-payment-accounts"
        : `*/api/v1/settings/finance-${kind}`;
  const list = () => state.proposals[kind];
  return [
    http.get(base, ({ request }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
      if (!reads(me)) return err(403, "FORBIDDEN", "finance.read is required");
      const e = effective(kind);
      return HttpResponse.json({
        effective: e ? dto(e) : null,
        pending: list()
          .filter((p) => p.status === "draft" || p.status === "submitted")
          .map(dto),
        ...(kind === "credit-control" ? { sample: CREDIT_SAMPLE } : {}),
        ...(kind === "payment-accounts" ? { sample: paymentSample() } : {}),
      });
    }),

    http.get(`${base}/history`, ({ request }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
      if (!reads(me)) return err(403, "FORBIDDEN", "finance.read is required");
      const url = new URL(request.url);
      const limit = Math.min(200, Number(url.searchParams.get("limit") ?? 20) || 20);
      const all = [...list()].sort((a, b) => b.number - a.number);
      const items = all.slice(0, limit);
      return HttpResponse.json({
        items: items.map(dto),
        next_before: all.length > limit ? items.at(-1)!.id : null,
      });
    }),

    http.post(`${base}/proposals`, async ({ request }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
      if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "finance.manage is required");
      const input = (await request.json()) as { value?: unknown; comment?: string };
      return idempotent(request.headers.get("Idempotency-Key"), () => {
        const errors: FieldErr[] = [];
        const value = check(kind, input.value, errors);
        const comment = (input.comment ?? "").trim();
        if (!comment) errors.push({ field: "comment", message: "is required" });
        if (!value || errors.length)
          return problem(422, "VALIDATION_FAILED", "request validation failed", errors);
        if (list().some((p) => p.status === "draft" || p.status === "submitted"))
          return problem(409, "PROPOSAL_PENDING", "a proposal is already under way");
        const at = new Date().toISOString();
        const p: Proposal = {
          id: nextId(),
          number: list().length + 1,
          status: "draft",
          value,
          comment,
          version: 1,
          created_by: me.user_id,
          created_at: at,
          updated_by: me.user_id,
          updated_at: at,
          submitted_by: null,
          submitted_at: null,
          decided_by: null,
          decided_at: null,
          decision_comment: null,
          effective_from: null,
          replaces_id: null,
        };
        list().push(p);
        return { status: 201, body: dto(p) };
      });
    }),

    http.get(`${base}/proposals/:id`, ({ params, request }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
      if (!reads(me)) return err(403, "FORBIDDEN", "finance.read is required");
      const p = list().find((x) => x.id === params.id);
      return p ? HttpResponse.json(dto(p)) : err(404, "NOT_FOUND", "no such proposal");
    }),

    http.patch(`${base}/proposals/:id`, async ({ params, request }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
      if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "finance.manage is required");
      const p = list().find((x) => x.id === params.id);
      if (!p) return err(404, "NOT_FOUND", "no such proposal");
      const input = (await request.json()) as {
        expected_version?: number;
        value?: unknown;
        comment?: string;
      };
      if (p.status !== "draft") return err(409, "INVALID_STATE", "only a draft is edited");
      if (input.expected_version !== p.version)
        return err(409, "VERSION_CONFLICT", "the proposal changed");
      const errors: FieldErr[] = [];
      const value = input.value != null ? check(kind, input.value, errors) : null;
      if (input.comment != null && !input.comment.trim())
        errors.push({ field: "comment", message: "is required" });
      if (errors.length) return err(422, "VALIDATION_FAILED", "request validation failed", errors);
      if (value) p.value = value;
      if (input.comment) p.comment = input.comment.trim();
      p.version += 1;
      p.updated_by = me.user_id;
      p.updated_at = new Date().toISOString();
      return HttpResponse.json(dto(p));
    }),

    http.post(`${base}/proposals/:id/:step`, async ({ params, request }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
      const step = String(params.step);
      if (!NEXT[step]) return err(404, "NOT_FOUND", "no such step");
      const decision = step === "approve" || step === "reject";
      const perm = decision ? "finance.approve" : "finance.manage";
      if (!has(me, perm)) return err(403, "FORBIDDEN", `${perm} is required`);
      const input = (await request.json()) as { comment?: string | null };
      return idempotent(request.headers.get("Idempotency-Key"), () => {
        const p = list().find((x) => x.id === params.id);
        if (!p) return problem(404, "NOT_FOUND", "no such proposal");
        const next = NEXT[step]![p.status];
        if (!next)
          return problem(409, "INVALID_STATE", `a ${p.status} proposal can't be ${step}ed`);
        if (decision && isMaker(p, me.user_id))
          return problem(403, "SELF_APPROVAL", "you drafted, edited or submitted this proposal");
        const comment = (input.comment ?? "").trim();
        if (step === "reject" && !comment)
          return problem(422, "VALIDATION_FAILED", "request validation failed", [
            { field: "comment", message: "is required to reject" },
          ]);
        const at = new Date().toISOString();
        if (step === "submit") {
          p.submitted_by = me.user_id;
          p.submitted_at = at;
        } else {
          p.decided_by = me.user_id;
          p.decided_at = at;
          p.decision_comment = comment || null;
        }
        if (step === "approve") {
          p.replaces_id = effective(kind)?.id ?? null;
          p.effective_from = at;
        }
        p.status = next;
        p.version += 1;
        return { status: 200, body: dto(p) };
      });
    }),
  ];
}

export const financeSettingsHandlers = [
  ...handlers("accounts"),
  ...handlers("tax"),
  ...handlers("invoicing"),
  ...handlers("documents"),
  ...handlers("credit-control"),
  ...handlers("payment-accounts"),
  http.get("*/api/v1/branches", ({ request }) => {
    if (!who(request)) return err(401, "UNAUTHENTICATED", "Sign in again.");
    return HttpResponse.json(Object.values(branches));
  }),
  // A branch's own accounts, as counter staff see them.
  http.get("*/api/v1/finance/payment-accounts", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branch = new URL(request.url).searchParams.get("branch_id");
    const value = effective("payment-accounts")?.value as PaymentAccounts | undefined;
    return HttpResponse.json(
      (value?.accounts ?? [])
        .filter((a) => a.branch_id === branch)
        .map((a) => ({
          kind: a.kind,
          label: a.label,
          number: a.number,
          paybill: a.paybill ?? null,
          active: a.active,
          start_date: a.start_date,
          demo: a.number.startsWith("DEMO"),
          instructions:
            a.kind === "gulf_bank" && a.paybill
              ? `Paybill ${a.paybill}, account ${a.number}`
              : `Till ${a.number}`,
        })),
    );
  }),
  // Any signed-in user, for printing branded documents.
  http.get("*/api/v1/organization/document-details", ({ request }) => {
    if (!who(request)) return err(401, "UNAUTHENTICATED", "Sign in again.");
    return HttpResponse.json(effective("documents")?.value ?? null);
  }),
];

type PaymentAccounts = Schemas["PaymentAccountsValueDto"];

/** A demo till and Gulf account per branch; the Nairobi Gulf account is the owner's real one. */
function paymentSample(): PaymentAccounts {
  return {
    accounts: Object.values(branches).flatMap((b) => [
      {
        branch_id: b.id,
        kind: "mpesa_till",
        label: `${b.name} till`,
        number: `DEMO-TILL-${b.code}`,
        paybill: null,
        active: true,
        start_date: "2026-12-01",
      },
      {
        branch_id: b.id,
        kind: "gulf_bank",
        label: `${b.name} Gulf account`,
        number: b.code === "MAIN" ? "0900364801" : `DEMO-GULF-${b.code}`,
        paybill: "985050",
        active: true,
        start_date: "2026-12-01",
      },
    ]),
  };
}

function checkPayments(v: PaymentAccounts | undefined, e: FieldErr[]): PaymentAccounts | null {
  const seen = new Set<string>();
  (v?.accounts ?? []).forEach((a, i) => {
    const digits = a.kind === "gulf_bank" ? /^\d{6,20}$/ : /^\d{5,7}$/;
    if (!digits.test(a.number) && !/^DEMO[A-Z0-9-]{0,26}$/.test(a.number))
      e.push({ field: `value.accounts[${i}].number`, message: "is not a valid number" });
    const k = `${a.kind}:${a.number}`;
    if (seen.has(k))
      e.push({ field: `value.accounts[${i}].number`, message: "is already another branch's" });
    seen.add(k);
  });
  return e.length || !v ? null : v;
}
