//! The Procurement screens load on first visit.

import { lazy } from "react";

export const OrdersPage = lazy(() =>
  import("./OrdersPage").then((m) => ({ default: m.OrdersPage })),
);
export const NewOrderPage = lazy(() =>
  import("./OrdersPage").then((m) => ({ default: m.NewOrderPage })),
);
export const EditOrderPage = lazy(() =>
  import("./OrdersPage").then((m) => ({ default: m.EditOrderPage })),
);
export const OrderPage = lazy(() => import("./OrdersPage").then((m) => ({ default: m.OrderPage })));
export const OrderDocumentPage = lazy(() =>
  import("./OrderDocumentPage").then((m) => ({ default: m.OrderDocumentPage })),
);
export const OrderEmailPage = lazy(() =>
  import("./OrderEmailPage").then((m) => ({ default: m.OrderEmailPage })),
);
export const SuppliersPage = lazy(() =>
  import("./SuppliersPage").then((m) => ({ default: m.SuppliersPage })),
);
export const SupplierDetailPage = lazy(() =>
  import("./SuppliersPage").then((m) => ({ default: m.SupplierDetailPage })),
);
export const SupplierImportPage = lazy(() =>
  import("./SupplierImportPage").then((m) => ({ default: m.SupplierImportPage })),
);
export const ReceiptsPage = lazy(() =>
  import("./ReceivingPage").then((m) => ({ default: m.ReceiptsPage })),
);
export const NewReceiptPage = lazy(() =>
  import("./ReceivingPage").then((m) => ({ default: m.NewReceiptPage })),
);
export const EditReceiptPage = lazy(() =>
  import("./ReceivingPage").then((m) => ({ default: m.EditReceiptPage })),
);
export const ReceiptPage = lazy(() =>
  import("./ReceivingPage").then((m) => ({ default: m.ReceiptPage })),
);
export const QuarantinePage = lazy(() =>
  import("./QuarantinePage").then((m) => ({ default: m.QuarantinePage })),
);
