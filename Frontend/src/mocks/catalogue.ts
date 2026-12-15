//! Mock catalogue, search, stock and audit for mock mode and tests. Synthetic
//! records only. It applies the rules the screens depend on: drafts only are
//! edited, `expected_version` is checked, nobody approves their own work, a
//! rejection needs a comment, and an open duplicate flag blocks approval.

import { delay, http, HttpResponse } from "msw";
import type { Schemas } from "../api/client";
import type { CatalogueRecord, Collection } from "../features/products/api";
import { personas } from "./personas";
import type { TaskSource } from "./taskSource";

type Rec = CatalogueRecord;
type Status = Rec["status"];

const T0 = "2026-11-20T08:00:00Z";
const user = (id: string) =>
  `00000000-0000-4000-8000-0000000000${id}`; /* persona user ids, see personas.ts */
// Catalogue records are drafted by the buyer and approved by the head of main.
const MAKER = user("a8");
const CHECKER = user("ac");
const MAIN = "00000000-0000-4000-8000-0000000000b1";

const ENTITY: Record<Collection, Rec["entity"]> = {
  ingredients: "ingredient",
  manufacturers: "manufacturer",
  brands: "brand",
  formulations: "formulation",
  products: "product",
  skus: "sku",
  uoms: "sku_uom",
  barcodes: "barcode",
  aliases: "alias",
};

let seq = 0;
const nextId = () => `10000000-0000-4000-8000-${String(++seq).padStart(12, "0")}`;

function state(status: Status, by = MAKER, approver = CHECKER) {
  return {
    status,
    version: status === "draft" ? 1 : status === "in_review" ? 2 : 3,
    created_by: by,
    created_at: T0,
    updated_by: by,
    updated_at: T0,
    submitted_by: status === "draft" ? null : by,
    submitted_at: status === "draft" ? null : T0,
    approved_by: status === "approved" || status === "inactive" ? approver : null,
    approved_at: status === "approved" || status === "inactive" ? T0 : null,
  };
}

interface Store {
  records: Map<string, Rec>;
  flags: Map<string, Schemas["DuplicateFlagDto"]>;
  audit: Schemas["AuditEventDto"][];
  keys: Map<string, string>;
}

let db: Store;

function seed(): Store {
  seq = 0;
  const records = new Map<string, Rec>();
  const add = (r: Rec) => (records.set(r.id, r), r);
  const amox = add({
    entity: "ingredient",
    id: nextId(),
    name: "Amoxicillin (synthetic)",
    ...state("approved"),
  });
  const para = add({
    entity: "ingredient",
    id: nextId(),
    name: "Paracetamol (synthetic)",
    ...state("approved"),
  });
  const mfr = add({
    entity: "manufacturer",
    id: nextId(),
    name: "Synthetic Pharma Ltd",
    country_code: "KE",
    ...state("approved"),
  });
  const f1 = add({
    entity: "formulation",
    id: nextId(),
    ingredients: [
      {
        ingredient_id: amox.id,
        ingredient_name: "Amoxicillin (synthetic)",
        strength: { amount: "500", unit: "mg" },
      },
    ],
    dosage_form: "capsule",
    route: "oral",
    release_type: "immediate",
    display_label: "Amoxicillin (synthetic) 500 mg capsule",
    ...state("approved"),
  });
  const p1 = add({
    entity: "product",
    id: nextId(),
    kind: "medicine",
    formulation_id: f1.id,
    manufacturer_id: mfr.id,
    manufacturer_verified: true,
    brand_id: null,
    device_attributes: null,
    name: null,
    original_label: null,
    atc_code: "J01CA04",
    display_label: "Amoxicillin (synthetic) 500 mg capsule",
    ...state("approved"),
  });
  const s1 = add({
    entity: "sku",
    id: nextId(),
    product_id: p1.id,
    stock_code: "SKU-000001",
    base_unit: "capsule",
    presentation: "box",
    contents: null,
    display_label: "Amoxicillin (synthetic) 500 mg capsule, box",
    ...state("approved"),
  });
  add({
    entity: "sku_uom",
    id: nextId(),
    sku_id: s1.id,
    unit_code: "pack",
    conversion_version: 1,
    numerator: 100,
    denominator: 1,
    can_sell: true,
    can_purchase: true,
    order_multiple: 1,
    ...state("approved"),
  });
  add({
    entity: "barcode",
    id: nextId(),
    sku_id: s1.id,
    unit_code: "pack",
    barcode: "4006381333931",
    symbology: "gtin13",
    lookup_key: "04006381333931",
    ...state("approved"),
  });
  // Waiting for review: the head of main approves the buyer's; the head of main's own
  // submissions wait for someone else (another head of branch or an admin).
  add({
    entity: "ingredient",
    id: nextId(),
    name: "Ibuprofen (synthetic)",
    ...state("in_review", CHECKER),
  });
  add({
    entity: "ingredient",
    id: nextId(),
    name: "Cetirizine (synthetic)",
    ...state("in_review", MAKER),
  });
  add({
    entity: "brand",
    id: nextId(),
    name: "Synthamol",
    manufacturer_id: mfr.id,
    ...state("draft"),
  });
  const b2 = add({
    entity: "brand",
    id: nextId(),
    name: "Synthamol Plus",
    manufacturer_id: mfr.id,
    ...state("in_review", CHECKER),
  });
  const b1 = [...records.values()].find((r) => r.entity === "brand" && r.name === "Synthamol")!;
  const flagId = nextId();
  const flags = new Map([
    [
      flagId,
      {
        id: flagId,
        entity: "brand" as const,
        entity_id: b2.id,
        candidate_id: b1.id,
        reason: "similar_name",
        resolution: "open" as const,
        created_at: T0,
        version: 1,
      },
    ],
  ]);
  void para;
  return { records, flags, audit: [], keys: new Map() };
}

