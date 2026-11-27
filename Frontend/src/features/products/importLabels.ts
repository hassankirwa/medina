import type { ImportKind, ImportRun } from "./importApi";

export const KIND_LABEL: Record<ImportKind, string> = {
  catalogue_list: "Product list",
  manufacturer_list: "Manufacturer list",
};

export const RUN_STATUS_LABEL: Record<ImportRun["status"], string> = {
  staged: "Uploaded",
  parsed: "Read",
  drafted: "Drafted",
};
