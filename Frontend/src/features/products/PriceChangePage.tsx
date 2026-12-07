//! Price change request (PriceChange design, screen 5). A new request starts
//! from a product (/products/p/:productId/price-change/new?sku=&branch=) for the
//! organization list or one branch's own list (BD-44); a request
//! lives at /products/price-changes/:id with its prices against today's price
//! and cost, who is affected, the approval timeline, the approver's decision
//! (four eyes, BD-42) with the below-minimum override, and the price history.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { AlertTriangle, CheckCircle2, Pencil, Send, Undo2, XCircle } from "lucide-react";
import { useState, type ReactNode } from "react";
import { CheckboxField, Field, inputClass, SelectField } from "../../components/Form";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { useAllRecords, useRecord, type Product, type Sku } from "./api";
import { formatDateTime } from "./labels";
import {
  apiErrors,
  emptyForm,
  formFromChange,
  previewRow,
  priceRows,
  rowKey,
  toLines,
  validate,
  type FormErrors,
  type PriceChangeForm,
  type PriceRow,
} from "./priceChangeForm";
import {
  useBranchPrices,
  useCreatePriceChange,
  usePriceChange,
  useSkuPriceHistory,
  useSkuPrices,
  useStepPriceChange,
  useUpdatePriceChange,
  type PriceChange,
  type PriceChangeLine,
  type PriceLevel,
  type PriceSite,
  type PriceSource,
  type PricingValues,
  type ProposalStep,
  type SkuCost,
} from "./pricingApi";
import {
  CHANGE_STATUS_TONE,
  LEVEL_LABEL,
  PRICING_ERROR,
  changeStatusLabel,
  decisionFor,
  isMaker,
  priceChangeNumber,
  usePricingAccess,
} from "./pricingLabels";
import { checkPrice, formatMoney, formatPercent, type Seller } from "./pricingMath";
import { Loading, NoAccess, PhasePlaceholder, ProductsShell } from "./ProductsShell";
import { formatDate, localToday } from "./stockLabels";

const CRUMB_PRICES = { label: "Price lists", to: "/products/price-lists" };

// ---------------------------------------------------------------- new request

export function NewPriceChangePage({
  productId,
  sku,
  branch,
}: {
  productId: string;
  sku?: string;
  branch?: string;
}) {
  const access = usePricingAccess();
  const product = useRecord<Product>("products", productId);
  const skus = useAllRecords<Sku>("skus", { parent_id: productId }, access.manage);
  const label = product.data?.display_label ?? "Product";
  const crumbs = [{ label, to: `/products/p/${productId}` }, { label: "Price change" }];

  if (!access.manage) {
    return (
      <ProductsShell tab="prices" crumbs={crumbs}>
        <NoAccess what="price changes" />
      </ProductsShell>
    );
  }
  if (product.isPending || skus.isPending) {
    return (
      <ProductsShell tab="prices" crumbs={crumbs}>
        <Loading />
      </ProductsShell>
    );
  }
  if (product.error || skus.error) {
    return (
      <ProductsShell tab="prices" crumbs={crumbs}>
        <ErrorNotice error={product.error ?? skus.error} className="mx-auto max-w-xl" />
      </ProductsShell>
    );
  }
  const approved = skus.data.filter((s) => s.status === "approved");
  const chosen = approved.find((s) => s.id === sku) ?? approved[0];
  return (
    <ProductsShell tab="prices" crumbs={crumbs}>
      <div className="mx-auto flex max-w-6xl flex-col gap-5">
        <header className="flex flex-wrap items-center gap-3">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Price change request
          </h1>
          <span className={clsx("chip px-2.5 py-0.5 text-xs", CHANGE_STATUS_TONE.draft)}>New</span>
        </header>
        {!chosen ? (
          <PhasePlaceholder
            title="No approved SKU"
            note="Prices belong to an approved SKU. Approve one in the catalogue first."
          />
        ) : (
          <NewRequest
            key={`${chosen.id}:${branch ?? ""}`}
            product={product.data}
            sku={chosen}
            skus={approved}
            branch={branch}
          />
        )}
      </div>
    </ProductsShell>
  );
}

/** Where a request applies: the organization list, or one branch's own list. */
function scopeLabel(branch: PriceSite | null | undefined): string {
  return branch ? `${branch.name} only` : "Organization list · every branch without its own price";
}

/** "branch price" or "organization list": where today's price comes from. */
function SourceNote({ source }: { source: PriceSource | null | undefined }) {
  if (!source) return null;
  return (
    <span
      className={clsx(
        "block text-xs",
        source === "branch" ? "font-semibold text-brand-700" : "text-ink-subtle",
      )}
    >
      {source === "branch" ? "branch price" : "organization list"}
    </span>
  );
}

