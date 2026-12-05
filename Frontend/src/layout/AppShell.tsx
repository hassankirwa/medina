import { Link } from "@tanstack/react-router";
import { ChevronLeft, Lock } from "lucide-react";
import { Fragment, type ReactNode } from "react";
import { Logo } from "../components/Logo";
import { WaveBackground } from "../components/WaveBackground";
import { BranchSwitcher } from "../features/me/BranchSwitcher";
import { useCurrentMe } from "../features/me/MeContext";
import { UserMenu } from "../features/me/UserMenu";
import { workingBranch } from "../features/me/access";

export interface Crumb {
  label: string;
  to?: string;
}

/**
 * Signed-in frame: frosted top bar (logo, breadcrumb, branch, user), page, footer.
 * Phone: compact bar with a back link instead of the breadcrumb (plan §2.5).
 */
export function AppShell({ crumbs, children }: { crumbs: Crumb[]; children: ReactNode }) {
  const me = useCurrentMe();
  const branch = workingBranch(me);
  const parent = crumbs.length > 1 ? crumbs[crumbs.length - 2] : undefined;

  return (
    <div className="flex min-h-dvh flex-col">
      <WaveBackground />
      <header className="sticky top-0 z-30 px-3 pt-3 sm:px-6 sm:pt-4">
        <div className="glass flex min-h-16 items-center gap-3 px-3 py-2 sm:min-h-20 sm:gap-5 sm:px-6">
          <Link to="/workspace" aria-label="Medina workspace home" className="shrink-0">
            <Logo className="w-20 sm:w-24" />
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

      <main className="mx-auto w-full max-w-7xl flex-1 px-4 pt-6 pb-10 sm:px-6 sm:pt-10">
        {children}
      </main>

      <footer className="mx-auto flex w-full max-w-7xl flex-col items-center gap-2 px-4 pb-6 text-sm sm:flex-row sm:justify-between sm:px-6">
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
