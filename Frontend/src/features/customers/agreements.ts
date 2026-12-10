//! Customer price agreements (designs S5a, S5b, S2d; plan `sales-customers` phase 3, BD-52):
//! words, tones, who may do what, and the new-agreement and amendment forms' checks. An
//! agreement is one customer at one selling site over a period; its prices change only through
//! price change requests, so approval, the minimum check and its override are the existing
//! ones (BD-42). The API decides every permission; these only label, hide and explain.

import type { Me, Schemas } from "../../api/client";
import { effectivePermissions } from "../me/access";
import { priceError } from "../products/pricingMath";

export type AgreementStatus = Schemas["AgreementStatusDto"];
export type AgreementSummary = Schemas["PriceAgreementSummaryDto"];
export type Agreement = Schemas["PriceAgreementDto"];
export type AgreementLine = Schemas["AgreementLineDto"];
export type AgreementPendingLine = Schemas["AgreementPendingLineDto"];
export type CustomerPrices = Schemas["CustomerPricesDto"];
export type CustomerUnitPrice = Schemas["CustomerUnitPriceDto"];
export type PriceSource = Schemas["PriceSourceDto"];

export const AGREEMENT_STATUSES: AgreementStatus[] = [
  "active",
  "awaiting_approval",
  "draft",
  "scheduled",
  "expired",
  "not_approved",
];

export const AGREEMENT_STATUS_LABEL: Record<AgreementStatus, string> = {
  draft: "Draft",
  awaiting_approval: "Awaiting approval",
  scheduled: "Approved · starts later",
  active: "Active",
  expired: "Expired",
  not_approved: "Not approved",
};

export const AGREEMENT_STATUS_TONE: Record<AgreementStatus, string> = {
  draft: "bg-line text-ink",
  awaiting_approval: "bg-warning-50 text-warning",
  scheduled: "bg-brand-50 text-brand-700",
  active: "bg-success-50 text-success",
  expired: "bg-line text-ink-subtle",
  not_approved: "bg-danger-50 text-danger",
};

export function isAgreementStatus(v: unknown): v is AgreementStatus {
  return typeof v === "string" && (AGREEMENT_STATUSES as string[]).includes(v);
}

/** "Amendment awaiting approval" for an approved agreement with a request open. */
export function agreementStatusText(a: AgreementSummary): string {
  if (a.open_amendment) return "Amendment awaiting approval";
  return AGREEMENT_STATUS_LABEL[a.status];
}

/** Where the price a customer pays comes from, as the S2d lookup says it. */
export function sourceText(u: Pick<CustomerUnitPrice, "source" | "source_label">): string {
  if (!u.source || !u.source_label) return "No price";
  return u.source === "agreement" ? `Agreement ${u.source_label}` : u.source_label;
}

export interface AgreementAccess {
  /** Read agreements: pricing.manage, pricing.approve or pricing.quote. */
  read: boolean;
  /** Draft agreements and amendments: pricing.manage. */
  manage: boolean;
  /** Decide their requests (never one's own): pricing.approve. */
  approve: boolean;
  /** Minimum, margin and the request history (BD-43). */
  cost: boolean;
}

export function agreementAccess(me: Me): AgreementAccess {
  const p = effectivePermissions(me);
  const manage = p.has("pricing.manage");
  const approve = p.has("pricing.approve");
  return {
    read: manage || approve || p.has("pricing.quote"),
    manage,
    approve,
    cost: manage || approve,
  };
}

/** The step track on S5b: Draft → Submitted → Approved → Active. */
export type AgreementStep = "draft" | "submitted" | "approved" | "active";

export function agreementStep(
  a: Pick<AgreementSummary, "status" | "open_amendment" | "open_change_id">,
  openStatus: Schemas["ProposalStatusDto"] | null | undefined,
): AgreementStep {
  if (a.open_change_id && openStatus)
    return openStatus === "draft" ? "draft" : openStatus === "submitted" ? "submitted" : "approved";
  if (a.status === "draft") return "draft";
  if (a.status === "awaiting_approval") return "submitted";
  if (a.status === "active") return "active";
  return "approved";
}

// ------------------------------------------------------------------- the forms

export interface AgreementLineForm {
  /** A stable key for the row. */
  key: string;
  sku_id: string;
  sku_label: string;
  unit_code: string;
  price: string;
}

export interface AgreementForm {
  customer_id: string;
  branch_id: string;
  valid_from: string;
  valid_to: string;
  reason: string;
  lines: AgreementLineForm[];
}

export interface AmendmentForm {
  effective_from: string;
  reason: string;
  lines: AgreementLineForm[];
}

export type AgreementErrors = Partial<
  Record<"customer_id" | "branch_id" | "valid_from" | "valid_to" | "reason" | "lines", string>
> & { line?: Record<string, string> };

const DATE = /^\d{4}-\d{2}-\d{2}$/;

