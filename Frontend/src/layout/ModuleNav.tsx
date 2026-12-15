import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { createContext, forwardRef, useContext, type ReactNode } from "react";

/** "underline" (every module) or "pill" (Sales, unified designs U1–U6: the current section a
 * filled blue pill). */
export type ModuleNavStyle = "underline" | "pill";
const NavStyle = createContext<ModuleNavStyle>("underline");

/**
 * A module's section tabs, attached under the app bar (AppShell `subnav`): one row that
 * scrolls sideways on a phone, the current section underlined (or a filled pill).
 */
export function ModuleNav({
  children,
  variant = "underline",
}: {
  children: ReactNode;
  variant?: ModuleNavStyle;
}) {
  return (
    <NavStyle.Provider value={variant}>
      <div
        className={clsx(
          "flex min-w-0 [scrollbar-width:none] items-stretch gap-2 overflow-x-auto",
          variant === "pill" ? "py-2" : "-mb-px",
        )}
      >
        {children}
      </div>
    </NavStyle.Provider>
  );
}

const tabClass = (active: boolean, variant: ModuleNavStyle) =>
  variant === "pill"
    ? clsx(
        "my-0.5 inline-flex min-h-10 shrink-0 items-center gap-2 rounded-control px-4 font-semibold whitespace-nowrap transition",
        active
          ? "bg-gradient-to-b from-brand-500 to-brand-700 text-white shadow-[0_8px_18px_-8px_rgb(10_63_168/0.7)]"
          : "text-ink hover:bg-white/70 hover:text-brand-700",
      )
    : clsx(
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
  const variant = useContext(NavStyle);
  return (
    <li className="flex shrink-0">
      <Link
        ref={ref}
        to={to as "/workspace"}
        {...(search ? { search: search as never } : {})}
        aria-current={active ? "page" : undefined}
        className={tabClass(active, variant)}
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
