//! Small pricing pieces shared by the products screens: the link to propose a
//! price change, and how a margin reads (with its flag under the threshold).

import { useRouter } from "@tanstack/react-router";
import clsx from "clsx";
import { TriangleAlert } from "lucide-react";
import type { MouseEvent, ReactNode } from "react";
import { formatPercent } from "./priceMath";
import { priceChangePath } from "./pricingReads";

/**
 * A link to draft a price change. The screen lives in its own route file, so this
 * links by path and navigates in the app (no page reload).
 */
export function PriceChangeLink({
  productId,
  className,
  children,
}: {
  productId: string;
  className?: string;
  children: ReactNode;
}) {
  const router = useRouter();
  const href = priceChangePath(productId);
  const go = (e: MouseEvent<HTMLAnchorElement>) => {
    if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    router.history.push(href);
  };
  return (
    <a href={href} onClick={go} className={className}>
      {children}
    </a>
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
