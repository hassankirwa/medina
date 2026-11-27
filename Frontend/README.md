# Medina web app

The browser client for Medina staff. React + TypeScript + Vite, signing in through Keycloak.
Plan and design review: [docs/FRONTEND_PLAN.md](docs/FRONTEND_PLAN.md). Progress: [docs/TASKS.md](docs/TASKS.md).
Screen designs: [assets/Designs/](assets/Designs/).

## Run it

Node 22.13 or newer (`.nvmrc`).

```bash
npm install
```

**Mock mode: no backend needed.** Synthetic personas and a mocked API (MSW). Use it for UI work and design review.

```bash
npm run dev:mock          # http://localhost:5173 → pick a persona
```

**Real mode: Keycloak and the Rust API.** Start the backend first ([Backend/README.md](../Backend/README.md)):

```bash
cd ../Backend
docker compose -f deploy/compose.dev.yml up -d --wait     # Postgres + Keycloak (with the Medina login theme)
cargo run -p medina-cli -- migrate run
APP_ENV=development cargo run -p medina-cli -- dev seed  # dev users and branches
cargo run -p medina-api                                   # http://127.0.0.1:8080
cd ../Frontend
npm run dev                                               # http://localhost:5173
```

Sign in as a dev user, for example `agent.a@medina.test` / `medina-dev-password` (all users: [local-development runbook](../Backend/docs/runbooks/local-development.md)). Vite proxies `/api` to the API, so there is no CORS setup in development. Copy `.env.example` to `.env.local` only to change the Keycloak URL or client.

## Checks

| Command            | What it does                                                                                                                  |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------- |
| `npm run check`    | Everything CI runs before end-to-end: API type drift, typecheck, lint, format, unit tests, build                              |
| `npm test`         | Unit and integration tests (Vitest, jsdom, MSW)                                                                               |
| `npm run test:e2e` | Playwright in mock mode at phone (390), tablet (820) and desktop (1440) widths. First time: `npx playwright install chromium` |
| `npm run gen:api`  | Regenerate `src/api/schema.d.ts` after the backend's `openapi.json` changes                                                   |

## Layout

```
src/
├── api/            Typed client (openapi-fetch) and generated schema; ApiError from the error envelope
├── auth/           Session (Keycloak OIDC + PKCE), AuthProvider, safe return paths
├── features/
│   ├── auth/       Sign-in redirect, callback, signed out, session expired, account problems, RequireAuth gate
│   ├── me/         /me hooks, permissions, branch picker and switcher, user menu
│   └── workspace/  Module catalogue, workspace grid with search, module placeholder pages
├── layout/         AuthLayout (centred card), AppShell (top bar, footer), not found
├── components/     Logo, wave background, bottom sheet, status screen, spinner
├── mocks/          Mock mode only: personas, MSW handlers, persona sign-in (never in production bundles)
└── styles.css      Tailwind v4 and design tokens
e2e/                Playwright specs
```

The Keycloak login theme (the sign-in form itself) lives with the realm: [Backend/deploy/keycloak/themes/medina](../Backend/deploy/keycloak/themes/medina).

## Rules

The frontend shows the backend's decisions; it never makes them. See [FRONTEND_PLAN §6](docs/FRONTEND_PLAN.md#6-rules-the-frontend-must-follow). In short: permissions only decide what to show, every command carries an idempotency key, edits send `expected_version`, money and quantities are exact decimal strings, and every screen works at all three sizes.
