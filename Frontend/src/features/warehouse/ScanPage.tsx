//! Warehouse → Scan and do (warehouse plan Phase 3, section 12): one scan box that shows what
//! a code is, and moves a scanned lot between two locations of the site. Every scan gives an
//! answer people can see and hear: green and a high tone when accepted, red with the reason
//! and a low tone when refused. A scanner that types like a keyboard works with no extra
//! software: it types the code and presses Enter.

import clsx from "clsx";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { SelectField, TextField, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useCurrentMe } from "../me/MeContext";
import { useLookupLocation, type LocationLookup } from "../settings/locations/api";
import { WarehouseShell } from "./shells";
import { beep, scanAccess, useRecentScans, useRecordScan, type ScanResult } from "./scanApi";

type Mode = "identify" | "move";

const newKey = () =>
  typeof crypto !== "undefined" && "randomUUID" in crypto
    ? crypto.randomUUID()
    : `${Date.now()}-${Math.random()}`;

export function ScanPage() {
  const me = useCurrentMe();
  const access = scanAccess(me);
  const [site, setSite] = useState<string>(access.sites[0]?.id ?? "");
  return (
    <WarehouseShell tab="scan" crumbs={[{ label: "Scan and do" }]} allow={access.sites.length > 0}>
      <div className="flex flex-col gap-5">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold">Scan and do</h1>
            <p className="text-sm text-ink-muted">
              Scan a pack, a pallet or a location. A code that will not scan can be typed.
            </p>
          </div>
          {access.sites.length > 1 && (
            <SelectField
              label="Site"
              value={site}
              onChange={setSite}
              options={access.sites.map((s) => ({ value: s.id, label: s.name }))}
              className="min-w-56"
            />
          )}
        </header>
        {site && <ScanDesk key={site} site={site} canMove={access.move(site)} />}
      </div>
    </WarehouseShell>
  );
}

function ScanDesk({ site, canMove }: { site: string; canMove: boolean }) {
  const [mode, setMode] = useState<Mode>("identify");
  const [raw, setRaw] = useState("");
  const [typed, setTyped] = useState(false);
  const [from, setFrom] = useState<LocationLookup | null>(null);
  const [to, setTo] = useState<LocationLookup | null>(null);
  const [quantity, setQuantity] = useState("1");
  const [problem, setProblem] = useState<string | null>(null);
  const record = useRecordScan();
  const recent = useRecentScans(site);
  const box = useRef<HTMLInputElement>(null);

  useEffect(() => {
    box.current?.focus();
  }, [mode, record.data]);

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const code = raw.trim();
    if (!code) return;
    setProblem(null);
    const body =
      mode === "identify"
        ? { branch_id: site, action: "identify" as const, raw: code, entry: entry(typed) }
        : moveBody();
    if (!body) return;
    record.mutate(
      { body, idem: newKey() },
      {
        onSuccess: (r) => {
          beep(r.accepted);
          setRaw("");
          setTyped(false);
        },
        onError: () => beep(false),
      },
    );
  };

  const moveBody = () => {
    const q = Number(quantity);
    if (!from || !to) {
      setProblem("Scan the location the stock leaves and the one it goes to first.");
      return null;
    }
    if (!Number.isInteger(q) || q < 1) {
      setProblem("How many: a whole number above 0.");
      return null;
    }
    return {
      branch_id: site,
      action: "move" as const,
      raw: raw.trim(),
      entry: entry(typed),
      from_location_id: from.location.id,
      to_location_id: to.location.id,
      quantity: q,
    };
  };

  return (
    <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,22rem)]">
      <section aria-label="Scan" className="glass flex flex-col gap-4 p-4 sm:p-5">
        <div role="radiogroup" aria-label="What to do" className="flex gap-2">
          <ModeButton on={mode === "identify"} onClick={() => setMode("identify")}>
            What is this?
          </ModeButton>
          <ModeButton
            on={mode === "move"}
            onClick={() => setMode("move")}
            disabled={!canMove}
            title={canMove ? undefined : "Moving stock needs the move permission at this site"}
          >
            Move stock
          </ModeButton>
        </div>

        {mode === "move" && (
          <div className="grid gap-3 sm:grid-cols-[1fr_1fr_8rem]">
            <LocationField label="From location" site={site} value={from} onChange={setFrom} />
            <LocationField label="To location" site={site} value={to} onChange={setTo} />
            <TextField
              label="How many"
              value={quantity}
              onChange={setQuantity}
              inputMode="numeric"
              hint="Of the scanned unit"
            />
          </div>
        )}

        <form onSubmit={submit} className="flex flex-col gap-2">
          <label htmlFor="scan-box" className="font-semibold">
            {mode === "move" ? "Scan the pack to move" : "Scan a code"}
          </label>
          <div className="flex gap-2">
            <input
              id="scan-box"
              ref={box}
              value={raw}
              onChange={(e) => setRaw(e.target.value)}
              autoComplete="off"
              spellCheck={false}
              className={clsx(inputClass, "min-h-14 flex-1 font-mono text-lg")}
              placeholder="(01)09521234001010(17)271130(10)LOT1"
            />
            <button
              type="submit"
              className="btn btn-primary min-h-14 px-6"
              disabled={record.isPending}
            >
              {record.isPending ? (
                <Spinner className="size-5" />
              ) : mode === "move" ? (
                "Move"
              ) : (
                "Check"
              )}
            </button>
          </div>
          <label className="flex items-center gap-2 text-sm text-ink-muted">
            <input type="checkbox" checked={typed} onChange={(e) => setTyped(e.target.checked)} />I
            typed this code (it would not scan)
          </label>
        </form>

        <div aria-live="assertive" data-testid="scan-answer">
          {problem && <p className="text-danger">{problem}</p>}
          {record.error && <ErrorNotice error={record.error} />}
          {record.data && <Answer r={record.data} />}
        </div>
      </section>

      <section aria-label="Recent scans" className="glass p-4 sm:p-5">
        <h2 className="mb-2 text-lg font-bold">Recent scans</h2>
        {recent.isPending && <Spinner className="size-5" />}
        {recent.error && <ErrorNotice error={recent.error} />}
        <ul className="flex flex-col gap-1.5 text-sm">
          {(recent.data ?? []).map((s) => (
            <li key={s.id} className="flex items-start gap-2">
              <span
                aria-label={s.accepted ? "accepted" : "refused"}
                className={clsx(
                  "mt-1.5 size-2.5 shrink-0 rounded-full",
                  s.accepted ? "bg-success" : "bg-danger",
                )}
              />
              <span className="min-w-0">
                <span className="font-semibold">{describe(s)}</span>
                {s.refusal && <span className="block text-ink-muted">{s.refusal.message}</span>}
              </span>
            </li>
          ))}
          {recent.data?.length === 0 && <li className="text-ink-muted">No scans here yet.</li>}
        </ul>
      </section>
    </div>
  );
}

