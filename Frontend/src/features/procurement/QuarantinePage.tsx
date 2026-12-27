//! Quarantine release queue: posted goods waiting for a verifier at the working
//! branch. Each batch is released into sellable stock or held as damaged or
//! expired. Whoever posted a receipt cannot decide on it (ADR 0013 §4).

import { Link } from "@tanstack/react-router";
import { ShieldCheck } from "lucide-react";
import { useState } from "react";
import { ApiError } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, SelectField, TextField, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { workingBranch } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import { useRecord, type Sku } from "../products/api";
import { Loading } from "../products/ProductsShell";
import { useProcurementAccess } from "./access";
import { useDecide, useReceipts, type Receipt, type ReceiptLine } from "./api";
import { ReviewDialog, ReviewList } from "./ReceivingQa";
import { useReceivingState, type ReceivingState } from "./receivingQaApi";
import { day, expiry, orderNumber, qty, receiptNumber } from "./labels";
import { ProcurementShell } from "./ProcurementShell";
import { lineFactor, waitingIn } from "./quantities";

export function QuarantinePage() {
  const me = useCurrentMe();
  const access = useProcurementAccess();
  const branch = workingBranch(me);
  const [after, setAfter] = useState<string | undefined>();
  const receipts = useReceipts(
    { awaiting_release: true, branch_id: branch?.id, after, limit: 25 },
    !!branch,
  );

  return (
    <ProcurementShell tab="quarantine" crumbs={[{ label: "Quarantine" }]}>
      <div className="mx-auto flex max-w-4xl flex-col gap-5">
        <div>
          <h1 className="text-2xl font-bold text-ink">Quarantine</h1>
          <p className="text-ink-muted">
            Goods received{branch ? ` at ${branch.name}` : ""} wait here until they are checked
            against the order and the supplier&apos;s invoice. Only released stock can be sold.
          </p>
        </div>
        {!branch && <p className="glass p-5 text-ink-muted">Choose a working branch first.</p>}
        {branch && !access.release && (
          <p className="rounded-control bg-info-50 px-4 py-3 text-sm text-brand-700">
            You can see the queue. Releasing or holding stock needs the verifier role at this
            branch.
          </p>
        )}
        {receipts.isPending && branch && <Loading />}
        <ErrorNotice error={receipts.error} />
        {receipts.data && receipts.data.items.length === 0 && (
          <div className="glass px-6 py-8">
            <StatusScreen icon={ShieldCheck} tone="success" title="Nothing in quarantine">
              <p>Every posted receipt here has been checked.</p>
            </StatusScreen>
          </div>
        )}
        {receipts.data?.items.map((r) => (
          <QuarantineReceipt key={r.id} receipt={r} canDecide={access.release} />
        ))}
        {receipts.data?.next_cursor && (
          <button
            type="button"
            className="btn btn-outline self-center"
            onClick={() => setAfter(receipts.data.next_cursor ?? undefined)}
          >
            Next receipts
          </button>
        )}
      </div>
    </ProcurementShell>
  );
}

function QuarantineReceipt({ receipt: r, canDecide }: { receipt: Receipt; canDecide: boolean }) {
  const me = useCurrentMe();
  // Whoever drafted or posted a receipt never decides on it.
  const poster = r.posted_by === me.user_id || r.created_by === me.user_id;
  const waiting = r.lines.filter((l) => l.undecided_base_quantity > 0);
  const qa = useReceivingState(r.id).data;
  return (
    <section className="glass p-5 sm:p-6" aria-label={receiptNumber(r.number)}>
      <div className="mb-3 flex flex-wrap items-baseline justify-between gap-2">
        <h2 className="font-bold text-ink">
          <Link
            to="/procurement/receipts/$receiptId"
            params={{ receiptId: r.id }}
            className="hover:text-brand-700"
          >
            {receiptNumber(r.number)} · {r.supplier_name}
          </Link>
        </h2>
        <p className="text-sm text-ink-muted">
          {orderNumber(r.purchase_order_number)} · delivery note {r.supplier_document} · posted{" "}
          {day(r.posted_at)} by {r.posted_by_name}
        </p>
      </div>
      {canDecide && poster && (
        <p className="mb-3 rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          You received this delivery, so another verifier must release it.
        </p>
      )}
      <ul className="divide-y divide-line">
        {waiting.map((l) => (
          <QuarantineLine
            key={l.line_no}
            receipt={r}
            line={l}
            // Decisions wait until the site's flow is known (one step, or two people).
            canDecide={canDecide && !poster && !!qa}
            qa={qa?.receiving_qa ? qa : undefined}
          />
        ))}
      </ul>
    </section>
  );
}

