//! Small pieces shared by the Batches & expiry screen and the mobile lookup.

import { useRouter } from "@tanstack/react-router";
import clsx from "clsx";
import { Clock } from "lucide-react";
import type { MouseEvent, ReactNode } from "react";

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

const adjustPath = (productId: string) => `/products/p/${productId}/adjust`;

/**
 * A link to a product's stock adjustment screen. The route belongs to the Stock
 * adjustment screen, so this navigates by path rather than by typed route.
 */
export function AdjustLink({
  productId,
  className,
  children,
}: {
  productId: string;
  className?: string;
  children: ReactNode;
}) {
  const router = useRouter();
  const href = adjustPath(productId);
  return (
    <a
      href={href}
      className={className}
      onClick={(e: MouseEvent<HTMLAnchorElement>) => {
        if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        e.preventDefault();
        router.history.push(href);
      }}
    >
      {children}
    </a>
  );
}
