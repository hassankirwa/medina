//! The customer chip (plan `customer-hub` H1): name, code, status and credit available, linking
//! to the customer page. Used wherever a screen names a customer (orders, calls, payments).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { AlertTriangle, Bot } from "lucide-react";
import type { CustomerStatus } from "./api";
import type { CreditSummary } from "./credit";
import { creditLine, licenceWarning } from "./hub";
import type { LicenceStatus } from "./hubApi";
import { STATUS_LABEL, STATUS_TONE } from "./labels";

export interface ChipCustomer {
  id: string;
  code: string;
  name: string;
  status: CustomerStatus;
  credit?: CreditSummary | null;
}

export function CustomerStatusBadge({ status }: { status: CustomerStatus }) {
  return (
    <span className={clsx("chip shrink-0 px-2 py-0.5 text-xs", STATUS_TONE[status])}>
      {STATUS_LABEL[status]}
    </span>
  );
}

/** The credit rules put the customer on hold (plan `finance` phase 8.7, design F10b). */
export function AutoHoldBadge() {
  return (
    <span
      className="chip inline-flex shrink-0 items-center gap-1 bg-violet-50 px-2.5 py-0.5 text-xs text-violet-700"
      title="Put on hold by the credit rules"
    >
      <Bot aria-hidden className="size-3.5" /> Auto-hold
    </span>
  );
}

/** The licence warning pill: nothing when the licence is fine or has no date. */
export function LicencePill({
  status,
  daysLeft,
}: {
  status: LicenceStatus;
  daysLeft?: number | null;
}) {
  const w = licenceWarning(status, daysLeft);
  if (!w) return null;
  return (
    <span
      role="status"
      className={clsx(
        "chip shrink-0 gap-1 px-2.5 py-0.5 text-xs",
        w.tone === "danger" ? "bg-danger-50 text-danger" : "bg-warning-50 text-warning",
      )}
    >
      <AlertTriangle aria-hidden className="size-3.5" /> {w.text}
    </span>
  );
}

export function CustomerChip({
  customer: c,
  link = true,
  className,
}: {
  customer: ChipCustomer;
  link?: boolean;
  className?: string;
}) {
  const name = link ? (
    <Link to="/customers/$customerId" params={{ customerId: c.id }} className="link font-semibold">
      {c.name}
    </Link>
  ) : (
    <span className="font-semibold text-ink">{c.name}</span>
  );
  return (
    <span
      data-testid="customer-chip"
      className={clsx("inline-flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1", className)}
    >
      {name}
      <span className="text-sm text-ink-subtle">{c.code}</span>
      <CustomerStatusBadge status={c.status} />
      {c.credit !== undefined && (
        <span className="text-sm text-ink-muted tabular-nums">{creditLine(c.credit)}</span>
      )}
    </span>
  );
}
