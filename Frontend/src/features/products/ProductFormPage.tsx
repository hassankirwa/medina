//! New / edit product (NewProduct design, screen 4): one page for a product's
//! basics and composition, classification, units, stock rules and codes, with a
//! sticky summary. "Save as draft" and "Submit for review" go through the catalogue
//! draft and review flow (ADR 0009): someone else approves. The profile and the
//! reorder rules use their own endpoints. Prices are never set here: the pricing
//! section shows the prices in force and links to a price change request (BD-42).

import { Link, useNavigate } from "@tanstack/react-router";
import { useMutation } from "@tanstack/react-query";
import clsx from "clsx";
import { AlertTriangle, ArrowLeft, Check, Info, Plus, Trash2 } from "lucide-react";
import {
  useMemo,
  useRef,
  useState,
  type Dispatch,
  type ReactNode,
  type SetStateAction,
} from "react";
import { api, call, type ApiError, type Me } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { fieldErrors } from "../../components/fieldErrors";
import { CheckboxField, Field, inputClass, SelectField, TextField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { useCatalogueAccess } from "./access";
import {
  useCatalogueList,
  useCreateRecord,
  useRecord,
  type Barcode,
  type CatalogueRecord,
  type Collection,
  type Formulation,
  type Product,
  type Sku,
  type SkuUom,
} from "./api";
import { DeviceAttributeFields } from "./forms";
import {
  CONTENT_UNITS,
  DOSAGE_FORMS,
  EMPTY_LINE,
  enumOptions,
  PER_UNITS,
  RELEASE_TYPES,
  ROUTES,
  STRENGTH_UNITS,
  type FormState,
  type IngredientLine,
} from "./formState";
import { formatQty, humanize, STATUS_LABEL, UNIT_CODES, unitFactor } from "./labels";
import {
  checklist,
  compositionLabel,
  editable,
  IntentKeys,
  missingForSave,
  NOTHING_SAVED,
  productFormFrom,
  ruleChange,
  SCHEDULES,
  scheduleLabel,
  searchTerms,
  sharedPer,
  type CheckItem,
  type Editable,
  type ProductForm,
  type ReorderRule,
  type Saved,
} from "./productForm";
import {
  holdsAnywhere,
  ruleBranches,
  SaveError,
  saveProduct,
  STEP_LABEL,
  STOCK_READ,
  submitDrafts,
  useCreateCategory,
  useInvalidateProduct,
  useProductCategories,
  useProductProfile,
  useRecordTitles,
  useSkuStock,
  type DraftRef,
  type SkuStock,
} from "./productFormApi";
import { formatKes } from "./priceMath";
import { headlineWholesale, useSkuPrices } from "./pricingReads";
import { PriceChangeLink } from "./pricingParts";
import { PricingPanelBody } from "./ProductPricing";
import { Loading, NoAccess, ProductsShell } from "./ProductsShell";
import { RecordPicker } from "./RecordPicker";

/** One branch row in "Stock rules": editable where the user manages rules. */
interface RuleRow {
  branchId: string;
  name: string;
  canManage: boolean;
  rule: ReorderRule | null;
}

// ---------------------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------------------

export function NewProductPage() {
  const access = useCatalogueAccess();
  const me = useCurrentMe();
  const rows = useMemo<RuleRow[]>(
    () =>
      ruleBranches(me).map((b) => ({ branchId: b.id, name: b.name, canManage: true, rule: null })),
    [me],
  );
  return (
    <ProductsShell
      tab="catalogue"
      crumbs={[{ label: "Catalogue", to: "/products/catalogue" }, { label: "New product" }]}
    >
      {!access.draft ? (
        <NoAccess what="product drafting" />
      ) : (
        <ProductFormView initial={NOTHING_SAVED} ruleRows={rows} stock={null} otherSkus={[]} />
      )}
    </ProductsShell>
  );
}

export function EditProductPage({
  productId,
  savedNotice,
}: {
  productId: string;
  savedNotice?: boolean;
}) {
  const access = useCatalogueAccess();
  const me = useCurrentMe();
  const product = useRecord<Product>("products", access.draft ? productId : null);
  const p = product.data;
  const formulation = useRecord<Formulation>(
    "formulations",
    p?.kind === "medicine" ? p.formulation_id : null,
  );
  const skus = useCatalogueList("skus", { parent_id: productId, limit: 50 }, !!p);
  const profile = useProductProfile(p ? productId : null);
  const live = ((skus.data?.items ?? []) as Sku[]).filter((s) => s.status !== "inactive");
  const sku = live.find((s) => s.status === "draft") ?? live[0] ?? null;
  const stockAllowed = holdsAnywhere(me, STOCK_READ);
  const stock = useSkuStock(sku?.id ?? null, stockAllowed);

  const crumbs = [
    { label: "Catalogue", to: "/products/catalogue" },
    { label: p?.display_label ?? "Product" },
    { label: "Edit" },
  ];
  const waitingFor =
    product.isPending ||
    (!!p?.formulation_id && p.kind === "medicine" && formulation.isPending) ||
    skus.isPending ||
    profile.isPending ||
    (stockAllowed && !!sku && stock.isPending);
  const error = product.error ?? formulation.error ?? skus.error ?? profile.error;

  let body: ReactNode;
  if (!access.draft) body = <NoAccess what="product drafting" />;
  else if (error) body = <ErrorNotice error={error} className="mx-auto max-w-xl" />;
  else if (waitingFor || !p) body = <Loading />;
  else {
    const rows = ruleRows(me, stockAllowed && sku ? (stock.data ?? null) : null);
    const saved: Saved = {
      formulation: formulation.data ?? null,
      product: p,
      sku,
      profile: profile.data ?? null,
      rules: Object.fromEntries(rows.filter((r) => r.canManage).map((r) => [r.branchId, r.rule])),
    };
    body = (
      <ProductFormView
        key={`${p.id}:${p.version}`}
        initial={saved}
        ruleRows={rows}
        stock={{
          allowed: stockAllowed,
          error: stock.error,
        }}
        otherSkus={live.filter((s) => s.id !== sku?.id)}
        savedNotice={savedNotice}
      />
    );
  }
  return (
    <ProductsShell tab="catalogue" crumbs={crumbs}>
      {body}
    </ProductsShell>
  );
}

/** Branch rows for an existing SKU: from its stock by branch, which says where rules may change. */
function ruleRows(me: Me, stock: SkuStock | null): RuleRow[] {
  if (stock)
    return stock.branches.map((b) => ({
      branchId: b.branch_id,
      name: b.branch_name,
      canManage: b.can_manage_rule,
      rule: b.reorder_rule ?? null,
    }));
  return ruleBranches(me).map((b) => ({
    branchId: b.id,
    name: b.name,
    canManage: true,
    rule: null,
  }));
}

// ---------------------------------------------------------------------------------------
// The form
// ---------------------------------------------------------------------------------------

function ProductFormView({
  initial,
  ruleRows: rows,
  stock,
  otherSkus,
  savedNotice,
}: {
  initial: Saved;
  ruleRows: RuleRow[];
  /** For an existing SKU: whether stock (and so current rules) can be read. */
  stock: { allowed: boolean; error: ApiError | null } | null;
  otherSkus: Sku[];
  savedNotice?: boolean;
}) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const invalidate = useInvalidateProduct();
  const keys = useRef(new IntentKeys()).current;
  const [saved, setSaved] = useState(initial);
  const [form, setForm] = useState<ProductForm>(() => productFormFrom(initial));
  const [clientErrors, setClientErrors] = useState<Record<string, string>>({});
  const [failure, setFailure] = useState<SaveError | null>(null);
  const [busy, setBusy] = useState<null | "save" | "submit">(null);
  const [notice, setNotice] = useState<string | null>(
    savedNotice ? "Saved as a draft. It isn't visible to sales until it's approved." : null,
  );

  const edit = editable(saved);
  const isNew = !saved.product;
  // Existing SKU, but its current rules can't be read: rules are not offered (no version to send).
  const rulesReadable = !saved.sku || !stock || (stock.allowed && !stock.error);
  const manageable = rulesReadable ? rows.filter((r) => r.canManage).map((r) => r.branchId) : [];

  const setFields: Dispatch<SetStateAction<FormState>> = (u) =>
    setForm((p) => ({ ...p, fields: typeof u === "function" ? u(p.fields) : u }));

  const f = form.fields;
  const ingredientIds = f.ingredients.map((l) => l.ingredient_id);
  const ingredientNames = useRecordTitles("ingredients", ingredientIds);
  const brandNames = useRecordTitles("brands", [f.brand_id]);
  const categories = useProductCategories();
  const categoryName = categories.data?.find((c) => c.id === form.profile.category_id)?.name;
  const skuApproved = saved.sku?.status === "approved";
  const barcodes = useCatalogueList(
    "barcodes",
    { parent_id: saved.sku?.id ?? "", limit: 50 },
    skuApproved,
  );
  const liveBarcodes = ((barcodes.data?.items ?? []) as Barcode[]).filter(
    (b) => b.status !== "inactive",
  );

  const composition =
    f.kind === "medicine"
      ? form.formulation === "define"
        ? compositionLabel(f.ingredients, ingredientNames)
        : (saved.formulation?.display_label ?? null)
      : null;
  const rulesSet = Object.values(form.rules).filter((r) => r.reorder_at.trim()).length;
  const access = useCatalogueAccess();
  const skuPrices = useSkuPrices(saved.sku?.id ?? "", access.prices && skuApproved);
  const wholesale = skuPrices.data ? headlineWholesale(skuPrices.data) : null;
  const wholesaleText = wholesale ? `${formatKes(wholesale.price)} / ${wholesale.unit_code}` : null;
  const checks = checklist(form, {
    categoryName,
    barcodes: skuApproved ? liveBarcodes.length : null,
    rulesSet,
    wholesale: wholesaleText,
  });

  const apiErrors: Record<string, string> = {};
  if (failure && failure.step !== "submit") {
    const errs = fieldErrors(failure.error.fields);
    for (const [k, v] of Object.entries(errs))
      apiErrors[failure.step === "rules" ? `rules.${failure.branchId}.${k}` : k] = v;
  }
  const errors = { ...apiErrors, ...clientErrors };

  // Drafts this page sends for review, parents first: the reviewer approves in that order.
  const parentIds = {
    ingredients: form.formulation === "define" ? ingredientIds : [],
    brands: [f.brand_id],
    manufacturers: [f.manufacturer_id],
  };

  const run = async (submit: boolean) => {
    setNotice(null);
    const missing = missingForSave(form, edit);
    setClientErrors(missing);
    if (Object.keys(missing).length > 0) {
      setFailure(null);
      document
        .querySelector('[aria-invalid="true"]')
        ?.scrollIntoView({ block: "center", behavior: "smooth" });
      return;
    }
    setBusy(submit ? "submit" : "save");
    setFailure(null);
    try {
      const next = await saveProduct(form, saved, keys, manageable);
      setSaved(next);
      if (submit) {
        const parents = await ownParentDrafts(parentIds, me.user_id);
        const drafts: DraftRef[] = [
          ...parents,
          ...(form.formulation === "define" && f.kind === "medicine" && next.formulation
            ? [{ collection: "formulations" as const, record: next.formulation }]
            : []),
          ...(next.product ? [{ collection: "products" as const, record: next.product }] : []),
          ...(next.sku ? [{ collection: "skus" as const, record: next.sku }] : []),
        ];
        // A retry after a part-way failure skips what already went for review.
        const after: Saved = { ...next };
        const track = (r: CatalogueRecord) => {
          if (r.entity === "formulation") after.formulation = r;
          else if (r.entity === "product") after.product = r;
          else if (r.entity === "sku") after.sku = r;
        };
        try {
          await submitDrafts(drafts, keys, track);
        } catch (e) {
          throw new SaveError("submit", e as ApiError, after);
        }
      }
      invalidate(next.product?.id ?? null, next.sku?.id ?? null);
      const productId = next.product!.id;
      if (submit) {
        void navigate({ to: "/products/p/$productId", params: { productId } });
      } else if (isNew) {
        void navigate({
          to: "/products/p/$productId/edit",
          params: { productId },
          search: { saved: true },
          replace: true,
        });
      } else {
        setNotice("Saved.");
      }
    } catch (e) {
      if (e instanceof SaveError) {
        setSaved(e.saved);
        setFailure(e);
        invalidate(e.saved.product?.id ?? null, e.saved.sku?.id ?? null);
      } else throw e;
    } finally {
      setBusy(null);
    }
  };

  const status = saved.product?.status ?? "draft";
  const title = isNew ? "New product" : `Edit ${saved.product?.display_label ?? "product"}`;
  const canSubmit = [saved.formulation, saved.product, saved.sku].some(
    (r) => !r || r.status === "draft",
  );

  return (
    <div className="mx-auto max-w-7xl">
      <div className="flex flex-wrap items-center gap-3">
        {isNew ? (
          <Link to="/products/catalogue" className="btn btn-outline min-h-10 px-4">
            <ArrowLeft aria-hidden className="size-4" /> Back
          </Link>
        ) : (
          <Link
            to="/products/p/$productId"
            params={{ productId: saved.product!.id }}
            className="btn btn-outline min-h-10 px-4"
          >
            <ArrowLeft aria-hidden className="size-4" /> Back
          </Link>
        )}
        <h1 className="min-w-0 text-2xl font-extrabold tracking-tight break-words sm:text-3xl">
          {title}
        </h1>
        <span
          className={clsx(
            "chip text-xs",
            status === "approved"
              ? "bg-success-50 text-success"
              : status === "inactive"
                ? "bg-line/60 text-ink-muted"
                : "bg-warning-50 text-warning",
          )}
        >
          {status === "draft"
            ? "Draft · not visible to sales"
            : status === "in_review"
              ? "In review · waiting for someone else"
              : STATUS_LABEL[status]}
        </span>
      </div>

      {notice && (
        <p
          role="status"
          className="mt-4 flex items-center gap-2 rounded-control bg-success-50 px-4 py-3 text-sm font-semibold text-success"
        >
          <Check aria-hidden className="size-5" /> {notice}
        </p>
      )}

      <div className="mt-6 grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_19rem] xl:grid-cols-[11rem_minmax(0,1fr)_19rem]">
        <nav aria-label="Form sections" className="hidden self-stretch xl:block">
          <ul className="glass sticky top-4 space-y-1 p-2 text-sm font-semibold">
            {SECTIONS.map(([id, label], i) => (
              <li key={id}>
                <a
                  href={`#${id}`}
                  className="block rounded-lg px-3 py-2 text-ink hover:bg-brand-50 hover:text-brand-700"
                >
                  {i + 1} · {label}
                </a>
              </li>
            ))}
          </ul>
        </nav>

        <form
          noValidate
          aria-label={title}
          className="min-w-0 space-y-6"
          onSubmit={(e) => {
            e.preventDefault();
            void run(false);
          }}
        >
          <BasicsSection
            form={form}
            setForm={setForm}
            setFields={setFields}
            saved={saved}
            edit={edit}
            errors={errors}
            composition={composition}
            ingredientNames={ingredientNames}
            brandName={brandNames[f.brand_id] ?? null}
          />
          <ClassificationSection
            form={form}
            setForm={setForm}
            edit={edit}
            saved={saved}
            errors={errors}
            categories={categories}
          />
          <UnitsSection
            fields={f}
            setFields={setFields}
            saved={saved}
            edit={edit}
            errors={errors}
            otherSkus={otherSkus}
          />
          <Section id="pricing" n={4} title="Pricing">
            <PricingSection
              productId={saved.product?.id ?? null}
              sku={skuApproved ? saved.sku : null}
              productApproved={saved.product?.status === "approved"}
            />
          </Section>
          <StockRulesSection
            form={form}
            setForm={setForm}
            rows={rows}
            rulesReadable={rulesReadable}
            stockError={stock?.error ?? null}
            baseUnit={f.base_unit}
            errors={errors}
          />
          <CodesSection sku={saved.sku} barcodes={skuApproved ? barcodes : null} />
        </form>

        <aside aria-label="Summary" className="min-w-0 self-stretch">
          <div className="glass space-y-4 px-5 py-6 lg:sticky lg:top-4">
            <h2 className="text-lg font-bold">Summary</h2>
            <div>
              <p className="font-bold break-words text-ink">
                {f.name.trim() ||
                  (isNew ? (composition ?? "Untitled product") : saved.product!.display_label)}
              </p>
              <p className="mt-1 text-sm break-words">
                {[composition, scheduleLabel(form.profile.schedule)].filter(Boolean).join(" · ")}
              </p>
            </div>
            <dl className="space-y-2 border-t border-line pt-3 text-sm">
              <SummaryRow label="Kind" value={humanize(f.kind)} />
              <SummaryRow
                label="Pack"
                value={
                  f.base_unit.trim()
                    ? `${f.presentation.trim() || "—"}, counted in ${f.base_unit.trim()}`
                    : "—"
                }
              />
              <SummaryRow label="Category" value={categoryName ?? "—"} />
              <SummaryRow
                label="Wholesale"
                value={
                  !skuApproved
                    ? "After approval"
                    : !access.prices
                      ? "Set by price change"
                      : skuPrices.isPending
                        ? "…"
                        : (wholesaleText ?? "None yet")
                }
              />
            </dl>
            <ul aria-label="Checklist" className="space-y-2 border-t border-line pt-3 text-sm">
              {checks.map((c) => (
                <CheckLine key={c.text} item={c} />
              ))}
            </ul>

            {failure && (
              <div className="space-y-2">
                <ErrorNotice error={failure.error} />
                <p className="text-sm">
                  Couldn&apos;t save {STEP_LABEL[failure.step]}.
                  {failure.saved.product && failure.step !== "formulation"
                    ? " What saved before it is kept; fix it and try again."
                    : " Fix it and try again."}
                </p>
                {failure.error.code === "VERSION_CONFLICT" && (
                  <button
                    type="button"
                    className="btn btn-outline w-full"
                    onClick={() => window.location.reload()}
                  >
                    Reload the latest (your changes are lost)
                  </button>
                )}
              </div>
            )}
            {Object.keys(clientErrors).length > 0 && (
              <p role="alert" className="text-sm font-semibold text-danger">
                Some fields need attention before saving.
              </p>
            )}

            <div className="flex flex-col gap-3 pt-1">
              {canSubmit && (
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={busy !== null}
                  onClick={() => void run(true)}
                >
                  {busy === "submit" && <Spinner className="size-5" />} Submit for review
                </button>
              )}
              <button
                type="button"
                className={clsx("btn", canSubmit ? "btn-outline" : "btn-primary")}
                disabled={busy !== null}
                onClick={() => void run(false)}
              >
                {busy === "save" && <Spinner className="size-5" />}{" "}
                {canSubmit ? "Save as draft" : "Save changes"}
              </button>
            </div>
            <p className="text-xs text-ink-subtle">
              {canSubmit
                ? "A draft isn't visible to sales. Submitting sends it to someone else, who approves it; you can't approve your own work."
                : "Identity is frozen once submitted. Profile and stock rule changes save straight away."}
            </p>
          </div>
        </aside>
      </div>
    </div>
  );
}

