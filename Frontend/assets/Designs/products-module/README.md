# Products module designs

Source: Claude Design canvas "Medina Products Module"
(https://claude.ai/artifact/TPsUz1Z31PYhFoNDAYqYWz), copied 2026-12-05; branch pricing screens (A–E, B2) copied 2026-12-06.
Each `.dc.html` file is one screen as written in the canvas (it needs the canvas
runtime to render; open the link above to view). `canvas.json` is the board layout.

| # | File | Screen |
|---|------|--------|
| 1 | Main.dc.html | Products catalogue |
| 2 | ProductDetail.dc.html | Product detail, with A: transfer row and prices by branch |
| 3 | Batches.dc.html | Batches & expiry |
| 4 | NewProduct.dc.html | New / edit product (combination medicine) |
| 5 | PriceChange.dc.html | C: price change request with branch scope, drafter view |
| 5b | PriceChangeApprover.dc.html | C: approver view with below-minimum override |
| 6 | StockAdjust.dc.html | Stock adjustment |
| 7 | MobileLookup.dc.html | E: mobile product lookup with the branch's prices |
| B | PriceLists.dc.html | Price lists by branch, finance view |
| B | PriceListsSales.dc.html | Price lists, sales staff view (no cost) |
| B | PriceListsEmpty.dc.html | Price lists, empty state (Mombasa) |
| B2 | PriceImport.dc.html | Price list import and export (Excel / CSV) |
| D | Transfer.dc.html | Stock transfer TR-0092 with transfer pricing |

Flow: Workspace › Products opens the catalogue (1). A product opens its detail (2).
From detail: Edit (4), Change price (5), Adjust stock (6), View batches (3). Mobile
lookup (7) is the scan-and-check view for warehouse and branch staff.
Branch pricing: Products › Price lists (B) › Import / Export (B2) › draft request (C).
Detail › Prices by branch › Set branch price (C). Detail stock "transfer 40" › Transfer (D).
Rules shown: 2% transfer markup, 10% minimum branch markup on the transfer price, margin
under 15% flagged, all read from pricing settings. Build plan: `plans/archive/branch-pricing.md`.

All figures in the designs are sample data.
