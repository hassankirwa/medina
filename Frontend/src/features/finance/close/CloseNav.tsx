//! The Month end sub-sections (designs A1, A2, J3): close, journal export, adjustments.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";

export type CloseSection = "close" | "export" | "adjustments";

const LINKS: Array<{ section: CloseSection; to: string; label: string }> = [
  { section: "close", to: "/finance/close", label: "Month-end close" },
  { section: "export", to: "/finance/export", label: "Journal export" },
  { section: "adjustments", to: "/finance/adjustments", label: "Adjustments" },
];

export function CloseNav({ current }: { current: CloseSection }) {
  return (
    <nav aria-label="Month end" className="flex flex-wrap gap-1.5 border-b border-line pb-3">
      {LINKS.map((l) => (
        <Link
          key={l.section}
          to={l.to}
          aria-current={l.section === current ? "page" : undefined}
          className={clsx(
            "inline-flex min-h-10 items-center rounded-control px-3.5 font-semibold transition",
            l.section === current
              ? "bg-brand-100 text-brand-700"
              : "text-ink-muted hover:bg-white/80",
          )}
        >
          {l.label}
        </Link>
      ))}
    </nav>
  );
}
