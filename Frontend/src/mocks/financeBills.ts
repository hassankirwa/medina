//! Mock supplier bills (plan `finance` phase 4.2; designs P1, P2). Like the API: reading needs
//! finance.read, .manage or .approve; entering, editing, submitting, posting and cancelling need
//! finance.manage; approving and sending back need finance.approve and are never done by the
//! bill's maker, and whoever approved a bill doesn't post it. Each line is matched to its receipt
//! on quantity and price; a difference needs a decision; an accepted one needs approval. Money is
//! whole cents in bigint, never a float. Seeded: a posted bill, a draft with a price difference
//! and an accepted short delivery awaiting approval, all for Synthetic Supplies Ltd; its posted
//! receipt GRN from the procurement mock is still to bill. Every name and amount is made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { ACCOUNTS, SEEDED_BILL_ENTRY, postMockEntry, type PostedLine } from "./finance";
import { effectiveTax } from "./financeSettings";
import { branches, personas } from "./personas";
import { mockBillingSource } from "./procurement";
import type { TaskSource } from "./taskSource";

type Bill = Schemas["BillDto"];
type Line = Schemas["BillLineDto"];
type Status = Schemas["BillStatusDto"];
type Decision = Schemas["LineDecisionDto"];
type Tax = Schemas["TaxSettingsValueDto"];
type FieldErr = { field: string; message: string };

interface State {
  bills: Bill[];
  keys: Map<string, { status: number; body: unknown }>;
  seq: number;
  number: number;
}

let state: State;

const meOf = (id: string) => personas.find((p) => p.id === id)!.me as Me;
const DECISIONS: Decision[] = ["accept", "pay_received", "hold", "dispute"];

// ---- money: bigint at a fixed scale, rounded half away from zero like the API ----

/** `"262.5"` at scale 4 → 2625000n; null when it isn't a plain non-negative decimal. */
function scaled(v: string, scale: number): bigint | null {
  const m = /^(\d{1,14})(?:\.(\d+))?$/.exec(v.trim());
  if (!m || (m[2] ?? "").length > scale) return null;
  return BigInt(m[1]!) * 10n ** BigInt(scale) + BigInt((m[2] ?? "").padEnd(scale, "0") || "0");
}

function roundDiv(n: bigint, d: bigint): bigint {
  const q = n / d;
  const r = n % d;
  return r * 2n >= d ? q + 1n : q;
}

const text = (c: bigint) => `${c / 100n}.${String(c % 100n).padStart(2, "0")}`;
const cents = (v: string) => scaled(v, 2) ?? 0n;
/** Quantity × price (scale 4) in cents. */
const times = (qty: number, price: string) =>
  roundDiv(BigInt(qty) * (scaled(price, 4) ?? 0n), 100n);
const samePrice = (a: string, b: string) => scaled(a, 4) === scaled(b, 4);

/** A price the way the API returns it: at least two decimals, no trailing zeros past them. */
function priceText(v: string): string {
  const s = scaled(v, 4)!;
  const whole = s / 10000n;
  const frac = String(s % 10000n)
    .padStart(4, "0")
    .replace(/0{1,2}$/, "");
  return `${whole}.${frac.length < 2 ? frac.padEnd(2, "0") : frac}`;
}

// ---- the match and the amounts ----

const quantityDiffers = (l: Line) => l.quantity !== l.received_quantity;
const priceDiffers = (l: Line) =>
  l.receipt_price != null && !samePrice(l.unit_price, l.receipt_price);
const isException = (l: Line) => quantityDiffers(l) || priceDiffers(l);

function paid(l: Line): [number, string] {
  return isException(l) && l.decision === "pay_received"
    ? [l.received_quantity, l.receipt_price ?? l.unit_price]
    : [l.quantity, l.unit_price];
}

function matchStatus(lines: Line[]): Bill["match_status"] {
  const ex = lines.filter(isException);
  const has = (d: Decision) => ex.some((l) => l.decision === d);
  if (has("dispute")) return "disputed";
  if (has("hold")) return "held";
  if (ex.some((l) => !l.decision)) return "undecided";
  return ex.length ? "resolved" : "matched";
}

