//! Pick a catalogue record by typing (WAI-ARIA combobox). The server does the
//! matching (`GET /catalogue/{collection}?q=`), so it scales to thousands of
//! records: only the first matches are fetched, never the whole list.

import clsx from "clsx";
import { Search, X } from "lucide-react";
import { useEffect, useId, useState, type KeyboardEvent } from "react";
import { Field, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useCatalogueList, useRecord, type CatalogueRecord, type Collection } from "./api";
import { recordTitle, STATUS_LABEL } from "./labels";

const PAGE = 20;

function useDebounced<T>(value: T, ms: number): T {
  const [v, setV] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setV(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return v;
}

export function RecordPicker({
  label,
  collection,
  value,
  onChange,
  error,
  optional,
  hint,
}: {
  label: string;
  collection: Collection;
  value: string;
  onChange: (id: string) => void;
  error?: string;
  optional?: boolean;
  hint?: string;
}) {
  const listId = useId();
  const selected = useRecord(collection, value || null);
  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const q = useDebounced(text.trim(), 200);
  const results = useCatalogueList(collection, { q: q || undefined, limit: PAGE }, open);
  const options = (results.data?.items ?? []).filter((r) => r.status !== "inactive");
  const more = !!results.data?.next_cursor;

  const shownText = open ? text : value ? (selected.data ? recordTitle(selected.data) : "…") : "";

  const choose = (r: CatalogueRecord) => {
    onChange(r.id);
    setOpen(false);
    setText("");
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (!open) setOpen(true);
      else setActive((i) => Math.min(i + 1, options.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((i) => Math.max(i - 1, 0));
    } else if (e.key === "Enter" && open) {
      // Choosing must not submit the form.
      e.preventDefault();
      const r = options[active];
      if (r) choose(r);
    } else if (e.key === "Escape" && open) {
      e.preventDefault();
      setOpen(false);
      setText("");
    }
  };

  return (
    <Field
      label={label}
      error={error}
      hint={hint ?? (optional ? "Optional. Type to search." : "Type to search.")}
    >
      {(p) => (
        <div className="relative">
          <Search
            aria-hidden
            className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
          />
          <input
            {...p}
            type="text"
            role="combobox"
            autoComplete="off"
            aria-autocomplete="list"
            aria-expanded={open}
            aria-controls={listId}
            aria-activedescendant={open && options[active] ? `${listId}-${active}` : undefined}
            className={clsx(inputClass, "pr-10 pl-9")}
            placeholder={optional ? "None" : "Search…"}
            value={shownText}
            onFocus={() => {
              setOpen(true);
              setActive(0);
            }}
            onBlur={() => {
              setOpen(false);
              setText("");
            }}
            onChange={(e) => {
              setText(e.target.value);
              setOpen(true);
              setActive(0);
            }}
            onKeyDown={onKeyDown}
          />
          {value && !open && (
            <button
              type="button"
              aria-label={`Clear ${label}`}
              className="absolute top-1/2 right-1 grid size-9 -translate-y-1/2 place-items-center rounded-full text-ink-subtle hover:bg-brand-50 hover:text-ink"
              onClick={() => onChange("")}
            >
              <X className="size-4" />
            </button>
          )}
          {open && (
            <ul
              id={listId}
              role="listbox"
              aria-label={label}
              // Keep focus in the input while a mouse picks an option.
              onMouseDown={(e) => e.preventDefault()}
              className="absolute inset-x-0 top-full z-30 mt-1 max-h-72 overflow-y-auto rounded-control border border-line bg-white p-1 shadow-card"
            >
              {results.isPending ? (
                <li role="presentation" className="flex items-center gap-2 px-3 py-2 text-sm">
                  <Spinner className="size-4 text-brand-600" /> Searching…
                </li>
              ) : results.error ? (
                <li role="presentation" className="px-3 py-2 text-sm text-danger">
                  {results.error.code === "VALIDATION_FAILED"
                    ? "Type a letter or digit."
                    : "Couldn't search. Try again."}
                </li>
              ) : options.length === 0 ? (
                <li role="presentation" className="px-3 py-2 text-sm">
                  {q ? `Nothing starts with “${q}”.` : "Nothing to choose yet."}
                </li>
              ) : (
                options.map((r, i) => (
                  <li
                    key={r.id}
                    id={`${listId}-${i}`}
                    role="option"
                    aria-selected={r.id === value}
                    onMouseEnter={() => setActive(i)}
                    onClick={() => choose(r)}
                    className={clsx(
                      "flex min-h-11 cursor-pointer items-center justify-between gap-2 rounded-lg px-3 py-2",
                      i === active && "bg-brand-50",
                      r.id === value && "font-semibold",
                    )}
                  >
                    <span className="min-w-0 text-ink">{recordTitle(r)}</span>
                    {r.status !== "approved" && (
                      <span className="shrink-0 text-xs text-ink-subtle">
                        {STATUS_LABEL[r.status]}
                      </span>
                    )}
                  </li>
                ))
              )}
              {more && !results.isPending && (
                <li role="presentation" className="px-3 py-2 text-xs text-ink-subtle">
                  More match: keep typing to narrow.
                </li>
              )}
            </ul>
          )}
        </div>
      )}
    </Field>
  );
}
