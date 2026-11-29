//! Draft form state and request bodies (F2.3). Form state keeps numbers and
//! strengths as typed strings; `toBody` sends exact values (rule 7: no floats).

import type { Schemas } from "../../api/client";
import type { Option } from "../../components/Form";
import type { CatalogueRecord, Collection, DraftBody } from "./api";
import { humanize } from "./labels";

export type S = Schemas;
export const enumOptions = (values: readonly string[]): Option[] =>
  values.map((v) => ({ value: v, label: humanize(v) }));

export const DOSAGE_FORMS: S["FormulationRequest"]["dosage_form"][] = [
  "tablet",
  "capsule",
  "syrup",
  "suspension",
  "solution",
  "powder",
  "injection",
  "cream",
  "ointment",
  "gel",
  "lotion",
  "drops",
  "spray",
  "inhaler",
  "suppository",
  "pessary",
  "patch",
  "lozenge",
  "granules",
];
export const ROUTES: S["FormulationRequest"]["route"][] = [
  "oral",
  "sublingual",
  "buccal",
  "topical",
  "transdermal",
  "ophthalmic",
  "otic",
  "nasal",
  "inhalation",
  "intravenous",
  "intramuscular",
  "subcutaneous",
  "rectal",
  "vaginal",
];
export const RELEASE_TYPES: S["FormulationRequest"]["release_type"][] = [
  "immediate",
  "extended",
  "delayed",
  "modified",
  "not_applicable",
];
export const STRENGTH_UNITS: S["StrengthDto"]["unit"][] = [
  "mcg",
  "mg",
  "g",
  "ml",
  "iu",
  "mmol",
  "percent",
];
export const PER_UNITS: NonNullable<S["StrengthDto"]["per_unit"]>[] = ["mcg", "mg", "g", "ml"];
export const CONTENT_UNITS: S["ContentsDto"]["unit"][] = ["mcg", "mg", "g", "ml"];
export const SYMBOLOGIES: S["BarcodeRequest"]["symbology"][] = [
  "gtin8",
  "gtin12",
  "gtin13",
  "gtin14",
  "internal",
];
export const ALIAS_SOURCES: S["AliasRequest"]["source"][] = ["staff", "legacy_import", "supplier"];
export const OWNER_TYPES: S["AliasRequest"]["owner_type"][] = [
  "ingredient",
  "brand",
  "product",
  "sku",
];
export const OWNER_COLLECTION: Record<S["AliasRequest"]["owner_type"], Collection> = {
  ingredient: "ingredients",
  brand: "brands",
  product: "products",
  sku: "skus",
};

export interface IngredientLine {
  ingredient_id: string;
  amount: string;
  unit: string;
  per_amount: string;
  per_unit: string;
}

/** Every field of every type, as strings and booleans. Unused fields stay empty. */
export interface FormState {
  name: string;
  country_code: string;
  manufacturer_id: string;
  dosage_form: string;
  route: string;
  release_type: string;
  ingredients: IngredientLine[];
  kind: string;
  formulation_id: string;
  brand_id: string;
  atc_code: string;
  original_label: string;
  device_size: string;
  device_capacity_amount: string;
  device_capacity_unit: string;
  device_gauge: string;
  device_sterile: string;
  device_needle: string;
  product_id: string;
  base_unit: string;
  presentation: string;
  contents_amount: string;
  contents_unit: string;
  sku_id: string;
  unit_code: string;
  numerator: string;
  denominator: string;
  order_multiple: string;
  can_sell: boolean;
  can_purchase: boolean;
  barcode: string;
  symbology: string;
  owner_type: string;
  owner_id: string;
  alias: string;
  source: string;
}

export const EMPTY_LINE: IngredientLine = {
  ingredient_id: "",
  amount: "",
  unit: "mg",
  per_amount: "",
  per_unit: "",
};

export function emptyForm(prefill: Partial<FormState> = {}): FormState {
  return {
    name: "",
    country_code: "",
    manufacturer_id: "",
    dosage_form: "tablet",
    route: "oral",
    release_type: "immediate",
    ingredients: [{ ...EMPTY_LINE }],
    kind: "medicine",
    formulation_id: "",
    brand_id: "",
    atc_code: "",
    original_label: "",
    device_size: "",
    device_capacity_amount: "",
    device_capacity_unit: "ml",
    device_gauge: "",
    device_sterile: "",
    device_needle: "",
    product_id: "",
    base_unit: "tablet",
    presentation: "",
    contents_amount: "",
    contents_unit: "ml",
    sku_id: "",
    unit_code: "pack",
    numerator: "",
    denominator: "1",
    order_multiple: "1",
    can_sell: true,
    can_purchase: true,
    barcode: "",
    symbology: "gtin13",
    owner_type: "product",
    owner_id: "",
    alias: "",
    source: "staff",
    ...prefill,
  };
}

const str = (v: string | number | null | undefined) => (v == null ? "" : String(v));
const tri = (v: boolean | null | undefined) => (v == null ? "" : v ? "yes" : "no");

