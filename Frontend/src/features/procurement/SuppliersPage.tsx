//! Suppliers: a searchable list, a new-supplier form, and a supplier page with
//! contacts, terms, blocking and the items bought from them.

import { Link, useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Ban, Building2, FileUp, Inbox, Pencil, Plus, Search, Star } from "lucide-react";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CheckboxField, TextField, inputClass } from "../../components/Form";
import { Spinner } from "../../components/Spinner";
import { StatusScreen } from "../../components/StatusScreen";
import { fieldErrors } from "../../components/fieldErrors";
import { useIdempotencyKey } from "../../lib/idempotency";
import { Facts, Loading } from "../products/ProductsShell";
import { useProcurementAccess } from "./access";
import {
  useAddSupplierItem,
  useCreateSupplier,
  useSupplier,
  useSupplierItems,
  useSuppliers,
  useUpdateSupplier,
  useUpdateSupplierItem,
  type Contact,
  type Supplier,
  type SupplierFilter,
  type SupplierItem,
} from "./api";
import { supplierState } from "./labels";
import { Chip, ProcurementShell } from "./ProcurementShell";
import { SkuSearch, UnitSelect, type PickedSku } from "./SkuPicker";

export type SupplierView = "all" | "active" | "blocked" | "inactive";
const VIEWS: Array<[SupplierView, string]> = [
  ["all", "All"],
  ["active", "Can order"],
  ["blocked", "Blocked"],
  ["inactive", "Inactive"],
];

function viewFilter(view: SupplierView): SupplierFilter {
  if (view === "active") return { active: true, blocked: false };
  if (view === "blocked") return { blocked: true };
  if (view === "inactive") return { active: false };
  return {};
}

// ---------------------------------------------------------------- list

export function SuppliersPage({ q, view = "all" }: { q?: string; view?: SupplierView }) {
  const access = useProcurementAccess();
  const navigate = useNavigate();
  const [text, setText] = useState(q ?? "");
  const [creating, setCreating] = useState(false);
  const go = (next: { q?: string; view?: SupplierView }) =>
    void navigate({
      to: "/procurement/suppliers",
      search: { q: next.q || undefined, view: next.view === "all" ? undefined : next.view },
      replace: true,
    });

  return (
    <ProcurementShell tab="suppliers" crumbs={[{ label: "Suppliers" }]}>
      <div className="mx-auto max-w-4xl">
        <div className="mb-4 flex flex-wrap items-end justify-between gap-3">
          <div>
            <h1 className="text-2xl font-bold text-ink">Suppliers</h1>
            <p className="text-ink-muted">Who we buy from, their terms and what they sell us.</p>
          </div>
          {access.suppliers && (
            <div className="flex flex-wrap gap-2">
              {access.importStage && (
                <Link to="/procurement/suppliers/import" className="btn btn-outline gap-2">
                  <FileUp aria-hidden className="size-5" /> Import
                </Link>
              )}
              <button
                type="button"
                className="btn btn-primary gap-2"
                onClick={() => setCreating(true)}
              >
                <Plus aria-hidden className="size-5" /> New supplier
              </button>
            </div>
          )}
        </div>
        <form
          role="search"
          className="flex flex-col gap-3 sm:flex-row sm:items-center"
          onSubmit={(e) => {
            e.preventDefault();
            go({ q: text.trim(), view });
          }}
        >
          <label className="relative flex-1">
            <span className="sr-only">Search suppliers</span>
            <Search
              aria-hidden
              className="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-ink-subtle"
            />
            <input
              className={`${inputClass} pl-9`}
              value={text}
              placeholder="Name or code"
              onChange={(e) => {
                setText(e.target.value);
                go({ q: e.target.value.trim(), view });
              }}
            />
          </label>
          <div role="radiogroup" aria-label="Supplier state" className="flex flex-wrap gap-1.5">
            {VIEWS.map(([v, label]) => (
              <button
                key={v}
                type="button"
                role="radio"
                aria-checked={view === v}
                onClick={() => go({ q, view: v })}
                className={clsx(
                  "chip min-h-9 border transition",
                  view === v
                    ? "border-brand-600 bg-brand-600 text-white"
                    : "border-line bg-white/80 text-ink-muted hover:border-brand-400",
                )}
              >
                {label}
              </button>
            ))}
          </div>
        </form>
        <SupplierList key={`${q ?? ""}-${view}`} filter={{ q, ...viewFilter(view) }} />
      </div>
      {creating && (
        <NewSupplierDialog
          onClose={() => setCreating(false)}
          onCreated={(s) =>
            void navigate({
              to: "/procurement/suppliers/$supplierId",
              params: { supplierId: s.id },
            })
          }
        />
      )}
    </ProcurementShell>
  );
}

