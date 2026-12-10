//! Finance → Credit control's sections (designs F10, F10b, F11, F12): receivables ageing, a
//! customer's credit profile (opened from a row), the collections worklist and write-offs. A
//! collector without finance reading sees the worklist only.

import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { useCurrentMe } from "../../me/MeContext";
import { creditControlAccess } from "./creditControl";

export type CreditSection = "ageing" | "profile" | "collections" | "write-offs";

export function CreditNav({ active }: { active: CreditSection }) {
  const access = creditControlAccess(useCurrentMe());
  const pages: Array<{ id: CreditSection; label: string; to: string; show: boolean }> = [
    { id: "ageing", label: "Ageing", to: "/finance/ageing", show: access.read },
    { id: "collections", label: "Collections", to: "/finance/collections", show: access.worklist },
    { id: "write-offs", label: "Write-offs", to: "/finance/write-offs", show: access.read },
  ];
  const shown = pages.filter((p) => p.show);
  if (shown.length < 2) return null;
  return (
    <nav aria-label="Credit control" className="flex flex-wrap gap-2">
      {shown.map((p) => (
        <Link
          key={p.id}
          to={p.to}
          aria-current={p.id === active ? "page" : undefined}
          className={clsx(
            "chip px-3 py-1.5 text-sm font-semibold",
            p.id === active ? "bg-brand-600 text-white" : "bg-line/60 text-ink",
          )}
        >
          {p.label}
        </Link>
      ))}
      {active === "profile" && (
        <span
          aria-current="page"
          className="chip bg-brand-600 px-3 py-1.5 text-sm font-semibold text-white"
        >
          Credit profile
        </span>
      )}
    </nav>
  );
}
