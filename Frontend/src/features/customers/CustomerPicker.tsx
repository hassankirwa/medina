//! The customer picker (plan `customer-hub` H1): one search box that finds a customer by name,
//! code, phone or any contact's name, showing each one's status and credit available. Once
//! chosen, the customer shows as a chip with "Change". Shared by every screen that starts from
//! a customer (agreements now; orders, calls, payments and returns later).

import clsx from "clsx";
import { useId, useState, type KeyboardEvent } from "react";
import { inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { useCustomers, type CustomerSummary } from "./api";
import { CustomerChip, CustomerStatusBadge } from "./CustomerChip";
import { creditLine } from "./hub";

export function CustomerPicker({
  label = "Customer",
  value,
  onChange,
  error,
  hint = "Name, code, phone or a contact's name.",
}: {
  label?: string;
  value: CustomerSummary | null;
  onChange: (customer: CustomerSummary | null) => void;
  error?: string;
  hint?: string;
}) {
  const id = useId();
  const [q, setQ] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const typed = q.trim();
  const list = useCustomers({ q: typed || undefined, limit: 10 });
  const items = typed ? (list.data?.items ?? []) : [];
  const listId = `${id}-options`;
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;

  if (value) {
    return (
      <div className="flex flex-col gap-1.5">
        <span className="text-sm font-semibold text-ink">{label}</span>
        <div className="flex min-h-11 flex-wrap items-center gap-3">
          <CustomerChip customer={value} link={false} />
          <button
            type="button"
            className="btn btn-ghost px-3"
            onClick={() => {
              onChange(null);
              setQ("");
            }}
          >
            Change
          </button>
        </div>
      </div>
    );
  }

  const choose = (c: CustomerSummary | undefined) => {
    if (!c) return;
    onChange(c);
    setOpen(false);
  };
  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setOpen(true);
      setActive((a) => Math.min(a + 1, items.length - 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((a) => Math.max(a - 1, 0));
    } else if (e.key === "Enter" && open && items.length > 0) {
      e.preventDefault();
      choose(items[active]);
    } else if (e.key === "Escape") {
      setOpen(false);
    }
  };
  const showList = open && typed.length > 0;
  return (
    <div className="relative flex flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-semibold text-ink">
        {label}
      </label>
      <input
        id={id}
        type="search"
        role="combobox"
        autoComplete="off"
        aria-expanded={showList}
        aria-controls={listId}
        aria-autocomplete="list"
        aria-activedescendant={showList && items[active] ? `${listId}-${active}` : undefined}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? errorId : hintId}
        className={clsx(inputClass, error && "border-danger")}
        placeholder="Find a customer"
        value={q}
        onChange={(e) => {
          setQ(e.target.value);
          setOpen(true);
          setActive(0);
        }}
        onFocus={() => setOpen(true)}
        onBlur={() => setTimeout(() => setOpen(false), 150)}
        onKeyDown={onKey}
      />
      {error ? (
        <p id={errorId} className="text-sm font-semibold text-danger">
          {error}
        </p>
      ) : (
        <p id={hintId} className="text-xs text-ink-subtle">
          {hint}
        </p>
      )}
      {showList && (
        <ul
          id={listId}
          role="listbox"
          aria-label="Matching customers"
          className="absolute top-full right-0 left-0 z-20 mt-1 max-h-80 overflow-y-auto rounded-control border border-line bg-white shadow-lg"
        >
          {list.isFetching && items.length === 0 ? (
            <li className="flex items-center gap-2 px-3 py-2.5 text-sm text-ink-subtle">
              <Spinner className="size-4" /> Searching…
            </li>
          ) : items.length === 0 ? (
            <li className="px-3 py-2.5 text-sm text-ink-subtle">No customer matches.</li>
          ) : (
            items.map((c, i) => (
              <li
                key={c.id}
                id={`${listId}-${i}`}
                role="option"
                aria-selected={i === active}
                className={clsx(
                  "flex cursor-pointer flex-wrap items-center gap-x-2 gap-y-0.5 px-3 py-2.5",
                  i === active ? "bg-brand-50" : "hover:bg-brand-50/60",
                )}
                onMouseDown={(e) => e.preventDefault()}
                onMouseEnter={() => setActive(i)}
                onClick={() => choose(c)}
              >
                <span className="font-semibold text-ink">{c.name}</span>
                <span className="text-sm text-ink-subtle">{c.code}</span>
                <CustomerStatusBadge status={c.status} />
                <span className="ml-auto text-sm text-ink-muted tabular-nums">
                  {creditLine(c.credit)}
                </span>
              </li>
            ))
          )}
        </ul>
      )}
    </div>
  );
}
