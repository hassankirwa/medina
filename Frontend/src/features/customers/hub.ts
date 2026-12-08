//! Customer hub words (plan `customer-hub` H1) the screens and their tests share: the licence
//! warning, what a picker row says about credit, and document kinds.

import type { Customer } from "./api";
import type { CreditSummary } from "./credit";
import { kes } from "./credit";
import type { DocumentKind, LicenceStatus } from "./hubApi";
import { PURPOSE_LABEL } from "./labels";

/** The licence pill's words and tone; null when there is nothing to warn about. */
export function licenceWarning(
  status: LicenceStatus,
  daysLeft: number | null | undefined,
): { text: string; tone: "warning" | "danger" } | null {
  if (status === "expired") {
    const ago = daysLeft == null ? null : -daysLeft;
    return {
      text: ago ? `Licence expired ${ago} day${ago === 1 ? "" : "s"} ago` : "Licence expired",
      tone: "danger",
    };
  }
  if (status === "expiring") {
    const text =
      daysLeft === 0
        ? "Licence expires today"
        : `Licence expires in ${daysLeft} day${daysLeft === 1 ? "" : "s"}`;
    return { text, tone: "warning" };
  }
  return null;
}

/** What a picker row says about a customer's credit: available, over the limit, or cash. */
export function creditLine(credit: CreditSummary | null | undefined): string {
  if (!credit || credit.credit_limit == null) return "Cash only";
  if (credit.over_limit) return "Over the limit";
  return `${kes(credit.available ?? "0.00")} available`;
}

export const DOCUMENT_KINDS: DocumentKind[] = ["licence", "agreement_scan", "other"];
export const DOCUMENT_KIND_LABEL: Record<DocumentKind, string> = {
  licence: "Licence",
  agreement_scan: "Signed agreement",
  other: "Other",
};

/** "1.2 MB", "820 KB". */
export function sizeLabel(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

/** Largest document the API keeps. */
export const MAX_DOCUMENT_BYTES = 10 * 1024 * 1024;

// ------------------------------------------------------------------- contacts

type Contact = Customer["contacts"][number];

/** Contacts shown at a time on the Overview tab. */
export const CONTACTS_PAGE = 10;

/** Contacts whose name, phone, email or purpose holds the text. */
export function filterContacts(contacts: Contact[], text: string): Contact[] {
  const t = text.trim().toLowerCase();
  if (!t) return contacts;
  const digits = t.replace(/\D/g, "");
  return contacts.filter(
    (k) =>
      k.name.toLowerCase().includes(t) ||
      (k.email ?? "").toLowerCase().includes(t) ||
      PURPOSE_LABEL[k.purpose].toLowerCase().includes(t) ||
      (digits.length >= 3 &&
        ((k.phone ?? "").replace(/\D/g, "").includes(digits) ||
          (k.phone_normalized ?? "").includes(digits))),
  );
}
