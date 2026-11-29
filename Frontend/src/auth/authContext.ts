import { createContext } from "react";
import type { SessionSnapshot } from "./session";

export interface AuthContextValue extends SessionSnapshot {
  /** True once the session ended on its own; the app shows the session-expired screen. */
  expired: boolean;
  signIn(opts?: { returnTo?: string; persona?: string }): Promise<void>;
  completeSignIn(): Promise<string>;
  signOut(): Promise<void>;
}

export const AuthContext = createContext<AuthContextValue | null>(null);
