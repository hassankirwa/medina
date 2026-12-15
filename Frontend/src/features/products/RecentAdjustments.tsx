//! A branch's recent stock adjustments: the summary card on the adjust screen and
//! the full list at /inventory/adjustments, with reversal where the user may post.

import clsx from "clsx";
import { ChevronDown, Undo2 } from "lucide-react";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { inputClass } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { useRecord, type Sku } from "./api";
import { usePosting, useReversePosting, type PostingSummary } from "./adjustApi";
import { AdjustError } from "./AdjustError";
import { formatDateTime } from "./labels";
import { BUCKET_LABEL, canAt, netQuantity, parseReason, postingRef, signed } from "./stockAdjust";

export function AdjustmentRow({
  posting,
  expandable,
}: {
  posting: PostingSummary;
  expandable: boolean;
}) {
  const me = useCurrentMe();
  const [open, setOpen] = useState(false);
  const detail = usePosting(posting.id);
  const { type, note } = parseReason(posting.reason);
  const lines = detail.data?.lines ?? [];
  const skuIds = [...new Set(lines.map((l) => l.sku_id))];
  const sku = useRecord<Sku>("skus", skuIds.length === 1 ? skuIds[0] : null);
  const net = netQuantity(lines);
  const reversed = !!posting.reversed_by_posting_id;
  const by = posting.posted_by === me.user_id ? "you" : "another user";

  const summary = (
    <>
      <span className="min-w-0">
        <span className="font-bold text-ink">{postingRef(posting.site_seq)}</span>
        {" · "}
        {type?.label ?? "Adjustment"}{" "}
        {detail.data && skuIds.length === 1 && (
          <span className={clsx("font-bold", net < 0 ? "text-danger" : "text-success")}>
            {signed(net)}
            {sku.data && ` ${sku.data.base_unit}`}
          </span>
        )}
        <span className="block text-sm text-ink-subtle">
          {skuIds.length > 1
            ? `${skuIds.length} packs`
            : (sku.data?.display_label ?? (detail.isPending ? "…" : "Pack"))}
          {" · "}
          {formatDateTime(posting.posted_at)} · by {by}
        </span>
        {note && <span className="block text-sm break-words text-ink-muted">{note}</span>}
      </span>
      <span
        className={clsx(
          "chip shrink-0 self-start px-2.5 py-0.5 text-xs",
          reversed ? "bg-warning-50 text-warning" : "bg-success-50 text-success",
        )}
      >
        {reversed ? "Reversed" : "Posted"}
      </span>
    </>
  );

  if (!expandable) {
    return <li className="flex justify-between gap-3 py-3">{summary}</li>;
  }
  const canReverse = !reversed && canAt(me, posting.branch_id, "inventory.adjust.post");
  return (
    <li className="py-3">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
        className="flex w-full items-start justify-between gap-3 rounded-control text-left"
      >
        {summary}
        <ChevronDown
          aria-hidden
          className={clsx("mt-1 size-4 shrink-0 transition", open && "rotate-180")}
        />
      </button>
      {open && (
        <div className="mt-3 space-y-3">
          {detail.error ? (
            <ErrorNotice error={detail.error} />
          ) : (
            <div className="overflow-x-auto rounded-control border border-line bg-white/70">
              <table className="w-full min-w-[28rem] text-sm">
                <caption className="sr-only">Lines of {postingRef(posting.site_seq)}</caption>
                <thead className="text-left text-xs tracking-wide text-ink-subtle uppercase">
                  <tr>
                    <th className="px-3 py-2">Batch</th>
                    <th className="px-3 py-2">Expires</th>
                    <th className="px-3 py-2">State</th>
                    <th className="px-3 py-2 text-right">Change</th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {lines.map((l) => (
                    <tr key={l.line_no}>
                      <td className="px-3 py-2 font-semibold text-ink">
                        {l.batch?.lot_number ?? "—"}
                      </td>
                      <td className="px-3 py-2">{l.batch?.expires_on ?? "—"}</td>
                      <td className="px-3 py-2">{BUCKET_LABEL[l.bucket]}</td>
                      <td className="px-3 py-2 text-right font-bold text-ink">
                        {signed(l.quantity)}
                        {l.sku_uom_id && (
                          <span className="block text-xs font-normal text-ink-subtle">
                            entered as {l.entered_quantity} {l.entered_unit}
                          </span>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
          {canReverse && <ReverseForm postingId={posting.id} />}
          {posting.reversed_by_posting_id && (
            <p className="text-sm text-ink-subtle">Reversed: the stock it changed was put back.</p>
          )}
        </div>
      )}
    </li>
  );
}

export function ReverseForm({ postingId }: { postingId: string }) {
  const [asking, setAsking] = useState(false);
  const [reason, setReason] = useState("");
  const reverse = useReversePosting();
  const idem = useIdempotencyKey();
  if (!asking) {
    return (
      <button
        type="button"
        className="btn btn-danger-outline min-h-10 px-4 text-sm"
        onClick={() => setAsking(true)}
      >
        <Undo2 aria-hidden className="size-4" /> Reverse
      </button>
    );
  }
  const text = reason.trim();
  return (
    <form
      className="space-y-2 rounded-control border border-line bg-white/70 p-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (!text || reverse.isPending) return;
        reverse.mutate(
          { postingId, reason: text, key: idem.key() },
          {
            onSuccess: () => idem.renew(),
            onError: (err) => {
              if (err.status >= 400 && err.status < 500) idem.renew();
            },
          },
        );
      }}
    >
      <label htmlFor={`rev-${postingId}`} className="text-sm font-semibold text-ink">
        Why reverse it?
      </label>
      <textarea
        id={`rev-${postingId}`}
        className={clsx(inputClass, "py-2")}
        rows={2}
        maxLength={500}
        value={reason}
        onChange={(e) => setReason(e.target.value)}
        placeholder="Posted against the wrong batch"
      />
      <p className="text-xs text-ink-subtle">
        Posts the exact opposite of this adjustment. It can&apos;t be undone again.
      </p>
      {reverse.error && <AdjustError error={reverse.error} />}
      <div className="flex flex-wrap gap-2">
        <button
          type="submit"
          className="btn btn-primary min-h-10 px-4 text-sm"
          disabled={!text || reverse.isPending}
        >
          {reverse.isPending ? "Reversing…" : "Post reversal"}
        </button>
        <button
          type="button"
          className="btn btn-ghost min-h-10 px-4 text-sm"
          onClick={() => {
            setAsking(false);
            reverse.reset();
          }}
        >
          Cancel
        </button>
      </div>
    </form>
  );
}
