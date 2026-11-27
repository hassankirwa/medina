//! One catalogue record (F2.4–F2.6): its fields, review actions (submit,
//! approve, reject with a comment, deactivate), duplicate flags, packaging and
//! history. Approve is disabled, with the reason, on the user's own work.

import { Link } from "@tanstack/react-router";
import { CheckCircle2, Copy, Pencil, Plus, Send, Undo2, XCircle } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import {
  useAllRecords,
  useDuplicateFlags,
  useRecord,
  useResolveFlag,
  useReviewStep,
  type CatalogueRecord,
  type Collection,
  type DuplicateFlag,
  type ReviewStep,
} from "./api";
import { History } from "./History";
import {
  approvalFor,
  collectionInfo,
  collectionOf,
  formatDateTime,
  formatStrength,
  humanize,
  recordTitle,
  unitFactor,
} from "./labels";
import { Facts, Loading, NoAccess, ProductsShell, StatusBadge } from "./ProductsShell";
import { useCatalogueAccess } from "./access";

export function RecordPage({ collection, recordId }: { collection: Collection; recordId: string }) {
  const access = useCatalogueAccess();
  const record = useRecord(collection, recordId);
  const info = collectionInfo(collection)!;
  const crumbs = [
    { label: "Catalogue", to: "/products/catalogue" },
    { label: record.data ? recordTitle(record.data) : info.singular },
  ];
  if (!access.steward) {
    return (
      <ProductsShell tab="catalogue" crumbs={crumbs}>
        <NoAccess what="catalogue management" />
      </ProductsShell>
    );
  }
  return (
    <ProductsShell tab="catalogue" crumbs={crumbs}>
      {record.isPending ? (
        <Loading />
      ) : record.error ? (
        <ErrorNotice error={record.error} className="mx-auto max-w-xl" />
      ) : (
        <RecordView collection={collection} record={record.data} />
      )}
    </ProductsShell>
  );
}

function RecordView({ collection, record }: { collection: Collection; record: CatalogueRecord }) {
  const access = useCatalogueAccess();
  const info = collectionInfo(collection)!;
  return (
    <div className="mx-auto max-w-5xl space-y-6">
      <section className="glass px-5 py-6 sm:px-8">
        <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div className="min-w-0">
            <p className="text-sm font-bold tracking-wide text-brand-600 uppercase">
              {info.singular}
            </p>
            <h1 className="mt-1 text-2xl font-extrabold tracking-tight break-words sm:text-3xl">
              {recordTitle(record)}
            </h1>
            <p className="mt-1 text-sm">Version {record.version}</p>
          </div>
          <StatusBadge status={record.status} />
        </div>
        <div className="mt-6">
          <RecordFacts record={record} />
        </div>
        {record.entity === "product" && record.status === "approved" && (
          <Link
            to="/products/p/$productId"
            params={{ productId: record.id }}
            className="link mt-4 inline-block"
          >
            Open the product page →
          </Link>
        )}
      </section>

      <ReviewPanel collection={collection} record={record} />

      <Timeline record={record} />

      {(access.draft || access.approve) && (
        <DuplicateFlags collection={collection} record={record} />
      )}

      <Children record={record} />

      {access.audit && <History objectId={record.id} />}
    </div>
  );
}

/** A referenced record's name, loaded on demand, linking to it. */
function Ref({ collection, id }: { collection: Collection; id: string | null | undefined }) {
  const r = useRecord(collection, id);
  if (!id) return <>—</>;
  return (
    <Link
      to="/products/catalogue/$collection/$recordId"
      params={{ collection, recordId: id }}
      className="link"
    >
      {r.data ? recordTitle(r.data) : "…"}
    </Link>
  );
}

