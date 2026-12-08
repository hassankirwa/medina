//! A customer's contacts on the Overview tab (design S2a; plan `customer-hub` H1): a chain or
//! hospital can have up to 200, so the list filters by name, phone, email or purpose and shows
//! 10 at a time. Staff who keep the customer add, edit or remove one contact at a time, each
//! sent with the customer's version (design ST "stale edit" when someone changed it first).

import clsx from "clsx";
import { FileText, Mail, Pencil, Phone, Plus, Receipt, Star, Trash2 } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorNotice } from "../../components/ErrorNotice";
import { CheckboxField, inputClass, SelectField, TextField } from "../../components/Form";
import { fieldErrors } from "../../components/fieldErrors";
import { useIsPhone } from "../../lib/useMediaQuery";
import type { ContactPurpose, Customer } from "./api";
import { StaleNotice } from "./StaleNotice";
import { useAddContact, useRemoveContact, useUpdateContact } from "./hubApi";
import { CONTACTS_PAGE, filterContacts } from "./hub";
import { CUSTOMER_ERROR, PURPOSE_LABEL, PURPOSES } from "./labels";

type Contact = Customer["contacts"][number];

export function ContactsPanel({
  customer: c,
  canEdit,
  onReload,
  heading,
}: {
  customer: Customer;
  canEdit: boolean;
  onReload: () => void;
  heading: (actions: ReactNode) => ReactNode;
}) {
  const phone = useIsPhone();
  const [text, setText] = useState("");
  const [shown, setShown] = useState(CONTACTS_PAGE);
  const [editing, setEditing] = useState<Contact | "new" | null>(null);
  const [removing, setRemoving] = useState<Contact | null>(null);
  const matching = filterContacts(c.contacts, text);
  const page = matching.slice(0, shown);
  const td = "px-3 py-2.5";

  const rowActions = (k: Contact) =>
    canEdit && (
      <span className="flex gap-1">
        <button
          type="button"
          className="btn btn-ghost size-11 p-0"
          aria-label={`Edit ${k.name}`}
          onClick={() => setEditing(k)}
        >
          <Pencil aria-hidden className="size-4" />
        </button>
        <button
          type="button"
          className="btn btn-ghost size-11 p-0 text-danger"
          aria-label={`Remove ${k.name}`}
          onClick={() => setRemoving(k)}
        >
          <Trash2 aria-hidden className="size-4" />
        </button>
      </span>
    );

  return (
    <>
      {heading(
        canEdit && (
          <button type="button" className="btn btn-outline" onClick={() => setEditing("new")}>
            <Plus aria-hidden className="size-4" /> Add contact
          </button>
        ),
      )}
      {c.contacts.length > 5 && (
        <input
          type="search"
          aria-label="Filter contacts"
          placeholder="Filter by name, phone, email or purpose"
          className={clsx(inputClass, "mb-3")}
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setShown(CONTACTS_PAGE);
          }}
        />
      )}
      {c.contacts.length === 0 ? (
        <p className="text-sm text-ink-subtle">No contacts recorded.</p>
      ) : matching.length === 0 ? (
        <p className="text-sm text-ink-subtle">No contact matches.</p>
      ) : phone ? (
        <ul aria-label="Contacts" className="divide-y divide-line">
          {page.map((k) => (
            <li key={k.id} className="flex items-start justify-between gap-2 py-2.5">
              <div className="min-w-0">
                <p className="font-semibold text-ink">
                  {k.name}{" "}
                  <span className="text-sm font-normal text-ink-subtle">
                    · {PURPOSE_LABEL[k.purpose]}
                    {k.is_primary && " · primary"}
                  </span>
                </p>
                {k.phone && (
                  <a href={`tel:${k.phone_normalized ?? k.phone}`} className="link text-sm">
                    {k.phone}
                  </a>
                )}
                {k.email && <p className="text-sm">{k.email}</p>}
                <Receives contact={k} />
              </div>
              {rowActions(k)}
            </li>
          ))}
        </ul>
      ) : (
        <div className="overflow-x-auto rounded-control border border-line">
          <table className="w-full min-w-[40rem] border-collapse text-sm">
            <caption className="sr-only">Contacts</caption>
            <thead className="bg-brand-50/60 text-left text-xs font-semibold text-ink-subtle">
              <tr>
                <th scope="col" className="px-3 py-2">
                  Name
                </th>
                <th scope="col" className="px-3 py-2">
                  Purpose
                </th>
                <th scope="col" className="px-3 py-2">
                  Phone
                </th>
                <th scope="col" className="px-3 py-2">
                  Email
                </th>
                <th scope="col" className="px-3 py-2">
                  Receives
                </th>
                {canEdit && (
                  <th scope="col" className="px-3 py-2">
                    <span className="sr-only">Actions</span>
                  </th>
                )}
              </tr>
            </thead>
            <tbody className="divide-y divide-line">
              {page.map((k) => (
                <tr key={k.id}>
                  <td className={clsx(td, "font-semibold text-ink")}>{k.name}</td>
                  <td className={td}>
                    {PURPOSE_LABEL[k.purpose]}
                    {k.is_primary && (
                      <span className="chip ml-2 bg-brand-50 px-2 py-0.5 text-xs text-brand-700">
                        <Star aria-hidden className="size-3" /> Primary
                      </span>
                    )}
                  </td>
                  <td className={td}>{k.phone ?? "—"}</td>
                  <td className={td}>
                    {k.email ? (
                      <span className="inline-flex items-center gap-1">
                        <Mail aria-hidden className="size-3.5" /> {k.email}
                      </span>
                    ) : (
                      "—"
                    )}
                  </td>
                  <td className={td}>
                    <Receives contact={k} empty="—" />
                  </td>
                  {canEdit && <td className={clsx(td, "w-0")}>{rowActions(k)}</td>}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {matching.length > shown && (
        <div className="mt-3 flex flex-wrap items-center gap-3">
          <p className="text-sm text-ink-subtle">
            Showing {shown} of {matching.length}
          </p>
          <button
            type="button"
            className="btn btn-outline"
            onClick={() => setShown((n) => n + CONTACTS_PAGE)}
          >
            Show more
          </button>
        </div>
      )}
      {editing && (
        <ContactDialog
          customer={c}
          contact={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
          onReload={onReload}
        />
      )}
      {removing && (
        <RemoveContactDialog
          customer={c}
          contact={removing}
          onClose={() => setRemoving(null)}
          onReload={onReload}
        />
      )}
    </>
  );
}

function Receives({ contact: k, empty }: { contact: Contact; empty?: string }) {
  if (!k.receives_statements && !k.receives_invoices) return empty ? <>{empty}</> : null;
  return (
    <span className="flex flex-wrap gap-1">
      {k.receives_statements && (
        <span className="chip bg-line/60 px-2 py-0.5 text-xs">
          <FileText aria-hidden className="size-3" /> Statements
        </span>
      )}
      {k.receives_invoices && (
        <span className="chip bg-line/60 px-2 py-0.5 text-xs">
          <Receipt aria-hidden className="size-3" /> Invoices
        </span>
      )}
    </span>
  );
}

function ContactDialog({
  customer: c,
  contact,
  onClose,
  onReload,
}: {
  customer: Customer;
  contact: Contact | null;
  onClose: () => void;
  onReload: () => void;
}) {
  const add = useAddContact(c.id);
  const update = useUpdateContact(c.id);
  const save = contact ? update : add;
  const [name, setName] = useState(contact?.name ?? "");
  const [purpose, setPurpose] = useState<ContactPurpose>(contact?.purpose ?? "orders");
  const [phoneNo, setPhone] = useState(contact?.phone ?? "");
  const [email, setEmail] = useState(contact?.email ?? "");
  const [primary, setPrimary] = useState(contact?.is_primary ?? false);
  const [statements, setStatements] = useState(contact?.receives_statements ?? false);
  const [invoices, setInvoices] = useState(contact?.receives_invoices ?? false);
  const [missing, setMissing] = useState(false);
  const errors = save.error ? fieldErrors(save.error.fields) : {};
  const stale = save.error?.code === "VERSION_CONFLICT";
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={contact ? `Edit ${contact.name}` : "Add contact"}
      description={`${c.name}: changes save straight away; the other contacts stay as they are.`}
    >
      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (!name.trim()) {
            setMissing(true);
            return;
          }
          const body = {
            expected_version: c.version,
            name: name.trim(),
            purpose,
            phone: phoneNo.trim() || null,
            email: email.trim() || null,
            is_primary: primary,
            receives_statements: statements,
            receives_invoices: invoices,
          };
          if (contact) update.mutate({ contactId: contact.id, body }, { onSuccess: onClose });
          else add.mutate(body, { onSuccess: onClose });
        }}
      >
        <TextField
          label="Name"
          value={name}
          required
          error={missing ? "Enter a name." : errors.name}
          onChange={(v) => {
            setName(v);
            setMissing(false);
          }}
        />
        <SelectField
          label="Purpose"
          value={purpose}
          options={PURPOSES.map((p) => ({ value: p, label: PURPOSE_LABEL[p] }))}
          onChange={(v) => setPurpose(v as ContactPurpose)}
        />
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            label="Phone (optional)"
            value={phoneNo}
            error={errors.phone}
            placeholder="0712 345 678"
            onChange={setPhone}
          />
          <TextField
            label="Email (optional)"
            value={email}
            error={errors.email}
            onChange={setEmail}
          />
        </div>
        <div>
          <CheckboxField
            label={`Primary ${PURPOSE_LABEL[purpose].toLowerCase()} contact`}
            checked={primary}
            onChange={setPrimary}
          />
          {errors.is_primary && (
            <p className="text-sm font-semibold text-danger">{errors.is_primary}</p>
          )}
          <CheckboxField
            label="Receives statements"
            checked={statements}
            onChange={setStatements}
          />
          <CheckboxField label="Receives invoices" checked={invoices} onChange={setInvoices} />
        </div>
        {stale ? (
          <StaleNotice
            onReload={() => {
              onReload();
              onClose();
            }}
          />
        ) : (
          errors.name == null &&
          errors.phone == null &&
          errors.email == null &&
          errors.is_primary == null && <ErrorNotice error={save.error} friendly={CUSTOMER_ERROR} />
        )}
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button type="submit" className="btn btn-primary" disabled={save.isPending}>
            {save.isPending ? "Saving…" : contact ? "Save contact" : "Add contact"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function RemoveContactDialog({
  customer: c,
  contact,
  onClose,
  onReload,
}: {
  customer: Customer;
  contact: Contact;
  onClose: () => void;
  onReload: () => void;
}) {
  const remove = useRemoveContact(c.id);
  const stale = remove.error?.code === "VERSION_CONFLICT";
  return (
    <Dialog
      open
      onOpenChange={(o) => !o && onClose()}
      title={`Remove ${contact.name}?`}
      description="The customer's history keeps a record of this contact."
    >
      <div className="space-y-4">
        <p className="flex items-center gap-2 text-sm">
          <Phone aria-hidden className="size-4" />
          {[PURPOSE_LABEL[contact.purpose], contact.phone, contact.email]
            .filter(Boolean)
            .join(" · ")}
        </p>
        {stale ? (
          <StaleNotice
            onReload={() => {
              onReload();
              onClose();
            }}
          />
        ) : (
          <ErrorNotice error={remove.error} friendly={CUSTOMER_ERROR} />
        )}
        <div className="flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
          <button type="button" className="btn btn-outline" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-danger-outline"
            disabled={remove.isPending}
            onClick={() =>
              remove.mutate(
                { contactId: contact.id, expectedVersion: c.version },
                { onSuccess: onClose },
              )
            }
          >
            {remove.isPending ? "Removing…" : "Remove contact"}
          </button>
        </div>
      </div>
    </Dialog>
  );
}
