import type { Me } from "../../api/client";
import { effectivePermissions } from "../me/access";
import { useCurrentMe } from "../me/MeContext";
import { pricingAccess } from "./pricingLabels";

export interface CatalogueAccess {
  read: boolean;
  draft: boolean;
  approve: boolean;
  /** Catalogue editors: anyone who drafts or reviews catalogue records. */
  catalogueEditor: boolean;
  stock: boolean;
  batches: boolean;
  audit: boolean;
  /** Catalogue import: stage files, parse, draft (`imports.stage`). */
  importStage: boolean;
  /** Catalogue import: approve dosage-form mappings (`imports.approve`). */
  importApprove: boolean;
  /** Link imported items to suppliers (`procurement.supplier.manage`). */
  supplierManage: boolean;
  /** Post stock adjustments (`inventory.adjust.post`). */
  adjust: boolean;
  /** Selling prices: `pricing.quote` at a branch, `pricing.manage` or `pricing.approve`. */
  prices: boolean;
  /** Cost, margin and value at cost: `pricing.manage` or `pricing.approve` (BD-43). */
  cost: boolean;
  /** Propose price changes (`pricing.manage`, BD-42). */
  priceManage: boolean;
  /** Read stock transfers: a transfer permission or stock read at any site. */
  transfers: boolean;
  /** Request transfers to a branch (`transfers.request`). */
  transferRequest: boolean;
  /** Count or review stock counts somewhere (`inventory.count.post` or `.approve`). */
  counts: boolean;
}

export function catalogueAccess(me: Me): CatalogueAccess {
  const p = effectivePermissions(me);
  const draft = p.has("catalogue.draft");
  const approve = p.has("catalogue.approve");
  const pricing = pricingAccess(me);
  const cost = pricing.cost;
  return {
    read: p.has("catalogue.read") || draft || approve,
    draft,
    approve,
    catalogueEditor: draft || approve,
    stock: p.has("inventory.stock.read"),
    batches: p.has("inventory.batch.read"),
    audit: p.has("audit.read"),
    importStage: p.has("imports.stage"),
    importApprove: p.has("imports.approve"),
    supplierManage: p.has("procurement.supplier.manage"),
    adjust: p.has("inventory.adjust.post"),
    prices: cost || anywhere(me, "pricing.quote"),
    cost,
    priceManage: pricing.manage,
    transfers: [
      "inventory.stock.read",
      "transfers.request",
      "transfers.approve",
      "transfers.dispatch",
      "transfers.receive",
    ].some((perm) => anywhere(me, perm)),
    transferRequest: anywhere(me, "transfers.request"),
    counts: anywhere(me, "inventory.count.post") || anywhere(me, "inventory.count.approve"),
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
