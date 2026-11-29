import { describe, expect, it } from "vitest";
import type { CatalogueRecord } from "./api";
import { emptyForm, formFromRecord, toBody } from "./formState";

describe("toBody", () => {
  it("sends formulation strengths as exact strings, never floats", () => {
    const body = toBody(
      "formulations",
      emptyForm({
        dosage_form: "suspension",
        ingredients: [
          { ingredient_id: "i1", amount: "0.10", unit: "mg", per_amount: "5", per_unit: "ml" },
        ],
      }),
    );
    expect(body).toMatchObject({
      dosage_form: "suspension",
      ingredients: [
        {
          ingredient_id: "i1",
          strength: { amount: "0.10", unit: "mg", per_amount: "5", per_unit: "ml" },
        },
      ],
    });
  });

  it("leaves the per-volume part out when no per unit is chosen", () => {
    const body = toBody(
      "formulations",
      emptyForm({
        ingredients: [
          { ingredient_id: "i1", amount: "500", unit: "mg", per_amount: "", per_unit: "" },
        ],
      }),
    );
    expect(body).toMatchObject({ ingredients: [{ strength: { amount: "500", unit: "mg" } }] });
    expect(JSON.stringify(body)).not.toContain("per_");
  });

  it("sends whole-number unit factors as integers and anything else as typed, for the API to name", () => {
    expect(
      toBody("uoms", emptyForm({ sku_id: "s1", unit_code: "pack", numerator: "100" })),
    ).toMatchObject({
      numerator: 100,
      denominator: 1,
      order_multiple: 1,
    });
    expect(toBody("uoms", emptyForm({ sku_id: "s1", numerator: "2.5" }))).toMatchObject({
      numerator: "2.5",
    });
  });

  it("drops medicine-only fields from devices and keeps device attributes", () => {
    const body = toBody(
      "products",
      emptyForm({
        kind: "device",
        name: "Syringe 5 ml",
        formulation_id: "f1",
        atc_code: "J01",
        device_capacity_amount: "5",
        device_sterile: "yes",
      }),
    );
    expect(body).toMatchObject({
      kind: "device",
      formulation_id: null,
      atc_code: null,
      name: "Syringe 5 ml",
      device_attributes: {
        capacity: { amount: "5", unit: "ml" },
        sterile: true,
        needle_included: null,
      },
    });
  });

  it("uppercases codes and turns blanks into null", () => {
    expect(toBody("manufacturers", emptyForm({ name: " Cosmos ", country_code: "ke" }))).toEqual({
      name: "Cosmos",
      country_code: "KE",
    });
    expect(toBody("brands", emptyForm({ name: "Amoxil" }))).toEqual({
      name: "Amoxil",
      manufacturer_id: null,
    });
  });

  it("strips spaces from barcodes", () => {
    expect(
      toBody("barcodes", emptyForm({ sku_id: "s", barcode: "4006 3813 33931" })),
    ).toMatchObject({ barcode: "4006381333931" });
  });
});

describe("formFromRecord", () => {
  it("round-trips a formulation draft", () => {
    const record = {
      entity: "formulation",
      id: "f1",
      ingredients: [
        {
          ingredient_id: "i1",
          ingredient_name: "X",
          strength: { amount: "250", unit: "mg", per_amount: "5", per_unit: "ml" },
        },
      ],
      dosage_form: "syrup",
      route: "oral",
      release_type: "immediate",
      display_label: "X 250 mg / 5 ml syrup",
      status: "draft",
      version: 1,
    } as unknown as CatalogueRecord;
    expect(toBody("formulations", formFromRecord(record))).toEqual({
      dosage_form: "syrup",
      route: "oral",
      release_type: "immediate",
      ingredients: [
        {
          ingredient_id: "i1",
          strength: { amount: "250", unit: "mg", per_amount: "5", per_unit: "ml" },
        },
      ],
    });
  });
});
