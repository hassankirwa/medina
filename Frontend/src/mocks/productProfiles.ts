//! Mock product categories, product profiles, SKU stock by branch and reorder
//! rules (products phase 1) for mock mode and tests. Synthetic data only. It
//! applies the rules the screens depend on: `expected_version` is checked, the
//! profile changes only while the product is a draft or approved, rules need
//! `inventory.rules.manage` at the branch, and one Idempotency-Key is one write.

import { delay, http, HttpResponse } from "msw";
import type { Me, Schemas } from "../api/client";
import { mockRecord } from "./catalogue";
import { branches, personas } from "./personas";

type Category = Schemas["ProductCategoryDto"];
type Profile = Schemas["ProductProfileDto"];
type Rule = Schemas["ReorderRuleDto"];
type Quantities = Schemas["BucketQuantitiesDto"];

const T0 = "2026-11-20T08:00:00Z";
const STEWARD2 = "00000000-0000-4000-8000-0000000000a7";
// Seeded in catalogue.ts (fifth and sixth records): the approved product and its SKU.
const SEED_PRODUCT = "10000000-0000-4000-8000-000000000005";
const SEED_SKU = "10000000-0000-4000-8000-000000000006";

interface Store {
  categories: Category[];
  profiles: Map<string, { profile: Profile; by: string }>;
  rules: Map<string, Rule>;
  keys: Map<string, unknown>;
  seq: number;
}

let db: Store;

function seed(): Store {
  const cat = (n: number, name: string): Category => ({
    id: `30000000-0000-4000-8000-${String(n).padStart(12, "0")}`,
    name,
    product_count: 0,
    created_at: T0,
  });
  const categories = [
    cat(1, "Analgesics"),
    cat(2, "Antibiotics"),
    cat(3, "Antihistamines"),
    cat(4, "Vitamins & supplements"),
  ];
  const profiles = new Map<string, { profile: Profile; by: string }>([
    [
      SEED_PRODUCT,
      {
        by: STEWARD2,
        profile: {
          product_id: SEED_PRODUCT,
          category: { id: categories[1]!.id, name: categories[1]!.name },
          schedule: "rx",
          ppb_registration_number: "SYN-PPB-0001",
          storage_instructions: "Store below 25°C in a dry place",
          cold_chain: false,
          version: 1,
          updated_by: STEWARD2,
          updated_by_you: false,
          updated_at: T0,
        },
      },
    ],
  ]);
  const rules = new Map<string, Rule>([
    [
      `${SEED_SKU}:${branches.main.id}`,
      {
        sku_id: SEED_SKU,
        branch_id: branches.main.id,
        reorder_at: 300,
        max: 2000,
        version: 1,
        updated_by: STEWARD2,
        updated_at: T0,
      },
    ],
  ]);
  return { categories, profiles, rules, keys: new Map(), seq: 100 };
}

db = seed();

