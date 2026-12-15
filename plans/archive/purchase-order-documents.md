# Purchase orders: main warehouse only, PO document, PDF, email with attachment
Ticket: none (user request 2026-12-15)

Replaces the two "comes later" buttons on an approved order (`Frontend/src/features/procurement/OrdersPage.tsx`,
`SoonButton` "Send by email or WhatsApp" and "Download PDF"), and makes procurement from suppliers a main
warehouse function: branches are supplied by the main warehouse through transfers.

## What exists (research)
- Invoices have the document pattern: `application/invoicing.rs::invoice_document` (seller details, recipient,
  share links), `api/invoice_pdf.rs` drawn with `pdf-writer` through `api/pdf_layout.rs` + `api/pdf_image.rs` (logo),
  route `GET /finance/invoices/{id}/pdf`, frontend `InvoicePage.tsx` / `InvoicePrintPage.tsx`, download hook in
  `invoicesApi.ts`.
- A PO is issued by hand: `issue_method` `email | phone | in_person | portal | other` (no `whatsapp`), optional
  `issue_reference` (migration 20261127000002). Nothing is sent automatically.
- Suppliers: main phone and email, plus up to 20 `supplier_contacts` (name, role, phone, email).
- `branch_kind` is `main_warehouse | branch`; the schema comment says procurement is consolidated at the main
  warehouse, but `purchase_orders::create_order` accepts any branch. Seeds (`cli/src/demo.rs::stock`,
  `cli/src/prototype.rs`) raise and receive POs at BR-A. Backend e2e tests order to MAIN except
  `purchase_orders.rs:252` (other_branch) and `pricing.rs:182` (`site`).
- Branches have no address; the organization has registered address, phone, email, website, logo.
- No email provider exists. Finance-gaps' "Never: an email provider" was scoped to finance statements; this plan
  adds SMTP for purchase orders (user 2026-12-15), tested locally with Mailpit.
- `mailto:` / `wa.me` cannot carry a file: WhatsApp gets the downloaded PDF attached by hand.

## Phases

### Phase A: Main warehouse only (rule + seeds)
Verified when: `./scripts/check.sh` green; `medina dev demo-seed` on a fresh dev DB succeeds and BR-A has stock
from transfers, no PO at BR-A.

#### A.1 Rule (Size: S)
- Acceptance: creating a PO for a site whose kind is not `main_warehouse` fails with a field error on `branch_id`
  ("purchase orders are raised by the main warehouse; branches are supplied by transfer"). Existing orders are not
  touched; receiving existing orders is unchanged. Order form offers only the main warehouse (preselected).
- Verification: `./scripts/check.sh`; `npm run check`
- Files: `application/src/purchase_orders.rs` (+ store lookup of branch kind), backend e2e
  `purchase_orders.rs` (other_branch case asserts the new error), `pricing.rs` if needed; Frontend
  `OrdersPage.tsx` form, mocks.
- Blocked by: none

#### A.2 Seeds follow the rule (Size: M)
- Acceptance: `demo.rs::stock` and `prototype.rs` raise and receive POs at MAIN only; BR-A's stock comes from
  MAIN by transfer (created, dispatched and received through `application::transfers`); the "awaiting approval"
  demo PO is at MAIN. Seed tests (`demo_seed_tests.rs`, prototype tests) updated. Dev DB reset and reseeded.
- Verification: `./scripts/check.sh`; `cargo run -p medina-cli -- dev demo-seed` on a reset DB.
- Blocked by: A.1

### Phase B: PO document, PDF, WhatsApp
#### B.1 Backend document + PDF + `whatsapp` method (Size: M)
- `GET /api/v1/purchase-orders/{id}/document`: order, supplier, recipients (supplier main + contacts with an email
  or phone), organization details + KRA PIN + logo flag, deliver-to (receiving site name + organization address and
  phone), `whatsapp_link` per phone recipient. `purchase_order.read` at the order's site. Approved onward only
  (approved, issued, partially_received, received, closed); otherwise 409/422 with a clear message.
- `GET /api/v1/purchase-orders/{id}/pdf` → `PO-<number>.pdf`: logo, organization block, "PURCHASE ORDER", number,
  date approved, expected date, supplier block, deliver-to, lines (item, supplier code, unit, qty, unit price, line
  total; dash when no price), total "excl. VAT", notes, approved by, page numbers.
- Migration: `issue_method` CHECK gains `whatsapp`; DTO gains it.
- Verification: `./scripts/check.sh`; PDF byte unit tests; `scripts/openapi.sh` + `npm run gen:api`.
- Blocked by: A.1

