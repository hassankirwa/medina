//! Credit profile in mock mode (plan `finance` phase 8.6-8.7; design F10b): exposure from the
//! customers mock's credit summary (the ledger's balance for a ledger customer), payment
//! behaviour, the rule states the last daily run found, the suggested limit and the status
//! history the customers mock keeps. Lakeview Chemists is the auto-held customer: its cheque
//! RCP-2026-00003 bounced on 09 Dec and the `bounced_cheque` rule held it; a broken promise
//! (the collections mock's) adds a warning. Behaviour figures are made up.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { creditOf, mockCustomer, mockStatusChanges } from "./customers";
import { customerPayments } from "./financePayments";
import { effectiveCreditControl } from "./financeSettings";
import { personas } from "./personas";

type Promise_ = Schemas["PromiseDto"];

let promiseOf: (customerId: string) => Promise_ | null = () => null;

/** The collections mock registers how a customer's current promise is read. */
export function readPromisesFrom(fn: (customerId: string) => Promise_ | null): void {
  promiseOf = fn;
}

const TERMS: Record<string, number | null> = {
  cash: null,
  days7: 7,
  days14: 14,
  days30: 30,
  days60: 60,
};

/** Today in Nairobi (UTC+3 all year). */
const today = () => new Date(Date.now() + 3 * 3_600_000).toISOString().slice(0, 10);

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const reads = (me: Me) =>
  me.organization_permissions.includes("finance.read") ||
  me.organization_permissions.includes("finance.manage");

function err(status: number, code: string, message: string) {
  return HttpResponse.json({ code, message, request_id: "mock-credit", details: {} }, { status });
}

/** What the rules found at the last run (06:00 Nairobi today). */
function rules(
  customer: Schemas["CustomerDto"],
  promise: Promise_ | null,
): Schemas["RuleStateDto"] {
  const setting = effectiveCreditControl();
  const asOf = today();
  const holds: Schemas["FindingDto"][] = [];
  const warnings: Schemas["FindingDto"][] = [];
  const exempt = (setting?.exempt ?? []).some((x) => x.customer_id === customer.id);
  if (!exempt && customer.code === "CUS-00131" && setting?.bounced_cheque.mode !== "off") {
    const f = {
      rule: "bounced_cheque",
      mode: setting?.bounced_cheque.mode ?? "hold",
      key: "bounced:rcp-2026-00003",
      text: "Cheque RCP-2026-00003 (9,500.00) bounced on 09 Dec 2026",
    };
    (f.mode === "hold" ? holds : warnings).push(f);
  }
  if (!exempt && promise?.status === "broken" && setting?.broken_promise.mode !== "off") {
    const f = {
      rule: "broken_promise",
      mode: setting?.broken_promise.mode ?? "warn",
      key: `promise:${promise.id}`,
      text: `Promised ${promise.amount} by ${promise.due_on}; paid ${promise.paid}`,
    };
    (f.mode === "hold" ? holds : warnings).push(f);
  }
  return {
    as_of: asOf,
    evaluated_at: `${asOf}T03:00:00Z`,
    exempt,
    holds,
    warnings,
    waived: [],
  };
}

function profile(c: Schemas["CustomerDto"], me: Me): Schemas["CreditProfileDto"] {
  const terms = TERMS[c.payment_terms] ?? null;
  const promise = promiseOf(c.id);
  const paid = customerPayments(c.id)[0];
  const lakeview = c.code === "CUS-00131";
  const behaviour: Schemas["PaymentBehaviourDto"] = lakeview
    ? {
        average_days_to_pay: "58",
        invoiced: "460800.00",
        invoices_due: 17,
        paid_late: 9,
        months_of_history: 12,
        terms_days: terms,
        oldest_overdue: null,
        last_payment: {
          id: "rcp-2026-00003",
          document: "RCP-2026-00003",
          method: "cheque",
          amount: "9500.00",
          date: "2026-12-04",
          bounced_at: "2026-12-09",
        },
        promise,
      }
    : {
        average_days_to_pay: paid ? "9" : null,
        invoiced: "0.00",
        invoices_due: paid ? 1 : 0,
        paid_late: 0,
        months_of_history: 2,
        terms_days: terms,
        oldest_overdue: null,
        last_payment: paid
          ? {
              id: paid.code,
              document: paid.code,
              method: "mpesa",
              amount: paid.amount,
              date: paid.date,
              bounced_at: null,
            }
          : null,
        promise,
      };
  const suggestion: Schemas["SuggestionDto"] =
    terms == null
      ? { kind: "cash_customer" }
      : lakeview
        ? { kind: "limit", amount: "40000.00", slow_payer: true }
        : { kind: "not_enough_history", months: behaviour.months_of_history };
  return {
    as_of: today(),
    customer_id: c.id,
    customer_code: c.code,
    customer_name: c.name,
    home_branch_id: c.home_branch_id ?? null,
    home_branch_name: c.home_branch_name ?? null,
    status: c.status,
    status_reason: c.status_reason ?? null,
    status_source: c.status_source,
    exposure: creditOf(c, me),
    behaviour,
    rules: rules(c, promise),
    suggestion,
    history: mockStatusChanges(c.id).slice(0, 20),
  };
}

export const financeCreditHandlers = [
  http.get("*/api/v1/finance/receivables/customers/:id/credit-profile", ({ request, params }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!reads(me)) return err(403, "FORBIDDEN", "finance.read is required");
    const c = mockCustomer(String(params.id));
    if (!c) return err(404, "NOT_FOUND", "customer not found");
    return HttpResponse.json(profile(c, me));
  }),
];
