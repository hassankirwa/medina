import { describe, expect, it } from "vitest";
import { SAMPLE_TAX, validateTax } from "./tax";

describe("validateTax", () => {
  it("accepts the sample codes", () => {
    expect(validateTax(SAMPLE_TAX)).toEqual({});
  });

  it("names the field the API would name", () => {
    const v = structuredClone(SAMPLE_TAX);
    v.codes[1]!.rates[0]!.rate = "16";
    v.codes[0]!.rates.push({ rate: "14", valid_from: "2020-01-01" });
    v.codes[3]!.code = "S16";
    v.codes[3]!.account_code = null;
    v.kra_pin = "P05123";
    expect(validateTax(v)).toEqual({
      "value.codes[1].rates[0].rate": "A zero-rated code's rate is 0.",
      "value.codes[0].rates[1].valid_from": "Must come after the previous rate's date.",
      "value.codes[3].code": "Used twice.",
      "value.codes[3].account_code": "Choose where the tax posts.",
      "value.kra_pin": "A letter, 9 digits and a letter, such as P051234567X.",
    });
  });

  it("keeps a standard rate above 0 and at most 100, as a string", () => {
    const v = structuredClone(SAMPLE_TAX);
    v.codes[0]!.rates[0]!.rate = "0";
    v.codes[3]!.rates[0]!.rate = "100.001";
    const e = validateTax(v);
    expect(e["value.codes[0].rates[0].rate"]).toBe("Must be above 0.");
    expect(e["value.codes[3].rates[0].rate"]).toMatch(/at most 2 places/);
  });
});
