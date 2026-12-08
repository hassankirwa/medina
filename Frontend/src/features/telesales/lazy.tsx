//! The Telesales screens load on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const CallDeskPage = lazy(() =>
  import("./CallDeskPage").then((m) => ({ default: m.CallDeskPage })),
);
export const ActiveCallPage = lazy(() =>
  import("./ActiveCallPage").then((m) => ({ default: m.ActiveCallPage })),
);
export const CallbacksPage = lazy(() =>
  import("./CallbacksPage").then((m) => ({ default: m.CallbacksPage })),
);
export const CallHistoryPage = lazy(() =>
  import("./CallHistoryPage").then((m) => ({ default: m.CallHistoryPage })),
);
export const CustomerCalls = lazy(() =>
  import("./CustomerCalls").then((m) => ({ default: m.CustomerCalls })),
);
