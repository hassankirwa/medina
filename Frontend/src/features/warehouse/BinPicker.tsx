//! The bins suggested for goods, best first, each with its reason. Tap one, or scan a bin
//! label (or type its code) to use any other bin: the API still checks the storage rules.

import clsx from "clsx";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useLookupLocation } from "../settings/locations/api";
import { zoneWords } from "./putAwayApi";
import { beep } from "./scanApi";

export interface Chosen {
  id: string;
  code: string;
}

export function BinPicker({
  site,
  zone,
  bins,
  value,
  onChange,
}: {
  site: string;
  zone: string;
  bins: Array<{ location_id: string; code: string; why: string }>;
  value: Chosen | null;
  onChange: (b: Chosen | null) => void;
}) {
  const [code, setCode] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const lookup = useLookupLocation();
  const box = useRef<HTMLInputElement>(null);

  useEffect(() => {
    box.current?.focus();
  }, [bins]);

  const scan = (e: FormEvent) => {
    e.preventDefault();
    const c = code.trim().toUpperCase();
    if (!c) return;
    setProblem(null);
    const known = bins.find((b) => b.code === c);
    if (known) {
      onChange({ id: known.location_id, code: known.code });
      setCode("");
      return;
    }
    lookup.mutate(c, {
      onSuccess: (l) => {
        if (l.location.branch_id !== site) {
          beep(false);
          setProblem("That bin belongs to another site.");
          onChange(null);
          return;
        }
        onChange({ id: l.location.id, code: l.location.code });
        setCode("");
      },
      onError: () => {
        beep(false);
        setProblem("No bin has that code.");
        onChange(null);
      },
    });
  };

  return (
    <div className="flex flex-col gap-3" data-testid="bin-picker">
      <p className="font-semibold">
        These goods belong in: <span className="text-brand-700">{zoneWords(zone)}</span>
      </p>
      <ul aria-label="Suggested bins" className="flex flex-col gap-2">
        {bins.map((b, i) => (
          <li key={b.location_id}>
            <button
              type="button"
              aria-pressed={value?.id === b.location_id}
              onClick={() => onChange({ id: b.location_id, code: b.code })}
              className={clsx(
                "flex min-h-14 w-full items-center justify-between gap-3 rounded-control border-2 px-4 text-left",
                value?.id === b.location_id
                  ? "border-brand-500 bg-brand-50"
                  : "border-line bg-white",
              )}
            >
              <span className="font-mono text-lg font-bold">{b.code}</span>
              <span className="text-sm text-ink-muted">
                {i === 0 ? "Best · " : ""}
                {b.why}
              </span>
            </button>
          </li>
        ))}
      </ul>
      <form onSubmit={scan} className="flex flex-col gap-1.5">
        <label htmlFor="bin-scan" className="text-sm font-semibold">
          Scan the bin (or type another bin code)
        </label>
        <div className="flex gap-2">
          <input
            id="bin-scan"
            ref={box}
            value={code}
            onChange={(e) => setCode(e.target.value)}
            autoComplete="off"
            spellCheck={false}
            className={clsx(inputClass, "min-h-12 flex-1 font-mono text-lg")}
            placeholder="H3-PICK-A01-1A"
          />
          <button type="submit" className="btn btn-secondary min-h-12 px-5">
            {lookup.isPending ? <Spinner className="size-5" /> : "Use"}
          </button>
        </div>
        {problem && (
          <p role="alert" className="text-sm text-danger">
            {problem}
          </p>
        )}
        {value && <p className="text-sm text-success">✓ Bin {value.code} chosen</p>}
      </form>
    </div>
  );
}
