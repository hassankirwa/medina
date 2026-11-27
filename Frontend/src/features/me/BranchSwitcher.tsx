import * as Menu from "@radix-ui/react-dropdown-menu";
import clsx from "clsx";
import { Building2, Check, ChevronDown } from "lucide-react";
import { useState } from "react";
import { Sheet } from "../../components/Sheet";
import { Spinner } from "../../components/Spinner";
import { useIsPhone } from "../../lib/useMediaQuery";
import { BranchList } from "./BranchList";
import { useSelectWorkingBranch } from "./api";
import { useCurrentMe } from "./MeContext";
import { branchKindLabel, selectableBranches, workingBranch } from "./access";

/** The "Nairobi HQ ▾" pill. A dropdown on desktop, a bottom sheet on a phone. */
export function BranchSwitcher({ compact = false }: { compact?: boolean }) {
  const me = useCurrentMe();
  const isPhone = useIsPhone();
  const select = useSelectWorkingBranch();
  const [sheetOpen, setSheetOpen] = useState(false);
  const branches = selectableBranches(me);
  const current = workingBranch(me);

  if (branches.length === 0) return null;
  const label = current?.name ?? "Choose branch";
  const canSwitch = branches.length > 1;

  const trigger = (
    <span
      className={clsx(
        "inline-flex min-h-11 items-center gap-2 rounded-full border border-line bg-white/80 font-semibold text-ink shadow-sm",
        compact ? "max-w-[9.5rem] px-3 text-sm" : "px-4",
      )}
    >
      {select.isPending ? (
        <Spinner className="size-4 text-brand-600" />
      ) : (
        <Building2 aria-hidden className="size-5 shrink-0 text-ink-muted" />
      )}
      <span className="truncate">{label}</span>
      {canSwitch && <ChevronDown aria-hidden className="size-4 shrink-0" />}
    </span>
  );

  if (!canSwitch) return <span aria-label={`Branch: ${label}`}>{trigger}</span>;

  if (isPhone) {
    return (
      <>
        <button
          type="button"
          aria-label={`Branch: ${label}. Switch branch`}
          onClick={() => setSheetOpen(true)}
        >
          {trigger}
        </button>
        <Sheet open={sheetOpen} onOpenChange={setSheetOpen} title="Switch branch">
          <BranchList
            branches={branches}
            selectedId={me.working_branch_id}
            pendingId={select.isPending ? (select.variables ?? null) : null}
            onSelect={(id) => select.mutate(id, { onSuccess: () => setSheetOpen(false) })}
          />
          {select.error && (
            <p role="alert" className="mt-3 text-sm text-danger">
              {select.error.message}
            </p>
          )}
        </Sheet>
      </>
    );
  }

  return (
    <Menu.Root>
      <Menu.Trigger aria-label={`Branch: ${label}. Switch branch`} className="rounded-full">
        {trigger}
      </Menu.Trigger>
      <Menu.Portal>
        <Menu.Content
          align="end"
          sideOffset={8}
          className="z-50 min-w-64 rounded-2xl border border-line bg-white p-2 shadow-card"
        >
          <Menu.Label className="px-3 py-2 text-xs font-semibold tracking-wide text-ink-subtle uppercase">
            Working branch
          </Menu.Label>
          <Menu.RadioGroup
            value={me.working_branch_id ?? ""}
            onValueChange={(id) => select.mutate(id)}
          >
            {branches.map((b) => (
              <Menu.RadioItem
                key={b.id}
                value={b.id}
                className="flex min-h-12 cursor-pointer items-center gap-3 rounded-xl px-3 outline-none data-[highlighted]:bg-brand-50"
              >
                <span className="flex-1">
                  <span className="block font-semibold text-ink">{b.name}</span>
                  <span className="block text-xs">{branchKindLabel(b)}</span>
                </span>
                <Menu.ItemIndicator>
                  <Check className="size-4 text-brand-600" />
                </Menu.ItemIndicator>
              </Menu.RadioItem>
            ))}
          </Menu.RadioGroup>
          {select.error && (
            <p role="alert" className="px-3 py-2 text-sm text-danger">
              {select.error.message}
            </p>
          )}
        </Menu.Content>
      </Menu.Portal>
    </Menu.Root>
  );
}