function QuarantineLine({
  receipt,
  line: l,
  canDecide,
  qa,
}: {
  receipt: Receipt;
  line: ReceiptLine;
  canDecide: boolean;
  /// The site runs the Phase 4 flow: a release or rejection is signed, then confirmed.
  qa?: ReceivingState;
}) {
  const decide = useDecide(receipt.id);
  const idem = useIdempotencyKey();
  const [dialog, setDialog] = useState<"release" | "hold" | null>(null);
  const [signing, setSigning] = useState<"release" | "reject" | null>(null);
  const reviews = qa?.reviews.filter((v) => v.receipt_line_no === l.line_no) ?? [];
  const pending = reviews.filter((v) => v.status === "pending");
  const cold = qa?.lines.find((p) => p.line_no === l.line_no)?.cold_chain ?? false;
  const shortOpen = qa?.exceptions.some(
    (x) => x.kind === "short_expiry" && x.receipt_line_no === l.line_no && x.status === "open",
  );
  const inUnit = waitingIn(l);

  const releaseAll = () =>
    inUnit &&
    decide.mutate(
      {
        lineNo: l.line_no,
        key: idem.key(),
        body: { outcome: "release", quantity: inUnit.quantity, unit_code: inUnit.unit },
      },
      {
        onSuccess: () => idem.renew(),
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
        },
      },
    );

  return (
    <li className="flex flex-col gap-2 py-3">
      <div className="flex flex-wrap items-center gap-3">
        <span className="min-w-0 flex-1">
          <span className="block font-semibold text-ink">{l.sku_label}</span>
          <span className="block text-sm text-ink-subtle">
            Lot {l.lot_number} · expires {expiry(l.expires_on, l.expiry_precision)}
          </span>
        </span>
        <span className="text-right text-sm">
          <strong className="text-ink">
            {inUnit
              ? `${qty(inUnit.quantity)} ${inUnit.unit}`
              : `${qty(l.undecided_base_quantity)} base`}
          </strong>
          <span className="block text-ink-subtle">waiting</span>
        </span>
      </div>
      {shortOpen && (
        <p className="rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          Short expiry: released only once buying accepts it.
        </p>
      )}
      {pending.length > 0 && <ReviewList receipt={receipt} reviews={pending} />}
      {canDecide && qa && (
        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            className="btn btn-primary"
            disabled={pending.length > 0}
            onClick={() => setSigning("release")}
          >
            Sign release
          </button>
          <button
            type="button"
            className="btn btn-danger-outline"
            disabled={pending.length > 0}
            onClick={() => setSigning("reject")}
          >
            Reject
          </button>
          <button type="button" className="btn btn-outline" onClick={() => setDialog("hold")}>
            Hold
          </button>
        </div>
      )}
      {signing && (
        <ReviewDialog
          kind={signing}
          receipt={receipt}
          line={l}
          coldChain={cold}
          onClose={() => setSigning(null)}
        />
      )}
      {canDecide && !qa && (
        <div className="flex flex-wrap gap-2">
          {inUnit && (
            <button
              type="button"
              className="btn btn-primary gap-2"
              disabled={decide.isPending}
              onClick={releaseAll}
            >
              {decide.isPending && <Spinner className="size-4" />} Release all
            </button>
          )}
          <button type="button" className="btn btn-outline" onClick={() => setDialog("release")}>
            Release part
          </button>
          <button
            type="button"
            className="btn btn-danger-outline"
            onClick={() => setDialog("hold")}
          >
            Hold
          </button>
        </div>
      )}
      {!dialog && <ErrorNotice error={decide.error} />}
      {dialog && (
        <DecisionDialog kind={dialog} receipt={receipt} line={l} onClose={() => setDialog(null)} />
      )}
    </li>
  );
}

