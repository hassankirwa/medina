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
}

export function catalogueAccess(me: Me): CatalogueAccess {
  const p = effectivePermissions(me);
  const draft = p.has("catalogue.draft");
  const approve = p.has("catalogue.approve");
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
  };
}

export function useCatalogueAccess(): CatalogueAccess {
  return catalogueAccess(useCurrentMe());
}