const SECTIONS: Array<[string, string]> = [
  ["basics", "Basics"],
  ["classification", "Classification"],
  ["units", "Units & packs"],
  ["pricing", "Pricing"],
  ["stock-rules", "Stock rules"],
  ["codes", "Barcodes & suppliers"],
];

/** Parent records this user drafted and the product uses: they go for review too. */
async function ownParentDrafts(
  ids: Record<"ingredients" | "brands" | "manufacturers", string[]>,
  userId: string,
): Promise<DraftRef[]> {
  const out: DraftRef[] = [];
  for (const collection of ["manufacturers", "brands", "ingredients"] as const) {
    for (const id of new Set(ids[collection].filter(Boolean))) {
      const record = await call(
        api.GET("/api/v1/catalogue/{collection}/{id}", { params: { path: { collection, id } } }),
      );
      if (record.status === "draft" && record.created_by === userId)
        out.push({ collection, record });
    }
  }
  return out;
}

// ---------------------------------------------------------------------------------------
// Sections
// ---------------------------------------------------------------------------------------

function Section({
  id,
  n,
  title,
  aside,
  children,
}: {
  id: string;
  n: number;
  title: string;
  aside?: string;
  children: ReactNode;
}) {
  return (
    <section
      id={id}
      aria-labelledby={`${id}-title`}
      className="glass scroll-mt-6 px-5 py-6 sm:px-7"
    >
      <h2
        id={`${id}-title`}
        className="flex flex-wrap items-center gap-x-3 gap-y-1 text-lg font-bold"
      >
        <span
          aria-hidden
          className="grid size-7 shrink-0 place-items-center rounded-full bg-brand-50 text-sm text-brand-700"
        >
          {n}
        </span>
        {title}
        {aside && <span className="text-sm font-medium text-ink-subtle">{aside}</span>}
      </h2>
      <div className="mt-5 space-y-5">{children}</div>
    </section>
  );
}

