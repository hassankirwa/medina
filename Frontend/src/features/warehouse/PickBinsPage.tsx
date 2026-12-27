//! Warehouse → Pick bins (warehouse plan Phase 5, 11.5): each pick bin's product and its
//! minimum and maximum. When a bin falls below its minimum Medina raises a refill task.
//! Only for people who manage bins at the site (`warehouse.bins.manage`).

import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { SelectField, TextField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { SkuSearch, type PickedSku } from "../procurement/SkuPicker";
import { Loading } from "../products/ProductsShell";
import type { LocationLookup } from "../settings/locations/api";
import { LocationField } from "./LocationField";
import {
  PUT_AWAY_ERROR,
  putAwayAccess,
  usePickBinSettings,
  useSetPickBin,
  type PickBinSetting,
} from "./putAwayApi";
import { WarehouseShell } from "./shells";

export function PickBinsPage() {
  const access = putAwayAccess(useCurrentMe());
  const [site, setSite] = useState(access.binSites[0]?.id ?? "");
  return (
    <WarehouseShell
      tab="pick-bins"
      crumbs={[{ label: "Pick bins" }]}
      allow={access.binSites.length > 0}
    >
      <div className="flex flex-col gap-5">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold">Pick bin minimum and maximum</h1>
            <p className="text-sm text-ink-muted">
              When a pick bin falls below its minimum, Medina asks for a refill up to its maximum.
            </p>
          </div>
          {access.binSites.length > 1 && (
            <SelectField
              label="Site"
              value={site}
              onChange={setSite}
              options={access.binSites.map((s) => ({ value: s.id, label: s.name }))}
              className="min-w-56"
            />
          )}
        </header>
        {site && <PickBins key={site} site={site} />}
      </div>
    </WarehouseShell>
  );
}

function PickBins({ site }: { site: string }) {
  const settings = usePickBinSettings(site);
  const [editing, setEditing] = useState<PickBinSetting | "new" | null>(null);
  return (
    <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,24rem)]">
      <section aria-label="Pick bins" className="glass flex flex-col gap-3 p-4 sm:p-5">
        <div className="flex items-center justify-between gap-2">
          <h2 className="text-lg font-bold">Pick bins with a minimum</h2>
          <button
            type="button"
            className="btn btn-primary min-h-11"
            onClick={() => setEditing("new")}
          >
            Set a pick bin
          </button>
        </div>
        {settings.isPending && <Loading />}
        {settings.error && <ErrorNotice error={settings.error} friendly={PUT_AWAY_ERROR} />}
        {settings.data?.length === 0 && <p className="text-ink-muted">No pick bin is set yet.</p>}
        {settings.data && settings.data.length > 0 && (
          <div className="overflow-x-auto">
            <table aria-label="Pick bin settings" className="w-full text-sm">
              <thead className="text-left text-ink-muted">
                <tr>
                  <th className="py-2 pr-3">Bin</th>
                  <th className="py-2 pr-3">Product</th>
                  <th className="py-2 pr-3 text-right">Min</th>
                  <th className="py-2 pr-3 text-right">Max</th>
                  <th className="py-2 pr-3 text-right">On hand</th>
                  <th className="py-2" />
                </tr>
              </thead>
              <tbody className="divide-y divide-line">
                {settings.data.map((s) => (
                  <tr key={s.location_id} data-testid="pick-bin-row">
                    <td className="py-2 pr-3 font-mono font-semibold">{s.location_code}</td>
                    <td className="py-2 pr-3">
                      {s.product_name}
                      <span className="block text-xs text-ink-subtle">{s.sku_code}</span>
                    </td>
                    <td className="py-2 pr-3 text-right">{s.min_units}</td>
                    <td className="py-2 pr-3 text-right">{s.max_units}</td>
                    <td className="py-2 pr-3 text-right">
                      {s.on_hand} {s.base_unit}
                      {s.on_hand < s.min_units && (
                        <span className="chip ml-2 bg-warning-50 px-2 py-0.5 text-xs text-warning">
                          {s.open_task_id ? (
                            <Link
                              to="/warehouse/tasks/$taskId"
                              params={{ taskId: s.open_task_id }}
                              className="link"
                            >
                              Low · refill
                            </Link>
                          ) : (
                            "Low"
                          )}
                        </span>
                      )}
                    </td>
                    <td className="py-2 text-right">
                      <button
                        type="button"
                        className="btn btn-secondary min-h-11"
                        onClick={() => setEditing(s)}
                        aria-label={`Change ${s.location_code}`}
                      >
                        Change
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
      {editing && (
        <SettingForm
          key={editing === "new" ? "new" : editing.location_id}
          site={site}
          current={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
        />
      )}
    </div>
  );
}

function SettingForm({
  site,
  current,
  onClose,
}: {
  site: string;
  current: PickBinSetting | null;
  onClose: () => void;
}) {
  const save = useSetPickBin(site);
  const idem = useIdempotencyKey();
  const [bin, setBin] = useState<LocationLookup | null>(null);
  const [sku, setSku] = useState<PickedSku | null>(
    current
      ? { id: current.sku_id, label: current.product_name, stockCode: current.sku_code }
      : null,
  );
  const [min, setMin] = useState(current ? String(current.min_units) : "");
  const [max, setMax] = useState(current ? String(current.max_units) : "");
  const [problem, setProblem] = useState<string | null>(null);

  const submit = () => {
    setProblem(null);
    const locationId = current?.location_id ?? bin?.location.id;
    const lo = Number(min);
    const hi = Number(max);
    if (!locationId) return setProblem("Scan or type the pick bin first.");
    if (!sku) return setProblem("Choose the product kept in this bin.");
    if (!Number.isInteger(lo) || lo < 0 || min.trim() === "")
      return setProblem("Minimum: a whole number, 0 or more.");
    if (!Number.isInteger(hi) || hi <= lo) return setProblem("Maximum: more than the minimum.");
    save.mutate(
      {
        locationId,
        body: {
          sku_id: sku.id,
          min_units: lo,
          max_units: hi,
          expected_version: current?.version ?? null,
        },
        idem: idem.key(),
      },
      {
        onSuccess: () => {
          idem.renew();
          onClose();
        },
        onError: () => idem.renew(),
      },
    );
  };

  return (
    <section aria-label="Set a pick bin" className="glass flex flex-col gap-4 p-4 sm:p-5">
      <div className="flex items-start justify-between gap-2">
        <h2 className="text-lg font-bold">
          {current ? `Change ${current.location_code}` : "Set a pick bin"}
        </h2>
        <button type="button" className="btn btn-ghost min-h-11" onClick={onClose}>
          Close
        </button>
      </div>
      {!current && <LocationField label="Pick bin" site={site} value={bin} onChange={setBin} />}
      {sku ? (
        <div className="flex items-center justify-between gap-2 rounded-control border border-line bg-white px-3 py-2">
          <span>
            <span className="block font-semibold">{sku.label}</span>
            <span className="text-xs text-ink-subtle">{sku.stockCode}</span>
          </span>
          <button type="button" className="btn btn-ghost min-h-11" onClick={() => setSku(null)}>
            Change product
          </button>
        </div>
      ) : (
        <SkuSearch onPick={setSku} />
      )}
      <div className="grid grid-cols-2 gap-3">
        <TextField label="Minimum" value={min} onChange={setMin} inputMode="numeric" />
        <TextField label="Maximum" value={max} onChange={setMax} inputMode="numeric" />
      </div>
      <p className="text-xs text-ink-subtle">In the product's smallest unit (tablets, capsules).</p>
      <button
        type="button"
        className="btn btn-primary min-h-12"
        onClick={submit}
        disabled={save.isPending}
      >
        {save.isPending ? <Spinner className="size-5" /> : "Save"}
      </button>
      {problem && (
        <p role="alert" className="text-sm text-danger">
          {problem}
        </p>
      )}
      <ErrorNotice error={save.error} friendly={PUT_AWAY_ERROR} />
    </section>
  );
}