const entry = (typed: boolean) => (typed ? ("typed" as const) : ("scanned" as const));

function ModeButton({
  on,
  children,
  ...rest
}: {
  on: boolean;
  children: string;
  onClick: () => void;
  disabled?: boolean;
  title?: string;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={on}
      className={clsx("btn min-h-12 flex-1", on ? "btn-primary" : "btn-secondary")}
      {...rest}
    >
      {children}
    </button>
  );
}

function LocationField({
  label,
  site,
  value,
  onChange,
}: {
  label: string;
  site: string;
  value: LocationLookup | null;
  onChange: (l: LocationLookup | null) => void;
}) {
  const [code, setCode] = useState("");
  const lookup = useLookupLocation();
  const find = () => {
    const c = code.trim();
    if (!c) return;
    lookup.mutate(c, {
      onSuccess: (l) => {
        if (l.location.branch_id !== site) {
          beep(false);
          onChange(null);
          return;
        }
        onChange(l);
        setCode(l.location.code);
      },
      onError: () => {
        beep(false);
        onChange(null);
      },
    });
  };
  const elsewhere = lookup.data && lookup.data.location.branch_id !== site;
  return (
    <div onKeyDown={(e) => e.key === "Enter" && (e.preventDefault(), find())}>
      <TextField
        label={label}
        value={code}
        onChange={(v) => {
          setCode(v);
          if (value) onChange(null);
        }}
        placeholder="Scan the bin label"
        error={
          elsewhere
            ? "That location belongs to another site"
            : lookup.error
              ? "No location has that code"
              : undefined
        }
        hint={value ? `✓ ${value.location.name}` : "Scan, then Enter"}
      />
    </div>
  );
}

function describe(s: ScanResult): string {
  if (s.sku) return `${s.sku.label}${s.lot ? ` · lot ${s.lot}` : ""}`;
  if (s.location) return `Location ${s.location.code}`;
  if (s.sscc) return `Pallet ${s.sscc}`;
  return "Unknown code";
}

function Answer({ r }: { r: ScanResult }) {
  return (
    <div
      role="status"
      className={clsx(
        "rounded-card border-2 p-4",
        r.accepted ? "border-success bg-success-50" : "border-danger bg-danger-50",
      )}
    >
      <p className={clsx("text-xl font-bold", r.accepted ? "text-success" : "text-danger")}>
        {r.accepted ? (r.posting_id ? "Moved" : "Accepted") : "Refused"}
      </p>
      {r.refusal && <p className="mt-1 font-semibold">{r.refusal.message}</p>}
      <dl className="mt-3 grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-sm">
        {r.sku && (
          <>
            <dt className="text-ink-muted">Product</dt>
            <dd className="font-semibold">
              {r.sku.label} <span className="text-ink-muted">({r.sku.unit_code})</span>
            </dd>
          </>
        )}
        {r.gtin && <Row k="GTIN" v={r.gtin} mono />}
        {r.lot && <Row k="Lot" v={r.lot} mono />}
        {r.expires_on && <Row k="Expiry" v={r.expires_on} />}
        {r.serial && <Row k="Serial" v={r.serial} mono />}
        {r.sscc && <Row k="SSCC" v={r.sscc} mono />}
        {r.location && (
          <Row
            k="Location"
            v={`${r.location.code}${r.location.via_alias ? ` (old code ${r.location.via_alias})` : ""}`}
            mono
          />
        )}
      </dl>
      {r.sku && (
        <div className="mt-3 flex flex-wrap gap-2 text-xs">
          {r.sku.is_controlled && <span className="chip bg-danger-50 px-2 py-0.5">Controlled</span>}
          {r.sku.cold_chain && <span className="chip bg-info-50 px-2 py-0.5">Cold chain</span>}
          {r.sku.lookalike_group && (
            <span className="chip bg-warning-50 px-2 py-0.5">
              Look-alike: {r.sku.lookalike_group}
            </span>
          )}
          {r.sku.is_controlled === null && (
            <span className="chip bg-surface px-2 py-0.5">Controlled? not decided</span>
          )}
        </div>
      )}
      {r.entry === "typed" && <p className="mt-2 text-xs text-ink-muted">Recorded as typed.</p>}
    </div>
  );
}

function Row({ k, v, mono }: { k: string; v: string; mono?: boolean }) {
  return (
    <>
      <dt className="text-ink-muted">{k}</dt>
      <dd className={clsx(mono && "font-mono")}>{v}</dd>
    </>
  );
}
