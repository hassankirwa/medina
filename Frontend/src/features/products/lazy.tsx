//! The Products screens load on first visit, so the sign-in and workspace
//! bundle stays small.

import { lazy, Suspense, type ReactNode } from "react";
import { Spinner } from "../../components/Spinner";

export function Loading({ children }: { children: ReactNode }) {
  return (
    <Suspense
      fallback={
        <p role="status" className="flex min-h-dvh items-center justify-center gap-2">
          <Spinner className="size-5 text-brand-600" /> Loading…
        </p>
      }
    >
      {children}
    </Suspense>
  );
}

export const ProductBrowserPage = lazy(() =>
  import("./ProductBrowserPage").then((m) => ({ default: m.ProductBrowserPage })),
);
export const ProductDetailPage = lazy(() =>
  import("./ProductDetailPage").then((m) => ({ default: m.ProductDetailPage })),
);
export const CataloguePage = lazy(() =>
  import("./CataloguePage").then((m) => ({ default: m.CataloguePage })),
);
export const NewDraftPage = lazy(() =>
  import("./DraftFormPage").then((m) => ({ default: m.NewDraftPage })),
);
export const EditDraftPage = lazy(() =>
  import("./DraftFormPage").then((m) => ({ default: m.EditDraftPage })),
);
export const RecordPage = lazy(() =>
  import("./RecordPage").then((m) => ({ default: m.RecordPage })),
);
export const ReviewQueuePage = lazy(() =>
  import("./ReviewQueuePage").then((m) => ({ default: m.ReviewQueuePage })),
);
export const ImportPage = lazy(() =>
  import("./ImportPage").then((m) => ({ default: m.ImportPage })),
);
export const ImportRunPage = lazy(() =>
  import("./ImportRunPage").then((m) => ({ default: m.ImportRunPage })),
);
export const MappingsPage = lazy(() =>
  import("./MappingsPage").then((m) => ({ default: m.MappingsPage })),
);
export const SectionPlaceholderPage = lazy(() =>
  import("./SectionPlaceholderPage").then((m) => ({ default: m.SectionPlaceholderPage })),
);
export const NewProductPage = lazy(() =>
  import("./ProductFormPage").then((m) => ({ default: m.NewProductPage })),
);
export const EditProductPage = lazy(() =>
  import("./ProductFormPage").then((m) => ({ default: m.EditProductPage })),
);
export const BatchesPage = lazy(() =>
  import("./BatchesPage").then((m) => ({ default: m.BatchesPage })),
);
export const LookupPage = lazy(() =>
  import("./LookupPage").then((m) => ({ default: m.LookupPage })),
);
export const StockAdjustPage = lazy(() =>
  import("./StockAdjustPage").then((m) => ({ default: m.StockAdjustPage })),
);
export const AdjustmentsPage = lazy(() =>
  import("./AdjustmentsPage").then((m) => ({ default: m.AdjustmentsPage })),
);
export const NewPriceChangePage = lazy(() =>
  import("./PriceChangePage").then((m) => ({ default: m.NewPriceChangePage })),
);
export const PriceChangeDetailPage = lazy(() =>
  import("./PriceChangePage").then((m) => ({ default: m.PriceChangeDetailPage })),
);
export const PriceListsPage = lazy(() =>
  import("./PriceListsPage").then((m) => ({ default: m.PriceListsPage })),
);
export const PricingSettingsPage = lazy(() =>
  import("./PricingSettingsPage").then((m) => ({ default: m.PricingSettingsPage })),
);
export const PriceImportPage = lazy(() =>
  import("./PriceImportPage").then((m) => ({ default: m.PriceImportPage })),
);
export const TransfersPage = lazy(() =>
  import("../transfers/TransfersPage").then((m) => ({ default: m.TransfersPage })),
);
export const TransferPage = lazy(() =>
  import("../transfers/TransferPage").then((m) => ({ default: m.TransferPage })),
);
export const NewTransferPage = lazy(() =>
  import("../transfers/NewTransferPage").then((m) => ({ default: m.NewTransferPage })),
);