function RecordFacts({ record: r }: { record: CatalogueRecord }) {
  const rows: Array<[string, ReactNode]> = [];
  switch (r.entity) {
    case "ingredient":
      rows.push(["Name", r.name]);
      break;
    case "manufacturer":
      rows.push(["Name", r.name], ["Country", r.country_code]);
      break;
    case "brand":
      rows.push(
        ["Name", r.name],
        ["Manufacturer", <Ref key="m" collection="manufacturers" id={r.manufacturer_id} />],
      );
      break;
    case "formulation":
      rows.push(
        [
          "Ingredients",
          <ul key="i">
            {r.ingredients.map((i) => (
              <li key={i.ingredient_id}>
                <span className="font-semibold">{i.ingredient_name}</span>{" "}
                {formatStrength(i.strength)}
              </li>
            ))}
          </ul>,
        ],
        ["Dosage form", humanize(r.dosage_form)],
        ["Route", humanize(r.route)],
        ["Release", humanize(r.release_type)],
      );
      break;
    case "product":
      rows.push(
        ["Kind", humanize(r.kind)],
        ...(r.kind === "medicine"
          ? ([
              ["Formulation", <Ref key="f" collection="formulations" id={r.formulation_id} />],
              ["ATC code", r.atc_code],
            ] as Array<[string, ReactNode]>)
          : []),
        ["Name", r.name],
        ["Brand", <Ref key="b" collection="brands" id={r.brand_id} />],
        ["Manufacturer", <Ref key="m" collection="manufacturers" id={r.manufacturer_id} />],
        ["Manufacturer verified", r.manufacturer_verified ? "Yes" : "No"],
        ["Source wording", r.original_label],
      );
      if (r.device_attributes) {
        const d = r.device_attributes;
        rows.push(
          ["Size", d.size],
          ["Capacity", d.capacity ? `${d.capacity.amount} ${d.capacity.unit}` : null],
          ["Gauge", d.gauge != null ? `${d.gauge} G` : null],
          ["Sterile", d.sterile == null ? null : d.sterile ? "Yes" : "No"],
          ["Needle included", d.needle_included == null ? null : d.needle_included ? "Yes" : "No"],
        );
      }
      break;
    case "sku":
      rows.push(
        ["Product", <Ref key="p" collection="products" id={r.product_id} />],
        ["Stock code", r.stock_code],
        ["Base unit", r.base_unit],
        ["Presentation", r.presentation],
        ["Contents", r.contents ? `${r.contents.amount} ${r.contents.unit}` : null],
      );
      break;
    case "sku_uom":
      rows.push(
        ["SKU", <Ref key="s" collection="skus" id={r.sku_id} />],
        ["Unit", r.unit_code],
        ["Factor", `${unitFactor(r)} base units (conversion v${r.conversion_version})`],
        ["Order multiple", String(r.order_multiple)],
        [
          "Use",
          [r.can_sell && "Sell", r.can_purchase && "Buy"].filter(Boolean).join(", ") || "None",
        ],
      );
      break;
    case "barcode":
      rows.push(
        ["SKU", <Ref key="s" collection="skus" id={r.sku_id} />],
        [
          "Barcode",
          <span key="c" className="font-mono">
            {r.barcode}
          </span>,
        ],
        ["Symbology", r.symbology.toUpperCase()],
        ["On unit", r.unit_code],
        [
          "Lookup key",
          <span key="k" className="font-mono">
            {r.lookup_key}
          </span>,
        ],
      );
      break;
    case "alias":
      rows.push(
        ["Alias", r.alias],
        [
          `Of ${r.owner_type === "sku" ? "SKU" : r.owner_type}`,
          <Ref
            key="o"
            collection={collectionOf(r.owner_type === "sku" ? "sku" : r.owner_type)}
            id={r.owner_id}
          />,
        ],
        ["Source", humanize(r.source)],
      );
      break;
  }
  return <Facts rows={rows} />;
}

const STEP_LABEL: Record<ReviewStep, string> = {
  submit: "Submit for review",
  approve: "Approve",
  reject: "Reject",
  deactivate: "Deactivate",
};

