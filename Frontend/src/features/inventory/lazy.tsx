//! The Inventory screens load on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const OverviewPage = lazy(() =>
  import("./OverviewPage").then((m) => ({ default: m.OverviewPage })),
);
export const StockPage = lazy(() => import("./StockPage").then((m) => ({ default: m.StockPage })));
export const MovementsPage = lazy(() =>
  import("./MovementsPage").then((m) => ({ default: m.MovementsPage })),
);
export const ProductStockPage = lazy(() =>
  import("./ProductStockPage").then((m) => ({ default: m.ProductStockPage })),
);
export const StockTakePage = lazy(() =>
  import("./stockTake/StockTakePage").then((m) => ({ default: m.StockTakePage })),
);
export const NewCountPage = lazy(() =>
  import("./stockTake/NewCountPage").then((m) => ({ default: m.NewCountPage })),
);
export const CountPage = lazy(() =>
  import("./stockTake/CountPage").then((m) => ({ default: m.CountPage })),
);
