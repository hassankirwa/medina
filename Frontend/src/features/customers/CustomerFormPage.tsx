//! New and edit customer (design S3). One form for both: identity, commercial terms,
//! contacts with a primary per purpose, delivery addresses with a default, notes. A save
//! that finds a possible duplicate shows the candidates; "It is a different customer"
//! sends it again with `confirm_not_duplicate`. An edit carries `expected_version`; a stale
//! one shows the reload notice (design ST). Field errors sit under their fields.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { AlertTriangle, Plus, Star, Trash2 } from "lucide-react";
import { useState, type ReactNode } from "react";
import { ErrorNotice } from "../../components/ErrorNotice";
import { Field, inputClass, SelectField, TextField } from "../../components/Form";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { useCurrentMe } from "../me/MeContext";
import { Loading, NoAccess } from "../products/ProductsShell";
import { branchesWith } from "../products/stockAdjust";
import {
  duplicateCandidates,
  useCreateCustomer,
  useCustomer,
  useDeliveryRoutes,
  useUpdateCustomer,
  type ContactPurpose,
  type Customer,
  type CustomerType,
  type DocumentStyle,
  type PaymentTerms,
  type PriceLevel,
} from "./api";
import {
  blankAddress,
  blankContact,
  changePurpose,
  checkForm,
  emptyForm,
  formFrom,
  makeDefault,
  makePrimary,
  removeAddress,
  toRequest,
  type CustomerForm,
} from "./customerForm";
import { StaleNotice } from "./StaleNotice";
import { CustomersShell } from "./CustomersShell";
import {
  CUSTOMER_ERROR,
  CUSTOMER_TYPES,
  customerAccess,
  DAY_LABEL,
  DOCUMENT_STYLE_LABEL,
  DOCUMENT_STYLES,
  DUPLICATE_REASON,
  LEVEL_LABEL,
  PAYMENT_TERMS,
  PRICE_LEVELS,
  PURPOSE_LABEL,
  PURPOSES,
  STATUS_LABEL,
  TERMS_LABEL,
  TYPE_LABEL,
  WEEKDAYS,
} from "./labels";

export function NewCustomerPage() {
  const me = useCurrentMe();
  const access = customerAccess(me);
  const homes = branchesWith(me, "customers.manage");
  return (
    <CustomersShell tab="customers" crumbs={[{ label: "New customer" }]}>
      {access.create ? (
        <CustomerFormView initial={emptyForm(homes[0]?.id ?? null)} />
      ) : (
        <NoAccess what="adding customers" />
      )}
    </CustomersShell>
  );
}

export function EditCustomerPage({ id }: { id: string }) {
  const me = useCurrentMe();
  const access = customerAccess(me);
  const customer = useCustomer(id);
  const crumbs = [
    customer.data ? { label: customer.data.name, to: `/customers/${id}` } : { label: "Customer" },
    { label: "Edit" },
  ];
  return (
    <CustomersShell tab="customers" crumbs={crumbs}>
      {customer.isPending ? (
        <Loading />
      ) : customer.error ? (
        <div className="glass mx-auto max-w-xl px-6 py-6">
          <ErrorNotice error={customer.error} friendly={CUSTOMER_ERROR} />
        </div>
      ) : !access.edit(customer.data.home_branch_id) ? (
        <NoAccess what="editing this customer" />
      ) : (
        <CustomerFormView
          key={customer.data.version}
          customer={customer.data}
          initial={formFrom(customer.data)}
          onReload={() => void customer.refetch()}
        />
      )}
    </CustomersShell>
  );
}