function NewRequest({
  product,
  sku,
  skus,
  branch,
}: {
  product: Product;
  sku: Sku;
  skus: Sku[];
  branch?: string;
}) {
  const navigate = useNavigate();
  const sites = useBranchPrices(sku.id);
  // Only a branch has a list of its own; the main warehouse sells from the organization's.
  const branches = (sites.data?.sites ?? []).filter((s) => !s.branch.is_main_warehouse);
  const site = branches.find((s) => s.branch.branch_id === branch)?.branch ?? null;
  const branchId = site?.branch_id ?? null;
  const prices = useSkuPrices(sku.id, branchId);
  // The server's date (branch time zone) decides "today", never the browser's clock.
  const today = prices.data?.as_of ?? localToday();
  const [form, setForm] = useState<PriceChangeForm>(() => emptyForm(today));
  const [errors, setErrors] = useState<FormErrors>({});
  const create = useCreatePriceChange();
  const submit = useStepPriceChange();
  const createKey = useIdempotencyKey();
  const submitKey = useIdempotencyKey();

  if (prices.isPending || (branch && sites.isPending)) return <Loading />;
  if (prices.error) return <ErrorNotice error={prices.error} />;
  const rows = priceRows(prices.data);
  const settings = prices.data.settings ?? null;
  const pending = create.isPending || submit.isPending;
  const seller: Seller = site ? "branch" : "organization";
  const go = (search: { sku?: string; branch?: string }) =>
    void navigate({
      to: "/products/p/$productId/price-change/new",
      params: { productId: product.id },
      search,
      replace: true,
    });

  const send = (andSubmit: boolean) => {
    const found = validate(form, rows, today);
    setErrors(found);
    if (Object.keys(found).length) return;
    const { lines, keys } = toLines(form, rows);
    create.mutate(
      {
        key: createKey.key(),
        body: {
          sku_id: sku.id,
          branch_id: branchId,
          effective_from: form.effective_from,
          reason: form.reason.trim(),
          lines,
        },
      },
      {
        onSuccess: (change) => {
          createKey.renew();
          const open = () =>
            void navigate({
              to: "/products/price-changes/$priceChangeId",
              params: { priceChangeId: change.id },
            });
          if (!andSubmit) return open();
          submit.mutate(
            {
              id: change.id,
              step: "submit",
              expected_version: change.version,
              key: submitKey.key(),
            },
            // Saved either way: a failed submit is retried from the request itself.
            { onSettled: open },
          );
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) createKey.renew();
          if (err.code === "VALIDATION_FAILED") setErrors(apiErrors(err.fields, keys));
        },
      },
    );
  };

  return (
    <>
      <p className="-mt-3">
        <span className="font-semibold text-ink">{product.display_label}</span> ·{" "}
        {prices.data.stock_code} · {scopeLabel(site)}
      </p>
      <div className="flex flex-col gap-3 sm:flex-row">
        {skus.length > 1 && (
          <SelectField
            label="SKU"
            className="sm:max-w-md sm:flex-1"
            value={sku.id}
            options={skus.map((s) => ({
              value: s.id,
              label: `${s.stock_code} · ${s.presentation}`,
            }))}
            onChange={(v) => go({ sku: v, branch: branchId ?? undefined })}
          />
        )}
        <SelectField
          label="Price list"
          className="sm:max-w-md sm:flex-1"
          value={branchId ?? ""}
          options={[
            { value: "", label: "Organization list (every branch)" },
            ...branches.map((s) => ({
              value: s.branch.branch_id,
              label: `${s.branch.name} only (branch price)`,
            })),
          ]}
          onChange={(v) => go({ sku: sku.id, branch: v || undefined })}
        />
      </div>
      <p className="-mt-2 text-sm text-ink-subtle">
        {site
          ? `A branch price applies at ${site.name} only and replaces the organization price there. Its minimum is on the branch cost: average cost plus the transfer markup.`
          : "The organization list applies at the main warehouse and at every branch without its own price. Each price must still meet the branch minimum."}
      </p>
      {!settings && <SettingsMissing />}
      {rows.length === 0 ? (
        <PhasePlaceholder
          title="No sale unit"
          note="This SKU has no approved unit it is sold in. Add one in the catalogue before pricing it."
        />
      ) : (
        <section aria-label="New prices" className="glass flex flex-col gap-5 px-5 py-5 sm:px-7">
          <CostStrip cost={prices.data.cost ?? null} baseUnit={sku.base_unit} />
          <PriceEditor
            rows={rows}
            form={form}
            setForm={setForm}
            errors={errors}
            settings={settings}
            averageCost={prices.data.cost?.average_cost ?? null}
            showCost={prices.data.cost != null}
            today={today}
            seller={seller}
            where={site?.name ?? null}
          />
          <ErrorNotice
            error={create.error?.code === "VALIDATION_FAILED" ? null : create.error}
            friendly={PRICING_ERROR}
          />
          <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
            <Link
              to="/products/p/$productId"
              params={{ productId: product.id }}
              search={{ tab: "pricing" }}
              className="btn btn-outline"
            >
              Cancel
            </Link>
            <button
              type="button"
              className="btn btn-outline"
              disabled={pending}
              onClick={() => send(false)}
            >
              Save draft
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={pending || !settings}
              onClick={() => send(true)}
            >
              {pending ? <Spinner className="size-5" /> : <Send aria-hidden className="size-5" />}
              Submit for approval
            </button>
          </div>
        </section>
      )}
    </>
  );
}

function SettingsMissing() {
  return (
    <p
      role="note"
      className="flex items-start gap-2 rounded-control bg-warning-50 px-4 py-3 text-sm text-warning"
    >
      <AlertTriangle aria-hidden className="mt-0.5 size-4 shrink-0" />
      <span>
        Pricing settings aren&apos;t approved yet, so prices can&apos;t be proposed or approved.{" "}
        <Link to="/products/price-lists/settings" className="font-semibold underline">
          Pricing settings
        </Link>
      </span>
    </p>
  );
}

