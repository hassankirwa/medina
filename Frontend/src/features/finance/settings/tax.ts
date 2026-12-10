//! Tax settings rules the A4 screen shares (plan `finance` phase 3): the kinds, the sample codes
//! the first proposal starts from, and the checks the form makes before the API checks again.
//! Rates stay strings; nothing here turns them into numbers.

import { percentError } from "../../products/pricingMath";
import type { TaxCode, TaxValue } from "./api";
import type { Errors } from "./GovernedSetting";

export type TaxKind = "vat_standard" | "vat_zero" | "vat_exempt" | "withholding_vat";

export const TAX_KIND_LABEL: Record<TaxKind, string> = {
  vat_standard: "VAT, standard-rated",
  vat_zero: "VAT, zero-rated",
  vat_exempt: "VAT exempt",
  withholding_vat: "Withholding VAT",
};

export const kindOf = (c: TaxCode) => c.kind as TaxKind;
const TAX_CODE = /^[A-Z0-9][A-Z0-9_-]{0,19}$/;
const KRA_PIN = /^[A-Za-z]\d{9}[A-Za-z]$/;
const DATE = /^\d{4}-\d{2}-\d{2}$/;

/** Sample codes to start the first proposal from: the accountant confirms them (BD-05). */
export const SAMPLE_TAX: TaxValue = {
  codes: [
    {
      code: "S16",
      name: "VAT standard",
      kind: "vat_standard",
      rates: [{ rate: "16", valid_from: "2021-01-01" }],
      account_code: "2200",
      input_account_code: "1300",
    },
    {
      code: "Z0",
      name: "Zero-rated",
      kind: "vat_zero",
      rates: [{ rate: "0", valid_from: "2021-01-01" }],
      account_code: "2200",
    },
    { code: "EX", name: "Exempt", kind: "vat_exempt", rates: [] },
    {
      code: "WHV2",
      name: "Withholding VAT",
      kind: "withholding_vat",
      rates: [{ rate: "2", valid_from: "2021-01-01" }],
      account_code: "1150",
    },
  ],
  kra_pin: null,
  registered_name: null,
};

export function validateTax(v: TaxValue): Errors {
  const e: Errors = {};
  if (v.codes.length === 0) e["value.codes"] = "Add at least one tax code.";
  const seen = new Set<string>();
  v.codes.forEach((c, i) => {
    const at = (f: string) => `value.codes[${i}].${f}`;
    const code = c.code.trim();
    if (!TAX_CODE.test(code)) e[at("code")] = "Upper-case letters, digits, _ -, at most 20.";
    else if (seen.has(code)) e[at("code")] = "Used twice.";
    seen.add(code);
    if (!c.name.trim()) e[at("name")] = "Required.";
    const kind = kindOf(c);
    if (kind !== "vat_exempt") {
      if (!c.account_code) e[at("account_code")] = "Choose where the tax posts.";
      if (c.rates.length === 0) e[at("rates")] = "Add at least one dated rate.";
      let last = "";
      c.rates.forEach((r, j) => {
        const ra = (f: string) => `value.codes[${i}].rates[${j}].${f}`;
        const bad = percentError(r.rate, "100");
        if (bad) e[ra("rate")] = bad;
        else if (kind === "vat_zero" && !/^0+(\.0+)?$/.test(r.rate.trim()))
          e[ra("rate")] = "A zero-rated code's rate is 0.";
        else if (kind !== "vat_zero" && /^0+(\.0+)?$/.test(r.rate.trim()))
          e[ra("rate")] = "Must be above 0.";
        const from = r.valid_from.trim();
        if (!DATE.test(from)) e[ra("valid_from")] = "A date such as 2021-01-01.";
        else if (last && from <= last)
          e[ra("valid_from")] = "Must come after the previous rate's date.";
        if (DATE.test(from)) last = from;
      });
    }
  });
  if (v.kra_pin && !KRA_PIN.test(v.kra_pin.trim()))
    e["value.kra_pin"] = "A letter, 9 digits and a letter, such as P051234567X.";
  return e;
}
