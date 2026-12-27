//! Credit control words and rules the screens share (plan `finance` phase 8; designs F10b, F11,
//! F11p, F12): who works collections and write-offs, rule, promise and write-off labels, and
//! the checks a promise, a note, a write-off request and the settings run before they are sent.
//! Amounts stay decimal strings; they are compared in cents, never as floats.

import type { Me, Schemas } from "../../../api/client";
import { effectivePermissions } from "../../me/access";
import { cents } from "../receipts/payments";

export type CreditProfile = Schemas["CreditProfileDto"];
export type Finding = Schemas["FindingDto"];
export type RuleMode = Schemas["RuleModeDto"];
export type WorklistRow = Schemas["WorklistRowDto"];
export type PaymentPromise = Schemas["PromiseDto"];
export type PromiseStatus = Schemas["PromiseStatusDto"];
export type CollectionNote = Schemas["CollectionNoteDto"];
export type OverdueBand = Schemas["OverdueBandDto"];
export type WriteOff = Schemas["WriteOffDto"];
export type WriteOffStatus = Schemas["WriteOffStatusDto"];
export type WriteOffStep = Schemas["WriteOffStepDto"];
export type CreditControlValue = Schemas["CreditControlValueDto"];

export interface CreditControlAccess {
  /** The credit profile, write-offs and their evidence: finance readers. */
  read: boolean;
  /** Log collection calls, promises and notes; assign: finance, telesales, supervisors. */
  collect: boolean;
  /** The worklist: collectors and finance readers. */
  worklist: boolean;
  /** Request, withdraw and reverse a write-off; add evidence: finance. */
  writeOff: boolean;
  /** Approve or reject a write-off (never one's own): the director. */
  approve: boolean;
}

export function creditControlAccess(me: Me): CreditControlAccess {
  const p = effectivePermissions(me);
  const manage = p.has("finance.manage");
  const read = manage || p.has("finance.read");
  const collect = p.has("finance.collections");
  return {
    read,
    collect,
    worklist: collect || read,
    writeOff: manage,
    approve: p.has("finance.approve"),
  };
}

// ------------------------------------------------------------------- rules

export const RULES = ["overdue", "over_limit", "bounced_cheque", "broken_promise"] as const;
export type RuleKey = (typeof RULES)[number];

export const RULE_LABEL: Record<RuleKey, string> = {
  overdue: "Invoice overdue",
  over_limit: "Used above the limit",
  bounced_cheque: "Cheque bounced",
  broken_promise: "Promise to pay broken",
};

export const MODE_LABEL: Record<RuleMode, string> = {
  off: "Off",
  warn: "Warn",
  hold: "Hold",
};

/** One line per rule as the setting words it: "Any invoice more than 60 days overdue". */
export function ruleText(rule: RuleKey, v: CreditControlValue): string {
  switch (rule) {
    case "overdue":
      return `Any invoice more than ${v.overdue.days} days overdue (ignoring under KES ${v.overdue.ignore_under})`;
    case "over_limit":
      return `Used above ${v.over_limit.percent}% of the limit`;
    case "bounced_cheque":
      return `A cheque bounced in the last ${v.bounced_cheque.days} days`;
    case "broken_promise":
      return "A promise to pay broken";
  }
}

export interface RuleNow {
  rule: RuleKey;
  /** What the rules job found, else null: nothing found. */
  finding: Finding | null;
  /** fired (held), warned, waived (grace after a person's release), clear. */
  state: "fired" | "warned" | "waived" | "clear";
}

/** The rule states table (F10b "Now" column): every rule, what the last run found. */
export function ruleStates(rules: CreditProfile["rules"]): RuleNow[] {
  return RULES.map((rule) => {
    const hold = rules?.holds.find((f) => f.rule === rule);
    if (hold) return { rule, finding: hold, state: "fired" };
    const warn = rules?.warnings.find((f) => f.rule === rule);
    if (warn) return { rule, finding: warn, state: "warned" };
    const waived = rules?.waived.find((f) => f.rule === rule);
    if (waived) return { rule, finding: waived, state: "waived" };
    return { rule, finding: null, state: "clear" };
  });
}

export const RULE_STATE_LABEL: Record<RuleNow["state"], string> = {
  fired: "Fired",
  warned: "Warning",
  waived: "Waived (grace)",
  clear: "Clear",
};