/**
 * Prices aren't set in the product form: they go through price change requests
 * that a second person approves (BD-42). This shows the prices in force and links
 * to propose a change.
 */
function PricingSection({
  productId,
  sku,
  productApproved,
}: {
  productId: string | null;
  sku: Sku | null;
  productApproved: boolean;
}) {
  const access = useCatalogueAccess();
  if (!productId || !sku || !productApproved)
    return (
      <Placeholder
        title="Prices come after approval"
        note="Prices aren't set on the product. Once the product and its SKU are approved, finance proposes wholesale and retail prices in a price change request, and a second person approves it."
      />
    );
  if (!access.prices)
    return (
      <Placeholder
        title="Set by price change requests"
        note="Prices show to finance, approvers and those who quote prices. Finance proposes changes; a second person approves them."
      />
    );
  return (
    <div className="space-y-3">
      <PricingPanelBody productId={productId} skus={[sku]} />
      <div className="flex flex-wrap items-center gap-3">
        {access.priceManage && (
          <PriceChangeLink productId={productId} className="btn btn-outline">
            Propose a price change
          </PriceChangeLink>
        )}
        <p className="text-sm text-ink-subtle">
          Prices change through a request with an effective date; a second person approves it.
        </p>
      </div>
    </div>
  );
}

function Placeholder({ title, note }: { title: string; note: string }) {
  return (
    <div className="rounded-control border border-dashed border-brand-200 bg-white/50 px-4 py-4">
      <p className="flex items-center gap-2 font-semibold text-ink">
        <Info aria-hidden className="size-4 text-brand-600" /> {title}
      </p>
      <p className="mt-1 text-sm">{note}</p>
    </div>
  );
}

