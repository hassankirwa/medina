import { useNavigate } from "@tanstack/react-router";
import clsx from "clsx";
import { Search, SearchX, ShieldQuestion } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { StatusScreen } from "../../components/StatusScreen";
import { AppShell } from "../../layout/AppShell";
import { useCurrentMe } from "../me/MeContext";
import { effectivePermissions } from "../me/access";
import { useWaitingCount } from "../tasks/api";
import { ModuleTile } from "./ModuleTile";
import { matchModules, moduleLink, visibleModules, type ModuleDef } from "./modules";

const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform);

/** "Your workspace": the module grid from "Borderless Medina Workspace Dashboard". */
export function WorkspacePage() {
  const me = useCurrentMe();
  const navigate = useNavigate();
  const [query, setQuery] = useState("");
  const input = useRef<HTMLInputElement>(null);

  const available = useMemo(() => visibleModules(effectivePermissions(me)), [me]);
  const waiting = useWaitingCount(available.some((m) => m.id === "my-tasks"));
  const shown = matchModules(available, query);

  // Ctrl K / ⌘ K focuses the search, as the design's hint shows.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        input.current?.focus();
        input.current?.select();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <AppShell variant="home" crumbs={[{ label: "Medina Workspace", to: "/workspace" }]}>
      <div className="text-center">
        <h1 className="text-3xl font-extrabold tracking-tight sm:text-5xl">Your workspace</h1>
        <p className="mt-2 text-lg sm:text-xl">
          {available.length > 0
            ? "Choose a module to get started"
            : `Welcome, ${me.display_name.split(" ")[0]}`}
        </p>
      </div>

      {available.length === 0 ? (
        <div className="glass mx-auto mt-10 max-w-lg px-6 py-8">
          <StatusScreen icon={ShieldQuestion} tone="warning" title="No modules yet">
            <p>
              Your account is set up, but none of your roles open a module
              {me.working_branch_id ? " at this branch" : ""}.
            </p>
            <p className="text-sm text-ink-subtle">
              Ask your administrator for the access you need.
            </p>
          </StatusScreen>
        </div>
      ) : (
        <>
          <form
            role="search"
            className="mx-auto mt-8 max-w-[52rem] sm:mt-10"
            onSubmit={(e) => {
              e.preventDefault();
              const first = shown[0];
              if (first) void navigate(moduleLink(first.id));
            }}
          >
            <label className="flex min-h-14 items-center gap-3 rounded-2xl border border-brand-200/80 bg-white/70 px-5 shadow-[0_8px_24px_-14px_rgb(15_27_61/0.35)] backdrop-blur-xl transition focus-within:border-brand-400 focus-within:bg-white/90 focus-within:ring-4 focus-within:ring-brand-400/20">
              <Search aria-hidden className="size-6 shrink-0 text-ink" />
              <input
                ref={input}
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => e.key === "Escape" && setQuery("")}
                placeholder="Search modules…"
                aria-label="Search modules"
                className="min-w-0 flex-1 bg-transparent text-lg text-ink outline-none placeholder:text-ink-subtle"
              />
              <span
                aria-hidden
                className="hidden gap-1 text-sm font-semibold text-ink-muted md:flex"
              >
                <kbd className="rounded-md border border-line bg-white/90 px-2 py-0.5 shadow-[0_1px_0_rgb(15_27_61/0.08)]">
                  {isMac ? "⌘" : "Ctrl"}
                </kbd>
                <kbd className="rounded-md border border-line bg-white/90 px-2 py-0.5 shadow-[0_1px_0_rgb(15_27_61/0.08)]">
                  K
                </kbd>
              </span>
            </label>
          </form>

          {shown.length === 0 ? (
            <div className="mx-auto mt-10 max-w-md">
              <StatusScreen icon={SearchX} title="No module matches">
                <p>
                  Nothing matches “{query}”.{" "}
                  <button type="button" className="link" onClick={() => setQuery("")}>
                    Show all modules
                  </button>
                </p>
              </StatusScreen>
            </div>
          ) : (
            <>
              <ModuleGrid
                label="Modules"
                modules={shown.filter((m) => m.phase !== "later")}
                highlightFirst={query.trim() !== ""}
                waiting={waiting}
              />
              {shown.some((m) => m.phase === "later") && (
                <section aria-labelledby="later-heading" className="mx-auto mt-12 max-w-5xl">
                  <h2
                    id="later-heading"
                    className="text-center text-sm font-bold tracking-wide text-ink-subtle uppercase"
                  >
                    Coming in a later phase
                  </h2>
                  <ModuleGrid
                    label="Later modules"
                    modules={shown.filter((m) => m.phase === "later")}
                  />
                </section>
              )}
            </>
          )}
        </>
      )}
    </AppShell>
  );
}

// Columns per breakpoint (2 / 3 / 4), never more than there are tiles, so a
// single short row stays centred. Literal class names so Tailwind finds them.
const BASE_COLS = ["", "grid-cols-[minmax(0,13.5rem)]", "grid-cols-[repeat(2,minmax(0,13.5rem))]"];
const SM_COLS = [
  "",
  "sm:grid-cols-[minmax(0,13.5rem)]",
  "sm:grid-cols-[repeat(2,minmax(0,13.5rem))]",
  "sm:grid-cols-[repeat(3,minmax(0,13.5rem))]",
];
const LG_COLS = [
  "",
  "lg:grid-cols-[minmax(0,13.5rem)]",
  "lg:grid-cols-[repeat(2,minmax(0,13.5rem))]",
  "lg:grid-cols-[repeat(3,minmax(0,13.5rem))]",
  "lg:grid-cols-[repeat(4,minmax(0,13.5rem))]",
];

function gridColumns(count: number): string {
  return clsx(
    BASE_COLS[Math.min(count, 2)],
    SM_COLS[Math.min(count, 3)],
    LG_COLS[Math.min(count, 4)],
  );
}

function ModuleGrid({
  label,
  modules,
  highlightFirst = false,
  waiting = null,
}: {
  label: string;
  modules: ModuleDef[];
  highlightFirst?: boolean;
  /** What waits in My Tasks, for its tile's badge. */
  waiting?: number | null;
}) {
  if (modules.length === 0) return null;
  return (
    <ul
      aria-label={label}
      className={clsx(
        "mx-auto mt-8 grid justify-center gap-x-2 gap-y-5 sm:mt-11 sm:gap-y-7",
        gridColumns(modules.length),
      )}
    >
      {/* Fixed columns: a short last row lines up under the row above, from the left. */}
      {modules.map((m, i) => (
        <li key={m.id}>
          <ModuleTile
            module={m}
            highlighted={highlightFirst && i === 0}
            badge={m.id === "my-tasks" ? waiting : null}
          />
        </li>
      ))}
    </ul>
  );
}