/** A draft's fields, for editing it. */
export function formFromRecord(r: CatalogueRecord): FormState {
  const f = emptyForm();
  switch (r.entity) {
    case "ingredient":
      return { ...f, name: r.name };
    case "manufacturer":
      return { ...f, name: r.name, country_code: str(r.country_code) };
    case "brand":
      return { ...f, name: r.name, manufacturer_id: str(r.manufacturer_id) };
    case "formulation":
      return {
        ...f,
        dosage_form: r.dosage_form,
        route: r.route,
        release_type: r.release_type,
        ingredients: r.ingredients.map((i) => ({
          ingredient_id: i.ingredient_id,
          amount: i.strength.amount,
          unit: i.strength.unit,
          per_amount: str(i.strength.per_amount),
          per_unit: str(i.strength.per_unit),
        })),
      };
    case "product": {
      const d = r.device_attributes;
      return {
        ...f,
        kind: r.kind,
        formulation_id: str(r.formulation_id),
        brand_id: str(r.brand_id),
        manufacturer_id: str(r.manufacturer_id),
        name: str(r.name),
        atc_code: str(r.atc_code),
        original_label: str(r.original_label),
        device_size: str(d?.size),
        device_capacity_amount: str(d?.capacity?.amount),
        device_capacity_unit: d?.capacity?.unit ?? "ml",
        device_gauge: str(d?.gauge),
        device_sterile: tri(d?.sterile),
        device_needle: tri(d?.needle_included),
      };
    }
    case "sku":
      return {
        ...f,
        product_id: r.product_id,
        base_unit: r.base_unit,
        presentation: r.presentation,
        contents_amount: str(r.contents?.amount),
        contents_unit: r.contents?.unit ?? "ml",
      };
    case "sku_uom":
      return {
        ...f,
        sku_id: r.sku_id,
        unit_code: r.unit_code,
        numerator: str(r.numerator),
        denominator: str(r.denominator),
        order_multiple: str(r.order_multiple),
        can_sell: r.can_sell,
        can_purchase: r.can_purchase,
      };
    case "barcode":
      return {
        ...f,
        sku_id: r.sku_id,
        unit_code: r.unit_code,
        barcode: r.barcode,
        symbology: r.symbology,
      };
    case "alias":
      return {
        ...f,
        owner_type: r.owner_type,
        owner_id: r.owner_id,
        alias: r.alias,
        source: r.source,
      };
  }
}

const orNull = (v: string) => (v.trim() === "" ? null : v.trim());
const triBool = (v: string) => (v === "" ? null : v === "yes");
/** Whole numbers only; anything else goes to the API as typed text so it names the field. */
const int = (v: string) => (/^\d+$/.test(v.trim()) ? Number(v.trim()) : (v as unknown as number));

/** The request body for a collection, from the form. */
export function toBody(collection: Collection, f: FormState): DraftBody {
  switch (collection) {
    case "ingredients":
      return { name: f.name.trim() };
    case "manufacturers":
      return { name: f.name.trim(), country_code: orNull(f.country_code.toUpperCase()) };
    case "brands":
      return { name: f.name.trim(), manufacturer_id: orNull(f.manufacturer_id) };
    case "formulations":
      return {
        dosage_form: f.dosage_form as S["FormulationRequest"]["dosage_form"],
        route: f.route as S["FormulationRequest"]["route"],
        release_type: f.release_type as S["FormulationRequest"]["release_type"],
        ingredients: f.ingredients.map((l) => ({
          ingredient_id: l.ingredient_id,
          strength: {
            amount: l.amount.trim(),
            unit: l.unit as S["StrengthDto"]["unit"],
            ...(l.per_unit
              ? {
                  per_unit: l.per_unit as NonNullable<S["StrengthDto"]["per_unit"]>,
                  per_amount: orNull(l.per_amount),
                }
              : {}),
          },
        })),
      };
    case "products": {
      const medicine = f.kind === "medicine";
      const device = f.kind === "device";
      return {
        kind: f.kind as S["ProductRequest"]["kind"],
        formulation_id: medicine ? orNull(f.formulation_id) : null,
        atc_code: medicine ? orNull(f.atc_code.toUpperCase()) : null,
        brand_id: orNull(f.brand_id),
        manufacturer_id: orNull(f.manufacturer_id),
        name: orNull(f.name),
        original_label: orNull(f.original_label),
        device_attributes: device
          ? {
              size: orNull(f.device_size),
              capacity: f.device_capacity_amount.trim()
                ? {
                    amount: f.device_capacity_amount.trim(),
                    unit: f.device_capacity_unit as S["ContentsDto"]["unit"],
                  }
                : null,
              gauge: f.device_gauge.trim() ? int(f.device_gauge) : null,
              sterile: triBool(f.device_sterile),
              needle_included: triBool(f.device_needle),
            }
          : null,
      };
    }
    case "skus":
      return {
        product_id: f.product_id,
        base_unit: f.base_unit.trim(),
        presentation: f.presentation.trim(),
        contents: f.contents_amount.trim()
          ? { amount: f.contents_amount.trim(), unit: f.contents_unit as S["ContentsDto"]["unit"] }
          : null,
      };
    case "uoms":
      return {
        sku_id: f.sku_id,
        unit_code: f.unit_code.trim(),
        numerator: int(f.numerator),
        denominator: int(f.denominator || "1"),
        order_multiple: int(f.order_multiple || "1"),
        can_sell: f.can_sell,
        can_purchase: f.can_purchase,
      };
    case "barcodes":
      return {
        sku_id: f.sku_id,
        unit_code: f.unit_code.trim(),
        barcode: f.barcode.replace(/\s+/g, ""),
        symbology: f.symbology as S["BarcodeRequest"]["symbology"],
      };
    case "aliases":
      return {
        owner_type: f.owner_type as S["AliasRequest"]["owner_type"],
        owner_id: f.owner_id,
        alias: f.alias.trim(),
        source: f.source as S["AliasRequest"]["source"],
      };
  }
}
