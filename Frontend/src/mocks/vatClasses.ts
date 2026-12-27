//! Products' VAT classes in the mock (finance F4): propose (finance.manage), approve or reject
//! (finance.approve, never one's own), withdraw (the proposer); products without an approved
//! class; and a month's sales by VAT class (fixed sample figures).

import { http, HttpResponse } from "msw";
import type { Schemas } from "../api/client";
import { orderPersona } from "./salesOrders";

type VatClass = Schemas["VatClassDto"];

const PRODUCTS = [
  { id: "5b000000-0000-4000-8000-000000000001", name: "Amoxicillin 500 mg capsules" },
  { id: "5b000000-0000-4000-8000-000000000002", name: "Paracetamol 500 mg tablets" },
  { id: "5b000000-0000-4000-8000-000000000003", name: "Examination gloves, medium" },
];

const LABEL: Record<string, string> = {
  exempt: "Exempt",
  zero_rated: "Zero-rated",
  standard: "Standard",
};

let classes: VatClass[] = [];

export function resetVatClasses(): void {
  classes = [];
}

function fail(status: number, code: string, message: string, fields?: Record<string, string>) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: "mock-vat-classes",
      details: fields
        ? { fields: Object.entries(fields).map(([field, m]) => ({ field, message: m })) }
        : {},
    },
    { status },
  );
}

const has = (perms: string[], p: string) => perms.includes(p);
const today = () => new Date().toISOString().slice(0, 10);

export const vatClassHandlers = [
  http.get("*/api/v1/finance/vat-classes/unclassified", ({ request }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    return HttpResponse.json(
      PRODUCTS.filter(
        (p) => !classes.some((c) => c.product_id === p.id && c.status === "approved"),
      ).map((p) => ({
        product_id: p.id,
        product_name: p.name,
        proposed:
          classes.find((c) => c.product_id === p.id && c.status === "proposed")?.vat_class ?? null,
      })),
    );
  }),

  http.get("*/api/v1/finance/vat-classes", ({ request }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const status = new URL(request.url).searchParams.get("status");
    return HttpResponse.json(classes.filter((c) => !status || c.status === status));
  }),

  http.post("*/api/v1/finance/vat-classes", async ({ request }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    if (!has(me.organization_permissions, "finance.manage"))
      return fail(403, "FORBIDDEN", "missing permission finance.manage");
    const body = (await request.json()) as Schemas["ProposeVatClassesRequest"];
    const made: VatClass[] = [];
    for (const [i, p] of body.proposals.entries()) {
      const product = PRODUCTS.find((x) => x.id === p.product_id);
      if (!product) return fail(404, "NOT_FOUND", "product not found");
      if (!/^\d{4,10}$/.test(p.hs_code.replace(/[.\s]/g, "")))
        return fail(422, "VALIDATION_FAILED", "invalid", {
          [`proposals[${i}].hs_code`]: "4 to 10 digits",
        });
      if (!p.reason.trim())
        return fail(422, "VALIDATION_FAILED", "invalid", {
          [`proposals[${i}].reason`]: "is required",
        });
      if (classes.some((c) => c.product_id === p.product_id && c.status === "proposed"))
        return fail(409, "VAT_CLASS_PENDING", "a class already waits for a decision");
      made.push({
        id: crypto.randomUUID(),
        product_id: product.id,
        product_name: product.name,
        vat_class: p.vat_class,
        vat_class_label: LABEL[p.vat_class] ?? p.vat_class,
        hs_code: p.hs_code.replace(/[.\s]/g, ""),
        kra_item_code: p.kra_item_code ?? null,
        reason: p.reason.trim(),
        valid_from: p.valid_from ?? today(),
        status: "proposed",
        proposed_by: me.user_id,
        proposed_by_name: me.display_name,
        proposed_at: new Date().toISOString(),
        decided_at: null,
        decided_by: null,
        decided_by_name: null,
        decision_note: null,
        version: 1,
      });
    }
    classes.unshift(...made);
    return HttpResponse.json(made, { status: 201 });
  }),

  http.post("*/api/v1/finance/vat-classes/:id/decision", async ({ request, params }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const c = classes.find((x) => x.id === params.id);
    if (!c) return fail(404, "NOT_FOUND", "VAT class not found");
    const b = (await request.json()) as Schemas["DecideVatClassRequest"];
    if (b.expected_version !== c.version) return fail(409, "VERSION_CONFLICT", "changed");
    if (c.status !== "proposed") return fail(409, "VAT_CLASS_DECIDED", "already decided");
    if (b.action === "withdraw") {
      if (c.proposed_by !== me.user_id)
        return fail(403, "FORBIDDEN", "only the proposer withdraws");
    } else {
      if (!has(me.organization_permissions, "finance.approve"))
        return fail(403, "FORBIDDEN", "missing permission finance.approve");
      if (c.proposed_by === me.user_id)
        return fail(409, "SELF_APPROVAL", "someone else decides your proposal");
      if (b.action === "reject" && !b.note?.trim())
        return fail(422, "VALIDATION_FAILED", "invalid", { note: "is required" });
    }
    Object.assign(c, {
      status:
        b.action === "approve" ? "approved" : b.action === "reject" ? "rejected" : "withdrawn",
      decided_at: new Date().toISOString(),
      decided_by: me.user_id,
      decided_by_name: me.display_name,
      decision_note: b.note?.trim() || null,
      version: c.version + 1,
    });
    return HttpResponse.json(c);
  }),

  http.get("*/api/v1/finance/reports/sales-by-vat-class", ({ request }) => {
    const me = orderPersona(request);
    if (!me) return fail(401, "UNAUTHENTICATED", "Sign in again.");
    const month = new URL(request.url).searchParams.get("month") ?? "";
    if (!/^\d{4}-\d{2}$/.test(month))
      return fail(422, "VALIDATION_FAILED", "invalid", { month: "YYYY-MM" });
    return HttpResponse.json({
      from: `${month}-01`,
      to: `${month}-28`,
      rows: [
        {
          tax_kind: "standard",
          label: "Standard",
          lines: 42,
          net: "120000.00",
          vat: "19200.00",
          gross: "139200.00",
        },
        {
          tax_kind: "zero_rated",
          label: "Zero-rated",
          lines: 3,
          net: "4500.00",
          vat: "0.00",
          gross: "4500.00",
        },
        {
          tax_kind: "exempt",
          label: "Exempt",
          lines: 118,
          net: "386000.00",
          vat: "0.00",
          gross: "386000.00",
        },
      ],
    });
  }),
];
