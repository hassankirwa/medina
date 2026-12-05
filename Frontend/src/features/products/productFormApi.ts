//! Calls for the new / edit product page: categories, the product profile, SKU
//! stock and reorder rules (phase-1 endpoints), and the save and submit sequence
//! over the existing catalogue draft and review endpoints (ADR 0009).

import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, ApiError, call, type Me, type Schemas } from "../../api/client";
import {
  catalogueKey,
  type CatalogueRecord,
  type Collection,
  type DraftBody,
  type Formulation,
  type Product,
  type ReplaceBody,
  type Sku,
} from "./api";
import { formFromRecord, toBody } from "./formState";
import { recordTitle } from "./labels";
import {
  editable,
  profileBody,
  profileChanged,
  ruleChange,
  type IntentKeys,
  type ProductForm,
  type Profile,
  type Saved,
} from "./productForm";

export type Category = Schemas["ProductCategoryDto"];
export type SkuStock = Schemas["SkuStockByBranch"];
export type BranchStock = Schemas["BranchStockDto"];

export const RULES_MANAGE = "inventory.rules.manage";
export const STOCK_READ = "inventory.stock.read";

/** Whether the user holds a branch-scoped permission at any branch (or organization-wide). */
export function holdsAnywhere(me: Me, permission: string): boolean {
  return (
    me.organization_permissions.includes(permission) ||
    me.branches.some((b) => b.permissions.includes(permission))
  );
}

/** Active branches where the user may set reorder rules. */
export function ruleBranches(me: Me): Schemas["BranchDto"][] {
  const everywhere = me.organization_permissions.includes(RULES_MANAGE);
  return me.branches
    .filter((b) => b.branch.active && (everywhere || b.permissions.includes(RULES_MANAGE)))
    .map((b) => b.branch);
}

export const categoriesKey = ["product-categories"] as const;

export function useProductCategories() {
  return useQuery<Category[], ApiError>({
    queryKey: categoriesKey,
    queryFn: async () => (await call(api.GET("/api/v1/product-categories"))).items,
    staleTime: 60_000,
  });
}

export function useCreateCategory() {
  const qc = useQueryClient();
  return useMutation<Category, ApiError, { name: string; key: string }>({
    mutationFn: ({ name, key }) =>
      call(
        api.POST("/api/v1/product-categories", {
          params: { header: { "Idempotency-Key": key } },
          body: { name },
        }),
      ),
    onSuccess: () => qc.invalidateQueries({ queryKey: categoriesKey }),
  });
}

export const profileKey = (productId: string) => ["product-profile", productId] as const;

