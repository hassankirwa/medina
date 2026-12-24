import { Link } from "@tanstack/react-router";
import clsx from "clsx";
import { ChevronLeft, Lock } from "lucide-react";
import { Fragment, type ReactNode } from "react";
import { Logo } from "../components/Logo";
import { WaveBackground } from "../components/WaveBackground";
import { BranchSwitcher } from "../features/me/BranchSwitcher";
import { useCurrentMe } from "../features/me/MeContext";
import { UserMenu } from "../features/me/UserMenu";
import { DemoBanner } from "../features/settings/compliance/DemoBanner";
import { workingBranch } from "../features/me/access";

export interface Crumb {
  label: string;
  to?: string;
}

/**
 * Signed-in frame: top bar (logo, breadcrumb, branch, user), page, footer.
 * Phone: compact bar with a back link instead of the breadcrumb (plan §2.5).
 *
 * `home` (the workspace launcher): a floating frosted bar over the waves, content in a
 * centred column. `module` (every module): the app fills the window: an edge-to-edge bar
 * with the module's `subnav` attached below it, a flat surface, content across the full
 * width, and `.glass` panels flattened (styles.css `.module-frame`). `tone="soft"` (Sales,
 * unified designs U1–U6): the module frame over the pale blue waves, panels as white rounded
 * cards (styles.css `.module-soft`).
 */
export function AppShell({
  crumbs,
  children,
  variant = "module",
  subnav,
  tone = "flat",
}: {
  crumbs: Crumb[];
  children: ReactNode;
  variant?: "home" | "module";
  subnav?: ReactNode;
  tone?: "flat" | "soft";
}) {
  const me = useCurrentMe();
  const branch = workingBranch(me);
  const parent = crumbs.length > 1 ? crumbs[crumbs.length - 2] : undefined;
  const home = variant === "home";
  const soft = !home && tone === "soft";

  return (
    <div
      className={clsx(
        "flex min-h-dvh flex-col",
        !home && "module-frame",
        soft ? "module-soft" : !home && "bg-surface",
      )}
    >
      {(home || soft) && <WaveBackground />}
      <header
        className={clsx(
          "sticky top-0 z-30",
          home
            ? "px-3 pt-3 sm:px-6 sm:pt-4"
            : soft
              ? "border-b border-white/70 bg-white/55 backdrop-blur-xl"
              : "border-b border-line bg-white/95 backdrop-blur",
        )}
      >
        <DemoBanner />
        <div
          className={clsx(
            "flex items-center gap-3 sm:gap-5",
            home
              ? "glass min-h-16 px-3 py-2 sm:min-h-20 sm:px-6"
              : "min-h-14 px-3 py-1.5 sm:min-h-16 sm:px-6 lg:px-8",
          )}
        >
          <Link to="/workspace" aria-label="Medina workspace home" className="shrink-0">
            <Logo className={home ? "w-20 sm:w-24" : "w-16 sm:w-20"} />
          </Link>
          <span aria-hidden className="hidden h-10 w-px bg-line sm:block" />
          <nav aria-label="Breadcrumb" className="hidden min-w-0 flex-1 sm:block">
            <ol className="flex items-center gap-2 truncate text-lg font-bold text-ink lg:text-xl">
              {crumbs.map((c, i) => (
                <Fragment key={c.label}>
                  {i > 0 && (
                    <li aria-hidden className="text-ink-subtle">
                      /
                    </li>
                  )}
                  <li className="truncate">
                    {c.to && i < crumbs.length - 1 ? (
                      <Link to={c.to} className="hover:text-brand-700">
                        {c.label}
                      </Link>
                    ) : (
                      <span aria-current={i === crumbs.length - 1 ? "page" : undefined}>
                        {c.label}
                      </span>
                    )}
                  </li>
                </Fragment>
              ))}
            </ol>
          </nav>
          <div className="flex-1 sm:hidden" />
          <div className="flex items-center gap-2 sm:gap-4">
            <div className="sm:hidden">
              <BranchSwitcher compact />
            </div>
            <div className="hidden sm:block">
              <BranchSwitcher />
            </div>
            <span aria-hidden className="hidden h-10 w-px bg-line md:block" />
            <UserMenu />
          </div>
        </div>
        {!home && subnav && <div className="px-3 sm:px-6 lg:px-8">{subnav}</div>}
      </header>
      {/* Outside the sticky header, so the page never scrolls under it. */}
      {parent?.to && (
        <Link
          to={parent.to}
          className="mx-3 mt-2 inline-flex min-h-11 items-center gap-1 self-start px-1 font-semibold text-brand-700 sm:hidden"
        >
          <ChevronLeft aria-hidden className="size-5" /> {parent.label}
        </Link>
      )}

      <main
        className={clsx(
          "w-full flex-1",
          home
            ? "mx-auto max-w-7xl px-4 pt-6 pb-10 sm:px-6 sm:pt-10"
            : "px-4 pt-4 pb-8 sm:px-6 sm:pt-6 lg:px-8",
        )}
      >
        {children}
      </main>

      <footer
        className={clsx(
          "flex w-full flex-col items-center gap-2 text-sm sm:flex-row sm:justify-between",
          home
            ? "px-4 pb-5 sm:px-9"
            : soft
              ? "px-3 py-3 text-xs sm:px-6 lg:px-8"
              : "border-t border-line bg-white px-3 py-3 text-xs sm:px-6 lg:px-8",
        )}
      >
        <p>
          Current branch:{" "}
          <span className="font-semibold text-ink">
            {branch?.name ?? "None (organization only)"}
          </span>
        </p>
        <p className="flex items-center gap-2">
          <Lock aria-hidden className="size-4" /> Secure workspace
        </p>
      </footer>
    </div>
  );
}
