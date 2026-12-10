//! Write-offs in mock mode (plan `finance` phase 8.4, 8.9; design F12). Like the API: finance
//! readers see them; finance (`finance.manage`) requests one on a customer's open invoices
//! (each amount at most the balance due) with a reason and up to 5 files of evidence (PDF, JPEG,
//! PNG, 10 MiB each), withdraws it or reverses it with a reason; the director
//! (`finance.approve`) approves or rejects it, never the maker. Approval posts WO-YYYY-NNNNN in
//! ADJ (Dr 6100 Bad debts, Cr 1100 Receivables matched to each invoice) through the ledger
//! mock; reversal undoes the matches and mirrors the entry, so the invoices are open again.
//! Seeded: Lakeview Chemists' INV-0160 (9,500.00) awaiting approval, requested by Joyce
//! Otieno, and WO-2026-00001 on Coast Care's INV-00001, posted and then reversed (the customer
//! paid after all), which is how F3 shows a write-off on an invoice.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockCustomer } from "./customers";
import {
  matchMockLines,
  mockDocument,
  mockEntries,
  mockEntry,
  openCustomerLines,
  postMockEntry,
  reverseMockEntry,
  unmatchMock,
} from "./finance";
import { readWriteOffsFrom } from "./financeCollections";
import { effectiveCreditControl } from "./financeSettings";
import { personas } from "./personas";

type WriteOff = Schemas["WriteOffDto"];
type Result = { status: number; body: unknown };
type FieldErr = { field: string; message: string };

interface Stored extends WriteOff {
  /** The match per line, so a reversal can undo it. */
  matches: string[];
  /** Evidence id → its bytes. */
  files: Map<string, Uint8Array>;
}

interface State {
  items: Stored[];
  keys: Map<string, Result>;
  seq: number;
  number: number;
  /** VR-YYYY-NNNNN taken. */
  reliefNumber: number;
}

let state: State;

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;
/** Today in Nairobi (UTC+3 all year). */
const today = () => new Date(Date.now() + 3 * 3_600_000).toISOString().slice(0, 10);
function addDays(day: string, n: number): string {
  const d = new Date(`${day}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}
function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-0000000d${state.seq.toString(16).padStart(4, "0")}`;
}

function cents(v: string): bigint {
  const [i, f = ""] = v.split(".");
  return BigInt(i || "0") * 100n + BigInt((f + "00").slice(0, 2));
}
function money(c: bigint): string {
  return `${c / 100n}.${String(c % 100n).padStart(2, "0")}`;
}

const PDF = new TextEncoder().encode("%PDF-1.4\n% made-up evidence\n");

function evidence(name: string, type: string, by: Me, at: string, bytes = PDF) {
  const id = nextId();
  return {
    dto: {
      id,
      file_name: name,
      content_type: type,
      size_bytes: bytes.length,
      uploaded_at: at,
      uploaded_by: by.user_id,
      uploaded_by_name: by.display_name,
    },
    bytes,
  };
}

export function resetFinanceWriteOffs(): void {
  state = { items: [], keys: new Map(), seq: 0, number: 0, reliefNumber: 0 };
  const finance = meOf("finance");
  const director = meOf("director");
  const lakeview = mockCustomer("CUS-00131")!;
  const coast = mockCustomer("CUS-00118")!;
  const day = today();

  // WO-2026-00001: posted on 01 Dec and reversed when Coast Care paid. Posts nothing here: the
  // invoices mock keeps INV-00001's balance, which the write-off and its reversal left as it was.
  state.number = 1;
  state.items.push({
    id: nextId(),
    code: "WO-2026-00001",
    customer_id: coast.id,
    customer_code: coast.code,
    customer_name: coast.name,
    branch_id: coast.home_branch_id!,
    amount: "1500.00",
    reason: "Disputed short delivery, written off before the customer agreed to pay",
    status: "reversed",
    lines: [
      {
        line_id: nextId(),
        line_no: 1,
        document: "INV-00001",
        amount: "1500.00",
        balance_due: null,
      },
    ],
    evidence: [],
    relief: [],
    requested_by: finance.user_id,
    requested_by_name: finance.display_name,
    requested_at: "2026-11-28T09:00:00Z",
    decided_by: director.user_id,
    decided_by_name: director.display_name,
    decided_at: "2026-12-01T10:00:00Z",
    decision_comment: "Approved",
    write_off_date: "2026-12-01",
    entry_id: null,
    reversal_entry_id: null,
    reversed_at: "2026-12-05T08:30:00Z",
    reversed_by: finance.user_id,
    reverse_reason: "Customer paid the 1,500.00 after all",
    version: 3,
    matches: [],
    files: new Map(),
  });

  // Awaiting the director: Lakeview's INV-0160, re-opened when the cheque bounced.
  const inv = openCustomerLines(lakeview.id).find((x) => mockDocument(x.entry.id) === "INV-0160");
  const at = `${addDays(day, -1)}T09:30:00Z`;
  const files = [
    evidence("demand-letter.pdf", "application/pdf", finance, at),
    evidence("returned-cheque.pdf", "application/pdf", finance, at),
  ];
  state.items.push({
    id: nextId(),
    code: null,
    customer_id: lakeview.id,
    customer_code: lakeview.code,
    customer_name: lakeview.name,
    branch_id: lakeview.home_branch_id!,
    amount: "9500.00",
    reason: "Cheque bounced; the pharmacy has closed and the owner is unreachable",
    status: "requested",
    lines: inv
      ? [
          {
            line_id: inv.line.id,
            line_no: 1,
            document: "INV-0160",
            amount: "9500.00",
            balance_due: inv.line.balance_due ?? null,
          },
        ]
      : [],
    evidence: files.map((f) => f.dto),
    relief: [],
    requested_by: finance.user_id,
    requested_by_name: finance.display_name,
    requested_at: at,
    decided_by: null,
    decided_by_name: null,
    decided_at: null,
    decision_comment: null,
    write_off_date: null,
    entry_id: null,
    reversal_entry_id: null,
    reversed_at: null,
    reversed_by: null,
    reverse_reason: null,
    version: 1,
    matches: [],
    files: new Map(files.map((f) => [f.dto.id, f.bytes])),
  });
}

readWriteOffsFrom((customerId) =>
  state.items.some((w) => w.customer_id === customerId && w.status === "requested"),
);

function who(request: Request): Me | null {
  const t = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === t);
  return p && !("error" in p.me) ? p.me : null;
}
const has = (me: Me, p: string) => me.organization_permissions.includes(p);
const reads = (me: Me) => has(me, "finance.read") || has(me, "finance.manage");

