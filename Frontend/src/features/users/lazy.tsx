//! The User Administration screens load on first visit.

import { lazy } from "react";

export const EmployeeImportPage = lazy(() =>
  import("./EmployeeImportPage").then((m) => ({ default: m.EmployeeImportPage })),
);

export const UsersPage = lazy(() => import("./UsersPage").then((m) => ({ default: m.UsersPage })));