function SupplierList({ filter }: { filter: SupplierFilter }) {
  const [pages, setPages] = useState<Array<string | undefined>>([undefined]);
  return (
    <ul aria-label="Suppliers" className="glass mt-4 divide-y divide-line overflow-hidden">
      {pages.map((after, i) => (
        <SupplierListPage
          key={after ?? "first"}
          filter={{ ...filter, after }}
          first={i === 0}
          last={i === pages.length - 1}
          onMore={(next) => setPages((p) => [...p, next])}
        />
      ))}
    </ul>
  );
}

function SupplierListPage({
  filter,
  first,
  last,
  onMore,
}: {
  filter: SupplierFilter;
  first: boolean;
  last: boolean;
  onMore: (next: string) => void;
}) {
  const page = useSuppliers(filter);
  if (page.isPending)
    return (
      <li>
        <Loading />
      </li>
    );
  if (page.error)
    return (
      <li className="p-4">
        <ErrorNotice error={page.error} />
      </li>
    );
  if (first && page.data.items.length === 0)
    return (
      <li className="px-6 py-8">
        <StatusScreen icon={Inbox} title="No suppliers found">
          <p>{filter.q ? `Nothing matches “${filter.q}”.` : "No supplier in this view yet."}</p>
        </StatusScreen>
      </li>
    );
  return (
    <>
      {page.data.items.map((s) => {
        const state = supplierState(s);
        return (
          <li key={s.id}>
            <Link
              to="/procurement/suppliers/$supplierId"
              params={{ supplierId: s.id }}
              className="flex min-h-16 items-center gap-3 px-4 py-3 transition hover:bg-brand-50/60 sm:px-5"
            >
              <Building2 aria-hidden className="size-5 shrink-0 text-brand-600" />
              <span className="min-w-0 flex-1">
                <span className="block truncate font-semibold text-ink">{s.name}</span>
                <span className="block text-sm text-ink-subtle">
                  {s.code}
                  {s.payment_terms_days != null && ` · ${s.payment_terms_days} days to pay`}
                  {s.synthetic && " · dummy"}
                </span>
              </span>
              <Chip tone={state.tone}>{state.label}</Chip>
            </Link>
          </li>
        );
      })}
      {last && page.data.next_cursor && (
        <li className="flex justify-center p-3">
          <button
            type="button"
            className="btn btn-outline"
            onClick={() => onMore(page.data.next_cursor as string)}
          >
            Show more
          </button>
        </li>
      )}
    </>
  );
}

// ---------------------------------------------------------------- new / edit

const blankContact = (): Contact => ({ name: "", phone: "", email: "", role: "" });

function cleanContacts(list: Contact[]): Contact[] {
  return list
    .map((c) => ({
      name: c.name.trim(),
      phone: c.phone?.trim() || null,
      email: c.email?.trim() || null,
      role: c.role?.trim() || null,
    }))
    .filter((c) => c.name || c.phone || c.email);
}

function ContactsEditor({
  contacts,
  onChange,
  errors,
}: {
  contacts: Contact[];
  onChange: (c: Contact[]) => void;
  errors: Record<string, string>;
}) {
  const set = (i: number, patch: Partial<Contact>) =>
    onChange(contacts.map((c, j) => (j === i ? { ...c, ...patch } : c)));
  return (
    <fieldset className="flex flex-col gap-3">
      <legend className="mb-1 text-sm font-semibold text-ink">Contacts</legend>
      {contacts.map((c, i) => (
        <div key={i} className="grid gap-3 rounded-control border border-line p-3 sm:grid-cols-2">
          <TextField
            label="Contact name"
            value={c.name}
            onChange={(v) => set(i, { name: v })}
            error={errors[`contacts[${i}].name`]}
          />
          <TextField
            label="Role"
            value={c.role ?? ""}
            placeholder="Orders desk"
            onChange={(v) => set(i, { role: v })}
          />
          <TextField
            label="Phone"
            value={c.phone ?? ""}
            onChange={(v) => set(i, { phone: v })}
            error={errors[`contacts[${i}].phone`]}
          />
          <TextField
            label="Email"
            value={c.email ?? ""}
            onChange={(v) => set(i, { email: v })}
            error={errors[`contacts[${i}].email`]}
          />
          {contacts.length > 1 && (
            <button
              type="button"
              className="btn btn-ghost justify-self-start text-danger sm:col-span-2"
              onClick={() => onChange(contacts.filter((_, j) => j !== i))}
            >
              Remove contact
            </button>
          )}
        </div>
      ))}
      <button
        type="button"
        className="btn btn-outline self-start"
        onClick={() => onChange([...contacts, blankContact()])}
      >
        Add contact
      </button>
    </fieldset>
  );
}

