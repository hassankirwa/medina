//! Development-only sign-in: pick a synthetic persona. Loaded only in mock mode.

import { LogIn } from "lucide-react";
import { useAuth } from "../auth/useAuth";
import { AuthLayout } from "../layout/AuthLayout";
import { personas } from "./personas";

export default function MockSignIn({ redirect }: { redirect?: string }) {
  const { signIn } = useAuth();
  return (
    <AuthLayout>
      <div className="text-center">
        <h1 className="text-[1.75rem] font-extrabold tracking-tight sm:text-3xl">Welcome back</h1>
        <p className="mt-1">Mock mode: choose a synthetic persona.</p>
      </div>
      <ul className="mt-6 space-y-2" aria-label="Personas">
        {personas.map((p) => (
          <li key={p.id}>
            <button
              type="button"
              onClick={() => void signIn({ persona: p.id, returnTo: redirect })}
              className="flex min-h-14 w-full items-center gap-3 rounded-control border border-line bg-white/80 px-4 py-2 text-left transition hover:border-brand-400 hover:bg-brand-50"
            >
              <LogIn aria-hidden className="size-5 shrink-0 text-brand-600" />
              <span className="min-w-0">
                <span className="block font-semibold text-ink">{p.name}</span>
                <span className="block truncate text-sm">{p.roleLabel}</span>
              </span>
            </button>
          </li>
        ))}
      </ul>
      <p className="mt-5 text-center text-xs text-ink-subtle">
        Development only. Production builds refuse mock mode.
      </p>
    </AuthLayout>
  );
}
