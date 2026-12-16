//! Pieces the count screens share: what a line is (place, product, lot, bucket), its count
//! as entered, a line's history, the unit picker and a dialog that asks why.

import clsx from "clsx";
import { useState } from "react";
import type { ApiError } from "../../../api/client";
import { Dialog } from "../../../components/Dialog";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Field, inputClass } from "../../../components/Form";
import { Spinner } from "../../../components/Spinner";
import { useAllRecords, type SkuUom } from "../../products/api";
import { formatDateTime, formatQty } from "../../products/labels";
import { BUCKET_LABEL } from "../../products/stockAdjust";
import { formatDate } from "../../products/stockLabels";
import type { CountLine } from "./api";
import { COUNT_ERROR, signedQty } from "./labels";

/** Place, product, lot and expiry, with chips for what is unusual about the line. */
export function LineInfo({ l }: { l: CountLine }) {
  return (
    <span className="flex min-w-0 flex-col gap-0.5">
      <span className="flex flex-wrap items-center gap-1.5 text-xs font-semibold text-ink-subtle">
        <span>Line {l.line_no}</span>
        <span aria-hidden>·</span>
        <span className="font-mono">{l.location_code}</span>
        {l.bucket !== "available" && (
          <span className="chip bg-warning-50 px-2 py-0 text-xs text-warning">
            {BUCKET_LABEL[l.bucket]}
          </span>
        )}
        {!l.on_sheet && (
          <span className="chip bg-success-50 px-2 py-0 text-xs text-success">Found</span>
        )}
        {l.round > 1 && (
          <span className="chip bg-info-50 px-2 py-0 text-xs text-brand-700">
            Recount {l.round - 1}
          </span>
        )}
      </span>
      <span className="font-semibold break-words text-ink">{l.sku_label}</span>
      <span className="text-xs text-ink-subtle">
        {l.stock_code} · lot{" "}
        <span className="font-mono font-semibold text-ink">{l.lot_number}</span> · exp{" "}
        {formatDate(l.expires_on)}
      </span>
    </span>
  );
}

/** A difference in base units, green over, red short. */
export function Variance({ n, unit }: { n: number | null | undefined; unit?: string }) {
  if (n == null) return <span className="text-ink-subtle">—</span>;
  return (
    <span
      className={clsx(
        "font-bold tabular-nums",
        n > 0 ? "text-success" : n < 0 ? "text-danger" : "text-ink-subtle",
      )}
    >
      {signedQty(n)}
      {unit && n !== 0 ? ` ${unit}` : ""}
    </span>
  );
}

/** Every count saved on the line, oldest first. */
export function LineHistory({ l }: { l: CountLine }) {
  if (l.history.length === 0) return <p className="text-sm text-ink-subtle">No counts yet.</p>;
  return (
    <ol aria-label={`History of line ${l.line_no}`} className="flex flex-col gap-1 text-sm">
      {l.history.map((h, i) => (
        <li key={i} className="flex flex-wrap gap-x-2">
          <span className="font-semibold">Round {h.round}</span>
          <span>
            {h.counted_base === 0
              ? "none found"
              : `${formatQty(h.entered_quantity)} ${h.entered_unit}`}
          </span>
          <span className="text-ink-subtle">
            by {h.counted_by_name}, {formatDateTime(h.counted_at)}
          </span>
          {h.expected_base != null && (
            <span className="text-ink-subtle">(expected {formatQty(h.expected_base)})</span>
          )}
        </li>
      ))}
    </ol>
  );
}

/** The SKU's base unit first, then its approved units, largest first. */
export function UnitSelect({
  skuId,
  baseUnit,
  value,
  onChange,
  label,
  className,
}: {
  skuId: string;
  baseUnit: string;
  value: string;
  onChange: (v: string) => void;
  label: string;
  className?: string;
}) {
  const uoms = useAllRecords<SkuUom>("uoms", { parent_id: skuId, status: "approved" });
  const units = [
    { value: baseUnit, label: baseUnit },
    ...(uoms.data ?? [])
      .filter((u) => u.unit_code !== baseUnit)
      .sort((a, b) => b.numerator / b.denominator - a.numerator / a.denominator)
      .map((u) => ({
        value: u.unit_code,
        label: `${u.unit_code} (${formatQty(u.numerator / u.denominator)} ${baseUnit})`,
      })),
  ];
  return (
    <label className={clsx("flex flex-col gap-1 text-sm font-semibold text-ink", className)}>
      {label}
      <select className={inputClass} value={value} onChange={(e) => onChange(e.target.value)}>
        {units.map((u) => (
          <option key={u.value} value={u.value}>
            {u.label}
          </option>
        ))}
      </select>
    </label>
  );
}

/** Asks why before a step that needs a reason (cancel, lift the freeze). */
export function ReasonDialog({
  open,
  onOpenChange,
  title,
  description,
  label,
  action,
  danger,
  pending,
  error,
  onConfirm,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description: string;
  label: string;
  action: string;
  danger?: boolean;
  pending: boolean;
  error: ApiError | null;
  onConfirm: (reason: string) => void;
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={title} description={description}>
      {/* Mounted only while open, so the reason starts empty each time. */}
      <ReasonForm
        label={label}
        action={action}
        danger={danger}
        pending={pending}
        error={error}
        onBack={() => onOpenChange(false)}
        onConfirm={onConfirm}
      />
    </Dialog>
  );
}

function ReasonForm({
  label,
  action,
  danger,
  pending,
  error,
  onBack,
  onConfirm,
}: {
  label: string;
  action: string;
  danger?: boolean;
  pending: boolean;
  error: ApiError | null;
  onBack: () => void;
  onConfirm: (reason: string) => void;
}) {
  const [reason, setReason] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  return (
    <form
      className="flex flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        if (!reason.trim()) return setProblem("Say why, so others understand later.");
        setProblem(null);
        onConfirm(reason.trim());
      }}
    >
      <Field label={label} error={problem ?? undefined}>
        {(p) => (
          <textarea
            {...p}
            maxLength={500}
            className={`${inputClass} min-h-20 py-2`}
            value={reason}
            onChange={(e) => setReason(e.target.value)}
          />
        )}
      </Field>
      <ErrorNotice error={error} friendly={COUNT_ERROR} />
      <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
        <button type="button" className="btn btn-outline" onClick={onBack}>
          Back
        </button>
        <button
          type="submit"
          className={danger ? "btn btn-danger-outline" : "btn btn-primary"}
          disabled={pending}
        >
          {pending && <Spinner className="size-5" />}
          {action}
        </button>
      </div>
    </form>
  );
}