function parseDays(v: string): number | null {
  const t = v.trim();
  return t === "" ? null : Number(t);
}

function NewSupplierDialog({
  onClose,
  onCreated,
}: {
  onClose: () => void;
  onCreated: (s: Supplier) => void;
}) {
  const create = useCreateSupplier();
  const idem = useIdempotencyKey();
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [days, setDays] = useState("");
  const [synthetic, setSynthetic] = useState(true);
  const [contacts, setContacts] = useState<Contact[]>([blankContact()]);
  const errors = create.error instanceof ApiError ? fieldErrors(create.error.fields) : {};

  const submit = (e: FormEvent) => {
    e.preventDefault();
    create.mutate(
      {
        key: idem.key(),
        body: {
          code: code.trim(),
          name: name.trim(),
          payment_terms_days: parseDays(days),
          synthetic,
          contacts: cleanContacts(contacts),
        },
      },
      {
        onSuccess: (s) => {
          idem.renew();
          onCreated(s);
        },
        onError: (err) => {
          if (err.status >= 400 && err.status < 500) idem.renew();
        },
      },
    );
  };

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="New supplier">
      <form onSubmit={submit} className="flex flex-col gap-4">
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            label="Code"
            value={code}
            onChange={setCode}
            hint="Short and unique, e.g. SUP-KEM"
            error={errors.code}
            required
          />
          <TextField
            label="Payment terms (days)"
            value={days}
            onChange={setDays}
            inputMode="numeric"
            error={errors.payment_terms_days}
          />
        </div>
        <TextField label="Name" value={name} onChange={setName} error={errors.name} required />
        <ContactsEditor contacts={contacts} onChange={setContacts} errors={errors} />
        <CheckboxField
          label="Dummy supplier (for the demo and testing)"
          checked={synthetic}
          onChange={setSynthetic}
        />
        <ErrorNotice error={create.error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary gap-2" disabled={create.isPending}>
            {create.isPending && <Spinner className="size-4" />} Create supplier
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function EditSupplierDialog({ supplier, onClose }: { supplier: Supplier; onClose: () => void }) {
  const update = useUpdateSupplier(supplier.id);
  const [name, setName] = useState(supplier.name);
  const [days, setDays] = useState(
    supplier.payment_terms_days == null ? "" : String(supplier.payment_terms_days),
  );
  const [contacts, setContacts] = useState<Contact[]>(
    supplier.contacts.length > 0 ? supplier.contacts : [blankContact()],
  );
  const errors = update.error instanceof ApiError ? fieldErrors(update.error.fields) : {};
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title={`Edit ${supplier.name}`}>
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          update.mutate(
            {
              expected_version: supplier.version,
              name: name.trim(),
              payment_terms_days: parseDays(days),
              contacts: cleanContacts(contacts),
            },
            { onSuccess: onClose },
          );
        }}
      >
        <TextField label="Name" value={name} onChange={setName} error={errors.name} required />
        <TextField
          label="Payment terms (days)"
          value={days}
          onChange={setDays}
          inputMode="numeric"
          error={errors.payment_terms_days}
        />
        <ContactsEditor contacts={contacts} onChange={setContacts} errors={errors} />
        <ErrorNotice error={update.error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary gap-2" disabled={update.isPending}>
            {update.isPending && <Spinner className="size-4" />} Save
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function BlockDialog({ supplier, onClose }: { supplier: Supplier; onClose: () => void }) {
  const update = useUpdateSupplier(supplier.id);
  const [reason, setReason] = useState("");
  const errors = update.error instanceof ApiError ? fieldErrors(update.error.fields) : {};
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Block ${supplier.name}`}
      description="No new order can be drafted for a blocked supplier. Orders already sent stay as they are."
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          update.mutate(
            { expected_version: supplier.version, blocked: true, blocked_reason: reason.trim() },
            { onSuccess: onClose },
          );
        }}
      >
        <TextField
          label="Reason"
          value={reason}
          onChange={setReason}
          placeholder="Licence expired"
          error={errors.blocked_reason}
          required
        />
        <ErrorNotice error={update.error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-danger-outline gap-2"
            disabled={update.isPending}
          >
            {update.isPending && <Spinner className="size-4" />} Block supplier
          </button>
        </div>
      </form>
    </Dialog>
  );
}

// ---------------------------------------------------------------- detail

export function SupplierDetailPage({ supplierId }: { supplierId: string }) {
  const access = useProcurementAccess();
  const supplier = useSupplier(supplierId);
  const update = useUpdateSupplier(supplierId);
  const [dialog, setDialog] = useState<"edit" | "block" | null>(null);
  const s = supplier.data;

  return (
    <ProcurementShell
      tab="suppliers"
      crumbs={[
        { label: "Suppliers", to: "/procurement/suppliers" },
        { label: s?.name ?? "Supplier" },
      ]}
    >
      <div className="mx-auto flex max-w-4xl flex-col gap-6">
        {supplier.isPending && <Loading />}
        <ErrorNotice error={supplier.error} />
        {s && (
          <>
            <section className="glass flex flex-col gap-5 p-5 sm:p-7">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0">
                  <h1 className="text-2xl font-bold text-ink">{s.name}</h1>
                  <p className="text-ink-subtle">
                    {s.code}
                    {s.synthetic && " · dummy supplier"}
                  </p>
                </div>
                <Chip tone={supplierState(s).tone}>{supplierState(s).label}</Chip>
              </div>
              {s.blocked && (
                <p className="rounded-control bg-danger-50 px-4 py-3 text-sm text-danger">
                  <strong>Blocked:</strong> {s.blocked_reason ?? "no reason given"}. No new order
                  can be drafted until it is unblocked.
                </p>
              )}
              <Facts
                rows={[
                  [
                    "Payment terms",
                    s.payment_terms_days == null ? null : `${s.payment_terms_days} days`,
                  ],
                  ["Can order", s.can_order ? "Yes" : "No"],
                  [
                    "Contacts",
                    s.contacts.length === 0 ? null : (
                      <ul className="flex flex-col gap-1">
                        {s.contacts.map((c, i) => (
                          <li key={i}>
                            <span className="font-semibold">{c.name || "—"}</span>
                            {c.role && <span className="text-ink-subtle"> · {c.role}</span>}
                            <span className="block text-sm text-ink-muted">
                              {[c.phone, c.email].filter(Boolean).join(" · ") ||
                                "No phone or email"}
                            </span>
                          </li>
                        ))}
                      </ul>
                    ),
                  ],
                ]}
              />
              {access.suppliers && (
                <div className="flex flex-wrap gap-2">
                  <button
                    type="button"
                    className="btn btn-outline gap-2"
                    onClick={() => setDialog("edit")}
                  >
                    <Pencil aria-hidden className="size-4" /> Edit
                  </button>
                  {s.blocked ? (
                    <button
                      type="button"
                      className="btn btn-outline gap-2"
                      disabled={update.isPending}
                      onClick={() =>
                        update.mutate({
                          expected_version: s.version,
                          blocked: false,
                          blocked_reason: null,
                        })
                      }
                    >
                      Unblock
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="btn btn-danger-outline gap-2"
                      onClick={() => setDialog("block")}
                    >
                      <Ban aria-hidden className="size-4" /> Block
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn btn-ghost"
                    disabled={update.isPending}
                    onClick={() =>
                      update.mutate({ expected_version: s.version, active: !s.active })
                    }
                  >
                    {s.active ? "Make inactive" : "Make active"}
                  </button>
                </div>
              )}
              <ErrorNotice error={update.error} />
            </section>
            <SupplierItems supplier={s} canManage={access.suppliers} />
            {access.read && (
              <p className="text-center">
                <Link
                  to="/procurement"
                  search={{ supplier: s.id }}
                  className="font-semibold text-brand-700 hover:underline"
                >
                  See this supplier&apos;s purchase orders
                </Link>
              </p>
            )}
          </>
        )}
      </div>
      {s && dialog === "edit" && (
        <EditSupplierDialog supplier={s} onClose={() => setDialog(null)} />
      )}
      {s && dialog === "block" && <BlockDialog supplier={s} onClose={() => setDialog(null)} />}
    </ProcurementShell>
  );
}

function SupplierItems({ supplier, canManage }: { supplier: Supplier; canManage: boolean }) {
  const items = useSupplierItems(supplier.id);
  const [adding, setAdding] = useState(false);
  return (
    <section className="glass p-5 sm:p-7" aria-labelledby="items-h">
      <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 id="items-h" className="text-lg font-bold text-ink">
            Items bought from {supplier.name}
          </h2>
          <p className="text-sm text-ink-muted">An order can only list items set up here.</p>
        </div>
        {canManage && (
          <button type="button" className="btn btn-outline gap-2" onClick={() => setAdding(true)}>
            <Plus aria-hidden className="size-4" /> Add item
          </button>
        )}
      </div>
      {items.isPending && <Loading />}
      <ErrorNotice error={items.error} />
      {items.data && items.data.items.length === 0 && (
        <p className="py-4 text-center text-ink-subtle">No items yet.</p>
      )}
      {items.data && items.data.items.length > 0 && (
        <ul aria-label="Supplier items" className="divide-y divide-line">
          {items.data.items.map((it) => (
            <SupplierItemRow key={it.id} supplierId={supplier.id} item={it} canManage={canManage} />
          ))}
        </ul>
      )}
      {adding && <AddItemDialog supplierId={supplier.id} onClose={() => setAdding(false)} />}
    </section>
  );
}

function SupplierItemRow({
  supplierId,
  item,
  canManage,
}: {
  supplierId: string;
  item: SupplierItem;
  canManage: boolean;
}) {
  const update = useUpdateSupplierItem(supplierId);
  return (
    <li className={clsx("flex flex-wrap items-center gap-3 py-3", !item.active && "opacity-60")}>
      <span className="min-w-0 flex-1">
        <span className="block font-semibold text-ink">
          {item.sku_label}
          {item.preferred && (
            <Star
              aria-label="Preferred supplier"
              className="ml-1.5 inline size-4 fill-current text-warning"
            />
          )}
        </span>
        <span className="block text-sm text-ink-subtle">
          {item.stock_code} · bought by the {item.unit_code}
          {item.supplier_item_code && ` · their code ${item.supplier_item_code}`}
          {!item.active && " · not bought any more"}
        </span>
      </span>
      {canManage && (
        <span className="flex gap-1">
          <button
            type="button"
            className="btn btn-ghost text-sm"
            disabled={update.isPending}
            onClick={() =>
              update.mutate({
                itemId: item.id,
                body: { expected_version: item.version, preferred: !item.preferred },
              })
            }
          >
            {item.preferred ? "Not preferred" : "Make preferred"}
          </button>
          <button
            type="button"
            className="btn btn-ghost text-sm"
            disabled={update.isPending}
            onClick={() =>
              update.mutate({
                itemId: item.id,
                body: { expected_version: item.version, active: !item.active },
              })
            }
          >
            {item.active ? "Stop buying" : "Buy again"}
          </button>
        </span>
      )}
      {update.error && <ErrorNotice error={update.error} className="basis-full" />}
    </li>
  );
}

function AddItemDialog({ supplierId, onClose }: { supplierId: string; onClose: () => void }) {
  const add = useAddSupplierItem(supplierId);
  const idem = useIdempotencyKey();
  const [sku, setSku] = useState<PickedSku | null>(null);
  const [unit, setUnit] = useState("");
  const [code, setCode] = useState("");
  const [preferred, setPreferred] = useState(false);
  const errors = add.error instanceof ApiError ? fieldErrors(add.error.fields) : {};
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()} title="Add an item">
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (!sku) return;
          add.mutate(
            {
              key: idem.key(),
              body: {
                sku_id: sku.id,
                unit_code: unit,
                supplier_item_code: code.trim() || null,
                preferred,
              },
            },
            {
              onSuccess: () => {
                idem.renew();
                onClose();
              },
              onError: (err) => {
                if (err.status >= 400 && err.status < 500) idem.renew();
              },
            },
          );
        }}
      >
        {sku ? (
          <div className="flex items-start justify-between gap-3 rounded-control bg-brand-50 px-3 py-2">
            <span>
              <span className="block font-semibold text-ink">{sku.label}</span>
              <span className="text-sm text-ink-subtle">{sku.stockCode}</span>
            </span>
            <button
              type="button"
              className="btn btn-ghost text-sm"
              onClick={() => {
                setSku(null);
                setUnit("");
              }}
            >
              Change
            </button>
          </div>
        ) : (
          <SkuSearch onPick={setSku} />
        )}
        {sku && (
          <UnitSelect skuId={sku.id} value={unit} onChange={setUnit} error={errors.unit_code} />
        )}
        <TextField
          label="Supplier's own code (optional)"
          value={code}
          onChange={setCode}
          error={errors.supplier_item_code}
        />
        <CheckboxField
          label="Preferred supplier for this item"
          checked={preferred}
          onChange={setPreferred}
        />
        <ErrorNotice error={add.error} />
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary gap-2"
            disabled={!sku || !unit || add.isPending}
          >
            {add.isPending && <Spinner className="size-4" />} Add item
          </button>
        </div>
      </form>
    </Dialog>
  );
}
