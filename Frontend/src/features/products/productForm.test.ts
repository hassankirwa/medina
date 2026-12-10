import { describe, expect, it } from "vitest";
import type { Formulation, Product, Sku } from "./api";
import { EMPTY_LINE } from "./formState";
import {
  checklist,
  compositionLabel,
  editable,
  emptyProductForm,
  IntentKeys,
  missingForSave,
  NOTHING_SAVED,
  productFormFrom,
  profileBody,
  profileChanged,
  ruleChange,
  ruleErrors,
  searchTerms,
  type Profile,
  type Saved,
} from "./productForm";

const review = (status: "draft" | "in_review" | "approved" | "inactive") => ({
  status,
  version: 3,
  created_by: "u1",
  created_at: "2026-11-20T08:00:00Z",
  updated_by: "u1",
  updated_at: "2026-11-20T08:00:00Z",
  submitted_by: null,
  submitted_at: null,
  approved_by: null,
  approved_at: null,
});

const formulation = (status: "draft" | "approved"): Formulation => ({
  entity: "formulation",
  id: "f1",
  dosage_form: "suspension",
  route: "oral",
  release_type: "immediate",
  display_label: "Amoxicillin 200 mg + Clavulanic acid 28 mg suspension",
  ingredients: [
    {
      ingredient_id: "i1",
      ingredient_name: "Amoxicillin",
      strength: { amount: "200", unit: "mg", per_amount: "5", per_unit: "ml" },
    },
    {
      ingredient_id: "i2",
      ingredient_name: "Clavulanic acid",
      strength: { amount: "28", unit: "mg", per_amount: "5", per_unit: "ml" },
    },
  ],
  ...review(status),
});

const product = (status: "draft" | "in_review" | "approved"): Product => ({
  entity: "product",
  id: "p1",
  kind: "medicine",
  formulation_id: "f1",
  brand_id: null,
  manufacturer_id: null,
  manufacturer_verified: false,
  device_attributes: null,
  name: "Synthmentin",
  original_label: null,
  atc_code: null,
  display_label: "Synthmentin",
  ...review(status),
});

const sku = (status: "draft" | "approved"): Sku => ({
  entity: "sku",
  id: "s1",
  product_id: "p1",
  stock_code: "SKU-000009",
  base_unit: "bottle",
  presentation: "bottle",
  contents: { amount: "70", unit: "ml" },
  display_label: "Synthmentin, bottle",
  ...review(status),
});

const profile: Profile = {
  product_id: "p1",
  category: { id: "c1", name: "Antibiotics" },
  schedule: "rx",
  ppb_registration_number: "PPB-1",
  storage_instructions: null,
  cold_chain: false,
  general_sale: false,
  version: 2,
  updated_by: null,
  updated_by_you: false,
  updated_at: null,
};

describe("composition label", () => {
  it("reads like the pack: each ingredient, then the shared per", () => {
    const lines = [
      { ...EMPTY_LINE, ingredient_id: "i1", amount: "200", per_amount: "5", per_unit: "ml" },
      { ...EMPTY_LINE, ingredient_id: "i2", amount: "28", per_amount: "5", per_unit: "ml" },
    ];
    expect(compositionLabel(lines, { i1: "Amoxicillin", i2: "Clavulanic acid" })).toBe(
      "Amoxicillin 200 mg + Clavulanic acid 28 mg per 5 ml",
    );
  });

  it("shows gaps as placeholders and keeps amounts exactly as typed", () => {
    const lines = [
      { ...EMPTY_LINE, amount: "0.250", unit: "percent" },
      { ...EMPTY_LINE, ingredient_id: "i9" },
    ];
    expect(compositionLabel(lines, {})).toBe("[ingredient] 0.250 % + [ingredient] ? mg");
  });
});

describe("loading a product into the form", () => {
  it("joins the product, its draft formulation and SKU, profile and rules", () => {
    const saved: Saved = {
      formulation: formulation("draft"),
      product: product("draft"),
      sku: sku("draft"),
      profile,
      rules: { b1: null },
    };
    const form = productFormFrom(saved);
    expect(form.formulation).toBe("define");
    expect(form.fields.name).toBe("Synthmentin");
    expect(form.fields.ingredients.map((l) => l.amount)).toEqual(["200", "28"]);
    expect(form.fields.presentation).toBe("bottle");
    expect(form.fields.contents_amount).toBe("70");
    expect(form.profile).toMatchObject({ category_id: "c1", schedule: "rx" });
    expect(form.rules.b1).toEqual({ reorder_at: "", max: "" });
  });

  it("only picks a formulation that already left draft", () => {
    const saved = {
      ...NOTHING_SAVED,
      formulation: formulation("approved"),
      product: product("draft"),
    };
    expect(productFormFrom(saved).formulation).toBe("pick");
  });
});

