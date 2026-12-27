//! Receiving, quarantine and QA (warehouse plan Phase 4), shown only at sites that run it:
//! scanning a delivery into a draft receipt (pallets by SSCC, cases by GS1 code), the
//! second count of a controlled delivery, QA reviews one person signs and a second
//! confirms, and receiving exceptions for buying.

import clsx from "clsx";
import { ScanLine } from "lucide-react";
import { useState } from "react";
import { ApiError } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CheckboxField, Field, SelectField, TextField, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { useProcurementAccess } from "./access";
import type { Receipt, ReceiptLine } from "./api";
import { day, qty } from "./labels";
import { lineFactor, waitingIn } from "./quantities";
import {
  EXCEPTION_KINDS,
  RESOLUTIONS,
  scanMessage,
  useCloseReview,
  useCreateReview,
  useReceiveScan,
  useReceivingState,
  useReportException,
  useResolveException,
  useWitness,
  type CloseAction,
  type ReceivingException,
  type ReceivingState,
  type Review,
  type ScanResult,
} from "./receivingQaApi";

// ---------------------------------------------------------------- draft: scanning

/// Scanning a delivery into a draft, pallets and the controlled count.
export function DraftReceiving({ receipt: r }: { receipt: Receipt }) {
  const state = useReceivingState(r.id);
  const s = state.data;
  if (!s?.receiving_qa) return null;
  return (
    <>
      <ScanBox receipt={r} state={s} />
      <ControlledCount receipt={r} state={s} />
      <Exceptions receipt={r} items={s.exceptions} />
    </>
  );
}