function Note({ children }: { children: ReactNode }) {
  return (
    <p className="flex items-start gap-2 rounded-control bg-info-50 px-4 py-3 text-sm">
      <Info aria-hidden className="mt-0.5 size-4 shrink-0 text-brand-600" />
      <span>{children}</span>
    </p>
  );
}

function ReadOnly({ label, value, hint }: { label: string; value: ReactNode; hint?: string }) {
  return (
    <div className="flex flex-col gap-1.5">
      <span className="text-sm font-semibold text-ink">{label}</span>
      <span className="flex min-h-11 items-center rounded-control border border-line bg-canvas/60 px-3 break-all text-ink">
        {value}
      </span>
      {hint && <span className="text-xs text-ink-subtle">{hint}</span>}
    </div>
  );
}

function BasicsSection({
  form,
  setForm,
  setFields,
  saved,
  edit,
  errors,
  composition,
  ingredientNames,
  brandName,
}: {
  form: ProductForm;
  setForm: Dispatch<SetStateAction<ProductForm>>;
  setFields: Dispatch<SetStateAction<FormState>>;
  saved: Saved;
  edit: Editable;
  errors: Record<string, string>;
  composition: string | null;
  ingredientNames: Record<string, string>;
  brandName: string | null;
}) {
  const f = form.fields;
  const set =
    <K extends keyof FormState>(k: K) =>
    (v: FormState[K]) =>
      setFields((x) => ({ ...x, [k]: v }));
  const code = saved.sku?.stock_code;
  const terms = searchTerms({
    name: f.name,
    brand: brandName,
    ingredients: form.formulation === "define" ? Object.values(ingredientNames) : [],
    stockCode: code,
  });

  if (!edit.product) {
    const p = saved.product!;
    return (
      <Section id="basics" n={1} title="Basics">
        <div className="grid gap-4 sm:grid-cols-3">
          <ReadOnly label="Product" value={p.display_label} />
          <ReadOnly label="Kind" value={humanize(p.kind)} />
          <ReadOnly label="Product code" value={code ?? "—"} />
        </div>
        {saved.formulation && (
          <p className="text-sm">
            Label reads: <b className="text-ink">{saved.formulation.display_label}</b>
          </p>
        )}
        <Note>
          {p.status === "in_review"
            ? "In review: name and composition are frozen until someone else approves or returns it."
            : "Approved name and composition are never rewritten. To change them, draft a new product in the catalogue."}
        </Note>
      </Section>
    );
  }

  return (
    <Section id="basics" n={1} title="Basics">
      <div className="grid gap-4 sm:grid-cols-3">
        <SelectField
          label="Kind"
          value={f.kind}
          onChange={set("kind")}
          options={enumOptions(["medicine", "device", "other"])}
          error={errors.kind}
        />
        <TextField
          label="Product name"
          className="sm:col-span-2"
          value={f.name}
          onChange={set("name")}
          error={errors.name}
          placeholder={f.kind === "device" ? "Disposable syringe 5 ml" : undefined}
          hint={
            f.kind === "medicine"
              ? "Optional for medicines: the label comes from the brand and composition."
              : "Required for devices and other items."
          }
        />
        <ReadOnly
          label="Product code"
          value={code ?? <span className="text-ink-subtle">Assigned when saved</span>}
          hint="The SKU's stock code, generated by Medina."
        />
        <div className="grid gap-2">
          <RecordPicker
            label="Brand"
            collection="brands"
            value={f.brand_id}
            onChange={set("brand_id")}
            error={errors.brand_id}
            optional
          />
          <QuickCreateRecord collection="brands" noun="brand" onCreated={set("brand_id")} />
        </div>
        <div className="grid gap-2">
          <RecordPicker
            label="Manufacturer"
            collection="manufacturers"
            value={f.manufacturer_id}
            onChange={set("manufacturer_id")}
            error={errors.manufacturer_id}
            optional
          />
          <QuickCreateRecord
            collection="manufacturers"
            noun="manufacturer"
            onCreated={set("manufacturer_id")}
          />
        </div>
      </div>

      {f.kind === "medicine" && (
        <>
          <fieldset className="flex flex-wrap gap-x-6 gap-y-2">
            <legend className="mb-2 text-sm font-semibold text-ink">Composition</legend>
            {(
              [
                ["define", "Type the ingredients"],
                ["pick", "Use an existing formulation"],
              ] as const
            ).map(([mode, label]) => (
              <label key={mode} className="flex min-h-11 cursor-pointer items-center gap-2">
                <input
                  type="radio"
                  name="formulation-mode"
                  className="size-5 accent-brand-600"
                  checked={form.formulation === mode}
                  disabled={mode === "define" && !edit.formulation && !!saved.formulation}
                  onChange={() => setForm((p) => ({ ...p, formulation: mode }))}
                />
                <span className="font-semibold text-ink">{label}</span>
              </label>
            ))}
          </fieldset>

          {form.formulation === "pick" ? (
            <RecordPicker
              label="Formulation"
              collection="formulations"
              value={f.formulation_id}
              onChange={set("formulation_id")}
              error={errors.formulation_id}
              hint="An approved or drafted formulation: its ingredients and strengths."
            />
          ) : (
            <>
              <div className="grid gap-4 sm:grid-cols-3">
                <SelectField
                  label="Dosage form"
                  value={f.dosage_form}
                  onChange={set("dosage_form")}
                  options={enumOptions(DOSAGE_FORMS)}
                  error={errors.dosage_form}
                />
                <SelectField
                  label="Route"
                  value={f.route}
                  onChange={set("route")}
                  options={enumOptions(ROUTES)}
                  error={errors.route}
                />
                <SelectField
                  label="Release"
                  value={f.release_type}
                  onChange={set("release_type")}
                  options={enumOptions(RELEASE_TYPES)}
                  error={errors.release_type}
                />
              </div>
              <IngredientRows
                lines={f.ingredients}
                setFields={setFields}
                errors={errors}
                composition={composition ?? ""}
              />
            </>
          )}
          <TextField
            label="ATC code"
            value={f.atc_code}
            onChange={set("atc_code")}
            error={errors.atc_code}
            placeholder="J01CR02"
            hint="Optional, full or partial."
            className="sm:max-w-xs"
          />
        </>
      )}

      {f.kind === "device" && (
        <DeviceAttributeFields form={f} setForm={setFields} errors={errors} />
      )}

      {terms.length > 0 && (
        <div className="rounded-control bg-brand-50/60 px-4 py-3 text-sm">
          <p className="font-semibold text-ink">Search will find this product by</p>
          <p className="mt-1 break-words">{terms.map((t) => `“${t}”`).join(", ")}</p>
        </div>
      )}
    </Section>
  );
}