/** Weighted-average cost and the latest receipt's cost (BD-07): finance only (BD-43). */
function CostStrip({ cost, baseUnit }: { cost: SkuCost | null; baseUnit: string }) {
  if (!cost) return null;
  return (
    <dl className="grid gap-3 rounded-control bg-brand-50/60 px-4 py-3 text-sm sm:grid-cols-3">
      <div>
        <dt className="font-semibold text-ink-subtle">Average cost per {baseUnit}</dt>
        <dd className="font-bold text-ink tabular-nums">
          {cost.average_cost
            ? `KES ${formatMoney(cost.average_cost_display ?? cost.average_cost)}`
            : "No cost yet"}
        </dd>
      </div>
      <div>
        <dt className="font-semibold text-ink-subtle">Latest receipt cost</dt>
        <dd className="text-ink tabular-nums">
          {cost.last_receipt_cost ? `KES ${formatMoney(cost.last_receipt_cost)}` : "—"}
          {cost.last_goods_receipt_number != null && (
            <span className="text-ink-subtle">
              {" "}
              · GRN-{String(cost.last_goods_receipt_number).padStart(5, "0")}
              {cost.last_received_on ? `, ${formatDate(cost.last_received_on)}` : ""}
            </span>
          )}
        </dd>
      </div>
      <div>
        <dt className="font-semibold text-ink-subtle">Stock at cost</dt>
        <dd className="text-ink tabular-nums">
          {cost.stock_value ? `KES ${formatMoney(cost.stock_value)}` : "—"}
        </dd>
      </div>
    </dl>
  );
}

// ---------------------------------------------------------------- the table

const GRID =
  "sm:grid sm:grid-cols-[minmax(8.5rem,1.3fr)_minmax(5rem,0.8fr)_minmax(7rem,1fr)_minmax(4.5rem,0.6fr)_minmax(8rem,1.2fr)] sm:items-center sm:gap-3";

function TableHead({ showCost }: { showCost: boolean }) {
  return (
    <div
      aria-hidden
      className={clsx(
        GRID,
        "hidden rounded-control bg-brand-50/70 px-3 py-2 text-xs font-semibold text-ink-subtle",
      )}
    >
      <span>Price level</span>
      <span className="text-right">Current</span>
      <span className="text-right">New</span>
      <span className="text-right">Change</span>
      <span className="text-right">{showCost ? "Margin now → new" : ""}</span>
    </div>
  );
}

/** One cell; on a phone it carries its own label. */
function Cell({
  label,
  children,
  className,
}: {
  label: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={clsx(
        "flex items-baseline justify-between gap-3 sm:block sm:text-right",
        className,
      )}
    >
      <span className="text-xs font-semibold text-ink-subtle sm:hidden">{label}</span>
      <span className="min-w-0 tabular-nums">{children}</span>
    </div>
  );
}

function levelUnit(level: PriceLevel, unit: string) {
  return `${LEVEL_LABEL[level]} · per ${unit}`;
}

function MarginCell({
  now,
  next,
  flagged,
}: {
  now: string | null | undefined;
  next: string | null | undefined;
  flagged?: boolean | null;
}) {
  if (!now && !next) return <>—</>;
  return (
    <>
      {formatPercent(now)} →{" "}
      <span className={clsx("font-semibold", flagged ? "text-warning" : "text-success")}>
        {formatPercent(next)}
      </span>
      {flagged && <span className="sr-only"> (below the margin flag)</span>}
    </>
  );
}

