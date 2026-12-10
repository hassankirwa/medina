# Sales module designs

Source: Claude Design canvas "Medina Products Module" (https://claude.ai/artifact/TPsUz1Z31PYhFoNDAYqYWz), sales pages, read 2026-12-07, refreshed 2026-12-08 (only change: the header logo).
Brief: `docs/design-briefs/sales-order-to-delivery.md`. Start with `Artboard-3i8p.dc.html` (screen index).
These supersede the older sales PNGs in `../` (call desk, order entry, order review, warehouse handoff); the PNGs stay as content reference only.

| ID | File | Screen |
| --- | --- | --- |
| INDEX | Artboard-3i8p | Screen index, roles, look and defaults |
| S1 | S1-CustomerList, S1p (phone) | Customer list |
| S2a–f | S2a…S2f, S2p (phone) | Customer detail: overview, orders, calls, pricing, credit, history |
| S3 | S3-CustomerForm | New / edit customer |
| S4 | S4a-CreditRequest, S4b-CreditApproval | Credit limit change request and approval |
| S5 | S5a-Agreements, S5b-AgreementDetail | Customer price agreements |
| CR1–2 | CR1-CreditControl, CR2-CreditProfile | Credit control and ageing (finance), added by Design |
| DC1–2 | DC1-DiscountPicker, DC2-DiscountRules | Discounts on a line, discount settings, added by Design |
| T1 | T1-CallDesk, T1p (phone) | Telesales call desk |
| T2 | T2-ActiveCall, T2s-ActiveCall-States | Active call order entry and its states |
| T3 | T3-Callback | Schedule / complete callback |
| T4 | T4-CallHistory | Call history |
| O1 | O1-Orders, O1p (phone) | Orders list |
| O2 | O2-NewOrder (WhatsApp), O2w-NewOrder-WalkIn | New order |
| O3 | O3-Review | Review and confirm |
| O4 | O4-OrderDetail | Order detail |
| O5 | O5-Approval, O5p (phone) | Approval (price override, credit) |
| O6 | O6-Backorders | Backorders |
| W1 | W1-Board | Warehouse board |
| W2 | W2-PickList, W2p1, W2p2 (phone) | Pick list and its states |
| W3 | W3-Packing | Packing check |
| D1 | D1-Ready | Ready to dispatch |
| D2 | D2-Run | Delivery run (carries transfers too) |
| D3 | D3-DeliveryNote | Delivery note (A4) |
| D4 | D4a–d-POD | Proof of delivery, driver phone: stops, delivered, partly, failed |
| X1 | X1-MyTasks, X1p (phone) | My Tasks approvals inbox |
| X2 | X2-AvailabilityPanel | Product availability panel |
| ST | ST-States | Loading, empty, error, stale edit, offline, cost variants |

Not yet designed: the second canvas (returns, stocktake, inventory, user admin, settings, audit), brief section 6.

The header logo is `<img src="/_blob/…">`, an image stored on the canvas that does not load from these copies; the app's logo is `Frontend/public/medina-logo.png`.
Finance pages (invoices, payments, CR1/CR2 redrawn as F10/F10b, My Tasks finance types X1f) are in `../finance-module/`.
