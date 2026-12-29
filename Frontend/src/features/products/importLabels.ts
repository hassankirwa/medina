import type { ImportKind, ImportRun, ImportStep } from "./importApi";
import { formatQty } from "./labels";

export const KIND_LABEL: Record<ImportKind, string> = {
  product_template: "Product template",
  catalogue_list: "Product list",
  manufacturer_list: "Manufacturer list",
};

export const RUN_STATUS_LABEL: Record<ImportRun["status"], string> = {
  staged: "Uploaded",
  parsed: "Read",
  drafted: "Drafted",
};

export const STEP_LABEL: Record<ImportStep["step"], string> = {
  draft: "Draft",
  submit: "Submit",
  approve: "Approve",
  link: "Link suppliers",
};

/** Kinds of record an import drafts, one and several, as people say them. */
const RECORD_WORDS: Record<string, [string, string]> = {
  sku: ["stock item", "stock items"],
  sku_uom: ["pack size", "pack sizes"],
};

/** "2 products · 1 brand", or `none` when nothing was made. */
export function recordCounts(counts: Record<string, number>, none: string): string {
  return (
    Object.entries(counts)
      .map(([kind, n]) => {
        const [one, many] = RECORD_WORDS[kind] ?? [kind, `${kind}s`];
        return `${formatQty(n)} ${n === 1 ? one : many}`;
      })
      .join(" · ") || none
  );
}