function DecisionDialog({
  kind,
  receipt,
  line: l,
  onClose,
}: {
  kind: "release" | "hold";
  receipt: Receipt;
  line: ReceiptLine;
  onClose: () => void;
}) {
  const decide = useDecide(receipt.id);
  const idem = useIdempotencyKey();
  const sku = useRecord<Sku>("skus", l.sku_id);
  const base = sku.data?.base_unit;
  const inUnit = waitingIn(l);
  const [unit, setUnit] = useState(inUnit ? l.unit_code : "");
  const [quantity, setQuantity] = useState("");
  const [bucket, setBucket] = useState<"damaged" | "expired">("damaged");
  const [reason, setReason] = useState("");
  const chosenUnit = unit || base || "";
  const errors = decide.error instanceof ApiError ? fieldErrors(decide.error.fields) : {};
  const units = [
    ...(Number.isInteger(lineFactor(l))
      ? [{ value: l.unit_code, label: `${l.unit_code} (${qty(lineFactor(l))} base)` }]
      : []),
    ...(base && base !== l.unit_code ? [{ value: base, label: `${base} (base unit)` }] : []),
  ];

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={kind === "release" ? "Release part of this batch" : "Hold this batch"}
      description={`${l.sku_label}, lot ${l.lot_number}: ${qty(l.undecided_base_quantity)} base units waiting.`}
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          decide.mutate(
            {
              lineNo: l.line_no,
              key: idem.key(),
              body:
                kind === "release"
                  ? { outcome: "release", quantity: Number(quantity), unit_code: chosenUnit }
                  : {
                      outcome: "hold",
                      quantity: Number(quantity),
                      unit_code: chosenUnit,
                      bucket,
                      reason: reason.trim(),
                    },
            },
            {
              onSuccess: () => {
                idem.renew();
                onClose();
              },
              onError: (err) => {
                if (err.status >= 400 && err.status < 500) idem.renew();
              },
            },
          );
        }}
      >
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            label="Quantity"
            value={quantity}
            onChange={setQuantity}
            inputMode="numeric"
            error={errors.quantity}
            required
          />
          {sku.isPending && !inUnit ? (
            <Loading label="Loading units…" />
          ) : (
            <SelectField
              label="Unit"
              value={chosenUnit}
              onChange={setUnit}
              options={units}
              error={errors.unit_code}
            />
          )}
        </div>
        {kind === "hold" && (
          <>
            <SelectField
              label="Hold as"
              value={bucket}
              onChange={(v) => setBucket(v as "damaged" | "expired")}
              options={[
                { value: "damaged", label: "Damaged" },
                { value: "expired", label: "Expired" },
              ]}
            />
            <Field label="Reason" error={errors.reason}>
              {(p) => (
                <textarea
                  {...p}
                  required
                  rows={3}
                  maxLength={500}
                  className={`${inputClass} py-2`}
                  value={reason}
                  placeholder="Crushed carton"
                  onChange={(e) => setReason(e.target.value)}
                />
              )}
            </Field>
          </>
        )}
        <ErrorNotice error={decide.error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back
          </button>
          <button
            type="submit"
            className={
              kind === "release" ? "btn btn-primary gap-2" : "btn btn-danger-outline gap-2"
            }
            disabled={
              decide.isPending || !quantity || !chosenUnit || (kind === "hold" && !reason.trim())
            }
          >
            {decide.isPending && <Spinner className="size-4" />}{" "}
            {kind === "release" ? "Release" : "Hold"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
