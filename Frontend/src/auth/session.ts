//! The signed-in session, independent of React. Two implementations:
//! `oidc` (Keycloak, authorization code + PKCE) and `mock` (synthetic personas).

export interface SessionUser {
  /** Shown on account screens; Medina's own profile comes from `GET /me`. */
  email: string | null;
  name: string | null;
}

export type SessionStatus = "loading" | "signedOut" | "signedIn";

export interface SessionSnapshot {
  status: SessionStatus;
  user: SessionUser | null;
}

export interface Session {
  /** Resolve the stored session on startup. */
  init(): Promise<SessionSnapshot>;
  /** Start sign-in; `returnTo` is the in-app path to open afterwards. */
  signIn(opts?: { returnTo?: string; persona?: string }): Promise<void>;
  /** Finish the redirect from the identity provider; returns `returnTo`. */
  completeSignIn(): Promise<string>;
  /** End the session in Medina and at the identity provider. */
  signOut(revokeInMedina: () => Promise<void>): Promise<void>;
  /** Drop the local session without contacting anyone (after the API says 401). */
  forget(): Promise<void>;
  getAccessToken(): Promise<string | null>;
  /** Called when the session ends on its own (refresh failed, signed out elsewhere). */
  onExpired(listener: () => void): () => void;
}

/** Keep `returnTo` inside the app: an absolute URL here would be an open redirect. */
export function safeReturnTo(value: unknown): string {
  if (typeof value !== "string" || !value.startsWith("/") || value.startsWith("//")) {
    return "/workspace";
  }
  return value;
}