function PriceEditor({
  rows,
  form,
  setForm,
  errors,
  settings,
  averageCost,
  showCost,
  today,
  seller = "organization",
  where = null,
}: {
  rows: PriceRow[];
  form: PriceChangeForm;
  setForm: (f: PriceChangeForm) => void;
  errors: FormErrors;
  settings: PricingValues | null;
  averageCost: string | null;
  showCost: boolean;
  today: string;
  seller?: Seller;
  /** The branch whose own list this changes; null for the organization list. */
  where?: string | null;
}) {
  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-col gap-2">
        <TableHead showCost={showCost} />
        <ul aria-label="Prices" className="flex flex-col gap-2 sm:gap-0 sm:divide-y sm:divide-line">
          {rows.map((r) => {
            const typed = form.prices[r.key] ?? "";
            const p = previewRow(r, typed, settings, averageCost, seller);
            // The minimum depends on the cost only, not on the price typed.
            const floor = showCost
              ? checkPrice("0", averageCost, r.base_quantity, settings, seller)
              : null;
            const below = p.figures?.below_minimum;
            const error = errors[r.key];
            const id = `price-${r.key.replace(":", "-")}`;
            return (
              <li
                key={r.key}
                className={clsx(
                  GRID,
                  "flex flex-col gap-1.5 rounded-control border border-line bg-white/70 px-3 py-3 sm:rounded-none sm:border-0 sm:bg-transparent",
                )}
              >
                <label htmlFor={id} className="font-semibold text-ink">
                  {levelUnit(r.level, r.unit_code)}
                  {r.base_quantity !== 1 && (
                    <span className="block text-xs font-normal text-ink-subtle">
                      {r.base_quantity} × base unit
                    </span>
                  )}
                  {floor?.branch_cost && (
                    <span className="block text-xs font-normal text-ink-subtle">
                      branch cost {formatMoney(floor.branch_cost)} · minimum{" "}
                      {formatMoney(floor.minimum_price)}
                    </span>
                  )}
                </label>
                <Cell label="Current">
                  {r.current ? formatMoney(r.current) : "No price"}
                  <SourceNote source={r.source} />
                </Cell>
                <div className="flex flex-col gap-1 sm:items-end">
                  <input
                    id={id}
                    inputMode="decimal"
                    autoComplete="off"
                    placeholder={r.current ? "Unchanged" : "Price"}
                    className={clsx(inputClass, "text-right tabular-nums sm:max-w-32")}
                    value={typed}
                    aria-invalid={error ? true : undefined}
                    aria-describedby={error ? `${id}-err` : p.rounded ? `${id}-hint` : undefined}
                    onChange={(e) =>
                      setForm({ ...form, prices: { ...form.prices, [r.key]: e.target.value } })
                    }
                  />
                  {error ? (
                    <p id={`${id}-err`} role="alert" className="text-sm text-danger">
                      {error}
                    </p>
                  ) : p.rounded && p.rounded !== typed.trim() ? (
                    <p id={`${id}-hint`} className="text-xs text-ink-subtle">
                      Rounds to {formatMoney(p.rounded)}
                    </p>
                  ) : null}
                  {showCost && below && p.figures?.minimum_price && (
                    <p className="text-xs font-semibold text-warning">
                      Under the minimum {formatMoney(p.figures.minimum_price)}
                    </p>
                  )}
                  {showCost && p.rounded && below == null && settings && (
                    <p className="text-xs font-semibold text-warning">No cost to check against</p>
                  )}
                </div>
                <Cell label="Change">
                  {p.change ? formatPercent(p.change, { signed: true }) : "—"}
                </Cell>
                {showCost && (
                  <Cell label="Margin now → new">
                    <MarginCell
                      now={p.marginNow}
                      next={p.figures?.margin_percent}
                      flagged={p.figures?.margin_flagged}
                    />
                  </Cell>
                )}
              </li>
            );
          })}
        </ul>
        {errors.lines && (
          <p role="alert" className="text-sm text-danger">
            {errors.lines}
          </p>
        )}
        <p className="text-xs text-ink-subtle">
          Leave a price empty to keep it. Prices are in KES excluding VAT
          {settings
            ? settings.rounding === "half_up_whole_shilling"
              ? ", rounded half up to whole shillings"
              : ", rounded half up to cents"
            : ""}
          .{showCost && " Margin now is today's price against today's average cost."}
        </p>
      </div>
      <div className="grid gap-4 sm:grid-cols-[minmax(0,14rem)_1fr]">
        <Field
          label="Effective from"
          error={errors.effective_from}
          hint={
            where
              ? `Today or later, at ${where} only.`
              : "Today or later, at every branch without its own price."
          }
        >
          {(p) => (
            <input
              {...p}
              type="date"
              min={today}
              required
              className={inputClass}
              value={form.effective_from}
              onChange={(e) => setForm({ ...form, effective_from: e.target.value })}
            />
          )}
        </Field>
        <Field
          label="Reason"
          error={errors.reason}
          hint="Why the price changes, for the approver and the history."
        >
          {(p) => (
            <textarea
              {...p}
              required
              maxLength={1000}
              className={`${inputClass} min-h-24 py-2`}
              value={form.reason}
              onChange={(e) => setForm({ ...form, reason: e.target.value })}
            />
          )}
        </Field>
      </div>
    </div>
  );
}

/** A request's prices as the API judged them (change % and margins from the API). */
function LinesTable({ change, showCost }: { change: PriceChange; showCost: boolean }) {
  // An imported request prices many products: its lines show under each product.
  const multi = !change.sku_id;
  return (
    <div className="flex flex-col gap-2">
      <TableHead showCost={showCost} />
      <ul aria-label="Prices" className="flex flex-col gap-2 sm:gap-0 sm:divide-y sm:divide-line">
        {change.lines.map((l, i) => (
          <LineRow
            key={l.line_no}
            line={l}
            showCost={showCost}
            product={
              multi && change.lines[i - 1]?.sku_id !== l.sku_id
                ? `${l.product_label} · ${l.stock_code}`
                : null
            }
          />
        ))}
      </ul>
    </div>
  );
}

function LineRow({
  line: l,
  showCost,
  product = null,
}: {
  line: PriceChangeLine;
  showCost: boolean;
  /** The product heading before the first line of each product of an imported request. */
  product?: string | null;
}) {
  const below = l.new.below_minimum;
  return (
    <li
      className={clsx(
        GRID,
        "flex flex-col gap-1.5 rounded-control border border-line bg-white/70 px-3 py-3 sm:rounded-none sm:border-0 sm:bg-transparent",
      )}
    >
      <span className="font-semibold text-ink">
        {product && <span className="block text-sm font-bold text-brand-700">{product}</span>}
        {levelUnit(l.level, l.unit_code)}
      </span>
      <Cell label="Current">
        {l.current_price ? formatMoney(l.current_price) : "No price"}
        <SourceNote source={l.current_source} />
      </Cell>
      <Cell label="New">
        <span className="font-bold text-ink">{formatMoney(l.price)}</span>
        {l.requested_price !== l.price && (
          <span className="block text-xs text-ink-subtle">
            typed {formatMoney(l.requested_price)}
          </span>
        )}
        {showCost && below && (
          <span className="block text-xs font-semibold text-warning">
            {l.new.minimum_price
              ? `Under the minimum ${formatMoney(l.new.minimum_price)}`
              : "Under the minimum"}
          </span>
        )}
        {showCost && below == null && (
          <span className="block text-xs font-semibold text-warning">Not checked</span>
        )}
      </Cell>
      <Cell label="Change">
        {l.change_percent ? formatPercent(l.change_percent, { signed: true }) : "New"}
      </Cell>
      {showCost && (
        <Cell label="Margin now → new">
          <MarginCell
            now={l.now?.margin_percent}
            next={l.new.margin_percent}
            flagged={l.new.margin_flagged}
          />
        </Cell>
      )}
    </li>
  );
}