function IngredientRows({
  lines,
  setFields,
  errors,
  composition,
}: {
  lines: IngredientLine[];
  setFields: Dispatch<SetStateAction<FormState>>;
  errors: Record<string, string>;
  composition: string;
}) {
  const per = sharedPer(lines);
  const setLine = (i: number, patch: Partial<IngredientLine>) =>
    setFields((f) => ({
      ...f,
      ingredients: f.ingredients.map((l, j) => (j === i ? { ...l, ...patch } : l)),
    }));
  const setPer = (patch: Partial<Pick<IngredientLine, "per_amount" | "per_unit">>) =>
    setFields((f) => ({ ...f, ingredients: f.ingredients.map((l) => ({ ...l, ...patch })) }));
  const e = (i: number, k: string) =>
    errors[`ingredients[${i}].${k}`] ?? errors[`ingredients.${i}.${k}`];
  const addIngredient = (id = "") =>
    setFields((f) => {
      const empty = f.ingredients.findIndex((l) => !l.ingredient_id);
      if (id && empty >= 0)
        return {
          ...f,
          ingredients: f.ingredients.map((l, j) => (j === empty ? { ...l, ingredient_id: id } : l)),
        };
      return {
        ...f,
        ingredients: [
          ...f.ingredients,
          { ...EMPTY_LINE, ingredient_id: id, ...sharedPer(f.ingredients) },
        ],
      };
    });

  return (
    <fieldset className="overflow-hidden rounded-control border border-line bg-white/70">
      <legend className="sr-only">Active ingredients</legend>
      <div className="flex flex-wrap items-center gap-3 border-b border-line bg-brand-50/60 px-4 py-3">
        <span className="font-bold text-ink">Active ingredients</span>
        <span className="chip bg-brand-600 px-2.5 py-0.5 text-xs text-white">{lines.length}</span>
        <span className="min-w-[12rem] flex-1 text-xs text-ink-subtle">
          One row per ingredient. A combination product lists them all.
        </span>
        <div className="flex items-center gap-2 text-sm font-semibold text-ink">
          <span aria-hidden>Strength per</span>
          <input
            aria-label="Strength per amount"
            className={clsx(inputClass, "w-16")}
            inputMode="decimal"
            placeholder="1"
            value={per.per_amount}
            disabled={!per.per_unit}
            onChange={(ev) => setPer({ per_amount: ev.target.value })}
          />
          <select
            aria-label="Strength per unit"
            className={clsx(inputClass, "w-28")}
            value={per.per_unit}
            onChange={(ev) => setPer({ per_unit: ev.target.value })}
          >
            <option value="">dose unit</option>
            {PER_UNITS.map((u) => (
              <option key={u} value={u}>
                {u}
              </option>
            ))}
          </select>
        </div>
      </div>
      {errors.ingredients && (
        <p role="alert" className="px-4 pt-3 text-sm text-danger">
          {errors.ingredients}
        </p>
      )}
      <ol className="space-y-4 p-4">
        {lines.map((line, i) => (
          <li
            key={i}
            className="grid gap-3 sm:grid-cols-[1.75rem_minmax(0,3fr)_minmax(0,1fr)_6.5rem_auto] sm:items-start"
          >
            <span
              aria-hidden
              className="hidden size-7 place-items-center rounded-full bg-brand-50 text-sm font-bold text-brand-700 sm:mt-8 sm:grid"
            >
              {i + 1}
            </span>
            <RecordPicker
              label={`Ingredient ${i + 1}`}
              collection="ingredients"
              value={line.ingredient_id}
              onChange={(v) => setLine(i, { ingredient_id: v })}
              error={e(i, "ingredient_id")}
              hint="Type to search the ingredient list."
            />
            <TextField
              label="Amount"
              value={line.amount}
              onChange={(v) => setLine(i, { amount: v })}
              inputMode="decimal"
              placeholder="500"
              error={e(i, "strength.amount") ?? e(i, "strength")}
            />
            <SelectField
              label="Unit"
              value={line.unit}
              onChange={(v) => setLine(i, { unit: v })}
              options={enumOptions(STRENGTH_UNITS).map((o) => ({
                ...o,
                label: o.value === "percent" ? "%" : o.value === "iu" ? "IU" : o.value,
              }))}
            />
            <button
              type="button"
              className="btn btn-ghost px-3 sm:mt-7"
              aria-label={`Remove ingredient ${i + 1}`}
              disabled={lines.length === 1}
              onClick={() =>
                setFields((f) => ({ ...f, ingredients: f.ingredients.filter((_, j) => j !== i) }))
              }
            >
              <Trash2 className="size-5" />
            </button>
          </li>
        ))}
      </ol>
      <div className="flex flex-wrap items-center gap-3 border-t border-line px-4 py-3">
        <button type="button" className="btn btn-outline min-h-10" onClick={() => addIngredient()}>
          <Plus aria-hidden className="size-5" /> Add ingredient
        </button>
        <QuickCreateRecord
          collection="ingredients"
          noun="ingredient"
          onCreated={(id) => addIngredient(id)}
        />
        <p className="min-w-0 basis-full text-sm break-words">
          Label reads: <b className="text-ink">{composition}</b>
        </p>
      </div>
    </fieldset>
  );
}

