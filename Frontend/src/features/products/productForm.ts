//! New / edit product (NewProduct design, screen 4): one page over the catalogue
//! drafts a product is made of (formulation, product, SKU), plus its profile and
//! reorder rules. Identity fields reuse the catalogue draft form state
//! (`FormState`, `toBody`), so this page and the per-record forms send the same
//! bodies. Numbers stay typed strings until they are sent (rule 7: no floats).

import type { Schemas } from "../../api/client";
import type { Formulation, Product, Sku } from "./api";
import { emptyForm, formFromRecord, type FormState, type IngredientLine } from "./formState";
import { humanize } from "./labels";

export type Profile = Schemas["ProductProfileDto"];
export type ProfileBody = Schemas["ProductProfileRequest"];
export type ReorderRule = Schemas["ReorderRuleDto"];
export type Schedule = Schemas["ScheduleDto"];

export interface ProfileForm {
  category_id: string;
  schedule: "" | Schedule;
  ppb_registration_number: string;
  storage_instructions: string;
  cold_chain: boolean;
  /** May be sold to retail outlets without a pharmacy licence (BD-58). */
  general_sale: boolean;
}

export interface RuleForm {
  reorder_at: string;
  max: string;
}

/** How a medicine gets its formulation: typed here as ingredient rows, or an existing one. */
export type FormulationMode = "define" | "pick";

export interface ProductForm {
  /** Formulation, product and SKU fields, as the catalogue draft forms keep them. */
  fields: FormState;
  formulation: FormulationMode;
  profile: ProfileForm;
  /** Reorder levels by branch id, as typed. */
  rules: Record<string, RuleForm>;
}

/** What the server holds now: versions for the next write, statuses for what may change. */
export interface Saved {
  formulation: Formulation | null;
  product: Product | null;
  sku: Sku | null;
  profile: Profile | null;
  /** The rule at each branch whose rules were read (null: no rule there). */
  rules: Record<string, ReorderRule | null>;
}

export const NOTHING_SAVED: Saved = {
  formulation: null,
  product: null,
  sku: null,
  profile: null,
  rules: {},
};

export const EMPTY_PROFILE: ProfileForm = {
  category_id: "",
  schedule: "",
  ppb_registration_number: "",
  storage_instructions: "",
  cold_chain: false,
  general_sale: false,
};

export function emptyProductForm(): ProductForm {
  return {
    fields: emptyForm({ base_unit: "", presentation: "" }),
    formulation: "define",
    profile: { ...EMPTY_PROFILE },
    rules: {},
  };
}

const str = (v: string | null | undefined) => v ?? "";

export function profileFormFrom(p: Profile | null): ProfileForm {
  if (!p) return { ...EMPTY_PROFILE };
  return {
    category_id: p.category?.id ?? "",
    schedule: p.schedule ?? "",
    ppb_registration_number: str(p.ppb_registration_number),
    storage_instructions: str(p.storage_instructions),
    cold_chain: p.cold_chain,
    general_sale: p.general_sale,
  };
}

export function rulesFormFrom(rules: Saved["rules"]): Record<string, RuleForm> {
  const out: Record<string, RuleForm> = {};
  for (const [branch, rule] of Object.entries(rules))
    out[branch] = rule
      ? { reorder_at: String(rule.reorder_at), max: String(rule.max) }
      : { reorder_at: "", max: "" };
  return out;
}

/** The form for what the server holds (edit), or an empty one (new). */
export function productFormFrom(saved: Saved): ProductForm {
  if (!saved.product) return { ...emptyProductForm(), rules: rulesFormFrom(saved.rules) };
  const product = formFromRecord(saved.product);
  const f = saved.formulation ? formFromRecord(saved.formulation) : null;
  const sku = saved.sku ? formFromRecord(saved.sku) : null;
  const fields: FormState = {
    ...product,
    ...(f
      ? {
          dosage_form: f.dosage_form,
          route: f.route,
          release_type: f.release_type,
          ingredients: f.ingredients,
        }
      : {}),
    ...(sku
      ? {
          product_id: sku.product_id,
          base_unit: sku.base_unit,
          presentation: sku.presentation,
          contents_amount: sku.contents_amount,
          contents_unit: sku.contents_unit,
        }
      : { presentation: "" }),
  };
  return {
    fields,
    formulation: formulationMode(saved),
    profile: profileFormFrom(saved.profile),
    rules: rulesFormFrom(saved.rules),
  };
}

/** A draft formulation is edited here; one already in review or approved is only picked. */
export function formulationMode(saved: Saved): FormulationMode {
  if (!saved.product) return "define";
  if (saved.formulation?.status === "draft") return "define";
  return saved.product.formulation_id ? "pick" : "define";
}

/** Which parts this user may change now. Identity is frozen once it leaves draft (ADR 0009). */
export interface Editable {
  product: boolean;
  formulation: boolean;
  sku: boolean;
  /** The profile changes while the product is a draft or approved (not in review or inactive). */
  profile: boolean;
}