/** The rate in hundredths of a percent on `date`; null for exempt; an error text otherwise. */
function rateOf(tax: Tax, code: string, date: string): bigint | null | string {
  const c = tax.codes.find((x) => x.code === code);
  if (!c) return "is not one of the approved tax codes";
  if (c.kind === "withholding_vat") return "is withholding VAT, which bills don't use";
  if (c.kind === "vat_exempt") return null;
  const r = c.rates
    .filter((x) => x.valid_from <= date)
    .sort((a, b) => b.valid_from.localeCompare(a.valid_from))[0];
  return r ? (scaled(r.rate, 2) ?? 0n) : `has no rate on ${date}`;
}

interface Amounts {
  amount: bigint;
  goods: bigint;
  tax: bigint;
}

function amounts(l: Line, tax: Tax, date: string): Amounts | string {
  const [qty, price] = paid(l);
  const amount = times(qty, price);
  const goods = times(qty, l.receipt_price ?? price);
  const rate = rateOf(tax, l.tax_code, date);
  if (typeof rate === "string") return rate;
  return { amount, goods, tax: rate == null ? 0n : roundDiv(amount * rate, 10000n) };
}

const accountName = (code: string) => ACCOUNTS.find((a) => a.code === code)?.name ?? code;

/** The entry posting the bill: goods, the price variance, VAT input per code, the payable. */
function entryLines(b: Bill, tax: Tax): PostedLine[] | string {
  let goods = 0n;
  let total = 0n;
  const vat = new Map<string, bigint>();
  for (const l of b.lines) {
    const a = amounts(l, tax, b.bill_date);
    if (typeof a === "string") return a;
    goods += a.goods;
    total += a.amount + a.tax;
    if (a.tax > 0n) vat.set(l.tax_code, (vat.get(l.tax_code) ?? 0n) + a.tax);
  }
  const variance = total - goods - [...vat.values()].reduce((t, v) => t + v, 0n);
  const lines: PostedLine[] = [];
  if (goods > 0n) lines.push({ account_code: "5000", side: "debit", amount: text(goods) });
  if (variance !== 0n)
    lines.push({
      account_code: "5100",
      side: variance > 0n ? "debit" : "credit",
      amount: text(variance > 0n ? variance : -variance),
    });
  for (const [code, v] of vat) {
    const input = tax.codes.find((c) => c.code === code)?.input_account_code;
    if (!input) return `tax code ${code} has no VAT input account`;
    lines.push({ account_code: input, side: "debit", amount: text(v), tax_code: code });
  }
  lines.push({
    account_code: "2100",
    side: "credit",
    amount: text(total),
    supplier: { id: b.supplier_id, name: b.supplier_name },
    due: b.due_date,
    text: `Invoice ${b.supplier_invoice}`,
  });
  return lines;
}

/** Recomputes everything the API derives: the flags, amounts, totals, match and preview. */
function work(b: Bill): Bill {
  const tax = effectiveTax();
  let goods = 0n;
  let vat = 0n;
  for (const l of b.lines) {
    l.quantity_differs = quantityDiffers(l);
    l.price_differs = priceDiffers(l);
    const a = tax ? amounts(l, tax, b.bill_date) : null;
    const amount = a && typeof a !== "string" ? a : null;
    l.amount = text(amount?.amount ?? 0n);
    goods += amount?.amount ?? 0n;
    vat += amount?.tax ?? 0n;
  }
  b.match_status = matchStatus(b.lines);
  b.exception_count = b.lines.filter(isException).length;
  b.needs_approval = b.lines.some((l) => isException(l) && l.decision === "accept");
  if (b.status !== "posted") {
    b.goods_total = text(goods);
    b.tax_total = text(vat);
    b.total = text(goods + vat);
  }
  const preview =
    b.status === "posted" || b.status === "cancelled" || !tax ? null : entryLines(b, tax);
  b.preview =
    preview && typeof preview !== "string"
      ? preview.map((l) => ({
          account_code: l.account_code,
          account_name: accountName(l.account_code),
          side: l.side,
          amount: l.amount,
          tax_code: l.tax_code ?? null,
        }))
      : null;
  b.balance_due = b.status === "posted" ? (b.balance_due ?? b.total) : null;
  return b;
}

// ---- seed ----

function nextId(): string {
  state.seq += 1;
  return `00000000-0000-4000-8000-0000000b${state.seq.toString(16).padStart(4, "0")}`;
}

const ago = (days: number) => new Date(Date.now() - days * 86_400_000).toISOString();
const dateIn = (days: number) => ago(-days).slice(0, 10);

