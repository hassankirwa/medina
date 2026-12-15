//! Panels and table cells shared by the product detail and the Inventory product page.

import clsx from "clsx";
import type { ReactNode } from "react";

export function Panel({
  title,
  action,
  children,
}: {
  title: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section aria-label={title} className="glass min-w-0 px-4 py-4 sm:px-5">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-lg font-bold">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}

export function Th({ children, right }: { children: ReactNode; right?: boolean }) {
  return (
    <th
      className={clsx(
        "border-b border-line px-3 py-2.5 whitespace-nowrap",
        right ? "text-right" : "text-left",
      )}
    >
      {children}
    </th>
  );
}

export function Td({
  children,
  right,
  className,
}: {
  children: ReactNode;
  right?: boolean;
  className?: string;
}) {
  return (
    <td className={clsx("px-3 py-2.5 whitespace-nowrap", right && "text-right", className)}>
      {children}
    </td>
  );
}

export const tableBox = "overflow-x-auto rounded-control border border-line bg-white/80";
export const thead = "bg-brand-50/70 text-xs font-semibold text-ink-muted";