// ---------------------------------------------------------------- a request

export function PriceChangeDetailPage({ id }: { id: string }) {
  const access = usePricingAccess();
  const change = usePriceChange(id);
  const title = change.data ? priceChangeNumber(change.data.number) : "Price change";
  const crumbs = [CRUMB_PRICES, { label: title }];

  if (!access.changes) {
    return (
      <ProductsShell tab="prices" crumbs={crumbs}>
        <NoAccess what="price changes" />
      </ProductsShell>
    );
  }
  return (
    <ProductsShell tab="prices" crumbs={crumbs}>
      {change.isPending ? (
        <Loading />
      ) : change.error ? (
        <ErrorNotice error={change.error} className="mx-auto max-w-xl" friendly={PRICING_ERROR} />
      ) : (
        <Request change={change.data} />
      )}
    </ProductsShell>
  );
}

function Request({ change: c }: { change: PriceChange }) {
  const access = usePricingAccess();
  const [editing, setEditing] = useState(false);
  const today = c.as_of;
  const showCost = access.cost;
  return (
    <div className="mx-auto flex max-w-6xl flex-col gap-5">
      <header className="flex flex-col gap-1">
        <div className="flex flex-wrap items-center gap-2">
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
            Price change request
          </h1>
          <span className="chip bg-brand-100 px-2.5 py-0.5 text-xs text-brand-700">
            {priceChangeNumber(c.number)}
          </span>
          <span className={clsx("chip px-2.5 py-0.5 text-xs", CHANGE_STATUS_TONE[c.status])}>
            {changeStatusLabel(c, today)}
          </span>
        </div>
        <p>
          {c.agreement ? (
            <>
              <Link
                to="/customers/agreements/$agreementId"
                params={{ agreementId: c.agreement.id }}
                className="font-semibold"
              >
                Agreement {c.agreement.number} · {c.agreement.customer_name}
              </Link>{" "}
              · {c.lines.length} {c.lines.length === 1 ? "price" : "prices"}
            </>
          ) : c.product_id ? (
            <>
              <Link
                to="/products/p/$productId"
                params={{ productId: c.product_id }}
                className="font-semibold"
              >
                {c.product_label}
              </Link>{" "}
              · {c.stock_code}
            </>
          ) : (
            <span className="font-semibold text-ink">
              {c.product_count} {c.product_count === 1 ? "product" : "products"} · imported
            </span>
          )}{" "}
          · Effective {formatDate(c.effective_from)} ·{" "}
          {c.agreement ? `Sold at ${c.branch?.name ?? "its site"}` : scopeLabel(c.branch)}
        </p>
      </header>

      <div className="flex flex-wrap items-start gap-5">
        <div className="flex min-w-0 flex-[999_1_36rem] flex-col gap-5">
          {editing ? (
            <EditRequest change={c} onDone={() => setEditing(false)} />
          ) : (
            <section aria-label="Prices" className="glass flex flex-col gap-4 px-5 py-5 sm:px-7">
              {showCost && c.cost && <CostStrip cost={c.cost} baseUnit="base unit" />}
              <LinesTable change={c} showCost={showCost} />
              <p className="text-xs text-ink-subtle">
                {showCost ? "Margin now = today's price against today's average cost. " : ""}
                All amounts in KES, excluding VAT. Current prices are those in force on{" "}
                {formatDate(c.as_of)}.
              </p>
              <div>
                <p className="text-sm font-semibold text-ink-subtle">Reason</p>
                <p className="whitespace-pre-line text-ink">{c.reason}</p>
              </div>
              <MakerActions change={c} onEdit={() => setEditing(true)} />
            </section>
          )}
          <WhoIsAffected change={c} />
        </div>
        <aside className="flex min-w-0 flex-[1_1_20rem] flex-col gap-5">
          <Approval change={c} />
          <PriceHistory change={c} />
        </aside>
      </div>
    </div>
  );
}

function EditRequest({ change: c, onDone }: { change: PriceChange; onDone: () => void }) {
  const prices = useSkuPrices(c.sku_id, c.branch?.branch_id ?? null);
  const update = useUpdatePriceChange(c.id);
  const today = prices.data?.as_of ?? c.as_of;
  const [form, setForm] = useState<PriceChangeForm>(() => formFromChange(c));
  const [errors, setErrors] = useState<FormErrors>({});

  if (prices.isPending) return <Loading />;
  if (prices.error) return <ErrorNotice error={prices.error} />;
  const rows = priceRows(prices.data);
  // A line whose unit no longer sells still shows, so it can be cleared.
  for (const l of c.lines)
    if (!rows.some((r) => r.key === rowKey(l.level, l.unit_code)))
      rows.push({
        key: rowKey(l.level, l.unit_code),
        level: l.level,
        unit_code: l.unit_code,
        unit_name: l.unit_code,
        base_quantity: l.base_quantity,
        current: l.current_price ?? null,
        source: l.current_source ?? null,
      });

  const save = () => {
    const found = validate(form, rows, today);
    setErrors(found);
    if (Object.keys(found).length) return;
    const { lines, keys } = toLines(form, rows);
    update.mutate(
      {
        expected_version: c.version,
        effective_from: form.effective_from,
        reason: form.reason.trim(),
        lines,
      },
      {
        onSuccess: onDone,
        onError: (err) => {
          if (err.code === "VALIDATION_FAILED") setErrors(apiErrors(err.fields, keys));
        },
      },
    );
  };

  return (
    <section aria-label="Edit prices" className="glass flex flex-col gap-5 px-5 py-5 sm:px-7">
      <h2 className="text-xl font-bold">Edit draft</h2>
      <PriceEditor
        rows={rows}
        form={form}
        setForm={setForm}
        errors={errors}
        settings={prices.data.settings ?? null}
        averageCost={prices.data.cost?.average_cost ?? null}
        showCost={prices.data.cost != null}
        today={today}
        seller={c.seller}
        where={c.branch?.name ?? null}
      />
      <ErrorNotice
        error={update.error?.code === "VALIDATION_FAILED" ? null : update.error}
        friendly={PRICING_ERROR}
      />
      <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
        <button type="button" className="btn btn-outline" onClick={onDone}>
          Cancel
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={update.isPending}
          onClick={save}
        >
          {update.isPending && <Spinner className="size-5" />}
          Save changes
        </button>
      </div>
    </section>
  );
}

