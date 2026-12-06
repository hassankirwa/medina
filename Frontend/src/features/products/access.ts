import type { Me } from "../../api/client";
import { effectivePermissions } from "../me/access";
import { useCurrentMe } from "../me/MeContext";

export interface CatalogueAccess {
  read: boolean;
  draft: boolean;
  approve: boolean;
  /** Stewards: anyone who drafts or reviews. */
  steward: boolean;
  stock: boolean;
  batches: boolean;
  audit: boolean;
  /** Catalogue import: stage files, parse, draft (`imports.stage`). */
  importStage: boolean;
  /** Catalogue import: approve dosage-form mappings (`imports.approve`). */
  importApprove: boolean;
  /** Post stock adjustments (`inventory.adjust.post`). */
  adjust: boolean;
  /** Selling prices: `pricing.quote` at a branch, `pricing.manage` or `pricing.approve`. */
  prices: boolean;
  /** Cost, margin and value at cost: `pricing.manage` or `pricing.approve` (BD-43). */
  cost: boolean;
  /** Propose price changes (`pricing.manage`, BD-42). */
  priceManage: boolean;
}

export function catalogueAccess(me: Me): CatalogueAccess {
  const p = effectivePermissions(me);
  const draft = p.has("catalogue.draft");
  const approve = p.has("catalogue.approve");
  const org = me.organization_permissions;
  const cost = org.includes("pricing.manage") || org.includes("pricing.approve");
  return {
    read: p.has("catalogue.read") || draft || approve,
    draft,
    approve,
    steward: draft || approve,
    stock: p.has("inventory.stock.read"),
    batches: p.has("inventory.batch.read"),
    audit: p.has("audit.read"),
    importStage: p.has("imports.stage"),
    importApprove: p.has("imports.approve"),
    adjust: p.has("inventory.adjust.post"),
    prices: cost || anywhere(me, "pricing.quote"),
    cost,
    priceManage: me.organization_permissions.includes("pricing.manage"),
  };
}

/** Held organization-wide or at any branch: the API's own test for price reads. */
function anywhere(me: Me, perm: string): boolean {
  return (
    me.organization_permissions.includes(perm) ||
    me.branches.some((b) => b.permissions.includes(perm))
  );
}

export function useCatalogueAccess(): CatalogueAccess {
  return catalogueAccess(useCurrentMe());
}
