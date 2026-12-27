//! Warehouse → Put away (warehouse plan Phase 5, 11.1 step 4): released stock waiting in
//! receiving, quarantine, hold and staging. Choose a lot (some or all of it) or a pallet, ask
//! for bins, then scan or tap the bin it goes to. A pallet may go straight to a dispatch lane.
//! The answer is green with from → to, or red with the reason in plain words.

import clsx from "clsx";
import { useState } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { SelectField } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useCurrentMe } from "../me/MeContext";
import { Loading } from "../products/ProductsShell";
import { formatDate } from "../products/stockLabels";
import { BinPicker, type Chosen } from "./BinPicker";
import {
  PUT_AWAY_ERROR,
  putAwayAccess,
  usePutAway,
  useSuggestBins,
  useWaitingStock,
  zoneWords,
  type PutAwayDone,
  type UnitRef,
  type WaitingStock,
} from "./putAwayApi";
import { beep } from "./scanApi";
import { WarehouseShell } from "./shells";
import { useIdempotencyKey } from "../../lib/idempotency";

export function PutAwayPage() {
  const access = putAwayAccess(useCurrentMe());
  const [site, setSite] = useState(access.sites[0]?.id ?? "");
  return (
    <WarehouseShell tab="put-away" crumbs={[{ label: "Put away" }]} allow={access.sites.length > 0}>
      <div className="flex flex-col gap-5">
        <header className="flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold">Put away</h1>
            <p className="text-sm text-ink-muted">
              Released stock waiting to go to its shelf. Choose a lot or a pallet, then put it in a
              bin.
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
        {site && <PutAwayDesk key={site} site={site} />}
      </div>
    </WarehouseShell>
  );
}

/** What was chosen to put away: some of a lot, or one pallet or case. */
type Pick = { row: WaitingStock; unit: UnitRef | null };

const rowKey = (w: WaitingStock) => `${w.location_id}:${w.batch_id}`;

function PutAwayDesk({ site }: { site: string }) {
  const waiting = useWaitingStock(site);
  const [pick, setPick] = useState<Pick | null>(null);
  const [done, setDone] = useState<PutAwayDone | null>(null);

  if (waiting.isPending) return <Loading />;
  if (waiting.error) return <ErrorNotice error={waiting.error} />;

  return (
    <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_minmax(0,26rem)]">
      <section aria-label="Waiting stock" className="glass flex flex-col gap-3 p-4 sm:p-5">
        <h2 className="text-lg font-bold">Waiting to be put away</h2>
        {done && <DoneAnswer d={done} />}
        {waiting.data.length === 0 && (
          <p className="text-ink-muted">Nothing is waiting. Everything is on its shelf.</p>
        )}
        <ul className="flex flex-col gap-2">
          {waiting.data.map((w) => (
            <WaitingRow
              key={rowKey(w)}
              w={w}
              chosen={pick && rowKey(pick.row) === rowKey(w) ? pick : null}
              onPick={(unit) => {
                setDone(null);
                setPick({ row: w, unit });
              }}
            />
          ))}
        </ul>
      </section>
      {pick && (
        <PutAwayPanel
          key={`${rowKey(pick.row)}:${pick.unit?.id ?? "loose"}`}
          site={site}
          pick={pick}
          onDone={(d) => {
            setPick(null);
            setDone(d);
          }}
          onClose={() => setPick(null)}
        />
      )}
    </div>
  );
}

function WaitingRow({
  w,
  chosen,
  onPick,
}: {
  w: WaitingStock;
  chosen: Pick | null;
  onPick: (unit: UnitRef | null) => void;
}) {
  return (
    <li
      data-testid="waiting-row"
      className={clsx(
        "rounded-card border-2 bg-white p-3",
        chosen ? "border-brand-500" : "border-line",
      )}
    >
      <div className="flex flex-wrap items-start justify-between gap-2">
        <div className="min-w-0">
          <p className="font-semibold">{w.product_name}</p>
          <p className="text-sm text-ink-muted">
            Lot <span className="font-mono">{w.lot_number}</span> · expires{" "}
            {formatDate(w.expires_on)} · at <span className="font-mono">{w.location_code}</span> (
            {zoneWords(w.zone_type)})
          </p>
          <p className="mt-1 text-sm font-semibold">
            {w.quantity} {w.base_unit}
          </p>
        </div>
        <div className="flex flex-wrap gap-1.5 text-xs">
          {w.cold_chain && <span className="chip bg-info-50 px-2 py-0.5">Cold chain</span>}
          {w.controlled && <span className="chip bg-danger-50 px-2 py-0.5">Controlled</span>}
          {w.controlled == null && (
            <span className="chip bg-warning-50 px-2 py-0.5">Controlled? not decided</span>
          )}
        </div>
      </div>
      <div className="mt-2 flex flex-wrap gap-2">
        <button
          type="button"
          className={clsx("btn min-h-12", chosen && !chosen.unit ? "btn-primary" : "btn-secondary")}
          onClick={() => onPick(null)}
          aria-label={`Put away ${w.product_name} lot ${w.lot_number}`}
        >
          Put away loose
        </button>
        {w.units.map((u) => (
          <button
            key={u.id}
            type="button"
            className={clsx(
              "btn min-h-12",
              chosen?.unit?.id === u.id ? "btn-primary" : "btn-secondary",
            )}
            onClick={() => onPick(u)}
          >
            {u.kind === "pallet" ? "Pallet" : "Case"} <span className="font-mono">{u.sscc}</span>
          </button>
        ))}
      </div>
    </li>
  );
}

