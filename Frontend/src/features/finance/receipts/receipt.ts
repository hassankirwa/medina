//! The counter receipt's words (design F5cr): one text for the 80 mm print and for WhatsApp,
//! so both say the same. No accounting detail: number, customer, method, reference, amount.

import { amount } from "../finance";
import { METHOD_LABEL } from "./payments";
import type { Payment } from "./paymentsApi";

const WHEN = new Intl.DateTimeFormat("en-GB", {
  day: "2-digit",
  month: "short",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
  timeZone: "Africa/Nairobi",
});

/** "11 Dec 2026, 10:14" in Nairobi time. */
export function receiptTime(iso: string): string {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : WHEN.format(d);
}

export function receiptFacts(p: Payment): Array<[string, string]> {
  return [
    ["Customer", p.customer_name],
    ["Account", p.customer_code],
    ...(p.paid_by ? ([["Paid by", p.paid_by]] as Array<[string, string]>) : []),
    ["Method", METHOD_LABEL[p.method]],
    [
      "Reference",
      p.reference ? (p.cheque_bank ? `${p.reference} ${p.cheque_bank}` : p.reference) : "—",
    ],
  ];
}

/** The receipt as a WhatsApp message. */
export function receiptText(p: Payment, organization: string): string {
  return [
    `${organization}, ${p.branch_name}`,
    `Payment receipt ${p.code}`,
    receiptTime(p.recorded_at),
    ...receiptFacts(p).map(([k, v]) => `${k}: ${v}`),
    `Amount: KES ${amount(p.amount)}`,
    `Served by ${p.recorded_by_name}`,
    p.status === "reversed" ? "This payment was reversed." : "Thank you.",
  ].join("\n");
}

/** A WhatsApp link that opens with the receipt typed; the clerk picks the chat. */
export function whatsAppLink(p: Payment, organization = "Medina"): string {
  return `https://wa.me/?text=${encodeURIComponent(receiptText(p, organization))}`;
}
