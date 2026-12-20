//! The workspace modules from "Borderless Medina Workspace Dashboard".
//! A module shows when the user holds any of its permissions in the working
//! branch or organization. Modules added beyond the design (My Tasks, Planning,
//! Quality, Audit Trail) come from the access model and FRONTEND_PLAN Appendix A.
//! Catalogue import is a tab of Products, not a module (2026-11-27); opening
//! balances will belong to Inventory. Inventory holds the stock screens
//! that were tabs of Products until 2026-12-15 (plan `inventory-module`). Finance (plan `finance`) holds receivables,
//! payables and payments; it shows to those who read or keep the books.

import {
  ArrowLeftRight,
  Boxes,
  Calculator,
  ChartColumn,
  ChartSpline,
  ClipboardCheck,
  ClipboardList,
  Handshake,
  Headset,
  Pill,
  ScrollText,
  Settings,
  ShieldCheck,
  Tag,
  Truck,
  UserCog,
  Users,
  Warehouse,
  type LucideIcon,
} from "lucide-react";

export interface ModuleDef {
  id: string;
  label: string;
  icon: LucideIcon;
  description: string;
  /** Any one of these makes the module visible. */
  permissions: string[];
  /** Extra search words. */
  keywords: string[];
  /** Backend work this module waits for (FRONTEND_PLAN Appendix A). */
  arrivesWith: string;
  /** First screens planned for it. */
  planned: string[];
  /** "later": outside the current scope; shown muted, for awareness only. */
  phase?: "later";
}

// Every permission that approves or decides someone else's work.
const APPROVALS = [
  "catalogue.approve",
  "customers.credit.approve",
  "pricing.approve",
  "imports.approve",
  "procurement.po.approve",
  "sales.order.approve_exception",
  "transfers.approve",
  "inventory.count.approve",
  "inventory.quality.release",
  "planning.suggestion.approve",
];

// Work listed in My Tasks beside the approvals: dispatching transfers, picking, packing and
// sending out orders, receiving deliveries.
const TASK_WORK = [
  "transfers.dispatch",
  "inventory.pick",
  "inventory.dispatch.post",
  "inventory.receive.post",
];