export function resetProductProfiles(): void {
  db = seed();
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

function who(request: Request): Me | null {
  const id = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  const p = personas.find((x) => x.id === id);
  return p && !("error" in p.me) ? p.me : null;
}

function holds(me: Me, permission: string): boolean {
  return (
    me.organization_permissions.includes(permission) ||
    me.branches.some((b) => b.permissions.includes(permission))
  );
}

function holdsAt(me: Me, permission: string, branchId: string): boolean {
  return (
    me.organization_permissions.includes(permission) ||
    !!me.branches.find((b) => b.branch.id === branchId)?.permissions.includes(permission)
  );
}

/** Replays a write sent again with the same key, as the API does. */
function replay(request: Request): { key: string | null; hit: unknown } {
  const key = request.headers.get("Idempotency-Key");
  return { key, hit: key ? db.keys.get(key) : undefined };
}

const nextId = () => `30000000-0000-4000-8000-${String(++db.seq).padStart(12, "0")}`;

function emptyProfile(productId: string): Profile {
  return {
    product_id: productId,
    category: null,
    schedule: null,
    ppb_registration_number: null,
    storage_instructions: null,
    cold_chain: false,
    version: 0,
    updated_by: null,
    updated_by_you: false,
    updated_at: null,
  };
}

/** Readers see approved products; stewards see drafts too. */
function visibleProduct(me: Me, id: string) {
  const r = mockRecord(id);
  if (!r || r.entity !== "product") return null;
  const steward = holds(me, "catalogue.draft") || holds(me, "catalogue.approve");
  return steward || r.status === "approved" ? r : null;
}

function quantities(skuId: string, branchId: string): Quantities {
  // Same figures as the balances mock: the seeded SKU holds stock at the main warehouse.
  if (skuId === SEED_SKU && branchId === branches.main.id)
    return {
      available: 1200,
      usable: 1200,
      quarantine: 100,
      damaged: 0,
      expired: 0,
      on_hand: 1300,
    };
  return { available: 0, usable: 0, quarantine: 0, damaged: 0, expired: 0, on_hand: 0 };
}

function stockStatus(q: Quantities, rule: Rule | null): Schemas["StockStatusDto"] {
  if (q.usable <= 0) return "out_of_stock";
  if (rule && q.usable <= rule.reorder_at) return "below_reorder";
  return "in_stock";
}

const WHOLE = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 0;

export const productProfileHandlers = [
  http.get("*/api/v1/product-categories", ({ request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!holds(me, "catalogue.read") && !holds(me, "catalogue.draft"))
      return err(403, "FORBIDDEN", "catalogue.read is required");
    const counts = new Map<string, number>();
    for (const [productId, { profile }] of db.profiles) {
      if (profile.category && mockRecord(productId)?.status === "approved")
        counts.set(profile.category.id, (counts.get(profile.category.id) ?? 0) + 1);
    }
    const items = [...db.categories]
      .map((c) => ({ ...c, product_count: counts.get(c.id) ?? 0 }))
      .sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
    return HttpResponse.json({ items });
  }),

  http.post("*/api/v1/product-categories", async ({ request }) => {
    await delay(100);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!holds(me, "catalogue.draft")) return err(403, "FORBIDDEN", "catalogue.draft is required");
    const { key, hit } = replay(request);
    if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
    if (hit) return HttpResponse.json(hit, { status: 201 });
    const { name } = (await request.json()) as { name?: string };
    const clean = (name ?? "").trim().replace(/\s+/g, " ");
    if (clean.length < 1 || clean.length > 100)
      return err(422, "VALIDATION_FAILED", "request validation failed", [
        { field: "name", message: "must be 1 to 100 characters" },
      ]);
    if (db.categories.some((c) => c.name.toLowerCase() === clean.toLowerCase()))
      return err(409, "DUPLICATE_NAME", "a category with that name already exists");
    const created: Category = {
      id: nextId(),
      name: clean,
      product_count: 0,
      created_at: new Date().toISOString(),
    };
    db.categories.push(created);
    db.keys.set(key, created);
    return HttpResponse.json(created, { status: 201 });
  }),

  http.get("*/api/v1/products/:productId/profile", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const id = String(params.productId);
    if (!visibleProduct(me, id)) return err(404, "NOT_FOUND", "no such product");
    const saved = db.profiles.get(id);
    if (!saved) return HttpResponse.json(emptyProfile(id));
    return HttpResponse.json({ ...saved.profile, updated_by_you: saved.by === me.user_id });
  }),

  http.put("*/api/v1/products/:productId/profile", async ({ params, request }) => {
    await delay(100);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!holds(me, "catalogue.draft")) return err(403, "FORBIDDEN", "catalogue.draft is required");
    const id = String(params.productId);
    const product = visibleProduct(me, id);
    if (!product) return err(404, "NOT_FOUND", "no such product");
    const { key, hit } = replay(request);
    if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
    if (hit) return HttpResponse.json(hit);
    if (product.status !== "draft" && product.status !== "approved")
      return err(
        409,
        "INVALID_STATE",
        `the profile can't change while the product is ${product.status}`,
      );
    const body = (await request.json()) as Schemas["ProductProfileRequest"];
    const current = db.profiles.get(id)?.profile ?? emptyProfile(id);
    if (body.expected_version !== current.version)
      return err(409, "VERSION_CONFLICT", "the profile changed since you read it");
    const fields: Array<{ field: string; message: string }> = [];
    if ((body.ppb_registration_number ?? "").length > 50)
      fields.push({ field: "ppb_registration_number", message: "at most 50 characters" });
    if ((body.storage_instructions ?? "").length > 500)
      fields.push({ field: "storage_instructions", message: "at most 500 characters" });
    const category = body.category_id ? db.categories.find((c) => c.id === body.category_id) : null;
    if (body.category_id && !category) return err(404, "NOT_FOUND", "no such category");
    if (fields.length) return err(422, "VALIDATION_FAILED", "request validation failed", fields);
    const blank = (v: string | null | undefined) => (v && v.trim() ? v.trim() : null);
    const next: Profile = {
      product_id: id,
      category: category ? { id: category.id, name: category.name } : null,
      schedule: body.schedule ?? null,
      ppb_registration_number: blank(body.ppb_registration_number),
      storage_instructions: blank(body.storage_instructions),
      cold_chain: body.cold_chain ?? false,
      version: current.version + 1,
      updated_by: me.user_id,
      updated_by_you: true,
      updated_at: new Date().toISOString(),
    };
    db.profiles.set(id, { profile: next, by: me.user_id });
    db.keys.set(key, next);
    return HttpResponse.json(next);
  }),

  http.get("*/api/v1/skus/:skuId/stock", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if (!holds(me, "inventory.stock.read"))
      return err(403, "FORBIDDEN", "inventory.stock.read is required");
    const skuId = String(params.skuId);
    const sku = mockRecord(skuId);
    if (!sku || sku.entity !== "sku") return err(404, "NOT_FOUND", "no such sku");
    const only = new URL(request.url).searchParams.get("branch_id");
    const readable = me.branches
      .filter((b) => holdsAt(me, "inventory.stock.read", b.branch.id))
      .filter((b) => !only || b.branch.id === only);
    const rows = readable.map(({ branch }) => {
      const q = quantities(skuId, branch.id);
      const rule = db.rules.get(`${skuId}:${branch.id}`) ?? null;
      return {
        branch_id: branch.id,
        branch_code: branch.code,
        branch_name: branch.name,
        quantities: q,
        reorder_rule: rule,
        status: stockStatus(q, rule),
        can_manage_rule: holdsAt(me, "inventory.rules.manage", branch.id),
      };
    });
    const total = rows.reduce<Quantities>(
      (t, r) => ({
        available: t.available + r.quantities.available,
        usable: t.usable + r.quantities.usable,
        quarantine: t.quarantine + r.quantities.quarantine,
        damaged: t.damaged + r.quantities.damaged,
        expired: t.expired + r.quantities.expired,
        on_hand: t.on_hand + r.quantities.on_hand,
      }),
      { available: 0, usable: 0, quarantine: 0, damaged: 0, expired: 0, on_hand: 0 },
    );
    return HttpResponse.json({ sku_id: skuId, branches: rows, total });
  }),

  http.put("*/api/v1/skus/:skuId/reorder-rules/:branchId", async ({ params, request }) => {
    await delay(80);
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const skuId = String(params.skuId);
    const branchId = String(params.branchId);
    const sku = mockRecord(skuId);
    if (!sku || sku.entity !== "sku" || !me.branches.some((b) => b.branch.id === branchId))
      return err(404, "NOT_FOUND", "no such sku or branch");
    if (!holdsAt(me, "inventory.rules.manage", branchId))
      return err(403, "FORBIDDEN", "inventory.rules.manage is required at this branch");
    const { key, hit } = replay(request);
    if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
    if (hit) return HttpResponse.json(hit);
    if (sku.status === "inactive")
      return err(409, "INVALID_STATE", "an inactive SKU takes no reorder rule");
    const body = (await request.json()) as Schemas["ReorderRuleRequest"];
    const k = `${skuId}:${branchId}`;
    const current = db.rules.get(k);
    if (body.expected_version !== (current?.version ?? 0))
      return err(409, "VERSION_CONFLICT", "the rule changed since you read it");
    if (!WHOLE(body.reorder_at))
      return err(422, "VALIDATION_FAILED", "request validation failed", [
        { field: "reorder_at", message: "must be a whole number, 0 or more" },
      ]);
    if (!WHOLE(body.max) || body.max <= body.reorder_at)
      return err(422, "VALIDATION_FAILED", "request validation failed", [
        { field: "max", message: "must be above the reorder level" },
      ]);
    const rule: Rule = {
      sku_id: skuId,
      branch_id: branchId,
      reorder_at: body.reorder_at,
      max: body.max,
      version: (current?.version ?? 0) + 1,
      updated_by: me.user_id,
      updated_at: new Date().toISOString(),
    };
    db.rules.set(k, rule);
    db.keys.set(key, rule);
    return HttpResponse.json(rule);
  }),

  http.delete("*/api/v1/skus/:skuId/reorder-rules/:branchId", ({ params, request }) => {
    const me = who(request);
    if (!me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const branchId = String(params.branchId);
    if (!holdsAt(me, "inventory.rules.manage", branchId))
      return err(403, "FORBIDDEN", "inventory.rules.manage is required at this branch");
    const { key, hit } = replay(request);
    if (!key) return err(400, "IDEMPOTENCY_KEY_REQUIRED", "an Idempotency-Key header is required");
    if (hit) return new HttpResponse(null, { status: 204 });
    const k = `${String(params.skuId)}:${branchId}`;
    const current = db.rules.get(k);
    if (!current) return err(404, "NOT_FOUND", "no rule at this branch");
    const expected = Number(new URL(request.url).searchParams.get("expected_version"));
    if (expected !== current.version)
      return err(409, "VERSION_CONFLICT", "the rule changed since you read it");
    db.rules.delete(k);
    db.keys.set(key, true);
    return new HttpResponse(null, { status: 204 });
  }),
];
