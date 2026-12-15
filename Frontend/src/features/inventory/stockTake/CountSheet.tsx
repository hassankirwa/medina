//! The count sheet while counting: scan or type a lot to jump to its line, count each line
//! in any unit of its pack or press "None found", add stock that is not on the sheet, and
//! submit once every line has a count. Counters count blind: the expected quantity shows
//! only to reviewers, after a line is saved.

import clsx from "clsx";
import { AlertTriangle, PackagePlus, ScanLine, Send } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ErrorNotice } from "../../../components/ErrorNotice";
import { Spinner } from "../../../components/Spinner";
import { useIdempotencyKey } from "../../../lib/idempotency";
import { useCurrentMe } from "../../me/MeContext";
import { formatDateTime, formatQty } from "../../products/labels";
import { useSaveLine, useSubmitCount, type CountLine, type StockCount } from "./api";
import { FoundStockDialog } from "./FoundStockDialog";
import {
  COUNT_ERROR,
  counted,
  linesForLot,
  parseCount,
  sameCounter,
  sheetLines,
  uncounted,
  type SheetFilter,
  enteredText,
} from "./labels";
import { LineInfo, UnitSelect, Variance } from "./parts";

const SHOW = 100;

export function CountSheet({ c, editable }: { c: StockCount; editable: boolean }) {
  const open = uncounted(c.lines).length;
  const [filter, setFilter] = useState<SheetFilter>(open > 0 && editable ? "uncounted" : "all");
  const [active, setActive] = useState<string | null>(null);
  const [show, setShow] = useState(SHOW);
  const [scan, setScan] = useState("");
  const [scanNote, setScanNote] = useState<{ text: string; lot?: string } | null>(null);
  const [found, setFound] = useState<{ lot?: string } | null>(null);
  const lines = sheetLines(c.lines, filter);

  // The line just opened scrolls into view (a scan may jump far down the sheet).
  useEffect(() => {
    if (active) document.getElementById(`line-${active}`)?.scrollIntoView?.({ block: "center" });
  }, [active]);

  const onScan = () => {
    const typed = scan.trim();
    if (!typed) return;
    const matches = linesForLot(c.lines, typed);
    setScan("");
    if (matches.length === 0) {
      setScanNote({
        text: `Lot ${typed.toUpperCase()} is not on this sheet. If it is here, add it as found stock.`,
        lot: typed.toUpperCase(),
      });
      return;
    }
    const first = matches[0]!;
    setFilter("all");
    setShow(Math.max(SHOW, c.lines.length));
    setActive(editable ? first.id : null);
    setScanNote({
      text:
        matches.length > 1
          ? `Lot ${first.lot_number} is on ${matches.length} lines (other places or states). Line ${first.line_no} is open; check the others too.`
          : `Lot ${first.lot_number}: line ${first.line_no}, ${first.location_code}.`,
    });
  };

  /** After a save: the next line without a count, in sheet order. */
  const next = (after: CountLine) => {
    const rest = sheetLines(c.lines, "all").filter((l) => l.id !== after.id && !counted(l));
    const later = rest.find((l) => l.line_no > after.line_no) ?? rest[0];
    setActive(later?.id ?? null);
  };

  const filters: Array<[SheetFilter, string]> = [
    ["uncounted", `Not counted (${formatQty(open)})`],
    ["counted", `Counted (${formatQty(c.lines.length - open)})`],
    ["all", `All lines (${formatQty(c.lines.length)})`],
  ];

  return (
    <section aria-labelledby="sheet-heading" className="flex flex-col gap-4">
      <div className="glass flex flex-col gap-3 px-4 py-4 sm:px-5">
        <h2 id="sheet-heading" className="text-xl font-bold">
          Count sheet
        </h2>
        {editable && (
          <form
            className="flex flex-col gap-2 lg:flex-row lg:items-end"
            onSubmit={(e) => {
              e.preventDefault();
              onScan();
            }}
          >
            <label
              htmlFor="count-scan"
              className="flex min-w-0 flex-col gap-1 text-sm font-semibold text-ink lg:flex-[1_1_20rem]"
            >
              <span className="flex items-center gap-1.5">
                <ScanLine aria-hidden className="size-4 text-brand-600" /> Scan or type a lot
              </span>
              <input
                id="count-scan"
                value={scan}
                onChange={(e) => setScan(e.target.value)}
                placeholder="Lot number"
                autoComplete="off"
                className="min-h-11 rounded-control border border-line bg-white px-3 font-normal"
              />
            </label>
            <div className="flex gap-2">
              <button type="submit" className="btn btn-outline flex-1 lg:flex-none">
                Find line
              </button>
              <button
                type="button"
                className="btn btn-outline flex-1 lg:flex-none"
                onClick={() => setFound({})}
              >
                <PackagePlus aria-hidden className="size-4" /> Add found stock
              </button>
            </div>
          </form>
        )}
        {scanNote && (
          <p role="status" className="flex flex-wrap items-center gap-2 text-sm">
            {scanNote.text}
            {scanNote.lot && editable && (
              <button
                type="button"
                className="link"
                onClick={() => setFound({ lot: scanNote.lot })}
              >
                Add as found stock
              </button>
            )}
          </p>
        )}
        <div role="group" aria-label="Show lines" className="flex flex-wrap gap-2">
          {filters.map(([f, label]) => (
            <button
              key={f}
              type="button"
              aria-pressed={filter === f}
              onClick={() => {
                setFilter(f);
                setShow(SHOW);
              }}
              className={clsx(
                "chip min-h-11 px-4 text-sm",
                filter === f
                  ? "bg-brand-600 text-white"
                  : "border border-line bg-white text-ink hover:bg-brand-50",
              )}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {lines.length === 0 ? (
        <p className="glass px-5 py-6 text-center">
          {filter === "uncounted"
            ? "Every line has a count."
            : filter === "counted"
              ? "Nothing counted yet."
              : "The sheet is empty: nothing was in stock in this scope."}
        </p>
      ) : (
        <ul aria-label="Count lines" className="flex flex-col gap-2">
          {lines.slice(0, show).map((l) => (
            <SheetLine
              key={l.id}
              c={c}
              l={l}
              editable={editable}
              open={active === l.id}
              onOpen={() => setActive(active === l.id ? null : l.id)}
              onSaved={next}
            />
          ))}
        </ul>
      )}
      {lines.length > show && (
        <button
          type="button"
          className="btn btn-outline self-center"
          onClick={() => setShow((n) => n + SHOW)}
        >
          Show more lines ({formatQty(lines.length - show)} left)
        </button>
      )}

      {editable && <Submit c={c} open={open} />}
      {found && (
        <FoundStockDialog
          c={c}
          lot={found.lot}
          onClose={() => setFound(null)}
          onAdded={() => {
            setFound(null);
            setScanNote(null);
          }}
        />
      )}
    </section>
  );
}

function SheetLine({
  c,
  l,
  editable,
  open,
  onOpen,
  onSaved,
}: {
  c: StockCount;
  l: CountLine;
  editable: boolean;
  open: boolean;
  onOpen: () => void;
  onSaved: (l: CountLine) => void;
}) {
  const me = useCurrentMe();
  const again = sameCounter(l, me.user_id);
  return (
    <li
      id={`line-${l.id}`}
      className={clsx(
        "glass flex flex-col gap-3 px-4 py-3 sm:px-5",
        open && "ring-2 ring-brand-300",
      )}
    >
      <div className="flex flex-col gap-3 md:flex-row md:items-center">
        <div className="min-w-0 md:flex-[3_1_0]">
          <LineInfo l={l} />
        </div>
        <div className="flex min-w-0 flex-col text-sm md:flex-[2_1_0]">
          <span className={clsx("font-semibold", counted(l) ? "text-ink" : "text-ink-subtle")}>
            {enteredText(l)}
          </span>
          {l.counted_by_name && l.counted_at && (
            <span className="text-xs text-ink-subtle">
              by {l.counted_by_name}, {formatDateTime(l.counted_at)}
            </span>
          )}
          {l.expected_base != null && (
            <span className="text-xs">
              Expected {formatQty(l.expected_base)} · difference <Variance n={l.variance} />
            </span>
          )}
        </div>
        {editable && (
          <button
            type="button"
            className={clsx("btn shrink-0 md:w-32", counted(l) ? "btn-outline" : "btn-primary")}
            aria-expanded={open}
            aria-label={`${counted(l) ? "Change count" : "Count"} line ${l.line_no}`}
            onClick={onOpen}
          >
            {open ? "Close" : counted(l) ? "Change" : "Count"}
          </button>
        )}
      </div>
      {again && editable && (
        <p className="flex items-start gap-2 rounded-control bg-warning-50 px-3 py-2 text-sm text-warning">
          <AlertTriangle aria-hidden className="mt-0.5 size-4 shrink-0" />
          You counted this line last time. If you can, ask someone else to recount it.
        </p>
      )}
      {open && editable && <Entry countId={c.id} l={l} onSaved={onSaved} />}
    </li>
  );
}

function Entry({
  countId,
  l,
  onSaved,
}: {
  countId: string;
  l: CountLine;
  onSaved: (l: CountLine) => void;
}) {
  const saveLine = useSaveLine(countId);
  const key = useIdempotencyKey();
  const [qty, setQty] = useState(
    l.entered_quantity != null && l.counted_base ? String(l.entered_quantity) : "",
  );
  const [unit, setUnit] = useState(l.entered_unit ?? l.base_unit);
  const [problem, setProblem] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => input.current?.focus(), []);

  const save = (quantity: number, u: string) => {
    setProblem(null);
    saveLine.mutate(
      { line_id: l.id, quantity, unit: u, expected_version: l.version, key: key.key() },
      {
        onSuccess: (saved) => {
          key.renew();
          onSaved(saved);
        },
        onError: (e) => e.status >= 400 && e.status < 500 && key.renew(),
      },
    );
  };
  const id = `qty-${l.id}`;
  return (
    <form
      aria-label={`Count line ${l.line_no}`}
      className="flex flex-col gap-3 border-t border-line pt-3"
      onSubmit={(e) => {
        e.preventDefault();
        const n = parseCount(qty);
        if (n == null) return setProblem("Enter a whole number, or press None found.");
        save(n, unit);
      }}
    >
      <div className="grid gap-3 sm:grid-cols-[10rem_minmax(0,16rem)]">
        <label htmlFor={id} className="flex flex-col gap-1 text-sm font-semibold text-ink">
          Quantity counted
          <input
            ref={input}
            id={id}
            inputMode="numeric"
            autoComplete="off"
            value={qty}
            onChange={(e) => setQty(e.target.value.replace(/[^\d]/g, ""))}
            className="min-h-11 rounded-control border border-line bg-white px-3 text-right font-normal tabular-nums"
          />
        </label>
        <UnitSelect
          label="Unit"
          skuId={l.sku_id}
          baseUnit={l.base_unit}
          value={unit}
          onChange={setUnit}
        />
      </div>
      {problem && (
        <p role="alert" className="text-sm text-danger">
          {problem}
        </p>
      )}
      <ErrorNotice error={saveLine.error} friendly={COUNT_ERROR} />
      <div className="flex flex-col gap-2 sm:flex-row">
        <button type="submit" className="btn btn-primary" disabled={saveLine.isPending}>
          {saveLine.isPending && saveLine.variables?.quantity !== 0 && (
            <Spinner className="size-5" />
          )}
          Save count
        </button>
        <button
          type="button"
          className="btn btn-outline"
          disabled={saveLine.isPending}
          onClick={() => save(0, l.base_unit)}
        >
          None found
        </button>
      </div>
    </form>
  );
}

function Submit({ c, open }: { c: StockCount; open: number }) {
  const submit = useSubmitCount(c.id);
  const key = useIdempotencyKey();
  return (
    <section aria-label="Submit" className="glass flex flex-col gap-3 px-5 py-5 sm:px-7">
      <p className="text-sm">
        {open > 0
          ? `${formatQty(open)} ${open === 1 ? "line still needs" : "lines still need"} a count. Count ${open === 1 ? "it" : "them"}, or press None found where there is nothing.`
          : "Every line has a count. Submit the count for a reviewer to check the differences."}
      </p>
      <ErrorNotice error={submit.error} friendly={COUNT_ERROR} />
      <button
        type="button"
        className="btn btn-primary sm:self-start"
        disabled={open > 0 || submit.isPending}
        onClick={() =>
          submit.mutate(
            { expected_version: c.version, key: key.key() },
            {
              onSuccess: () => key.renew(),
              onError: (e) => e.status >= 400 && e.status < 500 && key.renew(),
            },
          )
        }
      >
        {submit.isPending ? (
          <Spinner className="size-5" />
        ) : (
          <Send aria-hidden className="size-5" />
        )}
        Submit for review
      </button>
    </section>
  );
}