function CustomerFormView({
  customer,
  initial,
  onReload,
}: {
  customer?: Customer;
  initial: CustomerForm;
  onReload?: () => void;
}) {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const create = useCreateCustomer();
  const update = useUpdateCustomer(customer?.id ?? "");
  const idem = useIdempotencyKey();
  const [form, setForm] = useState<CustomerForm>(initial);
  const [checked, setChecked] = useState<Record<string, string>>({});
  const mutation = customer ? update : create;
  const error = mutation.error;
  const candidates = duplicateCandidates(error);
  const errors = { ...fieldErrors(error?.fields ?? []), ...checked };
  const homes = branchesWith(me, "customers.manage");
  // Editing a customer whose home you can't move to still shows that home.
  if (customer?.home_branch_id && !homes.some((b) => b.id === customer.home_branch_id)) {
    homes.push({
      ...(homes[0] ?? me.branches[0]!.branch),
      id: customer.home_branch_id,
      name: customer.home_branch_name ?? "Home branch",
    });
  }
  const routes = useDeliveryRoutes(form.home_branch_id || null);
  const walkIn = form.customer_type === "walk_in";
  const set = (patch: Partial<CustomerForm>) => setForm((f) => ({ ...f, ...patch }));

  const save = (confirm = false) => {
    const found = checkForm(form);
    setChecked(found);
    if (Object.keys(found).length > 0) return;
    const body = toRequest(form, {
      expected_version: customer?.version,
      confirm_not_duplicate: confirm,
    });
    const done = (c: Customer) =>
      void navigate({ to: "/customers/$customerId", params: { customerId: c.id } });
    if (customer) {
      update.mutate(body, { onSuccess: done });
    } else {
      // A refused attempt keeps its key's answer: a resend (changed, or confirmed) is a new intent.
      if (create.error) idem.renew();
      create.mutate({ body, key: idem.key() }, { onSuccess: done });
    }
  };

  const fieldCount = Object.keys(errors).length;

  return (
    <form
      noValidate
      className="mx-auto flex max-w-4xl flex-col gap-5"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <header>
        <h1 className="text-2xl font-extrabold tracking-tight sm:text-3xl">
          {customer ? `Edit ${customer.name}` : "New customer"}
        </h1>
        {customer && (
          <p className="mt-1">
            {customer.code} · {STATUS_LABEL[customer.status]}
          </p>
        )}
      </header>

      {candidates.length > 0 && (
        <section
          role="alert"
          aria-label="Possible duplicate"
          className="flex flex-col gap-3 rounded-control bg-warning-50 px-4 py-3 text-warning"
        >
          <p className="flex items-start gap-2 font-semibold">
            <AlertTriangle aria-hidden className="mt-0.5 size-5 shrink-0" />
            Possible duplicate: check whether Medina already has this customer.
          </p>
          <ul className="space-y-1.5 text-sm text-ink">
            {candidates.map((d) => (
              <li key={d.id} className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <span className="font-semibold">
                  {d.name} ({d.code})
                </span>
                <span className="text-ink-subtle">
                  {[
                    d.home_branch_name,
                    STATUS_LABEL[d.status],
                    d.reasons.map((r) => DUPLICATE_REASON[r]).join(", "),
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </span>
                <Link to="/customers/$customerId" params={{ customerId: d.id }} className="link">
                  Open {d.code}
                </Link>
              </li>
            ))}
          </ul>
          <div>
            <button
              type="button"
              className="btn btn-outline"
              disabled={mutation.isPending}
              onClick={() => save(true)}
            >
              It is a different customer
            </button>
          </div>
        </section>
      )}

      {error?.code === "VERSION_CONFLICT" && onReload && (
        <StaleNotice error={error} onReload={onReload} />
      )}
      {fieldCount > 0 && (
        <p role="alert" className="rounded-control bg-danger-50 px-4 py-3 text-sm text-danger">
          Couldn&apos;t save: {fieldCount} {fieldCount === 1 ? "field needs" : "fields need"} fixing
          (shown in red). Nothing was lost.
        </p>
      )}
      {error &&
        !["POSSIBLE_DUPLICATE", "VERSION_CONFLICT", "VALIDATION_FAILED"].includes(error.code) && (
          <ErrorNotice error={error} friendly={CUSTOMER_ERROR} />
        )}

      <Section title="Identity">
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            label="Customer name"
            value={form.name}
            error={errors.name}
            onChange={(v) => set({ name: v })}
            className="sm:col-span-2"
          />
          <SelectField
            label="Type"
            value={form.customer_type}
            options={CUSTOMER_TYPES.map((t) => ({ value: t, label: TYPE_LABEL[t] }))}
            onChange={(v) => set({ customer_type: v as CustomerType })}
          />
          <TextField
            label="KRA PIN (optional)"
            value={form.kra_pin}
            error={errors.kra_pin}
            hint="A letter, 9 digits, a letter."
            placeholder="P051234567X"
            onChange={(v) => set({ kra_pin: v })}
          />
          <TextField
            label="PPB licence no. (optional)"
            value={form.ppb_licence}
            error={errors.ppb_licence}
            placeholder="e.g. PPB/RP/…"
            onChange={(v) => set({ ppb_licence: v })}
          />
          <Field
            label="Licence valid until (optional)"
            error={errors.ppb_licence_expires_on}
            hint="The customer page warns 30 days before."
          >
            {(p) => (
              <input
                {...p}
                type="date"
                className={inputClass}
                value={form.ppb_licence_expires_on}
                onChange={(e) => set({ ppb_licence_expires_on: e.target.value })}
              />
            )}
          </Field>
        </div>
      </Section>

      <Section title="Commercial">
        <div className="grid gap-4 sm:grid-cols-2">
          {walkIn ? (
            <p className="text-sm sm:col-span-2">
              A walk-in account has no home branch: every branch&apos;s counter uses it.
            </p>
          ) : (
            <SelectField
              label="Home branch"
              value={form.home_branch_id}
              placeholder="Choose…"
              error={errors.home_branch_id}
              options={homes.map((b) => ({ value: b.id, label: b.name }))}
              onChange={(v) =>
                setForm((f) => ({
                  ...f,
                  home_branch_id: v,
                  // Routes belong to a branch.
                  addresses: f.addresses.map((a) => ({ ...a, route_id: "" })),
                }))
              }
            />
          )}
          <SelectField
            label="Price level"
            value={form.price_level}
            options={PRICE_LEVELS.map((l) => ({ value: l, label: LEVEL_LABEL[l] }))}
            onChange={(v) => set({ price_level: v as PriceLevel })}
          />
          <SelectField
            label="Payment terms"
            value={form.payment_terms}
            placeholder="Choose…"
            error={errors.payment_terms}
            options={PAYMENT_TERMS.map((t) => ({ value: t, label: TERMS_LABEL[t] }))}
            onChange={(v) => set({ payment_terms: v as PaymentTerms | "" })}
          />
          <SelectField
            label="Documents"
            value={form.document_style}
            hint="Plain: quotations, order confirmations and share texts carry no Medina name, logo or contacts."
            options={DOCUMENT_STYLES.map((s) => ({ value: s, label: DOCUMENT_STYLE_LABEL[s] }))}
            onChange={(v) => set({ document_style: v as DocumentStyle })}
          />
          <div className="flex flex-col gap-1.5">
            <span className="text-sm font-semibold text-ink">Credit limit</span>
            <p className="min-h-11 rounded-control border border-dashed border-line px-3 py-2.5 text-sm text-ink-subtle">
              Set by finance after saving
            </p>
          </div>
        </div>
      </Section>

      <Section
        title="Contacts"
        action={
          <button
            type="button"
            className="btn btn-ghost px-3"
            onClick={() =>
              setForm((f) => ({
                ...f,
                contacts: [
                  ...f.contacts,
                  {
                    ...blankContact("orders"),
                    is_primary: !f.contacts.some((c) => c.purpose === "orders" && c.is_primary),
                  },
                ],
              }))
            }
          >
            <Plus aria-hidden className="size-4" /> Add contact
          </button>
        }
      >
        {form.contacts.length === 0 && <p className="text-sm text-ink-subtle">No contacts yet.</p>}
        <ol className="space-y-4">
          {form.contacts.map((c, i) => {
            const n = i + 1;
            const setRow = (patch: Partial<typeof c>) =>
              setForm((f) => ({
                ...f,
                contacts: f.contacts.map((r, j) => (j === i ? { ...r, ...patch } : r)),
              }));
            return (
              <li
                key={i}
                aria-label={`Contact ${n}`}
                className="grid gap-3 rounded-control border border-line p-3 sm:grid-cols-[1fr_10rem_1fr] lg:grid-cols-[1fr_9rem_11rem_1fr_auto]"
              >
                <TextField
                  label={`Contact ${n} name`}
                  value={c.name}
                  error={errors[`contacts[${i}].name`]}
                  onChange={(v) => setRow({ name: v })}
                />
                <SelectField
                  label={`Contact ${n} purpose`}
                  value={c.purpose}
                  options={PURPOSES.map((p) => ({ value: p, label: PURPOSE_LABEL[p] }))}
                  onChange={(v) =>
                    setForm((f) => ({
                      ...f,
                      contacts: changePurpose(f.contacts, i, v as ContactPurpose),
                    }))
                  }
                />
                <TextField
                  label={`Contact ${n} phone`}
                  value={c.phone}
                  error={errors[`contacts[${i}].phone`]}
                  placeholder="0712 345 678"
                  onChange={(v) => setRow({ phone: v })}
                />
                <TextField
                  label={`Contact ${n} email`}
                  value={c.email}
                  error={errors[`contacts[${i}].email`]}
                  onChange={(v) => setRow({ email: v })}
                />
                <div className="flex items-end gap-1">
                  <button
                    type="button"
                    className={clsx("btn px-3", c.is_primary ? "btn-outline" : "btn-ghost")}
                    aria-pressed={c.is_primary}
                    aria-label={`Contact ${n} primary for ${PURPOSE_LABEL[c.purpose]}`}
                    title="Primary: the one to call first for this purpose"
                    onClick={() => setForm((f) => ({ ...f, contacts: makePrimary(f.contacts, i) }))}
                  >
                    <Star aria-hidden className={clsx("size-4", c.is_primary && "fill-current")} />
                    <span className="lg:sr-only">Primary</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost px-3"
                    aria-label={`Remove contact ${n}`}
                    onClick={() =>
                      setForm((f) => ({ ...f, contacts: f.contacts.filter((_, j) => j !== i) }))
                    }
                  >
                    <Trash2 aria-hidden className="size-4" />
                  </button>
                </div>
                {errors[`contacts[${i}].is_primary`] && (
                  <p role="alert" className="text-sm text-danger sm:col-span-full">
                    {errors[`contacts[${i}].is_primary`]}
                  </p>
                )}
              </li>
            );
          })}
        </ol>
      </Section>

      <Section
        title="Delivery addresses"
        action={
          <button
            type="button"
            className="btn btn-ghost px-3"
            onClick={() =>
              setForm((f) => ({
                ...f,
                addresses: [
                  ...f.addresses,
                  { ...blankAddress(), is_default: f.addresses.length === 0 },
                ],
              }))
            }
          >
            <Plus aria-hidden className="size-4" /> Add address
          </button>
        }
      >
        {errors["addresses.is_default"] && (
          <p role="alert" className="text-sm text-danger">
            {errors["addresses.is_default"]}
          </p>
        )}
        {form.addresses.length === 0 && (
          <p className="text-sm text-ink-subtle">No delivery addresses: the customer collects.</p>
        )}
        <ol className="space-y-4">
          {form.addresses.map((a, i) => {
            const n = i + 1;
            const setRow = (patch: Partial<typeof a>) =>
              setForm((f) => ({
                ...f,
                addresses: f.addresses.map((r, j) => (j === i ? { ...r, ...patch } : r)),
              }));
            return (
              <li
                key={i}
                aria-label={`Address ${n}`}
                className="grid gap-3 rounded-control border border-line p-3 sm:grid-cols-2"
              >
                <TextField
                  label={`Address ${n} name`}
                  value={a.label}
                  placeholder="Main shop"
                  error={errors[`addresses[${i}].label`]}
                  onChange={(v) => setRow({ label: v })}
                />
                <TextField
                  label={`Address ${n} town`}
                  value={a.town}
                  error={errors[`addresses[${i}].town`]}
                  onChange={(v) => setRow({ town: v })}
                />
                <TextField
                  label={`Address ${n} street`}
                  value={a.address}
                  placeholder="Links Road, Nyali"
                  error={errors[`addresses[${i}].address`]}
                  onChange={(v) => setRow({ address: v })}
                  className="sm:col-span-2"
                />
                <SelectField
                  label={`Address ${n} route`}
                  value={a.route_id}
                  placeholder={walkIn || !form.home_branch_id ? "No route" : "Choose…"}
                  options={(routes.data?.items ?? [])
                    .filter((r) => r.active)
                    .map((r) => ({ value: r.id, label: `${r.code} ${r.name}` }))}
                  onChange={(v) => setRow({ route_id: v })}
                />
                <Field label={`Address ${n} delivery days`}>
                  {(p) => (
                    <div
                      id={p.id}
                      role="group"
                      aria-label={`Address ${n} delivery days`}
                      className="flex flex-wrap gap-1.5"
                    >
                      {WEEKDAYS.map((d) => {
                        const on = a.delivery_days.includes(d);
                        return (
                          <button
                            key={d}
                            type="button"
                            aria-pressed={on}
                            className={clsx(
                              "chip min-h-9 px-3 text-xs",
                              on ? "bg-brand-600 text-white" : "bg-line/60 text-ink",
                            )}
                            onClick={() =>
                              setRow({
                                delivery_days: on
                                  ? a.delivery_days.filter((x) => x !== d)
                                  : [...a.delivery_days, d],
                              })
                            }
                          >
                            {DAY_LABEL[d]}
                          </button>
                        );
                      })}
                    </div>
                  )}
                </Field>
                <div className="flex flex-wrap items-center gap-2 sm:col-span-2">
                  <label className="flex min-h-11 cursor-pointer items-center gap-2 font-semibold text-ink">
                    <input
                      type="radio"
                      name="default-address"
                      className="size-5 accent-brand-600"
                      checked={a.is_default}
                      onChange={() =>
                        setForm((f) => ({ ...f, addresses: makeDefault(f.addresses, i) }))
                      }
                    />
                    Default address
                  </label>
                  <button
                    type="button"
                    className="btn btn-ghost ml-auto px-3"
                    aria-label={`Remove address ${n}`}
                    onClick={() =>
                      setForm((f) => ({ ...f, addresses: removeAddress(f.addresses, i) }))
                    }
                  >
                    <Trash2 aria-hidden className="size-4" /> Remove
                  </button>
                </div>
              </li>
            );
          })}
        </ol>
      </Section>

      <Section title="Notes">
        <Field label="Notes (optional)" error={errors.notes}>
          {(p) => (
            <textarea
              {...p}
              className={clsx(inputClass, "min-h-24 py-2")}
              value={form.notes}
              onChange={(e) => set({ notes: e.target.value })}
            />
          )}
        </Field>
      </Section>

      <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
        {customer ? (
          <Link
            to="/customers/$customerId"
            params={{ customerId: customer.id }}
            className="btn btn-outline"
          >
            Cancel
          </Link>
        ) : (
          <Link to="/customers" className="btn btn-outline">
            Cancel
          </Link>
        )}
        <button type="submit" className="btn btn-primary" disabled={mutation.isPending}>
          {mutation.isPending ? "Saving…" : "Save customer"}
        </button>
      </div>
    </form>
  );
}

function Section({
  title,
  action,
  children,
}: {
  title: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  const id = `form-${title.toLowerCase().replace(/\W+/g, "-")}`;
  return (
    <section aria-labelledby={id} className="glass space-y-4 px-5 py-5 sm:px-7">
      <div className="flex items-center justify-between gap-3">
        <h2 id={id} className="text-xl font-bold">
          {title}
        </h2>
        {action}
      </div>
      {children}
    </section>
  );
}