function ScanBox({ receipt: r, state: s }: { receipt: Receipt; state: ReceivingState }) {
  const access = useProcurementAccess();
  const me = useCurrentMe();
  const scan = useReceiveScan(r.id);
  const idem = useIdempotencyKey();
  const [raw, setRaw] = useState("");
  const [count, setCount] = useState("");
  const [pallet, setPallet] = useState<string | null>(null);
  const [last, setLast] = useState<ScanResult | null>(null);
  const canScan = access.receive && me.working_branch_id === r.branch_id;
  const open = s.handling_units.filter((h) => h.status === "receiving");

  return (
    <section className="glass flex flex-col gap-4 p-5 sm:p-7" aria-labelledby="scan-h">
      <h2 id="scan-h" className="flex items-center gap-2 text-lg font-bold text-ink">
        <ScanLine className="size-5" aria-hidden /> Scan the delivery
      </h2>
      <p className="text-sm text-ink-muted">
        Scan the pallet label (SSCC) first, then each case&apos;s GS1 code. Each lot becomes its own
        line. Unknown products, products not on the order and extra cases are refused and sent to
        buying: put them in unexpected goods (UNEX).
      </p>
      {canScan && (
        <form
          className="grid gap-3 sm:grid-cols-[1fr_8rem_auto] sm:items-end"
          onSubmit={(e) => {
            e.preventDefault();
            if (!raw.trim()) return;
            scan.mutate(
              {
                key: idem.key(),
                body: {
                  raw,
                  handling_unit_id: pallet,
                  count: count ? Number(count) : null,
                },
              },
              {
                onSuccess: (res) => {
                  idem.renew();
                  setLast(res);
                  setRaw("");
                  setCount("");
                  if (res.result === "accepted" && res.kind === "pallet") {
                    setPallet(res.handling_unit_id ?? null);
                  }
                },
                onError: (err) => {
                  if (err.status >= 400 && err.status < 500) idem.renew();
                },
              },
            );
          }}
        >
          <TextField label="Scanned code" value={raw} onChange={setRaw} />
          <TextField label="Cases" value={count} onChange={setCount} inputMode="numeric" />
          <button type="submit" className="btn btn-primary gap-2" disabled={scan.isPending}>
            {scan.isPending && <Spinner className="size-4" />} Add
          </button>
        </form>
      )}
      {last && (
        <p
          role="status"
          className={clsx(
            "rounded-control px-4 py-3 text-sm",
            last.result === "accepted"
              ? "bg-success-50 text-success"
              : "bg-warning-50 text-warning",
          )}
        >
          {scanMessage(last)}
        </p>
      )}
      <ErrorNotice error={scan.error} />
      {open.length > 0 && canScan && (
        <SelectField
          label="Cases go onto"
          value={pallet ?? ""}
          onChange={(v) => setPallet(v || null)}
          options={[
            { value: "", label: "No pallet" },
            ...open.map((h) => ({ value: h.id, label: `Pallet ${h.sscc}` })),
          ]}
        />
      )}
      {s.handling_units.length > 0 && (
        <ul className="divide-y divide-line" aria-label="Pallets">
          {s.handling_units.map((h) => (
            <li key={h.id} className="py-2.5 text-sm">
              <span className="font-semibold text-ink">
                {h.kind === "case" ? "Case" : "Pallet"} {h.sscc}
              </span>{" "}
              <span className="text-ink-subtle">
                {h.status === "received" ? `received at ${h.location_code ?? ""}` : "open"}
              </span>
              <ul className="mt-1 text-ink-muted">
                {h.contents.map((c) => (
                  <li key={c.line_no}>
                    {qty(c.quantity)} {c.unit_code} · {c.sku_label} · lot {c.lot_number}
                  </li>
                ))}
              </ul>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function ControlledCount({ receipt: r, state: s }: { receipt: Receipt; state: ReceivingState }) {
  const access = useProcurementAccess();
  const me = useCurrentMe();
  const witness = useWitness(r.id);
  const idem = useIdempotencyKey();
  if (!s.lines.some((l) => l.controlled)) return null;
  const counted = s.witness && s.witness.receipt_version === r.version ? s.witness : null;
  const mayCount =
    (access.receive || access.release) &&
    me.working_branch_id === r.branch_id &&
    r.created_by !== me.user_id;

  return (
    <section className="glass flex flex-col gap-3 p-5 sm:p-7" aria-labelledby="count-h">
      <h2 id="count-h" className="text-lg font-bold text-ink">
        Controlled delivery: second count
      </h2>
      {counted ? (
        <p className="text-sm text-success">
          Counted by {counted.witnessed_by_name}, {day(counted.witnessed_at)}.
        </p>
      ) : (
        <p className="text-sm text-warning">
          A second person, who neither drafted nor posts this receipt, counts it before it is
          posted. A change to the draft needs a new count.
        </p>
      )}
      {!counted && mayCount && (
        <button
          type="button"
          className="btn btn-outline gap-2 self-start"
          disabled={witness.isPending}
          onClick={() =>
            witness.mutate(
              { version: r.version, key: idem.key() },
              { onSettled: () => idem.renew() },
            )
          }
        >
          {witness.isPending && <Spinner className="size-4" />} I counted it
        </button>
      )}
      <ErrorNotice error={witness.error} />
    </section>
  );
}

// ---------------------------------------------------------------- posted: QA

/// The QA state of a posted receipt: reviews waiting, and exceptions.
export function PostedReceiving({ receipt: r }: { receipt: Receipt }) {
  const state = useReceivingState(r.id);
  const s = state.data;
  if (!s?.receiving_qa) return null;
  return (
    <>
      {s.reviews.length > 0 && (
        <section className="glass p-5 sm:p-7" aria-labelledby="reviews-h">
          <h2 id="reviews-h" className="mb-3 text-lg font-bold text-ink">
            QA sign-offs
          </h2>
          <ReviewList receipt={r} reviews={s.reviews} />
        </section>
      )}
      <Exceptions receipt={r} items={s.exceptions} />
    </>
  );
}

const STATUS_WORDS: Record<string, string> = {
  pending: "waiting for a second person",
  confirmed: "confirmed",
  refused: "refused",
  withdrawn: "withdrawn",
};

/// Reviews, with confirm and refuse for a second person, withdraw for the signer.
export function ReviewList({ receipt: r, reviews }: { receipt: Receipt; reviews: Review[] }) {
  return (
    <ul className="divide-y divide-line">
      {reviews.map((v) => (
        <ReviewItem key={v.id} receipt={r} review={v} />
      ))}
    </ul>
  );
}

function ReviewItem({ receipt: r, review: v }: { receipt: Receipt; review: Review }) {
  const me = useCurrentMe();
  const access = useProcurementAccess();
  const close = useCloseReview();
  const idem = useIdempotencyKey();
  const [refusing, setRefusing] = useState(false);
  const [note, setNote] = useState("");
  const mine = v.reviewed_by === me.user_id;
  const receiver = r.created_by === me.user_id || r.posted_by === me.user_id;
  const atSite = me.working_branch_id === r.branch_id;
  const mayConfirm = v.status === "pending" && access.confirm && atSite && !mine && !receiver;
  const act = (action: CloseAction, n?: string) =>
    close.mutate(
      { id: v.id, action, version: v.version, note: n, key: idem.key() },
      {
        onSuccess: () => {
          idem.renew();
          setRefusing(false);
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
        },
      },
    );

  return (
    <li className="flex flex-col gap-2 py-3">
      <span>
        <span className="font-semibold text-ink">
          {v.outcome === "reject" ? "Reject" : "Release"} {qty(v.quantity)} {v.unit_code}
        </span>{" "}
        <span className="text-ink-muted">
          of {v.sku_label}, lot {v.lot_number}: {STATUS_WORDS[v.status] ?? v.status}
        </span>
        <span className="block text-sm text-ink-subtle">
          Signed by {v.reviewed_by_name}, {day(v.reviewed_at)}
          {v.cold_logger &&
            ` · logger ${v.cold_logger}${v.cold_reading ? ` (${v.cold_reading})` : ""}`}
          {v.reason && ` · ${v.reason}`}
          {v.closed_by_name && ` · ${STATUS_WORDS[v.status]} by ${v.closed_by_name}`}
          {v.close_note && `: ${v.close_note}`}
        </span>
      </span>
      {v.status === "pending" && mine && (
        <p className="text-sm text-ink-subtle">You signed this; another person confirms it.</p>
      )}
      {v.status === "pending" && (mayConfirm || mine) && (
        <div className="flex flex-wrap gap-2">
          {mayConfirm && (
            <>
              <button
                type="button"
                className="btn btn-primary gap-2"
                disabled={close.isPending}
                onClick={() => act("confirm")}
              >
                {close.isPending && <Spinner className="size-4" />} Confirm
              </button>
              <button
                type="button"
                className="btn btn-danger-outline"
                onClick={() => setRefusing(true)}
              >
                Refuse
              </button>
            </>
          )}
          {mine && (
            <button
              type="button"
              className="btn btn-outline"
              disabled={close.isPending}
              onClick={() => act("withdraw")}
            >
              Withdraw
            </button>
          )}
        </div>
      )}
      {refusing && (
        <form
          className="flex flex-col gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            act("refuse", note.trim());
          }}
        >
          <TextField label="Why not" value={note} onChange={setNote} />
          <button
            type="submit"
            className="btn btn-danger-outline self-start"
            disabled={!note.trim() || close.isPending}
          >
            Refuse
          </button>
        </form>
      )}
      <ErrorNotice error={close.error} />
    </li>
  );
}

// ---------------------------------------------------------------- signing a review

/// Sign a release (with the checklist) or a rejection, for a second person to confirm.
export function ReviewDialog({
  kind,
  receipt,
  line: l,
  coldChain,
  onClose,
}: {
  kind: "release" | "reject";
  receipt: Receipt;
  line: ReceiptLine;
  coldChain: boolean;
  onClose: () => void;
}) {
  const create = useCreateReview(receipt.id);
  const idem = useIdempotencyKey();
  const inUnit = waitingIn(l);
  const [quantity, setQuantity] = useState(inUnit ? String(inUnit.quantity) : "");
  const [unit, setUnit] = useState(inUnit ? l.unit_code : "");
  const [checks, setChecks] = useState({
    damage_ok: false,
    paperwork_ok: false,
    supplier_licence_ok: false,
    recall_checked: false,
  });
  const [logger, setLogger] = useState("");
  const [reading, setReading] = useState("");
  const [reason, setReason] = useState("");
  const errors = create.error instanceof ApiError ? fieldErrors(create.error.fields) : {};
  const release = kind === "release";
  const allChecked = Object.values(checks).every(Boolean);
  const ready =
    !!quantity &&
    (release ? allChecked && (!coldChain || logger === "pass") : reason.trim().length > 0);
  const set = (k: keyof typeof checks) => (v: boolean) => setChecks((c) => ({ ...c, [k]: v }));
  const units = Number.isInteger(lineFactor(l)) ? [{ value: l.unit_code, label: l.unit_code }] : [];

  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={release ? "Sign the release" : "Sign the rejection"}
      description={`${l.sku_label}, lot ${l.lot_number}. A second person confirms before the stock moves.`}
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate(
            {
              key: idem.key(),
              body: {
                line_no: l.line_no,
                outcome: kind,
                quantity: Number(quantity),
                unit_code: unit || null,
                reason: release ? null : reason.trim(),
                ...checks,
                cold_logger: logger || null,
                cold_reading: reading.trim() || null,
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
          {units.length > 0 && (
            <SelectField label="Unit" value={unit} onChange={setUnit} options={units} />
          )}
        </div>
        <fieldset className="flex flex-col gap-1">
          <legend className="mb-1 text-sm font-semibold text-ink-muted">QA checklist</legend>
          <CheckboxField label="No damage" checked={checks.damage_ok} onChange={set("damage_ok")} />
          <CheckboxField
            label="Paperwork matches the delivery"
            checked={checks.paperwork_ok}
            onChange={set("paperwork_ok")}
          />
          <CheckboxField
            label="Supplier licence valid"
            checked={checks.supplier_licence_ok}
            onChange={set("supplier_licence_ok")}
          />
          <CheckboxField
            label="Checked against recalls"
            checked={checks.recall_checked}
            onChange={set("recall_checked")}
          />
        </fieldset>
        {coldChain && (
          <div className="grid gap-4 sm:grid-cols-2">
            <SelectField
              label="Temperature logger"
              value={logger}
              onChange={setLogger}
              options={[
                { value: "", label: "Not read" },
                { value: "pass", label: "Pass" },
                { value: "fail", label: "Fail" },
              ]}
              hint="A cold delivery is released only with a passed logger."
            />
            <TextField label="Reading" value={reading} onChange={setReading} />
          </div>
        )}
        {!release && (
          <Field label="Reason" error={errors.reason}>
            {(p) => (
              <textarea
                {...p}
                required
                rows={3}
                maxLength={500}
                className={`${inputClass} py-2`}
                value={reason}
                onChange={(e) => setReason(e.target.value)}
              />
            )}
          </Field>
        )}
        <ErrorNotice error={create.error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back
          </button>
          <button
            type="submit"
            className={release ? "btn btn-primary gap-2" : "btn btn-danger-outline gap-2"}
            disabled={create.isPending || !ready}
          >
            {create.isPending && <Spinner className="size-4" />} Sign
          </button>
        </div>
      </form>
    </Dialog>
  );
}

// ---------------------------------------------------------------- exceptions

function Exceptions({ receipt: r, items }: { receipt: Receipt; items: ReceivingException[] }) {
  const access = useProcurementAccess();
  const me = useCurrentMe();
  const [reporting, setReporting] = useState(false);
  const mayReport = (access.receive || access.release) && me.working_branch_id === r.branch_id;
  if (items.length === 0 && !mayReport) return null;
  return (
    <section className="glass flex flex-col gap-3 p-5 sm:p-7" aria-labelledby="exceptions-h">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="exceptions-h" className="text-lg font-bold text-ink">
          Receiving exceptions
        </h2>
        {mayReport && (
          <button type="button" className="btn btn-outline" onClick={() => setReporting(true)}>
            Report a problem
          </button>
        )}
      </div>
      {items.length === 0 && <p className="text-sm text-ink-muted">None.</p>}
      <ul className="divide-y divide-line">
        {items.map((x) => (
          <ExceptionItem key={x.id} item={x} />
        ))}
      </ul>
      {reporting && <ReportDialog receipt={r} onClose={() => setReporting(false)} />}
    </section>
  );
}

function ExceptionItem({ item: x }: { item: ReceivingException }) {
  const access = useProcurementAccess();
  const resolve = useResolveException();
  const idem = useIdempotencyKey();
  const [resolution, setResolution] = useState("");
  const qa = x.kind === "damaged" || x.kind === "temperature";
  const mayResolve = x.status === "open" && (access.draft || (qa && access.release));
  const choices =
    x.kind === "short_expiry" ? ["accept", "return_to_supplier"] : Object.keys(RESOLUTIONS);

  return (
    <li className="flex flex-col gap-2 py-3">
      <span>
        <span className="font-semibold text-ink">{EXCEPTION_KINDS[x.kind] ?? x.kind}</span>{" "}
        <span className="text-ink-muted">
          {x.sku_label ?? x.gtin ?? ""}
          {x.lot_number && ` · lot ${x.lot_number}`}
          {x.quantity != null && ` · ${qty(x.quantity)} ${x.unit_code ?? ""}`}
        </span>
        <span className="block text-sm text-ink-subtle">
          {x.note}
          {x.photo_ref && ` · photo ${x.photo_ref}`} · {x.created_by_name}, {day(x.created_at)}
        </span>
        {x.status === "resolved" && (
          <span className="block text-sm text-success">
            {RESOLUTIONS[x.resolution ?? ""] ?? x.resolution} by {x.resolved_by_name}
            {x.resolution_note && `: ${x.resolution_note}`}
          </span>
        )}
      </span>
      {mayResolve && (
        <form
          className="flex flex-wrap items-end gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            resolve.mutate(
              { id: x.id, key: idem.key(), body: { version: x.version, resolution } },
              { onSettled: () => idem.renew() },
            );
          }}
        >
          <SelectField
            label="Decision"
            value={resolution}
            onChange={setResolution}
            options={[
              { value: "", label: "Choose…" },
              ...choices.map((c) => ({ value: c, label: RESOLUTIONS[c] ?? c })),
            ]}
          />
          <button
            type="submit"
            className="btn btn-outline"
            disabled={!resolution || resolve.isPending}
          >
            Resolve
          </button>
        </form>
      )}
      <ErrorNotice error={resolve.error} />
    </li>
  );
}

function ReportDialog({ receipt: r, onClose }: { receipt: Receipt; onClose: () => void }) {
  const report = useReportException(r.id);
  const idem = useIdempotencyKey();
  const [kind, setKind] = useState("damaged");
  const [line, setLine] = useState(String(r.lines[0]?.line_no ?? ""));
  const [quantity, setQuantity] = useState("");
  const [note, setNote] = useState("");
  const [photo, setPhoto] = useState("");
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Report a receiving problem"
      description="Buying or QA decides what happens to it."
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          report.mutate(
            {
              key: idem.key(),
              body: {
                kind,
                line_no: line ? Number(line) : null,
                quantity: quantity ? Number(quantity) : null,
                note: note.trim(),
                photo_ref: photo.trim() || null,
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
        <SelectField
          label="Problem"
          value={kind}
          onChange={setKind}
          options={[
            { value: "damaged", label: "Damaged" },
            { value: "temperature", label: "Temperature" },
          ]}
        />
        <SelectField
          label="Line"
          value={line}
          onChange={setLine}
          options={r.lines.map((l) => ({
            value: String(l.line_no),
            label: `${l.sku_label}, lot ${l.lot_number}`,
          }))}
        />
        <TextField label="Quantity" value={quantity} onChange={setQuantity} inputMode="numeric" />
        <TextField label="What is wrong" value={note} onChange={setNote} required />
        <TextField
          label="Photo reference"
          value={photo}
          onChange={setPhoto}
          hint="Where the photo is kept."
        />
        <ErrorNotice error={report.error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Back
          </button>
          <button
            type="submit"
            className="btn btn-primary gap-2"
            disabled={!note.trim() || report.isPending}
          >
            {report.isPending && <Spinner className="size-4" />} Report
          </button>
        </div>
      </form>
    </Dialog>
  );
}
