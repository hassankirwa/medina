//! Finance → Settings → VAT classes (plan `finance-revision` F4, 10B): products still without
//! an approved VAT class, each with a proposal form (HS code, class, KRA item code, why);
//! proposals waiting for a second person to approve or reject (with a note), or for their
//! proposer to withdraw; and a month's sales by VAT class for the VAT return.

import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, TextField } from "../../../components/Form";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { Loading } from "../../products/ProductsShell";
import { formatDateTime } from "../../products/labels";
import { amount, financeSettingsAccess, monthOf } from "../finance";
import { SettingsFrame } from "../settings/SettingsFrame";
import {
  useDecideVatClass,
  useProposeVatClass,
  useSalesByVatClass,
  useUnclassified,
  useVatClasses,
  VAT_CLASS_LABEL,
  VAT_CLASSES,
  VAT_ERROR,
  VAT_STATUS_LABEL,
  type Decision,
  type Unclassified,
  type VatClass,
} from "./api";

function ProposeForm({ product, onDone }: { product: Unclassified; onDone: () => void }) {
  const propose = useProposeVatClass();
  const idem = useIdempotencyKey();
  const [hs, setHs] = useState("");
  const [cls, setCls] = useState<string>("exempt");
  const [kra, setKra] = useState("");
  const [reason, setReason] = useState("");
  const field = (name: string) =>
    propose.error?.fields.find((f) => f.field === name || f.field.endsWith(`.${name}`))?.message;
  return (
    <form
      aria-label={`VAT class for ${product.product_name}`}
      className="grid gap-3 rounded-card border border-line bg-white/70 px-4 py-4 sm:grid-cols-2"
      onSubmit={(e) => {
        e.preventDefault();
        propose.mutate(
          {
            body: {
              product_id: product.product_id,
              hs_code: hs.trim(),
              vat_class: cls,
              kra_item_code: kra.trim() || null,
              reason: reason.trim(),
            },
            idem: idem.key(),
          },
          {
            onSuccess: () => {
              idem.renew();
              onDone();
            },
            onError: (err) => {
              if (err.status >= 400 && err.status < 500) idem.renew();
            },
          },
        );
      }}
    >
      <TextField
        label="HS code"
        hint="The customs tariff code, such as 3004.90"
        value={hs}
        onChange={setHs}
        error={field("hs_code")}
        required
      />
      <SelectField
        label="VAT class"
        value={cls}
        onChange={setCls}
        options={VAT_CLASSES.map((v) => ({ value: v, label: VAT_CLASS_LABEL[v] ?? v }))}
        error={field("vat_class")}
      />
      <TextField
        label="KRA item code (optional)"
        value={kra}
        onChange={setKra}
        error={field("kra_item_code")}
      />
      <TextField
        label="Why this class"
        hint="Such as: HS 3004.90, VAT Act First Schedule Part I"
        value={reason}
        onChange={setReason}
        error={field("reason")}
        required
      />
      {propose.error && !propose.error.fields.length && (
        <ErrorNotice error={propose.error} friendly={VAT_ERROR} className="sm:col-span-2" />
      )}
      <div className="flex gap-2 sm:col-span-2">
        <button
          type="submit"
          className="btn btn-primary"
          disabled={!hs.trim() || !reason.trim() || propose.isPending}
        >
          {propose.isPending ? "Sending…" : "Send for approval"}
        </button>
        <button type="button" className="btn btn-ghost" onClick={onDone}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function UnclassifiedList({ manage }: { manage: boolean }) {
  const list = useUnclassified();
  const [open, setOpen] = useState<string | null>(null);
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-labelledby="unclassified-h">
      <h2 id="unclassified-h" className="text-lg font-bold">
        Products without a VAT class
      </h2>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} friendly={VAT_ERROR} />
      ) : list.data.length === 0 ? (
        <p className="text-sm">Every product has an approved VAT class.</p>
      ) : (
        <ul className="flex flex-col gap-2">
          {list.data.map((p) => (
            <li
              key={p.product_id}
              data-testid="unclassified"
              className="flex flex-col gap-2 border-t border-line pt-2"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="font-semibold">{p.product_name}</span>
                {p.proposed ? (
                  <span className="text-sm text-ink-subtle">
                    {VAT_CLASS_LABEL[p.proposed] ?? p.proposed} waiting for approval
                  </span>
                ) : (
                  manage &&
                  open !== p.product_id && (
                    <button
                      type="button"
                      className="btn btn-outline"
                      onClick={() => setOpen(p.product_id)}
                    >
                      Propose a class
                    </button>
                  )
                )}
              </div>
              {open === p.product_id && <ProposeForm product={p} onDone={() => setOpen(null)} />}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

function ProposalRow({ vc }: { vc: VatClass }) {
  const me = useCurrentMe();
  const access = financeSettingsAccess(me);
  const decide = useDecideVatClass();
  const idem = useIdempotencyKey();
  const [rejecting, setRejecting] = useState(false);
  const [note, setNote] = useState("");
  const mine = vc.proposed_by === me.user_id;
  const waiting = vc.status === "proposed";
  const act = (action: Decision) =>
    decide.mutate(
      { vc, action, note: action === "reject" ? note : undefined, idem: idem.key() },
      { onSettled: () => idem.renew() },
    );
  return (
    <li data-testid="vat-class" className="flex flex-col gap-1 border-t border-line pt-2">
      <div className="flex flex-wrap items-center gap-2">
        <span className="font-semibold">{vc.product_name}</span>
        <span>{vc.vat_class_label}</span>
        <span
          className={clsx(
            "rounded-full px-2 py-0.5 text-xs",
            waiting
              ? "bg-warning-50"
              : vc.status === "approved"
                ? "bg-success-50 text-success"
                : "bg-surface-muted",
          )}
        >
          {VAT_STATUS_LABEL[vc.status] ?? vc.status}
        </span>
      </div>
      <p className="text-sm text-ink-subtle">
        HS {vc.hs_code}
        {vc.kra_item_code && ` · KRA ${vc.kra_item_code}`} · from {vc.valid_from} · {vc.reason} ·
        proposed by {vc.proposed_by_name ?? "—"}, {formatDateTime(vc.proposed_at)}
      </p>
      {vc.decided_by_name && (
        <p className="text-sm">
          {VAT_STATUS_LABEL[vc.status]} by {vc.decided_by_name}
          {vc.decision_note && `: ${vc.decision_note}`}
        </p>
      )}
      {waiting && (
        <div className="flex flex-wrap gap-2">
          {access.approve && !mine && (
            <>
              <button
                type="button"
                className="btn btn-primary"
                disabled={decide.isPending}
                onClick={() => act("approve")}
              >
                Approve
              </button>
              <button
                type="button"
                className="btn btn-danger-outline"
                onClick={() => setRejecting(true)}
              >
                Reject
              </button>
            </>
          )}
          {mine && (
            <button
              type="button"
              className="btn btn-ghost"
              disabled={decide.isPending}
              onClick={() => act("withdraw")}
            >
              Withdraw
            </button>
          )}
        </div>
      )}
      {rejecting && waiting && (
        <form
          className="flex flex-wrap items-end gap-2"
          onSubmit={(e) => {
            e.preventDefault();
            act("reject");
          }}
        >
          <TextField label="Why reject it" value={note} onChange={setNote} className="min-w-64" />
          <button
            type="submit"
            className="btn btn-danger-outline"
            disabled={!note.trim() || decide.isPending}
          >
            Reject
          </button>
        </form>
      )}
      {decide.error && <ErrorNotice error={decide.error} friendly={VAT_ERROR} />}
    </li>
  );
}

function Proposals() {
  const list = useVatClasses();
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-labelledby="proposals-h">
      <h2 id="proposals-h" className="text-lg font-bold">
        VAT classes
      </h2>
      {list.isPending ? (
        <Loading />
      ) : list.error ? (
        <ErrorNotice error={list.error} friendly={VAT_ERROR} />
      ) : list.data.length === 0 ? (
        <p className="text-sm">No VAT classes yet.</p>
      ) : (
        <ul className="flex flex-col gap-2">
          {list.data.map((vc) => (
            <ProposalRow key={vc.id} vc={vc} />
          ))}
        </ul>
      )}
    </section>
  );
}

function SalesReport() {
  const [month, setMonth] = useState(monthOf(new Date().toISOString().slice(0, 10)));
  const report = useSalesByVatClass(month);
  return (
    <section className="glass flex flex-col gap-3 px-5 py-5" aria-labelledby="vat-sales-h">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <h2 id="vat-sales-h" className="text-lg font-bold">
          Sales by VAT class
        </h2>
        <label className="flex flex-col gap-1 text-sm font-semibold">
          Month
          <input
            type="month"
            className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
            value={month}
            onChange={(e) => setMonth(e.target.value)}
          />
        </label>
      </div>
      {report.isPending ? (
        <Loading />
      ) : report.error ? (
        <ErrorNotice error={report.error} friendly={VAT_ERROR} />
      ) : (
        <table className="w-full text-left text-sm" aria-label="Sales by VAT class">
          <thead className="text-ink-subtle">
            <tr>
              <th className="py-2 font-semibold">Class</th>
              <th className="py-2 text-right font-semibold">Lines</th>
              <th className="py-2 text-right font-semibold">Before VAT</th>
              <th className="py-2 text-right font-semibold">VAT</th>
              <th className="py-2 text-right font-semibold">Total</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {report.data.rows.map((r) => (
              <tr key={r.tax_kind}>
                <td className="py-2">{r.label}</td>
                <td className="py-2 text-right">{r.lines}</td>
                <td className="py-2 text-right">KES {amount(r.net)}</td>
                <td className="py-2 text-right">KES {amount(r.vat)}</td>
                <td className="py-2 text-right">KES {amount(r.gross)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

export function VatClassesPage() {
  const access = financeSettingsAccess(useCurrentMe());
  return (
    <SettingsFrame
      page="vat"
      title="VAT classes"
      intro="Each product's VAT treatment, read from its HS code. Finance proposes; a second person approves."
      sample={false}
    >
      <UnclassifiedList manage={access.manage} />
      <Proposals />
      <SalesReport />
    </SettingsFrame>
  );
}
