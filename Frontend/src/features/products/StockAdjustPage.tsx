//! Stock adjustment (StockAdjust design, phase 1): what happened, which batch, how
//! many, and a note; posted straight to the ledger with one Idempotency-Key per
//! intent. Cost readers (BD-43) see the movement's value at weighted-average cost;
//! value-based finance approval isn't built yet, and photo evidence arrives with
//! uploads.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { ArrowLeft, Camera, CheckCircle2, Minus, Plus } from "lucide-react";
import { useMemo, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField, TextField } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { useCatalogueAccess } from "./access";
import { formatKes, roundDecimal, timesQuantity } from "./priceMath";
import { useSkuCost } from "./pricingReads";
import {
  useAdjustmentPostings,
  useBranchSkuBalances,
  useLocations,
  usePostAdjustment,
} from "./adjustApi";
import { AdjustError } from "./AdjustError";
import { useAllRecords, useRecord, type Product, type Sku, type SkuUom } from "./api";
import { formatQty } from "./labels";
import { Loading, NoAccess } from "./ProductsShell";
import { InventoryShell } from "../inventory/InventoryShell";
import { AdjustmentRow } from "./RecentAdjustments";
import {
  ADJUST_TYPES,
  adjustType,
  balanceKey,
  blocker,
  branchesWith,
  BUCKET_LABEL,
  canAt,
  draftSign,
  expiryLabel,
  formFieldErrors,
  noteLimit,
  parseQty,
  pickBranch,
  postingRef,
  preview,
  signed,
  toBase,
  toBody,
  type AdjustType,
  type Balance,
  type Draft,
  type EntryUnit,
} from "./stockAdjust";

const NEW_LOT = "new";

export function StockAdjustPage({
  productId,
  branch: wantedBranch,
  sku: wantedSku,
}: {
  productId: string;
  branch?: string;
  sku?: string;
}) {
  const me = useCurrentMe();
  const product = useRecord<Product>("products", productId);
  const allowed = branchesWith(me, "inventory.adjust.post");
  const crumbs = [
    { label: product.data?.display_label ?? "Product", to: `/products/p/${productId}` },
    { label: "Adjust stock" },
  ];

  if (allowed.length === 0) {
    return (
      <InventoryShell tab="adjustments" crumbs={crumbs}>
        <NoAccess what="stock adjustments" />
      </InventoryShell>
    );
  }
  if (product.isPending) {
    return (
      <InventoryShell tab="adjustments" crumbs={crumbs}>
        <Loading />
      </InventoryShell>
    );
  }
  if (product.error) {
    return (
      <InventoryShell tab="adjustments" crumbs={crumbs}>
        <ErrorNotice error={product.error} className="mx-auto max-w-xl" />
      </InventoryShell>
    );
  }
  return (
    <InventoryShell tab="adjustments" crumbs={crumbs}>
      <AdjustForm
        product={product.data}
        branchId={pickBranch(allowed, wantedBranch) ?? ""}
        branches={allowed}
        wantedSku={wantedSku}
      />
    </InventoryShell>
  );
}

