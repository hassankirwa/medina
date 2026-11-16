# ADR 0004: Identity strategy: Keycloak (OIDC)

Status: accepted (2026-11-16). Supersedes the earlier proposal for local password accounts. Decides BD-14.

## Decision
Keycloak authenticates people. The Medina API is an OIDC **resource server**: it never sees passwords and stores no password hashes.

- **Realm** `medina`. Clients:
  - `medina-web`: public client, authorization code flow with PKCE (S256). Direct password grants are off.
  - `medina-api`: bearer-only client that serves as the token audience.
  - `medina-dev-tools` (development realm only): password grant for curl and smoke tests. It must not exist in any other realm.
- **Token check, on every request**: RS/PS/ES/EdDSA signature against the realm JWKS (HMAC and `none` are refused), exact `iss`, `aud` containing `medina-api`, `exp`/`nbf`/`iat` within 30 s leeway, and `typ` = `Bearer` (ID tokens are refused). Keys are cached. An unknown `kid` (key rotation) triggers a refresh, at most once per 30 s, and cached keys are refreshed hourly. Without keys, every request fails closed.
- **Linking accounts**: an administrator invites a person by email. At their first sign-in, a token whose email is **verified** and matches the invitation links the Keycloak `(issuer, subject)` to the Medina user. From then on, identity is the subject only: a later email change in Keycloak neither breaks the link nor lets another account claim it. A valid Keycloak account with no invitation gets `403 ACCOUNT_NOT_PROVISIONED`.
- **Sign-in protection**: bounded login attempts, password policy and (later) MFA are configured in Keycloak. The dev realm enables brute-force lockout (5 failures, growing waits up to 15 min) and a 12-character minimum password.
- **Sessions and revocation**: access tokens last 5 minutes. Medina also checks on every request:
  - `POST /api/v1/me/sign-out` deny-lists the token's Keycloak session (`sid`) for 30 days, so tokens refreshed from that session are rejected too. The client must also call Keycloak's end-session endpoint.
  - `POST /api/v1/users/{id}/revoke-sessions` rejects every token issued at or before now for that user.
  - Suspending a membership or disabling a user takes effect on the next request, because access is read from the database per request rather than from token claims.
- **Authorization stays in Medina** (ADR 0005). Keycloak roles and groups are not used for access decisions, because branch scope and the audit trail must live next to the business data and be enforced with foreign keys.
- **Environments**: `APP_ENV` defaults to `production`, which refuses `http://` issuer or JWKS URLs and the dev seed. The dev Keycloak runs in `deploy/compose.dev.yml` with an imported realm (`deploy/keycloak/medina-realm.json`).
- **Tests** sign tokens with a test-only RSA key and use the production verifier. There is no authentication bypass in any build.

## Why
The user chose Keycloak. It provides password policy, brute-force protection, MFA, password reset and session management without Medina storing credentials, and it can federate a future corporate directory. Verifying tokens locally keeps request latency independent of Keycloak once keys are cached.

## Consequences
- Production needs a Keycloak deployment over HTTPS with its own database, backups and admin access control (BD-17).
- The "Centered Medina Remedies Sign-In" design becomes a Keycloak login theme, not an API endpoint.
- Revocation check, account lookup and access loading cost about two indexed queries per request.
- Workers need service identities when they start acting on behalf of the system. The audit model already has an actor type for this (`service`); Keycloak client-credentials can supply the identity later.