/** Finance's own steps: edit, submit or withdraw (pricing.manage). */
function MakerActions({ change: c, onEdit }: { change: PriceChange; onEdit: () => void }) {
  const access = usePricingAccess();
  const step = useStepPriceChange();
  const submitKey = useIdempotencyKey();
  const withdrawKey = useIdempotencyKey();
  if (!access.manage || (c.status !== "draft" && c.status !== "submitted")) return null;

  const run = (s: "submit" | "withdraw") => {
    const k = s === "submit" ? submitKey : withdrawKey;
    step.mutate(
      { id: c.id, step: s, expected_version: c.version, key: k.key() },
      {
        onSuccess: () => k.renew(),
        onError: (err) => err.status >= 400 && err.status < 500 && k.renew(),
      },
    );
  };
  const busy = (s: ProposalStep) => step.isPending && step.variables?.step === s;

  return (
    <div className="flex flex-col gap-3 border-t border-line pt-4">
      <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap sm:justify-end">
        <button
          type="button"
          className="btn btn-danger-outline"
          disabled={step.isPending}
          onClick={() => run("withdraw")}
        >
          {busy("withdraw") ? (
            <Spinner className="size-5" />
          ) : (
            <XCircle aria-hidden className="size-5" />
          )}
          Withdraw
        </button>
        {c.status === "draft" && (
          <>
            {/* An imported request's prices change by importing a corrected file. */}
            {c.sku_id && (
              <button type="button" className="btn btn-outline" onClick={onEdit}>
                <Pencil aria-hidden className="size-5" /> Edit draft
              </button>
            )}
            <button
              type="button"
              className="btn btn-primary"
              disabled={step.isPending}
              onClick={() => run("submit")}
            >
              {busy("submit") ? (
                <Spinner className="size-5" />
              ) : (
                <Send aria-hidden className="size-5" />
              )}
              Submit for approval
            </button>
          </>
        )}
      </div>
      <ErrorNotice error={step.error} friendly={PRICING_ERROR} />
    </div>
  );
}

function WhoIsAffected({ change: c }: { change: PriceChange }) {
  const moves =
    c.status === "approved"
      ? `Moves to the new prices on ${formatDate(c.effective_from)}`
      : c.status === "submitted" || c.status === "draft"
        ? `Moves to the new prices on ${formatDate(c.effective_from)}, once approved`
        : "No change";
  const rows: Array<[string, string, ReactNode]> = [
    ...(c.branch
      ? ([
          [c.branch.name, "Its own branch price, else the organization price", moves],
          ["Other branches and the main warehouse", "Unchanged", "No change"],
        ] as Array<[string, string, ReactNode]>)
      : ([
          [
            "Main warehouse and branches on the organization list",
            "Organization price list",
            moves,
          ],
          [
            "Branches with their own price",
            "Their branch price",
            "No change: a branch price stays until it is changed",
          ],
        ] as Array<[string, string, ReactNode]>)),
    [
      "Customer price agreements",
      "—",
      <span key="a" className="text-ink-subtle">
        Arrives with Customers / Sales
      </span>,
    ],
    [
      "Open quotations",
      "—",
      <span key="q" className="text-ink-subtle">
        Arrives with Customers / Sales
      </span>,
    ],
  ];
  return (
    <section
      aria-labelledby="affected-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-7"
    >
      <h2 id="affected-heading" className="text-lg font-bold">
        Who is affected
      </h2>
      <ul className="flex flex-col divide-y divide-line">
        {rows.map(([who, terms, what]) => (
          <li
            key={who}
            className="grid gap-1 py-2.5 sm:grid-cols-[minmax(10rem,1.2fr)_1fr_1.4fr] sm:gap-3"
          >
            <span className="font-semibold text-ink">{who}</span>
            <span className="text-sm">
              <span className="text-ink-subtle sm:hidden">Current terms: </span>
              {terms}
            </span>
            <span className="text-sm">{what}</span>
          </li>
        ))}
      </ul>
      <p className="text-xs text-ink-subtle">
        Customer agreements and quotations will be listed here when the Customers and Sales modules
        arrive.
      </p>
    </section>
  );
}

// ---------------------------------------------------------------- approval

function Dot({ tone }: { tone: "done" | "wait" | "no" | "idle" }) {
  return (
    <span
      aria-hidden
      className={clsx(
        "mt-1 size-3.5 shrink-0 rounded-full",
        tone === "done" && "bg-success",
        tone === "wait" && "bg-warning",
        tone === "no" && "bg-danger",
        tone === "idle" && "border-2 border-line bg-white",
      )}
    />
  );
}

