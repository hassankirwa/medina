# Products module designs

Source: Claude Design canvas "Medina Products Module"
(https://claude.ai/artifact/TPsUz1Z31PYhFoNDAYqYWz), copied 2026-12-05.
Each `.dc.html` file is one screen as written in the canvas (it needs the canvas
runtime to render; open the link above to view). `canvas.json` is the board layout.

| # | File | Screen |
|---|------|--------|
| 1 | Main.dc.html | Products catalogue |
| 2 | ProductDetail.dc.html | Product detail |
| 3 | Batches.dc.html | Batches & expiry |
| 4 | NewProduct.dc.html | New / edit product (combination medicine) |
| 5 | PriceChange.dc.html | Price change & approval |
| 6 | StockAdjust.dc.html | Stock adjustment |
| 7 | MobileLookup.dc.html | Mobile product lookup |

Flow: Workspace › Products opens the catalogue (1). A product opens its detail (2).
From detail: Edit (4), Change price (5), Adjust stock (6), View batches (3). Mobile
lookup (7) is the scan-and-check view for warehouse and branch staff.

All figures in the designs are sample data.