interface SeedLine {
  sku: string;
  unit: string;
  ordered: number;
  received: number;
  bonus?: number;
  price: string;
  quantity: number;
  billed: string;
  decision?: Decision;
  note?: string;
}

function seedBill(p: {
  status: Status;
  invoice: string;
  date: string;
  due: string;
  order: number;
  receipt: number;
  lines: SeedLine[];
  maker: Me;
  tax?: string;
  /** Posted already as this entry, of this supplier. */
  entry?: typeof SEEDED_BILL_ENTRY;
}): Bill {
  const { suppliers } = mockBillingSource();
  const sup = p.entry?.supplier ?? suppliers[0]!;
  const orderId = nextId();
  const receiptId = nextId();
  const at = `${p.date}T09:00:00Z`;
  const b: Bill = {
    id: nextId(),
    code: null,
    // A bill posted already is worked out as a draft first: posted bills keep their totals.
    status: p.entry ? "draft" : p.status,
    supplier_id: sup.id,
    supplier_code: sup.code,
    supplier_name: sup.name,
    supplier_invoice: p.invoice,
    branch_id: branches.main.id,
    branch_name: branches.main.name,
    bill_date: p.date,
    due_date: p.due,
    notes: null,
    match_status: "matched",
    exception_count: 0,
    needs_approval: false,
    goods_total: "0.00",
    tax_total: "0.00",
    total: "0.00",
    lines: p.lines.map((l, i) => ({
      line_no: i + 1,
      goods_receipt_id: receiptId,
      receipt_number: p.receipt,
      receipt_line_no: i + 1,
      purchase_order_id: orderId,
      order_number: p.order,
      order_line_no: i + 1,
      sku_id: nextId(),
      sku_name: l.sku,
      unit_code: l.unit,
      ordered_quantity: l.ordered,
      received_quantity: l.received,
      bonus_quantity: l.bonus ?? 0,
      order_price: l.price,
      receipt_price: l.price,
      quantity: l.quantity,
      unit_price: l.billed,
      tax_code: p.tax ?? "S16",
      decision: l.decision ?? null,
      decision_note: l.note ?? null,
      quantity_differs: false,
      price_differs: false,
      amount: "0.00",
    })),
    created_by: p.maker.user_id,
    created_by_name: p.maker.display_name,
    created_at: at,
    updated_by: p.maker.user_id,
    updated_by_name: p.maker.display_name,
    updated_at: at,
    version: 1,
  };
  if (p.status !== "draft") {
    Object.assign(b, {
      submitted_by: p.maker.user_id,
      submitted_by_name: p.maker.display_name,
      submitted_at: `${p.date}T09:30:00Z`,
      version: 2,
    });
  }
  work(b);
  if (p.entry) {
    state.number += 1;
    Object.assign(b, {
      status: "posted",
      code: `BILL-2026-${String(state.number).padStart(5, "0")}`,
      entry_id: p.entry.id,
      entry_code: p.entry.code,
      posted_by_name: p.maker.display_name,
      posted_at: `${p.date}T12:10:00Z`,
      balance_due: null,
      version: 2,
    });
    work(b);
  }
  return b;
}

