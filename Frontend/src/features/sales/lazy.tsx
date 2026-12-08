//! The Sales Orders screens load on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const OrdersPage = lazy(() =>
  import("./OrdersPage").then((m) => ({ default: m.OrdersPage })),
);
export const NewOrderPage = lazy(() =>
  import("./OrderFormPage").then((m) => ({ default: m.NewOrderPage })),
);
export const EditOrderPage = lazy(() =>
  import("./OrderFormPage").then((m) => ({ default: m.EditOrderPage })),
);
export const ReviewPage = lazy(() =>
  import("./ReviewPage").then((m) => ({ default: m.ReviewPage })),
);
export const OrderPage = lazy(() => import("./OrderPage").then((m) => ({ default: m.OrderPage })));
