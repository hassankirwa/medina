# Frontend tasks (tracker)

Plan: [FRONTEND_PLAN.md](FRONTEND_PLAN.md). Branch: `HassanFrontend`. Started 2026-11-21.

Status: `todo` → `doing` → `done` (or `blocked`). Update this file in the same commit as the work. IDs match plan §7.

## Current slice: foundation, sign-in and workspace

Goal: every user can sign in, land in the right branch, see only the modules their roles open, and sign out. Every screen works at phone, tablet and desktop width. Built against the real Keycloak and API (increment 1), with a mock mode for UI work.

**Gate:** met on 2026-11-21.
- A dev user (`agent.a@medina.test`) signs in through the themed Keycloak page, the API returns `/me`, the workspace shows the five telesales modules, and sign-out returns to "You've signed out". Checked by hand-run Playwright at all three widths against the local stack.
- `npm run check` is green.
- 26 unit and integration tests pass.
- 32 end-to-end runs pass (11 specs × 3 widths; the keyboard shortcut spec is skipped on phone).

## Step tracker

### F0. Foundation

| ID | Task | Status | Notes |
| --- | --- | --- | --- |
| F0.1 | Frontend ADR: stack, layout, conventions | todo | Stack in use matches plan §5; write the ADR before the next slice |
| F0.2 | Clean up designs: remove duplicate review PNGs, mark canonical files | todo | Needs the team's OK to delete files (plan §4.1) |
| F0.3 | Decide the open design questions (plan §4.2, §4.3, §8) | todo | Business input needed |
| F0.4 | Scaffold: Vite 8, React 19, TypeScript 5.9 (strict), ESLint, Prettier, Vitest, Playwright, CI | done | TypeScript 6/7 not yet supported by openapi-typescript and typescript-eslint. CI: `.github/workflows/frontend.yml` |
| F0.5 | Generated API types + drift check | done | `npm run gen:api`; `check:api` fails CI when `openapi.json` changes without regenerating |
| F0.6 | Design tokens in Tailwind (colours, radii, shadows, type) | done | Sampled from the designs; provisional until brand confirms (plan §8 Q1). Font: Plus Jakarta Sans (OFL) |
| F0.7 | Logo SVG trace, favicon, PWA icons | todo | PNG logo in use |
| F0.8 | Base components | doing | Done: Logo, WaveBackground, StatusScreen, Sheet (bottom sheet), Spinner, button/glass/chip styles. Todo: Input, Select, Table → card list, Pagination, Tabs + bottom tab bar, Stepper, Timeline, Toast, sticky summary bar |
| F0.9 | Component catalogue (Storybook or Ladle) at three widths | todo | |
| F0.10 | Design the missing screens (Appendix A) in priority order | todo | |
| F0.11 | Mock mode: synthetic personas + MSW, excluded from production bundles | done | `npm run dev:mock`; 8 personas covering roles, branch shapes and account errors. Production build checked to contain no mock code |

### F1. Shell, sign-in and administration

| ID | Task | Status | Notes |
| --- | --- | --- | --- |
| F1.1 | OIDC sign-in/out with Keycloak (PKCE), refresh, session expiry | done | `oidc-client-ts`, tokens in sessionStorage (per tab). Sign-out revokes in Medina (`POST /me/sign-out`) then ends the Keycloak session. Dev proxy instead of CORS |
| F1.2 | Keycloak login theme from the sign-in design | done | `Backend/deploy/keycloak/themes/medina`. Restyles login, forgot password and every other Keycloak page. Realm JSON sets `loginTheme`; existing dev Keycloaks need the one-off command in the runbook |
| F1.3 | Responsive app shell: top bar, breadcrumb, branch switcher, user menu, footer | done | Phone: compact bar, back link, branch switcher as bottom sheet. Desktop: dropdowns |
| F1.4 | Workspace module grid, `Ctrl/⌘ K` search, filtered by permissions | done | 14 modules (Accounts & Finance and Payments hidden: out of scope). Permissions = organization + working branch |
| F1.5 | API layer: auth header, error envelope, request ID | done | `ApiError` with field errors; 401 → session expired. Idempotency-key and `expected_version` helpers come with the first command screen (F1.6) |
| F1.6 | User administration | todo | Needs design (Appendix A.15). API ready |
| F1.7 | Audit log viewer | todo | Needs design. API ready |
| F1.8 | Organisation: branches and locations | todo | Needs design. API ready |
| F1.9 | My tasks inbox and global search | todo | Needs design (A.1) |
| F1.10 | Auth and system-state screens | done | Signed out, session expired, account not set up, account suspended, sign-in failed, choose working branch, API unreachable (retry), no access to module, page not found |
| F1.11 | Module placeholder pages | done | Each module explains what it does, the increment it waits for, and its first planned screens |
| F1.12 | More modules as placeholders | done | Added My Tasks (any approval permission), Data Import (`imports.*`), Quality (`inventory.quality.release`), Planning (`planning.*`), Audit Trail (`audit.read`). Accounts & Finance and Payments return as muted "later phase" tiles for `accounts.read` holders. Reports now gated to managers, not `audit.read` |

## Screens built in this slice

| Screen (Appendix A) | Route | Phone | Tablet | Desktop |
| --- | --- | --- | --- | --- |
| Sign-in (Keycloak theme), incl. error and forgot password | Keycloak | ✓ | ✓ | ✓ |
| Sign-in redirect / callback | `/sign-in`, `/auth/callback` | ✓ | ✓ | ✓ |
| Choose working branch | `/select-branch` | ✓ | ✓ | ✓ |
| Workspace | `/workspace` | ✓ | ✓ | ✓ |
| Branch switcher | top bar | sheet | dropdown | dropdown |
| User menu and sign-out | top bar | ✓ | ✓ | ✓ |
| Module (not built yet) / no access | `/m/:module` | ✓ | ✓ | ✓ |
| Signed out | `/signed-out` | ✓ | ✓ | ✓ |
| Session expired | `/session-expired` | ✓ | ✓ | ✓ |
| Account not set up / suspended | `/account/not-set-up`, `/account/suspended` | ✓ | ✓ | ✓ |
| Sign-in failed | `/auth/error` | ✓ | ✓ | ✓ |
| Medina can't be reached | any signed-in route | ✓ | ✓ | ✓ |
| Page not found | any unknown route | ✓ | ✓ | ✓ |

## Next

1. F0.1 ADR, and F0.2/F0.3 decisions with the team.
2. F0.8 remaining components and F0.9 catalogue: the catalogue and admin screens need tables, forms and tabs.
3. F2 Products (catalogue API merged) and F1.6 user administration (API ready), once designed.

## Known limitations

- The main bundle is 546 kB (170 kB gzip), above Vite's 500 kB warning. Split by route when the first module lands.
- "Remember me" from the design is hidden: the realm has it off. Turning it on lengthens sessions, so it's a security decision (plan §8).
- Tile icons are single-colour line icons. The design's 3D icons with red details need an icon set (F0.7).
- The working branch is chosen per session through the API. Nothing is cached offline (ADR 0006 is later).

## Work log

| Date | Who | What |
| --- | --- | --- |
| 2026-11-21 | Claude Code | F0.4–F0.6, F0.11, F1.1–F1.5, F1.10, F1.11: scaffold, auth, Keycloak theme, shell, workspace, tests, CI |
| 2026-11-21 | Claude Code | F1.12: five new modules and the later-phase group; 27 unit tests, 32 e2e runs green. `E2E_BASE_URL` lets e2e use an already-running mock server |
