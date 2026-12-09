//! The customer form (design S3) as plain state: blank and loaded forms, the checks the
//! API makes too (KRA PIN shape, Kenyan phone numbers, one primary contact per purpose,
//! one default address, a home branch unless walk-in), and the request it sends. Field
//! keys match the API's VALIDATION_FAILED paths ("contacts[0].phone").

import type {
  ContactPurpose,
  Customer,
  CustomerRequest,
  CustomerType,
  DocumentStyle,
  PaymentTerms,
  PriceLevel,
  Weekday,
} from "./api";

export interface ContactRow {
  /** The stored contact's id when editing: it keeps its id. */
  id?: string;
  name: string;
  purpose: ContactPurpose;
  phone: string;
  email: string;
  is_primary: boolean;
  receives_statements?: boolean;
  receives_invoices?: boolean;
}

export interface AddressRow {
  label: string;
  address: string;
  town: string;
  route_id: string;
  delivery_days: Weekday[];
  is_default: boolean;
}

export interface CustomerForm {
  name: string;
  customer_type: CustomerType;
  kra_pin: string;
  ppb_licence: string;
  /** YYYY-MM-DD or empty. */
  ppb_licence_expires_on: string;
  home_branch_id: string;
  price_level: PriceLevel;
  /** Empty until chosen: the design asks for an explicit choice. */
  payment_terms: PaymentTerms | "";
  /** Branded or plain documents (BD-58). */
  document_style: DocumentStyle;
  notes: string;
  contacts: ContactRow[];
  addresses: AddressRow[];
}

export const blankContact = (purpose: ContactPurpose = "orders"): ContactRow => ({
  name: "",
  purpose,
  phone: "",
  email: "",
  is_primary: false,
});

export const blankAddress = (): AddressRow => ({
  label: "",
  address: "",
  town: "",
  route_id: "",
  delivery_days: [],
  is_default: false,
});

export function emptyForm(homeBranchId: string | null): CustomerForm {
  return {
    name: "",
    customer_type: "pharmacy",
    kra_pin: "",
    ppb_licence: "",
    ppb_licence_expires_on: "",
    home_branch_id: homeBranchId ?? "",
    price_level: "wholesale",
    payment_terms: "",
    document_style: "branded",
    notes: "",
    contacts: [{ ...blankContact("orders"), is_primary: true }],
    addresses: [{ ...blankAddress(), is_default: true }],
  };
}

export function formFrom(c: Customer): CustomerForm {
  return {
    name: c.name,
    customer_type: c.customer_type,
    kra_pin: c.kra_pin ?? "",
    ppb_licence: c.ppb_licence ?? "",
    ppb_licence_expires_on: c.ppb_licence_expires_on ?? "",
    home_branch_id: c.home_branch_id ?? "",
    price_level: c.price_level,
    payment_terms: c.payment_terms,
    document_style: c.document_style,
    notes: c.notes ?? "",
    contacts: c.contacts.map((k) => ({
      id: k.id,
      name: k.name,
      purpose: k.purpose,
      phone: k.phone ?? "",
      email: k.email ?? "",
      is_primary: k.is_primary,
      receives_statements: k.receives_statements,
      receives_invoices: k.receives_invoices,
    })),
    addresses: c.addresses.map((a) => ({
      label: a.label,
      address: a.address,
      town: a.town ?? "",
      route_id: a.route_id ?? "",
      delivery_days: [...a.delivery_days],
      is_default: a.is_default,
    })),
  };
}

/** Makes contact `i` the primary one for its purpose; the others of that purpose stop being. */
export function makePrimary(rows: ContactRow[], i: number): ContactRow[] {
  const purpose = rows[i]?.purpose;
  return rows.map((r, j) => (r.purpose === purpose ? { ...r, is_primary: j === i } : r));
}

/** Changes a contact's purpose: it gives up being primary unless its new purpose has none. */
export function changePurpose(
  rows: ContactRow[],
  i: number,
  purpose: ContactPurpose,
): ContactRow[] {
  const taken = rows.some((r, j) => j !== i && r.purpose === purpose && r.is_primary);
  return rows.map((r, j) =>
    j === i ? { ...r, purpose, is_primary: taken ? false : r.is_primary } : r,
  );
}

/** Makes address `i` the default; there is only ever one. */
export function makeDefault(rows: AddressRow[], i: number): AddressRow[] {
  return rows.map((r, j) => ({ ...r, is_default: j === i }));
}