#### B.2 Frontend screen + download + WhatsApp (Size: M)
- Order page (approved onward): "View document" → `/procurement/orders/$orderId/document` (A4 view like
  `InvoicePrintPage`, Print), "Download PDF" saves `PO-<number>.pdf`, "WhatsApp" opens `wa.me` to the chosen
  supplier phone with a prefilled message (attach the downloaded PDF by hand). "Record as sent" offers `whatsapp`.
- Verification: `npm run check`
- Blocked by: B.1

### Phase C: Email with the PDF attached
#### C.1 Backend email (Size: M)
- `lettre` (async, tokio, rustls) SMTP mailer behind a port; config `SMTP_HOST`, `SMTP_PORT`, `SMTP_TLS`
  (`none | starttls | tls`), `SMTP_USERNAME`, `SMTP_PASSWORD`, `MAIL_FROM`; unset host = email disabled.
- Mailpit service in `deploy/compose.dev.yml` (and root `compose.yaml`) on 1025/8025; dev `.env` points at it.
- Migration `purchase_order_emails` (id, org, order, to[], cc[], subject, body, attachment name/bytes size,
  status sent/failed, error, sent_by, sent_at), append-only.
- `GET /purchase-orders/{id}/email-draft`: template (fixed in code) with To = supplier email (else first contact
  email), subject "Purchase order PO-<n> from <org>", message with number, expected date, sender's name.
- `POST /purchase-orders/{id}/emails` (idempotency key): validates addresses (1–10 To, 0–10 Cc), renders the PDF,
  sends in the request (30 s timeout), records the row and an audit event; failure is recorded and returned as 502
  with the SMTP reason. Requires `purchase_order.draft`; approved onward. Does **not** change the order's status.
- `GET /purchase-orders/{id}/emails`: the log, newest first.
- Verification: `./scripts/check.sh` (application tests with a fake mailer; e2e test against a capture mailer).
- Blocked by: B.1

#### C.2 Frontend email screen (Size: M)
- `/procurement/orders/$orderId/email`: To and Cc as address chips (suggestions from supplier contacts), subject,
  message, attachment chip `PO-<n>.pdf` (opens the PDF), Send; success returns to the order with a toast. Order
  page shows "Emails" (to, when, by, status/error). "Email" button on approved-onward orders when email is enabled.
- Verification: `npm run check`
- Blocked by: C.1, B.2

### Phase D: e2e, docs, demo check
- Playwright (mock mode): document view, PDF download event, email screen send, WhatsApp link, main-only form.
- Live check: send to Mailpit and see the email with the attachment in its UI (localhost:8025).
- Docs: `docs/testing/TESTING_GUIDE.md`, `Backend/docs/IMPLEMENTATION_STATUS.md`, `Backend/docs/BUSINESS_DECISIONS.md`
  (procurement main only; PO email).
- Blocked by: C.2

### Phase E: Branded documents (logo, brand colour, watermark) and Settings → Documents
Added 2026-12-15 by the user after seeing the plain PO sample.
Facts: governed setting `organization_documents` (domain `organization/documents.rs`: address, phone, email, website,
logo data URL ≤ 500 KB / 2000 px) already exists, edited at Finance → Settings → Document details
(`DocumentDetailsPage.tsx`), proposed with `finance.manage`, approved by another person with `finance.approve`
(super_admin holds both; dev admin@ proposes, admin2@ approves). The workspace "Settings" module is a placeholder.
Invoice PDF uses a fixed teal band; app primary is `#0b4fd1`. Real logo: `Frontend/public/medina-logo.png`
(404×238, palette PNG: blue wordmark, red R mark).

#### E.1 Setting gains brand colour and watermark (Size: S)
- `DocumentDetailsInput` gains `brand_color` (`#rrggbb`, default `#0b4fd1`) and `watermark` (bool, default true);
  serde defaults keep stored values valid; validation; DTOs; data dictionary.
- Blocked by: C (shared files)

#### E.2 Branded PDFs (Size: M)
- PO PDF and invoice PDF share one branded header in `pdf_layout`: logo, organization block in the brand colour band
  (text colour picked for contrast), title and table header in the brand colour, light tint row stripes; a faint
  (≈6% opacity) centred watermark of the logo on every page when `watermark` is on. Plain invoices unchanged (BD-58).
- Unit tests: colour operators present, watermark ExtGState/opacity present only when on, plain stays unbranded.
- Blocked by: E.1