export const RULE_STATE_TONE: Record<RuleNow["state"], string> = {
  fired: "bg-danger-50 text-danger",
  warned: "bg-warning-50 text-warning",
  waived: "bg-line/60 text-ink-muted",
  clear: "bg-success-50 text-success",
};

/** How the suggested limit reads (F10b). */
export function suggestionText(s: CreditProfile["suggestion"]): string {
  if (!s) return "No suggestion yet: the rules have not run for this customer.";
  if (s.kind === "cash_customer") return "Cash customer: no credit is suggested.";
  if (s.kind === "not_enough_history")
    return `Not enough history: ${s.months ?? 0} month${s.months === 1 ? "" : "s"} of invoices, at least 3 needed.`;
  return s.slow_payer
    ? "Lowered one step: the customer pays later than terms + grace days."
    : "From average monthly invoicing, terms and cover, rounded up.";
}

export const SOURCE_LABEL: Record<string, string> = {
  person: "Person",
  credit_rule: "Credit rule",
};

export const STATUS_WORD: Record<string, string> = {
  active: "Active",
  on_hold: "On hold",
  blocked: "Blocked",
};

/** "Auto-hold" when the credit rules put the customer on hold. */
export function isAutoHold(c: { status: string; status_source?: string | null }): boolean {
  return c.status === "on_hold" && c.status_source === "credit_rule";
}

// ------------------------------------------------------------------- promises

export const PROMISE_STATUS_LABEL: Record<PromiseStatus, string> = {
  open: "Promise open",
  kept: "Promise kept",
  partly_kept: "Partly kept",
  broken: "Promise broken",
  superseded: "Replaced",
};

export const PROMISE_STATUS_TONE: Record<PromiseStatus, string> = {
  open: "bg-brand-50 text-brand-700",
  kept: "bg-success-50 text-success",
  partly_kept: "bg-warning-50 text-warning",
  broken: "bg-danger-50 text-danger",
  superseded: "bg-line/60 text-ink-muted",
};

export const BANDS: Array<[OverdueBand, string]> = [
  ["1_30", "1–30 days"],
  ["31_60", "31–60 days"],
  ["61_90", "61–90 days"],
  ["over_90", "Over 90 days"],
];

export function isBand(v: unknown): v is OverdueBand {
  return typeof v === "string" && BANDS.some(([b]) => b === v);
}

const MONEY = /^\d{1,12}(\.\d{1,2})?$/;

/** "12,400.5" → "12400.50"; "" when it isn't an amount. */
export function cleanMoney(v: string): string {
  const t = v.replace(/[,\s]/g, "").replace(/^KES/i, "");
  if (!MONEY.test(t)) return "";
  const [i, f = ""] = t.split(".");
  return `${BigInt(i!)}.${(f + "00").slice(0, 2)}`;
}