describe("what may change", () => {
  it("freezes identity outside draft but keeps an approved product's profile open", () => {
    expect(editable(NOTHING_SAVED)).toEqual({
      product: true,
      formulation: true,
      sku: true,
      profile: true,
    });
    const approved = editable({
      ...NOTHING_SAVED,
      product: product("approved"),
      sku: sku("approved"),
    });
    expect(approved).toEqual({ product: false, formulation: false, sku: false, profile: true });
    const inReview = editable({ ...NOTHING_SAVED, product: product("in_review") });
    expect(inReview.profile).toBe(false);
  });
});

describe("checks before saving", () => {
  it("names each missing field before any write", () => {
    const form = emptyProductForm();
    const errors = missingForSave(form, editable(NOTHING_SAVED));
    expect(Object.keys(errors).sort()).toEqual([
      "base_unit",
      "ingredients[0].ingredient_id",
      "ingredients[0].strength.amount",
      "presentation",
    ]);
  });

  it("needs a name for items that are not medicines", () => {
    const form = emptyProductForm();
    form.fields = { ...form.fields, kind: "other", base_unit: "piece", presentation: "roll" };
    expect(missingForSave(form, editable(NOTHING_SAVED))).toEqual({
      name: "A name is required for devices and other items.",
    });
  });

  it("checks reorder levels: whole numbers, both or neither, max above the level", () => {
    expect(ruleErrors({ a: { reorder_at: "", max: "" } })).toEqual({});
    expect(ruleErrors({ a: { reorder_at: "10.5", max: "" } })).toEqual({
      "rules.a.reorder_at": "A whole number, 0 or more.",
      "rules.a.max": "A whole number.",
    });
    expect(ruleErrors({ a: { reorder_at: "50", max: "50" } })).toEqual({
      "rules.a.max": "Must be above the reorder level.",
    });
  });
});

describe("reorder rule changes", () => {
  const rule = {
    sku_id: "s1",
    branch_id: "b1",
    reorder_at: 40,
    max: 400,
    version: 4,
    updated_by: "u",
    updated_at: "2026-11-20T08:00:00Z",
  };
  it("sets a new rule with version 0 and integer levels", () => {
    expect(ruleChange({ reorder_at: "40", max: "400" }, null)).toEqual({
      kind: "set",
      body: { expected_version: 0, reorder_at: 40, max: 400 },
    });
  });
  it("sends nothing when unchanged and removes a cleared rule with its version", () => {
    expect(ruleChange({ reorder_at: "40", max: "400" }, rule)).toEqual({ kind: "none" });
    expect(ruleChange({ reorder_at: "", max: "" }, rule)).toEqual({
      kind: "remove",
      expected_version: 4,
    });
    expect(ruleChange(undefined, null)).toEqual({ kind: "none" });
  });
});

describe("profile body", () => {
  it("sends the whole profile, blanks as null", () => {
    expect(
      profileBody(
        {
          category_id: "",
          schedule: "otc",
          ppb_registration_number: "  ",
          storage_instructions: " Keep dry ",
          cold_chain: true,
          general_sale: true,
        },
        0,
      ),
    ).toEqual({
      expected_version: 0,
      category_id: null,
      schedule: "otc",
      ppb_registration_number: null,
      storage_instructions: "Keep dry",
      cold_chain: true,
      general_sale: true,
    });
  });
  it("is only written when something changed", () => {
    const form = productFormFrom({ ...NOTHING_SAVED, product: product("approved"), profile });
    expect(profileChanged(form.profile, profile)).toBe(false);
    expect(profileChanged({ ...form.profile, cold_chain: true }, profile)).toBe(true);
    expect(profileChanged({ ...form.profile, general_sale: true }, profile)).toBe(true);
    expect(profileChanged(emptyProductForm().profile, null)).toBe(false);
  });
});

describe("summary", () => {
  it("lists what is done, what is missing, and what waits for other phases", () => {
    const form = productFormFrom({
      formulation: formulation("draft"),
      product: product("draft"),
      sku: sku("draft"),
      profile: { ...profile, ppb_registration_number: null },
      rules: {},
    });
    const items = checklist(form, { categoryName: "Antibiotics", barcodes: null, rulesSet: 0 });
    expect(items.map((i) => `${i.tone}: ${i.text}`)).toEqual([
      "ok: 2 ingredients with strengths",
      "ok: Counted in bottle, packed as bottle",
      "ok: Category: Antibiotics",
      "ok: Schedule: Prescription (Rx)",
      "warn: PPB registration no. missing",
      "info: Barcodes are added once the SKU is approved",
      "info: Prices are set by price change requests",
    ]);
  });

  it("lists search words once each", () => {
    expect(
      searchTerms({
        name: "Synthmentin",
        brand: "synthmentin",
        ingredients: ["Amox"],
        stockCode: "SKU-1",
      }),
    ).toEqual(["synthmentin", "Amox", "SKU-1"]);
  });
});

describe("intent keys", () => {
  it("reuses a key until the intent is done, then makes a new one", () => {
    let n = 0;
    const keys = new IntentKeys(() => `k${++n}`);
    expect(keys.key("create:products")).toBe("k1");
    expect(keys.key("create:products")).toBe("k1");
    expect(keys.key("profile:p1")).toBe("k2");
    keys.done("create:products");
    expect(keys.key("create:products")).toBe("k3");
  });
});
