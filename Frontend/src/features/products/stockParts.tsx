//! Small pieces shared by the Batches & expiry screen and the mobile lookup.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { Clock } from "lucide-react";
import type { ReactNode } from "react";

/** An honest stand-in for a panel whose data comes with a later module. */
export function ArrivesWith({
  title,
  what,
  className,
  children,
}: {
  title: string;
  /** "pricing (phase 2)", "stock take"... */
  what: string;
  className?: string;
  children?: ReactNode;
}) {
  return (
    <section
      aria-label={title}
      className={clsx(
        "rounded-card border border-dashed border-line bg-white/50 px-5 py-4",
        className,
      )}
    >
      <h2 className="text-base font-bold text-ink">{title}</h2>
      <p className="mt-1 flex items-center gap-2 text-sm text-ink-subtle">
        <Clock aria-hidden className="size-4 shrink-0" /> Arrives with {what}
      </p>
      {children}
    </section>
  );
}

/** A link to a product's stock adjustment screen, with the branch and pack chosen when known. */
export function AdjustLink({
  productId,
  branch,
  sku,
  className,
  children,
}: {
  productId: string;
  branch?: string;
  sku?: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <Link
      to="/products/p/$productId/adjust"
      params={{ productId }}
      search={{ branch, sku }}
      className={className}
    >
      {children}
    </Link>
  );
}
