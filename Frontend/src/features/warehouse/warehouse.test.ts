import { describe, expect, it } from "vitest";
import {
  boardSearch,
  dispatchSearch,
  orderReference,
  pickSite,
  runReference,
  toPick,
} from "./warehouse";
import type { PickLine } from "./api";

describe("warehouse URL filters", () => {
  it("keeps a valid date and drops anything else", () => {
    expect(boardSearch({ site: " b1 ", date: "2026-12-10" })).toEqual({
      site: "b1",
      date: "2026-12-10",
    });
    expect(boardSearch({ date: "tomorrow" })).toEqual({ site: undefined, date: undefined });
  });

  it("keeps only the run statuses", () => {
    expect(dispatchSearch({ status: "dispatched" }).status).toBe("dispatched");
    expect(dispatchSearch({ status: "lost" }).status).toBeUndefined();
  });

  it("works on the site in the URL only when the user works there", () => {
    const sites = [
      { id: "a", name: "A" },
      { id: "b", name: "B" },
    ];
    expect(pickSite(sites, "b")?.id).toBe("b");
    expect(pickSite(sites, "z")?.id).toBe("a");
    expect(pickSite([], "a")).toBeUndefined();
  });
});

describe("warehouse sums and references", () => {
  it("counts what is left to pick on a line", () => {
    const l = { quantity: 5, picked_quantity: 2, short_quantity: 1 } as PickLine;
    expect(toPick(l)).toBe(2);
  });

  it("pads document numbers", () => {
    expect(runReference(7)).toBe("DR-00007");
    expect(orderReference(31)).toBe("SO-00031");
  });
});