export const modules: ModuleDef[] = [
  {
    id: "my-tasks",
    label: "My Tasks",
    icon: ClipboardCheck,
    description:
      "Everything waiting for you in one place: approvals to decide, and warehouse and receiving work to do.",
    permissions: [...APPROVALS, ...TASK_WORK],
    keywords: ["approvals", "inbox", "review", "pending", "checker"],
    arrivesWith:
      "Built: price changes, agreements, credit limits, transfers, purchase orders, catalogue and quality release; order exceptions join with sales orders",
    planned: ["Approvals inbox", "Done by me", "Discount exceptions"],
  },
  {
    // Telesales and Sales Orders were two tiles until 2026-12-15 (plan `sales-module-unified`):
    // one module now, its tabs shown by the user's rights; /m/telesales and /m/sales-orders
    // redirect.
    id: "sales",
    label: "Sales",
    icon: Headset,
    description:
      "Your call desk and every order: phone, WhatsApp, email and walk-in, callbacks and backorders.",
    permissions: [
      "sales.callback.manage",
      "sales.order.create",
      "sales.order.confirm",
      "sales.order.approve_exception",
    ],
    keywords: [
      "telesales",
      "calls",
      "callback",
      "phone",
      "desk",
      "orders",
      "whatsapp",
      "email",
      "walk-in",
      "quote",
      "backorders",
    ],
    arrivesWith:
      "Sales slice 2: call desk, calls, callbacks, orders, review and confirm, approvals and backorders are built",
    planned: ["My call desk", "Sales orders", "Order detail", "Callbacks", "Call history"],
  },
  {
    id: "customers",
    label: "Customers",
    icon: Users,
    description: "Pharmacies and clinics you serve: contacts, delivery routes, terms and credit.",
    permissions: ["customers.read", "customers.manage"],
    keywords: ["pharmacy", "clients", "accounts", "credit"],
    arrivesWith: "Sales slice 1: customer records are ready; credit and price agreements are next",
    planned: ["Customer list", "Customer detail", "New customer", "Credit", "Price agreements"],
  },
  {
    id: "products",
    label: "Products",
    icon: Pill,
    description: "The approved catalogue: medicines, packs, barcodes and their review.",
    // Catalogue import is a tab of Products (catalogue editors), not a module of its own.
    permissions: [
      "catalogue.read",
      "catalogue.draft",
      "catalogue.approve",
      "imports.stage",
      "imports.approve",
    ],
    keywords: [
      "catalogue",
      "medicine",
      "sku",
      "barcode",
      "brand",
      "import",
      "legacy",
      "pharmacore",
    ],
    arrivesWith: "Increment 2 (catalogue): the API is ready; screens are next",
    planned: ["Product browser", "Catalogue management", "Review queue", "Duplicate flags"],
  },
  {
    id: "pricing",
    label: "Pricing & Margins",
    icon: Tag,
    description: "Price rules, customer agreements and the reason behind every price.",
    permissions: ["pricing.manage", "pricing.override"],
    keywords: ["price", "margin", "discount", "agreement"],
    arrivesWith: "Increment 4 (customers and pricing)",
    planned: ["Price rules", "Customer agreements", "Quote explainer"],
  },
  {
    id: "inventory",
    label: "Inventory",
    icon: Boxes,
    description:
      "How much we hold and where: stock on hand, batches and expiry, movements, adjustments and transfers.",
    permissions: [
      "inventory.stock.read",
      "inventory.batch.read",
      "inventory.adjust.post",
      "transfers.request",
      "transfers.approve",
      "transfers.dispatch",
      "transfers.receive",
      "inventory.count.post",
      "inventory.count.approve",
    ],
    keywords: [
      "stock",
      "stock take",
      "batch",
      "expiry",
      "count",
      "quarantine",
      "transfer",
      "adjustment",
      "movement",
    ],
    arrivesWith:
      "Built: overview, stock on hand, batches, movements, adjustments, transfers and stock take",
    planned: ["Stock overview", "Stock on hand", "Stock movements"],
  },
  {
    id: "warehouse",
    label: "Warehouse",
    icon: Warehouse,
    description: "Allocation, picking, packing checks and goods receiving.",
    permissions: [
      "inventory.pick",
      "inventory.receive.post",
      "inventory.dispatch.post",
      "inventory.quality.release",
      // A head of branch checks the packing.
      "sales.order.approve_exception",
    ],
    keywords: ["pick", "receive", "grn", "putaway", "scan"],
    arrivesWith: "Sales slice 3 (picking and packing) and procurement (receiving)",
    planned: ["Warehouse board", "Pick list", "Goods receiving (phone)", "Packing check"],
  },
  {
    id: "quality",
    label: "Quality",
    icon: ShieldCheck,
    description: "Quarantine, quality release, returns disposition and batch recalls.",
    permissions: ["inventory.quality.release"],
    keywords: ["quarantine", "release", "recall", "returns", "damaged", "expired"],
    arrivesWith: "Increment 7 (quality release) and increment 8 (returns)",
    planned: ["Quarantine queue", "Release or block", "Returns disposition", "Batch trace"],
  },
  {
    id: "procurement",
    label: "Procurement",
    icon: ClipboardList,
    description: "Purchase planning, requests, approvals, purchase orders and receipts.",
    permissions: ["procurement.po.read", "procurement.po.draft", "procurement.po.approve"],
    keywords: ["purchase", "po", "lpo", "buying", "request"],
    arrivesWith: "Increment 7 (suppliers, purchasing and receiving)",
    planned: ["Purchase planning", "Purchase request", "Request approval", "Purchase order"],
  },
  {
    id: "suppliers",
    label: "Suppliers",
    icon: Handshake,
    description: "Supplier contacts by purpose, products, lead times and performance.",
    permissions: ["procurement.supplier.manage", "procurement.po.read"],
    keywords: ["vendor", "supplier", "quotation"],
    arrivesWith: "Increment 7 (suppliers, purchasing and receiving)",
    planned: ["Supplier list", "Supplier detail", "Supplier products"],
  },
  {
    id: "planning",
    label: "Planning",
    icon: ChartSpline,
    description:
      "Replenishment suggestions with their arithmetic shown: branch top-ups, allocation and buying.",
    permissions: ["planning.replenishment.run", "planning.suggestion.approve"],
    keywords: ["replenishment", "forecast", "cover", "reorder", "allocation", "excess"],
    arrivesWith: "Increments 9–10 (demand history and replenishment)",
    planned: [
      "Branch replenishment",
      "Warehouse allocation",
      "Central purchasing plan",
      "Excess review",
    ],
  },
  {
    id: "branch-transfers",
    label: "Branch Transfers",
    icon: ArrowLeftRight,
    description: "Requests between branches and main, dispatch and receipt at the branch.",
    permissions: ["transfers.approve", "transfers.dispatch"],
    keywords: ["transfer", "requisition", "replenish", "branch"],
    arrivesWith: "Built: requests, approval, dispatch and receipt (Inventory → Transfers)",
    planned: ["Transfers list", "Branch requisition", "Transfer receipt"],
  },
  {
    id: "dispatch",
    label: "Dispatch & Delivery",
    icon: Truck,
    description: "Orders ready to leave, delivery runs, delivery notes and proof of delivery.",
    permissions: ["inventory.dispatch.post", "inventory.issue.post"],
    keywords: ["delivery", "dispatch", "vehicle", "route"],
    arrivesWith: "Sales slice 3 (dispatch and delivery)",
    planned: ["Dispatch queue", "Delivery run", "Proof of delivery"],
  },
  {
    id: "finance",
    label: "Finance",
    icon: Calculator,
    description:
      "Receivables and payables: journals, invoices, payments, statements and supplier bills.",
    // A branch counter (finance.counter) opens it for the counter receipt only; a collector
    // (finance.collections) for the collections worklist only.
    permissions: ["finance.read", "finance.manage", "finance.counter", "finance.collections"],
    keywords: [
      "accounts",
      "receivables",
      "payables",
      "statements",
      "ledger",
      "journals",
      "mpesa",
      "m-pesa",
    ],
    arrivesWith: "Finance plan, phase 2",
    planned: ["Journal entries", "Invoices", "Payments", "Statements"],
  },
  {
    id: "reports",
    label: "Reports",
    icon: ChartColumn,
    description: "Sales, stock, expiry, lost demand and procurement reports.",
    // Managers' reports; the audit log has its own module (Audit Trail).
    permissions: ["accounts.read", "planning.suggestion.approve", "procurement.po.approve"],
    keywords: ["report", "export", "analytics"],
    arrivesWith: "Increment 5 onwards",
    planned: ["Report library", "Sales report", "Stock and expiry report"],
  },
  {
    id: "user-admin",
    label: "User Administration",
    icon: UserCog,
    description: "Invite people, give roles and branch access, suspend and audit.",
    permissions: ["identity.user.read", "identity.user.manage"],
    keywords: ["users", "roles", "access", "invite", "suspend"],
    arrivesWith: "Increment 1 (identity and access): the API is ready; screens are next",
    planned: ["Users list", "Invite user", "User detail", "Roles and permissions"],
  },
  {
    id: "audit",
    label: "Audit Trail",
    icon: ScrollText,
    description: "Who did what, when and where: every change, read-only and append-only.",
    permissions: ["audit.read"],
    keywords: ["audit", "history", "log", "evidence", "who"],
    arrivesWith: "Increment 1 (audit events): the API is ready; screens are next",
    planned: ["Audit log", "Event detail", "Record history"],
  },
  {
    id: "settings",
    label: "System Settings",
    icon: Settings,
    description:
      "Document details (logo, address, brand colour), then branches, locations and other governed settings.",
    // Documents is built (plan purchase-order-documents E.3): finance keeps it, so its
    // readers, makers and approvers see the module too.
    permissions: [
      "organization.branch.manage",
      "finance.read",
      "finance.manage",
      "finance.approve",
    ],
    keywords: [
      "settings",
      "documents",
      "logo",
      "letterhead",
      "brand",
      "branches",
      "locations",
      "configuration",
    ],
    arrivesWith:
      "Built: Documents; branches and locations with increment 1, other governed settings with ADR 0007",
    planned: ["Documents", "Branches and locations", "Branch sync status"],
  },
];

