//! React access to the session: status, sign-in, sign-out, and a single place
//! that reacts when the session ends (`expired`).

import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { api, setAuthBridge } from "../api/client";
import { AuthContext, type AuthContextValue } from "./authContext";
import type { Session, SessionSnapshot } from "./session";

export function AuthProvider({ session, children }: { session: Session; children: ReactNode }) {
  const queryClient = useQueryClient();
  const [snap, setSnap] = useState<SessionSnapshot>({ status: "loading", user: null });
  const [expired, setExpired] = useState(false);

  const markExpired = useCallback(() => {
    void session.forget();
    queryClient.clear();
    setSnap({ status: "signedOut", user: null });
    setExpired(true);
  }, [session, queryClient]);

  useEffect(() => {
    let alive = true;
    session.init().then((s) => alive && setSnap(s));
    const off = session.onExpired(markExpired);
    return () => {
      alive = false;
      off();
    };
  }, [session, markExpired]);

  useEffect(() => {
    setAuthBridge({
      getAccessToken: () => session.getAccessToken(),
      onUnauthorized: markExpired,
    });
  }, [session, markExpired]);

  const value = useMemo<AuthContextValue>(
    () => ({
      ...snap,
      expired,
      signIn: (opts) => session.signIn(opts),
      completeSignIn: async () => {
        const returnTo = await session.completeSignIn();
        setSnap(await session.init());
        setExpired(false);
        return returnTo;
      },
      signOut: async () => {
        await session.signOut(async () => {
          await api.POST("/api/v1/me/sign-out");
        });
        queryClient.clear();
      },
    }),
    [snap, expired, session, queryClient],
  );

  return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}
