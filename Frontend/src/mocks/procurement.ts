//! Mock suppliers, purchase orders, goods receipts and quality decisions for mock
//! mode and tests. Synthetic records only. It applies the rules the screens
//! depend on: permissions, `expected_version`, four eyes on approval and release,
//! a reason for return/cancel/close/hold, nothing received beyond what is
//! outstanding, and posted stock waiting in quarantine until decided.

import { delay, http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { approvedSkuUnits } from "./catalogue";
import { branches, personas } from "./personas";
import type { TaskSource } from "./taskSource";

type Supplier = Schemas["SupplierDto"];
type Item = Schemas["SupplierItemDto"];
type Order = Schemas["PurchaseOrderDto"];
type OrderLine = Schemas["PurchaseOrderLineDto"];
type Receipt = Schemas["GoodsReceiptDto"];
type ReceiptLine = Schemas["ReceiptLineDto"];
type Decision = Schemas["QualityDecisionDto"];
type Review = Schemas["QualityReviewDto"];
type Location = Schemas["LocationDto"];
type OrderDocument = Schemas["PurchaseOrderDocumentDto"];
type OrderEmail = Schemas["OrderEmailDto"];
type OrderEmailDraft = Schemas["OrderEmailDraftDto"];

const T0 = "2026-11-25T08:00:00Z";
const user = (id: string) => `00000000-0000-4000-8000-0000000000${id}`;
const DIRECTOR = user("a2");
const WAREHOUSE = user("a4");
const BUYER = user("a8");

let seq = 0;
const nextId = () => `20000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;

interface Store {
  suppliers: Map<string, Supplier>;
  items: Map<string, Item>;
  orders: Map<string, Order>;
  receipts: Map<string, Receipt>;
  decisions: Decision[];
  /** QA sign-offs waiting for, or closed by, a second person (warehouse Phase 4). */
  reviews: Review[];
  /** Branches running the Phase 4 receiving and QA flow (`receiving_qa`). */
  qaBranches: Set<string>;
  locations: Location[];
  keys: Map<string, object>;
  /** Emails "sent" with an order's PDF, newest last. */
  emails: OrderEmail[];
  poNo: number;
  grnNo: number;
}

let db: Store;

function nameOf(id: string): string {
  const p = personas.find((x) => !("error" in x.me) && x.me.user_id === id);
  return p?.name ?? "Someone";
}

function location(branch: Schemas["BranchDto"], code: string, name: string): Location {
  return {
    id: nextId(),
    branch_id: branch.id,
    code,
    name,
    location_type: "warehouse",
    parent_location_id: null,
    active: true,
    version: 1,
    created_at: T0,
  };
}

function seed(): Store {
  seq = 0;
  const s: Store = {
    suppliers: new Map(),
    items: new Map(),
    orders: new Map(),
    receipts: new Map(),
    decisions: [],
    reviews: [],
    qaBranches: new Set(),
    locations: [
      location(branches.main, "MAIN.WH", "Main warehouse"),
      location(branches.mombasa, "MSA.ST", "Mombasa store"),
      location(branches.kisumu, "KSM.ST", "Kisumu store"),
      // Shelves at Nairobi HQ, for stock counts by location (after the first, the default).
      location(branches.main, "MAIN.A1", "Shelf A1"),
      location(branches.main, "MAIN.COLD", "Cold room"),
    ],
    keys: new Map(),
    emails: [],
    poNo: 0,
    grnNo: 0,
  };
  db = s;
  const sup = (code: string, name: string, extra: Partial<Supplier> = {}): Supplier => {
    const x: Supplier = {
      id: nextId(),
      code,
      name,
      active: true,
      blocked: false,
      blocked_reason: null,
      can_order: true,
      contacts: [{ name: "Orders desk", phone: "+254 700 000 000", email: null, role: "Orders" }],
      payment_terms_days: 30,
      synthetic: true,
      version: 1,
      created_at: T0,
      updated_at: T0,
      ...extra,
    };
    x.can_order = x.active && !x.blocked;
    s.suppliers.set(x.id, x);
    return x;
  };
  const s1 = sup("SUP-SYN1", "Synthetic Supplies Ltd", {
    contacts: [
      {
        name: "Orders desk",
        phone: "+254 700 000 000",
        email: "orders@synthetic-supplies.test",
        role: "Orders",
      },
      {
        name: "Accounts",
        phone: null,
        email: "accounts@synthetic-supplies.test",
        role: "Accounts",
      },
    ],
  });
  sup("SUP-SYN2", "Blocked Pharma (synthetic)", {
    blocked: true,
    blocked_reason: "Licence expired",
  });
  const [first] = approvedSkuUnits();
  if (!first?.units[0]) return s;
  const item: Item = {
    id: nextId(),
    supplier_id: s1.id,
    sku_id: first.sku.id,
    sku_label: first.sku.display_label,
    stock_code: first.sku.stock_code,
    unit_code: first.units[0].unit_code,
    supplier_item_code: "SS-AMX-500",
    preferred: true,
    active: true,
    version: 1,
    created_at: T0,
    updated_at: T0,
  };
  s.items.set(item.id, item);

  const order = (status: Order["status"], quantity: number, by = BUYER): Order => {
    const o = buildOrder(s1, branches.main.id, [{ item, quantity, price: "1250.00" }], by);
    o.status = status;
    if (status !== "draft") Object.assign(o, { submitted_by: by, submitted_at: T0 });
    if (["approved", "issued", "partially_received", "received"].includes(status))
      Object.assign(o, { approved_by: DIRECTOR, approved_at: T0 });
    if (["issued", "partially_received", "received"].includes(status))
      Object.assign(o, { issued_by: by, issued_at: T0, issue_method: "email" });
    s.orders.set(o.id, o);
    return o;
  };
  order("draft", 5);
  order("submitted", 10);
  order("issued", 12);
  const received = order("issued", 4);
  // Received and posted by the warehouse; waiting for a verifier.
  const r = buildReceipt(
    received,
    {
      location_id: s.locations[0]!.id,
      supplier_document: "DN-SYN-0042",
      received_on: "2026-11-28",
      notes: null,
      lines: [
        {
          order_line_no: 1,
          quantity: 4,
          bonus_quantity: 0,
          lot_number: "SYN-LOT-7",
          expiry: "2028-06",
        },
      ],
    },
    WAREHOUSE,
  );
  postReceipt(r, WAREHOUSE);
  // Sells what the first supplier does not, to switch an order to.
  const s3 = sup("SUP-SYN3", "Other Medical (synthetic)");
  const second: Item = {
    ...item,
    id: nextId(),
    supplier_id: s3.id,
    sku_id: nextId(),
    sku_label: "Cetirizine (synthetic) 10 mg tablet, box",
    stock_code: "SKU-000901",
    unit_code: "box",
    supplier_item_code: "OM-2",
  };
  s.items.set(second.id, second);
  return s;
}

function names(o: Order) {
  o.supplier_name = db.suppliers.get(o.supplier_id)?.name ?? "";
  o.supplier_code = db.suppliers.get(o.supplier_id)?.code ?? "";
  o.created_by_name = nameOf(o.created_by);
  o.updated_by_name = nameOf(o.updated_by);
  o.submitted_by_name = o.submitted_by ? nameOf(o.submitted_by) : null;
  o.approved_by_name = o.approved_by ? nameOf(o.approved_by) : null;
  o.issued_by_name = o.issued_by ? nameOf(o.issued_by) : null;
  o.ended_by_name = o.ended_by ? nameOf(o.ended_by) : null;
  o.total = o.lines.every((l) => l.line_total != null)
    ? o.lines.reduce((n, l) => n + Number(l.line_total), 0).toFixed(2)
    : null;
  return o;
}

function factorOf(skuId: string, unit: string): number {
  const u = approvedSkuUnits()
    .find((x) => x.sku.id === skuId)
    ?.units.find((x) => x.unit_code === unit);
  return u ? u.numerator / u.denominator : 1;
}

function orderLine(lineNo: number, item: Item, quantity: number, price: string | null): OrderLine {
  const factor = factorOf(item.sku_id, item.unit_code);
  return {
    line_no: lineNo,
    supplier_item_id: item.id,
    sku_id: item.sku_id,
    sku_label: item.sku_label,
    stock_code: item.stock_code,
    sku_uom_id: item.id,
    unit_code: item.unit_code,
    conversion_version: 1,
    numerator: factor,
    denominator: 1,
    quantity,
    bonus_quantity: 0,
    base_quantity: quantity * factor,
    received_quantity: 0,
    outstanding_quantity: quantity,
    unit_price: price,
    line_total: price == null ? null : (Number(price) * quantity).toFixed(2),
  };
}

function buildOrder(
  supplier: Supplier,
  branchId: string,
  lines: Array<{ item: Item; quantity: number; price: string | null }>,
  by: string,
): Order {
  return names({
    id: nextId(),
    number: ++db.poNo,
    supplier_id: supplier.id,
    supplier_code: supplier.code,
    supplier_name: supplier.name,
    branch_id: branchId,
    status: "draft",
    expected_on: null,
    notes: null,
    lines: lines.map((l, i) => orderLine(i + 1, l.item, l.quantity, l.price)),
    created_by: by,
    created_by_name: "",
    created_at: T0,
    updated_by: by,
    updated_by_name: "",
    updated_at: T0,
    version: 1,
  } as Order);
}

function receiptNames(r: Receipt) {
  r.created_by_name = nameOf(r.created_by);
  r.updated_by_name = nameOf(r.updated_by);
  r.posted_by_name = r.posted_by ? nameOf(r.posted_by) : null;
  return r;
}

function receiptLines(order: Order, lines: Schemas["ReceiptLineRequest"][]): ReceiptLine[] {
  return lines.map((l, i) => {
    const ol = order.lines.find((x) => x.line_no === l.order_line_no)!;
    const quantity = l.quantity ?? 0;
    const bonus = l.bonus_quantity ?? 0;
    const month = l.expiry.length === 7;
    return {
      line_no: i + 1,
      order_line_no: l.order_line_no,
      sku_id: ol.sku_id,
      sku_label: ol.sku_label,
      stock_code: ol.stock_code,
      unit_code: ol.unit_code,
      quantity,
      bonus_quantity: bonus,
      lot_number: l.lot_number,
      expires_on: month ? `${l.expiry}-01` : l.expiry,
      expiry_precision: month ? "month" : "day",
      manufactured_on: l.manufactured_on ?? null,
      batch_id: null,
      // Like the API: base quantities are filled in when the receipt is posted.
      received_base_quantity: 0,
      released_base_quantity: 0,
      held_base_quantity: 0,
      rejected_base_quantity: 0,
      on_hold_base_quantity: 0,
      undecided_base_quantity: 0,
    };
  });
}

function buildReceipt(
  order: Order,
  body: Omit<Schemas["GoodsReceiptRequest"], "purchase_order_id">,
  by: string,
) {
  const loc = db.locations.find((l) => l.id === body.location_id)!;
  const r: Receipt = receiptNames({
    id: nextId(),
    number: ++db.grnNo,
    status: "draft",
    purchase_order_id: order.id,
    purchase_order_number: order.number,
    supplier_id: order.supplier_id,
    supplier_code: order.supplier_code,
    supplier_name: order.supplier_name,
    branch_id: order.branch_id,
    location_id: loc.id,
    location_code: loc.code,
    location_name: loc.name,
    supplier_document: body.supplier_document,
    received_on: body.received_on,
    notes: body.notes ?? null,
    lines: receiptLines(order, body.lines),
    created_by: by,
    created_by_name: "",
    created_at: T0,
    updated_by: by,
    updated_by_name: "",
    updated_at: T0,
    version: 1,
  } as Receipt);
  db.receipts.set(r.id, r);
  return r;
}

function postReceipt(r: Receipt, by: string) {
  const order = db.orders.get(r.purchase_order_id)!;
  for (const l of r.lines) {
    const ol = order.lines.find((x) => x.line_no === l.order_line_no)!;
    ol.received_quantity += l.quantity;
    ol.outstanding_quantity = Math.max(0, ol.quantity - ol.received_quantity);
    l.received_base_quantity = ((l.quantity + l.bonus_quantity) * ol.numerator) / ol.denominator;
    l.undecided_base_quantity = l.received_base_quantity;
  }
  order.status = order.lines.every((x) => x.outstanding_quantity === 0)
    ? "received"
    : "partially_received";
  order.version += 1;
  Object.assign(r, {
    status: "posted",
    posted_by: by,
    posted_at: new Date().toISOString(),
    posting_id: nextId(),
  });
  r.version += 1;
  receiptNames(r);
}

db = seed();

export function resetProcurement(): void {
  db = seed();
}

/** Switches the Phase 4 receiving and QA flow on at a branch (tests and demos). */
export function enableMockReceivingQa(branchId: string): void {
  db.qaBranches.add(branchId);
}

/** The suppliers, and the posted receipts with their orders, for the supplier bills mock. */
export function mockBillingSource(): {
  suppliers: Supplier[];
  receipts: Array<{ receipt: Receipt; order: Order }>;
} {
  return {
    suppliers: [...db.suppliers.values()],
    receipts: [...db.receipts.values()]
      .filter((r) => r.status === "posted")
      .map((r) => ({ receipt: r, order: db.orders.get(r.purchase_order_id)! })),
  };
}

/** The mock's stock locations, shared with the stock ledger mock. */
export function mockLocations(): Schemas["LocationDto"][] {
  return db.locations;
}

// ---------------------------------------------------------------- My Tasks

const siteName = (id: string) =>
  Object.values(branches).find((b) => b.id === id) ?? { id, name: "Unknown site" };

/** Purchase orders and quarantined receipt lines as My Tasks lists them (mocks/tasks.ts). */
export function procurementTaskSources(): TaskSource[] {
  const out: TaskSource[] = [];
  for (const o of db.orders.values()) {
    if (!o.submitted_at) continue;
    const site = siteName(o.branch_id);
    out.push({
      task: {
        type: "purchase_order",
        document_id: o.id,
        number: o.number,
        title: o.supplier_name,
        collection: null,
        agreement_id: null,
        agreement_new: false,
        line_no: null,
        requested_by: o.submitted_by_name ?? null,
        requested_at: o.submitted_at,
        branch: { id: site.id, name: site.name },
        stake: [
          ...(o.total ? [{ kind: "total" as const, amount: o.total }] : []),
          { kind: "party", name: o.supplier_name },
          { kind: "lines", count: o.lines.length },
        ],
      },
      waiting: o.status === "submitted",
      makers: [o.created_by, o.submitted_by].filter((x): x is string => !!x),
      permission: "procurement.po.approve",
      checkedAt: null,
      decidedBy: o.approved_by ?? null,
      decision: o.approved_by ? "approved" : null,
      decidedAt: o.approved_at ?? null,
    });
  }
  const skus = new Map(approvedSkuUnits().map((x) => [x.sku.id, x.sku]));
  for (const r of db.receipts.values()) {
    if (r.status !== "posted") continue;
    const site = siteName(r.branch_id);
    for (const l of r.lines) {
      const base = {
        type: "quality_release" as const,
        document_id: r.id,
        number: r.number,
        title: l.sku_label,
        collection: null,
        agreement_id: null,
        agreement_new: false,
        line_no: l.line_no,
        requested_by: r.posted_by_name ?? null,
        requested_at: r.posted_at ?? r.updated_at,
        branch: { id: site.id, name: site.name },
      };
      const unit = skus.get(l.sku_id)?.base_unit ?? l.unit_code;
      if (l.undecided_base_quantity > 0)
        out.push({
          task: {
            ...base,
            stake: [
              { kind: "quantity", quantity: l.undecided_base_quantity, unit },
              { kind: "batch", lot: l.lot_number },
            ],
          },
          waiting: true,
          makers: r.posted_by ? [r.posted_by] : [],
          permission: "inventory.quality.release",
          checkedAt: r.branch_id,
          decidedBy: null,
          decision: null,
          decidedAt: null,
        });
      for (const d of db.decisions.filter(
        (d) => d.goods_receipt_id === r.id && d.receipt_line_no === l.line_no,
      ))
        out.push({
          task: {
            ...base,
            stake: [
              { kind: "quantity", quantity: d.base_quantity, unit },
              { kind: "batch", lot: l.lot_number },
            ],
          },
          waiting: false,
          makers: [],
          permission: "inventory.quality.release",
          checkedAt: r.branch_id,
          decidedBy: d.decided_by,
          decision: d.outcome === "release" ? "released" : "held",
          decidedAt: d.decided_at,
        });
    }
  }
  return out;
}

// ---------------------------------------------------------------- helpers

function err(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: `mock-${Math.random().toString(16).slice(2, 10)}`,
      details: { fields },
    },
    { status },
  );
}

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function can(me: Me, perm: string, branchId?: string): boolean {
  if (me.organization_permissions.includes(perm)) return true;
  return me.branches.some(
    (b) => (!branchId || b.branch.id === branchId) && b.permissions.includes(perm),
  );
}

const readable = (me: Me) =>
  can(me, "procurement.po.read") || can(me, "procurement.supplier.manage");

/** Replays the first answer for a repeated Idempotency-Key. */
function once<T extends object>(request: Request, make: () => T): T {
  const key = request.headers.get("Idempotency-Key") ?? "";
  if (key && db.keys.has(key)) return db.keys.get(key) as T;
  const out = make();
  if (key) db.keys.set(key, out);
  return out;
}

function page<T extends { id: string }>(items: T[], url: URL) {
  const limit = Number(url.searchParams.get("limit") ?? 25);
  const after = url.searchParams.get("after");
  const start = after ? items.findIndex((x) => x.id === after) + 1 : 0;
  const slice = items.slice(start, start + limit);
  const more = start + limit < items.length;
  return { items: slice, next_cursor: more ? (slice[slice.length - 1]?.id ?? null) : null };
}

const bool = (v: string | null) => (v == null ? undefined : v === "true");
const touch = <T extends { version: number; updated_at: string; updated_by: string }>(
  x: T,
  by: string,
) => {
  x.version += 1;
  x.updated_at = new Date().toISOString();
  x.updated_by = by;
};

// ---------------------------------------------------------------- documents

const DOCUMENTED: Order["status"][] = [
  "approved",
  "issued",
  "partially_received",
  "received",
  "closed",
];
const ORG_ADDRESS = "Along ICD Road, opposite Hifadhi House, Nairobi, Kenya";
const ORG_PHONE = "+254 724 553 242 / +254 735 409 421";
const poLabel = (n: number) => `PO-${String(n).padStart(5, "0")}`;

/** wa.me's number, as the API makes it: Kenyan local numbers (07…) become 2547…. */
function waNumber(phone: string): string {
  const digits = phone.replace(/\D/g, "");
  const local = !phone.trim().startsWith("+") && /^0[1-9]/.test(digits);
  return local ? `254${digits.slice(1)}` : digits;
}

/** The order as the supplier's document, as the API builds it. */
function orderDocument(o: Order, organization: string): OrderDocument {
  const supplier = db.suppliers.get(o.supplier_id);
  const number = poLabel(o.number);
  const expected = o.expected_on ?? "as agreed";
  const codes = new Map([...db.items.values()].map((i) => [i.id, i.supplier_item_code ?? null]));
  const priced = o.lines.filter((l) => l.line_total != null);
  const main = supplier?.contacts[0];
  const message = (to: string) =>
    `Dear ${to}, please find purchase order ${number} from ${organization}. Expected delivery ${expected}. The PDF follows.`;
  return {
    id: o.id,
    number: o.number,
    number_label: number,
    pdf_filename: `${number}.pdf`,
    status: o.status,
    expected_on: o.expected_on ?? null,
    notes: o.notes ?? null,
    lines: o.lines.map((l) => ({
      line_no: l.line_no,
      stock_code: l.stock_code,
      sku_label: l.sku_label,
      supplier_item_code: codes.get(l.supplier_item_id) ?? null,
      unit_code: l.unit_code,
      quantity: l.quantity,
      unit_price: l.unit_price ?? null,
      line_total: l.line_total ?? null,
    })),
    total: priced.length ? priced.reduce((n, l) => n + Number(l.line_total), 0).toFixed(2) : null,
    unpriced_lines: o.lines.length - priced.length,
    supplier: {
      id: o.supplier_id,
      code: supplier?.code ?? "",
      name: supplier?.name ?? "",
      phone: main?.phone ?? null,
      email: main?.email ?? null,
      address: null,
    },
    recipients: (supplier?.contacts ?? [])
      .filter((c) => c.phone || c.email)
      .map((c) => ({
        name: c.name,
        role: c.role ?? null,
        phone: c.phone ?? null,
        email: c.email ?? null,
        whatsapp_link: c.phone
          ? `https://wa.me/${waNumber(c.phone)}?text=${encodeURIComponent(message(c.name))}`
          : null,
      })),
    organization: {
      name: organization,
      registered_name: `${organization} Limited`,
      kra_pin: "P051234567Z",
      address: ORG_ADDRESS,
      phone: ORG_PHONE,
      email: "orders@medina.test",
      website: null,
      has_logo: false,
    },
    deliver_to: {
      site_id: o.branch_id,
      site_name: siteName(o.branch_id).name,
      address: ORG_ADDRESS,
      phone: ORG_PHONE,
    },
    approved_by_name: o.approved_by_name ?? null,
    approved_at: o.approved_at ?? null,
    issue_method: o.issue_method ?? null,
    issue_reference: o.issue_reference ?? null,
    issued_by_name: o.issued_by_name ?? null,
    issued_at: o.issued_at ?? null,
    message: message(supplier?.name ?? "supplier"),
  };
}

