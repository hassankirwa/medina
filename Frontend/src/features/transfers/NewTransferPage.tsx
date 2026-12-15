//! A new stock transfer request (/inventory/transfers/new?branch=&sku=&qty=): stock
//! from the main warehouse to one branch, drafted by someone who may request
//! transfers there. Opened from a product, it starts with that SKU's line.

import { useNavigate } from "@tanstack/react-router";
import { Plus, Search, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import {
  searchable,
  useAllRecords,
  useProductSearch,
  useRecord,
  type Sku,
  type SkuUom,
} from "../products/api";
import { Loading, NoAccess } from "../products/ProductsShell";
import { InventoryShell } from "../inventory/InventoryShell";
import { branchesWith, pickBranch } from "../products/stockAdjust";
import { useCreateTransfer } from "./api";
import { TRANSFER_ERROR } from "./labels";

export interface NewTransferSearch {
  branch?: string;
  sku?: string;
  qty?: number;
}

interface DraftLine {
  sku_id: string;
  label: string;
  stock_code: string;
  base_unit: string;
  unit_code: string;
  quantity: string;
}

const CRUMBS = [{ label: "Transfers", to: "/inventory/transfers" }, { label: "New transfer" }];

export function NewTransferPage({ branch: wanted, sku, qty }: NewTransferSearch) {
  const me = useCurrentMe();
  const branches = branchesWith(me, "transfers.request").filter((b) => b.kind === "branch");
  const [to, setTo] = useState(() => pickBranch(branches, wanted));
  const start = useRecord<Sku>("skus", sku);

  if (branches.length === 0) {
    return (
      <InventoryShell tab="transfers" crumbs={CRUMBS}>
        <NoAccess what="transfer requests" />
      </InventoryShell>
    );
  }
  return (
    <InventoryShell tab="transfers" crumbs={CRUMBS}>
      <div className="mx-auto flex max-w-4xl flex-col gap-5">
        <header>
          <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">New stock transfer</h1>
          <p className="mt-1">
            From the main warehouse to a branch. The main warehouse approves and dispatches it.
          </p>
        </header>
        {sku && start.isPending ? (
          <Loading />
        ) : (
          <TransferForm
            branches={branches}
            to={to}
            setTo={setTo}
            initial={
              start.data
                ? [
                    {
                      sku_id: start.data.id,
                      label: start.data.display_label,
                      stock_code: start.data.stock_code,
                      base_unit: start.data.base_unit,
                      unit_code: "",
                      quantity: qty ? String(qty) : "",
                    },
                  ]
                : []
            }
          />
        )}
      </div>
    </InventoryShell>
  );
}

function TransferForm({
  branches,
  to,
  setTo,
  initial,
}: {
  branches: Array<{ id: string; name: string }>;
  to: string | null;
  setTo: (v: string) => void;
  /** Opened from a product: its SKU is the first line. */
  initial: DraftLine[];
}) {
  const navigate = useNavigate();
  const create = useCreateTransfer();
  const key = useIdempotencyKey();
  const [lines, setLines] = useState<DraftLine[]>(initial);
  const [note, setNote] = useState("");
  const [problem, setProblem] = useState<string | null>(null);

  const set = (i: number, patch: Partial<DraftLine>) =>
    setLines((ls) => ls.map((l, j) => (j === i ? { ...l, ...patch } : l)));

  const save = () => {
    if (!to) return setProblem("Choose the branch the stock goes to.");
    if (lines.length === 0) return setProblem("Add at least one product.");
    for (const l of lines) {
      const n = Number(l.quantity);
      if (!Number.isInteger(n) || n < 1)
        return setProblem(`${l.label}: enter a whole quantity of 1 or more.`);
      if (!l.unit_code) return setProblem(`${l.label}: choose the unit.`);
    }
    setProblem(null);
    create.mutate(
      {
        key: key.key(),
        body: {
          to_branch_id: to,
          note: note.trim() || null,
          lines: lines.map((l) => ({
            sku_id: l.sku_id,
            unit_code: l.unit_code,
            quantity: Number(l.quantity),
          })),
        },
      },
      {
        onSuccess: (t) =>
          void navigate({ to: "/inventory/transfers/$transferId", params: { transferId: t.id } }),
        onError: (err) => err.status >= 400 && err.status < 500 && key.renew(),
      },
    );
  };

  return (
    <>
      <section
        aria-label="Route"
        className="glass flex flex-wrap items-end gap-4 px-5 py-5 sm:px-7"
      >
        <div className="min-w-0">
          <p className="text-xs font-semibold text-ink-subtle">From</p>
          <p className="font-bold">Main warehouse</p>
        </div>
        <span aria-hidden className="pb-1 text-xl text-brand-600">
          →
        </span>
        {branches.length > 1 ? (
          <SelectField
            label="To"
            className="w-full sm:w-64"
            value={to ?? ""}
            options={branches.map((b) => ({ value: b.id, label: b.name }))}
            onChange={setTo}
          />
        ) : (
          <div className="min-w-0">
            <p className="text-xs font-semibold text-ink-subtle">To</p>
            <p className="font-bold">{branches[0]?.name}</p>
          </div>
        )}
      </section>

      <section
        aria-labelledby="lines-heading"
        className="glass flex flex-col gap-4 px-5 py-5 sm:px-7"
      >
        <h2 id="lines-heading" className="text-xl font-bold">
          Products
        </h2>
        {lines.length === 0 && <p className="text-sm">Find a product below to add it.</p>}
        {lines.length > 0 && (
          <ul aria-label="Transfer lines" className="divide-y divide-line">
            {lines.map((l, i) => (
              <li key={l.sku_id} className="flex flex-wrap items-end gap-3 py-3">
                <div className="min-w-0 flex-[1_1_14rem]">
                  <p className="font-semibold break-words">{l.label}</p>
                  <p className="text-xs text-ink-subtle">{l.stock_code}</p>
                </div>
                <Field label="Quantity" className="w-28">
                  {(p) => (
                    <input
                      {...p}
                      inputMode="numeric"
                      className={inputClass}
                      value={l.quantity}
                      aria-label={`Quantity of ${l.label}`}
                      onChange={(e) => set(i, { quantity: e.target.value.replace(/\D/g, "") })}
                    />
                  )}
                </Field>
                <UnitSelect line={l} onChange={(unit_code) => set(i, { unit_code })} />
                <button
                  type="button"
                  className="btn btn-danger-outline"
                  aria-label={`Remove ${l.label}`}
                  onClick={() => setLines((ls) => ls.filter((_, j) => j !== i))}
                >
                  <Trash2 aria-hidden className="size-4" />
                </button>
              </li>
            ))}
          </ul>
        )}
        <AddProduct
          branchId={to}
          taken={lines.map((l) => l.sku_id)}
          onAdd={(l) => setLines((ls) => [...ls, l])}
        />
      </section>

      <section aria-label="Note" className="glass px-5 py-5 sm:px-7">
        <Field label="Note for the main warehouse (optional)">
          {(p) => (
            <textarea
              {...p}
              maxLength={1000}
              className={`${inputClass} min-h-20 py-2`}
              value={note}
              onChange={(e) => setNote(e.target.value)}
            />
          )}
        </Field>
      </section>

      {problem && (
        <p role="alert" className="rounded-control bg-danger-50 px-3 py-2 text-sm text-danger">
          {problem}
        </p>
      )}
      <ErrorNotice error={create.error} friendly={TRANSFER_ERROR} />
      <div className="flex flex-col-reverse gap-3 sm:flex-row sm:justify-end">
        <button
          type="button"
          className="btn btn-outline"
          onClick={() => void navigate({ to: "/inventory/transfers" })}
        >
          Cancel
        </button>
        <button
          type="button"
          className="btn btn-primary"
          disabled={create.isPending}
          onClick={save}
        >
          {create.isPending && <Spinner className="size-5" />}
          Save draft
        </button>
      </div>
    </>
  );
}

/** The SKU's base unit and its approved units, largest first; the largest is the default. */
function UnitSelect({ line, onChange }: { line: DraftLine; onChange: (u: string) => void }) {
  const uoms = useAllRecords<SkuUom>("uoms", { parent_id: line.sku_id });
  const units = (uoms.data ?? [])
    .filter((u) => u.status === "approved")
    .sort((a, b) => b.numerator / b.denominator - a.numerator / a.denominator)
    .map((u) => ({
      value: u.unit_code,
      label: `${u.unit_code} (${u.numerator / u.denominator} ${line.base_unit})`,
    }));
  if (!units.some((u) => u.value === line.base_unit))
    units.push({ value: line.base_unit, label: line.base_unit });
  const first = units[0]?.value;
  useEffect(() => {
    if (!line.unit_code && uoms.data && first) onChange(first);
  }, [line.unit_code, uoms.data, first, onChange]);
  return (
    <SelectField
      label="Unit"
      className="w-44"
      value={line.unit_code}
      options={units}
      onChange={onChange}
    />
  );
}

function AddProduct({
  branchId,
  taken,
  onAdd,
}: {
  branchId: string | null;
  taken: string[];
  onAdd: (l: DraftLine) => void;
}) {
  const [q, setQ] = useState("");
  const results = useProductSearch(q, branchId);
  const skus = (results.data?.items ?? []).flatMap((h) =>
    h.skus.map((s) => ({ ...s, product: h.display_label })),
  );
  return (
    <div className="flex flex-col gap-2 border-t border-line pt-4">
      <div className="relative">
        <Search
          aria-hidden
          className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
        />
        <input
          type="search"
          aria-label="Find a product to transfer"
          className={`${inputClass} pl-9`}
          placeholder="Name or stock code"
          value={q}
          onChange={(e) => setQ(e.target.value)}
        />
      </div>
      {searchable(q) &&
        (results.isPending ? (
          <Loading label="Searching…" />
        ) : results.error ? (
          <ErrorNotice error={results.error} />
        ) : skus.length === 0 ? (
          <p className="text-sm">No approved product matches.</p>
        ) : (
          <ul aria-label="Products to add" className="divide-y divide-line">
            {skus.slice(0, 8).map((s) => (
              <li key={s.id} className="flex min-h-11 items-center justify-between gap-3 py-2">
                <span className="min-w-0 break-words">
                  <span className="font-semibold">{s.display_label}</span>{" "}
                  <span className="text-xs text-ink-subtle">{s.stock_code}</span>
                </span>
                <button
                  type="button"
                  className="btn btn-outline shrink-0"
                  disabled={taken.includes(s.id)}
                  onClick={() => {
                    onAdd({
                      sku_id: s.id,
                      label: s.display_label,
                      stock_code: s.stock_code,
                      base_unit: s.base_unit,
                      unit_code: "",
                      quantity: "",
                    });
                    setQ("");
                  }}
                >
                  <Plus aria-hidden className="size-4" />
                  {taken.includes(s.id) ? "Added" : "Add"}
                </button>
              </li>
            ))}
          </ul>
        ))}
    </div>
  );
}