#### E.3 Settings → Documents page (Size: M)
- Build the workspace Settings module entry with a "Documents" page: logo upload, address, phone, email, website,
  brand colour picker, watermark switch, live A4 preview of the PO header; governed propose → approve as today.
  Finance → Settings → Document details links/redirects to it. Visible to holders of finance.manage/approve/read.
- PO document screen and invoice print page use the logo, brand colour and watermark like the PDFs.
- Blocked by: E.1

#### E.4 Dev seed (Size: S)
- `dev seed` proposes and approves `organization_documents` (admin@ proposes, admin2@ approves): Medina logo from
  `Frontend/public/medina-logo.png` (converted to RGB/RGBA PNG if the decoder needs it; copied into the cli crate),
  a sample Nairobi address, phone, email, website, brand colour sampled from the logo's blue, watermark on.
  Idempotent. Reseed the dev DB.
- Blocked by: E.1

## Decision log
| Decision | Chosen option | Why |
| --- | --- | --- |
| Who buys from suppliers | Main warehouse only; branches are supplied by transfer; enforced on new POs | User 2026-12-15 |
| Seeds | Reseeded: POs at MAIN, BR-A stocked by transfer | User 2026-12-15 |
| Email delivery | Medina sends over SMTP with the PDF attached; Mailpit locally | User 2026-12-15 |
| WhatsApp | Download the PDF, attach by hand; `wa.me` link with message | User 2026-12-15 |
| Statuses with a document | Approved onward | Gate answer |
| Prices on the PO | Unit price and totals where set, "excl. VAT" | Gate answer |
| Deliver to | Receiving site (main warehouse) + organization address | Branches never buy; no branch address |
| Email marks order sent | No; "Record as sent" stays manual | Gate answer |
| Editable before sending | To, Cc, subject, message; attachment fixed | Gate answer |
| Template | Fixed in code | Gate answer |
| Where document details are edited | Settings → Documents (new Settings module page); Finance page links to it; governance unchanged | User 2026-12-15 |
| Theme colours | One brand colour, tint derived | User 2026-12-15 |
| Which documents | All branded: PO and invoice PDFs and screens; plain stays plain | User 2026-12-15 |
| Seed logo | The real Medina logo already in the app, plus a watermark from it | User 2026-12-15 |
| Send timing | In the request, logged; no queue | Staff see the result at once; volume is small |

## Not yet specified
- Admin-editable email template: later.
- Production SMTP provider and sender domain (SPF/DKIM): fog until go-live.

## Always / Never
- Always: reuse `pdf_layout` / `pdf_image`; audit every email; keep existing orders untouched.
- Never: WhatsApp API keys; automatic sending; changing the PO lifecycle; credentials in the repo.

## Progress
| Phase | Status |
| --- | --- |
| A Main only + seeds | done (473670a, 30c0bbd): BR-A stocked by one MAIN→BR-A transfer; BR-A quarantine plan dropped (transfers arrive available) |
| B Document, PDF, WhatsApp | done (c53800d, 418bc50): suppliers have no main phone/email, so recipients are the supplier contacts |
| C Email | done (f015c6c, d01a25f, 08ecd90): lettre 0.11.26, Mailpit evidence 6qr1XCGEadv4N4zgfKBaLl; SMTP timeout 25 s |
| D e2e, docs, demo | done (3e7f821): BD-60, BD-61; full e2e 449 passed |
| E Branded documents + Settings → Documents | done (4e2ec16, b349d6d, 2d69462, 08b958d, c3589a5): seeded brand #3957a6; invoice title "TAX INVOICE" |

## Execution record (2026-12-15)
- Shipped: A main warehouse only + seeds (BR-A stocked by transfer); B PO document, PDF, WhatsApp; C email with
  the PDF attached over SMTP (lettre 0.11.26), Mailpit for development, email log; E branded documents (logo,
  brand colour, watermark) on PO and invoice PDFs and screens, Settings → Documents, seeded Medina logo; D testing
  guide (tests N, O), BD-60, BD-61.
- Deviations: suppliers have no main phone/email, so recipients are supplier contacts; SMTP timeout 25 s (under the
  API's 30 s); branded invoice titled "TAX INVOICE"; Kenyan local numbers normalised for wa.me (invoices too);
  BR-A quarantine demo plan dropped (transfers arrive available).
- Evidence: backend check.sh 836 passed; frontend npm run check 375 passed; Playwright full suite 449 passed;
  Mailpit message 6qr1XCGEadv4N4zgfKBaLl (PO-00004, PO-00004.pdf attached); branded PO-00003 sample reviewed.
