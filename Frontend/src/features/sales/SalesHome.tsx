//! /sales, where the Sales tile lands (plan `sales-module-unified`): the call desk for an agent,
//! the orders for everyone else; the shell says "no access" to someone with neither.

import { Navigate } from "@tanstack/react-router";
import { useCurrentMe } from "../me/MeContext";
import { SalesShell } from "./SalesShell";
import { salesHome, salesModuleOpen, salesTabs } from "./salesTabs";

export function SalesHome() {
  const tabs = salesTabs(useCurrentMe());
  if (!salesModuleOpen(tabs)) return <SalesShell>{null}</SalesShell>;
  return <Navigate to={salesHome(tabs)} replace />;
}
