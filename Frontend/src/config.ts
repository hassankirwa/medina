//! Runtime configuration. Only `VITE_*` variables reach the browser.

export type AuthMode = "oidc" | "mock";

const mode: AuthMode = import.meta.env.MODE === "mock" ? "mock" : "oidc";

// Mock personas bypass Keycloak, so a production bundle must never contain them.
if (import.meta.env.PROD && mode === "mock") {
  throw new Error("Mock auth mode is for local development only.");
}

export const config = {
  authMode: mode,
  oidcAuthority: import.meta.env.VITE_OIDC_AUTHORITY ?? "http://localhost:8180/realms/medina",
  oidcClientId: import.meta.env.VITE_OIDC_CLIENT_ID ?? "medina-web",
} as const;
