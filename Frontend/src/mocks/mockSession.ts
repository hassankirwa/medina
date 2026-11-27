//! Development-only session: pick a synthetic persona instead of signing in.
//! The token is `mock:<persona>`; the mock API (src/mocks) answers as that persona.
//! `config.ts` refuses to start a production build in this mode.

import { personas } from "./personas";
import { safeReturnTo, type Session } from "../auth/session";

const KEY = "medina.mock.persona";

function read(): string | null {
  try {
    return window.sessionStorage.getItem(KEY);
  } catch {
    return null;
  }
}

export function createMockSession(): Session {
  const listeners = new Set<() => void>();

  return {
    async init() {
      const id = read();
      const persona = personas.find((p) => p.id === id);
      if (!persona) return { status: "signedOut", user: null };
      return { status: "signedIn", user: { email: persona.email, name: persona.name } };
    },
    async signIn(opts) {
      if (!opts?.persona) {
        const returnTo = safeReturnTo(opts?.returnTo);
        window.location.assign(`/sign-in?redirect=${encodeURIComponent(returnTo)}`);
        return;
      }
      window.sessionStorage.setItem(KEY, opts.persona);
      window.location.assign(safeReturnTo(opts.returnTo));
    },
    async completeSignIn() {
      return "/workspace";
    },
    async signOut(revokeInMedina) {
      await revokeInMedina().catch(() => {});
      window.sessionStorage.removeItem(KEY);
      window.location.assign("/signed-out");
    },
    async forget() {
      window.sessionStorage.removeItem(KEY);
    },
    async getAccessToken() {
      const id = read();
      return id ? `mock:${id}` : null;
    },
    onExpired(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}
