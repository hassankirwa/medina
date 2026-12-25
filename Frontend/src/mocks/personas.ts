//! Synthetic personas for mock mode and tests. Names, emails and branches are
//! invented; permissions follow Backend/docs/access_model.md.

import type { Branch, Me } from "../api/client";

const ORG = {
  id: "00000000-0000-4000-8000-000000000001",
  code: "MEDINA",
  name: "Medina Remedies (synthetic)",
};
const T = "2026-11-01T08:00:00Z";

export const branches: Record<"main" | "mombasa" | "kisumu", Branch> = {
  main: {
    id: "00000000-0000-4000-8000-0000000000b1",
    code: "MAIN",
    name: "Nairobi HQ",
    kind: "main_warehouse",
    timezone: "Africa/Nairobi",
    active: true,
    version: 1,
    created_at: T,
    updated_at: T,
  },
  mombasa: {
    id: "00000000-0000-4000-8000-0000000000b2",
    code: "MSA",
    name: "Mombasa branch",
    kind: "branch",
    timezone: "Africa/Nairobi",
    active: true,
    version: 1,
    created_at: T,
    updated_at: T,
  },
  kisumu: {
    id: "00000000-0000-4000-8000-0000000000b3",
    code: "KSM",
    name: "Kisumu branch",
    kind: "branch",
    timezone: "Africa/Nairobi",
    active: true,
    version: 1,
    created_at: T,
    updated_at: T,
  },
};

const telesales = [
  "customers.payment.check",
  "customers.payment.confirm",
  "customers.manage",
  "customers.read",
  "inventory.reserve",
  "inventory.stock.read",
  "pricing.quote",
  "sales.callback.manage",
  "sales.order.confirm",
  "sales.order.create",
];
const warehouse = [
  "warehouse.stock.move",
  "inventory.batch.read",
  "inventory.count.post",
  "inventory.dispatch.post",
  "inventory.issue.post",
  "inventory.pick",
  "inventory.receive.post",
  "inventory.stock.read",
  "transfers.dispatch",
  "transfers.receive",
  "warehouse.labels.print",
];
const branchHead = [
  "warehouse.stock.move",
  "customers.payment.check",
  "customers.payment.confirm",
  "customers.hold",
  "finance.counter",
  "finance.payment_accounts.manage",
  "customers.manage",
  "customers.read",
  "inventory.adjust.post",
  "inventory.batch.read",
  "inventory.count.approve",
  "inventory.count.post",
  "inventory.rules.manage",
  "inventory.stock.read",
  "inventory.writeoff.post",
  "pricing.override",
  "pricing.quote",
  "sales.callback.manage",
  "sales.order.approve_exception",
  "sales.order.confirm",
  "sales.order.create",
  "transfers.approve",
  "transfers.receive",
  "transfers.request",
  "warehouse.bins.manage",
  "warehouse.labels.print",
];
// Heads of branch draft and approve catalogue records (organization-wide permissions).
const branchHeadOrg = [
  "warehouse.products.flag",
  "catalogue.approve",
  "catalogue.draft",
  "catalogue.read",
  "imports.approve",
  "imports.stage",
];
const directorBranch = [
  "customers.read",
  "inventory.batch.read",
  "inventory.count.approve",
  "inventory.rules.manage",
  "inventory.stock.read",
  "transfers.approve",
];

const financeBranch = [
  "customers.payment.check",
  "customers.payment.confirm",
  "customers.hold",
  "customers.read",
  "inventory.batch.read",
  "inventory.stock.read",
];

