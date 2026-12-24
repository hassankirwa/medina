//! Mock branch payment accounts (plan `finance-revision` F1): each selling branch's own
//! Safaricom till and Gulf account, dummy (`DEMO-…`) until its head or manager sets the real
//! number. Like the API: finance reads every branch's; a head with
//! finance.payment_accounts.manage at a branch reads and changes that branch's, with a
//! reason; a number is never another branch's. The main warehouse sells nothing.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { branches, personas } from "./personas";

type Setting = Schemas["BranchPaymentAccountSettingDto"];
type Change = Schemas["BranchPaymentAccountChangeDto"];

let rows: Setting[] = [];
let history: Change[] = [];

function instructions(kind: string, number: string, paybill: string | null): string {
  return kind === "gulf_bank" && paybill
    ? `Paybill ${paybill}, account ${number}`
    : `Till ${number}`;
}

export function resetPaymentAccounts(): void {
  history = [];
  rows = [branches.mombasa, branches.kisumu].flatMap((b) =>
    (["mpesa_till", "gulf_bank"] as const).map((kind) => {
      const number = `DEMO-${kind === "mpesa_till" ? "TILL" : "GULF"}-${b.code}`;
      const paybill = kind === "gulf_bank" ? "985050" : null;
      return {
        branch_id: b.id,
        branch_code: b.code,
        branch_name: b.name,
        kind,
        label: `${b.name} ${kind === "mpesa_till" ? "till" : "Gulf account"}`,
        number,
        paybill,
        active: true,
        start_date: "2020-01-01",
        demo: true,
        instructions: instructions(kind, number, paybill),
        version: 1,
        editable: false,
        updated_at: "2026-12-24T08:00:00Z",
      };
    }),
  );
}
resetPaymentAccounts();

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

const readsAll = (me: Me) =>
  ["finance.read", "finance.manage", "finance.approve"].some((p) =>
    me.organization_permissions.includes(p),
  );

const manages = (me: Me, branch: string) =>
  me.organization_permissions.includes("finance.payment_accounts.manage") ||
  me.branches.some(
    (b) => b.branch.id === branch && b.permissions.includes("finance.payment_accounts.manage"),
  );

function err(status: number, code: string, message: string, fields?: unknown[]) {
  return HttpResponse.json(
    { code, message, request_id: "mock-payment-accounts", details: fields ? { fields } : {} },
    { status },
  );
}

export const paymentAccountHandlers = [
  http.get("*/api/v1/settings/branch-payment-accounts", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const all = readsAll(me);
    const seen = rows
      .map((r) => ({ ...r, editable: manages(me, r.branch_id) }))
      .filter((r) => all || r.editable);
    if (!all && seen.length === 0)
      return err(403, "FORBIDDEN", "missing permission finance.payment_accounts.manage");
    return HttpResponse.json(seen);
  }),

  http.get("*/api/v1/settings/branch-payment-accounts/history", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branch = new URL(request.url).searchParams.get("branch_id");
    return HttpResponse.json(
      history.filter(
        (h) => (!branch || h.branch_id === branch) && (readsAll(me) || manages(me, h.branch_id)),
      ),
    );
  }),

  http.patch(
    "*/api/v1/settings/branch-payment-accounts/:branch/:kind",
    async ({ request, params }) => {
      const me = who(request);
      if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
      const branch = String(params.branch);
      if (!manages(me, branch))
        return err(403, "FORBIDDEN", "missing permission finance.payment_accounts.manage");
      const row = rows.find((r) => r.branch_id === branch && r.kind === params.kind);
      if (!row) return err(404, "NOT_FOUND", "payment account not found");
      const body = (await request.json()) as Schemas["UpdateBranchPaymentAccountRequest"];
      if (body.expected_version !== row.version)
        return err(409, "VERSION_CONFLICT", "Someone changed it first.");
      const fields: Array<{ field: string; message: string }> = [];
      const number = body.number?.trim().toUpperCase() ?? row.number;
      const digits = row.kind === "gulf_bank" ? /^\d{6,20}$/ : /^\d{5,7}$/;
      if (!digits.test(number) && !/^DEMO[A-Z0-9-]{0,26}$/.test(number))
        fields.push({
          field: "number",
          message:
            row.kind === "gulf_bank"
              ? "a bank account number is 6 to 20 digits (or a DEMO value)"
              : "a till number is 5 to 7 digits (or a DEMO value)",
        });
      if (!body.reason?.trim()) fields.push({ field: "reason", message: "say why" });
      if (fields.length) return err(422, "VALIDATION_FAILED", "Check the fields.", fields);
      if (rows.some((r) => r !== row && r.kind === row.kind && r.number === number))
        return err(409, "DUPLICATE_ACCOUNT_NUMBER", "another branch already has this number");
      const next = {
        label: body.label ?? row.label,
        number,
        active: body.active ?? row.active,
        start_date: body.start_date ?? row.start_date,
      };
      for (const f of ["label", "number", "active", "start_date"] as const) {
        const [a, b] = [String(row[f]), String(next[f])];
        if (a !== b)
          history.unshift({
            branch_id: row.branch_id,
            branch_name: row.branch_name,
            kind: row.kind,
            field: f,
            old_value: a,
            new_value: b,
            reason: body.reason,
            changed_by: me.user_id,
            changed_by_name: me.display_name,
            changed_at: new Date().toISOString(),
          });
      }
      Object.assign(row, next, {
        demo: number.startsWith("DEMO"),
        instructions: instructions(row.kind, number, row.paybill ?? null),
        version: row.version + 1,
        updated_at: new Date().toISOString(),
      });
      return HttpResponse.json({ ...row, editable: true });
    },
  ),

  // A branch's own accounts, as counter staff see them.
  http.get("*/api/v1/finance/payment-accounts", ({ request }) => {
    if (!who(request)) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branch = new URL(request.url).searchParams.get("branch_id");
    return HttpResponse.json(
      rows
        .filter((r) => r.branch_id === branch)
        .map(({ kind, label, number, paybill, active, start_date, demo, instructions }) => ({
          kind,
          label,
          number,
          paybill,
          active,
          start_date,
          demo,
          instructions,
        })),
    );
  }),
];