/** Drops address `i`; the first left becomes the default if the default went. */
export function removeAddress(rows: AddressRow[], i: number): AddressRow[] {
  const left = rows.filter((_, j) => j !== i);
  if (left.length > 0 && !left.some((r) => r.is_default))
    left[0] = { ...left[0]!, is_default: true };
  return left;
}

// ------------------------------------------------------------------- checks

export const KRA_PIN_MESSAGE = "KRA PIN is 11 characters: a letter, 9 digits, a letter.";
export const PHONE_MESSAGE = "Use a Kenyan number: +254 7XX XXX XXX or 07XX XXX XXX.";

export function validKraPin(pin: string): boolean {
  return /^[A-Za-z]\d{9}[A-Za-z]$/.test(pin.trim());
}

/** "+254712345678" from any common Kenyan form, or null (mirrors the API's rule). */
export function normalizePhone(raw: string): string | null {
  const t = raw.trim();
  const plus = t.startsWith("+");
  const rest = plus ? t.slice(1) : t;
  if (!/^[\d .\-()]+$/.test(rest)) return null;
  const digits = rest.replace(/\D/g, "");
  let national: string;
  if (digits.length === 12 && digits.startsWith("254")) national = digits.slice(3);
  else if (!plus && digits.length === 10 && digits.startsWith("0")) national = digits.slice(1);
  else if (!plus && digits.length === 9) national = digits;
  else return null;
  return national.startsWith("0") ? null : `+254${national}`;
}

/** Problems the form can see before sending, keyed like the API's field errors. */
export function checkForm(f: CustomerForm): Record<string, string> {
  const e: Record<string, string> = {};
  if (!f.name.trim()) e.name = "Enter the customer's name.";
  if (f.customer_type !== "walk_in" && !f.home_branch_id)
    e.home_branch_id = "Choose a home branch.";
  if (f.kra_pin.trim() && !validKraPin(f.kra_pin)) e.kra_pin = KRA_PIN_MESSAGE;
  if (!f.payment_terms) e.payment_terms = "Choose payment terms.";
  const seen = new Set<ContactPurpose>();
  f.contacts.forEach((c, i) => {
    if (!c.name.trim()) e[`contacts[${i}].name`] = "Enter a name.";
    if (c.phone.trim() && !normalizePhone(c.phone)) e[`contacts[${i}].phone`] = PHONE_MESSAGE;
    if (c.is_primary) {
      if (seen.has(c.purpose))
        e[`contacts[${i}].is_primary`] = "Another contact is already primary for this purpose.";
      seen.add(c.purpose);
    }
  });
  if (f.addresses.filter((a) => a.is_default).length > 1)
    e["addresses.is_default"] = "Only one address can be the default.";
  f.addresses.forEach((a, i) => {
    if (!a.label.trim()) e[`addresses[${i}].label`] = "Name this address (e.g. Main shop).";
    if (!a.address.trim()) e[`addresses[${i}].address`] = "Enter the address.";
  });
  return e;
}

const opt = (s: string) => (s.trim() ? s.trim() : null);

/** The request: the whole record (an edit replaces every field, contact and address). */
export function toRequest(
  f: CustomerForm,
  extra: { expected_version?: number; confirm_not_duplicate?: boolean } = {},
): CustomerRequest {
  return {
    name: f.name.trim(),
    customer_type: f.customer_type,
    kra_pin: opt(f.kra_pin)?.toUpperCase() ?? null,
    ppb_licence: opt(f.ppb_licence),
    ppb_licence_expires_on: opt(f.ppb_licence_expires_on),
    home_branch_id: f.customer_type === "walk_in" ? null : f.home_branch_id || null,
    price_level: f.price_level,
    payment_terms: f.payment_terms || "cash",
    document_style: f.document_style,
    notes: opt(f.notes),
    contacts: f.contacts.map((c) => ({
      ...(c.id ? { id: c.id } : {}),
      name: c.name.trim(),
      purpose: c.purpose,
      phone: opt(c.phone),
      email: opt(c.email),
      is_primary: c.is_primary,
      receives_statements: !!c.receives_statements,
      receives_invoices: !!c.receives_invoices,
    })),
    addresses: f.addresses.map((a) => ({
      label: a.label.trim(),
      address: a.address.trim(),
      town: opt(a.town),
      route_id: a.route_id || null,
      delivery_days: a.delivery_days,
      is_default: a.is_default,
    })),
    ...(extra.expected_version != null ? { expected_version: extra.expected_version } : {}),
    ...(extra.confirm_not_duplicate ? { confirm_not_duplicate: true } : {}),
  };
}
