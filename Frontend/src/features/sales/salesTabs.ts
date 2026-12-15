//! The Sales module's tabs and who may open what (plan `sales-module-unified`): pure, so it is
//! unit-tested; SalesShell draws them.

import type { Me } from "../../api/client";
import { customerAccess } from "../customers/labels";
import { telesalesAccess } from "../telesales/telesales";
import { salesAccess } from "./orders";

export type SalesTab = "desk" | "orders" | "callbacks" | "history" | "backorders" | "customers";

/** Which rights a screen needs: the call desk's, the orders', or the customer list's. */
export type SalesNeed = "calls" | "orders" | "customers";

export interface SalesTabs {
  desk: boolean;
  orders: boolean;
  callbacks: boolean;
  history: boolean;
  backorders: boolean;
  customers: boolean;
}

/** The tabs the user may open. Pure, so it is unit-tested. */
export function salesTabs(me: Me): SalesTabs {
  const calls = telesalesAccess(me).any;
  const orders = salesAccess(me);
  return {
    desk: calls,
    orders: orders.read,
    callbacks: calls,
    history: calls,
    backorders: orders.backorders,
    customers: customerAccess(me).read,
  };
}

/** The module opens for anyone with the call desk or the orders. */
export function salesModuleOpen(tabs: SalesTabs): boolean {
  return tabs.desk || tabs.orders;
}

/** Whether the user may open a screen that needs `need`. */
export function mayOpen(tabs: SalesTabs, need: SalesNeed): boolean {
  if (!salesModuleOpen(tabs)) return false;
  return need === "calls" ? tabs.desk : need === "orders" ? tabs.orders : tabs.customers;
}

/** Where the Sales tile lands: the call desk for an agent, else the orders. */
export function salesHome(tabs: SalesTabs): "/telesales" | "/sales/orders" {
  return tabs.desk ? "/telesales" : "/sales/orders";
}
