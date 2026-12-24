//! Settings → Sites and locations (warehouse plan Phase 2, section 12): a site's zones and
//! bins, the bin generator, labels and signs, retiring bins, old codes, and a lookup box that
//! a keyboard-style scanner can type into.

import { useState, type FormEvent } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { SelectField, TextField, inputClass } from "../../../components/Form";
import { Dialog } from "../../../components/Dialog";
import { Spinner } from "../../../components/Spinner";
import { useCurrentMe } from "../../me/MeContext";
import { workingBranch } from "../../me/access";
import { NoAccess } from "../../products/ProductsShell";
import { SettingsShell } from "../SettingsShell";
import {
  locationSites,
  locationsAccess,
  useAddAlias,
  useDownloadLabels,
  useGenerateBins,
  useHqLayout,
  useLookupLocation,
  useSetBinActive,
  useSiteZones,
  useZoneBins,
  useZoneSign,
  type Bin,
  type BinRange,
  type SiteZones,
  type Zone,
} from "./api";

const ZONE_TYPES = [
  ["receiving", "Receiving"],
  ["quarantine", "Quarantine"],
  ["cold", "Cold room"],
  ["staging", "Staging"],
  ["hold", "On hold"],
  ["returns", "Returns"],
  ["blocked", "Blocked stock"],
  ["dispatch", "Dispatch"],
  ["bulk", "Pallet racks"],
  ["transfer", "Transfer"],
  ["pick", "Pick shelves"],
  ["controlled", "Controlled drugs"],
  ["packing", "Pack and check"],
].map(([value, label]) => ({ value, label }));

function newKey(): string {
  return crypto.randomUUID();
}

function fieldErrors(error: unknown): Record<string, string> {
  const fields = (error as { fields?: { field: string; message: string }[] } | null)?.fields ?? [];
  return Object.fromEntries(fields.map((f) => [f.field, f.message]));
}

function Lookup() {
  const lookup = useLookupLocation();
  const [code, setCode] = useState("");
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (code.trim()) lookup.mutate(code.trim());
  };
  const found = lookup.data;
  return (
    <section
      aria-labelledby="lookup-title"
      className="rounded-card border border-line bg-surface p-4"
    >
      <h2 id="lookup-title" className="text-lg font-bold">
        Find a location
      </h2>
      <form onSubmit={submit} className="mt-2 flex flex-wrap items-end gap-2">
        <TextField
          label="Scan or type a code"
          value={code}
          onChange={setCode}
          placeholder="H2-BULK-A03-2B"
          className="min-w-64 flex-1"
        />
        <button type="submit" className="btn btn-secondary" disabled={lookup.isPending}>
          Find
        </button>
      </form>
      <div aria-live="polite" className="mt-2 text-sm" data-testid="lookup-result">
        {lookup.error && <ErrorNotice error={lookup.error} />}
        {found && (
          <p className={found.location.active ? "text-success" : "text-warning"}>
            <span className="font-mono font-bold">{found.location.code}</span> ·{" "}
            {found.location.name}
            {found.via_alias && <> (old code {found.via_alias})</>}
            {!found.location.active && <> · retired</>}
          </p>
        )}
      </div>
    </section>
  );
}