export function editable(saved: Saved): Editable {
  const draftOrNew = (r: { status: string } | null) => !r || r.status === "draft";
  const product = draftOrNew(saved.product);
  return {
    product,
    formulation: product && draftOrNew(saved.formulation),
    sku: draftOrNew(saved.sku),
    profile: !saved.product || ["draft", "approved"].includes(saved.product.status),
  };
}

/** The "per" every ingredient row shares (250 mg per 5 ml): taken from the first row. */
export function sharedPer(lines: IngredientLine[]): { per_amount: string; per_unit: string } {
  const first = lines[0];
  return { per_amount: first?.per_amount ?? "", per_unit: first?.per_unit ?? "" };
}

const UNIT: Record<string, string> = { percent: "%", iu: "IU" };

/**
 * The composition as the label reads it: "Amoxicillin 200 mg + Clavulanic acid 28 mg
 * per 5 ml". Amounts are shown exactly as typed; gaps show as placeholders.
 */
export function compositionLabel(lines: IngredientLine[], names: Record<string, string>): string {
  const parts = lines.map((l) => {
    const name = (l.ingredient_id && names[l.ingredient_id]) || "[ingredient]";
    const amount = l.amount.trim() || "?";
    return `${name} ${amount} ${UNIT[l.unit] ?? l.unit}`;
  });
  const { per_amount, per_unit } = sharedPer(lines);
  const per = per_unit
    ? ` per ${per_amount.trim() && per_amount.trim() !== "1" ? `${per_amount.trim()} ` : ""}${per_unit}`
    : "";
  return parts.join(" + ") + per;
}

/** The words search will find the product by, from what has been typed and picked. */
export function searchTerms(input: {
  name: string;
  brand?: string | null;
  ingredients: string[];
  stockCode?: string | null;
}): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  const add = (t: string | null | undefined) => {
    const v = t?.trim();
    if (!v || seen.has(v.toLowerCase())) return;
    seen.add(v.toLowerCase());
    out.push(v);
  };
  add(input.brand);
  add(input.name);
  input.ingredients.forEach(add);
  add(input.stockCode);
  return out;
}

const WHOLE = /^\d+$/;

/** Client-side checks that stop a save before any write, so a half-made product is rare. */
export function missingForSave(form: ProductForm, edit: Editable): Record<string, string> {
  const f = form.fields;
  const errors: Record<string, string> = {};
  if (edit.product) {
    if (f.kind === "medicine" && form.formulation === "pick" && !f.formulation_id)
      errors.formulation_id = "Choose a formulation, or type the ingredients.";
    if (f.kind !== "medicine" && !f.name.trim())
      errors.name = "A name is required for devices and other items.";
  }
  if (edit.formulation && f.kind === "medicine" && form.formulation === "define") {
    f.ingredients.forEach((l, i) => {
      if (!l.ingredient_id) errors[`ingredients[${i}].ingredient_id`] = "Choose an ingredient.";
      if (!/^\d+(\.\d+)?$/.test(l.amount.trim()))
        errors[`ingredients[${i}].strength.amount`] = "Type the amount, e.g. 500 or 0.25.";
    });
  }
  if (edit.sku) {
    if (!f.base_unit.trim()) errors.base_unit = "Choose the unit stock is counted in.";
    if (!f.presentation.trim()) errors.presentation = "Say how it is packed, e.g. bottle or box.";
  }
  Object.assign(errors, ruleErrors(form.rules));
  return errors;
}

/** Reorder levels: whole base units, both or neither, and the maximum above the reorder level. */
export function ruleErrors(rules: Record<string, RuleForm>): Record<string, string> {
  const errors: Record<string, string> = {};
  for (const [branch, r] of Object.entries(rules)) {
    const at = r.reorder_at.trim();
    const max = r.max.trim();
    if (!at && !max) continue;
    if (!WHOLE.test(at)) errors[`rules.${branch}.reorder_at`] = "A whole number, 0 or more.";
    if (!WHOLE.test(max)) errors[`rules.${branch}.max`] = "A whole number.";
    else if (WHOLE.test(at) && Number(max) <= Number(at))
      errors[`rules.${branch}.max`] = "Must be above the reorder level.";
  }
  return errors;
}

export type RuleChange =
  | { kind: "none" }
  | { kind: "set"; body: Schemas["ReorderRuleRequest"] }
  | { kind: "remove"; expected_version: number };

/** What to send for one branch's rule; `ruleErrors` must be clean first. */
export function ruleChange(form: RuleForm | undefined, current: ReorderRule | null): RuleChange {
  const at = form?.reorder_at.trim() ?? "";
  const max = form?.max.trim() ?? "";
  if (!at && !max)
    return current ? { kind: "remove", expected_version: current.version } : { kind: "none" };
  const next = { reorder_at: Number(at), max: Number(max) };
  if (current && current.reorder_at === next.reorder_at && current.max === next.max)
    return { kind: "none" };
  return { kind: "set", body: { expected_version: current?.version ?? 0, ...next } };
}