export function resetFinanceBills(): void {
  state = { bills: [], keys: new Map(), seq: 0, number: 0 };
  const finance = meOf("finance");
  state.bills.push(
    seedBill({
      status: "posted",
      invoice: "CP-77120",
      date: SEEDED_BILL_ENTRY.date,
      due: SEEDED_BILL_ENTRY.due,
      order: 28,
      receipt: SEEDED_BILL_ENTRY.receipt,
      maker: finance,
      tax: "EX",
      entry: SEEDED_BILL_ENTRY,
      lines: [
        {
          sku: "Examination gloves, large (synthetic)",
          unit: "box",
          ordered: 70,
          received: 70,
          bonus: 5,
          price: "1260.00",
          quantity: 70,
          billed: "1260.00",
        },
      ],
    }),
    seedBill({
      status: "awaiting_approval",
      invoice: "SS-INV-1197",
      date: ago(4).slice(0, 10),
      due: dateIn(26),
      order: 33,
      receipt: 29,
      maker: finance,
      lines: [
        {
          sku: "ORS sachets, orange (synthetic)",
          unit: "carton",
          ordered: 12,
          received: 10,
          price: "1500.00",
          quantity: 12,
          billed: "1500.00",
          decision: "accept",
          note: "Two cartons follow on the next delivery; supplier confirmed by phone.",
        },
      ],
    }),
    postSeeded(
      seedBill({
        status: "draft",
        invoice: "SS-INV-1188",
        date: ago(40).slice(0, 10),
        due: ago(10).slice(0, 10),
        order: 31,
        receipt: 27,
        maker: finance,
        lines: [
          {
            sku: "Paracetamol 500 mg tablets (synthetic)",
            unit: "box",
            ordered: 40,
            received: 40,
            price: "450.00",
            quantity: 40,
            billed: "450.00",
          },
        ],
      }),
      finance,
    ),
    seedBill({
      status: "draft",
      invoice: "SS-INV-1203",
      date: ago(1).slice(0, 10),
      due: dateIn(29),
      order: 34,
      receipt: 30,
      maker: finance,
      lines: [
        {
          sku: "Cetirizine 10 mg tablets (synthetic)",
          unit: "box",
          ordered: 20,
          received: 20,
          price: "350.00",
          quantity: 20,
          billed: "365.00",
        },
        {
          sku: "Surgical gloves, medium (synthetic)",
          unit: "box",
          ordered: 15,
          received: 15,
          price: "620.00",
          quantity: 15,
          billed: "620.00",
        },
      ],
    }),
  );
}
/** Posts a seeded bill as finance did: its Purchases entry, numbered after the earlier ones. */
function postSeeded(b: Bill, by: Me): Bill {
  const tax = effectiveTax();
  const lines = tax ? entryLines(b, tax) : null;
  if (!lines || typeof lines === "string") return b;
  state.number += 1;
  const e = postMockEntry({
    date: b.bill_date,
    journal: "PUR",
    branch: { id: b.branch_id, name: b.branch_name },
    source: "supplier_bill",
    sourceId: b.id,
    by,
    lines,
  });
  Object.assign(b, {
    status: "posted",
    code: `BILL-${b.bill_date.slice(0, 4)}-${String(state.number).padStart(5, "0")}`,
    entry_id: e.id,
    entry_code: e.code,
    posted_by_name: by.display_name,
    posted_at: `${b.bill_date}T12:10:00Z`,
    balance_due: b.total,
    version: b.version + 1,
  });
  return b;
}

resetFinanceBills();

/** Posted bills still owed, oldest due first: what the payment runs mock can pay. */
export function owedMockBills(): Bill[] {
  return state.bills
    .filter((b) => b.status === "posted" && cents(b.balance_due ?? "0") > 0n)
    .sort((a, b) => a.due_date.localeCompare(b.due_date) || a.id.localeCompare(b.id));
}

/** Lowers a posted bill's balance by a payment matched to it. */
export function settleMockBill(id: string, paid: string): void {
  const b = state.bills.find((x) => x.id === id);
  if (b?.balance_due != null) b.balance_due = text(cents(b.balance_due) - cents(paid));
}

/** My Tasks: bills sent to the director, as the API lists them (organization-wide). */
export function billTaskSources(): TaskSource[] {
  return state.bills
    .filter((b) => !!b.submitted_at)
    .map((b) => ({
      task: {
        type: "supplier_bill" as const,
        document_id: b.id,
        number: null,
        title: `${b.supplier_name}, invoice ${b.supplier_invoice}`,
        collection: null,
        agreement_id: null,
        agreement_new: false,
        line_no: null,
        requested_by: b.submitted_by_name ?? null,
        requested_at: b.submitted_at!,
        branch: { id: b.branch_id, name: b.branch_name },
        stake: [
          { kind: "total" as const, amount: b.total },
          { kind: "party" as const, name: b.supplier_name },
          { kind: "lines" as const, count: b.exception_count },
        ],
      },
      waiting: b.status === "awaiting_approval",
      makers: [b.created_by, b.updated_by, b.submitted_by].filter((x): x is string => !!x),
      permission: "finance.approve",
      checkedAt: null,
      decidedBy: b.approved_by ?? null,
      decision: b.approved_by ? ("approved" as const) : null,
      decidedAt: b.approved_at ?? null,
    }));
}

// ---- HTTP ----

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const has = (me: Me, perm: string) => me.organization_permissions.includes(perm);
const reads = (me: Me) =>
  has(me, "finance.read") || has(me, "finance.manage") || has(me, "finance.approve");