/**
 * A request's approval timeline, the approver's decision (four eyes, override below the
 * minimum) and the maker's submit and withdraw: for screens that show a request inside
 * another document, such as a customer price agreement (S5b).
 */
export function PriceChangeDecisionPanel({
  change,
  selfReason,
}: {
  change: PriceChange;
  /** What the requester reads under the disabled Approve, in place of the products wording. */
  selfReason?: string;
}) {
  return (
    <>
      <Approval change={change} selfReason={selfReason} />
      <section aria-label="Request actions" className="glass px-5 py-1 empty:hidden sm:px-6">
        <MakerActions change={change} onEdit={() => undefined} />
      </section>
    </>
  );
}

function Approval({ change: c, selfReason }: { change: PriceChange; selfReason?: string }) {
  const me = useCurrentMe();
  const access = usePricingAccess();
  const name = (id: string | null | undefined, n: string | null | undefined) =>
    id === me.user_id ? "you" : (n ?? "someone");
  const decided = c.decided_at
    ? `${formatDateTime(c.decided_at)} · ${name(c.decided_by, c.decided_by_name)}`
    : "";
  const step2: [string, string, "done" | "wait" | "no" | "idle"] =
    c.status === "approved"
      ? ["Approved", decided, "done"]
      : c.status === "rejected"
        ? ["Rejected", `${decided} · requester notified`, "no"]
        : c.status === "withdrawn"
          ? ["Withdrawn", decided, "no"]
          : c.status === "submitted"
            ? [
                "Awaiting approval",
                `Pending · submitted ${c.submitted_at ? formatDateTime(c.submitted_at) : ""}`,
                "wait",
              ]
            : ["Approval", "Not submitted yet", "idle"];
  return (
    <section
      aria-labelledby="approval-heading"
      className="glass flex flex-col gap-4 px-5 py-5 sm:px-6"
    >
      <h2 id="approval-heading" className="text-lg font-bold">
        Approval
      </h2>
      <ol aria-label="Approval timeline" className="flex flex-col gap-3">
        <li className="flex gap-3">
          <Dot tone="done" />
          <div>
            <p className="font-semibold text-ink">
              Requested by {name(c.created_by, c.created_by_name)}
            </p>
            <p className="text-sm">{formatDateTime(c.created_at)}</p>
          </div>
        </li>
        {c.submitted_at && (
          <li className="flex gap-3">
            <Dot tone="done" />
            <div>
              <p className="font-semibold text-ink">
                Submitted by {name(c.submitted_by, c.submitted_by_name)}
              </p>
              <p className="text-sm">{formatDateTime(c.submitted_at)}</p>
            </div>
          </li>
        )}
        <li className="flex gap-3">
          <Dot tone={step2[2]} />
          <div>
            <p className="font-semibold text-ink">{step2[0]}</p>
            <p className="text-sm">{step2[1]}</p>
            {c.decision_comment && (
              <p className="mt-1 rounded-control bg-white/70 px-3 py-2 text-sm text-ink">
                “{c.decision_comment}”
              </p>
            )}
            {c.below_minimum_overridden && (
              <p className="mt-1 text-xs font-semibold text-warning">
                Approved below the minimum markup (override)
              </p>
            )}
          </div>
        </li>
        <li className="flex gap-3">
          <Dot tone={c.status === "approved" ? "done" : "idle"} />
          <div>
            <p className="font-semibold text-ink">Goes live {formatDate(c.effective_from)}</p>
            <p className="text-sm">Sales screens show the new price from that date</p>
          </div>
        </li>
      </ol>
      {c.status === "submitted" && access.approve && (
        <Decision change={c} selfReason={selfReason} />
      )}
    </section>
  );
}

