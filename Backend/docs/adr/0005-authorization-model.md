# ADR 0005: Authorization model (roles, permissions, branch scope)

Status: accepted (2026-11-16). Amended 2026-11-16 with Medina's roles (BD-25). Amended 2026-12-05 with the super administrator (BD-40).

## Decision
- **Permissions** are fixed codes such as `sales.order.confirm`, defined in `medina_domain::identity::Permission` and seeded in the `permissions` table. A test keeps the two equal. Each permission is either **organization**-scoped (user management, catalogue approval) or **branch**-scoped (stock, sales, transfers).
- **Roles** are system-defined bundles of permissions (PRD §4), seeded by migrations: 17 roles, listed in [access_model.md](../access_model.md). Organizations cannot edit them in this increment; a change is a new migration.
- **Membership** links a user to an organization with one or more roles and a **branch scope**: `all_branches`, or an explicit list of branch grants. Scope is granted separately from permissions, so "telesales agent at Branch A" is role `telesales_agent` plus a grant for Branch A.
- **Check**: an organization permission needs the role permission only. A branch permission needs the role permission and the branch in scope. There is no administrator bypass: `system_admin` holds only user, branch, session and audit permissions. Since 2026-12-05 (BD-40) the `super_admin` role holds every permission, including ones added later (trigger in migration `20261205000001`). It is a role, not a bypass: the same check runs, branch scope still applies, and the workflows still refuse self-approval.
- **Approvals** with financial or stock risk are held by `director` (organization-wide) and `branch_manager` (head of branch, at their own branch), per Medina's team structure (BD-25, migration `20261116000003`). Recording and approving are split between roles where possible. Where one role holds both, the workflow forbids the same person approving their own document (ADR 0007).
- **Safeguards**: users cannot change their own access or status. A change that would leave no active user administrator is refused, with concurrent changes serialized per organization by an advisory lock. Other organizations' records return 404. Composite `(organization_id, id)` foreign keys make cross-organization references impossible in the database.
- **Working branch**: a per-membership preference, validated against current scope on every read. Changing it never changes document ownership.

## Trade-offs
- Roles and scope are per membership, not per branch: a user who is a telesales agent at Branch A and a branch operator at Branch B gets the union of both roles at both branches. If that matters, the next step is per-branch role assignments; the tables allow it without breaking the API.
- Location-level scope (inside a branch) is not modelled yet; branch scope covers all of a branch's locations.
- Separation of duties for approvals (e.g. "approver ≠ requester") is enforced per workflow when the approval workflows arrive. Whether self-approval is allowed will be a recorded policy.
