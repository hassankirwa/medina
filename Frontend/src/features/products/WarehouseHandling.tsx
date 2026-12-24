//! Product detail → Warehouse handling (warehouse plan Phase 3): the pharmacist's flags
//! (controlled, look-alike group, slow mover, storage limits) and each SKU's pack, case and
//! pallet with their GTINs. Medina never fills in temperature limits: they are typed from the
//! manufacturer's label.

import { useState, type FormEvent } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CheckboxField, SelectField, TextField } from "../../components/Form";
import { useCurrentMe } from "../me/MeContext";
import {
  celsius,
  handlingAccess,
  tenthsOf,
  usePackLevels,
  useProductHandling,
  useSaveHandling,
  useSavePackLevels,
  type PackLevels,
  type ProductHandling,
} from "../warehouse/scanApi";
import type { Sku } from "./api";
import { Panel } from "./panels";

const newKey = () =>
  typeof crypto !== "undefined" && "randomUUID" in crypto
    ? crypto.randomUUID()
    : `${Date.now()}-${Math.random()}`;

export function WarehouseHandling({ productId, skus }: { productId: string; skus: Sku[] }) {
  const access = handlingAccess(useCurrentMe());
  const handling = useProductHandling(productId, access.read);
  const [editing, setEditing] = useState(false);
  if (!access.read) return null;
  const h = handling.data;
  return (
    <Panel
      title="Warehouse handling"
      action={
        access.flag && h ? (
          <button type="button" className="btn btn-secondary" onClick={() => setEditing(true)}>
            Edit flags
          </button>
        ) : undefined
      }
    >
      {handling.error && <ErrorNotice error={handling.error} />}
      {h && (
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 text-sm">
          <dt className="text-ink-muted">Controlled</dt>
          <dd data-testid="controlled">
            {h.is_controlled === null || h.is_controlled === undefined
              ? "Not decided yet"
              : h.is_controlled
                ? "Yes"
                : "No"}
          </dd>
          <dt className="text-ink-muted">Cold chain</dt>
          <dd>{h.cold_chain ? "Yes (from the profile)" : "No"}</dd>
          <dt className="text-ink-muted">Storage</dt>
          <dd>
            {h.storage_min_tenths_c === null || h.storage_min_tenths_c === undefined
              ? "No limits recorded"
              : `${celsius(h.storage_min_tenths_c)} to ${celsius(h.storage_max_tenths_c)}`}
          </dd>
          <dt className="text-ink-muted">Look-alike group</dt>
          <dd>
            {h.lookalike_group ?? "None"}
            {h.lookalikes.length > 0 && (
              <span className="text-ink-muted">
                {" "}
                · also {h.lookalikes.map((l) => l.name).join(", ")}
              </span>
            )}
          </dd>
          <dt className="text-ink-muted">Slow mover</dt>
          <dd>{h.slow_mover ? "Yes" : "No"}</dd>
        </dl>
      )}
      {skus.length > 0 && (
        <div className="mt-4 flex flex-col gap-3">
          <h3 className="font-semibold">Pack levels</h3>
          {skus.map((s) => (
            <SkuLevels key={s.id} sku={s} titled={skus.length > 1} canEdit={access.packLevels} />
          ))}
        </div>
      )}
      {editing && h && (
        <HandlingDialog productId={productId} current={h} onClose={() => setEditing(false)} />
      )}
    </Panel>
  );
}