function Decision({ change: c, selfReason }: { change: PriceChange; selfReason?: string }) {
  const me = useCurrentMe();
  const step = useStepPriceChange();
  const approveKey = useIdempotencyKey();
  const rejectKey = useIdempotencyKey();
  const [comment, setComment] = useState("");
  const [override, setOverride] = useState(false);
  const [commentError, setCommentError] = useState<string | null>(null);
  const decision = decisionFor(c, me.user_id);
  const needs = c.needs_override === true;
  const belowLines = c.lines.filter((l) => l.new.below_minimum !== false);

  const run = (s: "approve" | "reject") => {
    const text = comment.trim();
    if ((s === "reject" || (s === "approve" && override)) && !text) {
      setCommentError(
        s === "reject" ? "Say why you reject it." : "Say why you approve below the minimum.",
      );
      return;
    }
    setCommentError(null);
    const k = s === "approve" ? approveKey : rejectKey;
    step.mutate(
      {
        id: c.id,
        step: s,
        expected_version: c.version,
        comment: text,
        override_below_minimum: s === "approve" && override,
        key: k.key(),
      },
      {
        onSuccess: () => k.renew(),
        onError: (err) => err.status >= 400 && err.status < 500 && k.renew(),
      },
    );
  };
  const blocked = !decision.allowed;

  return (
    <div className="flex flex-col gap-3 border-t border-line pt-4">
      {c.needs_override == null && (
        <p role="note" className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          Pricing settings aren&apos;t approved, so this can&apos;t be approved yet.
        </p>
      )}
      {needs && (
        <div className="flex flex-col gap-1 rounded-control bg-warning-50 px-3 py-3 text-sm text-warning">
          <p className="flex items-start gap-2 font-semibold">
            <AlertTriangle aria-hidden className="mt-0.5 size-4 shrink-0" />
            {belowLines.length === 1 ? "A price is" : `${belowLines.length} prices are`} under the
            branch minimum{" "}
            {c.settings ? `(${c.settings.min_markup_branch_selling}% on the branch cost)` : ""}
            {belowLines.some((l) => l.new.below_minimum == null) ? ", or can't be checked" : ""}.
          </p>
          <ul className="ml-6 list-disc">
            {belowLines.map((l) => (
              <li key={l.line_no}>
                {levelUnit(l.level, l.unit_code)}: {formatMoney(l.price)}
                {l.new.minimum_price
                  ? ` (minimum ${formatMoney(l.new.minimum_price)})`
                  : " (no cost yet)"}
              </li>
            ))}
          </ul>
          <CheckboxField
            label="Approve below the minimum markup"
            checked={override}
            onChange={setOverride}
          />
        </div>
      )}
      <Field
        label={override ? "Approver comment (required)" : "Approver comment"}
        error={commentError ?? undefined}
        hint="Required to reject, and to approve below the minimum."
      >
        {(p) => (
          <textarea
            {...p}
            maxLength={1000}
            disabled={blocked}
            className={`${inputClass} min-h-20 py-2`}
            value={comment}
            onChange={(e) => setComment(e.target.value)}
          />
        )}
      </Field>
      <div className="flex flex-col gap-2">
        <button
          type="button"
          className="btn btn-primary w-full"
          disabled={blocked || step.isPending || (needs && !override)}
          aria-describedby={
            blocked ? "decide-why" : needs && !override ? "override-why" : undefined
          }
          onClick={() => run("approve")}
        >
          {step.isPending && step.variables?.step === "approve" ? (
            <Spinner className="size-5" />
          ) : (
            <CheckCircle2 aria-hidden className="size-5" />
          )}
          Approve price change
        </button>
        <button
          type="button"
          className="btn btn-danger-outline w-full"
          disabled={blocked || step.isPending}
          aria-describedby={blocked ? "decide-why" : undefined}
          onClick={() => run("reject")}
        >
          {step.isPending && step.variables?.step === "reject" ? (
            <Spinner className="size-5" />
          ) : (
            <Undo2 aria-hidden className="size-5" />
          )}
          Reject
        </button>
      </div>
      {blocked && (
        <p id="decide-why" className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          {selfReason && isMaker(c, me.user_id) ? selfReason : decision.reason}
        </p>
      )}
      {!blocked && needs && !override && (
        <p id="override-why" className="text-xs text-ink-subtle">
          Tick the override and say why to approve a price under the minimum.
        </p>
      )}
      <ErrorNotice error={step.error} friendly={PRICING_ERROR} />
    </div>
  );
}

// ---------------------------------------------------------------- history

function PriceHistory({ change: c }: { change: PriceChange }) {
  const options = c.lines.map((l) => ({
    value: rowKey(l.level, l.unit_code),
    label: levelUnit(l.level, l.unit_code),
  }));
  const [chosen, setChosen] = useState(options[0]?.value ?? "");
  const line = c.lines.find((l) => rowKey(l.level, l.unit_code) === chosen) ?? c.lines[0];
  const history = useSkuPriceHistory(c.sku_id, {
    branch_id: c.branch?.branch_id,
    level: line?.level,
    unit_code: line?.unit_code,
    limit: 10,
  });
  // One product's history; an imported request spans many products.
  if (!line || !c.sku_id) return null;
  const pending = c.status === "draft" || c.status === "submitted";
  const items = (history.data?.items ?? []).filter((h) => h.price_change_id !== c.id || !pending);
  return (
    <section
      aria-labelledby="history-heading"
      className="glass flex flex-col gap-3 px-5 py-5 sm:px-6"
    >
      <h2 id="history-heading" className="text-lg font-bold">
        Price history · {LEVEL_LABEL[line.level].toLowerCase()}
      </h2>
      {options.length > 1 && (
        <SelectField label="Price" value={chosen} options={options} onChange={setChosen} />
      )}
      <ul aria-label="Price history" className="flex flex-col divide-y divide-line">
        {pending && (
          <li className="flex items-center justify-between gap-3 py-2">
            <span>
              {formatDate(c.effective_from)}{" "}
              <span className="text-ink-subtle">
                ({c.status === "draft" ? "draft" : "pending"})
              </span>
            </span>
            <span className="font-bold text-ink tabular-nums">{formatMoney(line.price)}</span>
          </li>
        )}
        {history.isPending ? (
          <li>
            <Loading />
          </li>
        ) : history.error ? (
          <li className="py-2">
            <ErrorNotice error={history.error} />
          </li>
        ) : items.length === 0 ? (
          <li className="py-2 text-sm">No earlier price for this level and unit.</li>
        ) : (
          items.map((h) => (
            <li key={h.id} className="flex items-center justify-between gap-3 py-2">
              <span>
                {formatDate(h.effective_from)}{" "}
                <Link
                  to="/products/price-changes/$priceChangeId"
                  params={{ priceChangeId: h.price_change_id }}
                  className="text-xs"
                >
                  {priceChangeNumber(h.price_change_number)}
                </Link>
              </span>
              <span className="text-ink tabular-nums">{formatMoney(h.price)}</span>
            </li>
          ))
        )}
      </ul>
    </section>
  );
}
