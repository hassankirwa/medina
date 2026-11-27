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
