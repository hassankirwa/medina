import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { forwardRef, type ReactNode } from "react";

/**
 * A module's section tabs, attached under the app bar (AppShell `subnav`): one row that
 * scrolls sideways on a phone, the current section underlined.
 */
export function ModuleNav({ children }: { children: ReactNode }) {
  return (
    <div className="-mb-px flex min-w-0 [scrollbar-width:none] items-stretch gap-2 overflow-x-auto">
      {children}
    </div>
  );
}

const tabClass = (active: boolean) =>
  clsx(
    "inline-flex min-h-11 shrink-0 items-center gap-2 border-b-2 px-3 font-semibold whitespace-nowrap transition",
    active
      ? "border-brand-600 text-brand-700"
      : "border-transparent text-ink-muted hover:border-line hover:text-brand-700",
  );

/** One tab. `to` is a plain path: some sections are routed by their own screens; `search`
 * opens a filtered view of one (Sales Orders → Awaiting approval). */
export const ModuleTab = forwardRef<
  HTMLAnchorElement,
  { to: string; search?: Record<string, string>; active?: boolean; children: ReactNode }
>(function ModuleTab({ to, search, active = false, children }, ref) {
  return (
    <li className="flex shrink-0">
      <Link
        ref={ref}
        to={to as "/workspace"}
        {...(search ? { search: search as never } : {})}
        aria-current={active ? "page" : undefined}
        className={tabClass(active)}
      >
        {children}
      </Link>
    </li>
  );
});

/** A secondary link at the end of the tab row (tools for some roles only). */
export function ModuleTool({
  to,
  active,
  children,
}: {
  to: string;
  active: boolean;
  children: ReactNode;
}) {
  return (
    <li className="flex shrink-0 items-center">
      <Link
        to={to as "/workspace"}
        aria-current={active ? "page" : undefined}
        className={clsx(
          "inline-flex min-h-9 items-center rounded-control px-3 text-sm font-semibold whitespace-nowrap transition",
          active ? "bg-brand-50 text-brand-700" : "text-brand-700 hover:bg-brand-50",
        )}
      >
        {children}
      </Link>
    </li>
  );
}
