//! Keycloak session (ADR 0004): the API is a resource server; the browser holds
//! tokens from the public `medina-web` client and never sees a password.

import { UserManager, WebStorageStateStore, type User } from "oidc-client-ts";
import { config } from "../config";
import { safeReturnTo, type Session, type SessionSnapshot } from "./session";

function snapshot(user: User | null): SessionSnapshot {
  if (!user || user.expired) return { status: "signedOut", user: null };
  return {
    status: "signedIn",
    user: { email: user.profile.email ?? null, name: user.profile.name ?? null },
  };
}

export function createOidcSession(): Session {
  const origin = window.location.origin;
  const manager = new UserManager({
    authority: config.oidcAuthority,
    client_id: config.oidcClientId,
    redirect_uri: `${origin}/auth/callback`,
    post_logout_redirect_uri: `${origin}/signed-out`,
    response_type: "code",
    scope: "openid profile email",
    // Renews with the refresh token before the 5-minute access token runs out.
    automaticSilentRenew: true,
    // Per tab: closing the tab forgets the tokens.
    userStore: new WebStorageStateStore({ store: window.sessionStorage }),
  });

  const listeners = new Set<() => void>();
  const expire = () => listeners.forEach((l) => l());
  manager.events.addSilentRenewError(expire);
  manager.events.addAccessTokenExpired(expire);
  manager.events.addUserSignedOut(expire);

  return {
    async init() {
      return snapshot(await manager.getUser());
    },
    async signIn(opts) {
      await manager.signinRedirect({ state: { returnTo: safeReturnTo(opts?.returnTo) } });
    },
    async completeSignIn() {
      const user = await manager.signinRedirectCallback();
      return safeReturnTo((user.state as { returnTo?: unknown } | undefined)?.returnTo);
    },
    async signOut(revokeInMedina) {
      const user = await manager.getUser();
      // Revoke in Medina first, so the token is dead even if Keycloak is unreachable.
      await revokeInMedina().catch(() => {});
      await manager.removeUser();
      await manager.signoutRedirect({ id_token_hint: user?.id_token });
    },
    async forget() {
      await manager.removeUser();
    },
    async getAccessToken() {
      const user = await manager.getUser();
      return user && !user.expired ? user.access_token : null;
    },
    onExpired(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}