function ClassificationSection({
  form,
  setForm,
  edit,
  saved,
  errors,
  categories,
}: {
  form: ProductForm;
  setForm: Dispatch<SetStateAction<ProductForm>>;
  edit: Editable;
  saved: Saved;
  errors: Record<string, string>;
  categories: ReturnType<typeof useProductCategories>;
}) {
  const p = form.profile;
  const set =
    <K extends keyof ProductForm["profile"]>(k: K) =>
    (v: ProductForm["profile"][K]) =>
      setForm((x) => ({ ...x, profile: { ...x.profile, [k]: v } }));
  const frozen = !edit.profile;
  return (
    <Section id="classification" n={2} title="Classification & compliance">
      {frozen && (
        <Note>
          {saved.product?.status === "in_review"
            ? "The profile is frozen while the product is in review."
            : "An inactive product's profile can't change."}
        </Note>
      )}
      <fieldset disabled={frozen} className="space-y-5 disabled:opacity-70">
        <div role="radiogroup" aria-label="Schedule" className="flex flex-wrap gap-3">
          {[{ value: "" as const, label: "Not set", sub: "Decide later" }, ...SCHEDULES].map(
            (s) => {
              const on = p.schedule === s.value;
              return (
                <button
                  key={s.value || "none"}
                  type="button"
                  role="radio"
                  aria-checked={on}
                  onClick={() => set("schedule")(s.value)}
                  className={clsx(
                    "min-h-11 min-w-[10rem] flex-1 rounded-control px-4 py-3 text-left font-semibold transition sm:flex-none",
                    on
                      ? "border-2 border-brand-600 bg-brand-50 text-brand-700"
                      : "border border-line bg-white text-ink hover:bg-brand-50/60",
                  )}
                >
                  <span className="block">{s.label}</span>
                  <span className="block text-xs font-medium text-ink-subtle">{s.sub}</span>
                </button>
              );
            },
          )}
        </div>
        {errors.schedule && (
          <p role="alert" className="text-sm text-danger">
            {errors.schedule}
          </p>
        )}
        <p className="text-xs text-ink-subtle">
          A pharmacy-only schedule isn&apos;t available yet.
        </p>
        <div className="grid gap-4 sm:grid-cols-3">
          <div className="grid gap-2">
            {categories.error ? (
              <ErrorNotice error={categories.error} />
            ) : (
              <SelectField
                label="Category"
                value={p.category_id}
                onChange={set("category_id")}
                options={(categories.data ?? []).map((c) => ({ value: c.id, label: c.name }))}
                placeholder={categories.isPending ? "Loading…" : "No category"}
                error={errors.category_id}
              />
            )}
            {!frozen && <QuickCreateCategory onCreated={set("category_id")} />}
          </div>
          <TextField
            label="PPB registration no."
            value={p.ppb_registration_number}
            onChange={set("ppb_registration_number")}
            error={errors.ppb_registration_number}
            hint="As printed on the pack. Up to 50 characters."
          />
          <ReadOnly
            label="Track batches & expiry"
            value="Yes · always"
            hint="Every product is tracked by batch and expiry."
          />
          <TextField
            label="Storage"
            className="sm:col-span-2"
            value={p.storage_instructions}
            onChange={set("storage_instructions")}
            error={errors.storage_instructions}
            placeholder="Store below 25°C in a dry place"
          />
          <div className="flex items-end">
            <CheckboxField
              label="Cold chain (2–8°C)"
              checked={p.cold_chain}
              onChange={set("cold_chain")}
            />
          </div>
          <div className="flex items-end">
            <CheckboxField
              label="General sale (retail outlets may buy it)"
              checked={p.general_sale}
              onChange={set("general_sale")}
            />
          </div>
        </div>
        <p className="text-xs text-ink-subtle">
          Classification saves straight away; it doesn&apos;t wait for review.
        </p>
      </fieldset>
    </Section>
  );
}