// super_admin holds every permission (BD-40): the union of every role's, so the
// screens' ordinary permission checks cover it with no special case.
const superBranch = [
  ...new Set([
    ...telesales,
    ...warehouse,
    ...branchHead,
    ...directorBranch,
    ...financeBranch,
    "inventory.rules.manage",
  ]),
].sort();
const superOrg = [
  "accounts.read",
  "audit.read",
  "compliance.manage",
  "compliance.read",
  "customers.block",
  "customers.credit.approve",
  "customers.credit.manage",
  "catalogue.approve",
  "catalogue.draft",
  "catalogue.read",
  "identity.session.revoke",
  "identity.user.manage",
  "identity.user.read",
  "imports.approve",
  "imports.commit",
  "imports.stage",
  "organization.branch.manage",
  "planning.suggestion.approve",
  "pricing.approve",
  "pricing.manage",
  "procurement.po.approve",
  "procurement.po.draft",
  "procurement.po.read",
  "procurement.supplier.manage",
  "finance.approve",
  "finance.collections",
  "finance.manage",
  "finance.read",
  "finance.payment_checker.approve",
  "finance.payment_checker.manage",
];

export interface Persona {
  id: string;
  name: string;
  email: string;
  roleLabel: string;
  /** What the mock `GET /me` answers. */
  me: Me | { error: "ACCOUNT_NOT_PROVISIONED" | "ACCOUNT_DISABLED" };
}

function me(
  id: string,
  name: string,
  email: string,
  roles: string[],
  orgPerms: string[],
  access: Array<[Branch, string[]]>,
  working: Branch | null,
  allBranches = false,
): Me {
  return {
    user_id: `00000000-0000-4000-8000-0000000000${id}`,
    email,
    display_name: name,
    organization: ORG,
    roles,
    organization_permissions: orgPerms,
    all_branches: allBranches,
    branches: access.map(([branch, permissions]) => ({ branch, permissions })),
    working_branch_id: working?.id ?? null,
  };
}

