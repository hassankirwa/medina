# ADR 0007: Governed settings and change approval

Status: proposed (2026-11-16). Implements the BD-04 instruction: pricing rules and other business settings are configured on a settings page, not by everyone, and every change or decision carries comments and goes through an approval structure.

## Proposal

### Settings are versioned records, not config files
A **setting** has a key, a typed value, a scope and an effective date. The scope is the organization, a branch, or a customer group later.

Initial settings:
| Key | Example value | Notes |
| --- | --- | --- |
| `pricing.branch_transfer` | `{basis: "markup" \| "margin", percent: "2"}` | Main → branch internal transfer price (BD-20) |
| `pricing.branch_selling_default` | `{basis: "markup" \| "margin", percent: "10", applies_to: "transfer_price" \| "original_cost"}` | Branch default selling rule (BD-23) |
| `pricing.rounding` | `{step: "0.01" \| "1.00", mode: ...}` | Required before quoting |
| `reservations.duration_minutes` | `120` | BD-08 |
| `offline.session_grace_hours` | `12` | ADR 0006 |

Percentages and money are fixed decimals stored as strings, never floats. A value is never edited in place: each change creates a new version with `effective_from`. Every transaction snapshots the version it used, so a later change does not rewrite history or past profit reports.

### Every change is a change request (maker–checker)
Change request states: `draft → submitted → approved → effective` or `→ rejected / withdrawn`.
- The proposer must give a **comment** (reason). Reviewers can add comments, and all of them are kept as a thread on the request.
- **Approval rules** per setting key or category: who may propose (permission), who may approve (permission), how many approvals are needed, and whether the proposer may approve their own change. The default is **no** (four-eyes).
- Approval can be immediate or scheduled (`effective_from` in the future, e.g. a price change from the 1st of the month).
- Each state change writes an audit event with before/after values. Rejected and withdrawn requests stay visible.
- Emergency override: there is none. An urgent change still needs a second approver; the rule for that key can say "1 approver".

### Reuse for other decisions
The same change-request object serves later approvals: price overrides above a limit, PO approval, stock adjustments and write-offs, count variances, transfer approval, import commit. Each workflow attaches its own document to a change request instead of inventing its own approval logic. This is also where BD-16 is answered: the approval rules say who approves what.

### Permissions (added when built)
`settings.read`, `settings.propose`, `settings.approve`, `settings.rules.manage`. The approval rules themselves are governed settings, so changing who approves needs approval too.

### Settings page (frontend)
It lists current values with their version, effective date and approver, pending requests, and history. Proposing a change requires a comment. Approvers see a diff (old → new) with an example such as "KES 100 at cost → KES 102.00 to branch → KES 112.20 to customer".

## Consequences
- This is a small new module (settings, setting_versions, change_requests, change_comments, approval_rules) built before increment 4 (pricing). It needs no new infrastructure.
- Branch nodes (ADR 0006) receive approved versions only and never edit them.

## Implementation notes (pricing phase 2, 2026-12-06)

Built minimal but real for the first key, `pricing` (BD-04, BD-42). The rest of the proposal above (approval rules as settings, comment threads, scheduled effective dates, other keys, other workflows attaching to change requests) is not built yet.

- **One table of proposals** (`setting_proposals`): a key, a number per organization and key, the whole value as canonical JSON (decimals as strings), a required comment, and the steps' who, when and comment. `draft → submitted → approved | rejected`, or `withdrawn` before a decision. One draft or submitted proposal per organization and key at a time (`PROPOSAL_PENDING`). An approved proposal is the setting's version from its approval (`effective_from`) until the next approval, and records the version it replaced; nothing is edited in place, and decided proposals never change.
- **Permissions per key**, in code (`settings::permissions`): `pricing` is proposed, edited, submitted and withdrawn with `pricing.manage`, approved and rejected with the new `pricing.approve` (finance officer and director; the super administrator through the BD-40 trigger). Reading needs either. `settings.read/propose/approve` and `settings.rules.manage` are not added: the key's own permissions are clearer while there is one key.
- **Four eyes, always**: whoever drafted, edited (any edit, from the audit trail) or submitted a proposal never approves or rejects it (`SELF_APPROVAL`), even holding `pricing.approve`; the database refuses the drafter or submitter as decider too. A rejection needs a comment.
- **Nothing approved by a migration**: an organization has no pricing setting until a person approves one, and `settings::effective_pricing` refuses with `PRICING_SETTINGS_NOT_APPROVED`; quoting will call it. The dev seed has `finance@` propose and submit the BD-04 values and `director@` approve them.
- **Value**: `markup_basis` (`markup` or `margin`), `min_markup_main_to_branch` (default proposal 2), `min_markup_branch_selling` (10), `margin_flag_below` (15), all percentages as exact decimals with at most 2 places, and `rounding` (`half_up_whole_shilling` or `half_up_cent`). No VAT rate is held here (BD-05 open).
- **Routes** (tag `pricing`): `GET /settings/pricing` (version in force and the proposal under way), `GET /settings/pricing/history`, `POST /settings/pricing/proposals`, `GET`/`PATCH /settings/pricing/proposals/{id}`, `POST /settings/pricing/proposals/{id}/{submit|approve|reject|withdraw}`. Writes take an `Idempotency-Key` (creates and steps) or `expected_version` (draft edits) and are audited (`settings.proposal.*`) in the same transaction.