function ReviewPanel({ collection, record }: { collection: Collection; record: CatalogueRecord }) {
  const me = useCurrentMe();
  const access = useCatalogueAccess();
  const review = useReviewStep(collection, record.id);
  const idem = useIdempotencyKey();
  const [asking, setAsking] = useState<ReviewStep | null>(null);
  const approval = approvalFor(record, me.user_id);

  const run = (step: ReviewStep, comment?: string) =>
    review.mutate(
      { step, comment, key: idem.key() },
      {
        onSuccess: () => {
          idem.renew();
          setAsking(null);
        },
        onError: (err) => err.status >= 400 && err.status < 500 && idem.renew(),
      },
    );

  const actions: ReactNode[] = [];
  if (record.status === "draft" && access.draft) {
    actions.push(
      <Link
        key="edit"
        to="/products/catalogue/$collection/$recordId/edit"
        params={{ collection, recordId: record.id }}
        className="btn btn-outline"
      >
        <Pencil aria-hidden className="size-5" /> Edit draft
      </Link>,
      <button
        key="submit"
        type="button"
        className="btn btn-primary"
        disabled={review.isPending}
        onClick={() => run("submit")}
      >
        {review.isPending && review.variables?.step === "submit" ? (
          <Spinner className="size-5" />
        ) : (
          <Send aria-hidden className="size-5" />
        )}
        {STEP_LABEL.submit}
      </button>,
    );
  }
  if (record.status === "in_review" && access.approve) {
    actions.push(
      <button
        key="reject"
        type="button"
        className="btn btn-danger-outline"
        disabled={review.isPending}
        onClick={() => setAsking("reject")}
      >
        <Undo2 aria-hidden className="size-5" /> Reject
      </button>,
      <button
        key="approve"
        type="button"
        className="btn btn-primary"
        disabled={review.isPending || !approval.allowed}
        aria-describedby={!approval.allowed ? "approve-why" : undefined}
        onClick={() => run("approve")}
      >
        {review.isPending && review.variables?.step === "approve" ? (
          <Spinner className="size-5" />
        ) : (
          <CheckCircle2 aria-hidden className="size-5" />
        )}
        Approve
      </button>,
    );
  }
  if (record.status === "approved" && access.approve) {
    actions.push(
      <button
        key="deactivate"
        type="button"
        className="btn btn-danger-outline"
        disabled={review.isPending}
        onClick={() => setAsking("deactivate")}
      >
        <XCircle aria-hidden className="size-5" /> Deactivate
      </button>,
    );
  }

  const message =
    record.status === "draft"
      ? "Draft: edit it until it's complete, then submit it for review."
      : record.status === "in_review"
        ? "Waiting for another steward to approve or reject it."
        : record.status === "approved"
          ? "Approved: in use across the catalogue."
          : "Inactive: kept for history, not offered for new use.";

  return (
    <section aria-label="Review" className="glass px-5 py-5 sm:px-8">
      <div className="flex flex-col gap-4 lg:flex-row lg:items-center lg:justify-between">
        <p className="font-semibold text-ink">{message}</p>
        {actions.length > 0 && (
          <div className="flex flex-col gap-2 sm:flex-row sm:flex-wrap">{actions}</div>
        )}
      </div>
      {record.status === "in_review" && access.approve && !approval.allowed && (
        <p
          id="approve-why"
          className="mt-3 rounded-control bg-warning-50 px-4 py-2 text-sm text-warning"
        >
          {approval.reason}
        </p>
      )}
      {review.error && !asking && <ErrorNotice error={review.error} className="mt-4" />}
      <CommentDialog
        step={asking}
        onClose={() => {
          setAsking(null);
          review.reset();
        }}
        onConfirm={(comment) => asking && run(asking, comment)}
        pending={review.isPending}
        error={asking ? review.error : null}
      />
    </section>
  );
}

