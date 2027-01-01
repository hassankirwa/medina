//! Mock members for User Administration: the personas, a few made-up invited people, and
//! whoever an employee import invited. Asking for an email leaves it "pending" for one list
//! call, then "sent", as the worker would.

import { http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { importedPeople } from "./employeeImports";
import { branches, personas } from "./personas";

type Member = Schemas["MemberDto"];
type Email = NonNullable<Member["login_email"]>;

const T = "2026-12-29T08:00:00Z";
const ROLE_NAMES: Record<string, string> = {
  super_admin: "Super administrator",
  system_admin: "System administrator",
  telesales_agent: "Telesales agent",
  sales_clerk: "Sales clerk",
  sales_supervisor: "Sales supervisor",
  director: "Director",
  finance_officer: "Finance officer",
  auditor: "Auditor",
  branch_manager: "Head of branch",
  procurement_officer: "Procurement officer",
  warehouse_operator: "Warehouse operator",
  receiving_verifier: "Receiving verifier",
};

let emails = new Map<string, Email>();

const email = (purpose: Email["purpose"], rest: Partial<Email> = {}): Email => ({
  purpose,
  status: "sent",
  error: null,
  requested_at: T,
  finished_at: T,
  ...rest,
});

export function resetUsers(): void {
  emails = new Map([
    ["invited@example.test", email("invitation")],
    [
      "bounced@example.test",
      email("invitation", {
        status: "failed",
        error: "the login server could not send the email; check its mail settings",
      }),
    ],
  ]);
}
resetUsers();

function member(n: number, m: Partial<Member> & Pick<Member, "email" | "display_name">): Member {
  return {
    user_id: `00000000-0000-4000-8000-0000000c${String(n).padStart(4, "0")}`,
    user_status: "invited",
    membership_status: "active",
    linked: false,
    roles: ["telesales_agent"],
    all_branches: false,
    branch_ids: [branches.main.id],
    version: 1,
    created_at: T,
    login_email: emails.get(m.email) ?? null,
    ...m,
  };
}

function people(): Member[] {
  const signedIn = personas.flatMap((p, n) =>
    "error" in p.me
      ? []
      : [
          member(n, {
            user_id: p.me.user_id,
            email: p.email,
            display_name: p.name,
            user_status: "active",
            linked: true,
            roles: p.me.roles,
            all_branches: p.me.all_branches,
            branch_ids: p.me.all_branches ? [] : p.me.branches.map((b) => b.branch.id),
          }),
        ],
  );
  return [
    ...signedIn,
    member(100, { email: "invited@example.test", display_name: "Synthetic Invited" }),
    member(101, {
      email: "bounced@example.test",
      display_name: "Synthetic Bounced",
      roles: ["sales_clerk"],
    }),
    member(102, {
      email: "suspended@example.test",
      display_name: "Synthetic Suspended",
      user_status: "active",
      linked: true,
      membership_status: "suspended",
    }),
    ...importedPeople().map((p, n) =>
      member(200 + n, {
        email: p.email,
        display_name: p.name,
        login_email: emails.get(p.email) ?? email("invitation"),
      }),
    ),
  ];
}

function fail(status: number, code: string, message: string) {
  return HttpResponse.json(
    { code, message, request_id: "mock", details: { fields: [] } },
    { status },
  );
}

function allowed(request: Request, perm: string): boolean {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  const me: Me | null = p && !("error" in p.me) ? p.me : null;
  return !!me?.organization_permissions.includes(perm);
}

export const userHandlers = [
  http.get("*/api/v1/roles", ({ request }) =>
    allowed(request, "identity.user.read")
      ? HttpResponse.json(
          Object.entries(ROLE_NAMES).map(([code, name]) => ({
            code,
            name,
            description: name,
            permissions: [],
          })),
        )
      : fail(403, "FORBIDDEN", "You can't see roles."),
  ),

  http.get("*/api/v1/users", ({ request }) => {
    if (!allowed(request, "identity.user.read")) {
      return fail(403, "FORBIDDEN", "You can't see users.");
    }
    const items = people();
    for (const [to, e] of emails) {
      if (e.status === "pending") {
        emails.set(to, { ...e, status: "sent", finished_at: new Date().toISOString() });
      }
    }
    return HttpResponse.json({ items, login_emails_enabled: true, next_cursor: null });
  }),

  http.post("*/api/v1/users/:id/login-email", ({ request, params }) => {
    if (!allowed(request, "identity.user.manage")) {
      return fail(403, "FORBIDDEN", "You can't email users.");
    }
    const m = people().find((x) => x.user_id === params.id);
    if (!m) return fail(404, "NOT_FOUND", "user not found");
    if (m.membership_status === "suspended") {
      return fail(409, "INVALID_STATE", "their access is suspended; reactivate it first");
    }
    const sent = email(m.linked ? "password_reset" : "invitation", {
      status: "pending",
      requested_at: new Date().toISOString(),
      finished_at: null,
    });
    emails.set(m.email, sent);
    return HttpResponse.json({ ...m, login_email: sent }, { status: 202 });
  }),
];
