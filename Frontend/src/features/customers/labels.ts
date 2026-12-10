//! Customer words and rules the screens share: type, status, terms and price level labels,
//! the reference shapes (CUS-00118), who may do what to a customer, and the history's
//! action labels. The API enforces every permission; these only decide what to show.

import type { Me } from "../../api/client";
import { canAt } from "../products/stockAdjust";
import type {
  ContactPurpose,
  CustomerStatus,
  CustomerType,
  DocumentStyle,
  PaymentTerms,
  PriceLevel,
  Weekday,
} from "./api";

export const CUSTOMER_TYPES: CustomerType[] = [
  "pharmacy",
  "clinic",
  "hospital",
  "retail_outlet",
  "walk_in",
];
export const TYPE_LABEL: Record<CustomerType, string> = {
  pharmacy: "Pharmacy",
  clinic: "Clinic",
  hospital: "Hospital",
  retail_outlet: "Retail outlet",
  walk_in: "Walk-in",
};

/** BD-58: plain documents carry no Medina name, logo, address or contacts. */
export const DOCUMENT_STYLES: DocumentStyle[] = ["branded", "plain"];
export const DOCUMENT_STYLE_LABEL: Record<DocumentStyle, string> = {
  branded: "Branded (Medina name and logo)",
  plain: "Plain (no Medina branding)",
};

export const CUSTOMER_STATUSES: CustomerStatus[] = ["active", "on_hold", "blocked"];
export const STATUS_LABEL: Record<CustomerStatus, string> = {
  active: "Active",
  on_hold: "On hold",
  blocked: "Blocked",
};
export const STATUS_TONE: Record<CustomerStatus, string> = {
  active: "bg-success-50 text-success",
  on_hold: "bg-warning-50 text-warning",
  blocked: "bg-danger-50 text-danger",
};

export const PAYMENT_TERMS: PaymentTerms[] = ["cash", "days7", "days14", "days30", "days60"];
export const TERMS_LABEL: Record<PaymentTerms, string> = {
  cash: "Cash",
  days7: "7-day terms",
  days14: "14-day terms",
  days30: "30-day terms",
  days60: "60-day terms",
};

export const PRICE_LEVELS: PriceLevel[] = ["wholesale", "retail"];
export const LEVEL_LABEL: Record<PriceLevel, string> = {
  wholesale: "Wholesale",
  retail: "Retail",
};

export const PURPOSES: ContactPurpose[] = ["orders", "accounts", "deliveries", "owner"];
export const PURPOSE_LABEL: Record<ContactPurpose, string> = {
  orders: "Orders",
  accounts: "Accounts",
  deliveries: "Deliveries",
  owner: "Owner",
};

export const WEEKDAYS: Weekday[] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];
export const DAY_LABEL: Record<Weekday, string> = {
  mon: "Mon",
  tue: "Tue",
  wed: "Wed",
  thu: "Thu",
  fri: "Fri",
  sat: "Sat",
  sun: "Sun",
};

/** "Tue · Fri", in week order. */
/** Why a customer may be a duplicate. */
export const DUPLICATE_REASON: Record<string, string> = {
  same_name: "same name",
  same_phone: "same phone number",
  same_kra_pin: "same KRA PIN",
};

export function daysLabel(days: Weekday[]): string {
  return WEEKDAYS.filter((d) => days.includes(d))
    .map((d) => DAY_LABEL[d])
    .join(" · ");
}

export function isCustomerType(v: unknown): v is CustomerType {
  return CUSTOMER_TYPES.includes(v as CustomerType);
}
export function isCustomerStatus(v: unknown): v is CustomerStatus {
  return CUSTOMER_STATUSES.includes(v as CustomerStatus);
}

export const CUSTOMER_ERROR: Record<string, string> = {
  VERSION_CONFLICT: "Someone changed this customer. Reload to see their changes.",
  POSSIBLE_DUPLICATE: "This may be a customer Medina already has.",
  DUPLICATE_CODE: "Another customer already has this code from the previous system.",
  NOT_FOUND: "This customer doesn't exist, or you can't see it.",
};

// ------------------------------------------------------------------- who may do what

/** Holds a permission at a customer's home branch; a walk-in account (no home) at any. */
function atHome(me: Me, home: string | null | undefined, permission: string): boolean {
  if (me.organization_permissions.includes(permission)) return true;
  if (home) return canAt(me, home, permission);
  return me.branches.some((b) => b.permissions.includes(permission));
}

export interface CustomerAccess {
  /** Reads every customer: `customers.read` at one branch at least. */
  read: boolean;
  /** May create a customer at some branch. */
  create: boolean;
  edit: (home: string | null | undefined) => boolean;
  hold: (home: string | null | undefined) => boolean;
  block: boolean;
  /** Checks a customer list file: `imports.stage` and `customers.manage` somewhere. */
  importStage: boolean;
  /** Applies a checked file: `imports.approve`. */
  importApply: boolean;
}

export function customerAccess(me: Me): CustomerAccess {
  const anywhere = (p: string) =>
    me.organization_permissions.includes(p) || me.branches.some((b) => b.permissions.includes(p));
  return {
    read: anywhere("customers.read"),
    create: anywhere("customers.manage"),
    edit: (home) => atHome(me, home, "customers.manage"),
    hold: (home) => atHome(me, home, "customers.hold"),
    block: anywhere("customers.block"),
    importStage: anywhere("imports.stage") && anywhere("customers.manage"),
    importApply: anywhere("imports.approve"),
  };
}

/** What a user may move a customer to from its status, and the button words. */
export function statusActions(
  status: CustomerStatus,
  can: { hold: boolean; block: boolean },
): Array<{ to: CustomerStatus; label: string }> {
  const out: Array<{ to: CustomerStatus; label: string }> = [];
  if (status === "active" && can.hold) out.push({ to: "on_hold", label: "Put on hold" });
  if (status === "on_hold" && can.hold) out.push({ to: "active", label: "Release hold" });
  if (status !== "blocked" && can.block) out.push({ to: "blocked", label: "Block" });
  if (status === "blocked" && can.block) out.push({ to: "active", label: "Unblock" });
  return out;
}

// ------------------------------------------------------------------- history

const ACTIONS: Record<string, string> = {
  "customer.created": "Customer created",
  "customer.updated": "Details changed",
  "customer.held": "Put on hold",
  "customer.released": "Hold released",
  "customer.blocked": "Blocked",
  "customer.unblocked": "Unblocked",
  "customer.document_added": "Document added",
  "customer.document_removed": "Document removed",
};

export function historyLabel(action: string): string {
  return (
    ACTIONS[action] ??
    action
      .replace(/^customer\./, "")
      .replace(/[._]/g, " ")
      .replace(/^\w/, (c) => c.toUpperCase())
  );
}

// ------------------------------------------------------------------- detail tabs

export const CUSTOMER_TABS = [
  "overview",
  "orders",
  "calls",
  "pricing",
  "credit",
  "documents",
  "account",
  "history",
] as const;
export type CustomerTab = (typeof CUSTOMER_TABS)[number];

export const TAB_LABEL: Record<CustomerTab, string> = {
  overview: "Overview",
  orders: "Orders",
  calls: "Calls & callbacks",
  pricing: "Pricing",
  credit: "Credit",
  documents: "Documents",
  account: "Account",
  history: "History",
};

export function isCustomerTab(v: unknown): v is CustomerTab {
  return CUSTOMER_TABS.includes(v as CustomerTab);
}