function SkuLevels({ sku, titled, canEdit }: { sku: Sku; titled: boolean; canEdit: boolean }) {
  const levels = usePackLevels(sku.id);
  const [editing, setEditing] = useState(false);
  const l = levels.data;
  return (
    <div className="rounded-card border border-line p-3 text-sm">
      <div className="flex flex-wrap items-center justify-between gap-2">
        {titled && <p className="font-semibold">{sku.display_label}</p>}
        {canEdit && l && (
          <button type="button" className="btn btn-secondary" onClick={() => setEditing(true)}>
            Set levels
          </button>
        )}
      </div>
      {levels.error && <ErrorNotice error={levels.error} />}
      {l && (
        <table className="mt-1 w-full">
          <tbody>
            {(
              [
                ["Pack", l.pack],
                ["Case", l.case],
                ["Pallet", l.pallet],
              ] as const
            ).map(([name, level]) => (
              <tr key={name}>
                <td className="py-0.5 pr-3 text-ink-muted">{name}</td>
                <td className="py-0.5 pr-3">{level ? level.unit_code : "Not set"}</td>
                <td className="py-0.5 pr-3">
                  {level && name !== "Pack" && level.packs ? `${level.packs} packs` : ""}
                </td>
                <td className="py-0.5 font-mono">{level?.gtin ?? (level ? "No GTIN" : "")}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {editing && l && <LevelsDialog sku={sku} current={l} onClose={() => setEditing(false)} />}
    </div>
  );
}

function LevelsDialog({
  sku,
  current,
  onClose,
}: {
  sku: Sku;
  current: PackLevels;
  onClose: () => void;
}) {
  const save = useSavePackLevels(sku.id);
  const [pack, setPack] = useState(current.pack?.unit_code ?? "");
  const [kase, setCase] = useState(current.case?.unit_code ?? "");
  const [pallet, setPallet] = useState(current.pallet?.unit_code ?? "");
  const [idem] = useState(newKey);
  const units = current.units.map((u) => ({ value: u, label: u }));
  const none = [{ value: "", label: "None" }, ...units];
  const submit = (e: FormEvent) => {
    e.preventDefault();
    save.mutate(
      {
        idem,
        body: {
          expected_version: current.version,
          pack_unit: pack,
          case_unit: kase || null,
          pallet_unit: pallet || null,
        },
      },
      { onSuccess: onClose },
    );
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="Pack levels">
      <form onSubmit={submit} className="flex flex-col gap-3">
        <SelectField label="Pack" value={pack} onChange={setPack} options={units} />
        <SelectField label="Case" value={kase} onChange={setCase} options={none} />
        <SelectField label="Pallet" value={pallet} onChange={setPallet} options={none} />
        {save.error && <ErrorNotice error={save.error} />}
        <div className="flex justify-end gap-2">
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={!pack || save.isPending}>
            Save
          </button>
        </div>
      </form>
    </Dialog>
  );
}

const CONTROLLED = [
  { value: "", label: "Not decided yet" },
  { value: "yes", label: "Yes, controlled" },
  { value: "no", label: "No" },
];

function HandlingDialog({
  productId,
  current,
  onClose,
}: {
  productId: string;
  current: ProductHandling;
  onClose: () => void;
}) {
  const save = useSaveHandling(productId);
  const [controlled, setControlled] = useState(
    current.is_controlled === true ? "yes" : current.is_controlled === false ? "no" : "",
  );
  const fmt = (t: number | null | undefined) =>
    t === null || t === undefined ? "" : (t / 10).toFixed(1);
  const [min, setMin] = useState(fmt(current.storage_min_tenths_c));
  const [max, setMax] = useState(fmt(current.storage_max_tenths_c));
  const [group, setGroup] = useState(current.lookalike_group ?? "");
  const [slow, setSlow] = useState(current.slow_mover);
  const [idem] = useState(newKey);
  const minT = tenthsOf(min);
  const maxT = tenthsOf(max);
  const bad = (t: number | null) => t !== null && Number.isNaN(t);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (bad(minT) || bad(maxT)) return;
    save.mutate(
      {
        idem,
        body: {
          expected_version: current.version,
          is_controlled: controlled === "" ? null : controlled === "yes",
          storage_min_tenths_c: minT,
          storage_max_tenths_c: maxT,
          lookalike_group: group.trim() || null,
          slow_mover: slow,
        },
      },
      { onSuccess: onClose },
    );
  };
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title="Warehouse flags"
      description="Type the storage limits from the manufacturer's label."
    >
      <form onSubmit={submit} className="flex flex-col gap-3">
        <SelectField
          label="Controlled"
          value={controlled}
          onChange={setControlled}
          options={CONTROLLED}
        />
        <div className="grid grid-cols-2 gap-3">
          <TextField
            label="Lowest °C"
            value={min}
            onChange={setMin}
            inputMode="decimal"
            error={bad(minT) ? "A number such as 2 or 2.5" : undefined}
          />
          <TextField
            label="Highest °C"
            value={max}
            onChange={setMax}
            inputMode="decimal"
            error={bad(maxT) ? "A number such as 8 or 25" : undefined}
          />
        </div>
        <TextField
          label="Look-alike group"
          value={group}
          onChange={setGroup}
          hint="Products with the same group name are never placed side by side"
        />
        <CheckboxField label="Slow mover" checked={slow} onChange={setSlow} />
        {save.error && <ErrorNotice error={save.error} />}
        <div className="flex justify-end gap-2">
          <button type="button" className="btn btn-secondary" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={save.isPending}>
            Save
          </button>
        </div>
      </form>
    </Dialog>
  );
}