db = seed();

export function resetCatalogue(): void {
  db = seed();
}

/** The live record store, for the products-module mock (it adds its own synthetic products). */
export function catalogueRecords(): Map<string, Rec> {
  return db.records;
}

/** The order-entry sample (Panadol, Generic Paracetamol, Piriton: plan `sales-module-unified`):
 *  the products-module mock adds them; they show in search, stock and customer prices only, so
 *  the catalogue, products, pricing and procurement lists other tests count stay as they were. */
export const salesSample = new Set<string>();
/** The sample products' brand names, by product id. */
export const salesSampleBrand = new Map<string, string>();

type SkuStock = Schemas["SkuStockDto"];
let sampleStock: (skuId: string, branchId: string) => SkuStock | null = () => null;
/** The products-module mock gives the sample SKUs' real stock (from its lots) to the search. */
export function sampleStockFrom(fn: (skuId: string, branchId: string) => SkuStock | null): void {
  sampleStock = fn;
}

/** Approved SKUs with their approved units, for the procurement mock. */
export function approvedSkuUnits(): Array<{
  sku: Extract<Rec, { entity: "sku" }>;
  units: Array<Extract<Rec, { entity: "sku_uom" }>>;
}> {
  const all = [...db.records.values()];
  return all
    .filter(
      (r): r is Extract<Rec, { entity: "sku" }> =>
        r.entity === "sku" && r.status === "approved" && !salesSample.has(r.id),
    )
    .map((sku) => ({
      sku,
      units: all.filter(
        (u): u is Extract<Rec, { entity: "sku_uom" }> =>
          u.entity === "sku_uom" && u.status === "approved" && u.sku_id === sku.id,
      ),
    }));
}

function err(
  status: number,
  code: string,
  message: string,
  fields: Array<{ field: string; message: string }> = [],
) {
  return HttpResponse.json(
    {
      code,
      message,
      request_id: `mock-${Math.random().toString(16).slice(2, 10)}`,
      details: { fields },
    },
    { status },
  );
}

