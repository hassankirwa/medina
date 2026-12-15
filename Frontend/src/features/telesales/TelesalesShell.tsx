//! The call desk screens sit in the Sales module (plan `sales-module-unified`): this is the
//! Sales frame with the call desk's rights check.

import type { ReactNode } from "react";
import type { Crumb } from "../../layout/AppShell";
import { SalesShell } from "../sales/SalesShell";

export type TelesalesTab = "desk" | "callbacks" | "history";

export function TelesalesShell({
  crumbs,
  tab,
  children,
}: {
  crumbs?: Crumb[];
  tab?: TelesalesTab;
  children: ReactNode;
}) {
  return (
    <SalesShell tab={tab} need="calls" crumbs={crumbs}>
      {children}
    </SalesShell>
  );
}