function AdjustForm({
  product,
  branchId,
  branches,
  wantedSku,
}: {
  product: Product;
  branchId: string;
  branches: Array<{ id: string; name: string; code: string }>;
  wantedSku?: string;
}) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const skus = useAllRecords<Sku>("skus", { parent_id: product.id, status: "approved" });
  const skuList = skus.data ?? [];
  const sku = skuList.find((s) => s.id === wantedSku) ?? skuList[0] ?? null;
  const uoms = useAllRecords<SkuUom>("uoms", { parent_id: sku?.id, status: "approved" }, !!sku);
  const balances = useBranchSkuBalances(branchId, sku?.id ?? null);
  const branch = branches.find((b) => b.id === branchId);
  const seesBatches = canAt(me, branchId, "inventory.batch.read");

  const [type, setType] = useState<AdjustType>("damaged");
  const [direction, setDirection] = useState<1 | -1>(-1);
  const [pickedKey, setPickedKey] = useState("");
  const [newLot, setNewLot] = useState({ locationId: "", lotNumber: "", expiry: "" });
  const [qtyText, setQtyText] = useState("1");
  const [unitCode, setUnitCode] = useState("");
  const [note, setNote] = useState("");
  const post = usePostAdjustment();
  const idem = useIdempotencyKey();

  const units: EntryUnit[] = useMemo(
    () =>
      sku
        ? [
            { code: sku.base_unit, numerator: 1, denominator: 1 },
            ...(uoms.data ?? [])
              .filter((u) => u.unit_code !== sku.base_unit)
              .map((u) => ({
                code: u.unit_code,
                numerator: u.numerator,
                denominator: u.denominator,
              })),
          ]
        : [],
    [sku, uoms.data],
  );
  const unit = units.find((u) => u.code === unitCode) ?? units[0] ?? null;

  const draft: Draft = {
    type,
    direction,
    skuId: sku?.id ?? "",
    balance:
      pickedKey === NEW_LOT
        ? "new"
        : ((balances.data ?? []).find((b) => balanceKey(b) === pickedKey) ?? null),
    newLot,
    qty: parseQty(qtyText),
    unit: unit ?? { code: "", numerator: 1, denominator: 1 },
    note,
  };
  const sign = draftSign(draft);
  const locations = useLocations(branchId, sign > 0 && pickedKey === NEW_LOT);
  const why = blocker(draft);
  const { before, after } = preview(draft);
  const fields = formFieldErrors(post.error);
  const done = post.isSuccess ? post.data : null;
  const baseQty = draft.qty != null && unit ? toBase(draft.qty, unit) : null;
  const access = useCatalogueAccess();
  const cost = useSkuCost(sku?.id ?? "", access.cost && !!sku);
  const value = movementValue(access.cost, cost, baseQty, sign);

  /** Anything the user changes starts a new intent once a post has finished. */
  function edit(fn: () => void) {
    if (post.isSuccess || post.isError) post.reset();
    fn();
  }

  function goTo(search: { branch?: string; sku?: string }) {
    edit(() => setPickedKey(""));
    void navigate({
      to: "/inventory/p/$productId/adjust",
      params: { productId: product.id },
      search: { branch: branchId, sku: sku?.id, ...search },
      replace: true,
    });
  }

  function submit() {
    if (why || post.isPending || done) return;
    post.mutate(
      { branchId, body: toBody(draft), key: idem.key() },
      {
        onSuccess: () => idem.renew(),
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
        },
      },
    );
  }

  function startAnother() {
    post.reset();
    setQtyText("1");
    setNote("");
    setPickedKey("");
    setNewLot({ locationId: "", lotNumber: "", expiry: "" });
  }

  const options = (balances.data ?? [])
    .filter((b) => b.quantity > 0 || sign > 0)
    // For an expiry write-off, expired batches come first.
    .sort((a, b) => (type === "expired" ? Number(b.expired) - Number(a.expired) : 0));
  const picked = draft.balance && draft.balance !== "new" ? draft.balance : null;
  const batchLabel = (b: Balance) =>
    `${b.batch?.lot_number ?? `Batch ${b.batch_id.slice(-6)}`} · ${b.location_code} · ${BUCKET_LABEL[b.bucket]} · ${formatQty(b.quantity)} ${sku?.base_unit ?? ""}${
      b.batch ? ` · exp ${expiryLabel(b.batch.expires_on, b.batch.expiry_precision)}` : ""
    }${b.expired ? " · expired" : ""}`;

  return (
    <div className="mx-auto max-w-6xl space-y-5">
      <div className="flex flex-wrap items-center gap-3">
        <Link
          to="/products/p/$productId"
          params={{ productId: product.id }}
          className="btn btn-outline min-h-10 px-4 text-sm"
        >
          <ArrowLeft aria-hidden className="size-4" /> Back
        </Link>
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">Stock adjustment</h1>
        <span
          className={clsx(
            "chip px-3 py-0.5 text-sm",
            done ? "bg-success-50 text-success" : "bg-brand-50 text-brand-700",
          )}
        >
          {done ? `${postingRef(done.site_seq)} · Posted` : "New"}
        </span>
      </div>
      <p className="-mt-2 font-semibold text-ink">{product.display_label}</p>

      <div className="flex flex-wrap items-start gap-5">
        <section
          aria-labelledby="what-heading"
          className="glass flex min-w-0 flex-[999_1_36rem] flex-col gap-5 px-5 py-5 sm:px-7"
        >
          <h2 id="what-heading" className="text-xl font-bold">
            What happened?
          </h2>
          <div
            role="radiogroup"
            aria-labelledby="what-heading"
            className="grid grid-cols-1 gap-2.5 min-[420px]:grid-cols-2 lg:grid-cols-3"
          >
            {ADJUST_TYPES.map((t) => (
              <button
                key={t.id}
                type="button"
                role="radio"
                aria-checked={type === t.id}
                onClick={() =>
                  edit(() => {
                    setType(t.id);
                    if (t.sign < 0 && pickedKey === NEW_LOT) setPickedKey("");
                  })
                }
                className={clsx(
                  "rounded-control px-4 py-3 text-left transition",
                  type === t.id
                    ? "border-2 border-brand-600 bg-brand-50 text-brand-700"
                    : "border border-line bg-white text-ink hover:bg-brand-50/60",
                )}
              >
                <span className="block font-bold">{t.label}</span>
                <span className="mt-0.5 block text-xs font-medium opacity-85">{t.hint}</span>
              </button>
            ))}
          </div>

          {type === "count" && (
            <div role="radiogroup" aria-label="Count result" className="flex flex-wrap gap-2">
              {(
                [
                  [-1, "Fewer than the system says"],
                  [1, "More than the system says"],
                ] as const
              ).map(([d, label]) => (
                <button
                  key={d}
                  type="button"
                  role="radio"
                  aria-checked={direction === d}
                  onClick={() =>
                    edit(() => {
                      setDirection(d);
                      if (d < 0 && pickedKey === NEW_LOT) setPickedKey("");
                    })
                  }
                  className={clsx(
                    "chip min-h-10 border",
                    direction === d
                      ? "border-brand-600 bg-brand-50 text-brand-700"
                      : "border-line bg-white text-ink",
                  )}
                >
                  {label}
                </button>
              ))}
            </div>
          )}

          <div className="grid gap-4 md:grid-cols-3">
            {skus.isPending ? (
              <Loading label="Loading packs…" />
            ) : skus.error ? (
              <ErrorNotice error={skus.error} />
            ) : skuList.length === 0 ? (
              <p className="md:col-span-3">
                This product has no approved pack (SKU) yet, so it holds no stock to adjust.
              </p>
            ) : (
              <SelectField
                label="Pack"
                value={sku?.id ?? ""}
                options={skuList.map((s) => ({
                  value: s.id,
                  label: `${s.display_label} · ${s.stock_code}`,
                }))}
                onChange={(v) => goTo({ sku: v })}
              />
            )}
            <SelectField
              label="Branch"
              value={branchId}
              options={branches.map((b) => ({ value: b.id, label: b.name }))}
              onChange={(v) => goTo({ branch: v })}
            />
            {sku && (
              <Field
                label="Batch"
                error={fields.batch}
                hint={
                  balances.isPending
                    ? "Loading batches…"
                    : options.length === 0 && sign < 0
                      ? `No stock of this pack at ${branch?.name ?? "this branch"}.`
                      : seesBatches
                        ? undefined
                        : "Lot numbers and expiry dates need batch access."
                }
              >
                {(p) => (
                  <select
                    {...p}
                    className={inputClass}
                    value={pickedKey}
                    disabled={balances.isPending}
                    onChange={(e) => edit(() => setPickedKey(e.target.value))}
                  >
                    <option value="">Choose…</option>
                    {options.map((b) => (
                      <option key={balanceKey(b)} value={balanceKey(b)}>
                        {batchLabel(b)}
                      </option>
                    ))}
                    {sign > 0 && <option value={NEW_LOT}>A lot not on the system…</option>}
                  </select>
                )}
              </Field>
            )}
          </div>
          {balances.error && <ErrorNotice error={balances.error} />}
          {type === "expired" && picked && !picked.expired && (
            <p className="rounded-control bg-warning-50 px-4 py-2 text-sm text-warning">
              This batch hasn&apos;t expired yet. Check the batch before writing it off as expired.
            </p>
          )}
          {sign > 0 && picked?.expired && picked.bucket === "available" && (
            <p className="rounded-control bg-warning-50 px-4 py-2 text-sm text-warning">
              This batch has expired, so the API won&apos;t add to its available stock.
            </p>
          )}

          {pickedKey === NEW_LOT && (
            <div className="grid gap-4 md:grid-cols-3">
              <SelectField
                label="Location"
                value={newLot.locationId}
                placeholder={locations.isPending ? "Loading…" : "Choose…"}
                error={fields.location}
                options={(locations.data ?? [])
                  .filter((l) => l.active && l.location_type !== "transit")
                  .map((l) => ({ value: l.id, label: `${l.name} (${l.code})` }))}
                onChange={(v) => edit(() => setNewLot((n) => ({ ...n, locationId: v })))}
              />
              <TextField
                label="Lot number"
                value={newLot.lotNumber}
                error={fields.lot}
                onChange={(v) => edit(() => setNewLot((n) => ({ ...n, lotNumber: v })))}
              />
              <TextField
                label="Expiry"
                value={newLot.expiry}
                placeholder="2027-03 or 2027-03-31"
                hint="As printed on the pack."
                error={fields.expiry}
                onChange={(v) => edit(() => setNewLot((n) => ({ ...n, expiry: v })))}
              />
              {locations.error && <ErrorNotice error={locations.error} className="md:col-span-3" />}
            </div>
          )}

          <div className="flex flex-wrap items-end gap-4">
            <Field
              label={`Quantity (${unit?.code ?? "units"})`}
              error={fields.quantity}
              className="shrink-0"
            >
              {(p) => (
                <div className="flex items-stretch overflow-hidden rounded-control border border-line bg-white">
                  <button
                    type="button"
                    aria-label="Decrease"
                    className="grid w-11 place-items-center bg-brand-50 text-ink hover:bg-brand-100"
                    onClick={() =>
                      edit(() => setQtyText(String(Math.max(1, (parseQty(qtyText) ?? 2) - 1))))
                    }
                  >
                    <Minus aria-hidden className="size-4" />
                  </button>
                  <input
                    {...p}
                    inputMode="numeric"
                    className="min-h-11 w-20 text-center text-lg font-extrabold text-ink outline-none"
                    value={qtyText}
                    onChange={(e) => edit(() => setQtyText(e.target.value.replace(/[^\d]/g, "")))}
                  />
                  <button
                    type="button"
                    aria-label="Increase"
                    className="grid w-11 place-items-center bg-brand-50 text-ink hover:bg-brand-100"
                    onClick={() => edit(() => setQtyText(String((parseQty(qtyText) ?? 0) + 1)))}
                  >
                    <Plus aria-hidden className="size-4" />
                  </button>
                </div>
              )}
            </Field>
            {units.length > 1 && (
              <SelectField
                label="Unit"
                className="w-40"
                value={unit?.code ?? ""}
                error={fields.unit}
                options={units.map((u) => ({
                  value: u.code,
                  label:
                    u.numerator === 1 && u.denominator === 1
                      ? u.code
                      : `${u.code} (${u.denominator === 1 ? u.numerator : `${u.numerator}/${u.denominator}`} ${sku?.base_unit})`,
                }))}
                onChange={(v) => edit(() => setUnitCode(v))}
              />
            )}
            <div className="flex min-w-0 flex-[1_1_18rem] flex-wrap gap-2.5">
              <div className="min-w-[10rem] flex-1 rounded-control bg-brand-50/70 px-4 py-2.5">
                <p className="text-xs text-ink-subtle">
                  {pickedKey === NEW_LOT ? "New lot on hand" : "Batch on hand"}
                </p>
                <p className="text-lg font-extrabold text-ink" aria-live="polite">
                  {draft.balance ? (
                    <>
                      {formatQty(before)} →{" "}
                      <span className={clsx(after != null && after < 0 && "text-danger")}>
                        {after == null ? "—" : formatQty(after)}
                      </span>{" "}
                      <span className="text-sm font-semibold text-ink-subtle">
                        {sku?.base_unit}
                      </span>
                    </>
                  ) : (
                    "Choose a batch"
                  )}
                </p>
              </div>
              <div className="min-w-[10rem] flex-1 rounded-control bg-brand-50/70 px-4 py-2.5">
                <p className="text-xs text-ink-subtle">Value at cost</p>
                <p
                  className={clsx(
                    value.amount
                      ? "text-lg font-extrabold"
                      : "text-sm font-semibold text-ink-muted",
                    value.amount && (sign < 0 ? "text-danger" : "text-success"),
                  )}
                  aria-live="polite"
                >
                  {value.text}
                </p>
              </div>
            </div>
          </div>

          <Field
            label="Note"
            error={fields.note}
            hint={`What happened and where it was found. Saved with the adjustment (${noteLimit(type)} characters at most).`}
          >
            {(p) => (
              <textarea
                {...p}
                rows={3}
                maxLength={noteLimit(type)}
                className={clsx(inputClass, "py-2")}
                placeholder="What happened, where it was found"
                value={note}
                onChange={(e) => edit(() => setNote(e.target.value))}
              />
            )}
          </Field>

          <div className="flex flex-wrap items-center gap-3 rounded-control border-[1.5px] border-dashed border-line px-4 py-3">
            <Camera aria-hidden className="size-6 shrink-0 text-brand-600" />
            <div className="min-w-0 flex-1 text-sm">
              <p className="font-bold text-ink">Photo evidence</p>
              <p className="text-xs text-ink-subtle">
                Arrives with uploads. For now, describe the damage or loss in the note.
              </p>
            </div>
            <button type="button" className="btn btn-outline min-h-10 px-4 text-sm" disabled>
              Upload photo
            </button>
          </div>
        </section>

        <aside className="flex min-w-0 flex-[1_1_18rem] flex-col gap-5">
          <section
            aria-labelledby="summary-heading"
            className="glass flex flex-col gap-4 px-5 py-5"
          >
            <h2 id="summary-heading" className="text-xl font-bold">
              Summary
            </h2>
            <dl className="space-y-2 text-sm">
              <Row label="Type">{adjustType(type).label}</Row>
              <Row label="Movement">
                {draft.qty != null && unit ? (
                  <>
                    {signed(sign * draft.qty)} {unit.code}
                    {unit.code !== sku?.base_unit && baseQty != null && (
                      <span className="block text-xs font-normal text-ink-subtle">
                        {signed(sign * baseQty)} {sku?.base_unit}
                      </span>
                    )}
                  </>
                ) : (
                  "—"
                )}
              </Row>
              <Row label="Batch">
                {pickedKey === NEW_LOT
                  ? newLot.lotNumber.trim() || "New lot"
                  : picked
                    ? (picked.batch?.lot_number ?? `Batch ${picked.batch_id.slice(-6)}`)
                    : "—"}
              </Row>
              <Row label="Branch">{branch?.name ?? "—"}</Row>
              <Row label="Value at cost">{value.text}</Row>
            </dl>
            {done ? (
              <div className="flex items-start gap-2 rounded-control bg-success-50 px-4 py-3 text-sm font-semibold text-success">
                <CheckCircle2 aria-hidden className="mt-0.5 size-4 shrink-0" />
                <span>
                  Posted as {postingRef(done.site_seq)} at {branch?.code}. Stock is updated in all
                  screens.
                </span>
              </div>
            ) : (
              <p className="rounded-control bg-brand-50/70 px-4 py-3 text-sm font-semibold text-ink">
                Posts straight away. Value limits with finance approval aren&apos;t built yet.
              </p>
            )}
            {post.error && <AdjustError error={post.error} />}
            {done ? (
              <button type="button" className="btn btn-primary" onClick={startAnother}>
                New adjustment
              </button>
            ) : (
              <>
                <button
                  type="button"
                  className="btn btn-primary"
                  disabled={!!why || post.isPending}
                  aria-describedby={why ? "post-blocker" : undefined}
                  onClick={submit}
                >
                  {post.isPending ? "Posting…" : "Post adjustment"}
                </button>
                {why && (
                  <p id="post-blocker" className="-mt-2 text-xs text-ink-subtle">
                    {why}
                  </p>
                )}
              </>
            )}
            <Link
              to="/products/p/$productId"
              params={{ productId: product.id }}
              className="btn btn-outline"
            >
              {done ? "Back to product" : "Cancel"}
            </Link>
          </section>
          <RecentCard branchId={branchId} branchName={branch?.name ?? ""} />
        </aside>
      </div>
    </div>
  );
}