/** Modules the user may open, current phase and later phase together. */
export function visibleModules(perms: Set<string>): ModuleDef[] {
  return modules.filter((m) => m.permissions.some((p) => perms.has(p)));
}

export function matchModules(list: ModuleDef[], query: string): ModuleDef[] {
  const q = query.trim().toLowerCase();
  if (!q) return list;
  return list.filter((m) => [m.label, ...m.keywords].some((w) => w.toLowerCase().includes(q)));
}

export function findModule(id: string): ModuleDef | undefined {
  return modules.find((m) => m.id === id);
}

/** Built modules open their own screens; the rest open their placeholder page. */
/** Built modules open their own screens; the rest open the "coming" page. */
const BUILT = {
  "my-tasks": "/tasks",
  products: "/products",
  customers: "/customers",
  sales: "/sales",
  finance: "/finance",
  procurement: "/procurement",
  suppliers: "/procurement/suppliers",
  inventory: "/inventory",
  // Transfers live in Inventory; the tile stays for approvers and dispatchers who look for it.
  "branch-transfers": "/inventory/transfers",
  warehouse: "/warehouse",
  dispatch: "/dispatch",
  quality: "/procurement/quarantine",
  settings: "/settings",
} as const;

export function moduleLink(id: string) {
  const to = BUILT[id as keyof typeof BUILT];
  return to ? ({ to } as const) : ({ to: "/m/$moduleId", params: { moduleId: id } } as const);
}
