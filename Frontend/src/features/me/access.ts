//! What the signed-in user may see. The API enforces every permission; these
//! helpers only decide what to show (FRONTEND_PLAN §6, rule 2).

import type { Branch, Me } from "../../api/client";

/** Organization permissions plus the working branch's permissions. With no
 *  working branch yet, the union across branches, so the grid isn't empty. */
export function effectivePermissions(me: Me): Set<string> {
  const perms = new Set(me.organization_permissions);
  const working = me.branches.find((b) => b.branch.id === me.working_branch_id);
  const scoped = working ? [working] : me.branches;
  for (const access of scoped) for (const p of access.permissions) perms.add(p);
  return perms;
}

export function workingBranch(me: Me): Branch | null {
  return me.branches.find((b) => b.branch.id === me.working_branch_id)?.branch ?? null;
}

export function selectableBranches(me: Me): Branch[] {
  return me.branches.map((b) => b.branch).filter((b) => b.active);
}

/** A working branch must be chosen when there is more than one to choose from. */
export function needsBranchChoice(me: Me): boolean {
  return me.working_branch_id == null && selectableBranches(me).length > 1;
}

const ROLE_LABELS: Record<string, string> = {
  system_admin: "System administrator",
  director: "Director",
  branch_manager: "Head of branch",
  telesales_agent: "Telesales agent",
  sales_clerk: "Sales clerk",
  sales_supervisor: "Sales supervisor",
  procurement_officer: "Procurement officer",
  finance_officer: "Finance officer",
  warehouse_operator: "Warehouse operator",
  receiving_clerk: "Receiving clerk",
  receiving_verifier: "Receiving verifier",
  quality_officer: "Quality officer",
  branch_operator: "Branch operator",
  stock_planner: "Stock planner",
  catalogue_steward: "Catalogue steward",
  auditor: "Auditor",
};

export function roleLabel(code: string): string {
  return ROLE_LABELS[code] ?? code.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase());
}

export function rolesLabel(me: Me): string {
  if (me.roles.length === 0) return "No role";
  const first = roleLabel(me.roles[0] ?? "");
  return me.roles.length === 1 ? first : `${first} +${me.roles.length - 1}`;
}

export function initials(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  const letters = parts.length > 1 ? [parts[0], parts[parts.length - 1]] : parts;
  return letters.map((p) => p?.[0]?.toUpperCase() ?? "").join("") || "?";
}

export function branchKindLabel(branch: Branch): string {
  return branch.kind === "main_warehouse" ? "Main warehouse" : "Branch";
}
