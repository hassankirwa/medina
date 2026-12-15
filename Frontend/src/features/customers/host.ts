//! Which module frames the customer list and detail (plan `sales-module-unified`): their own
//! Customers module, or the Sales module's Customers tab (/sales/customers). The screens are
//! the same; the frame and the list/detail links follow the host.

import { createContext, useContext } from "react";

export type CustomersHost = "customers" | "sales";

export const CustomersHostContext = createContext<CustomersHost>("customers");

export function useCustomersHost(): CustomersHost {
  return useContext(CustomersHostContext);
}

/** The list and detail paths in the host module. */
export function customerPaths(host: CustomersHost) {
  return host === "sales"
    ? ({ list: "/sales/customers", detail: "/sales/customers/$customerId" } as const)
    : ({ list: "/customers", detail: "/customers/$customerId" } as const);
}