export function addDays(day: string, n: number): string {
  const d = new Date(`${day}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}

/** The longest a promise may run (rule 6). */
export const PROMISE_DAYS = 30;

export interface PromiseForm {
  amount: string;
  due_on: string;
  note: string;
}
export type PromiseErrors = Partial<Record<keyof PromiseForm, string>>;

export function checkPromise(f: PromiseForm, today: string): PromiseErrors {
  const e: PromiseErrors = {};
  const a = cleanMoney(f.amount);
  if (!f.amount.trim()) e.amount = "Enter the amount promised.";
  else if (!a || cents(a) <= 0n) e.amount = "Enter an amount above 0.00.";
  if (!f.due_on) e.due_on = "Choose the date.";
  else if (f.due_on < today) e.due_on = "The date can't be in the past.";
  else if (f.due_on > addDays(today, PROMISE_DAYS))
    e.due_on = `At most ${PROMISE_DAYS} days ahead (${addDays(today, PROMISE_DAYS)}).`;
  return e;
}

// ------------------------------------------------------------------- write-offs

export const WRITE_OFF_STATUS_LABEL: Record<WriteOffStatus, string> = {
  requested: "Awaiting approval",
  posted: "Posted",
  rejected: "Rejected",
  withdrawn: "Withdrawn",
  reversed: "Reversed",
};

export const WRITE_OFF_STATUS_TONE: Record<WriteOffStatus, string> = {
  requested: "bg-warning-50 text-warning",
  posted: "bg-success-50 text-success",
  rejected: "bg-danger-50 text-danger",
  withdrawn: "bg-line/60 text-ink-muted",
  reversed: "bg-line/60 text-ink-muted",
};

export const WRITE_OFF_STATUSES: WriteOffStatus[] = [
  "requested",
  "posted",
  "rejected",
  "withdrawn",
  "reversed",
];

export function isWriteOffStatus(v: unknown): v is WriteOffStatus {
  return typeof v === "string" && (WRITE_OFF_STATUSES as string[]).includes(v);
}

export const EVIDENCE_MAX_FILES = 5;
export const EVIDENCE_MAX_BYTES = 10 * 1024 * 1024;
const EVIDENCE_TYPES = ["application/pdf", "image/jpeg", "image/png"];
const EVIDENCE_EXT = /\.(pdf|jpe?g|png)$/i;

/** Why a file can't be evidence, or null: PDF, JPEG or PNG up to 10 MiB. */
export function evidenceProblem(file: { name: string; size: number; type: string }): string | null {
  if (!EVIDENCE_TYPES.includes(file.type) && !EVIDENCE_EXT.test(file.name))
    return `${file.name}: only PDF, JPG or PNG.`;
  if (file.size > EVIDENCE_MAX_BYTES) return `${file.name}: larger than 10 MB.`;
  if (file.size === 0) return `${file.name}: the file is empty.`;
  return null;
}

export interface WriteOffLineForm {
  line_id: string;
  document: string;
  balance_due: string;
  picked: boolean;
  amount: string;
}

export interface WriteOffErrors {
  customer?: string;
  lines?: string;
  reason?: string;
  evidence?: string;
  /** By line id. */
  amounts: Record<string, string>;
}

export function checkWriteOff(f: {
  customer: boolean;
  lines: WriteOffLineForm[];
  reason: string;
  files: File[] | { name: string; size: number; type: string }[];
}): WriteOffErrors {
  const e: WriteOffErrors = { amounts: {} };
  if (!f.customer) e.customer = "Choose the customer.";
  const picked = f.lines.filter((l) => l.picked);
  if (f.customer && picked.length === 0) e.lines = "Tick at least one open invoice.";
  for (const l of picked) {
    const a = cleanMoney(l.amount);
    if (!a || cents(a) <= 0n) e.amounts[l.line_id] = "Enter an amount above 0.00.";
    else if (cents(a) > cents(l.balance_due))
      e.amounts[l.line_id] = `At most the balance due, ${l.balance_due}.`;
  }
  if (!f.reason.trim()) e.reason = "Say why the debt can't be collected.";
  if (f.files.length > EVIDENCE_MAX_FILES) e.evidence = `At most ${EVIDENCE_MAX_FILES} files.`;
  else {
    const bad = f.files.map(evidenceProblem).find(Boolean);
    if (bad) e.evidence = bad;
  }
  return e;
}

export function hasErrors(e: WriteOffErrors): boolean {
  return Boolean(e.customer || e.lines || e.reason || e.evidence || Object.keys(e.amounts).length);
}

/** Total of the ticked lines in cents. */
export function writeOffTotal(lines: WriteOffLineForm[]): bigint {
  return lines
    .filter((l) => l.picked)
    .reduce((t, l) => t + (cleanMoney(l.amount) ? cents(cleanMoney(l.amount)) : 0n), 0n);
}

/** The maker never decides their own write-off. */
export function writeOffDecision(
  w: Pick<WriteOff, "status" | "requested_by">,
  userId: string,
): { allowed: boolean; reason: string } {
  if (w.status !== "requested")
    return { allowed: false, reason: "Only a write-off awaiting approval can be decided." };
  if (w.requested_by === userId)
    return { allowed: false, reason: "You created this. Another approver must decide." };
  return { allowed: true, reason: "" };
}

// ------------------------------------------------------------------- settings

export const SAMPLE_CREDIT_CONTROL: CreditControlValue = {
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
  balance_approver_must_differ: false,
  cash_refund_limit: null,
};

const whole = (n: number, lo: number, hi: number) => Number.isInteger(n) && n >= lo && n <= hi;

/** The form's checks, keyed like the API's fields (`value.overdue.days`). */
export function checkCreditControl(v: CreditControlValue): Record<string, string> {
  const e: Record<string, string> = {};
  if (!whole(v.overdue.days, 1, 365)) e["value.overdue.days"] = "1 to 365 days.";
  if (!cleanMoney(v.overdue.ignore_under)) e["value.overdue.ignore_under"] = "Enter an amount.";
  if (v.cash_refund_limit && !cleanMoney(v.cash_refund_limit))
    e["value.cash_refund_limit"] = "Enter an amount, or leave it empty.";
  if (!whole(v.over_limit.percent, 50, 500)) e["value.over_limit.percent"] = "50 to 500 percent.";
  if (!whole(v.bounced_cheque.days, 1, 365)) e["value.bounced_cheque.days"] = "1 to 365 days.";
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(v.run_at)) e["value.run_at"] = "A time such as 06:00.";
  if (!whole(v.release_grace_days, 0, 90)) e["value.release_grace_days"] = "0 to 90 days.";
  if (!whole(v.relief_years ?? 3, 1, 10)) e["value.relief_years"] = "1 to 10 years.";
  const s = v.suggested_limit;
  if (!whole(s.months, 1, 36)) e["value.suggested_limit.months"] = "1 to 36 months.";
  if (!whole(s.min_months, 1, 36) || s.min_months > s.months)
    e["value.suggested_limit.min_months"] = "1 to 36, and no more than the months looked at.";
  if (!/^[123](\.\d{1,2})?$/.test(s.cover.trim()) || cents(s.cover.trim()) > 300n)
    e["value.suggested_limit.cover"] = "1 to 3, such as 1.2.";
  if (!cleanMoney(s.round_to) || cents(cleanMoney(s.round_to)) <= 0n)
    e["value.suggested_limit.round_to"] = "Enter an amount above 0.00.";
  if (!whole(s.slow_days, 0, 180)) e["value.suggested_limit.slow_days"] = "0 to 180 days.";
  (v.exempt ?? []).forEach((x, i) => {
    if (!x.reason.trim()) e[`value.exempt[${i}].reason`] = "Say why this customer is exempt.";
  });
  return e;
}

export const VAT_LABEL: Record<CreditControlValue["write_off_vat"], string> = {
  gross: "Full amount to bad debts",
  claim_relief: "Full amount, then claim the VAT back (relief)",
};

export const CREDIT_ERROR: Record<string, string> = {
  FORBIDDEN: "Your roles don't allow this.",
  SELF_APPROVAL: "You created this. Another approver must decide.",
  VERSION_CONFLICT: "This changed since you opened it. Reload to see the latest.",
  PERIOD_CLOSED: "That month is closed. Choose a date in an open month.",
  AMOUNT_OVER_DUE: "An amount is more than the invoice's balance due. Reload and check.",
  VAT_RELIEF_OFF:
    "The credit control setting doesn't claim VAT relief. Ask for write-off VAT to claim relief first.",
  VAT_RELIEF_LIVE:
    "This write-off has a VAT relief claim in progress or refunded. Finish that claim first.",
  RELIEF_NOT_DUE: "The invoices aren't old enough for relief on age yet.",
  RELIEF_EVIDENCE_REQUIRED: "Add the evidence of insolvency to the write-off first.",
  NO_VAT_TO_RELIEVE: "The invoices written off carry no VAT.",
  VAT_RELIEF_ACCOUNTS: "An account or journal for VAT relief is missing. Check the chart.",
  EVIDENCE_LIMIT: "At most 5 files of evidence.",
  INVALID_STATE: "This write-off has already moved on. Reload to see where it is.",
  CALL_IN_PROGRESS: "You are already on a call. End it before logging another.",
};

// ------------------------------------------------------------------- VAT relief (G4)

export type VatReliefStatus = Schemas["VatReliefStatusDto"];

export const RELIEF_STATUS_LABEL: Record<VatReliefStatus, string> = {
  requested: "Awaiting approval",
  claimed: "Claimed",
  rejected: "Rejected",
  withdrawn: "Withdrawn",
  refunded: "Refunded by KRA",
  refused: "Refused by KRA",
};

export const RELIEF_STATUS_TONE: Record<VatReliefStatus, string> = {
  requested: "bg-warning-50 text-warning",
  claimed: "bg-info-50 text-brand-700",
  rejected: "bg-danger-50 text-danger",
  withdrawn: "bg-line/60 text-ink-muted",
  refunded: "bg-success-50 text-success",
  refused: "bg-danger-50 text-danger",
};

export const RELIEF_GROUND_LABEL: Record<Schemas["ReliefGroundDto"], string> = {
  age: "The invoices are old enough",
  insolvency: "The customer is insolvent",
};

/** A live claim blocks another one and the write-off's reversal. */
export const reliefLive = (s: VatReliefStatus) =>
  s === "requested" || s === "claimed" || s === "refunded";
