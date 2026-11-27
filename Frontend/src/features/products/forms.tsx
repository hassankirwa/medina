//! Draft form fields, one set per record type (F2.3).

import { Plus, Trash2 } from "lucide-react";
import type { Dispatch, SetStateAction } from "react";
import { CheckboxField, SelectField, TextField, type Option } from "../../components/Form";
import { useAllRecords, type Collection } from "./api";
import {
  ALIAS_SOURCES,
  CONTENT_UNITS,
  DOSAGE_FORMS,
  EMPTY_LINE,
  enumOptions,
  OWNER_COLLECTION,
  OWNER_TYPES,
  PER_UNITS,
  RELEASE_TYPES,
  ROUTES,
  STRENGTH_UNITS,
  SYMBOLOGIES,
  type FormState,
  type IngredientLine,
  type S,
} from "./formState";
import { humanize, recordTitle, STATUS_LABEL, UNIT_CODES } from "./labels";

/** Pick an existing record. Lists every status a steward can see; unapproved ones say so. */
function RecordSelect({
  label,
  collection,
  value,
  onChange,
  error,
  optional,
  hint,
}: {
  label: string;
  collection: Collection;
  value: string;
  onChange: (v: string) => void;
  error?: string;
  optional?: boolean;
  hint?: string;
}) {
  const records = useAllRecords(collection);
  const options = (records.data ?? [])
    .filter((r) => r.status !== "inactive" || r.id === value)
    .map((r) => ({
      value: r.id,
      label:
        r.status === "approved" ? recordTitle(r) : `${recordTitle(r)} (${STATUS_LABEL[r.status]})`,
    }));
  return (
    <SelectField
      label={label}
      value={value}
      onChange={onChange}
      options={options}
      placeholder={records.isPending ? "Loading…" : optional ? "None" : "Choose…"}
      error={error}
      hint={hint ?? (records.error ? "Couldn't load the list." : undefined)}
    />
  );
}

const yesNo: Option[] = [
  { value: "yes", label: "Yes" },
  { value: "no", label: "No" },
];