/** The movement at weighted-average cost: `± base quantity × average cost`, in cents. */
function movementValue(
  canRead: boolean,
  cost: ReturnType<typeof useSkuCost>,
  baseQty: number | null,
  sign: number,
): { text: string; amount: string | null } {
  if (!canRead) return { text: "Shown to finance only", amount: null };
  if (cost.isPending) return { text: "…", amount: null };
  if (cost.error) return { text: "Couldn't load the cost", amount: null };
  if (!cost.data.average_cost) return { text: "No cost yet for this SKU", amount: null };
  if (baseQty == null) return { text: "—", amount: null };
  const amount = roundDecimal(timesQuantity(cost.data.average_cost, baseQty), 2);
  if (amount == null) return { text: "—", amount: null };
  const shown = formatKes(amount);
  return { text: sign < 0 ? `− ${shown}` : `+ ${shown}`, amount };
}

function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex justify-between gap-3">
      <dt className="text-ink-subtle">{label}</dt>
      <dd className="min-w-0 text-right font-bold break-words text-ink">{children}</dd>
    </div>
  );
}

function RecentCard({ branchId, branchName }: { branchId: string; branchName: string }) {
  const me = useCurrentMe();
  const readable = canAt(me, branchId, "inventory.stock.read");
  const postings = useAdjustmentPostings(readable ? branchId : null, 5);
  if (!readable) return null;
  const items = postings.data?.items ?? [];
  return (
    <section aria-labelledby="recent-card-heading" className="glass px-5 py-5">
      <h2 id="recent-card-heading" className="text-xl font-bold">
        Recent adjustments
      </h2>
      {postings.isPending ? (
        <Loading />
      ) : postings.error ? (
        <ErrorNotice error={postings.error} className="mt-3" />
      ) : items.length === 0 ? (
        <p className="mt-2 text-sm">None at {branchName} yet.</p>
      ) : (
        <ul aria-label="Recent adjustments" className="mt-1 divide-y divide-line">
          {items.map((p) => (
            <AdjustmentRow key={p.id} posting={p} expandable={false} />
          ))}
        </ul>
      )}
      <Link
        to="/inventory/adjustments"
        search={{ branch: branchId }}
        className="link mt-2 inline-block text-sm"
      >
        All adjustments
      </Link>
    </section>
  );
}
