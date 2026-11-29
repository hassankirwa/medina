import { describe, expect, it } from "vitest";
import { safeReturnTo } from "./session";

describe("safeReturnTo", () => {
  it("keeps in-app paths with their query", () => {
    expect(safeReturnTo("/m/telesales?tab=1")).toBe("/m/telesales?tab=1");
  });

  it.each(["https://evil.example/", "//evil.example/x", "javascript:alert(1)", "", undefined, 42])(
    "refuses %s and falls back to the workspace",
    (value) => {
      expect(safeReturnTo(value)).toBe("/workspace");
    },
  );
});