function ZoneRow({
  zone,
  branchId,
  site,
  canPrint,
  canManage,
  selected,
  onSelect,
}: {
  zone: Zone;
  branchId: string;
  site: SiteZones["site"];
  canPrint: boolean;
  canManage: boolean;
  selected: boolean;
  onSelect: () => void;
}) {
  const download = useDownloadLabels(branchId);
  const sign = useZoneSign(branchId);
  const isBins = zone.zone_code != null;
  return (
    <tr className={selected ? "bg-brand-50" : undefined}>
      <td className="px-4 py-2">
        <button type="button" className="font-mono font-bold underline" onClick={onSelect}>
          {zone.zone}
        </button>
      </td>
      <td className="px-4 py-2">{zone.zone_type_label}</td>
      <td className="px-4 py-2 text-right">{zone.bins}</td>
      <td className="px-4 py-2 text-right">{zone.active}</td>
      <td className="px-4 py-2 text-right">{zone.with_stock}</td>
      <td className="px-4 py-2 text-right whitespace-nowrap">
        {isBins && canPrint && (
          <>
            <button
              type="button"
              className="btn btn-secondary"
              aria-label={`Bin labels for ${zone.zone}`}
              disabled={download.isPending}
              onClick={() => download.mutate({ kind: "labels", zone: zone.zone })}
            >
              Labels
            </button>{" "}
            <button
              type="button"
              className="btn btn-secondary"
              aria-label={`Aisle signs for ${zone.zone}`}
              disabled={download.isPending}
              onClick={() => download.mutate({ kind: "aisle-signs", zone: zone.zone })}
            >
              Aisle signs
            </button>
          </>
        )}
        {isBins && canManage && site.gln && (
          <>
            {" "}
            <button
              type="button"
              className="btn btn-secondary"
              aria-label={`Zone sign for ${zone.zone}`}
              disabled={sign.isPending}
              onClick={() => sign.mutate({ zone: zone.zone, idem: newKey() })}
            >
              Zone sign
            </button>
          </>
        )}
        {(download.error ?? sign.error) && <ErrorNotice error={download.error ?? sign.error} />}
      </td>
    </tr>
  );
}

function BinDialog({
  bin,
  mode,
  onClose,
}: {
  bin: Bin;
  mode: "active" | "alias";
  onClose: () => void;
}) {
  const setActive = useSetBinActive();
  const addAlias = useAddAlias();
  const [reason, setReason] = useState("");
  const [alias, setAlias] = useState("");
  const m = mode === "active" ? setActive : addAlias;
  const errors = fieldErrors(m.error);
  const save = () => {
    if (mode === "active") {
      setActive.mutate(
        { id: bin.id, body: { active: !bin.active, expected_version: bin.version, reason } },
        { onSuccess: onClose },
      );
    } else {
      addAlias.mutate({ id: bin.id, body: { alias, reason } }, { onSuccess: onClose });
    }
  };
  const title =
    mode === "alias"
      ? `Old code for ${bin.code}`
      : `${bin.active ? "Retire" : "Reopen"} ${bin.code}`;
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={title}>
      <div className="flex flex-col gap-3">
        {mode === "alias" ? (
          <>
            <p className="text-sm text-ink-subtle">
              An old label with this code will find {bin.code} when it is scanned. Retire the old
              location first.
            </p>
            <TextField label="Old code" value={alias} onChange={setAlias} error={errors.alias} />
          </>
        ) : (
          <p className="text-sm text-ink-subtle">
            {bin.active
              ? "A retired bin keeps its code for ever and takes no stock. A bin holding stock cannot be retired."
              : "The bin takes stock again."}
          </p>
        )}
        <TextField label="Why" value={reason} onChange={setReason} error={errors.reason} required />
        {m.error && !Object.keys(errors).length && <ErrorNotice error={m.error} />}
        <button type="button" className="btn btn-primary" disabled={m.isPending} onClick={save}>
          Save
        </button>
      </div>
    </Dialog>
  );
}

