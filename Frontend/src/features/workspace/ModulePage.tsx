import { Link } from "@tanstack/react-router";
import { ArrowLeft, Construction, FileUp, ShieldX } from "lucide-react";
import { StatusScreen } from "../../components/StatusScreen";
import { AppShell } from "../../layout/AppShell";
import { useCurrentMe } from "../me/MeContext";
import { effectivePermissions } from "../me/access";
import { findModule, visibleModules } from "./modules";
import { NotFoundPage } from "../../layout/NotFoundPage";

/** A module that isn't built yet: what it will do and what it waits for. */
export function ModulePage({ moduleId }: { moduleId: string }) {
  const me = useCurrentMe();
  const m = findModule(moduleId);
  if (!m) return <NotFoundPage />;

  const allowed = visibleModules(effectivePermissions(me)).some((x) => x.id === m.id);
  const Icon = m.icon;
  const crumbs = [{ label: "Workspace", to: "/workspace" }, { label: m.label }];

  if (!allowed) {
    return (
      <AppShell crumbs={crumbs}>
        <div className="glass mx-auto max-w-lg px-6 py-8">
          <StatusScreen
            icon={ShieldX}
            tone="danger"
            title={`No access to ${m.label}`}
            actions={
              <Link to="/workspace" className="btn btn-primary w-full">
                Back to workspace
              </Link>
            }
          >
            <p>
              Your roles don't include {m.label}
              {me.working_branch_id ? " at this branch" : ""}.
            </p>
            <p className="text-sm text-ink-subtle">Ask your administrator if you need it.</p>
          </StatusScreen>
        </div>
      </AppShell>
    );
  }

  return (
    <AppShell crumbs={crumbs}>
      <div className="glass mx-auto max-w-3xl px-5 py-7 sm:px-10 sm:py-10">
        <div className="flex flex-col items-center gap-5 text-center sm:flex-row sm:items-start sm:text-left">
          <span className="grid size-20 shrink-0 place-items-center rounded-3xl bg-gradient-to-b from-brand-500 to-brand-700 shadow-tile">
            <Icon aria-hidden strokeWidth={1.75} className="size-10 text-white" />
          </span>
          <div>
            <p className="text-sm font-bold tracking-wide text-brand-600 uppercase">{m.label}</p>
            <h1 className="mt-1 text-2xl font-extrabold tracking-tight sm:text-3xl">
              {m.description}
            </h1>
          </div>
        </div>

        <div className="mt-8 flex items-start gap-3 rounded-2xl bg-warning-50 px-4 py-3 text-warning">
          <Construction aria-hidden className="mt-0.5 size-5 shrink-0" />
          <p>
            {m.phase === "later" ? (
              <>
                <span className="font-bold">Later phase.</span> Outside the current scope
                (SCOPE.md). Listed so you know it&apos;s planned.
              </>
            ) : (
              <>
                <span className="font-bold">Not built yet.</span> Arrives with {m.arrivesWith}.
              </>
            )}
          </p>
        </div>

        {m.id === "user-admin" && effectivePermissions(me).has("identity.user.manage") && (
          <Link to="/users/import" className="btn btn-primary mt-6 w-full gap-2 sm:w-auto">
            <FileUp aria-hidden className="size-5" /> Import employees
          </Link>
        )}

        <h2 className="mt-8 text-lg font-bold">First screens planned</h2>
        <ul className="mt-3 grid gap-2 sm:grid-cols-2">
          {m.planned.map((s) => (
            <li
              key={s}
              className="rounded-xl border border-line bg-white/70 px-4 py-3 font-semibold text-ink"
            >
              {s}
            </li>
          ))}
        </ul>

        <Link to="/workspace" className="btn btn-outline mt-8 w-full sm:w-auto">
          <ArrowLeft aria-hidden className="size-5" /> Back to workspace
        </Link>
      </div>
    </AppShell>
  );
}
