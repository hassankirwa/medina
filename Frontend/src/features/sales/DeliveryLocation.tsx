//! Where an order goes (walkthrough 2026-12-19): a note box that starts with the customer's
//! saved address and can be retyped for this order, or "Customer will collect". A place the
//! customer did not have is saved to the customer when the order is confirmed.

import clsx from "clsx";
import { useId } from "react";
import { inputClass } from "../../components/Form";
import type { OrderForm } from "./orders";

export function DeliveryLocation({
  form,
  siteName,
  error,
  compact = false,
  onChange,
}: {
  form: OrderForm;
  siteName: string;
  error?: string;
  /** The smaller text of the provenance card. */
  compact?: boolean;
  onChange: (patch: Partial<OrderForm>) => void;
}) {
  const id = useId();
  const collect = form.fulfilment === "collect";
  return (
    <div className={clsx("flex min-w-0 flex-col gap-1.5", compact && "text-sm")}>
      <label htmlFor={id} className="font-medium text-ink">
        Delivery location
      </label>
      <textarea
        id={id}
        rows={2}
        maxLength={300}
        disabled={collect || !form.customer}
        aria-invalid={error ? true : undefined}
        aria-describedby={`${id}-hint`}
        className={clsx(inputClass, "py-2", compact && "text-sm", error && "border-danger")}
        placeholder={
          collect
            ? `Collected at ${siteName}`
            : form.customer
              ? "Building, street, town, landmark"
              : "Choose the customer first"
        }
        value={collect ? "" : form.delivery_address}
        onChange={(e) => onChange({ delivery_address: e.target.value })}
      />
      {error ? (
        <p id={`${id}-hint`} role="alert" className="text-sm font-semibold text-danger">
          {error}
        </p>
      ) : (
        <p id={`${id}-hint`} className="text-xs text-ink-subtle">
          Starts with the customer&apos;s saved address. A new location is saved to the customer.
        </p>
      )}
      <label className="inline-flex min-h-9 cursor-pointer items-center gap-2 self-start">
        <input
          type="checkbox"
          className="size-4 accent-brand-600"
          checked={collect}
          onChange={(e) => onChange({ fulfilment: e.target.checked ? "collect" : "delivery" })}
        />
        <span>Customer will collect at {siteName}</span>
      </label>
    </div>
  );
}
