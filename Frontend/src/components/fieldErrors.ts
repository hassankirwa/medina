import type { FieldError } from "../api/client";

/** Field errors keyed by path; nested paths ("ingredients[0].strength.amount") stay as sent. */
export function fieldErrors(fields: FieldError[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const f of fields) out[f.field] ??= f.message;
  return out;
}