function CommentDialog({
  step,
  onClose,
  onConfirm,
  pending,
  error,
}: {
  step: ReviewStep | null;
  onClose: () => void;
  onConfirm: (comment: string) => void;
  pending: boolean;
  error: unknown;
}) {
  const [comment, setComment] = useState("");
  const required = step === "reject";
  return (
    <Dialog
      open={step != null}
      onOpenChange={(o) => !o && onClose()}
      title={step === "reject" ? "Reject this record" : "Deactivate this record"}
      description={
        step === "reject"
          ? "It goes back to the drafter as a draft. Say what needs fixing."
          : "It stays in history but can't be used for new stock, orders or packaging."
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (!required || comment.trim()) onConfirm(comment.trim());
        }}
      >
        <Field label={required ? "Comment (required)" : "Reason (optional)"}>
          {(p) => (
            <textarea
              {...p}
              className={`${inputClass} min-h-28 py-2`}
              value={comment}
              onChange={(e) => setComment(e.target.value)}
              required={required}
            />
          )}
        </Field>
        {error ? <ErrorNotice error={error} className="mt-4" /> : null}
        <div className="mt-6 flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            disabled={pending || (required && !comment.trim())}
          >
            {pending && <Spinner className="size-5" />}
            {step === "reject" ? "Reject" : "Deactivate"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

/** Who did what, from the record itself (everyone with access sees this). */
function Timeline({ record: r }: { record: CatalogueRecord }) {
  const me = useCurrentMe();
  const who = (id: string | null | undefined) => (id === me.user_id ? "you" : "another steward");
  const steps: Array<[string, string, string]> = [["Drafted", r.created_at, who(r.created_by)]];
  if (r.updated_at !== r.created_at && r.updated_by)
    steps.push(["Last changed", r.updated_at, who(r.updated_by)]);
  if (r.submitted_at) steps.push(["Submitted", r.submitted_at, who(r.submitted_by)]);
  if (r.approved_at) steps.push(["Approved", r.approved_at, who(r.approved_by)]);
  return (
    <section aria-label="Review timeline" className="glass px-5 py-5 sm:px-8">
      <ol className="flex flex-col gap-3 sm:flex-row sm:flex-wrap sm:gap-8">
        {steps.map(([label, at, by]) => (
          <li key={label}>
            <p className="text-sm font-semibold text-ink-subtle">{label}</p>
            <p className="text-ink">
              {formatDateTime(at)} · <span className="font-semibold">{by}</span>
            </p>
          </li>
        ))}
      </ol>
    </section>
  );
}

function DuplicateFlags({
  collection,
  record,
}: {
  collection: Collection;
  record: CatalogueRecord;
}) {
  const flags = useDuplicateFlags(collection, record.id, true);
  if (flags.isPending || flags.error || flags.data.length === 0) {
    return flags.error ? <ErrorNotice error={flags.error} /> : null;
  }
  return (
    <section aria-labelledby="flags-heading" className="glass px-5 py-5 sm:px-8">
      <h2 id="flags-heading" className="mb-1 flex items-center gap-2 text-xl font-bold">
        <Copy aria-hidden className="size-5" /> Possible duplicates
      </h2>
      <p className="mb-4 text-sm">An open flag blocks approval until a steward answers it.</p>
      <ul className="space-y-4">
        {flags.data.map((f) => (
          <FlagRow key={f.id} flag={f} collection={collection} record={record} />
        ))}
      </ul>
    </section>
  );
}

function FlagRow({
  flag,
  collection,
  record,
}: {
  flag: DuplicateFlag;
  collection: Collection;
  record: CatalogueRecord;
}) {
  const access = useCatalogueAccess();
  const resolve = useResolveFlag();
  const [note, setNote] = useState("");
  const otherId = flag.entity_id === record.id ? flag.candidate_id : flag.entity_id;
  const other = useRecord(collection, otherId);
  return (
    <li className="rounded-control border border-line bg-white/70 p-4">
      <div className="grid gap-4 md:grid-cols-2">
        <div>
          <p className="text-xs font-bold tracking-wide text-ink-subtle uppercase">This record</p>
          <p className="font-semibold text-ink">{recordTitle(record)}</p>
          <StatusBadge status={record.status} />
        </div>
        <div>
          <p className="text-xs font-bold tracking-wide text-ink-subtle uppercase">
            Possible duplicate
          </p>
          {other.data ? (
            <>
              <Link
                to="/products/catalogue/$collection/$recordId"
                params={{ collection, recordId: otherId }}
                className="link"
              >
                {recordTitle(other.data)}
              </Link>
              <div>
                <StatusBadge status={other.data.status} />
              </div>
            </>
          ) : (
            <p>{other.isPending ? "…" : "Not visible to you"}</p>
          )}
        </div>
      </div>
      <p className="mt-3 text-sm">
        Reason: {humanize(flag.reason)} · flagged {formatDateTime(flag.created_at)}
      </p>
      {flag.resolution === "open" ? (
        access.approve ? (
          <div className="mt-3 space-y-3">
            <Field label="Note (optional)">
              {(p) => (
                <input
                  {...p}
                  className={inputClass}
                  value={note}
                  onChange={(e) => setNote(e.target.value)}
                />
              )}
            </Field>
            <div className="flex flex-col gap-2 sm:flex-row">
              <button
                type="button"
                className="btn btn-outline"
                disabled={resolve.isPending}
                onClick={() => resolve.mutate({ flag, resolution: "not_duplicate", note })}
              >
                Not a duplicate
              </button>
              <button
                type="button"
                className="btn btn-danger-outline"
                disabled={resolve.isPending}
                onClick={() => resolve.mutate({ flag, resolution: "duplicate", note })}
              >
                Is a duplicate
              </button>
            </div>
            <ErrorNotice error={resolve.error} />
          </div>
        ) : (
          <p className="mt-2 text-sm font-semibold text-warning">
            Open: a steward with approval rights answers it.
          </p>
        )
      ) : (
        <p className="mt-2 text-sm font-semibold text-ink">
          Answered: {humanize(flag.resolution)}
          {flag.resolution_note && ` (“${flag.resolution_note}”)`}
        </p>
      )}
    </li>
  );
}

/** Packaging and other records that hang off this one, with shortcuts to add them. */
function Children({ record }: { record: CatalogueRecord }) {
  if (record.entity === "sku") {
    return (
      <div className="grid gap-6 lg:grid-cols-3">
        <ChildList
          title="Units"
          collection="uoms"
          filter={{ parent_id: record.id }}
          add={{ sku_id: record.id }}
        />
        <ChildList
          title="Barcodes"
          collection="barcodes"
          filter={{ parent_id: record.id }}
          add={{ sku_id: record.id }}
        />
        <ChildList
          title="Aliases"
          collection="aliases"
          filter={{ parent_id: record.id }}
          add={{ owner_type: "sku", owner_id: record.id }}
        />
      </div>
    );
  }
  if (record.entity === "product") {
    return (
      <div className="grid gap-6 lg:grid-cols-2">
        <ChildList
          title="SKUs"
          collection="skus"
          match={(r) => r.entity === "sku" && r.product_id === record.id}
          add={{ product_id: record.id }}
        />
        <ChildList
          title="Aliases"
          collection="aliases"
          filter={{ parent_id: record.id }}
          add={{ owner_type: "product", owner_id: record.id }}
        />
      </div>
    );
  }
  if (record.entity === "ingredient" || record.entity === "brand") {
    return (
      <ChildList
        title="Aliases"
        collection="aliases"
        filter={{ parent_id: record.id }}
        add={{ owner_type: record.entity, owner_id: record.id }}
      />
    );
  }
  return null;
}

function ChildList({
  title,
  collection,
  filter = {},
  match,
  add,
}: {
  title: string;
  collection: Collection;
  filter?: { parent_id?: string };
  match?: (r: CatalogueRecord) => boolean;
  add: Record<string, string>;
}) {
  const access = useCatalogueAccess();
  const list = useAllRecords(collection, filter);
  const items = (list.data ?? []).filter((r) => (match ? match(r) : true));
  return (
    <section className="glass px-5 py-5">
      <div className="mb-3 flex items-center justify-between gap-2">
        <h2 className="text-lg font-bold">{title}</h2>
        {access.draft && (
          <Link
            to="/products/catalogue/$collection/new"
            params={{ collection }}
            search={add}
            className="btn btn-ghost min-h-10 px-3 text-sm"
          >
            <Plus aria-hidden className="size-4" /> Add
          </Link>
        )}
      </div>
      {list.isPending ? (
        <Loading />
      ) : items.length === 0 ? (
        <p className="text-sm text-ink-subtle">None yet.</p>
      ) : (
        <ul className="divide-y divide-line">
          {items.map((r) => (
            <li key={r.id}>
              <Link
                to="/products/catalogue/$collection/$recordId"
                params={{ collection, recordId: r.id }}
                className="flex min-h-11 items-center justify-between gap-2 py-2 hover:text-brand-700"
              >
                <span className="min-w-0 truncate font-semibold text-ink">{recordTitle(r)}</span>
                <StatusBadge status={r.status} />
              </Link>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