function UnitsSection({
  fields: f,
  setFields,
  saved,
  edit,
  errors,
  otherSkus,
}: {
  fields: FormState;
  setFields: Dispatch<SetStateAction<FormState>>;
  saved: Saved;
  edit: Editable;
  errors: Record<string, string>;
  otherSkus: Sku[];
}) {
  const set =
    <K extends keyof FormState>(k: K) =>
    (v: FormState[K]) =>
      setFields((x) => ({ ...x, [k]: v }));
  const sku = saved.sku;
  const units = useCatalogueList(
    "uoms",
    { parent_id: sku?.id ?? "", limit: 50 },
    sku?.status === "approved",
  );
  const packs = ((units.data?.items ?? []) as SkuUom[]).filter((u) => u.status !== "inactive");
  return (
    <Section id="units" n={3} title="Units & packaging">
      <datalist id="product-unit-codes">
        {UNIT_CODES.map((u) => (
          <option key={u} value={u} />
        ))}
      </datalist>
      {edit.sku ? (
        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
          <TextField
            label="Base unit"
            value={f.base_unit}
            onChange={set("base_unit")}
            list="product-unit-codes"
            error={errors.base_unit}
            hint="Stock is counted in this. Locked once approved."
          />
          <TextField
            label="Presentation"
            value={f.presentation}
            onChange={set("presentation")}
            error={errors.presentation}
            placeholder="bottle"
            hint="How it is packed, e.g. bottle, box."
          />
          <TextField
            label="Contents per base unit"
            value={f.contents_amount}
            onChange={set("contents_amount")}
            inputMode="decimal"
            placeholder="70"
            error={errors["contents.amount"] ?? errors.contents}
            hint="Optional, e.g. 70 ml per bottle."
          />
          <SelectField
            label="Contents unit"
            value={f.contents_unit}
            onChange={set("contents_unit")}
            options={enumOptions(CONTENT_UNITS).map((o) => ({ ...o, label: o.value }))}
          />
        </div>
      ) : (
        <div className="grid gap-4 sm:grid-cols-3">
          <ReadOnly label="SKU" value={sku?.display_label ?? "—"} />
          <ReadOnly label="Base unit" value={sku?.base_unit ?? "—"} />
          <ReadOnly label="Stock code" value={sku?.stock_code ?? "—"} />
        </div>
      )}

      <div className="rounded-control bg-brand-50/60 px-4 py-3 text-sm">
        <p className="font-semibold text-ink">Pack sizes</p>
        {sku?.status === "approved" ? (
          <div className="mt-2 flex flex-wrap items-center gap-2">
            {units.isPending ? (
              <Spinner className="size-4 text-brand-600" />
            ) : packs.length === 0 ? (
              <span>No pack units yet.</span>
            ) : (
              packs.map((u) => (
                <span key={u.id} className="chip bg-white text-ink">
                  1 {u.unit_code} = {unitFactor(u)} {sku.base_unit}
                  {u.status !== "approved" && (
                    <span className="text-xs text-ink-subtle">({STATUS_LABEL[u.status]})</span>
                  )}
                </span>
              ))
            )}
            <Link
              to="/products/catalogue/$collection/new"
              params={{ collection: "uoms" }}
              search={{ sku_id: sku.id }}
              className="link ml-auto"
            >
              Add a pack unit
            </Link>
          </div>
        ) : (
          <p className="mt-1">
            Pack units (for example 1 carton = 20 bottles) are added once the SKU is approved, so
            stock is always counted in {f.base_unit.trim() || "the base unit"}.
          </p>
        )}
      </div>

      {otherSkus.length > 0 && (
        <div className="text-sm">
          <p className="font-semibold text-ink">
            This page edits {sku?.stock_code}. The product&apos;s other SKUs:
          </p>
          <ul className="mt-1 space-y-1">
            {otherSkus.map((s) => (
              <li key={s.id}>
                <Link
                  to="/products/catalogue/$collection/$recordId"
                  params={{ collection: "skus", recordId: s.id }}
                  className="link"
                >
                  {s.stock_code} · {s.display_label}
                </Link>{" "}
                <span className="text-ink-subtle">({STATUS_LABEL[s.status]})</span>
              </li>
            ))}
          </ul>
        </div>
      )}
    </Section>
  );
}

