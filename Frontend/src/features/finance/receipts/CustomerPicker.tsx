//! Find the paying customer by name or code (designs F5, F5c). The choice is a plain select
//! under a search box, so it works with a keyboard, a screen reader and on a phone.

import { useState } from "react";
import { Field, SelectField, inputClass } from "../../../components/Form";
import { useCustomers } from "../../customers/api";

export interface PickedCustomer {
  id: string;
  code: string;
  name: string;
  home_branch_id: string | null;
}

export function CustomerPicker({
  value,
  onChange,
  error,
  branchId,
  label = "Customer",
}: {
  value: PickedCustomer | null;
  onChange: (c: PickedCustomer | null) => void;
  error?: string;
  /** The select's label; distinct per row when several pickers share a form. */
  label?: string;
  /** Only this branch's customers (the counter). */
  branchId?: string;
}) {
  const [q, setQ] = useState("");
  const list = useCustomers({ q: q.trim() || undefined, branch_id: branchId, limit: 20 });
  const items = list.data?.items ?? [];
  // Keep the chosen customer offered while another search runs.
  const options = [
    ...(value && !items.some((c) => c.id === value.id) ? [value] : []),
    ...items,
  ].map((c) => ({ value: c.id, label: `${c.name} · ${c.code}` }));
  return (
    <div className="grid gap-3 sm:grid-cols-2">
      <Field label={label === "Customer" ? "Find the customer" : `Find ${label.toLowerCase()}`}>
        {(p) => (
          <input
            {...p}
            type="search"
            className={inputClass}
            placeholder="Name or customer code"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
        )}
      </Field>
      <SelectField
        label={label}
        value={value?.id ?? ""}
        placeholder={list.isPending ? "Loading…" : "Choose…"}
        error={error}
        options={options}
        onChange={(id) => {
          const c = items.find((x) => x.id === id) ?? (value?.id === id ? value : null);
          onChange(
            c
              ? { id: c.id, code: c.code, name: c.name, home_branch_id: c.home_branch_id ?? null }
              : null,
          );
        }}
      />
    </div>
  );
}