const orNull = (v: string) => (v.trim() === "" ? null : v.trim());

/** The whole profile (a field left out is cleared), with the version last read. */
export function profileBody(p: ProfileForm, expected_version: number): ProfileBody {
  return {
    expected_version,
    category_id: p.category_id || null,
    schedule: p.schedule || null,
    ppb_registration_number: orNull(p.ppb_registration_number),
    storage_instructions: orNull(p.storage_instructions),
    cold_chain: p.cold_chain,
    general_sale: p.general_sale,
  };
}

/** Writing an unchanged profile would only bump its version and the audit trail. */
export function profileChanged(p: ProfileForm, saved: Profile | null): boolean {
  const a = profileBody(p, 0);
  const b = profileBody(profileFormFrom(saved), 0);
  return JSON.stringify(a) !== JSON.stringify(b);
}

export type CheckTone = "ok" | "warn" | "info";
export interface CheckItem {
  tone: CheckTone;
  text: string;
}

/** The summary's checklist. Warnings never block saving; the reviewer sees them too. */
export function checklist(
  form: ProductForm,
  ctx: {
    categoryName?: string | null;
    barcodes: number | null;
    rulesSet: number;
    /** The wholesale price in force, as shown ("KES 320.00 / box"), when there is one. */
    wholesale?: string | null;
  },
): CheckItem[] {
  const f = form.fields;
  const items: CheckItem[] = [];
  if (f.kind === "medicine") {
    if (form.formulation === "pick")
      items.push(
        f.formulation_id
          ? { tone: "ok", text: "Formulation chosen" }
          : { tone: "warn", text: "No formulation chosen" },
      );
    else {
      const complete = f.ingredients.filter((l) => l.ingredient_id && l.amount.trim()).length;
      const n = f.ingredients.length;
      items.push(
        complete === n
          ? {
              tone: "ok",
              text: `${n} ingredient${n === 1 ? "" : "s"} with strengths`,
            }
          : { tone: "warn", text: `${n - complete} ingredient row(s) incomplete` },
      );
    }
  } else
    items.push(
      f.name.trim() ? { tone: "ok", text: "Name" } : { tone: "warn", text: "Name missing" },
    );
  items.push(
    form.fields.base_unit.trim() && form.fields.presentation.trim()
      ? { tone: "ok", text: `Counted in ${f.base_unit.trim()}, packed as ${f.presentation.trim()}` }
      : { tone: "warn", text: "Base unit or presentation missing" },
  );
  items.push(
    form.profile.category_id
      ? { tone: "ok", text: `Category: ${ctx.categoryName ?? "chosen"}` }
      : { tone: "warn", text: "No category yet" },
  );
  items.push(
    form.profile.schedule
      ? { tone: "ok", text: `Schedule: ${scheduleLabel(form.profile.schedule)}` }
      : { tone: "warn", text: "Schedule not set" },
  );
  if (f.kind === "medicine")
    items.push(
      form.profile.ppb_registration_number.trim()
        ? { tone: "ok", text: "PPB registration no." }
        : { tone: "warn", text: "PPB registration no. missing" },
    );
  items.push(
    ctx.barcodes == null
      ? { tone: "info", text: "Barcodes are added once the SKU is approved" }
      : ctx.barcodes > 0
        ? { tone: "ok", text: `${ctx.barcodes} barcode${ctx.barcodes === 1 ? "" : "s"}` }
        : { tone: "warn", text: "No barcode yet" },
  );
  if (ctx.rulesSet > 0)
    items.push({
      tone: "ok",
      text: `Stock rules at ${ctx.rulesSet} branch${ctx.rulesSet === 1 ? "" : "es"}`,
    });
  items.push(
    ctx.wholesale
      ? { tone: "ok", text: `Wholesale ${ctx.wholesale}` }
      : { tone: "info", text: "Prices are set by price change requests" },
  );
  return items;
}

export const SCHEDULES: Array<{ value: Schedule; label: string; sub: string }> = [
  { value: "otc", label: "OTC", sub: "Over the counter" },
  { value: "rx", label: "Prescription (Rx)", sub: "Needs a prescription" },
];

export function scheduleLabel(s: Schedule | "" | null | undefined): string {
  return SCHEDULES.find((x) => x.value === s)?.label ?? "Not set";
}

export function kindLabel(kind: string): string {
  return humanize(kind);
}

/**
 * One Idempotency-Key per intent (rule 4), for a page that sends several writes.
 * The same key is reused on retry; `done` drops it once the intent succeeded or
 * the API refused the body (a corrected body is a new intent).
 */
export class IntentKeys {
  private keys = new Map<string, string>();
  constructor(private readonly make: () => string = () => crypto.randomUUID()) {}
  key(intent: string): string {
    let k = this.keys.get(intent);
    if (!k) {
      k = this.make();
      this.keys.set(intent, k);
    }
    return k;
  }
  done(intent: string): void {
    this.keys.delete(intent);
  }
}
