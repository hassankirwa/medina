//! What "Add new customer" on the order form asks and sends (see NewCustomerBox): four things
//! typed, turned into the whole customer record the API wants. The customer pays first (cash
//! terms), belongs to the order's branch and needs no licence to be sold to.

import type { CustomerRequest, CustomerType } from "../customers/api";
import { normalizePhone, PHONE_MESSAGE } from "../customers/customerForm";

/** The kinds of business Medina sells to (no walk-in account: nobody walks in). */
export const NEW_CUSTOMER_TYPES: CustomerType[] = [
  "pharmacy",
  "clinic",
  "hospital",
  "retail_outlet",
];

export interface NewCustomerForm {
  name: string;
  customer_type: CustomerType;
  phone: string;
  location: string;
}

export function checkNewCustomer(f: NewCustomerForm): Record<string, string> {
  const e: Record<string, string> = {};
  if (!f.name.trim()) e.name = "Enter the customer's name.";
  if (!f.phone.trim()) e.phone = "Enter a phone number.";
  else if (!normalizePhone(f.phone)) e.phone = PHONE_MESSAGE;
  if (!f.location.trim()) e.location = "Say where to deliver.";
  else if (f.location.trim().length > 300) e.location = "300 characters at most.";
  return e;
}

/** The whole customer record the API asks for, from the four things typed. */
export function newCustomerRequest(
  f: NewCustomerForm,
  branchId: string,
  confirmNotDuplicate = false,
): CustomerRequest {
  return {
    name: f.name.trim(),
    customer_type: f.customer_type,
    kra_pin: null,
    ppb_licence: null,
    ppb_licence_expires_on: null,
    home_branch_id: branchId,
    // A retail outlet buys at retail prices; the others at wholesale. Finance can change it.
    price_level: f.customer_type === "retail_outlet" ? "retail" : "wholesale",
    // Pays first until finance gives credit.
    payment_terms: "cash",
    document_style: "branded",
    notes: null,
    contacts: [
      {
        name: f.name.trim(),
        purpose: "orders",
        phone: f.phone.trim(),
        email: null,
        is_primary: true,
        receives_statements: false,
        receives_invoices: false,
      },
    ],
    addresses: [
      {
        label: "Main",
        address: f.location.trim(),
        town: null,
        route_id: null,
        delivery_days: [],
        is_default: true,
      },
    ],
    ...(confirmNotDuplicate ? { confirm_not_duplicate: true } : {}),
  };
}
