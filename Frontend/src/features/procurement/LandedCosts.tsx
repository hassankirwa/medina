//! A goods receipt's extra costs (BD-07, plan `finance-revision` F4): freight, duty and the
//! like, each with the VAT the supplier charged on it (claimed back for taxed goods, added to
//! the cost of exempt ones), edited while the receipt is a draft; and, once posted, what each
//! line cost landed, with the VAT carried as cost when there is some.

import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import type { Schemas } from "../../api/client";
import { ErrorNotice } from "../../components/ErrorNotice";
import { amount } from "../finance/finance";
import { useUpdateReceipt, type Receipt } from "./api";

type Kind = Schemas["LandedCostKindDto"];
type Charge = Schemas["LandedCostRequest"];

const KIND_LABEL: Record<Kind, string> = {
  freight: "Freight",
  duty: "Import duty",
  idf: "IDF fee",
  rdl: "Railway levy",
  clearing: "Clearing agent",
  other: "Other",
};
const KINDS = Object.keys(KIND_LABEL) as Kind[];

const input =
  "min-h-11 rounded-control border border-line bg-white px-3 font-normal outline-none focus:border-brand-500 focus:ring-2 focus:ring-brand-200";

function Editor({ receipt: r, onDone }: { receipt: Receipt; onDone: () => void }) {
  const update = useUpdateReceipt();
  const [rows, setRows] = useState<Charge[]>(
    (r.landed_costs ?? []).map((c) => ({
      kind: c.kind,
      amount: c.amount,
      description: c.description ?? "",
      vat_amount: c.vat_amount ?? "",
    })),
  );
  const set = (i: number, patch: Partial<Charge>) =>
    setRows((all) => all.map((c, j) => (j === i ? { ...c, ...patch } : c)));
  const save = () =>
    update.mutate(
      {
        id: r.id,
        body: {
          expected_version: r.version,
          landed_costs: rows.map((c) => ({
            kind: c.kind,
            amount: c.amount.trim(),
            description: c.description?.trim() || null,
            vat_amount: c.vat_amount?.trim() || null,
          })),
        },
      },
      { onSuccess: onDone },
    );
  return (
    <div className="flex flex-col gap-3">
      {rows.map((c, i) => (
        <div
          key={i}
          className="grid gap-2 sm:grid-cols-[minmax(0,1fr)_minmax(0,1fr)_minmax(0,1fr)_minmax(0,2fr)_auto]"
        >
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Kind
            <select
              className={input}
              value={c.kind}
              onChange={(e) => set(i, { kind: e.target.value as Kind })}
            >
              {KINDS.map((k) => (
                <option key={k} value={k}>
                  {KIND_LABEL[k]}
                </option>
              ))}
            </select>
          </label>
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Amount before VAT (KES)
            <input
              className={input}
              inputMode="decimal"
              value={c.amount}
              onChange={(e) => set(i, { amount: e.target.value })}
            />
          </label>
          <label className="flex flex-col gap-1 text-sm font-semibold">
            VAT charged (KES, optional)
            <input
              className={input}
              inputMode="decimal"
              value={c.vat_amount ?? ""}
              onChange={(e) => set(i, { vat_amount: e.target.value })}
            />
          </label>
          <label className="flex flex-col gap-1 text-sm font-semibold">
            Note
            <input
              className={input}
              value={c.description ?? ""}
              onChange={(e) => set(i, { description: e.target.value })}
            />
          </label>
          <button
            type="button"
            className="btn btn-ghost self-end"
            aria-label={`Remove cost ${i + 1}`}
            onClick={() => setRows((all) => all.filter((_, j) => j !== i))}
          >
            <Trash2 aria-hidden className="size-4" />
          </button>
        </div>
      ))}
      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          className="btn btn-ghost"
          onClick={() =>
            setRows((all) => [...all, { kind: "freight", amount: "", vat_amount: "" }])
          }
        >
          <Plus aria-hidden className="size-4" /> Add a cost
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={update.isPending || rows.some((c) => !c.amount.trim())}
          onClick={save}
        >
          {update.isPending ? "Saving…" : "Save the costs"}
        </button>
        <button type="button" className="btn btn-outline" onClick={onDone}>
          Cancel
        </button>
      </div>
      {update.error && <ErrorNotice error={update.error} />}
    </div>
  );
}

export function LandedCosts({ receipt: r, canEdit }: { receipt: Receipt; canEdit: boolean }) {
  const [editing, setEditing] = useState(false);
  const costs = r.landed_costs ?? [];
  const costed = r.lines.flatMap((l) => (l.cost ? [{ line: l, cost: l.cost }] : []));
  if (!costs.length && !costed.length && !(canEdit && r.status === "draft")) return null;
  return (
    <section className="glass flex flex-col gap-3 p-5 sm:p-7" aria-labelledby="landed-h">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 id="landed-h" className="text-lg font-bold text-ink">
          Extra costs
        </h2>
        {canEdit && r.status === "draft" && !editing && (
          <button type="button" className="btn btn-outline" onClick={() => setEditing(true)}>
            Change the costs
          </button>
        )}
      </div>
      {editing ? (
        <Editor receipt={r} onDone={() => setEditing(false)} />
      ) : costs.length === 0 ? (
        <p className="text-sm text-ink-subtle">No freight, duty or other costs.</p>
      ) : (
        <ul className="flex flex-col gap-1 text-sm" aria-label="Extra costs">
          {costs.map((c, i) => (
            <li key={i}>
              {KIND_LABEL[c.kind]}: KES {amount(c.amount)}
              {c.vat_amount && Number(c.vat_amount) !== 0 && ` + VAT KES ${amount(c.vat_amount)}`}
              {c.description && ` · ${c.description}`}
            </li>
          ))}
        </ul>
      )}
      {costed.length > 0 && (
        <ul
          className="flex flex-col gap-1 border-t border-line pt-2 text-sm"
          aria-label="Line costs"
        >
          {costed.map(({ line, cost }) => (
            <li key={line.line_no} data-testid="line-cost">
              <span className="font-semibold">{line.sku_label}</span>: goods KES{" "}
              {amount(cost.goods_value)} + costs KES {amount(cost.charges)}
              {Number(cost.unrecoverable_vat) !== 0 &&
                ` + VAT not claimable KES ${amount(cost.unrecoverable_vat)}`}{" "}
              = KES {amount(cost.landed_value)}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
