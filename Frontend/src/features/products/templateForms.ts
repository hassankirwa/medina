//! What the product template's own form list means, ready to propose in one go. Each is still
//! a mapping like any other: a second person approves it before a file is read with it.
//! Wordings that name no single form or route are proposed as "every row needs a person".

import type { FormMapping, FormMappingRequest } from "./importApi";

function medicine(
  wording: string,
  dosage_form: string,
  route: string,
  release_type = "not_applicable",
): FormMappingRequest {
  return { wording, outcome: "medicine", dosage_form, route, release_type };
}

export const TEMPLATE_FORMS: FormMappingRequest[] = [
  medicine("Tablet", "tablet", "oral", "immediate"),
  medicine("Tablet (slow release)", "tablet", "oral", "extended"),
  medicine("Capsule", "capsule", "oral", "immediate"),
  medicine("Syrup", "syrup", "oral"),
  medicine("Suspension", "suspension", "oral"),
  medicine("Oral drops", "drops", "oral"),
  medicine("Eye drops", "drops", "ophthalmic"),
  medicine("Ear drops", "drops", "otic"),
  medicine("Injection into a vein (IV)", "injection", "intravenous"),
  medicine("Injection into a muscle (IM)", "injection", "intramuscular"),
  medicine("Injection under the skin (SC)", "injection", "subcutaneous"),
  medicine("Cream", "cream", "topical"),
  medicine("Ointment", "ointment", "topical"),
  medicine("Gel", "gel", "topical"),
  medicine("Lotion", "lotion", "topical"),
  medicine("Inhaler", "inhaler", "inhalation"),
  medicine("Suppository", "suppository", "rectal"),
  medicine("Pessary", "pessary", "vaginal"),
  { wording: "Not a medicine", outcome: "other" },
  { wording: "Nasal drops or spray", outcome: "review" },
  { wording: "Injection (more than one way)", outcome: "review" },
  { wording: "Powder", outcome: "review" },
  { wording: "Other", outcome: "review" },
];

/** How the API compares wordings: case, spaces and punctuation ignored. */
function wordingKey(wording: string): string {
  return wording
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
}

/** The template's forms that have no mapping, proposed or approved. */
export function missingTemplateForms(mappings: FormMapping[]): FormMappingRequest[] {
  const live = new Set(mappings.filter((m) => m.status !== "retired").map((m) => m.wording_key));
  return TEMPLATE_FORMS.filter((f) => !live.has(wordingKey(f.wording)));
}
