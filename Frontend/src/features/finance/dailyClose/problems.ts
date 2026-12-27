//! What went wrong, by form field.

import { ApiError } from "../../../api/client";
import { fieldErrors } from "../../../components/fieldErrors";

/** Errors by field, and the notice for anything that belongs to no field shown. */
export function useProblems(error: unknown): { fields: Record<string, string>; invalid: boolean } {
  const invalid = error instanceof ApiError && error.code === "VALIDATION_FAILED";
  return { fields: invalid ? fieldErrors(error.fields) : {}, invalid };
}
