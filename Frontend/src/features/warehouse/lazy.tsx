//! The Warehouse and Dispatch screens load on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const BoardPage = lazy(() => import("./BoardPage").then((m) => ({ default: m.BoardPage })));
export const PickListPage = lazy(() =>
  import("./PickListPage").then((m) => ({ default: m.PickListPage })),
);
export const PackPage = lazy(() => import("./PackPage").then((m) => ({ default: m.PackPage })));
export const DeliveryNotePage = lazy(() =>
  import("./DeliveryNotePage").then((m) => ({ default: m.DeliveryNotePage })),
);
export const ReadyPage = lazy(() => import("./ReadyPage").then((m) => ({ default: m.ReadyPage })));
export const RunsPage = lazy(() => import("./ReadyPage").then((m) => ({ default: m.RunsPage })));
export const RunPage = lazy(() => import("./RunPage").then((m) => ({ default: m.RunPage })));
export const ScanPage = lazy(() => import("./ScanPage").then((m) => ({ default: m.ScanPage })));
export const ProductGapsPage = lazy(() =>
  import("./ProductGapsPage").then((m) => ({ default: m.ProductGapsPage })),
);
export const PutAwayPage = lazy(() =>
  import("./PutAwayPage").then((m) => ({ default: m.PutAwayPage })),
);
export const WarehouseTasksPage = lazy(() =>
  import("./TasksPage").then((m) => ({ default: m.TasksPage })),
);
export const WarehouseTaskPage = lazy(() =>
  import("./TaskPage").then((m) => ({ default: m.TaskPage })),
);
export const PickBinsPage = lazy(() =>
  import("./PickBinsPage").then((m) => ({ default: m.PickBinsPage })),
);