function fail(status: number, code: string, message: string, fields: FieldErr[] = []): Result {
  return {
    status,
    body: {
      code,
      message,
      request_id: "mock-write-offs",
      details: fields.length ? { fields } : {},
    },
  };
}
const reply = (r: Result) => HttpResponse.json(r.body as object, { status: r.status });

async function withKey(request: Request, run: () => Promise<Result> | Result) {
  const key = request.headers.get("Idempotency-Key");
  if (!key)
    return reply(fail(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required"));
  const prior = state.keys.get(key);
  if (prior) return reply(prior);
  const r = await run();
  if (r.status < 500) state.keys.set(key, r);
  return reply(r);
}

/** The DTO, with each line's balance due read from the ledger now. */
function dto({ matches: _m, files: _f, ...w }: Stored): WriteOff {
  return {
    ...w,
    lines: w.lines.map((l) => {
      const open = openCustomerLines(w.customer_id).find((x) => x.line.id === l.line_id);
      return { ...l, balance_due: open ? (open.line.balance_due ?? null) : l.balance_due };
    }),
  };
}

const find = (id: unknown) => state.items.find((w) => w.id === id);
const EXT: Record<string, string> = {
  pdf: "application/pdf",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  png: "image/png",
};

type Relief = Schemas["VatReliefDto"];
const LIVE: Relief["status"][] = ["requested", "claimed", "refunded"];

function findRelief(id: unknown): { w: Stored; r: Relief } | undefined {
  for (const w of state.items) {
    const r = w.relief.find((x) => x.id === id);
    if (r) return { w, r };
  }
  return undefined;
}

/**
 * What a written-off invoice carried: its date, gross and VAT (the tax lines of its entry). The
 * mock's seeded invoices post no tax lines, so they are taken as standard-rated (16% included)
 * for the demo; the API reads the sales invoice's own VAT (opening invoices: none).
 */
function basis(lineId: string, document: string, writtenOff: string): Relief["lines"][number] {
  const e = mockEntries().find((x) => x.lines.some((l) => l.id === lineId));
  const debit = e?.lines.find((l) => l.id === lineId);
  const gross = cents(debit?.amount ?? writtenOff);
  const taxed = (e?.lines ?? [])
    .filter((l) => l.side === "credit" && l.account_code.startsWith("22"))
    .reduce((t, l) => t + cents(l.amount), 0n);
  const vat = taxed > 0n ? taxed : (gross * 16n + 58n) / 116n;
  const share = gross === 0n ? 0n : (vat * cents(writtenOff) * 2n + gross) / (2n * gross);
  return {
    document,
    invoice_date: e?.entry_date ?? today(),
    invoice_gross: money(gross),
    invoice_vat: money(vat),
    written_off: writtenOff,
    vat: money(share),
  };
}

const BASE = "*/api/v1/finance/write-offs";

export const financeWriteOffsHandlers = [
  // VAT bad-debt relief (finance gaps G4), as the API: a posted write-off, one live claim, the
  // director approves (never the maker) posting Dr 2215 / Cr 6100 in ADJ; KRA's refund posts
  // Dr the bank journal's account / Cr 2215, its refusal reverses the relief.
  http.post(`${BASE}/:id/vat-relief`, ({ request, params }) =>
    withKey(request, async () => {
      const me = who(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      if (!has(me, "finance.manage")) return fail(403, "FORBIDDEN", "finance.manage is required");
      const w = find(params.id);
      if (!w) return fail(404, "NOT_FOUND", "write-off not found");
      const body = (await request.json()) as Schemas["VatReliefRequest"];
      const ground = body.ground === "age" || body.ground === "insolvency" ? body.ground : null;
      if (!ground)
        return fail(422, "VALIDATION_FAILED", "Check the form", [
          { field: "ground", message: "is age or insolvency" },
        ]);
      const note = body.note?.trim() || null;
      if (ground === "insolvency" && !note)
        return fail(422, "VALIDATION_FAILED", "Check the form", [
          { field: "note", message: "say what shows the customer is insolvent" },
        ]);
      const cc = effectiveCreditControl();
      if (cc?.write_off_vat !== "claim_relief")
        return fail(409, "VAT_RELIEF_OFF", "the setting does not claim VAT relief");
      if (w.status !== "posted")
        return fail(409, "INVALID_STATE", `a ${w.status} write-off has no VAT to relieve`);
      if (w.relief.some((r) => LIVE.includes(r.status)))
        return fail(409, "VAT_RELIEF_LIVE", "the write-off has a live VAT relief claim");
      const lines = w.lines.map((l) => basis(l.line_id, l.document, l.amount));
      if (ground === "age") {
        const years = cc.relief_years ?? 3;
        const cutoff = `${Number(today().slice(0, 4)) - years}${today().slice(4)}`;
        const young = lines.find((l) => l.invoice_date > cutoff);
        if (young)
          return fail(
            409,
            "RELIEF_NOT_DUE",
            `${young.document} is dated ${young.invoice_date}: relief on age needs invoices older than ${years} years`,
          );
      }
      if (ground === "insolvency" && w.evidence.length === 0)
        return fail(409, "RELIEF_EVIDENCE_REQUIRED", "add the evidence of insolvency first");
      const total = lines.reduce((t, l) => t + cents(l.vat), 0n);
      if (total === 0n) return fail(409, "NO_VAT_TO_RELIEVE", "the invoices carry no VAT");
      const r: Relief = {
        id: nextId(),
        write_off_id: w.id,
        code: null,
        ground,
        note,
        amount: money(total),
        status: "requested",
        requested_by: me.user_id,
        requested_by_name: me.display_name,
        requested_at: new Date().toISOString(),
        decided_by_name: null,
        decided_at: null,
        decision_comment: null,
        entry_id: null,
        outcome_by_name: null,
        outcome_at: null,
        outcome_note: null,
        outcome_entry_id: null,
        lines,
        version: 1,
      };
      w.relief.unshift(r);
      return { status: 201, body: r };
    }),
  ),

  http.get("*/api/v1/finance/vat-relief/:id", ({ request, params }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const found = findRelief(params.id);
    return found
      ? HttpResponse.json(found.r)
      : reply(fail(404, "NOT_FOUND", "VAT relief claim not found"));
  }),

  http.post("*/api/v1/finance/vat-relief/:id/:step", ({ request, params }) =>
    withKey(request, async () => {
      const me = who(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      const step = String(params.step);
      const found = findRelief(params.id);
      if (!found) return fail(404, "NOT_FOUND", "VAT relief claim not found");
      const { w, r } = found;
      const decide = step === "approve" || step === "reject";
      const mine = r.requested_by === me.user_id;
      const perm = decide ? "finance.approve" : "finance.manage";
      if (!(step === "withdraw" && mine) && !has(me, perm))
        return fail(403, "FORBIDDEN", `${perm} is required`);
      const body = (await request.json()) as Schemas["VatReliefStepRequest"];
      if (body.expected_version !== r.version)
        return fail(409, "VERSION_CONFLICT", "the claim changed since you read it");
      const want = step === "refunded" || step === "refused" ? "claimed" : "requested";
      if (r.status !== want)
        return fail(409, "INVALID_STATE", `a ${r.status} VAT relief claim can't be ${step}`);
      if (decide && mine)
        return fail(403, "SELF_APPROVAL", "the maker never decides their own claim");
      const comment = body.comment?.trim() || null;
      if ((step === "reject" || step === "refused") && !comment)
        return fail(422, "VALIDATION_FAILED", "Check the form", [
          { field: "comment", message: "is required" },
        ]);
      const now = new Date().toISOString();
      const c = mockCustomer(w.customer_id)!;
      const branch = { id: c.home_branch_id!, name: c.home_branch_name ?? "" };
      if (step === "approve") {
        state.reliefNumber += 1;
        const code = `VR-${today().slice(0, 4)}-${String(state.reliefNumber).padStart(5, "0")}`;
        const text = `VAT bad-debt relief on ${w.code}: ${w.customer_name}`;
        const posted = postMockEntry({
          date: today(),
          journal: "ADJ",
          branch,
          source: "vat_relief",
          sourceId: r.id,
          by: me,
          description: `${code}: ${text}`,
          lines: [
            { account_code: "2215", side: "debit", amount: r.amount, text },
            { account_code: "6100", side: "credit", amount: r.amount, text },
          ],
        });
        r.code = code;
        r.entry_id = posted.id;
        r.status = "claimed";
      }
      if (decide || step === "withdraw") {
        r.decided_by_name = me.display_name;
        r.decided_at = now;
        r.decision_comment = comment;
        if (step !== "approve") r.status = step === "reject" ? "rejected" : "withdrawn";
      }
      if (step === "refunded") {
        const text = `KRA refund of VAT bad-debt relief ${r.code}: ${w.customer_name}`;
        const posted = postMockEntry({
          date: body.date || today(),
          journal: "BANK",
          branch,
          source: "vat_relief_refund",
          sourceId: r.id,
          by: me,
          description: `${r.code}: ${text}`,
          lines: [
            { account_code: "1020", side: "debit", amount: r.amount, text },
            { account_code: "2215", side: "credit", amount: r.amount, text },
          ],
        });
        r.outcome_entry_id = posted.id;
        r.status = "refunded";
      }
      if (step === "refused") {
        r.outcome_entry_id = reverseMockEntry(r.entry_id!, body.date || today(), comment!).id;
        r.status = "refused";
      }
      if (step === "refunded" || step === "refused") {
        r.outcome_by_name = me.display_name;
        r.outcome_at = now;
        r.outcome_note = comment;
      }
      r.version += 1;
      return { status: 200, body: r };
    }),
  ),
  http.get(BASE, ({ request }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!reads(me) && !has(me, "finance.approve"))
      return reply(fail(403, "FORBIDDEN", "finance.read is required"));
    const q = new URL(request.url).searchParams;
    const items = state.items
      .filter((w) => !q.get("status") || w.status === q.get("status"))
      .filter((w) => !q.get("customer_id") || w.customer_id === q.get("customer_id"))
      .sort((a, b) => b.requested_at.localeCompare(a.requested_at))
      .map(dto);
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post(BASE, ({ request }) =>
    withKey(request, async () => {
      const me = who(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      if (!has(me, "finance.manage")) return fail(403, "FORBIDDEN", "finance.manage is required");
      const body = (await request.json()) as Schemas["CreateWriteOffRequest"];
      const c = mockCustomer(body.customer_id);
      if (!c) return fail(404, "NOT_FOUND", "customer not found");
      const errors: FieldErr[] = [];
      if (!body.reason?.trim()) errors.push({ field: "reason", message: "is required" });
      if (!body.lines?.length) errors.push({ field: "lines", message: "needs 1 to 100 invoices" });
      const open = openCustomerLines(c.id);
      const lines = (body.lines ?? []).map((l, i) => {
        const inv = open.find((x) => x.line.id === l.line_id);
        if (!inv)
          errors.push({
            field: `lines[${i}].line_id`,
            message: "is not an open invoice of the customer",
          });
        else if (!/^\d{1,12}(\.\d{1,2})?$/.test(l.amount) || cents(l.amount) <= 0n)
          errors.push({ field: `lines[${i}].amount`, message: "must be above 0.00" });
        else if (cents(l.amount) > cents(inv.line.balance_due ?? "0"))
          errors.push({ field: `lines[${i}].amount`, message: "is more than the balance due" });
        return {
          line_id: l.line_id,
          line_no: i + 1,
          document: inv ? mockDocument(inv.entry.id) : "",
          amount: money(cents(l.amount || "0")),
          balance_due: inv?.line.balance_due ?? null,
        };
      });
      if (errors.length) return fail(422, "VALIDATION_FAILED", "Check the form", errors);
      const w: Stored = {
        id: nextId(),
        code: null,
        customer_id: c.id,
        customer_code: c.code,
        customer_name: c.name,
        branch_id: c.home_branch_id ?? "",
        amount: money(lines.reduce((t, l) => t + cents(l.amount), 0n)),
        reason: body.reason.trim(),
        status: "requested",
        lines,
        evidence: [],
        relief: [],
        requested_by: me.user_id,
        requested_by_name: me.display_name,
        requested_at: new Date().toISOString(),
        decided_by: null,
        decided_by_name: null,
        decided_at: null,
        decision_comment: null,
        write_off_date: null,
        entry_id: null,
        reversal_entry_id: null,
        reversed_at: null,
        reversed_by: null,
        reverse_reason: null,
        version: 1,
        matches: [],
        files: new Map(),
      };
      state.items.push(w);
      return { status: 201, body: dto(w) };
    }),
  ),

  http.get(`${BASE}/:id`, ({ request, params }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!reads(me) && !has(me, "finance.approve"))
      return reply(fail(403, "FORBIDDEN", "finance.read is required"));
    const w = find(params.id);
    return w ? HttpResponse.json(dto(w)) : reply(fail(404, "NOT_FOUND", "write-off not found"));
  }),

  http.post(`${BASE}/:id/evidence`, async ({ request, params }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    if (!has(me, "finance.manage"))
      return reply(fail(403, "FORBIDDEN", "finance.manage is required"));
    const w = find(params.id);
    if (!w) return reply(fail(404, "NOT_FOUND", "write-off not found"));
    if (w.status !== "requested" && w.status !== "posted")
      return reply(
        fail(409, "INVALID_STATE", "evidence is added while the write-off waits or once posted"),
      );
    if (w.evidence.length >= 5) return reply(fail(409, "EVIDENCE_LIMIT", "at most 5 files"));
    const name = new URL(request.url).searchParams.get("file_name") ?? "evidence";
    const type = EXT[name.split(".").pop()?.toLowerCase() ?? ""];
    const bytes = new Uint8Array(await request.arrayBuffer());
    if (!type || bytes.length === 0 || bytes.length > 10 * 1024 * 1024)
      return reply(
        fail(422, "VALIDATION_FAILED", "Check the file", [
          { field: "file", message: "must be a PDF, JPEG or PNG of at most 10 MiB" },
        ]),
      );
    const f = evidence(name, type, me, new Date().toISOString(), bytes);
    w.evidence.push(f.dto);
    w.files.set(f.dto.id, f.bytes);
    return HttpResponse.json(dto(w), { status: 201 });
  }),

  http.get(`${BASE}/:id/evidence/:evidenceId`, ({ request, params }) => {
    const me = who(request);
    if (!me) return reply(fail(401, "UNAUTHENTICATED", "Sign in again."));
    const w = find(params.id);
    const ev = w?.evidence.find((e) => e.id === params.evidenceId);
    if (!w || !ev) return reply(fail(404, "NOT_FOUND", "evidence not found"));
    return new HttpResponse(w.files.get(ev.id) ?? PDF, {
      headers: {
        "Content-Type": ev.content_type,
        "Content-Disposition": `attachment; filename="${ev.file_name}"`,
      },
    });
  }),

  http.post(`${BASE}/:id/:step`, ({ request, params }) =>
    withKey(request, async () => {
      const me = who(request);
      if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
      const step = String(params.step);
      const decide = step === "approve" || step === "reject";
      const perm = decide ? "finance.approve" : "finance.manage";
      if (!["approve", "reject", "withdraw", "reverse"].includes(step))
        return fail(404, "NOT_FOUND", "no such step");
      if (!has(me, perm)) return fail(403, "FORBIDDEN", `${perm} is required`);
      const w = find(params.id);
      if (!w) return fail(404, "NOT_FOUND", "write-off not found");
      const body = (await request.json()) as Schemas["WriteOffStepRequest"];
      if (body.expected_version !== w.version)
        return fail(409, "VERSION_CONFLICT", "the write-off changed since you read it");
      const want = step === "reverse" ? "posted" : "requested";
      if (w.status !== want)
        return fail(409, "INVALID_STATE", `a ${w.status} write-off can't be ${step}ed`);
      if (decide && w.requested_by === me.user_id)
        return fail(403, "SELF_APPROVAL", "the maker never decides their own write-off");
      if (step === "reverse" && w.relief.some((r) => LIVE.includes(r.status)))
        return fail(409, "VAT_RELIEF_LIVE", "the write-off has a live VAT relief claim");
      const comment = body.comment?.trim() || null;
      if ((step === "reject" || step === "reverse") && !comment)
        return fail(422, "VALIDATION_FAILED", "Check the form", [
          { field: "comment", message: `is required to ${step}` },
        ]);
      const now = new Date().toISOString();
      if (step === "approve") {
        const open = openCustomerLines(w.customer_id);
        for (const [i, l] of w.lines.entries()) {
          const inv = open.find((x) => x.line.id === l.line_id);
          if (!inv || cents(l.amount) > cents(inv.line.balance_due ?? "0"))
            return fail(422, "VALIDATION_FAILED", "Check the amounts", [
              { field: `lines[${i}].amount`, message: "is more than the balance due" },
            ]);
        }
        const c = mockCustomer(w.customer_id)!;
        state.number += 1;
        const date = body.date ?? today();
        const posted = postMockEntry({
          date,
          journal: "ADJ",
          branch: { id: c.home_branch_id!, name: c.home_branch_name ?? "" },
          source: "write_off",
          sourceId: w.id,
          by: me,
          description: `Write-off WO-2026-${String(state.number).padStart(5, "0")}`,
          lines: [
            { account_code: "6100", side: "debit", amount: w.amount, text: w.reason },
            ...w.lines.map((l) => ({
              account_code: "1100",
              side: "credit" as const,
              amount: l.amount,
              customer: { id: c.id, name: c.name },
              text: `Written off ${l.document}`,
            })),
          ],
        });
        const entry = mockEntry(posted.id)!;
        w.matches = w.lines.map((l, i) =>
          matchMockLines(l.line_id, entry.lines[i + 1]!.id, l.amount),
        );
        w.code = `WO-2026-${String(state.number).padStart(5, "0")}`;
        w.entry_id = posted.id;
        w.write_off_date = date;
        w.status = "posted";
      }
      if (decide) {
        w.decided_by = me.user_id;
        w.decided_by_name = me.display_name;
        w.decided_at = now;
        w.decision_comment = comment;
        if (step === "reject") w.status = "rejected";
      }
      if (step === "withdraw") w.status = "withdrawn";
      if (step === "reverse") {
        for (const m of w.matches) unmatchMock(m, comment!);
        const back = reverseMockEntry(w.entry_id!, today(), comment!);
        w.reversal_entry_id = back.id;
        w.reversed_at = now;
        w.reversed_by = me.user_id;
        w.reverse_reason = comment;
        w.status = "reversed";
      }
      w.version += 1;
      return { status: 200, body: dto(w) };
    }),
  ),
];

resetFinanceWriteOffs();