/** A tiny valid PDF naming the order. */
function orderPdf(d: OrderDocument): Blob {
  const text = `PURCHASE ORDER ${d.number_label}`;
  const stream = `BT /F1 18 Tf 50 780 Td (${text}) Tj ET`;
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    `<< /Length ${stream.length} >>\nstream\n${stream}\nendstream`,
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
  ];
  let body = "%PDF-1.4\n";
  const offsets: number[] = [];
  objects.forEach((o, i) => {
    offsets.push(body.length);
    body += `${i + 1} 0 obj\n${o}\nendobj\n`;
  });
  const xref = body.length;
  body += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n`;
  body += offsets.map((n) => `${String(n).padStart(10, "0")} 00000 n \n`).join("");
  body += `trailer\n<< /Size ${objects.length + 1} /Root 1 0 R >>\nstartxref\n${xref}\n%%EOF\n`;
  return new Blob([body], { type: "application/pdf" });
}

function documentOf(request: Request, id: string): OrderDocument | Response {
  const me = who(request);
  if (!me || !can(me, "procurement.po.read"))
    return err(403, "FORBIDDEN", "You can't see purchase orders.");
  const o = db.orders.get(id);
  if (!o) return err(404, "NOT_FOUND", "Order not found.");
  if (!DOCUMENTED.includes(o.status))
    return err(
      409,
      "INVALID_STATE",
      `a purchase order that is ${o.status} has no document: only approved orders are sent to suppliers`,
    );
  return orderDocument(o, me.organization.name);
}

/** The email the API proposes: contacts who take orders, the fixed template, the PDF. */
function emailDraft(d: OrderDocument, sender: string): OrderEmailDraft {
  const withEmail = d.recipients.filter((r) => r.email);
  const ordering = withEmail.filter((r) => /order|purchas|procure/i.test(r.role ?? ""));
  const to = (ordering.length ? ordering : withEmail.slice(0, 1)).map((r) => r.email as string);
  const greeting = withEmail.find((r) => r.email === to[0])?.name ?? d.supplier.name;
  const n = d.lines.length;
  const lines = n === 1 ? "1 line" : `${n} lines`;
  const total = d.total
    ? `${lines}, total KES ${Number(d.total).toLocaleString("en-KE", { minimumFractionDigits: 2, maximumFractionDigits: 2 })} excl. VAT`
    : lines;
  return {
    order_id: d.id,
    number_label: d.number_label,
    to,
    cc: [],
    subject: `Purchase order ${d.number_label} from ${d.organization.name}`,
    body:
      `Dear ${greeting},\n\nPlease find attached our purchase order ${d.number_label} (${total}).\n` +
      `Expected delivery: ${d.expected_on ?? "as agreed"}. Deliver to: ${d.deliver_to.site_name}.\n\n` +
      "Please confirm receipt of this order and the expected delivery date.\n\n" +
      `Kind regards,\n${sender}\n${d.organization.name}`,
    suggestions: withEmail.map((r) => ({ name: r.name, role: r.role, email: r.email as string })),
    attachment: {
      filename: d.pdf_filename,
      content_type: "application/pdf",
      size_bytes: orderPdf(d).size,
    },
    from: "Medina <no-reply@medina.test>",
    enabled: true,
  };
}

const EMAIL_RE = /^[^@\s<>,;:"()[\]\\]+@[^@\s<>,;:"()[\]\\]+\.[^@\s<>,;:"()[\]\\]+$/;

// ---------------------------------------------------------------- handlers

export const procurementHandlers = [
  http.get("*/api/v1/branches/:branchId/locations", ({ request, params }) => {
    if (!who(request)) return err(401, "UNAUTHENTICATED", "Sign in again.");
    return HttpResponse.json(db.locations.filter((l) => l.branch_id === params.branchId));
  }),

  // suppliers
  http.get("*/api/v1/suppliers", async ({ request }) => {
    await delay(100);
    const me = who(request);
    if (!me || !readable(me)) return err(403, "FORBIDDEN", "You can't see suppliers.");
    const url = new URL(request.url);
    const q = url.searchParams.get("q")?.toLowerCase();
    const active = bool(url.searchParams.get("active"));
    const blocked = bool(url.searchParams.get("blocked"));
    const list = [...db.suppliers.values()]
      .filter((s) => !q || s.name.toLowerCase().includes(q) || s.code.toLowerCase().includes(q))
      .filter((s) => active === undefined || s.active === active)
      .filter((s) => blocked === undefined || s.blocked === blocked)
      .sort((a, b) => a.name.localeCompare(b.name));
    return HttpResponse.json(page(list, url));
  }),

  http.post("*/api/v1/suppliers", async ({ request }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.supplier.manage"))
      return err(403, "FORBIDDEN", "You can't add suppliers.");
    const body = (await request.json()) as Schemas["SupplierRequest"];
    if (!body.code.trim() || !body.name.trim())
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        ...(body.code.trim() ? [] : [{ field: "code", message: "Enter a code." }]),
        ...(body.name.trim() ? [] : [{ field: "name", message: "Enter a name." }]),
      ]);
    if ([...db.suppliers.values()].some((s) => s.code === body.code))
      return err(409, "CONFLICT", "That supplier code is taken.");
    const s = once(request, () => {
      const x: Supplier = {
        id: nextId(),
        code: body.code,
        name: body.name,
        contacts: body.contacts ?? [],
        payment_terms_days: body.payment_terms_days ?? null,
        synthetic: body.synthetic,
        active: true,
        blocked: false,
        blocked_reason: null,
        can_order: true,
        version: 1,
        created_at: new Date().toISOString(),
        updated_at: new Date().toISOString(),
      };
      db.suppliers.set(x.id, x);
      return x;
    });
    return HttpResponse.json(s, { status: 201 });
  }),

  http.get("*/api/v1/suppliers/:id", ({ request, params }) => {
    const me = who(request);
    if (!me || !readable(me)) return err(403, "FORBIDDEN", "You can't see suppliers.");
    const s = db.suppliers.get(params.id as string);
    return s ? HttpResponse.json(s) : err(404, "NOT_FOUND", "Supplier not found.");
  }),

  http.patch("*/api/v1/suppliers/:id", async ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.supplier.manage"))
      return err(403, "FORBIDDEN", "You can't edit suppliers.");
    const s = db.suppliers.get(params.id as string);
    if (!s) return err(404, "NOT_FOUND", "Supplier not found.");
    const body = (await request.json()) as Schemas["SupplierPatch"];
    if (body.expected_version !== s.version)
      return err(409, "VERSION_CONFLICT", "Changed by someone else.");
    if (body.blocked === true && !body.blocked_reason?.trim())
      return err(422, "VALIDATION_FAILED", "Say why.", [
        { field: "blocked_reason", message: "Say why it is blocked." },
      ]);
    if (body.name != null) s.name = body.name;
    if (body.payment_terms_days !== undefined) s.payment_terms_days = body.payment_terms_days;
    if (body.contacts) s.contacts = body.contacts;
    if (body.active != null) s.active = body.active;
    if (body.blocked != null) {
      s.blocked = body.blocked;
      s.blocked_reason = body.blocked ? (body.blocked_reason ?? null) : null;
    }
    s.can_order = s.active && !s.blocked;
    s.version += 1;
    return HttpResponse.json(s);
  }),

  http.get("*/api/v1/suppliers/:id/items", ({ request, params }) => {
    const me = who(request);
    if (!me || !readable(me)) return err(403, "FORBIDDEN", "You can't see suppliers.");
    const list = [...db.items.values()].filter((i) => i.supplier_id === params.id);
    return HttpResponse.json(page(list, new URL(request.url)));
  }),

  // Who sells it: simpler than the server's matching, same fields.
  http.get("*/api/v1/supplier-items", ({ request }) => {
    const me = who(request);
    if (!me || !readable(me)) return err(403, "FORBIDDEN", "You can't see suppliers.");
    const words = (new URL(request.url).searchParams.get("q") ?? "")
      .toLowerCase()
      .split(/\s+/)
      .filter(Boolean);
    const items = [...db.items.values()].flatMap((item) => {
      const s = db.suppliers.get(item.supplier_id);
      const text = [item.sku_label, item.supplier_item_code, item.unit_code]
        .join(" ")
        .toLowerCase();
      const hit = words.every((w) => {
        const code = /^sku-?(\d+)$/.exec(w)?.[1];
        return code
          ? Number(code) === Number(item.stock_code.replace(/\D/g, ""))
          : text.includes(w);
      });
      return s?.can_order && item.active && hit
        ? [{ supplier_code: s.code, supplier_name: s.name, item }]
        : [];
    });
    return HttpResponse.json({ items: items.slice(0, 10) });
  }),

  http.post("*/api/v1/suppliers/:id/items", async ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.supplier.manage"))
      return err(403, "FORBIDDEN", "You can't edit suppliers.");
    const body = (await request.json()) as Schemas["SupplierItemRequest"];
    const found = approvedSkuUnits().find((x) => x.sku.id === body.sku_id);
    if (!found) return err(404, "NOT_FOUND", "Stock item not found.");
    if (!found.units.some((u) => u.unit_code === body.unit_code && u.can_purchase))
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        { field: "unit_code", message: "Not a unit that can be bought." },
      ]);
    const item = once(request, () => {
      const x: Item = {
        id: nextId(),
        supplier_id: params.id as string,
        sku_id: found.sku.id,
        sku_label: found.sku.display_label,
        stock_code: found.sku.stock_code,
        unit_code: body.unit_code,
        supplier_item_code: body.supplier_item_code ?? null,
        preferred: body.preferred ?? false,
        active: true,
        version: 1,
        created_at: new Date().toISOString(),
        updated_at: new Date().toISOString(),
      };
      db.items.set(x.id, x);
      return x;
    });
    return HttpResponse.json(item, { status: 201 });
  }),

  http.patch("*/api/v1/suppliers/:id/items/:itemId", async ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.supplier.manage"))
      return err(403, "FORBIDDEN", "You can't edit suppliers.");
    const item = db.items.get(params.itemId as string);
    if (!item) return err(404, "NOT_FOUND", "Item not found.");
    const body = (await request.json()) as Schemas["SupplierItemPatch"];
    if (body.expected_version !== item.version)
      return err(409, "VERSION_CONFLICT", "Changed by someone else.");
    if (body.active != null) item.active = body.active;
    if (body.preferred != null) item.preferred = body.preferred;
    if (body.supplier_item_code !== undefined) item.supplier_item_code = body.supplier_item_code;
    item.version += 1;
    return HttpResponse.json(item);
  }),

  // purchase orders
  http.get("*/api/v1/purchase-orders", async ({ request }) => {
    await delay(100);
    const me = who(request);
    if (!me || !can(me, "procurement.po.read"))
      return err(403, "FORBIDDEN", "You can't see purchase orders.");
    const url = new URL(request.url);
    const q = url.searchParams.get("q")?.toLowerCase();
    const f = (k: string) => url.searchParams.get(k);
    const list = [...db.orders.values()]
      .filter((o) => !f("status") || o.status === f("status"))
      .filter((o) => !f("supplier_id") || o.supplier_id === f("supplier_id"))
      .filter((o) => !f("branch_id") || o.branch_id === f("branch_id"))
      .filter((o) => !q || o.supplier_name.toLowerCase().includes(q) || String(o.number) === q)
      .sort((a, b) => b.number - a.number);
    return HttpResponse.json(page(list, url));
  }),

  http.post("*/api/v1/purchase-orders", async ({ request }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.po.draft"))
      return err(403, "FORBIDDEN", "You can't draft orders.");
    const body = (await request.json()) as Schemas["PurchaseOrderRequest"];
    const supplier = db.suppliers.get(body.supplier_id);
    if (!supplier) return err(404, "NOT_FOUND", "Supplier not found.");
    if (!supplier.can_order)
      return err(409, "INVALID_STATE", "This supplier is blocked or inactive.");
    // Only the main warehouse buys from suppliers; branches are supplied by transfer.
    if (Object.values(branches).find((b) => b.id === body.branch_id)?.kind !== "main_warehouse")
      return err(422, "VALIDATION_FAILED", "Check the fields.", [
        {
          field: "branch_id",
          message:
            "purchase orders are raised by the main warehouse; branches are supplied by transfer",
        },
      ]);
    const lines = linesFrom(body.lines, supplier.id);
    if ("error" in lines) return lines.error;
    const o = once(request, () => {
      const x = buildOrder(supplier, body.branch_id, lines.ok, me.user_id);
      x.expected_on = body.expected_on ?? null;
      x.notes = body.notes ?? null;
      db.orders.set(x.id, x);
      return x;
    });
    return HttpResponse.json(o, { status: 201 });
  }),

  http.get("*/api/v1/purchase-orders/:id/document", ({ request, params }) => {
    const d = documentOf(request, params.id as string);
    return d instanceof Response ? d : HttpResponse.json(d);
  }),

  http.get("*/api/v1/purchase-orders/:id/pdf", ({ request, params }) => {
    const d = documentOf(request, params.id as string);
    if (d instanceof Response) return d;
    return new HttpResponse(orderPdf(d), {
      headers: {
        "Content-Type": "application/pdf",
        "Content-Disposition": `attachment; filename="${d.pdf_filename}"`,
      },
    });
  }),

  http.get("*/api/v1/purchase-orders/:id/email-draft", ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.po.draft"))
      return err(403, "FORBIDDEN", "You can't email purchase orders.");
    const d = documentOf(request, params.id as string);
    return d instanceof Response ? d : HttpResponse.json(emailDraft(d, me.display_name));
  }),

  http.get("*/api/v1/purchase-orders/:id/emails", ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.po.read"))
      return err(403, "FORBIDDEN", "You can't see purchase orders.");
    const id = params.id as string;
    if (!db.orders.has(id)) return err(404, "NOT_FOUND", "Order not found.");
    const items = db.emails.filter((e) => e.purchase_order_id === id).reverse();
    return HttpResponse.json({ items });
  }),

  http.post("*/api/v1/purchase-orders/:id/emails", async ({ request, params }) => {
    await delay(150);
    const me = who(request);
    if (!me || !can(me, "procurement.po.draft"))
      return err(403, "FORBIDDEN", "You can't email purchase orders.");
    const body = (await request.json()) as Schemas["SendOrderEmailRequest"];
    const cc = body.cc ?? [];
    const fields: Array<{ field: string; message: string }> = [];
    if (body.to.length < 1 || body.to.length > 10)
      fields.push({ field: "to", message: "between 1 and 10 addresses" });
    const seen = new Set<string>();
    const check = (list: string[], field: string) =>
      list.forEach((a, i) => {
        if (!EMAIL_RE.test(a.trim()))
          fields.push({ field: `${field}[${i}]`, message: `'${a}' is not an email address` });
        else if (seen.has(a.trim().toLowerCase()))
          fields.push({ field: `${field}[${i}]`, message: `${a} is already a recipient` });
        else seen.add(a.trim().toLowerCase());
      });
    check(body.to, "to");
    check(cc, "cc");
    if (!body.subject.trim())
      fields.push({ field: "subject", message: "must be 1 to 200 characters" });
    if (!body.body.trim()) fields.push({ field: "body", message: "must be 1 to 5000 characters" });
    if (fields.length) return err(422, "VALIDATION_FAILED", "request validation failed", fields);
    const d = documentOf(request, params.id as string);
    if (d instanceof Response) return d;
    const e = once(request, () => {
      const x: OrderEmail = {
        id: nextId(),
        purchase_order_id: d.id,
        to: body.to.map((a) => a.trim()),
        cc: cc.map((a) => a.trim()),
        subject: body.subject.trim(),
        body: body.body.trim(),
        attachment_filename: d.pdf_filename,
        attachment_bytes: orderPdf(d).size,
        status: "sent",
        error: null,
        message_id: `<${nextId()}@medina.test>`,
        sent_by: me.user_id,
        sent_by_name: me.display_name,
        sent_at: new Date().toISOString(),
      };
      db.emails.push(x);
      return x;
    });
    return HttpResponse.json(e, { status: 201 });
  }),

  http.get("*/api/v1/purchase-orders/:id", ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.po.read"))
      return err(403, "FORBIDDEN", "You can't see purchase orders.");
    const o = db.orders.get(params.id as string);
    return o ? HttpResponse.json(o) : err(404, "NOT_FOUND", "Order not found.");
  }),

  http.patch("*/api/v1/purchase-orders/:id", async ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.po.draft"))
      return err(403, "FORBIDDEN", "You can't edit orders.");
    const o = db.orders.get(params.id as string);
    if (!o) return err(404, "NOT_FOUND", "Order not found.");
    const body = (await request.json()) as Schemas["PurchaseOrderPatch"];
    if (body.expected_version !== o.version)
      return err(409, "VERSION_CONFLICT", "Changed by someone else.");
    if (o.status !== "draft") return err(409, "INVALID_STATE", "Only a draft can be edited.");
    if (body.lines) {
      const lines = linesFrom(body.lines, o.supplier_id);
      if ("error" in lines) return lines.error;
      o.lines = lines.ok.map((l, i) => orderLine(i + 1, l.item, l.quantity, l.price));
    }
    if (body.expected_on !== undefined) o.expected_on = body.expected_on;
    if (body.notes !== undefined) o.notes = body.notes;
    touch(o, me.user_id);
    return HttpResponse.json(names(o));
  }),

  http.post("*/api/v1/purchase-orders/:id/:step", async ({ request, params }) => {
    const me = who(request);
    const step = params.step as Schemas["OrderStepPath"];
    const approval = step === "approve" || step === "return";
    if (!me || !can(me, approval ? "procurement.po.approve" : "procurement.po.draft"))
      return err(403, "FORBIDDEN", "You can't take this step.");
    const o = db.orders.get(params.id as string);
    if (!o) return err(404, "NOT_FOUND", "Order not found.");
    const body = (await request.json()) as Schemas["OrderStepRequest"];
    const key = request.headers.get("Idempotency-Key") ?? "";
    if (key && db.keys.has(key)) return HttpResponse.json(db.keys.get(key) as Order | Receipt);
    const from: Record<string, Order["status"][]> = {
      submit: ["draft"],
      approve: ["submitted"],
      return: ["submitted"],
      issue: ["approved"],
      cancel: ["draft", "submitted", "approved"],
      close: ["issued", "partially_received"],
    };
    if (!from[step]?.includes(o.status))
      return err(409, "INVALID_STATE", `Cannot ${step} an order that is ${o.status}.`);
    if (["return", "cancel", "close"].includes(step) && !body.reason?.trim())
      return err(422, "VALIDATION_FAILED", "Give a reason.", [
        { field: "reason", message: "Give a reason." },
      ]);
    if (step === "issue" && !body.method)
      return err(422, "VALIDATION_FAILED", "Say how it was sent.", [
        { field: "method", message: "Say how it was sent." },
      ]);
    if (step === "approve" && [o.created_by, o.updated_by, o.submitted_by].includes(me.user_id))
      return err(
        403,
        "SELF_APPROVAL",
        "You can't approve an order you drafted, edited or submitted.",
      );
    const now = new Date().toISOString();
    if (step === "submit")
      Object.assign(o, {
        status: "submitted",
        submitted_by: me.user_id,
        submitted_at: now,
        return_comment: null,
      });
    if (step === "approve")
      Object.assign(o, { status: "approved", approved_by: me.user_id, approved_at: now });
    if (step === "return")
      Object.assign(o, {
        status: "draft",
        return_comment: body.reason,
        submitted_by: null,
        submitted_at: null,
      });
    if (step === "issue")
      Object.assign(o, {
        status: "issued",
        issued_by: me.user_id,
        issued_at: now,
        issue_method: body.method,
        issue_reference: body.reference ?? null,
      });
    if (step === "cancel" || step === "close")
      Object.assign(o, {
        status: step === "cancel" ? "cancelled" : "closed",
        ended_by: me.user_id,
        ended_at: now,
        end_reason: body.reason,
      });
    o.version += 1;
    o.updated_at = now;
    names(o);
    if (key) db.keys.set(key, structuredClone(o));
    return HttpResponse.json(o);
  }),

  // goods receipts
  http.get("*/api/v1/goods-receipts", async ({ request }) => {
    await delay(100);
    const me = who(request);
    if (!me || !can(me, "procurement.po.read"))
      return err(403, "FORBIDDEN", "You can't see receipts.");
    const url = new URL(request.url);
    const f = (k: string) => url.searchParams.get(k);
    const list = [...db.receipts.values()]
      .filter((r) => !f("status") || r.status === f("status"))
      .filter((r) => !f("branch_id") || r.branch_id === f("branch_id"))
      .filter((r) => !f("purchase_order_id") || r.purchase_order_id === f("purchase_order_id"))
      .filter(
        (r) =>
          f("awaiting_release") !== "true" || r.lines.some((l) => l.undecided_base_quantity > 0),
      )
      .sort((a, b) => b.number - a.number);
    return HttpResponse.json(page(list, url));
  }),

  http.post("*/api/v1/goods-receipts", async ({ request }) => {
    const me = who(request);
    const body = (await request.json()) as Schemas["GoodsReceiptRequest"];
    const order = db.orders.get(body.purchase_order_id);
    if (!order) return err(404, "NOT_FOUND", "Order not found.");
    if (!me || !can(me, "inventory.receive.post", order.branch_id))
      return err(403, "FORBIDDEN", "You can't receive here.");
    const problem = checkReceipt(order, body);
    if (problem) return problem;
    const r = once(request, () => buildReceipt(order, body, me.user_id));
    return HttpResponse.json(r, { status: 201 });
  }),

  http.get("*/api/v1/goods-receipts/:id", ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.po.read"))
      return err(403, "FORBIDDEN", "You can't see receipts.");
    const r = db.receipts.get(params.id as string);
    return r ? HttpResponse.json(r) : err(404, "NOT_FOUND", "Receipt not found.");
  }),

  http.patch("*/api/v1/goods-receipts/:id", async ({ request, params }) => {
    const me = who(request);
    const r = db.receipts.get(params.id as string);
    if (!r) return err(404, "NOT_FOUND", "Receipt not found.");
    if (!me || !can(me, "inventory.receive.post", r.branch_id))
      return err(403, "FORBIDDEN", "You can't receive here.");
    const body = (await request.json()) as Schemas["GoodsReceiptPatch"];
    if (body.expected_version !== r.version)
      return err(409, "VERSION_CONFLICT", "Changed by someone else.");
    if (r.status !== "draft") return err(409, "INVALID_STATE", "A posted receipt cannot change.");
    const order = db.orders.get(r.purchase_order_id)!;
    const merged = {
      purchase_order_id: order.id,
      location_id: body.location_id ?? r.location_id,
      supplier_document: body.supplier_document ?? r.supplier_document,
      received_on: body.received_on ?? r.received_on,
      notes: body.notes !== undefined ? body.notes : r.notes,
      lines: body.lines ?? [],
    };
    if (body.lines) {
      const problem = checkReceipt(order, merged);
      if (problem) return problem;
      r.lines = receiptLines(order, body.lines);
    }
    const loc = db.locations.find((l) => l.id === merged.location_id)!;
    Object.assign(r, {
      location_id: loc.id,
      location_code: loc.code,
      location_name: loc.name,
      supplier_document: merged.supplier_document,
      received_on: merged.received_on,
      notes: merged.notes ?? null,
    });
    if (body.landed_costs)
      r.landed_costs = body.landed_costs.map((c) => ({
        kind: c.kind,
        amount: Number(c.amount).toFixed(2),
        description: c.description ?? null,
        vat_amount: c.vat_amount ? Number(c.vat_amount).toFixed(2) : null,
      }));
    touch(r, me.user_id);
    return HttpResponse.json(receiptNames(r));
  }),

  http.post("*/api/v1/goods-receipts/:id/post", async ({ request, params }) => {
    await delay(150);
    const me = who(request);
    const r = db.receipts.get(params.id as string);
    if (!r) return err(404, "NOT_FOUND", "Receipt not found.");
    if (!me || !can(me, "inventory.receive.post", r.branch_id))
      return err(403, "FORBIDDEN", "You can't receive here.");
    const key = request.headers.get("Idempotency-Key") ?? "";
    if (key && db.keys.has(key)) return HttpResponse.json(db.keys.get(key) as Order | Receipt);
    if (r.status !== "draft") return err(409, "INVALID_STATE", "Already posted.");
    postReceipt(r, me.user_id);
    if (key) db.keys.set(key, structuredClone(r));
    return HttpResponse.json(r);
  }),

  // ------------------------------------------------ receiving, quarantine and QA (Phase 4)

  http.get("*/api/v1/goods-receipts/:id/receiving", ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.po.read"))
      return err(403, "FORBIDDEN", "You can't see receipts.");
    const r = db.receipts.get(params.id as string);
    if (!r) return err(404, "NOT_FOUND", "Receipt not found.");
    const cold = r.location_code === "MAIN.COLD";
    return HttpResponse.json({
      receiving_qa: db.qaBranches.has(r.branch_id),
      lines: r.lines.map((l) => ({ line_no: l.line_no, cold_chain: cold, controlled: false })),
      witness: null,
      handling_units: [],
      exceptions: [],
      reviews: db.reviews.filter((v) => v.goods_receipt_id === r.id),
    } satisfies Schemas["ReceivingStateDto"]);
  }),

  http.post("*/api/v1/goods-receipts/:id/scans", ({ request, params }) => {
    const me = who(request);
    const r = db.receipts.get(params.id as string);
    if (!r) return err(404, "NOT_FOUND", "Receipt not found.");
    if (!me || !can(me, "inventory.receive.post", r.branch_id))
      return err(403, "FORBIDDEN", "You can't receive here.");
    if (!db.qaBranches.has(r.branch_id))
      return err(409, "RECEIVING_QA_OFF", "This site does not scan deliveries yet.");
    return err(409, "NOT_SUPPORTED", "Scanning is not simulated in mock mode.");
  }),

  http.post("*/api/v1/goods-receipts/:id/quality-reviews", async ({ request, params }) => {
    const me = who(request);
    const r = db.receipts.get(params.id as string);
    if (!r) return err(404, "NOT_FOUND", "Receipt not found.");
    if (!me || !can(me, "inventory.quality.release", r.branch_id))
      return err(403, "FORBIDDEN", "You can't sign QA here.");
    if (me.user_id === r.created_by || me.user_id === r.posted_by)
      return err(403, "SELF_APPROVAL", "Whoever received a delivery does not sign its QA.");
    const body = (await request.json()) as Schemas["QualityReviewRequest"];
    const line = r.lines.find((l) => l.line_no === body.line_no);
    if (!line) return err(404, "NOT_FOUND", "Line not found.");
    const checked =
      body.damage_ok && body.paperwork_ok && body.supplier_licence_ok && body.recall_checked;
    if (body.outcome === "release" && !checked)
      return err(409, "CHECKLIST_INCOMPLETE", "A release passes every check of the list.");
    if (
      body.outcome === "release" &&
      r.location_code === "MAIN.COLD" &&
      body.cold_logger !== "pass"
    )
      return err(409, "COLD_LOGGER_REQUIRED", "A cold delivery needs a passed logger.");
    if (
      db.reviews.some(
        (v) =>
          v.goods_receipt_id === r.id &&
          v.receipt_line_no === line.line_no &&
          v.status === "pending",
      )
    )
      return err(409, "REVIEW_PENDING", "A review of this line already waits.");
    const unit = body.unit_code ?? line.unit_code;
    const factor =
      unit === line.unit_code
        ? line.received_base_quantity / (line.quantity + line.bonus_quantity)
        : 1;
    const v: Review = {
      id: nextId(),
      branch_id: r.branch_id,
      goods_receipt_id: r.id,
      receipt_number: r.number,
      receipt_line_no: line.line_no,
      sku_id: line.sku_id,
      stock_code: line.stock_code,
      sku_label: line.sku_label,
      lot_number: line.lot_number,
      outcome: body.outcome,
      from_bucket: "quarantine",
      quantity: body.quantity,
      unit_code: unit,
      base_quantity: body.quantity * factor,
      reason: body.reason ?? null,
      damage_ok: body.damage_ok,
      paperwork_ok: body.paperwork_ok,
      supplier_licence_ok: body.supplier_licence_ok,
      recall_checked: body.recall_checked,
      cold_logger: body.cold_logger ?? null,
      cold_reading: body.cold_reading ?? null,
      status: "pending",
      reviewed_by: me.user_id,
      reviewed_by_name: nameOf(me.user_id),
      reviewed_at: new Date().toISOString(),
      closed_by: null,
      closed_by_name: null,
      closed_at: null,
      close_note: null,
      decision_id: null,
      version: 1,
    };
    db.reviews.push(v);
    return HttpResponse.json(v, { status: 201 });
  }),

  http.post("*/api/v1/quality-reviews/:id/:action", async ({ request, params }) => {
    const me = who(request);
    const v = db.reviews.find((x) => x.id === params.id);
    if (!v) return err(404, "NOT_FOUND", "Review not found.");
    const r = db.receipts.get(v.goods_receipt_id)!;
    const body = (await request.json()) as Schemas["CloseReviewRequest"];
    const action = params.action as string;
    if (!me) return err(403, "FORBIDDEN", "Sign in.");
    if (v.status !== "pending") return err(409, "INVALID_STATE", "Already closed.");
    if (body.version !== v.version) return err(409, "VERSION_CONFLICT", "Changed by someone.");
    if (action === "withdraw") {
      if (me.user_id !== v.reviewed_by) return err(403, "FORBIDDEN", "Not yours to withdraw.");
      v.status = "withdrawn";
    } else {
      if (!can(me, "inventory.quality.confirm", r.branch_id))
        return err(403, "FORBIDDEN", "You can't confirm QA here.");
      if ([v.reviewed_by, r.created_by, r.posted_by].includes(me.user_id))
        return err(403, "SELF_APPROVAL", "A second person confirms.");
      if (action === "refuse") {
        if (!body.note?.trim())
          return err(422, "VALIDATION_FAILED", "Say why.", [
            { field: "note", message: "Say why." },
          ]);
        v.status = "refused";
        v.close_note = body.note.trim();
      } else {
        const line = r.lines.find((l) => l.line_no === v.receipt_line_no)!;
        line.undecided_base_quantity -= v.base_quantity;
        if (v.outcome === "release") line.released_base_quantity += v.base_quantity;
        else line.rejected_base_quantity += v.base_quantity;
        v.status = "confirmed";
        v.decision_id = nextId();
      }
      v.closed_by = me.user_id;
      v.closed_by_name = nameOf(me.user_id);
      v.closed_at = new Date().toISOString();
    }
    v.version += 1;
    return HttpResponse.json(v);
  }),

  http.get("*/api/v1/quality-queue", () => HttpResponse.json({ items: [] })),
  http.get("*/api/v1/receiving-exceptions", () => HttpResponse.json({ items: [] })),

  http.get("*/api/v1/goods-receipts/:id/decisions", ({ request, params }) => {
    const me = who(request);
    if (!me || !can(me, "procurement.po.read"))
      return err(403, "FORBIDDEN", "You can't see receipts.");
    return HttpResponse.json({
      items: db.decisions.filter((d) => d.goods_receipt_id === params.id),
    });
  }),

  http.post("*/api/v1/goods-receipts/:id/lines/:lineNo/decisions", async ({ request, params }) => {
    const me = who(request);
    const r = db.receipts.get(params.id as string);
    if (!r) return err(404, "NOT_FOUND", "Receipt not found.");
    if (!me || !can(me, "inventory.quality.release", r.branch_id))
      return err(403, "FORBIDDEN", "You can't release stock here.");
    const line = r.lines.find((l) => l.line_no === Number(params.lineNo));
    if (!line) return err(404, "NOT_FOUND", "Receipt line not found.");
    const body = (await request.json()) as Schemas["QualityDecisionRequest"];
    const key = request.headers.get("Idempotency-Key") ?? "";
    if (key && db.keys.has(key))
      return HttpResponse.json(db.keys.get(key) as Decision, { status: 201 });
    if (r.status !== "posted")
      return err(409, "INVALID_STATE", "Only posted stock is in quarantine.");
    if (r.posted_by === me.user_id)
      return err(403, "SELF_APPROVAL", "Whoever posted a receipt can't release it.");
    if (body.outcome === "hold" && !body.reason?.trim())
      return err(422, "VALIDATION_FAILED", "Give a reason.", [
        { field: "reason", message: "Say why it is held." },
      ]);
    const unit = body.unit_code ?? line.unit_code;
    const factor =
      unit === line.unit_code
        ? line.received_base_quantity / (line.quantity + line.bonus_quantity)
        : 1;
    const base = body.quantity * factor;
    if (base <= 0 || base > line.undecided_base_quantity)
      return err(422, "VALIDATION_FAILED", "Too many.", [
        { field: "quantity", message: "More than is waiting." },
      ]);
    line.undecided_base_quantity -= base;
    if (body.outcome === "release") line.released_base_quantity += base;
    else line.held_base_quantity += base;
    const d: Decision = {
      id: nextId(),
      goods_receipt_id: r.id,
      receipt_line_no: line.line_no,
      branch_id: r.branch_id,
      outcome: body.outcome,
      from_bucket: "quarantine",
      review_id: null,
      bucket: body.outcome === "release" ? "available" : (body.bucket ?? "damaged"),
      quantity: body.quantity,
      unit_code: unit,
      base_quantity: base,
      reason: body.reason ?? null,
      decided_by: me.user_id,
      decided_by_name: nameOf(me.user_id),
      decided_at: new Date().toISOString(),
      posting_id: nextId(),
    };
    db.decisions.push(d);
    if (key) db.keys.set(key, d);
    return HttpResponse.json(d, { status: 201 });
  }),
];

function linesFrom(lines: Schemas["OrderLineRequest"][], supplierId: string) {
  const fields: Array<{ field: string; message: string }> = [];
  const ok: Array<{ item: Item; quantity: number; price: string | null }> = [];
  if (lines.length === 0) fields.push({ field: "lines", message: "Add at least one item." });
  lines.forEach((l, i) => {
    const item = [...db.items.values()].find(
      (x) =>
        x.supplier_id === supplierId &&
        x.sku_id === l.sku_id &&
        x.unit_code === l.unit_code &&
        x.active,
    );
    if (!item)
      fields.push({ field: `lines[${i}].sku_id`, message: "Not an item of this supplier." });
    if (!(l.quantity > 0))
      fields.push({ field: `lines[${i}].quantity`, message: "Enter how many." });
    if (item) ok.push({ item, quantity: l.quantity, price: l.unit_price ?? null });
  });
  return fields.length > 0
    ? { error: err(422, "VALIDATION_FAILED", "Check the items.", fields) }
    : { ok };
}

function checkReceipt(order: Order, body: Schemas["GoodsReceiptRequest"]) {
  if (!["issued", "partially_received"].includes(order.status))
    return err(409, "INVALID_STATE", "This order is not waiting for goods.");
  const fields: Array<{ field: string; message: string }> = [];
  if (!body.supplier_document.trim())
    fields.push({ field: "supplier_document", message: "Enter the delivery note number." });
  body.lines.forEach((l, i) => {
    const ol = order.lines.find((x) => x.line_no === l.order_line_no);
    if (!ol)
      fields.push({ field: `lines[${i}].order_line_no`, message: "Not a line of this order." });
    else if ((l.quantity ?? 0) > ol.outstanding_quantity)
      fields.push({ field: `lines[${i}].quantity`, message: "More than is still to come." });
    if (!l.lot_number.trim())
      fields.push({ field: `lines[${i}].lot_number`, message: "Enter the lot." });
  });
  return fields.length > 0 ? err(422, "VALIDATION_FAILED", "Check the receipt.", fields) : null;
}
