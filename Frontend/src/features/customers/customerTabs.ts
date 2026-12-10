//! The customer page's tab registry (plan `customer-hub` H1; BD-56): each module adds its tab
//! here, with whether it is built yet, who may see it and what it counts in the summary. A tab
//! appears only once its module is built and the user may read it. Screens render the visible
//! tabs in this order; the page picks the component by id.

import type { Me } from "../../api/client";
import type { CustomerHubSummary } from "./hubApi";
import type { CustomerTab } from "./labels";
import { TAB_LABEL } from "./labels";
import { financeAccess } from "../finance/finance";
import { salesAccess } from "../sales/orders";

export interface CustomerTabDef {
  id: CustomerTab;
  label: string;
  /** The module behind the tab is built. */
  available: boolean;
  /** The user may see the tab (the API still checks every read). */
  permitted: (me: Me) => boolean;
  /** A number shown beside the label, from the summary; none when null. */
  count?: (s: CustomerHubSummary) => number | null;
}

const has = (me: Me, permission: string) =>
  me.organization_permissions.includes(permission) ||
  me.branches.some((b) => b.permissions.includes(permission));

const readsCustomers = (me: Me) => has(me, "customers.read");

export const CUSTOMER_TAB_REGISTRY: readonly CustomerTabDef[] = [
  { id: "overview", label: TAB_LABEL.overview, available: true, permitted: readsCustomers },
  {
    id: "orders",
    label: TAB_LABEL.orders,
    available: true,
    permitted: (me) => readsCustomers(me) && salesAccess(me).read,
  },
  {
    id: "calls",
    label: TAB_LABEL.calls,
    available: true,
    permitted: (me) => readsCustomers(me) && has(me, "sales.callback.manage"),
  },
  {
    id: "pricing",
    label: TAB_LABEL.pricing,
    available: true,
    // The tab explains what someone without price access can't see.
    permitted: readsCustomers,
    count: (s) => s.counts.active_agreements ?? null,
  },
  { id: "credit", label: TAB_LABEL.credit, available: true, permitted: readsCustomers },
  {
    // Finance's ledger behind the balance (F9a), for those who read the books.
    id: "account",
    label: TAB_LABEL.account,
    available: true,
    permitted: (me) => readsCustomers(me) && financeAccess(me).read,
  },
  {
    id: "documents",
    label: TAB_LABEL.documents,
    available: true,
    permitted: readsCustomers,
    count: (s) => s.counts.documents,
  },
  { id: "history", label: TAB_LABEL.history, available: true, permitted: readsCustomers },
];

/** The tabs this user sees, in order. */
export function visibleTabs(
  me: Me,
  registry: readonly CustomerTabDef[] = CUSTOMER_TAB_REGISTRY,
): CustomerTabDef[] {
  return registry.filter((t) => t.available && t.permitted(me));
}

/** The tab to show for `?tab=`: the asked one when visible, else the first visible. */
export function tabToShow(asked: CustomerTab, visible: readonly CustomerTabDef[]): CustomerTab {
  return visible.some((t) => t.id === asked) ? asked : (visible[0]?.id ?? "overview");
}
