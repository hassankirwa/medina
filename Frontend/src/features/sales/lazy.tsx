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
export const ApprovalPage = lazy(() =>
  import("./ApprovalPage").then((m) => ({ default: m.ApprovalPage })),
);
export const BackordersPage = lazy(() =>
  import("./BackordersPage").then((m) => ({ default: m.BackordersPage })),
);
export const PrintPage = lazy(() => import("./PrintPage").then((m) => ({ default: m.PrintPage })));
export const CustomerOrders = lazy(() =>
  import("./CustomerOrders").then((m) => ({ default: m.CustomerOrders })),
);
export const SalesHome = lazy(() => import("./SalesHome").then((m) => ({ default: m.SalesHome })));
export const BalanceHoldPage = lazy(() =>
  import("../finance/balanceHolds/HoldPage").then((m) => ({ default: m.HoldPage })),
);
