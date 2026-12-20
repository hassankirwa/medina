//! Pick one of a supplier's items by typing (WAI-ARIA combobox, like `RecordPicker`), for
//! the lines of a purchase order. When this supplier does not sell what is typed, the list says
//! who does and offers to switch the order to them.

import clsx from "clsx";
import { ArrowRightLeft, Search } from "lucide-react";
import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { Field, inputClass } from "../../components/Form";
import { useSupplierOffers, type SupplierItem, type SupplierOffer } from "./api";
import { askOthers, searchSupplierItems } from "./supplierItems";

/** Rows drawn at once; a supplier can have thousands of items. */
const SHOWN = 50;

function useDebounced<T>(value: T, ms: number): T {
  const [v, setV] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setV(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return v;
}

const title = (i: SupplierItem) => `${i.sku_label} · ${i.unit_code}`;

export function SupplierItemPicker({
  label,
  items,
  value,
  onChange,
  onSwitch,
  error,
}: {
  label: string;
  items: SupplierItem[];
  /** The chosen supplier item's id, or "". */
  value: string;
  onChange: (id: string) => void;
  /** Moves the order to the supplier that sells the item. Left out when it cannot change. */
  onSwitch?: (offer: SupplierOffer) => void;
  error?: string;
}) {
  const listId = useId();
  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const selected = items.find((i) => i.id === value);
  const matches = open ? searchSupplierItems(items, text) : [];
  const options = matches.slice(0, SHOWN);

  const typed = useDebounced(text.trim(), 250);
  const ask = open && typed === text.trim() && typed !== "" && askOthers(items, typed);
  const found = useSupplierOffers(typed, ask);
  const offers = ask ? (found.data ?? []) : [];
  // Who else sells it comes first: it is the answer to what was typed.
  const rows: ({ offer: SupplierOffer } | { item: SupplierItem })[] = [
    ...(onSwitch ? offers.map((offer) => ({ offer })) : []),
    ...options.map((item) => ({ item })),
  ];

  // On a phone the box often sits at the bottom of the screen: bring the list into view.
  const list = useRef<HTMLUListElement>(null);
  useEffect(() => {
    if (open) list.current?.scrollIntoView?.({ block: "nearest" });
  }, [open, rows.length]);

  const show = () => {
    setOpen(true);
    setActive(0);
  };
  const close = () => {
    setOpen(false);
    setText("");
  };
  const choose = (row: (typeof rows)[number]) => {
    if ("offer" in row) onSwitch?.(row.offer);
    else onChange(row.item.id);
    close();
  };
  const move = (to: number) => {
    setActive(to);
    document.getElementById(`${listId}-${to}`)?.scrollIntoView?.({ block: "nearest" });
  };

  const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "ArrowDown") {
      e.preventDefault();
      if (!open) show();
      else move(Math.max(0, Math.min(active + 1, rows.length - 1)));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      move(Math.max(active - 1, 0));
    } else if (e.key === "Enter" && open) {
      // Choosing must not submit the form.
      e.preventDefault();
      const row = rows[active];
      if (row) choose(row);
    } else if (e.key === "Escape" && open) {
      e.preventDefault();
      close();
    }
  };

  return (
    <Field label={label} error={error}>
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
            aria-activedescendant={open && rows[active] ? `${listId}-${active}` : undefined}
            className={clsx(inputClass, "pl-9")}
            // While searching, the box is empty and the item already chosen shows faintly.
            placeholder={selected ? title(selected) : "Search by name or code"}
            value={open ? text : selected ? title(selected) : ""}
            onFocus={show}
            // Opens it again after a choice, when the box still has the focus.
            onClick={() => !open && show()}
            onBlur={close}
            onChange={(e) => {
              setText(e.target.value);
              show();
            }}
            onKeyDown={onKeyDown}
          />
          {open && (
            <ul
              ref={list}
              id={listId}
              role="listbox"
              aria-label={label}
              // Keep focus in the input while a mouse picks an option.
              onMouseDown={(e) => e.preventDefault()}
              className="absolute inset-x-0 top-full z-30 mt-1 max-h-72 scroll-mb-4 overflow-y-auto rounded-control border border-line bg-white p-1 shadow-card"
            >
              {text.trim() !== "" && askOthers(items, text) && (
                <li role="presentation" className="px-3 py-2 text-sm">
                  {found.isSuccess && ask && offers.length === 0
                    ? `No supplier you can order from sells “${text.trim()}”.`
                    : `This supplier doesn't sell “${text.trim()}”.`}
                  {found.isFetching && " Checking other suppliers…"}
                </li>
              )}
              {!onSwitch &&
                offers.map((o) => (
                  <li key={o.item.id} role="presentation" className="px-3 py-2 text-sm">
                    <strong>{o.supplier_name}</strong> sells {title(o.item)}. Start a new order to
                    buy it from them.
                  </li>
                ))}
              {rows.map((row, n) => {
                const i = "offer" in row ? row.offer.item : row.item;
                return (
                  <li
                    key={i.id}
                    id={`${listId}-${n}`}
                    role="option"
                    aria-selected={i.id === value}
                    onMouseEnter={() => setActive(n)}
                    onClick={() => choose(row)}
                    className={clsx(
                      "flex min-h-11 cursor-pointer flex-wrap items-center justify-between gap-2 rounded-lg px-3 py-2",
                      n === active && "bg-brand-50",
                      i.id === value && "font-semibold",
                    )}
                  >
                    <span className="flex min-w-0 flex-col">
                      <span className="text-ink">{title(i)}</span>
                      <span className="text-xs text-ink-subtle">
                        {i.stock_code}
                        {"offer" in row
                          ? ` · sold by ${row.offer.supplier_name}`
                          : i.supplier_item_code && ` · supplier code ${i.supplier_item_code}`}
                      </span>
                    </span>
                    {"offer" in row && (
                      <span className="btn btn-outline shrink-0 gap-2 text-sm">
                        <ArrowRightLeft aria-hidden className="size-4" /> Switch supplier
                      </span>
                    )}
                  </li>
                );
              })}
              {matches.length > SHOWN && (
                <li role="presentation" className="px-3 py-2 text-xs text-ink-subtle">
                  {matches.length - SHOWN} more: keep typing to narrow.
                </li>
              )}
            </ul>
          )}
        </div>
      )}
    </Field>
  );
}
