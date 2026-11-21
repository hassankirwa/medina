import { describe, expect, it } from "vitest";
import type { Me } from "../../api/client";
import { personas } from "../../mocks/personas";
import { effectivePermissions, initials, needsBranchChoice, roleLabel } from "./access";

const meOf = (id: string): Me => {
  const p = personas.find((x) => x.id === id);
  if (!p || "error" in p.me) throw new Error(`no persona ${id}`);
  return p.me;
};

describe("effectivePermissions", () => {
  it("uses only the working branch once one is chosen", () => {
    const me = meOf("head"); // working branch: Mombasa
    const perms = effectivePermissions(me);
    expect(perms.has("transfers.approve")).toBe(true);
    expect(perms.has("catalogue.read")).toBe(true); // organization permission
  });

  it("does not leak another branch's permissions into the working branch", () => {
    const me: Me = {
      ...meOf("agent"),
      branches: [
        { branch: meOf("agent").branches[0]!.branch, permissions: ["sales.order.create"] },
        { branch: meOf("agent").branches[1]!.branch, permissions: ["transfers.approve"] },
      ],
    };
    const atFirst = { ...me, working_branch_id: me.branches[0]!.branch.id };
    expect(effectivePermissions(atFirst).has("transfers.approve")).toBe(false);
    // No working branch yet: the union, so the user sees what they could do.
    expect(effectivePermissions(me).has("transfers.approve")).toBe(true);
  });
});

describe("needsBranchChoice", () => {
  it("asks only when several branches and none chosen", () => {
    expect(needsBranchChoice(meOf("agent"))).toBe(true);
    expect(needsBranchChoice(meOf("warehouse"))).toBe(false); // one branch: auto-selected
    expect(needsBranchChoice(meOf("admin"))).toBe(false); // organization only
    expect(needsBranchChoice(meOf("director"))).toBe(false); // already chosen
  });
});

describe("labels", () => {
  it("names roles and initials", () => {
    expect(roleLabel("telesales_agent")).toBe("Telesales agent");
    expect(roleLabel("new_role")).toBe("New role");
    expect(initials("Hassan Kirwa")).toBe("HK");
    expect(initials("Amina Wanjiru Yusuf")).toBe("AY");
    expect(initials("  ")).toBe("?");
  });
});