function StockRulesSection({
  form,
  setForm,
  rows,
  rulesReadable,
  stockError,
  baseUnit,
  errors,
}: {
  form: ProductForm;
  setForm: Dispatch<SetStateAction<ProductForm>>;
  rows: RuleRow[];
  rulesReadable: boolean;
  stockError: ApiError | null;
  baseUnit: string;
  errors: Record<string, string>;
}) {
  const unit = baseUnit.trim();
  const setRule = (branch: string, k: "reorder_at" | "max", v: string) =>
    setForm((p) => {
      const cur = p.rules[branch] ?? { reorder_at: "", max: "" };
      return { ...p, rules: { ...p.rules, [branch]: { ...cur, [k]: v } } };
    });
  return (
    <Section
      id="stock-rules"
      n={5}
      title="Stock rules by branch"
      aside={unit ? `in ${unit}` : undefined}
    >
      {stockError ? (
        <ErrorNotice error={stockError} />
      ) : !rulesReadable ? (
        <Note>
          Current stock rules need stock access to read, so they can&apos;t be changed here.
        </Note>
      ) : rows.length === 0 ? (
        <Note>
          Reorder levels are set by a branch manager (they need the stock rules permission at the
          branch). Opening stock comes in through goods receiving.
        </Note>
      ) : (
        <>
          <div className="overflow-x-auto rounded-control border border-line bg-white/70">
            <table className="w-full min-w-[34rem] text-left text-sm">
              <caption className="sr-only">Reorder level and maximum stock by branch</caption>
              <thead className="bg-brand-50/60 text-xs text-ink-subtle">
                <tr>
                  <th scope="col" className="px-4 py-2 font-semibold">
                    Branch
                  </th>
                  <th scope="col" className="px-2 py-2 font-semibold">
                    Reorder at
                  </th>
                  <th scope="col" className="px-2 py-2 font-semibold">
                    Max stock
                  </th>
                  <th scope="col" className="px-4 py-2 font-semibold">
                    Opening stock
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map((r) => {
                  const v = form.rules[r.branchId] ?? { reorder_at: "", max: "" };
                  const change = r.canManage ? ruleChange(v, r.rule) : { kind: "none" as const };
                  return (
                    <tr key={r.branchId} className="border-t border-line align-top">
                      <th scope="row" className="px-4 py-3 font-semibold text-ink">
                        {r.name}
                        {change.kind !== "none" && (
                          <span className="block text-xs font-medium text-warning">
                            {change.kind === "remove" ? "Rule will be removed" : "Unsaved change"}
                          </span>
                        )}
                      </th>
                      {r.canManage ? (
                        <>
                          <td className="px-2 py-2">
                            <RuleInput
                              label={`${r.name} reorder at`}
                              value={v.reorder_at}
                              onChange={(x) => setRule(r.branchId, "reorder_at", x)}
                              error={errors[`rules.${r.branchId}.reorder_at`]}
                            />
                          </td>
                          <td className="px-2 py-2">
                            <RuleInput
                              label={`${r.name} max`}
                              value={v.max}
                              onChange={(x) => setRule(r.branchId, "max", x)}
                              error={errors[`rules.${r.branchId}.max`]}
                            />
                          </td>
                        </>
                      ) : (
                        <>
                          <td className="px-2 py-3">
                            {r.rule ? formatQty(r.rule.reorder_at) : "—"}
                          </td>
                          <td className="px-2 py-3">{r.rule ? formatQty(r.rule.max) : "—"}</td>
                        </>
                      )}
                      <td className="px-4 py-3 text-xs text-ink-subtle">
                        {r.canManage ? "Via goods receiving" : "Read only: set by the branch"}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <p className="text-xs text-ink-subtle">
            Whole {unit || "base units"}. Stock at or below the reorder level shows as below
            reorder. Leave both blank for no rule. Rules save with the product and apply straight
            away.
          </p>
        </>
      )}
    </Section>
  );
}

function RuleInput({
  label,
  value,
  onChange,
  error,
}: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  error?: string;
}) {
  return (
    <Field label={label} error={error} className="[&>label]:sr-only">
      {(p) => (
        <input
          {...p}
          className={clsx(inputClass, "w-28")}
          inputMode="numeric"
          value={value}
          onChange={(e) => onChange(e.target.value)}
        />
      )}
    </Field>
  );
}

function CodesSection({
  sku,
  barcodes,
}: {
  sku: Sku | null;
  barcodes: ReturnType<typeof useCatalogueList> | null;
}) {
  const items = ((barcodes?.data?.items ?? []) as Barcode[]).filter((b) => b.status !== "inactive");
  return (
    <Section id="codes" n={6} title="Barcodes & suppliers">
      {sku && barcodes ? (
        <div className="space-y-2">
          <p className="text-sm font-semibold text-ink">Barcodes</p>
          {barcodes.isPending ? (
            <Spinner className="size-4 text-brand-600" />
          ) : barcodes.error ? (
            <ErrorNotice error={barcodes.error} />
          ) : items.length === 0 ? (
            <p className="text-sm">No barcode yet.</p>
          ) : (
            <ul className="flex flex-wrap gap-2">
              {items.map((b) => (
                <li key={b.id} className="chip bg-white font-mono text-ink">
                  {b.barcode}
                  <span className="font-sans text-xs text-ink-subtle">
                    {b.unit_code}
                    {b.status !== "approved" && ` · ${STATUS_LABEL[b.status]}`}
                  </span>
                </li>
              ))}
            </ul>
          )}
          <Link
            to="/products/catalogue/$collection/new"
            params={{ collection: "barcodes" }}
            search={{ sku_id: sku.id }}
            className="link inline-block"
          >
            Add a barcode
          </Link>
        </div>
      ) : (
        <Note>
          Barcodes are added once the SKU is approved: each is printed on a pack unit, and someone
          else approves it.
        </Note>
      )}
      <Placeholder
        title="Main supplier"
        note="Arrives with supplier product links in Procurement. Suppliers are chosen on each purchase order today."
      />
    </Section>
  );
}

// ---------------------------------------------------------------------------------------
// Summary bits and quick create
// ---------------------------------------------------------------------------------------

function SummaryRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex justify-between gap-3">
      <dt>{label}</dt>
      <dd className="min-w-0 text-right font-semibold break-words text-ink">{value}</dd>
    </div>
  );
}

function CheckLine({ item }: { item: CheckItem }) {
  const Icon = item.tone === "ok" ? Check : item.tone === "warn" ? AlertTriangle : Info;
  return (
    <li
      className={clsx(
        "flex items-start gap-2 font-semibold",
        item.tone === "ok" && "text-success",
        item.tone === "warn" && "text-warning",
        item.tone === "info" && "font-medium text-ink-subtle",
      )}
    >
      <Icon aria-hidden className="mt-0.5 size-4 shrink-0" />
      <span>
        <span className="sr-only">
          {item.tone === "ok" ? "Done: " : item.tone === "warn" ? "To do: " : "Note: "}
        </span>
        {item.text}
      </span>
    </li>
  );
}

function NameDialog({
  noun,
  description,
  create,
  onCreated,
}: {
  noun: string;
  description: string;
  create: (name: string, key: string) => Promise<{ id: string }>;
  onCreated: (id: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const idem = useIdempotencyKey();
  const m = useMutation<{ id: string }, ApiError, string>({
    mutationFn: (n) => create(n, idem.key()),
    onSuccess: (r) => {
      idem.renew();
      onCreated(r.id);
      setOpen(false);
      setName("");
    },
    onError: (e) => {
      if (e.status >= 400 && e.status < 500) idem.renew();
    },
  });
  const errs = m.error ? fieldErrors(m.error.fields) : {};
  return (
    <>
      <button
        type="button"
        className="btn btn-ghost min-h-9 justify-start self-start px-2 text-sm"
        onClick={() => {
          m.reset();
          setOpen(true);
        }}
      >
        <Plus aria-hidden className="size-4" /> New {noun}
      </button>
      <Dialog open={open} onOpenChange={setOpen} title={`New ${noun}`} description={description}>
        <form
          noValidate
          className="space-y-4"
          onSubmit={(e) => {
            e.preventDefault();
            e.stopPropagation();
            if (name.trim()) m.mutate(name.trim());
          }}
        >
          <TextField
            label={`${humanize(noun)} name`}
            value={name}
            onChange={setName}
            error={errs.name}
            required
          />
          {m.error && !errs.name && <ErrorNotice error={m.error} />}
          <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
            <button type="button" className="btn btn-outline" onClick={() => setOpen(false)}>
              Cancel
            </button>
            <button
              type="submit"
              className="btn btn-primary"
              disabled={m.isPending || !name.trim()}
            >
              {m.isPending && <Spinner className="size-5" />} Add {noun}
            </button>
          </div>
        </form>
      </Dialog>
    </>
  );
}

function QuickCreateRecord({
  collection,
  noun,
  onCreated,
}: {
  collection: Extract<Collection, "ingredients" | "brands" | "manufacturers">;
  noun: string;
  onCreated: (id: string) => void;
}) {
  const create = useCreateRecord(collection);
  return (
    <NameDialog
      noun={noun}
      description={`Saved as a draft ${noun}. It goes for review with this product; someone else approves it.`}
      create={(name, key) => create.mutateAsync({ body: { name }, key })}
      onCreated={onCreated}
    />
  );
}

function QuickCreateCategory({ onCreated }: { onCreated: (id: string) => void }) {
  const create = useCreateCategory();
  return (
    <NameDialog
      noun="category"
      description="Categories are shared by the whole organization and need no approval."
      create={(name, key) => create.mutateAsync({ name, key })}
      onCreated={onCreated}
    />
  );
}
