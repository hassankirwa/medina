//! "Add new customer" on the order form (walkthrough 2026-12-19): a customer who is not in the
//! list yet is added without leaving the order. Four things are asked: name, type, phone and
//! where to deliver. The customer pays first (cash terms) and belongs to the order's branch;
//! credit, a licence and the rest are added later on the customer's own page. A possible
//! duplicate is shown first: use that customer, or say this one is different.

import { useState, type KeyboardEvent } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { SelectField, TextField } from "../../components/Form";
import { useIdempotencyKey } from "../../lib/idempotency";
import {
  duplicateCandidates,
  useCreateCustomer,
  type Customer,
  type CustomerType,
} from "../customers/api";
import { TYPE_LABEL } from "../customers/labels";
import {
  checkNewCustomer,
  NEW_CUSTOMER_TYPES,
  newCustomerRequest,
  type NewCustomerForm,
} from "./newCustomer";

export function NewCustomerBox({
  branchId,
  branchName,
  onCreated,
  onUse,
  onCancel,
}: {
  branchId: string;
  branchName: string;
  onCreated: (customer: Customer, location: string) => void;
  /** A possible duplicate was the customer meant. */
  onUse: (customer: { id: string; code: string; name: string; status: Customer["status"] }) => void;
  onCancel: () => void;
}) {
  const [form, setForm] = useState<NewCustomerForm>({
    name: "",
    customer_type: "pharmacy",
    phone: "",
    location: "",
  });
  const [errors, setErrors] = useState<Record<string, string>>({});
  const create = useCreateCustomer();
  const idem = useIdempotencyKey();
  const candidates = duplicateCandidates(create.error);
  const set = (patch: Partial<NewCustomerForm>) => setForm((f) => ({ ...f, ...patch }));

  const save = (different = false) => {
    const found = checkNewCustomer(form);
    setErrors(found);
    if (Object.keys(found).length > 0) return;
    create.mutate(
      { body: newCustomerRequest(form, branchId, different), key: idem.key() },
      {
        onSuccess: (c) => {
          idem.renew();
          onCreated(c, form.location.trim());
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
          const fromApi: Record<string, string> = {};
          for (const { field, message } of err.fields) {
            if (field === "name") fromApi.name = message;
            else if (field.startsWith("contacts")) fromApi.phone = message;
            else if (field.startsWith("addresses")) fromApi.location = message;
          }
          setErrors(fromApi);
        },
      },
    );
  };
  // The box sits inside the order's form: Enter saves the customer, not the order.
  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Enter" && (e.target as HTMLElement).tagName !== "TEXTAREA") {
      e.preventDefault();
      save();
    }
  };

  return (
    <div
      role="group"
      aria-label="Add new customer"
      className="flex w-full flex-col gap-3 rounded-control border border-brand-200 bg-brand-50/50 p-3"
      onKeyDown={onKey}
    >
      <p className="font-bold text-ink">Add new customer</p>
      <TextField
        label="Name"
        value={form.name}
        onChange={(v) => set({ name: v })}
        error={errors.name}
        required
      />
      <SelectField
        label="Customer type"
        value={form.customer_type}
        onChange={(v) => set({ customer_type: v as CustomerType })}
        options={NEW_CUSTOMER_TYPES.map((t) => ({ value: t, label: TYPE_LABEL[t] }))}
      />
      <TextField
        label="Phone"
        value={form.phone}
        onChange={(v) => set({ phone: v })}
        error={errors.phone}
        inputMode="tel"
        placeholder="07XX XXX XXX"
        required
      />
      <TextField
        label="Delivery location"
        value={form.location}
        onChange={(v) => set({ location: v })}
        error={errors.location}
        placeholder="Building, street, town, landmark"
        required
      />
      <p className="text-xs text-ink-subtle">
        Pays before delivery, at {branchName}. Credit and other details are added later on the
        customer&apos;s page.
      </p>
      {candidates.length > 0 && (
        <div role="alert" className="rounded-control bg-warning-50 px-3 py-2 text-sm">
          <p className="font-semibold text-warning">This may be a customer you already have:</p>
          <ul className="mt-1 flex flex-col gap-1">
            {candidates.map((d) => (
              <li key={d.id} className="flex flex-wrap items-center justify-between gap-2">
                <span>
                  {d.code} {d.name}
                  {d.home_branch_name ? ` · ${d.home_branch_name}` : ""}
                </span>
                <button
                  type="button"
                  className="btn btn-outline min-h-9 px-3 text-sm"
                  onClick={() => onUse({ id: d.id, code: d.code, name: d.name, status: d.status })}
                >
                  Use this customer
                </button>
              </li>
            ))}
          </ul>
          <button
            type="button"
            className="mt-2 font-semibold text-brand-700 underline underline-offset-2"
            disabled={create.isPending}
            onClick={() => save(true)}
          >
            It is a different customer: add it
          </button>
        </div>
      )}
      {create.error && !["POSSIBLE_DUPLICATE", "VALIDATION_FAILED"].includes(create.error.code) && (
        <ErrorNotice error={create.error} />
      )}
      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          className="btn btn-primary min-h-10 px-4"
          disabled={create.isPending}
          onClick={() => save()}
        >
          {create.isPending ? "Adding…" : "Add customer"}
        </button>
        <button type="button" className="btn btn-ghost min-h-10 px-3" onClick={onCancel}>
          Cancel
        </button>
      </div>
    </div>
  );
}
