#!/usr/bin/env python3
"""Regenerate the role/permission tables in docs/access_model.md from a migrated database.

Usage: DATABASE_URL=postgres://... ./scripts/access_model.py
Rewrites the section between the GENERATED markers; prose outside them is kept.
"""
import json
import os
import subprocess
import sys

BEGIN = "<!-- GENERATED: roles and permissions -->"
END = "<!-- END GENERATED -->"
DOC = os.path.join(os.path.dirname(__file__), "..", "docs", "access_model.md")

QUERY = """
SELECT json_build_object(
  'roles', (SELECT json_agg(json_build_object('code', code, 'name', name, 'description', description)
                            ORDER BY array_position(ARRAY[
                              'system_admin','director','branch_manager','telesales_agent','sales_clerk',
                              'sales_supervisor','procurement_officer','finance_officer','warehouse_operator',
                              'receiving_clerk','receiving_verifier','quality_officer','branch_operator',
                              'stock_planner','catalogue_steward','auditor'], code), code) FROM roles),
  'permissions', (SELECT json_agg(json_build_object('code', code, 'scope', scope, 'description', description)
                                  ORDER BY scope, code) FROM permissions),
  'grants', (SELECT json_agg(json_build_array(role_code, permission_code)) FROM role_permissions)
)
"""

ABBR = {
    "system_admin": "Admin", "director": "Dir", "branch_manager": "Head", "telesales_agent": "Tele",
    "sales_clerk": "Sales", "sales_supervisor": "Sup", "procurement_officer": "Proc",
    "finance_officer": "Fin", "warehouse_operator": "WH", "receiving_clerk": "Recv",
    "receiving_verifier": "Verif", "quality_officer": "QA", "branch_operator": "BrOp",
    "stock_planner": "Plan", "catalogue_steward": "Cat", "auditor": "Aud",
    "super_admin": "Super",
}


def main() -> int:
    url = os.environ.get("DATABASE_URL")
    if not url:
        print("DATABASE_URL must be set", file=sys.stderr)
        return 1
    raw = subprocess.run(["psql", url, "-At", "-c", QUERY], check=True, capture_output=True, text=True).stdout
    data = json.loads(raw)
    roles, perms = data["roles"], data["permissions"]
    granted = {}
    for role, perm in data["grants"]:
        granted.setdefault(perm, set()).add(role)
    order = [r["code"] for r in roles]

    out = [BEGIN, "", "## Roles", "", "| Role | Code | Responsibilities |", "| --- | --- | --- |"]
    out += [f"| {r['name']} | `{r['code']}` | {r['description']} |" for r in roles]
    out += ["", "## Permission matrix", "",
            "Key: " + ", ".join(f"{ABBR.get(c, c)} = `{c}`" for c in order) + ".", "",
            "| Permission | Scope | " + " | ".join(ABBR.get(c, c) for c in order) + " |",
            "| --- | --- | " + " | ".join("---" for _ in order) + " |"]
    unassigned = []
    for p in perms:
        holders = granted.get(p["code"], set())
        if not holders:
            unassigned.append(p)
        cells = " | ".join("✓" if c in holders else "" for c in order)
        out.append(f"| `{p['code']}` | {p['scope']} | {cells} |")
    out += ["", "### Unassigned permissions", ""]
    out += [f"- `{p['code']}`: {p['description']}" for p in unassigned] or ["None."]
    out += ["", END]

    doc = open(DOC).read()
    start, end = doc.index(BEGIN), doc.index(END) + len(END)
    open(DOC, "w").write(doc[:start] + "\n".join(out) + doc[end:])
    print(f"updated {DOC}: {len(roles)} roles, {len(perms)} permissions, {len(data['grants'])} grants")
    return 0


if __name__ == "__main__":
    sys.exit(main())