function problem(status: number, code: string, message: string, fields: FieldErr[] = []) {
  return { status, body: { code, message, request_id: "mock-finance-bills", details: { fields } } };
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

const ok = (b: Bill) => ({ status: 200, body: structuredClone(b) });
const isMaker = (b: Bill, user: string) =>
  b.created_by === user || b.updated_by === user || b.submitted_by === user;
const live = (b: Bill) => b.status !== "cancelled";
const DATE = /^\d{4}-\d{2}-\d{2}$/;

function summary(b: Bill): Schemas["BillSummaryDto"] {
  return {
    id: b.id,
    code: b.code,
    status: b.status,
    supplier_id: b.supplier_id,
    supplier_name: b.supplier_name,
    supplier_invoice: b.supplier_invoice,
    branch_name: b.branch_name,
    bill_date: b.bill_date,
    due_date: b.due_date,
    total: b.total,
    balance_due: b.balance_due,
    match_status: b.match_status,
    exception_count: b.exception_count,
    receipt_numbers: [...new Set(b.lines.map((l) => l.receipt_number))],
    order_numbers: [...new Set(b.lines.map((l) => l.order_number))],
  };
}

/** Receipt lines already on a bill that isn't cancelled. */
function billedLines(): Set<string> {
  return new Set(
    state.bills
      .filter(live)
      .flatMap((b) => b.lines.map((l) => `${l.goods_receipt_id}:${l.receipt_line_no}`)),
  );
}

function unbilled(supplierId: string): Schemas["UnbilledReceiptDto"][] {
  const billed = billedLines();
  return mockBillingSource()
    .receipts.filter(({ receipt }) => receipt.supplier_id === supplierId)
    .map(({ receipt: r, order: o }) => ({
      goods_receipt_id: r.id,
      receipt_number: r.number,
      purchase_order_id: o.id,
      order_number: o.number,
      branch_id: r.branch_id,
      branch_name: Object.values(branches).find((x) => x.id === r.branch_id)?.name ?? "",
      received_on: r.received_on,
      supplier_document: r.supplier_document,
      lines: r.lines
        .filter((l) => !billed.has(`${r.id}:${l.line_no}`))
        .map((l) => {
          const ol = o.lines.find((x) => x.line_no === l.order_line_no)!;
          return {
            receipt_line_no: l.line_no,
            order_line_no: l.order_line_no,
            sku_id: l.sku_id,
            sku_name: l.sku_label,
            unit_code: l.unit_code,
            ordered_quantity: ol.quantity,
            received_quantity: l.quantity,
            bonus_quantity: l.bonus_quantity,
            order_price: ol.unit_price ?? null,
            receipt_price: ol.unit_price ?? null,
          };
        }),
    }))
    .filter((r) => r.lines.length > 0);
}

function headerErrors(
  body: { supplier_invoice?: string | null; bill_date?: string | null; due_date?: string | null },
  e: FieldErr[],
) {
  if (body.supplier_invoice != null && !body.supplier_invoice.trim())
    e.push({ field: "supplier_invoice", message: "is required" });
  if (body.bill_date != null && !DATE.test(body.bill_date))
    e.push({ field: "bill_date", message: "must be a date" });
  if (body.due_date && !DATE.test(body.due_date))
    e.push({ field: "due_date", message: "must be a date" });
  if (body.bill_date && body.due_date && body.due_date < body.bill_date)
    e.push({ field: "due_date", message: "cannot be before the bill date" });
}

const duplicateInvoice = (supplierId: string, invoice: string, except?: string) =>
  state.bills.some(
    (b) =>
      live(b) &&
      b.id !== except &&
      b.supplier_id === supplierId &&
      b.supplier_invoice.trim().toUpperCase() === invoice.trim().toUpperCase(),
  );

function addDays(date: string, days: number): string {
  const d = new Date(`${date}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + days);
  return d.toISOString().slice(0, 10);
}

function create(me: Me, body: Schemas["CreateBillRequest"]) {
  const tax = effectiveTax();
  if (!tax) return problem(409, "TAX_SETTINGS_NOT_APPROVED", "no tax settings are approved yet");
  const e: FieldErr[] = [];
  const source = mockBillingSource();
  const sup = source.suppliers.find((s) => s.id === body.supplier_id);
  if (!sup) e.push({ field: "supplier_id", message: "is not one of your suppliers" });
  headerErrors(body, e);
  if (!body.receipt_ids?.length || body.receipt_ids.length > 50)
    e.push({ field: "receipt_ids", message: "name 1 to 50 posted receipts" });
  const rate = rateOf(tax, body.tax_code?.trim() ?? "", body.bill_date ?? "");
  if (typeof rate === "string") e.push({ field: "tax_code", message: rate });
  if (e.length) return problem(422, "VALIDATION_FAILED", "the bill has errors", e);
  const open = unbilled(sup!.id).filter((r) => body.receipt_ids.includes(r.goods_receipt_id));
  if (open.length !== new Set(body.receipt_ids).size)
    return problem(409, "BILLED_ALREADY", "a receipt is billed already or isn't posted");
  if (new Set(open.map((r) => r.branch_id)).size > 1)
    return problem(422, "VALIDATION_FAILED", "the bill has errors", [
      { field: "receipt_ids", message: "every receipt on a bill is from one site" },
    ]);
  if (duplicateInvoice(sup!.id, body.supplier_invoice))
    return problem(409, "DUPLICATE_SUPPLIER_INVOICE", "this supplier invoice is on a bill already");
  const now = new Date().toISOString();
  const b: Bill = {
    id: nextId(),
    code: null,
    status: "draft",
    supplier_id: sup!.id,
    supplier_code: sup!.code,
    supplier_name: sup!.name,
    supplier_invoice: body.supplier_invoice.trim(),
    branch_id: open[0]!.branch_id,
    branch_name: open[0]!.branch_name,
    bill_date: body.bill_date,
    due_date: body.due_date || addDays(body.bill_date, sup!.payment_terms_days ?? 0),
    notes: body.notes?.trim() || null,
    match_status: "matched",
    exception_count: 0,
    needs_approval: false,
    goods_total: "0.00",
    tax_total: "0.00",
    total: "0.00",
    lines: open.flatMap((r) =>
      r.lines.map((l) => ({
        ...l,
        line_no: 0,
        goods_receipt_id: r.goods_receipt_id,
        receipt_number: r.receipt_number,
        purchase_order_id: r.purchase_order_id,
        order_number: r.order_number,
        quantity: l.received_quantity,
        unit_price: priceText(l.receipt_price ?? "0"),
        tax_code: body.tax_code.trim(),
        decision: null,
        decision_note: null,
        quantity_differs: false,
        price_differs: false,
        amount: "0.00",
      })),
    ),
    created_by: me.user_id,
    created_by_name: me.display_name,
    created_at: now,
    updated_by: me.user_id,
    updated_by_name: me.display_name,
    updated_at: now,
    version: 1,
  };
  b.lines.forEach((l, i) => (l.line_no = i + 1));
  state.bills.push(work(b));
  return { status: 201, body: structuredClone(b) };
}

function update(me: Me, b: Bill, body: Schemas["UpdateBillRequest"]) {
  if (b.status !== "draft") return problem(409, "INVALID_STATE", "only a draft bill is edited");
  const e: FieldErr[] = [];
  headerErrors(
    { ...body, bill_date: body.bill_date ?? b.bill_date, due_date: body.due_date ?? b.due_date },
    e,
  );
  const tax = effectiveTax();
  const next = structuredClone(b);
  (body.lines ?? []).forEach((x, i) => {
    const at = (f: string) => `lines[${i}].${f}`;
    const l = next.lines.find((y) => y.line_no === x.line_no);
    if (!l) return e.push({ field: at("line_no"), message: "is not a line of this bill" });
    if (!Number.isInteger(x.quantity) || x.quantity < 0)
      e.push({ field: at("quantity"), message: "must be 0 or more" });
    const price = scaled(x.unit_price, 4);
    if (price == null)
      e.push({ field: at("unit_price"), message: "must be a price with at most 4 decimals" });
    if (x.decision && !DECISIONS.includes(x.decision))
      e.push({ field: at("decision"), message: "must be accept, pay_received, hold or dispute" });
    if (tax) {
      const r = rateOf(tax, x.tax_code.trim(), next.bill_date);
      if (typeof r === "string") e.push({ field: at("tax_code"), message: r });
    }
    Object.assign(l, {
      quantity: x.quantity,
      unit_price: price == null ? l.unit_price : priceText(x.unit_price),
      tax_code: x.tax_code.trim(),
      decision: x.decision ?? null,
      decision_note: x.decision_note?.trim() || null,
    });
  });
  next.lines.forEach((l) => {
    if (!isException(l)) {
      l.decision = null;
      l.decision_note = null;
    } else if ((l.decision === "hold" || l.decision === "dispute") && !l.decision_note) {
      const i = (body.lines ?? []).findIndex((x) => x.line_no === l.line_no);
      e.push({
        field: `lines[${Math.max(i, 0)}].decision_note`,
        message: "say why the line is held or disputed",
      });
    }
  });
  if (body.supplier_invoice && duplicateInvoice(b.supplier_id, body.supplier_invoice, b.id))
    return problem(409, "DUPLICATE_SUPPLIER_INVOICE", "this supplier invoice is on a bill already");
  if (e.length) return problem(422, "VALIDATION_FAILED", "the bill has errors", e);
  if (body.supplier_invoice) next.supplier_invoice = body.supplier_invoice.trim();
  if (body.bill_date) next.bill_date = body.bill_date;
  if (body.due_date) next.due_date = body.due_date;
  if (body.notes !== undefined) next.notes = body.notes?.trim() || null;
  Object.assign(b, next, {
    updated_by: me.user_id,
    updated_by_name: me.display_name,
    updated_at: new Date().toISOString(),
    version: b.version + 1,
  });
  return ok(work(b));
}

/** The API's `ready`: every difference decided, none held or disputed. */
function notReady(b: Bill) {
  if (b.match_status === "undecided")
    return problem(409, "BILL_EXCEPTIONS", "decide every line that differs from its receipt");
  if (b.match_status === "held" || b.match_status === "disputed")
    return problem(409, "BILL_ON_HOLD", "a line is held or disputed");
  return null;
}

function step(me: Me, b: Bill, s: string, comment: string) {
  const now = new Date().toISOString();
  const bump = (extra: Partial<Bill>) => {
    Object.assign(b, extra, { version: b.version + 1 });
    return ok(work(b));
  };
  const invalid = () =>
    problem(409, "INVALID_STATE", `a ${b.status.replace("_", " ")} bill can't be ${s}ed`);
  switch (s) {
    case "submit": {
      if (!has(me, "finance.manage")) return problem(403, "FORBIDDEN", "needs finance.manage");
      if (b.status !== "draft") return invalid();
      const nr = notReady(b);
      if (nr) return nr;
      if (!b.needs_approval)
        return problem(409, "NO_APPROVAL_NEEDED", "nothing on this bill needs approval: post it");
      return bump({
        status: "awaiting_approval",
        submitted_by: me.user_id,
        submitted_by_name: me.display_name,
        submitted_at: now,
      });
    }
    case "approve":
    case "reject": {
      if (!has(me, "finance.approve")) return problem(403, "FORBIDDEN", "needs finance.approve");
      if (b.status !== "awaiting_approval") return invalid();
      if (isMaker(b, me.user_id))
        return problem(403, "SELF_APPROVAL", "you made this bill: someone else decides it");
      if (s === "reject" && !comment)
        return problem(422, "VALIDATION_FAILED", "say why", [
          { field: "comment", message: "say why the bill goes back" },
        ]);
      return s === "approve"
        ? bump({
            status: "approved",
            approved_by: me.user_id,
            approved_by_name: me.display_name,
            approved_at: now,
            decision_comment: comment || null,
          })
        : bump({
            status: "draft",
            submitted_by: null,
            submitted_by_name: null,
            submitted_at: null,
            decision_comment: comment,
          });
    }
    case "cancel": {
      if (!has(me, "finance.manage")) return problem(403, "FORBIDDEN", "needs finance.manage");
      if (b.status === "posted" || b.status === "cancelled") return invalid();
      if (!comment)
        return problem(422, "VALIDATION_FAILED", "say why", [
          { field: "comment", message: "say why the bill is cancelled" },
        ]);
      return bump({
        status: "cancelled",
        cancel_reason: comment,
        cancelled_by_name: me.display_name,
        cancelled_at: now,
      });
    }
    case "post": {
      if (!has(me, "finance.manage")) return problem(403, "FORBIDDEN", "needs finance.manage");
      if (b.status === "draft" && b.needs_approval)
        return problem(409, "BILL_NEEDS_APPROVAL", "an accepted difference needs approval");
      if (b.status !== "draft" && b.status !== "approved") return invalid();
      const nr = notReady(b);
      if (nr) return nr;
      if (b.approved_by === me.user_id)
        return problem(403, "SELF_APPROVAL", "you approved this bill: someone else posts it");
      if (b.lines.some((l) => l.quantity > 0 && cents(l.amount) === 0n))
        return problem(409, "BILL_LINE_UNPRICED", "a line has no price");
      const tax = effectiveTax();
      const lines = tax ? entryLines(b, tax) : "no tax settings are approved yet";
      if (typeof lines === "string") return problem(409, "BILL_ACCOUNTS", lines);
      if (cents(b.total) === 0n) return problem(409, "BILL_ZERO", "the bill's total is zero");
      state.number += 1;
      const e = postMockEntry({
        date: b.bill_date,
        journal: "PUR",
        branch: { id: b.branch_id, name: b.branch_name },
        source: "supplier_bill",
        sourceId: b.id,
        by: me,
        lines,
      });
      return bump({
        status: "posted",
        code: `BILL-${b.bill_date.slice(0, 4)}-${String(state.number).padStart(5, "0")}`,
        entry_id: e.id,
        entry_code: e.code,
        posted_by_name: me.display_name,
        posted_at: now,
        balance_due: b.total,
      });
    }
    default:
      return problem(404, "NOT_FOUND", "no such step");
  }
}

export const financeBillsHandlers = [
  http.get("*/api/v1/finance/bills/unbilled-receipts", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "needs finance.manage");
    const supplier = new URL(request.url).searchParams.get("supplier_id") ?? "";
    return HttpResponse.json(unbilled(supplier));
  }),

  http.get("*/api/v1/finance/bills", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!reads(me)) return err(403, "FORBIDDEN", "needs finance.read");
    const q = new URL(request.url).searchParams;
    const search = q.get("q")?.trim().toLowerCase();
    const items = state.bills
      .filter((b) => !q.get("supplier_id") || b.supplier_id === q.get("supplier_id"))
      .filter((b) => !q.get("status") || b.status === q.get("status"))
      .filter(
        (b) =>
          !q.get("due_by") ||
          (b.status === "posted" &&
            cents(b.balance_due ?? "0") > 0n &&
            b.due_date <= q.get("due_by")!),
      )
      .filter(
        (b) =>
          q.get("exceptions") !== "true" ||
          ["undecided", "held", "disputed"].includes(b.match_status),
      )
      .filter(
        (b) =>
          !search ||
          [b.code ?? "", b.supplier_invoice, b.supplier_name].some((t) =>
            t.toLowerCase().includes(search),
          ),
      )
      .sort((a, b) => b.created_at.localeCompare(a.created_at))
      .map(summary);
    return HttpResponse.json({ items, next_cursor: null });
  }),

  http.post("*/api/v1/finance/bills", async ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "needs finance.manage");
    const body = (await request.json()) as Schemas["CreateBillRequest"];
    return idempotent(request.headers.get("Idempotency-Key"), () => create(me, body));
  }),

  http.get("*/api/v1/finance/bills/:id", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!reads(me)) return err(403, "FORBIDDEN", "needs finance.read");
    const b = state.bills.find((x) => x.id === params.id);
    return b ? HttpResponse.json(work(b)) : err(404, "NOT_FOUND", "supplier bill not found");
  }),

  http.patch("*/api/v1/finance/bills/:id", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!has(me, "finance.manage")) return err(403, "FORBIDDEN", "needs finance.manage");
    const b = state.bills.find((x) => x.id === params.id);
    if (!b) return err(404, "NOT_FOUND", "supplier bill not found");
    const body = (await request.json()) as Schemas["UpdateBillRequest"];
    if (body.expected_version !== b.version)
      return err(409, "VERSION_CONFLICT", "the bill changed since you read it");
    const res = update(me, b, body);
    return HttpResponse.json(res.body as object, { status: res.status });
  }),

  http.post("*/api/v1/finance/bills/:id/:step", async ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "sign in");
    if (!reads(me)) return err(403, "FORBIDDEN", "needs finance.read");
    const b = state.bills.find((x) => x.id === params.id);
    if (!b) return err(404, "NOT_FOUND", "supplier bill not found");
    const body = (await request.json()) as Schemas["BillStepRequest"];
    return idempotent(request.headers.get("Idempotency-Key"), () => {
      if (body.expected_version !== b.version)
        return problem(409, "VERSION_CONFLICT", "the bill changed since you read it");
      return step(me, b, String(params.step), body.comment?.trim() ?? "");
    });
  }),
];