function ZoneBins({
  branchId,
  zone,
  canManage,
}: {
  branchId: string;
  zone: string;
  canManage: boolean;
}) {
  const [after, setAfter] = useState<string | undefined>();
  const bins = useZoneBins(branchId, zone, after);
  const [editing, setEditing] = useState<{ bin: Bin; mode: "active" | "alias" } | null>(null);
  if (bins.isPending) return <Spinner className="size-6" />;
  if (bins.error) return <ErrorNotice error={bins.error} />;
  return (
    <section aria-labelledby="bins-title">
      <h2 id="bins-title" className="text-lg font-bold">
        {zone}
      </h2>
      <div className="mt-2 overflow-x-auto rounded-card border border-line bg-surface">
        <table className="w-full text-left text-sm" data-testid="zone-bins">
          <caption className="sr-only">Locations of {zone}</caption>
          <thead className="text-ink-subtle">
            <tr>
              {["Code", "Name", "Status", "Old codes", ""].map((h) => (
                <th key={h} scope="col" className="px-4 py-2 font-semibold">
                  {h}
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {bins.data.items.map((b) => (
              <tr key={b.id}>
                <td className="px-4 py-2 font-mono">{b.code}</td>
                <td className="px-4 py-2">{b.name}</td>
                <td className="px-4 py-2">
                  {b.active ? (b.has_stock ? "Holds stock" : "Open") : "Retired"}
                  {b.single_sku && (
                    <span className="block text-xs text-ink-subtle">One product</span>
                  )}
                </td>
                <td className="px-4 py-2 font-mono text-xs">{b.aliases.join(", ")}</td>
                <td className="px-4 py-2 text-right whitespace-nowrap">
                  {canManage && (
                    <>
                      <button
                        type="button"
                        className="btn btn-secondary"
                        aria-label={`${b.active ? "Retire" : "Reopen"} ${b.code}`}
                        onClick={() => setEditing({ bin: b, mode: "active" })}
                      >
                        {b.active ? "Retire" : "Reopen"}
                      </button>{" "}
                      <button
                        type="button"
                        className="btn btn-secondary"
                        aria-label={`Old code for ${b.code}`}
                        onClick={() => setEditing({ bin: b, mode: "alias" })}
                      >
                        Old code
                      </button>
                    </>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      {bins.data.next_cursor && (
        <button
          type="button"
          className="btn btn-secondary mt-2"
          onClick={() => setAfter(bins.data.next_cursor ?? undefined)}
        >
          Next 200
        </button>
      )}
      {editing && (
        <BinDialog bin={editing.bin} mode={editing.mode} onClose={() => setEditing(null)} />
      )}
    </section>
  );
}

const EMPTY_RANGE: BinRange = {
  zone: "",
  zone_type: "pick",
  hall: null,
  aisles: "A",
  bay_from: 1,
  bay_to: 1,
  level_from: 1,
  level_to: 1,
  positions: "A",
  inactive: [],
  single_sku: false,
  max_units: null,
};

function num(v: string): number {
  const n = Number.parseInt(v, 10);
  return Number.isFinite(n) ? n : 0;
}

function Generator({ branchId, isHq }: { branchId: string; isHq: boolean }) {
  const generate = useGenerateBins(branchId);
  const layout = useHqLayout(isHq);
  const [ranges, setRanges] = useState<BinRange[]>([]);
  const [key, setKey] = useState(newKey);
  const errors = fieldErrors(generate.error);
  const set = (i: number, patch: Partial<BinRange>) =>
    setRanges((rs) => rs.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  const run = (dryRun: boolean) =>
    generate.mutate(
      { ranges, dryRun, idem: key },
      { onSuccess: (r) => !r.dry_run && setKey(newKey()) },
    );
  return (
    <section
      aria-labelledby="generator-title"
      className="rounded-card border border-line bg-surface p-4"
    >
      <h2 id="generator-title" className="text-lg font-bold">
        Make bins
      </h2>
      <p className="mt-1 text-sm text-ink-subtle">
        Each range makes every combination of its aisles, bays, levels and positions. Letters I and
        O are never used. Codes already there are left as they are, so you can run it again after
        the racks change.
      </p>
      <div className="mt-3 flex flex-wrap gap-2">
        {isHq && (
          <button
            type="button"
            className="btn btn-secondary"
            disabled={!layout.data}
            onClick={() => layout.data && setRanges(layout.data)}
          >
            Start from the HQ plan
          </button>
        )}
        <button
          type="button"
          className="btn btn-secondary"
          onClick={() => setRanges((rs) => [...rs, { ...EMPTY_RANGE, hall: isHq ? 1 : null }])}
        >
          Add range
        </button>
      </div>
      {ranges.length > 0 && (
        <div className="mt-3 overflow-x-auto">
          <table className="w-full text-left text-sm" data-testid="ranges">
            <caption className="sr-only">Bin ranges</caption>
            <thead className="text-ink-subtle">
              <tr>
                {[
                  ...(isHq ? ["Hall"] : []),
                  "Zone",
                  "Type",
                  "Aisles",
                  "Bays",
                  "Levels",
                  "Positions",
                  "One product",
                  "",
                ].map((h) => (
                  <th key={h} scope="col" className="px-2 py-1 font-semibold">
                    {h}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {ranges.map((r, i) => {
                const cell = (name: string) => errors[`ranges[${i}].${name}`];
                return (
                  <tr key={i} className="align-top">
                    {isHq && (
                      <td className="px-2 py-1">
                        <input
                          aria-label={`Range ${i + 1} hall`}
                          className={`${inputClass} w-14`}
                          inputMode="numeric"
                          value={r.hall ?? ""}
                          onChange={(e) => set(i, { hall: num(e.target.value) || null })}
                        />
                      </td>
                    )}
                    <td className="px-2 py-1">
                      <input
                        aria-label={`Range ${i + 1} zone`}
                        className={`${inputClass} w-20 font-mono uppercase`}
                        value={r.zone}
                        onChange={(e) => set(i, { zone: e.target.value.toUpperCase() })}
                      />
                      {cell("zone") && (
                        <span className="block text-xs text-danger">{cell("zone")}</span>
                      )}
                    </td>
                    <td className="px-2 py-1">
                      <select
                        aria-label={`Range ${i + 1} type`}
                        className={inputClass}
                        value={r.zone_type}
                        onChange={(e) => set(i, { zone_type: e.target.value })}
                      >
                        {ZONE_TYPES.map((t) => (
                          <option key={t.value} value={t.value}>
                            {t.label}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td className="px-2 py-1">
                      <input
                        aria-label={`Range ${i + 1} aisles`}
                        className={`${inputClass} w-20 font-mono uppercase`}
                        value={r.aisles}
                        onChange={(e) => set(i, { aisles: e.target.value.toUpperCase() })}
                      />
                      {cell("aisles") && (
                        <span className="block text-xs text-danger">{cell("aisles")}</span>
                      )}
                    </td>
                    <td className="px-2 py-1 whitespace-nowrap">
                      <input
                        aria-label={`Range ${i + 1} first bay`}
                        className={`${inputClass} w-14`}
                        inputMode="numeric"
                        value={r.bay_from}
                        onChange={(e) => set(i, { bay_from: num(e.target.value) })}
                      />{" "}
                      –{" "}
                      <input
                        aria-label={`Range ${i + 1} last bay`}
                        className={`${inputClass} w-14`}
                        inputMode="numeric"
                        value={r.bay_to}
                        onChange={(e) => set(i, { bay_to: num(e.target.value) })}
                      />
                    </td>
                    <td className="px-2 py-1 whitespace-nowrap">
                      <input
                        aria-label={`Range ${i + 1} first level`}
                        className={`${inputClass} w-12`}
                        inputMode="numeric"
                        value={r.level_from ?? 1}
                        onChange={(e) => set(i, { level_from: num(e.target.value) })}
                      />{" "}
                      –{" "}
                      <input
                        aria-label={`Range ${i + 1} last level`}
                        className={`${inputClass} w-12`}
                        inputMode="numeric"
                        value={r.level_to ?? 1}
                        onChange={(e) => set(i, { level_to: num(e.target.value) })}
                      />
                    </td>
                    <td className="px-2 py-1">
                      <input
                        aria-label={`Range ${i + 1} positions`}
                        className={`${inputClass} w-16 font-mono uppercase`}
                        value={r.positions ?? "A"}
                        onChange={(e) => set(i, { positions: e.target.value.toUpperCase() })}
                      />
                    </td>
                    <td className="px-2 py-1">
                      <input
                        type="checkbox"
                        aria-label={`Range ${i + 1} one product per bin`}
                        className="size-5 accent-brand-600"
                        checked={r.single_sku ?? false}
                        onChange={(e) => set(i, { single_sku: e.target.checked })}
                      />
                    </td>
                    <td className="px-2 py-1">
                      <button
                        type="button"
                        className="btn btn-secondary"
                        aria-label={`Remove range ${i + 1}`}
                        onClick={() => setRanges((rs) => rs.filter((_, j) => j !== i))}
                      >
                        Remove
                      </button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      )}
      {generate.error && <ErrorNotice error={generate.error} />}
      {generate.data && (
        <p className="mt-2 text-sm" role="status" data-testid="generate-result">
          {generate.data.dry_run
            ? `These ranges make ${generate.data.total} bins.`
            : `Made ${generate.data.created} bins; ${generate.data.already_there} were already there.`}
        </p>
      )}
      {ranges.length > 0 && (
        <div className="mt-3 flex gap-2">
          <button
            type="button"
            className="btn btn-secondary"
            disabled={generate.isPending}
            onClick={() => run(true)}
          >
            Check
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={generate.isPending}
            onClick={() => run(false)}
          >
            Make bins
          </button>
        </div>
      )}
    </section>
  );
}

export function SitesLocationsPage() {
  const me = useCurrentMe();
  const sites = locationSites(me);
  const [branchId, setBranchId] = useState<string | null>(
    workingBranch(me)?.id ?? sites[0]?.id ?? null,
  );
  const access = locationsAccess(me, branchId);
  const zones = useSiteZones(branchId, access.read);
  const [zone, setZone] = useState<string | null>(null);
  return (
    <SettingsShell section="locations" crumbs={[{ label: "Sites and locations" }]}>
      {sites.length === 0 ? (
        <NoAccess what="sites and locations" />
      ) : (
        <div className="mx-auto flex max-w-6xl flex-col gap-6">
          <header>
            <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
              Sites and locations
            </h1>
            <p className="mt-1">
              Each site's zones and bins. Bin codes never change: a bin no longer used is retired,
              and an old label can be pointed at the bin that replaced it.
            </p>
          </header>
          <SelectField
            label="Site"
            value={branchId ?? ""}
            onChange={(v) => {
              setBranchId(v);
              setZone(null);
            }}
            options={sites.map((s) => ({ value: s.id, label: s.name }))}
            className="max-w-sm"
          />
          {!access.read ? (
            <NoAccess what="this site's locations" />
          ) : zones.isPending ? (
            <Spinner className="size-6" />
          ) : zones.error ? (
            <ErrorNotice error={zones.error} />
          ) : (
            <>
              <p className="text-sm" data-testid="site-codes">
                {zones.data.site.code_prefix ? (
                  <>
                    Codes start with{" "}
                    <span className="font-mono font-bold">
                      {zones.data.site.kind === "main_warehouse"
                        ? "H1–H9 (the hall)"
                        : zones.data.site.code_prefix}
                    </span>
                    {zones.data.site.gln && <> · GLN {zones.data.site.gln}</>}
                  </>
                ) : (
                  <span className="text-warning">
                    This branch has no three-letter site code yet: set it in Settings, Compliance
                    and codes before making bins.
                  </span>
                )}
              </p>
              <Lookup />
              <div className="overflow-x-auto rounded-card border border-line bg-surface">
                <table className="w-full text-left text-sm" data-testid="zones">
                  <caption className="sr-only">Zones of the site</caption>
                  <thead className="text-ink-subtle">
                    <tr>
                      {["Zone", "Type", "Bins", "Open", "With stock", ""].map((h) => (
                        <th key={h} scope="col" className="px-4 py-2 font-semibold">
                          {h}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-line">
                    {zones.data.zones.map((z) => (
                      <ZoneRow
                        key={z.zone}
                        zone={z}
                        branchId={branchId ?? ""}
                        site={zones.data.site}
                        canPrint={access.print}
                        canManage={access.manage}
                        selected={zone === z.zone}
                        onSelect={() => setZone(z.zone)}
                      />
                    ))}
                  </tbody>
                </table>
              </div>
              {zone && branchId && (
                <ZoneBins key={zone} branchId={branchId} zone={zone} canManage={access.manage} />
              )}
              {access.manage && branchId && zones.data.site.code_prefix && (
                <Generator
                  key={branchId}
                  branchId={branchId}
                  isHq={zones.data.site.kind === "main_warehouse"}
                />
              )}
            </>
          )}
        </div>
      )}
    </SettingsShell>
  );
}
