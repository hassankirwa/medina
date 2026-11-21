import clsx from "clsx";
import { Building2, Check, Warehouse } from "lucide-react";
import type { Branch } from "../../api/client";
import { Spinner } from "../../components/Spinner";
import { branchKindLabel } from "./access";

/** Branches as large, touch-friendly choices. Used on the select-branch screen and in the switcher sheet. */
export function BranchList({
  branches,
  selectedId,
  pendingId,
  onSelect,
}: {
  branches: Branch[];
  selectedId: string | null | undefined;
  pendingId?: string | null;
  onSelect: (id: string) => void;
}) {
  return (
    <ul className="space-y-2" role="radiogroup" aria-label="Branches">
      {branches.map((b) => {
        const selected = b.id === selectedId;
        const Icon = b.kind === "main_warehouse" ? Warehouse : Building2;
        return (
          <li key={b.id}>
            <button
              type="button"
              role="radio"
              aria-checked={selected}
              disabled={pendingId != null}
              onClick={() => onSelect(b.id)}
              className={clsx(
                "flex min-h-16 w-full items-center gap-3 rounded-control border px-4 py-2 text-left transition",
                selected
                  ? "border-brand-500 bg-brand-50 ring-1 ring-brand-500"
                  : "border-line bg-white/80 hover:border-brand-400 hover:bg-brand-50",
              )}
            >
              <span className="grid size-10 shrink-0 place-items-center rounded-xl bg-brand-100 text-brand-700">
                <Icon aria-hidden className="size-5" />
              </span>
              <span className="min-w-0 flex-1">
                <span className="block font-semibold text-ink">{b.name}</span>
                <span className="block text-sm">{branchKindLabel(b)}</span>
              </span>
              {pendingId === b.id ? (
                <Spinner className="size-5 text-brand-600" />
              ) : selected ? (
                <Check aria-hidden className="size-5 text-brand-600" />
              ) : null}
            </button>
          </li>
        );
      })}
    </ul>
  );
}
