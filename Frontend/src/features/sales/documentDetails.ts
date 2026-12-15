//! The organization's document details (BD-58; plan `finance` phase 7.8): the registered
//! address, contacts, logo, brand colour and watermark set in Settings → Documents, printed on
//! branded documents only.

import { useQuery } from "@tanstack/react-query";
import { api, call, type ApiError, type Schemas } from "../../api/client";

export type DocumentDetails = Schemas["DocumentDetailsValueDto"];

/** The approved document details, `null` until finance has some approved. Any signed-in user. */
export function useDocumentDetails(enabled = true) {
  return useQuery<DocumentDetails | null, ApiError>({
    queryKey: ["organization", "document-details"],
    queryFn: () =>
      call(api.GET("/api/v1/organization/document-details")) as Promise<DocumentDetails | null>,
    enabled,
    staleTime: 5 * 60_000,
  });
}

/** "phone · email · website", leaving out blanks. */
export function contactLine(
  d: { phone?: string | null; email?: string | null; website?: string | null } | null | undefined,
): string {
  return d ? [d.phone, d.email, d.website].filter((x) => x && x.trim()).join(" · ") : "";
}