function PutAwayPanel({
  site,
  pick,
  onDone,
  onClose,
}: {
  site: string;
  pick: Pick;
  onDone: (d: PutAwayDone) => void;
  onClose: () => void;
}) {
  const { row, unit } = pick;
  const [quantity, setQuantity] = useState(String(row.quantity));
  const [toDispatch, setToDispatch] = useState(false);
  const [bin, setBin] = useState<Chosen | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const suggest = useSuggestBins(site);
  const put = usePutAway(site);
  const idem = useIdempotencyKey();

  const goods = () => {
    if (unit) return { from_location_id: row.location_id, handling_unit_id: unit.id };
    const q = Number(quantity);
    if (!Number.isInteger(q) || q < 1 || q > row.quantity) {
      setProblem(`How many: a whole number from 1 to ${row.quantity}.`);
      return null;
    }
    return {
      from_location_id: row.location_id,
      sku_id: row.sku_id,
      batch_id: row.batch_id,
      quantity: q,
    };
  };

  const ask = (dispatch: boolean) => {
    setProblem(null);
    setBin(null);
    put.reset();
    const g = goods();
    if (!g) return;
    setToDispatch(dispatch);
    suggest.mutate({ ...g, to_dispatch: dispatch }, { onError: () => beep(false) });
  };

  const confirm = () => {
    setProblem(null);
    const g = goods();
    if (!g) return;
    if (!bin) {
      setProblem("Scan or choose the bin first.");
      return;
    }
    put.mutate(
      { body: { ...g, to_location_id: bin.id }, idem: idem.key() },
      {
        onSuccess: (d) => {
          beep(true);
          idem.renew();
          onDone(d);
        },
        onError: () => {
          // A refusal ends this try: the next one (another bin) is a new intent.
          beep(false);
          idem.renew();
        },
      },
    );
  };

  return (
    <section aria-label="Put away" className="glass flex flex-col gap-4 p-4 sm:p-5">
      <div className="flex items-start justify-between gap-2">
        <div>
          <h2 className="text-lg font-bold">{row.product_name}</h2>
          <p className="text-sm text-ink-muted">
            {unit ? (
              <>
                Whole {unit.kind} <span className="font-mono">{unit.sscc}</span>
              </>
            ) : (
              <>
                Lot <span className="font-mono">{row.lot_number}</span>, from {row.location_code}
              </>
            )}
          </p>
        </div>
        <button type="button" className="btn btn-ghost min-h-11" onClick={onClose}>
          Close
        </button>
      </div>

      {!unit && (
        <label className="flex flex-col gap-1.5">
          <span className="text-sm font-semibold">How many ({row.base_unit})</span>
          <input
            className="min-h-12 rounded-control border border-line bg-white px-3 text-lg"
            inputMode="numeric"
            value={quantity}
            onChange={(e) => setQuantity(e.target.value)}
          />
          <span className="text-xs text-ink-subtle">All {row.quantity} unless you change it</span>
        </label>
      )}

      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          className="btn btn-primary min-h-12 flex-1"
          onClick={() => ask(false)}
          disabled={suggest.isPending}
        >
          {suggest.isPending && !toDispatch ? <Spinner className="size-5" /> : "Suggest bins"}
        </button>
        {unit && (
          <button
            type="button"
            className="btn btn-secondary min-h-12 flex-1"
            onClick={() => ask(true)}
            disabled={suggest.isPending}
          >
            Straight to a dispatch lane
          </button>
        )}
      </div>

      {suggest.error && <ErrorNotice error={suggest.error} friendly={PUT_AWAY_ERROR} />}
      {suggest.data && (
        <BinPicker
          site={site}
          zone={suggest.data.zone_type}
          bins={suggest.data.bins}
          value={bin}
          onChange={(b) => {
            put.reset();
            setBin(b);
          }}
        />
      )}

      {suggest.data && (
        <button
          type="button"
          className="btn btn-primary min-h-14 text-lg"
          onClick={confirm}
          disabled={put.isPending || !bin}
        >
          {put.isPending ? (
            <Spinner className="size-5" />
          ) : bin ? (
            `Put in ${bin.code}`
          ) : (
            "Choose a bin"
          )}
        </button>
      )}

      <div aria-live="assertive" data-testid="put-away-answer">
        {problem && <p className="text-danger">{problem}</p>}
        {put.error && <ErrorNotice error={put.error} friendly={PUT_AWAY_ERROR} />}
      </div>
    </section>
  );
}

function DoneAnswer({ d }: { d: PutAwayDone }) {
  return (
    <div
      role="status"
      data-testid="put-away-done"
      className="rounded-card border-2 border-success bg-success-50 p-4"
    >
      <p className="text-xl font-bold text-success">Put away</p>
      <p className="mt-1 font-semibold">
        <span className="font-mono">{d.from_code}</span> →{" "}
        <span className="font-mono">{d.to_code}</span> ({zoneWords(d.to_zone_type)})
      </p>
      {d.handling_unit && (
        <p className="text-sm text-ink-muted">
          {d.handling_unit.kind === "pallet" ? "Pallet" : "Case"}{" "}
          <span className="font-mono">{d.handling_unit.sscc}</span>
        </p>
      )}
    </div>
  );
}
