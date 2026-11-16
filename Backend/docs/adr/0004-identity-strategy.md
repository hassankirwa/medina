# ADR 0004: Identity strategy

Status: proposed (2026-11-16). Decide before increment 1 (BD-14).

## Proposal
Local accounts with Argon2id password hashing and opaque server-side sessions stored hashed in Postgres. Login attempts are bounded per account and per IP. The API exposes revocation and `GET /me`. Authentication sits behind an application port, so an external identity provider (OIDC) can be added later without changing authorization.

Authorization is separate from authentication: explicit permissions (`sales.order.confirm`, …) plus branch/location scope, checked in application use cases. Administrator is a role with no bypass path.

## Why
The "Centered Medina Remedies Sign-In" design shows username/password sign-in, and no identity provider has been named. Local sessions keep the pilot independent of a third party.