export const personas: Persona[] = [
  {
    id: "agent",
    name: "Amina Yusuf",
    email: "agent.a@medina.test",
    roleLabel: "Telesales agent · 2 branches, none chosen yet",
    me: me(
      "a1",
      "Amina Yusuf",
      "agent.a@medina.test",
      ["telesales_agent"],
      ["catalogue.read", "finance.collections"],
      [
        [branches.main, telesales],
        [branches.mombasa, telesales],
      ],
      null,
    ),
  },
  {
    id: "director",
    name: "Grace Wanjiku",
    email: "director@medina.test",
    roleLabel: "Director · every branch",
    me: me(
      "a2",
      "Grace Wanjiku",
      "director@medina.test",
      ["director"],
      [
        "accounts.read",
        "audit.read",
        "catalogue.read",
        "compliance.read",
        "customers.block",
        "customers.credit.approve",
        "finance.approve",
        "finance.payment_checker.approve",
        "finance.read",
        "identity.user.read",
        "imports.commit",
        "planning.suggestion.approve",
        "pricing.approve",
        "procurement.po.approve",
        "procurement.po.read",
      ],
      [
        [branches.main, directorBranch],
        [branches.mombasa, directorBranch],
        [branches.kisumu, directorBranch],
      ],
      branches.main,
      true,
    ),
  },
  {
    id: "admin",
    name: "Hassan Kirwa",
    email: "admin@medina.test",
    roleLabel: "System administrator and super administrator · organization only",
    me: me(
      "a3",
      "Hassan Kirwa",
      "admin@medina.test",
      // Admins are super administrators (BD-40): every organization permission, catalogue
      // drafting and approval included. No branch grants, so no branch work.
      ["system_admin", "super_admin"],
      superOrg,
      [],
      null,
    ),
  },
  {
    id: "warehouse",
    name: "Peter Mwangi",
    email: "warehouse@medina.test",
    roleLabel: "Warehouse operator · Nairobi HQ",
    me: me(
      "a4",
      "Peter Mwangi",
      "warehouse@medina.test",
      ["warehouse_operator"],
      ["catalogue.draft", "catalogue.read", "imports.stage", "procurement.po.read"],
      [[branches.main, warehouse]],
      null,
    ),
  },
  {
    id: "head",
    name: "Mary Achieng",
    email: "head.a@medina.test",
    roleLabel: "Head of branch · Mombasa",
    me: me(
      "a5",
      "Mary Achieng",
      "head.a@medina.test",
      ["branch_manager"],
      branchHeadOrg,
      [[branches.mombasa, branchHead]],
      branches.mombasa,
    ),
  },
  {
    id: "headmain",
    name: "Daniel Ouma",
    email: "head.main@medina.test",
    roleLabel: "Head of branch · Nairobi HQ",
    me: me(
      "ac",
      "Daniel Ouma",
      "head.main@medina.test",
      ["branch_manager"],
      branchHeadOrg,
      [[branches.main, branchHead]],
      branches.main,
    ),
  },
  {
    id: "buyer",
    name: "Brian Kiptoo",
    email: "buyer@medina.test",
    roleLabel: "Procurement officer · drafts catalogue records",
    me: me(
      "a8",
      "Brian Kiptoo",
      "buyer@medina.test",
      ["procurement_officer"],
      [
        "catalogue.draft",
        "catalogue.read",
        "imports.stage",
        "procurement.po.draft",
        "procurement.po.read",
        "procurement.supplier.manage",
      ],
      [[branches.main, ["inventory.stock.read"]]],
      branches.main,
    ),
  },
  {
    id: "verifier",
    name: "Ruth Njeri",
    email: "verifier@medina.test",
    roleLabel: "Receiving verifier · Nairobi HQ",
    me: me(
      "a9",
      "Ruth Njeri",
      "verifier@medina.test",
      ["receiving_verifier"],
      ["catalogue.read", "procurement.po.read"],
      [
        [
          branches.main,
          ["inventory.batch.read", "inventory.quality.release", "inventory.stock.read"],
        ],
      ],
      branches.main,
    ),
  },
  {
    id: "finance",
    name: "Joyce Otieno",
    email: "finance@medina.test",
    roleLabel: "Finance officer · proposes prices",
    me: me(
      "ab",
      "Joyce Otieno",
      "finance@medina.test",
      ["finance_officer"],
      [
        "accounts.read",
        "catalogue.read",
        "customers.credit.manage",
        "finance.collections",
        "finance.manage",
        "finance.payment_checker.manage",
        "finance.read",
        "pricing.approve",
        "pricing.manage",
        "procurement.po.read",
      ],
      [
        [branches.main, financeBranch],
        [branches.mombasa, financeBranch],
        [branches.kisumu, financeBranch],
      ],
      branches.main,
    ),
  },
  {
    id: "auditor",
    name: "Peter Kamau",
    email: "auditor@medina.test",
    roleLabel: "Auditor · reads the books",
    me: me(
      "ad",
      "Peter Kamau",
      "auditor@medina.test",
      ["auditor"],
      [
        "accounts.read",
        "audit.read",
        "catalogue.read",
        "finance.read",
        "identity.user.read",
        "procurement.po.read",
      ],
      [],
      null,
    ),
  },
  {
    id: "superadmin",
    name: "Neema Wambui",
    email: "superadmin@medina.test",
    roleLabel: "Super administrator · every permission, every branch",
    me: me(
      "aa",
      "Neema Wambui",
      "superadmin@medina.test",
      ["super_admin"],
      superOrg,
      [
        [branches.main, superBranch],
        [branches.mombasa, superBranch],
        [branches.kisumu, superBranch],
      ],
      branches.main,
      true,
    ),
  },
  {
    id: "supervisor",
    name: "Samuel Mutua",
    email: "supervisor@medina.test",
    roleLabel: "Sales supervisor · Mombasa, raises credit notes",
    me: me(
      "ae",
      "Samuel Mutua",
      "supervisor@medina.test",
      ["sales_supervisor"],
      ["catalogue.read"],
      [[branches.mombasa, ["customers.read", "finance.credit_note.raise"]]],
      branches.mombasa,
    ),
  },
  {
    id: "outsider",
    name: "Outside User",
    email: "outsider@medina.test",
    roleLabel: "No Medina access (not set up)",
    me: { error: "ACCOUNT_NOT_PROVISIONED" },
  },
  {
    id: "suspended",
    name: "Suspended User",
    email: "suspended@medina.test",
    roleLabel: "Account suspended",
    me: { error: "ACCOUNT_DISABLED" },
  },
];
