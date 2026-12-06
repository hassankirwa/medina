//! Small pricing pieces shared by the products screens: the link to propose a
//! price change, and how a margin reads (with its flag under the threshold).

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { TriangleAlert } from "lucide-react";
import type { ReactNode } from "react";
import { formatPercent } from "./priceMath";

/** A link to draft a price change request for a product (`pricing.manage`, BD-42). */
export function PriceChangeLink({
  productId,
  className,
  children,
}: {
  productId: string;
  className?: string;
  children: ReactNode;
}) {
  return (
    <Link to="/products/p/$productId/price-change/new" params={{ productId }} className={className}>
      {children}
    </Link>
  );
}

/** "22.5%", in warning tone with a flag when under the settings' threshold. */
export function MarginText({
  margin,
  flagged,
  className,
}: {
  margin: string | null | undefined;
  flagged: boolean;
  className?: string;
}) {
  if (margin == null) return <span className={clsx("text-ink-subtle", className)}>—</span>;
  return (
    <span
      className={clsx(
        "inline-flex items-center gap-1 font-semibold",
        flagged ? "text-warning" : "text-ink",
        className,
      )}
    >
      {/* Named on the icon, not with an sr-only span: an absolutely positioned span
          inside a scrolling table escapes it and widens the page on a phone. */}
      {flagged && (
        <TriangleAlert
          role="img"
          aria-label="Under the margin threshold"
          className="size-3.5 shrink-0"
        />
      )}
      {formatPercent(margin)}
    </span>
  );
}