/** The fields for one record type. `errors` are the API's field errors, by path. */
export function RecordFields({
  collection,
  form,
  setForm,
  errors,
  editing,
}: {
  collection: Collection;
  form: FormState;
  setForm: Dispatch<SetStateAction<FormState>>;
  errors: Record<string, string>;
  editing: boolean;
}) {
  const set =
    <K extends keyof FormState>(k: K) =>
    (v: FormState[K]) =>
      setForm((f) => ({ ...f, [k]: v }));
  const units = (
    <datalist id="unit-codes">
      {UNIT_CODES.map((u) => (
        <option key={u} value={u} />
      ))}
    </datalist>
  );

  switch (collection) {
    case "ingredients":
      return (
        <TextField
          label="Name"
          value={form.name}
          onChange={set("name")}
          error={errors.name}
          hint="The generic (INN) name, e.g. Amoxicillin."
          required
        />
      );
    case "manufacturers":
      return (
        <div className="grid gap-4 sm:grid-cols-[1fr_10rem]">
          <TextField
            label="Name"
            value={form.name}
            onChange={set("name")}
            error={errors.name}
            required
          />
          <TextField
            label="Country code"
            value={form.country_code}
            onChange={set("country_code")}
            error={errors.country_code}
            placeholder="KE"
            hint="Two letters, optional."
          />
        </div>
      );
    case "brands":
      return (
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            label="Brand name"
            value={form.name}
            onChange={set("name")}
            error={errors.name}
            required
          />
          <RecordSelect
            label="Manufacturer"
            collection="manufacturers"
            value={form.manufacturer_id}
            onChange={set("manufacturer_id")}
            error={errors.manufacturer_id}
            optional
          />
        </div>
      );
    case "formulations":
      return (
        <div className="space-y-5">
          <div className="grid gap-4 sm:grid-cols-3">
            <SelectField
              label="Dosage form"
              value={form.dosage_form}
              onChange={set("dosage_form")}
              options={enumOptions(DOSAGE_FORMS)}
              error={errors.dosage_form}
            />
            <SelectField
              label="Route"
              value={form.route}
              onChange={set("route")}
              options={enumOptions(ROUTES)}
              error={errors.route}
            />
            <SelectField
              label="Release"
              value={form.release_type}
              onChange={set("release_type")}
              options={enumOptions(RELEASE_TYPES)}
              error={errors.release_type}
            />
          </div>
          <fieldset className="space-y-3">
            <legend className="mb-1 font-bold text-ink">Ingredients and exact strengths</legend>
            {errors.ingredients && (
              <p role="alert" className="text-sm text-danger">
                {errors.ingredients}
              </p>
            )}
            {form.ingredients.map((line, i) => {
              const setLine = (patch: Partial<IngredientLine>) =>
                setForm((f) => ({
                  ...f,
                  ingredients: f.ingredients.map((l, j) => (j === i ? { ...l, ...patch } : l)),
                }));
              const e = (k: string) =>
                errors[`ingredients[${i}].${k}`] ?? errors[`ingredients.${i}.${k}`];
              return (
                <div
                  key={i}
                  className="grid gap-3 rounded-control border border-line bg-white/70 p-3 sm:grid-cols-[2fr_1fr_6rem_auto] sm:items-end"
                >
                  <RecordSelect
                    label={`Ingredient ${i + 1}`}
                    collection="ingredients"
                    value={line.ingredient_id}
                    onChange={(v) => setLine({ ingredient_id: v })}
                    error={e("ingredient_id")}
                  />
                  <TextField
                    label="Strength"
                    value={line.amount}
                    onChange={(v) => setLine({ amount: v })}
                    inputMode="decimal"
                    placeholder="500"
                    error={e("strength.amount") ?? e("strength")}
                  />
                  <SelectField
                    label="Unit"
                    value={line.unit}
                    onChange={(v) => setLine({ unit: v })}
                    options={enumOptions(STRENGTH_UNITS).map((o) => ({
                      ...o,
                      label: o.value === "percent" ? "%" : o.value,
                    }))}
                  />
                  <button
                    type="button"
                    className="btn btn-ghost px-3"
                    aria-label={`Remove ingredient ${i + 1}`}
                    disabled={form.ingredients.length === 1}
                    onClick={() =>
                      setForm((f) => ({
                        ...f,
                        ingredients: f.ingredients.filter((_, j) => j !== i),
                      }))
                    }
                  >
                    <Trash2 className="size-5" />
                  </button>
                  <div className="grid grid-cols-2 gap-3 sm:col-span-4 sm:grid-cols-[10rem_8rem]">
                    <TextField
                      label="Per amount"
                      value={line.per_amount}
                      onChange={(v) => setLine({ per_amount: v })}
                      inputMode="decimal"
                      placeholder="5"
                      hint="For liquids: 250 mg per 5 ml."
                    />
                    <SelectField
                      label="Per unit"
                      value={line.per_unit}
                      onChange={(v) => setLine({ per_unit: v })}
                      options={enumOptions(PER_UNITS).map((o) => ({ ...o, label: o.value }))}
                      placeholder="—"
                    />
                  </div>
                </div>
              );
            })}
            <button
              type="button"
              className="btn btn-outline"
              onClick={() =>
                setForm((f) => ({ ...f, ingredients: [...f.ingredients, { ...EMPTY_LINE }] }))
              }
            >
              <Plus aria-hidden className="size-5" /> Add ingredient
            </button>
          </fieldset>
        </div>
      );
    case "products":
      return (
        <div className="space-y-4">
          <SelectField
            label="Kind"
            value={form.kind}
            onChange={set("kind")}
            options={enumOptions(["medicine", "device", "other"])}
            error={errors.kind}
          />
          {form.kind === "medicine" && (
            <div className="grid gap-4 sm:grid-cols-[2fr_1fr]">
              <RecordSelect
                label="Formulation"
                collection="formulations"
                value={form.formulation_id}
                onChange={set("formulation_id")}
                error={errors.formulation_id}
              />
              <TextField
                label="ATC code"
                value={form.atc_code}
                onChange={set("atc_code")}
                error={errors.atc_code}
                placeholder="J01CA04"
                hint="Optional, full or partial."
              />
            </div>
          )}
          <div className="grid gap-4 sm:grid-cols-2">
            <RecordSelect
              label="Brand"
              collection="brands"
              value={form.brand_id}
              onChange={set("brand_id")}
              error={errors.brand_id}
              optional
            />
            <RecordSelect
              label="Manufacturer"
              collection="manufacturers"
              value={form.manufacturer_id}
              onChange={set("manufacturer_id")}
              error={errors.manufacturer_id}
              optional
            />
          </div>
          <div className="grid gap-4 sm:grid-cols-2">
            <TextField
              label="Name"
              value={form.name}
              onChange={set("name")}
              error={errors.name}
              hint={
                form.kind === "medicine"
                  ? "Optional for medicines: the label comes from the formulation."
                  : "Required for devices and other items."
              }
              placeholder={form.kind === "device" ? "Disposable syringe 5 ml" : undefined}
            />
            <TextField
              label="Source wording"
              value={form.original_label}
              onChange={set("original_label")}
              error={errors.original_label}
              hint="As the supplier or legacy list wrote it, optional."
            />
          </div>
          {form.kind === "device" && (
            <fieldset className="grid gap-4 rounded-control border border-line bg-white/70 p-4 sm:grid-cols-3">
              <legend className="px-1 font-bold text-ink">Device attributes</legend>
              <TextField
                label="Size"
                value={form.device_size}
                onChange={set("device_size")}
                error={errors["device_attributes.size"]}
                placeholder="Medium"
              />
              <TextField
                label="Capacity"
                value={form.device_capacity_amount}
                onChange={set("device_capacity_amount")}
                inputMode="decimal"
                error={
                  errors["device_attributes.capacity.amount"] ??
                  errors["device_attributes.capacity"]
                }
                placeholder="5"
              />
              <SelectField
                label="Capacity unit"
                value={form.device_capacity_unit}
                onChange={set("device_capacity_unit")}
                options={enumOptions(CONTENT_UNITS).map((o) => ({ ...o, label: o.value }))}
              />
              <TextField
                label="Gauge"
                value={form.device_gauge}
                onChange={set("device_gauge")}
                inputMode="numeric"
                error={errors["device_attributes.gauge"]}
                placeholder="23"
              />
              <SelectField
                label="Sterile"
                value={form.device_sterile}
                onChange={set("device_sterile")}
                options={yesNo}
                placeholder="Not stated"
              />
              <SelectField
                label="Needle included"
                value={form.device_needle}
                onChange={set("device_needle")}
                options={yesNo}
                placeholder="Not stated"
              />
            </fieldset>
          )}
          {errors.device_attributes && (
            <p role="alert" className="text-sm text-danger">
              {errors.device_attributes}
            </p>
          )}
        </div>
      );
    case "skus":
      return (
        <div className="space-y-4">
          {units}
          <RecordSelect
            label="Product"
            collection="products"
            value={form.product_id}
            onChange={set("product_id")}
            error={errors.product_id}
          />
          <div className="grid gap-4 sm:grid-cols-2">
            <TextField
              label="Base unit"
              value={form.base_unit}
              onChange={set("base_unit")}
              list="unit-codes"
              error={errors.base_unit}
              hint="The smallest unit stock is counted in. Locked once approved."
            />
            <TextField
              label="Presentation"
              value={form.presentation}
              onChange={set("presentation")}
              error={errors.presentation}
              placeholder="box"
              hint="How the pack is described, e.g. box, bottle."
            />
          </div>
          <div className="grid gap-4 sm:grid-cols-[1fr_8rem]">
            <TextField
              label="Contents per base unit"
              value={form.contents_amount}
              onChange={set("contents_amount")}
              inputMode="decimal"
              error={errors["contents.amount"] ?? errors.contents}
              placeholder="100"
              hint="Optional, e.g. 100 ml per bottle."
            />
            <SelectField
              label="Unit"
              value={form.contents_unit}
              onChange={set("contents_unit")}
              options={enumOptions(CONTENT_UNITS).map((o) => ({ ...o, label: o.value }))}
            />
          </div>
        </div>
      );
    case "uoms":
      return (
        <div className="space-y-4">
          {units}
          <RecordSelect
            label="SKU"
            collection="skus"
            value={form.sku_id}
            onChange={set("sku_id")}
            error={errors.sku_id}
          />
          <div className="grid gap-4 sm:grid-cols-4">
            <TextField
              label="Unit"
              value={form.unit_code}
              onChange={set("unit_code")}
              list="unit-codes"
              error={errors.unit_code}
            />
            <TextField
              label="Base units in one"
              value={form.numerator}
              onChange={set("numerator")}
              inputMode="numeric"
              error={errors.numerator}
              placeholder="100"
              hint="Whole number."
            />
            <TextField
              label="Divided by"
              value={form.denominator}
              onChange={set("denominator")}
              inputMode="numeric"
              error={errors.denominator}
              hint="1 unless a fraction."
            />
            <TextField
              label="Order multiple"
              value={form.order_multiple}
              onChange={set("order_multiple")}
              inputMode="numeric"
              error={errors.order_multiple}
            />
          </div>
          <div className="flex flex-wrap gap-6">
            <CheckboxField
              label="Can be sold in this unit"
              checked={form.can_sell}
              onChange={set("can_sell")}
            />
            <CheckboxField
              label="Can be bought in this unit"
              checked={form.can_purchase}
              onChange={set("can_purchase")}
            />
          </div>
          {editing && (
            <p className="text-sm text-ink-subtle">
              Approving a new factor retires the unit&apos;s previous version.
            </p>
          )}
        </div>
      );
    case "barcodes":
      return (
        <div className="space-y-4">
          {units}
          <RecordSelect
            label="SKU"
            collection="skus"
            value={form.sku_id}
            onChange={set("sku_id")}
            error={errors.sku_id}
          />
          <div className="grid gap-4 sm:grid-cols-[2fr_1fr_1fr]">
            <TextField
              label="Barcode"
              value={form.barcode}
              onChange={set("barcode")}
              inputMode="numeric"
              error={errors.barcode}
              placeholder="4006381333931"
              hint="GTIN check digit is verified."
            />
            <SelectField
              label="Symbology"
              value={form.symbology}
              onChange={set("symbology")}
              options={SYMBOLOGIES.map((s) => ({
                value: s,
                label: s === "internal" ? "Internal" : s.toUpperCase(),
              }))}
              error={errors.symbology}
            />
            <TextField
              label="On unit"
              value={form.unit_code}
              onChange={set("unit_code")}
              list="unit-codes"
              error={errors.unit_code}
              hint="Needs an approved unit."
            />
          </div>
        </div>
      );
    case "aliases":
      return (
        <div className="space-y-4">
          <div className="grid gap-4 sm:grid-cols-[10rem_1fr]">
            <SelectField
              label="Alias of a"
              value={form.owner_type}
              onChange={(v) => setForm((f) => ({ ...f, owner_type: v, owner_id: "" }))}
              options={enumOptions(OWNER_TYPES).map((o) => ({
                ...o,
                label: o.value === "sku" ? "SKU" : o.label,
              }))}
              error={errors.owner_type}
            />
            <RecordSelect
              label={form.owner_type === "sku" ? "SKU" : humanize(form.owner_type)}
              collection={
                OWNER_COLLECTION[form.owner_type as S["AliasRequest"]["owner_type"]] ?? "products"
              }
              value={form.owner_id}
              onChange={set("owner_id")}
              error={errors.owner_id}
            />
          </div>
          <div className="grid gap-4 sm:grid-cols-[2fr_1fr]">
            <TextField
              label="Alias"
              value={form.alias}
              onChange={set("alias")}
              error={errors.alias}
              placeholder="Amoxy"
              hint="Another name people search by."
            />
            <SelectField
              label="Source"
              value={form.source}
              onChange={set("source")}
              options={enumOptions(ALIAS_SOURCES)}
              error={errors.source}
            />
          </div>
        </div>
      );
  }
}
