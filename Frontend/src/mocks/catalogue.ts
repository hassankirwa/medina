//! Mock catalogue, search, stock and audit for mock mode and tests. Synthetic
//! records only. It applies the rules the screens depend on: drafts only are
//! edited, `expected_version` is checked, nobody approves their own work, a
//! rejection needs a comment, and an open duplicate flag blocks approval.

import { delay, http, HttpResponse } from "msw";
import type { Schemas } from "../api/client";
import type { CatalogueRecord, Collection } from "../features/products/api";
import { personas } from "./personas";

type Rec = CatalogueRecord;
type Status = Rec["status"];

const T0 = "2026-11-20T08:00:00Z";
const user = (id: string) =>
  `00000000-0000-4000-8000-0000000000${id}`; /* persona user ids, see personas.ts */
const STEWARD = user("a6");
const STEWARD2 = user("a7");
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

function state(status: Status, by = STEWARD, approver = STEWARD2) {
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
  // Waiting for review: one by each steward, so each sees one they may approve.
  add({
    entity: "ingredient",
    id: nextId(),
    name: "Ibuprofen (synthetic)",
    ...state("in_review", STEWARD2),
  });
  add({
    entity: "ingredient",
    id: nextId(),
    name: "Cetirizine (synthetic)",
    ...state("in_review", STEWARD),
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
    ...state("in_review", STEWARD2),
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

/** One catalogue record by id, for the other product mocks (profiles, reorder rules). */
export function mockRecord(id: string): Rec | undefined {
  return db.records.get(id);
}

/** Approved SKUs with their approved units, for the procurement mock. */
export function approvedSkuUnits(): Array<{
  sku: Extract<Rec, { entity: "sku" }>;
  units: Array<Extract<Rec, { entity: "sku_uom" }>>;
}> {
  const all = [...db.records.values()];
  return all
    .filter(
      (r): r is Extract<Rec, { entity: "sku" }> => r.entity === "sku" && r.status === "approved",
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
    const q = (url.searchParams.get("q") ?? "").toLowerCase();
    const branch = url.searchParams.get("branch_id");
    const products = [...db.records.values()].filter(
      (r): r is Extract<Rec, { entity: "product" }> =>
        r.entity === "product" &&
        r.status === "approved" &&
        r.display_label.toLowerCase().includes(q),
    );
    const items: Schemas["SearchHitDto"][] = products.map((p) => {
      const skus = [...db.records.values()].filter(
        (r): r is Extract<Rec, { entity: "sku" }> =>
          r.entity === "sku" && r.product_id === p.id && r.status === "approved",
      );
      const stock = (id: string) =>
        branch === MAIN && id === skus[0]?.id
          ? { available: 1200, on_hand: 1300 }
          : { available: 0, on_hand: 0 };
      const f = p.formulation_id ? db.records.get(p.formulation_id) : null;
      return {
        product_id: p.id,
        kind: p.kind,
        display_label: p.display_label,
        manufacturer_verified: true,
        manufacturer_name: "Synthetic Pharma Ltd",
        generic_names:
          f && f.entity === "formulation" ? f.ingredients.map((i) => i.ingredient_name) : [],
        dosage_form: f && f.entity === "formulation" ? f.dosage_form : undefined,
        route: f && f.entity === "formulation" ? f.route : undefined,
        atc_code: p.atc_code,
        tier: "prefix",
        matched_on: "name",
        available: branch ? skus.reduce((n, s) => n + stock(s.id).available, 0) : null,
        skus: skus.map((s) => ({
          id: s.id,
          stock_code: s.stock_code,
          display_label: s.display_label,
          base_unit: s.base_unit,
          stock: branch ? stock(s.id) : null,
        })),
      } as Schemas["SearchHitDto"];
    });
    return HttpResponse.json({ items, truncated: false, branch_id: branch });
  }),

  http.get("*/api/v1/branches/:branch/stock/balances", ({ params, request }) => {
    const skuId = new URL(request.url).searchParams.get("sku_id");
    const sku = [...db.records.values()].find((r) => r.entity === "sku" && r.status === "approved");
    const items =
      params.branch === MAIN && skuId === sku?.id
        ? [
            {
              location_id: nextId(),
              location_code: "MAIN.WH",
              sku_id: skuId,
              batch_id: "b-1",
              bucket: "available",
              quantity: 1200,
              expired: false,
              usable: true,
              last_posting_id: "x",
              updated_at: T0,
              batch: {
                lot_number: "SYN-LOT-1",
                expires_on: "2028-03-01",
                expiry_precision: "month",
              },
            },
            {
              location_id: nextId(),
              location_code: "MAIN.QA",
              sku_id: skuId,
              batch_id: "b-2",
              bucket: "quarantine",
              quantity: 100,
              expired: false,
              usable: false,
              last_posting_id: "y",
              updated_at: T0,
              batch: { lot_number: "SYN-LOT-2", expires_on: "2028-06-15", expiry_precision: "day" },
            },
          ]
        : [];
    return HttpResponse.json({ items, next_cursor: null });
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
        r.entity === ENTITY[collection] && visible(r, drafts) && (!status || r.status === status),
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