function who(request: Request) {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function perms(me: NonNullable<ReturnType<typeof who>>) {
  const s = new Set(me.organization_permissions);
  for (const b of me.branches) for (const p of b.permissions) s.add(p);
  return s;
}

function log(action: string, r: Rec, actor: string, reason: string | null = null) {
  db.audit.push({
    id: nextId(),
    action: `catalogue.${r.entity}.${action}`,
    actor_type: "user",
    actor_user_id: actor,
    object_type: r.entity,
    object_id: r.id,
    changes: {},
    occurred_at: new Date().toISOString(),
    reason,
  });
}

const ENTITY_COLLECTION: Record<Rec["entity"], Collection> = {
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

/** Catalogue records in review, and reviews decided, as My Tasks lists them (mocks/tasks.ts). */
export function catalogueTaskSources(): TaskSource[] {
  const name = (id: string | null) =>
    personas.find((p) => !("error" in p.me) && p.me.user_id === id)?.name ?? null;
  const row = (r: Rec, at: string, by: string | null) => ({
    type: "catalogue" as const,
    document_id: r.id,
    number: null,
    title: title(r),
    collection: ENTITY_COLLECTION[r.entity],
    agreement_id: null,
    agreement_new: false,
    line_no: null,
    requested_by: name(by),
    requested_at: at,
    branch: null,
    stake: [{ kind: "record" as const, record_type: r.entity.replace("_", " ") }],
  });
  const base = { permission: "catalogue.approve", checkedAt: null };
  const out: TaskSource[] = [];
  for (const r of db.records.values()) {
    if (r.status === "in_review" && r.submitted_at)
      out.push({
        ...base,
        task: row(r, r.submitted_at, r.submitted_by ?? null),
        waiting: true,
        makers: [r.created_by, r.updated_by, r.submitted_by].filter((x): x is string => !!x),
        decidedBy: null,
        decision: null,
        decidedAt: null,
      });
    else if (r.approved_by && r.approved_at)
      out.push({
        ...base,
        task: row(r, r.submitted_at ?? r.created_at, r.submitted_by ?? r.created_by),
        waiting: false,
        makers: [],
        decidedBy: r.approved_by,
        decision: "approved",
        decidedAt: r.approved_at,
      });
  }
  for (const e of db.audit.filter((e) => e.action.endsWith(".rejected"))) {
    const r = db.records.get(e.object_id ?? "");
    if (r)
      out.push({
        ...base,
        task: row(r, r.created_at, r.created_by),
        waiting: false,
        makers: [],
        decidedBy: e.actor_user_id ?? null,
        decision: "rejected",
        decidedAt: e.occurred_at,
      });
  }
  return out;
}

function title(r: Rec): string {
  switch (r.entity) {
    case "ingredient":
    case "manufacturer":
    case "brand":
      return r.name;
    case "formulation":
    case "product":
    case "sku":
      return r.display_label;
    default:
      return r.id;
  }
}

/** Build a record from a request body; returns field errors when something is missing. */
function build(collection: Collection, body: Record<string, unknown>, base: Rec | null) {
  const fields: Array<{ field: string; message: string }> = [];
  const need = (k: string) => {
    if (body[k] == null || body[k] === "")
      fields.push({ field: k, message: `${k.replace(/_/g, " ")} is required` });
  };
  const common = { id: base?.id ?? nextId() };
  let r: Rec | null = null;
  switch (collection) {
    case "ingredients":
    case "manufacturers":
    case "brands":
      need("name");
      r = { ...(body as object), ...common, entity: ENTITY[collection] } as Rec;
      break;
    case "formulations": {
      const lines =
        (body.ingredients as Array<{ ingredient_id: string; strength: Schemas["StrengthDto"] }>) ??
        [];
      lines.forEach((l, i) => {
        if (!l.ingredient_id)
          fields.push({
            field: `ingredients[${i}].ingredient_id`,
            message: "choose an ingredient",
          });
        if (!/^\d+(\.\d+)?$/.test(l.strength?.amount ?? ""))
          fields.push({
            field: `ingredients[${i}].strength.amount`,
            message: 'amount must be a plain decimal number such as "500" or "0.25"',
          });
      });
      const parts = lines.map((l) => {
        const ing = db.records.get(l.ingredient_id);
        return { ...l, ingredient_name: ing && ing.entity === "ingredient" ? ing.name : "?" };
      });
      r = {
        ...(body as object),
        ...common,
        entity: "formulation",
        ingredients: parts,
        display_label: `${parts.map((p) => `${p.ingredient_name} ${p.strength.amount} ${p.strength.unit}`).join(" + ")} ${String(body.dosage_form)}`,
      } as Rec;
      break;
    }
    case "products": {
      const f = body.formulation_id ? db.records.get(String(body.formulation_id)) : null;
      if (body.kind === "medicine" && !body.formulation_id)
        fields.push({ field: "formulation_id", message: "a medicine needs a formulation" });
      if (body.kind !== "medicine" && !body.name)
        fields.push({ field: "name", message: "name is required for devices and other items" });
      r = {
        ...(body as object),
        ...common,
        entity: "product",
        manufacturer_verified: true,
        display_label: String(
          body.name || (f && f.entity === "formulation" ? f.display_label : "Product"),
        ),
      } as Rec;
      break;
    }
    case "skus": {
      need("product_id");
      need("base_unit");
      need("presentation");
      const p = db.records.get(String(body.product_id));
      r = {
        ...(body as object),
        ...common,
        entity: "sku",
        stock_code:
          base && base.entity === "sku" ? base.stock_code : `SKU-${String(seq).padStart(6, "0")}`,
        display_label: `${p ? title(p) : "SKU"}, ${String(body.presentation)}`,
      } as Rec;
      break;
    }
    case "uoms":
      need("sku_id");
      need("unit_code");
      if (!Number.isInteger(body.numerator) || (body.numerator as number) < 1)
        fields.push({ field: "numerator", message: "must be a whole number of base units" });
      r = {
        denominator: 1,
        order_multiple: 1,
        ...(body as object),
        ...common,
        entity: "sku_uom",
        conversion_version: 1,
      } as Rec;
      break;
    case "barcodes":
      need("sku_id");
      need("barcode");
      r = {
        ...(body as object),
        ...common,
        entity: "barcode",
        lookup_key: String(body.barcode).padStart(14, "0"),
      } as Rec;
      break;
    case "aliases":
      need("owner_id");
      need("alias");
      r = { ...(body as object), ...common, entity: "alias" } as Rec;
      break;
  }
  delete (r as Record<string, unknown>).expected_version;
  return { record: r!, fields };
}

/** What `q` matches, as the API does: the label, plus the stock code for SKUs. */
function searchText(r: Rec): string {
  switch (r.entity) {
    case "sku":
      return `${r.display_label} ${r.stock_code}`;
    case "sku_uom":
      return r.unit_code;
    case "barcode":
      return r.barcode;
    case "alias":
      return r.alias;
    default:
      return title(r);
  }
}

const visible = (r: Rec, canSeeDrafts: boolean) => canSeeDrafts || r.status === "approved";

export const catalogueHandlers = [
  http.get("*/api/v1/catalogue/search", async ({ request }) => {
    await delay(120);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const url = new URL(request.url);
    const sp = url.searchParams;
    const q = (sp.get("q") ?? "").toLowerCase();
    const branch = sp.get("branch_id");
    const form = sp.get("dosage_form");
    const strength = sp.get("strength");
    const availableOnly = sp.get("available_only") === "true";
    const alternatives = sp.get("alternatives") === "true";
    if (availableOnly && !branch)
      return err(422, "VALIDATION_FAILED", "request validation failed", [
        { field: "available_only", message: "needs branch_id" },
      ]);
    if (strength && strength.length > 40)
      return err(422, "VALIDATION_FAILED", "request validation failed", [
        { field: "strength", message: "40 characters at most" },
      ]);
    type Product = Extract<Rec, { entity: "product" }>;
    type Formulation = Extract<Rec, { entity: "formulation" }>;
    const formulation = (p: Product): Formulation | null => {
      const f = p.formulation_id ? db.records.get(p.formulation_id) : null;
      return f && f.entity === "formulation" ? f : null;
    };
    const strengthOf = (f: Formulation | null) =>
      f && f.ingredients.length
        ? [...f.ingredients]
            .sort((a, b) => a.ingredient_name.localeCompare(b.ingredient_name))
            .map((i) => `${i.strength.amount} ${i.strength.unit}`)
            .join(" + ")
        : null;
    const squash = (t: string) => t.replace(/\s+/g, "").toLowerCase();
    /** Same active ingredients at the same strengths. */
    const actives = (f: Formulation | null) =>
      f
        ? f.ingredients
            .map((i) => `${i.ingredient_id}:${squash(`${i.strength.amount}${i.strength.unit}`)}`)
            .sort()
            .join("|")
        : "";
    const approved = [...db.records.values()].filter(
      (r): r is Product => r.entity === "product" && r.status === "approved",
    );
    const skusOf = (p: Product) =>
      [...db.records.values()].filter(
        (r): r is Extract<Rec, { entity: "sku" }> =>
          r.entity === "sku" && r.product_id === p.id && r.status === "approved",
      );
    // Older products keep the MAIN figures the older screens and tests were written against;
    // elsewhere (and for the sample) the real batches count.
    const stock = (p: Product, id: string, first: string | undefined): SkuStock => {
      if (branch && (salesSample.has(p.id) || branch !== MAIN))
        return (
          sampleStock(id, branch) ?? {
            available: 0,
            on_hand: 0,
            reserved: 0,
            available_to_promise: 0,
          }
        );
      return branch === MAIN && id === first
        ? { available: 1200, on_hand: 1300, reserved: 200, available_to_promise: 1000 }
        : { available: 0, on_hand: 0, reserved: 0, available_to_promise: 0 };
    };
    const narrowed = (p: Product) => {
      const f = formulation(p);
      if (form && f?.dosage_form !== form) return false;
      if (strength) {
        const want = squash(strength);
        const whole = strengthOf(f);
        if (
          !whole ||
          (squash(whole) !== want &&
            !f!.ingredients.some((i) => squash(`${i.strength.amount}${i.strength.unit}`) === want))
        )
          return false;
      }
      return true;
    };
    const hit = (p: Product, alternativeOf: string | null): Schemas["SearchHitDto"] => {
      const skus = skusOf(p);
      const f = formulation(p);
      const figures = (id: string) => stock(p, id, skus[0]?.id);
      return {
        product_id: p.id,
        kind: p.kind,
        display_label: p.display_label,
        brand_name: salesSampleBrand.get(p.id) ?? null,
        manufacturer_verified: true,
        manufacturer_name: "Synthetic Pharma Ltd",
        generic_names: f ? f.ingredients.map((i) => i.ingredient_name).sort() : [],
        dosage_form: f?.dosage_form,
        route: f?.route,
        strength: strengthOf(f),
        atc_code: p.atc_code,
        tier: "prefix",
        matched_on: "name",
        alternative_of: alternativeOf,
        available: branch ? skus.reduce((n, s) => n + figures(s.id).available, 0) : null,
        available_to_promise: branch
          ? skus.reduce((n, s) => n + figures(s.id).available_to_promise, 0)
          : null,
        skus: skus.map((s) => ({
          id: s.id,
          stock_code: s.stock_code,
          display_label: s.display_label,
          base_unit: s.base_unit,
          stock: branch ? figures(s.id) : null,
        })),
      } as Schemas["SearchHitDto"];
    };
    const text = (p: Product) => {
      const f = formulation(p);
      return [
        p.display_label,
        salesSampleBrand.get(p.id) ?? "",
        ...(f ? f.ingredients.map((i) => i.ingredient_name) : []),
        ...skusOf(p).map((s) => s.stock_code),
      ]
        .join(" ")
        .toLowerCase();
    };
    const keep = (h: Schemas["SearchHitDto"]) =>
      !availableOnly || (h.available_to_promise ?? 0) > 0;
    const matches = approved.filter((p) => text(p).includes(q) && narrowed(p));
    const items = matches.map((p) => hit(p, null)).filter(keep);
    if (alternatives) {
      const seen = new Set(matches.map((p) => p.id));
      // The order-entry sample's products first, so the design's generic leads the list.
      const ranked = [...approved].sort(
        (a, b) => Number(salesSample.has(b.id)) - Number(salesSample.has(a.id)),
      );
      for (const m of matches) {
        const key = actives(formulation(m));
        if (!key) continue;
        for (const p of ranked)
          if (!seen.has(p.id) && actives(formulation(p)) === key && narrowed(p)) {
            seen.add(p.id);
            const h = hit(p, m.id);
            if (keep(h)) items.push(h);
          }
      }
    }
    return HttpResponse.json({ items, truncated: false, branch_id: branch });
  }),

  http.get("*/api/v1/audit-events", ({ request }) => {
    const id = new URL(request.url).searchParams.get("object_id");
    return HttpResponse.json({
      items: db.audit.filter((e) => e.object_id === id),
      next_cursor: null,
    });
  }),

  http.post("*/api/v1/catalogue/duplicate-flags/:flagId/resolve", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const flag = db.flags.get(String(params.flagId));
    if (!flag) return err(404, "NOT_FOUND", "no such flag");
    const body = (await request.json()) as Schemas["ResolveFlagRequest"];
    if (body.expected_version !== flag.version)
      return err(409, "VERSION_CONFLICT", "the flag changed");
    const next = {
      ...flag,
      resolution: body.resolution,
      resolution_note: body.note ?? null,
      resolved_by: me.user_id,
      resolved_at: new Date().toISOString(),
      version: flag.version + 1,
    };
    db.flags.set(flag.id, next);
    return HttpResponse.json(next);
  }),

  http.get("*/api/v1/catalogue/:collection", async ({ params, request }) => {
    await delay(80);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const collection = params.collection as Collection;
    const url = new URL(request.url);
    const status = url.searchParams.get("status");
    const parent = url.searchParams.get("parent_id");
    const q = url.searchParams.get("q")?.trim();
    const limit = Number(url.searchParams.get("limit") ?? 50);
    const after = url.searchParams.get("after");
    const p = perms(me);
    const drafts = p.has("catalogue.draft") || p.has("catalogue.approve");
    let rows = [...db.records.values()].filter(
      (r) =>
        r.entity === ENTITY[collection] &&
        visible(r, drafts) &&
        (!status || r.status === status) &&
        (!!parent || !salesSample.has(r.id)),
    );
    if (parent)
      rows = rows.filter(
        (r) =>
          (r.entity === "sku" && r.product_id === parent) ||
          ("sku_id" in r && r.sku_id === parent) ||
          ("owner_id" in r && r.owner_id === parent),
      );
    if (q) {
      if (!/[\p{L}\p{N}]/u.test(q))
        return err(422, "VALIDATION_FAILED", "request validation failed", [
          { field: "q", message: "type at least one letter or digit" },
        ]);
      // Same rule as the API: the query starts a word, ignoring case and punctuation.
      const norm = (t: string) =>
        ` ${t
          .toLowerCase()
          .replace(/[^\p{L}\p{N}]+/gu, " ")
          .trim()}`;
      rows = rows.filter((r) => norm(searchText(r)).includes(norm(q)));
    }
    const start = after ? rows.findIndex((r) => r.id === after) + 1 : 0;
    const page = rows.slice(start, start + limit);
    return HttpResponse.json({
      items: page,
      next_cursor: start + limit < rows.length ? page[page.length - 1]?.id : null,
    });
  }),

  http.get("*/api/v1/catalogue/:collection/:id/duplicate-flags", ({ params }) =>
    HttpResponse.json(
      [...db.flags.values()].filter(
        (f) => f.entity_id === params.id || f.candidate_id === params.id,
      ),
    ),
  ),

  http.get("*/api/v1/catalogue/:collection/:id", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const r = db.records.get(String(params.id));
    const p = perms(me);
    if (!r || !visible(r, p.has("catalogue.draft") || p.has("catalogue.approve")))
      return err(404, "NOT_FOUND", "no such record");
    return HttpResponse.json(r);
  }),

  http.post("*/api/v1/catalogue/:collection", async ({ params, request }) => {
    await delay(120);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!perms(me).has("catalogue.draft"))
      return err(403, "FORBIDDEN", "catalogue.draft is required");
    const key = request.headers.get("Idempotency-Key");
    if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
    const replay = db.keys.get(key);
    if (replay) return HttpResponse.json(db.records.get(replay), { status: 201 });
    const collection = params.collection as Collection;
    const body = (await request.json()) as Record<string, unknown>;
    const { record, fields } = build(collection, body, null);
    if (fields.length) return err(422, "VALIDATION_FAILED", "request validation failed", fields);
    if (
      "name" in record &&
      record.name &&
      [...db.records.values()].some(
        (r) =>
          r.entity === record.entity &&
          "name" in r &&
          String(r.name ?? "").toLowerCase() === String(record.name).toLowerCase(),
      )
    )
      return err(409, "DUPLICATE_CODE", `a ${record.entity} with that name already exists`);
    const full = {
      ...record,
      ...state("draft", me.user_id),
      created_at: new Date().toISOString(),
      updated_at: new Date().toISOString(),
    } as Rec;
    db.records.set(full.id, full);
    db.keys.set(key, full.id);
    log("created", full, me.user_id);
    return HttpResponse.json(full, { status: 201 });
  }),

  http.put("*/api/v1/catalogue/:collection/:id", async ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const r = db.records.get(String(params.id));
    if (!r) return err(404, "NOT_FOUND", "no such record");
    const body = (await request.json()) as Record<string, unknown>;
    if (r.status !== "draft") return err(409, "INVALID_STATE", "only drafts can be edited");
    if (body.expected_version !== r.version)
      return err(409, "VERSION_CONFLICT", "the record changed since you read it");
    const { record, fields } = build(params.collection as Collection, body, r);
    if (fields.length) return err(422, "VALIDATION_FAILED", "request validation failed", fields);
    const next = {
      ...r,
      ...record,
      version: r.version + 1,
      updated_by: me.user_id,
      updated_at: new Date().toISOString(),
    } as Rec;
    db.records.set(r.id, next);
    log("updated", next, me.user_id);
    return HttpResponse.json(next);
  }),

  http.post("*/api/v1/catalogue/:collection/:id/:step", async ({ params, request }) => {
    await delay(120);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const r = db.records.get(String(params.id));
    if (!r) return err(404, "NOT_FOUND", "no such record");
    const { comment } = (await request.json()) as { comment?: string | null };
    const p = perms(me);
    const now = new Date().toISOString();
    const save = (patch: Partial<Rec>, action: string) => {
      const next = { ...r, ...patch, version: r.version + 1, updated_at: now } as Rec;
      db.records.set(r.id, next);
      log(action, next, me.user_id, comment ?? null);
      return HttpResponse.json(next);
    };
    switch (params.step) {
      case "submit":
        if (!p.has("catalogue.draft")) return err(403, "FORBIDDEN", "catalogue.draft is required");
        if (r.status !== "draft") return err(409, "INVALID_STATE", "only drafts can be submitted");
        return save(
          { status: "in_review", submitted_by: me.user_id, submitted_at: now },
          "submitted",
        );
      case "approve":
        if (!p.has("catalogue.approve"))
          return err(403, "FORBIDDEN", "catalogue.approve is required");
        if (r.status !== "in_review")
          return err(409, "INVALID_STATE", "only records in review can be approved");
        if ([r.created_by, r.updated_by, r.submitted_by].includes(me.user_id))
          return err(403, "SELF_APPROVAL", "the maker of a record cannot approve it");
        if (
          [...db.flags.values()].some(
            (f) => f.resolution === "open" && (f.entity_id === r.id || f.candidate_id === r.id),
          )
        )
          return err(409, "DUPLICATE_FLAG_OPEN", "an open duplicate flag must be answered first");
        return save({ status: "approved", approved_by: me.user_id, approved_at: now }, "approved");
      case "reject":
        if (!p.has("catalogue.approve"))
          return err(403, "FORBIDDEN", "catalogue.approve is required");
        if (r.status !== "in_review")
          return err(409, "INVALID_STATE", "only records in review can be rejected");
        if (!comment)
          return err(422, "VALIDATION_FAILED", "a rejection needs a comment", [
            { field: "comment", message: "required" },
          ]);
        return save({ status: "draft", submitted_by: null, submitted_at: null }, "rejected");
      case "deactivate":
        if (!p.has("catalogue.approve"))
          return err(403, "FORBIDDEN", "catalogue.approve is required");
        if (r.status !== "approved")
          return err(409, "INVALID_STATE", "only approved records can be deactivated");
        return save({ status: "inactive" }, "deactivated");
    }
    return err(404, "NOT_FOUND", "unknown step");
  }),
];