export function useProductProfile(productId: string | null) {
  return useQuery<Profile, ApiError>({
    queryKey: profileKey(productId ?? ""),
    queryFn: () =>
      call(
        api.GET("/api/v1/products/{product_id}/profile", {
          params: { path: { product_id: productId ?? "" } },
        }),
      ),
    enabled: !!productId,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

export const skuStockKey = (skuId: string) => ["sku-stock", skuId] as const;

export function useSkuStock(skuId: string | null, enabled: boolean) {
  return useQuery<SkuStock, ApiError>({
    queryKey: skuStockKey(skuId ?? ""),
    queryFn: () =>
      call(
        api.GET("/api/v1/skus/{sku_id}/stock", {
          params: { path: { sku_id: skuId ?? "" } },
        }),
      ),
    enabled: enabled && !!skuId,
    retry: (n, e) => e.isNetwork && n < 2,
  });
}

/** Titles of catalogue records by id, sharing the cache the record pickers fill. */
export function useRecordTitles(collection: Collection, ids: string[]): Record<string, string> {
  const unique = [...new Set(ids.filter(Boolean))];
  const results = useQueries({
    queries: unique.map((id) => ({
      queryKey: [...catalogueKey, "record", collection, id],
      queryFn: () =>
        call(
          api.GET("/api/v1/catalogue/{collection}/{id}", {
            params: { path: { collection, id } },
          }),
        ) as Promise<CatalogueRecord>,
      staleTime: 30_000,
    })),
  });
  const out: Record<string, string> = {};
  results.forEach((r, i) => {
    const id = unique[i];
    if (id && r.data) out[id] = recordTitle(r.data);
  });
  return out;
}

// ---------------------------------------------------------------------------------------
// Save and submit
// ---------------------------------------------------------------------------------------

export type Step = "formulation" | "product" | "sku" | "profile" | "rules" | "submit";

export const STEP_LABEL: Record<Step, string> = {
  formulation: "the formulation",
  product: "the product",
  sku: "the SKU",
  profile: "the profile",
  rules: "the stock rules",
  submit: "the review submission",
};

/** A write failed part-way. `saved` holds what did save, so a retry carries on from there. */
export class SaveError extends Error {
  constructor(
    readonly step: Step,
    readonly error: ApiError,
    readonly saved: Saved,
    /** The branch whose rule failed, for rule errors. */
    readonly branchId?: string,
  ) {
    super(error.message);
    this.name = "SaveError";
  }
}

/** Sends one intent with its key; the key is dropped on success or a 4xx refusal (rule 4). */
async function withKey<T>(keys: IntentKeys, intent: string, send: (key: string) => Promise<T>) {
  try {
    const out = await send(keys.key(intent));
    keys.done(intent);
    return out;
  } catch (e) {
    if (e instanceof ApiError && e.status >= 400 && e.status < 500) keys.done(intent);
    throw e;
  }
}

function create<T extends CatalogueRecord>(
  collection: Collection,
  body: DraftBody,
  keys: IntentKeys,
): Promise<T> {
  return withKey(
    keys,
    `create:${collection}`,
    (key) =>
      call(
        api.POST("/api/v1/catalogue/{collection}", {
          params: { path: { collection }, header: { "Idempotency-Key": key } },
          body,
        }),
      ) as Promise<T>,
  );
}

/** Replaces a draft, unless nothing changed (a write would only bump its version). */
async function replace<T extends CatalogueRecord>(
  collection: Collection,
  record: T,
  body: DraftBody,
): Promise<T> {
  if (JSON.stringify(toBody(collection, formFromRecord(record))) === JSON.stringify(body))
    return record;
  return call(
    api.PUT("/api/v1/catalogue/{collection}/{id}", {
      params: { path: { collection, id: record.id } },
      body: { ...body, expected_version: record.version } as ReplaceBody,
    }),
  ) as Promise<T>;
}

/**
 * Saves the page in order: formulation, product, SKU (drafts; created or replaced),
 * then the profile and each branch's reorder rule. Parts that are frozen (identity
 * out of draft, profile in review) are skipped. Throws `SaveError` with what saved.
 */
export async function saveProduct(
  form: ProductForm,
  saved: Saved,
  keys: IntentKeys,
  manageable: string[],
): Promise<Saved> {
  const s: Saved = { ...saved, rules: { ...saved.rules } };
  const f = form.fields;
  const edit = editable(saved);
  let step: Step = "formulation";
  let branchId: string | undefined;
  try {
    let formulationId = f.formulation_id;
    if (f.kind === "medicine" && form.formulation === "define" && edit.formulation) {
      const body = toBody("formulations", f);
      s.formulation = s.formulation
        ? await replace<Formulation>("formulations", s.formulation, body)
        : await create<Formulation>("formulations", body, keys);
      formulationId = s.formulation.id;
    }

    step = "product";
    if (edit.product) {
      const body = toBody("products", {
        ...f,
        formulation_id: f.kind === "medicine" ? formulationId : "",
      });
      s.product = s.product
        ? await replace<Product>("products", s.product, body)
        : await create<Product>("products", body, keys);
    }
    const product = s.product;
    if (!product) throw new Error("the product was not saved");

    step = "sku";
    if (edit.sku) {
      const body = toBody("skus", { ...f, product_id: product.id });
      s.sku = s.sku
        ? await replace<Sku>("skus", s.sku, body)
        : await create<Sku>("skus", body, keys);
    }

    step = "profile";
    if (editable(s).profile && profileChanged(form.profile, s.profile)) {
      const body = profileBody(form.profile, s.profile?.version ?? 0);
      s.profile = await withKey(keys, `profile:${product.id}`, (key) =>
        call(
          api.PUT("/api/v1/products/{product_id}/profile", {
            params: { path: { product_id: product.id }, header: { "Idempotency-Key": key } },
            body,
          }),
        ),
      );
    }

    step = "rules";
    const sku = s.sku;
    if (sku) {
      for (const branch of manageable) {
        branchId = branch;
        const change = ruleChange(form.rules[branch], s.rules[branch] ?? null);
        const path = { sku_id: sku.id, branch_id: branch };
        if (change.kind === "set") {
          s.rules[branch] = await withKey(keys, `rule:set:${sku.id}:${branch}`, (key) =>
            call(
              api.PUT("/api/v1/skus/{sku_id}/reorder-rules/{branch_id}", {
                params: { path, header: { "Idempotency-Key": key } },
                body: change.body,
              }),
            ),
          );
        } else if (change.kind === "remove") {
          await withKey(keys, `rule:remove:${sku.id}:${branch}`, (key) =>
            call(
              api.DELETE("/api/v1/skus/{sku_id}/reorder-rules/{branch_id}", {
                params: {
                  path,
                  query: { expected_version: change.expected_version },
                  header: { "Idempotency-Key": key },
                },
              }),
            ),
          );
          s.rules[branch] = null;
        }
      }
      branchId = undefined;
    }
  } catch (e) {
    const error =
      e instanceof ApiError
        ? e
        : new ApiError({ status: 0, code: "CLIENT", message: (e as Error).message });
    throw new SaveError(step, error, s, branchId);
  }
  return s;
}

/** A draft this page sends for review, in the order a reviewer approves them. */
export interface DraftRef {
  collection: Collection;
  record: CatalogueRecord;
}

/**
 * Submits drafts for review (the maker's step): parents first, so a reviewer can
 * approve them in order. Another steward approves; the API refuses self-approval.
 */
export async function submitDrafts(
  drafts: DraftRef[],
  keys: IntentKeys,
  onSubmitted: (submitted: CatalogueRecord) => void = () => {},
): Promise<void> {
  for (const { collection, record } of drafts) {
    if (record.status !== "draft") continue;
    const submitted = await withKey(keys, `submit:${record.id}`, (key) =>
      call(
        api.POST("/api/v1/catalogue/{collection}/{id}/{step}", {
          params: {
            path: { collection, id: record.id, step: "submit" },
            header: { "Idempotency-Key": key },
          },
          body: { comment: null },
        }),
      ),
    );
    onSubmitted(submitted);
  }
}

/** After a save, other screens' copies are stale. */
export function useInvalidateProduct() {
  const qc = useQueryClient();
  return (productId: string | null, skuId: string | null) => {
    void qc.invalidateQueries({ queryKey: catalogueKey });
    void qc.invalidateQueries({ queryKey: ["search"] });
    void qc.invalidateQueries({ queryKey: ["products"] });
    if (productId) void qc.invalidateQueries({ queryKey: profileKey(productId) });
    if (skuId) void qc.invalidateQueries({ queryKey: skuStockKey(skuId) });
  };
}
