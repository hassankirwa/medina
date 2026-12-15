import { describe, expect, it } from "vitest";
import { addAddresses, addressProblems, isEmailAddress, splitAddresses } from "./addresses";

describe("email addresses", () => {
  it("accepts ordinary addresses and refuses broken ones", () => {
    expect(isEmailAddress("orders@supplier.example")).toBe(true);
    expect(isEmailAddress(" first.last+po@sub.example.co.ke ")).toBe(true);
    for (const bad of [
      "",
      "plain",
      "a@b",
      "a b@c.test",
      "a@b@c.test",
      "<a@b.test>",
      "a@.test",
      "a@b.",
    ])
      expect(isEmailAddress(bad), bad).toBe(false);
  });

  it("splits pasted text at commas, semicolons and spaces", () => {
    expect(splitAddresses(" a@x.test, b@y.test;c@z.test\nd@w.test ,")).toEqual([
      "a@x.test",
      "b@y.test",
      "c@z.test",
      "d@w.test",
    ]);
    expect(splitAddresses(" , ")).toEqual([]);
  });

  it("keeps one chip per address, ignoring case", () => {
    expect(addAddresses(["a@x.test"], ["A@X.test", "b@x.test", "b@x.test"])).toEqual([
      "a@x.test",
      "b@x.test",
    ]);
  });

  it("names what is wrong with To and Cc", () => {
    expect(addressProblems(["a@x.test"], ["b@x.test"])).toEqual({});
    expect(addressProblems([], [])).toEqual({ to: "Add at least one address." });
    expect(addressProblems(["nope"], ["A@X.test"])).toEqual({
      to: "Not an email address: nope",
    });
    expect(addressProblems(["a@x.test"], ["A@X.test"])).toEqual({
      cc: "Already in To: A@X.test",
    });
    const eleven = Array.from({ length: 11 }, (_, i) => `p${i}@x.test`);
    expect(addressProblems(["a@x.test"], eleven).cc).toBe("At most 10 addresses.");
  });
});
