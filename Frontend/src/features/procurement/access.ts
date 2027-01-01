//! What the signed-in user may do in Procurement. The API enforces every rule;
//! this only decides what to show. Receiving and release are branch permissions,
//! so they follow the working branch.

import type { Me } from "../../api/client";
import { effectivePermissions } from "../me/access";
import { useCurrentMe } from "../me/MeContext";

export interface ProcurementAccess {
  /** Orders, receipts and suppliers can be listed (`procurement.po.read` or supplier managers). */
  read: boolean;
  /** Create and edit suppliers and their items (`procurement.supplier.manage`). */
  suppliers: boolean;
  /** Draft, submit, issue, cancel and close orders (`procurement.po.draft`). */
  draft: boolean;
  /** Approve or return submitted orders (`procurement.po.approve`). */
  approve: boolean;
  /** Record and post goods receipts at the working branch (`inventory.receive.post`). */
  receive: boolean;
  /** Release or hold quarantined stock at the working branch (`inventory.quality.release`). */
  release: boolean;
  /** Check a supplier list file (`imports.stage` and `procurement.supplier.manage`). */
  importStage: boolean;
  /** Apply a checked file (`imports.approve`). */
  importApply: boolean;
}

export function procurementAccess(me: Me): ProcurementAccess {
  const p = effectivePermissions(me);
  const suppliers = p.has("procurement.supplier.manage");
  return {
    read: p.has("procurement.po.read") || suppliers,
    suppliers,
    draft: p.has("procurement.po.draft"),
    approve: p.has("procurement.po.approve"),
    receive: p.has("inventory.receive.post"),
    release: p.has("inventory.quality.release"),
    importStage: p.has("imports.stage") && suppliers,
    importApply: p.has("imports.approve"),
  };
}

export function useProcurementAccess(): ProcurementAccess {
  return procurementAccess(useCurrentMe());
}