function addDays(date: string, n: number): string {
  const d = new Date(`${date}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}

function checkLines(lines: AgreementLineForm[], errors: AgreementErrors) {
  if (lines.length === 0) {
    errors.lines = "Add at least one price.";
    return;
  }
  const seen = new Set<string>();
  const line: Record<string, string> = {};
  for (const l of lines) {
    if (!l.sku_id) line[l.key] = "Choose a product.";
    else if (!l.unit_code) line[l.key] = "Choose a unit.";
    else if (seen.has(`${l.sku_id}:${l.unit_code}`))
      line[l.key] = "This product and unit are already in the agreement.";
    else {
      const e = priceError(l.price.trim());
      if (e) line[l.key] = e;
    }
    seen.add(`${l.sku_id}:${l.unit_code}`);
  }
  if (Object.keys(line).length) errors.line = line;
}

function checkReason(reason: string, errors: AgreementErrors) {
  const r = reason.trim();
  if (!r) errors.reason = "Say why this customer gets these prices.";
  else if (r.length > 1000) errors.reason = "Keep the reason under 1,000 characters.";
}

/** A new agreement: a customer, a site, a period from today (at most 366 days ahead), prices. */
export function checkAgreement(f: AgreementForm, today: string): AgreementErrors {
  const errors: AgreementErrors = {};
  if (!f.customer_id) errors.customer_id = "Choose the customer.";
  if (!f.branch_id) errors.branch_id = "Choose the selling site.";
  if (!DATE.test(f.valid_from)) errors.valid_from = "Choose the first day.";
  else if (f.valid_from < today) errors.valid_from = "The agreement can't start in the past.";
  else if (f.valid_from > addDays(today, 366))
    errors.valid_from = "Start within a year from today.";
  if (!DATE.test(f.valid_to)) errors.valid_to = "Choose the last day.";
  else if (DATE.test(f.valid_from) && f.valid_to < f.valid_from)
    errors.valid_to = "The last day is before the first.";
  checkReason(f.reason, errors);
  checkLines(f.lines, errors);
  return errors;
}

/** An amendment: from today or later, inside the agreement's period. */
export function checkAmendment(
  f: AmendmentForm,
  period: { valid_from: string; valid_to: string },
  today: string,
): AgreementErrors {
  const errors: AgreementErrors = {};
  const from = f.effective_from;
  if (!DATE.test(from)) errors.valid_from = "Choose when the new prices start.";
  else if (from < today) errors.valid_from = "New prices can't start in the past.";
  else if (from < period.valid_from) errors.valid_from = "That is before the agreement starts.";
  else if (from > period.valid_to) errors.valid_from = "That is after the agreement ends.";
  checkReason(f.reason, errors);
  checkLines(f.lines, errors);
  return errors;
}

export function hasErrors(e: AgreementErrors): boolean {
  return Object.keys(e).some((k) =>
    k === "line" ? Object.keys(e.line ?? {}).length > 0 : !!e[k as keyof AgreementErrors],
  );
}

export function agreementBody(f: AgreementForm): Schemas["PriceAgreementRequest"] {
  return {
    customer_id: f.customer_id,
    branch_id: f.branch_id,
    valid_from: f.valid_from,
    valid_to: f.valid_to,
    reason: f.reason.trim(),
    lines: f.lines.map((l) => ({
      sku_id: l.sku_id,
      unit_code: l.unit_code,
      price: l.price.trim(),
    })),
  };
}

export function amendmentBody(f: AmendmentForm): Schemas["PriceAgreementAmendment"] {
  return {
    effective_from: f.effective_from,
    reason: f.reason.trim(),
    lines: f.lines.map((l) => ({
      sku_id: l.sku_id,
      unit_code: l.unit_code,
      price: l.price.trim(),
    })),
  };
}

/** The API's field paths (`lines[2].price`) onto the form's rows. */
export function apiAgreementErrors(
  fields: Array<{ field: string; message: string }>,
  lines: AgreementLineForm[],
): AgreementErrors {
  const errors: AgreementErrors = {};
  for (const { field, message } of fields) {
    const m = /^lines\[(\d+)\]/.exec(field);
    if (m) {
      const key = lines[Number(m[1])]?.key;
      if (key) errors.line = { ...errors.line, [key]: message };
      continue;
    }
    const f = field === "effective_from" ? "valid_from" : field;
    if (["customer_id", "branch_id", "valid_from", "valid_to", "reason", "lines"].includes(f))
      errors[f as Exclude<keyof AgreementErrors, "line">] = message;
  }
  return errors;
}

export const AGREEMENT_ERROR: Record<string, string> = {
  AGREEMENT_OVERLAPS:
    "This customer already has an agreement at that site for part of this period. Amend that one, or choose other dates.",
  AGREEMENT_ENDED: "The agreement ends before these prices would start.",
  PRICING_SETTINGS_NOT_APPROVED: "Pricing settings aren't approved yet, so no prices can be set.",
  INVALID_STATE: "A request is already open on this agreement. Decide or withdraw it first.",
  SELF_APPROVAL: "You created this. Another approver must decide.",
  VERSION_CONFLICT: "Someone changed this request. Reload to see their changes.",
  FORBIDDEN: "Your roles don't allow this.",
};
