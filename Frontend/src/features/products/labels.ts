//! Words for catalogue records, and the maker–checker rule as the UI shows it.
//! The API decides; these only label and explain (FRONTEND_PLAN §6, rules 1 and 6).

import type { Schemas } from "../../api/client";
import type { CatalogueRecord, Collection, RecordStatus } from "./api";

export interface CollectionInfo {
  id: Collection;
  label: string;
  singular: string;
  /** Packaging records hang off a SKU (or an owner, for aliases). */
  packaging?: boolean;
}

export const COLLECTIONS: CollectionInfo[] = [
  { id: "products", label: "Products", singular: "product" },
  { id: "skus", label: "SKUs", singular: "SKU" },
  { id: "formulations", label: "Formulations", singular: "formulation" },
  { id: "ingredients", label: "Ingredients", singular: "ingredient" },
  { id: "brands", label: "Brands", singular: "brand" },
  { id: "manufacturers", label: "Manufacturers", singular: "manufacturer" },
  { id: "uoms", label: "Units", singular: "unit", packaging: true },
  { id: "barcodes", label: "Barcodes", singular: "barcode", packaging: true },
  { id: "aliases", label: "Aliases", singular: "alias", packaging: true },
];

export function collectionInfo(id: string): CollectionInfo | undefined {
  return COLLECTIONS.find((c) => c.id === id);
}

export function isCollection(id: string): id is Collection {
  return COLLECTIONS.some((c) => c.id === id);
}

const ENTITY_COLLECTION: Record<CatalogueRecord["entity"], Collection> = {
  ingredient: "ingredients",
  manufacturer: "manufacturers",
  brand: "brands",
  formulation: "formulations",
  product: "products",
  sku: "skus",
  sku_uom: "uoms",
  barcode: "barcodes",
  alias: "aliases",
};

export function collectionOf(entity: CatalogueRecord["entity"]): Collection {
  return ENTITY_COLLECTION[entity];
}

export const STATUS_LABEL: Record<RecordStatus, string> = {
  draft: "Draft",
  in_review: "In review",
  approved: "Approved",
  inactive: "Inactive",
};

export const STATUS_TONE: Record<RecordStatus, string> = {
  draft: "bg-info-50 text-brand-700",
  in_review: "bg-warning-50 text-warning",
  approved: "bg-success-50 text-success",
  inactive: "bg-line/60 text-ink-muted",
};

export function humanize(code: string): string {
  return code.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase());
}

const UNIT_LABEL: Record<string, string> = { percent: "%", iu: "IU", mmol: "mmol" };

/** "250 mg / 5 ml", exactly as the API sends it: decimals stay strings. */
export function formatStrength(s: Schemas["StrengthDto"]): string {
  const unit = UNIT_LABEL[s.unit] ?? s.unit;
  const base = `${s.amount} ${unit}`;
  if (!s.per_unit) return base;
  return `${base} / ${s.per_amount && s.per_amount !== "1" ? `${s.per_amount} ` : ""}${s.per_unit}`;
}

/** A record's name as people read it. */
export function recordTitle(r: CatalogueRecord): string {
  switch (r.entity) {
    case "ingredient":
    case "manufacturer":
    case "brand":
      return r.name;
    case "formulation":
    case "product":
    case "sku":
      return r.display_label;
    case "sku_uom":
      return `${humanize(r.unit_code)} = ${unitFactor(r)}`;
    case "barcode":
      return r.barcode;
    case "alias":
      return r.alias;
  }
}

/** "100 capsule" or "1/2 tablet": how many base units one of this unit holds. */
export function unitFactor(u: { numerator: number; denominator: number }): string {
  return u.denominator === 1 ? `${u.numerator}` : `${u.numerator}/${u.denominator}`;
}

/** Common unit codes from the organization's unit list (the API has no list endpoint yet). */
export const UNIT_CODES = [
  "tablet",
  "capsule",
  "bottle",
  "vial",
  "ampoule",
  "sachet",
  "tube",
  "strip",
  "pack",
  "box",
  "carton",
  "piece",
];

export interface Approval {
  allowed: boolean;
  reason?: string;
}

/**
 * Whether this user may approve: never their own work (SELF_APPROVAL). The API
 * also refuses it; the UI explains instead of offering a button that fails.
 */
export function approvalFor(record: CatalogueRecord, userId: string): Approval {
  if (record.status !== "in_review")
    return { allowed: false, reason: "Only records in review can be approved." };
  const mine =
    record.created_by === userId || record.updated_by === userId || record.submitted_by === userId;
  return mine
    ? {
        allowed: false,
        reason: "You drafted, edited or submitted this record. Someone else must review it.",
      }
    : { allowed: true };
}

export function formatDateTime(iso: string): string {
  return new Intl.DateTimeFormat("en-KE", { dateStyle: "medium", timeStyle: "short" }).format(
    new Date(iso),
  );
}

/** Whole numbers from the API, grouped for reading ("2,000"). */
export function formatQty(n: number): string {
  return new Intl.NumberFormat("en-KE").format(n);
}

/** "catalogue.product.approved" → "Approved". */
export function actionLabel(action: string): string {
  const last = action.split(".").pop() ?? action;
  return humanize(last);
}

/** Why an import row needs a person (stable codes from the API, backend `ReviewReason`). */
export const REVIEW_REASON: Record<string, string> = {
  blank_row: "Blank row",
  name_missing: "No product name",
  name_too_long: "Name too long",
  form_unmapped: "Dosage form not mapped yet",
  form_needs_review: "Dosage form too vague",
  generic_missing: "No generic name",
  ingredient_unreadable: "Generic name unreadable",
  strength_missing: "No strength",
  strength_unreadable: "Strength unreadable",
  unit_unknown: "Unknown strength unit",
  unit_ambiguous: "Ambiguous strength unit",
  strength_count_mismatch: "Strengths don't match the ingredients",
  release_type_in_name: "Release type only in the name",
  device_attributes_missing: "Device without a size",
  code_missing: "No code",
  code_repeated: "Code repeated",
  name_repeated: "Name repeated",
  example_row: "Example row: delete it from the file",
  pack_unreadable: "Pack unclear (sold by, pieces, one piece)",
  pack_repeated: "Same item under another code",
  cold_chain_unreadable: "Cold chain is neither Yes nor No",
};

export function reasonLabel(code: string): string {
  return REVIEW_REASON[code] ?? humanize(code);
}
