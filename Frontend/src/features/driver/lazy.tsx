//! The driver's page loads on its own, outside the signed-in app.

import { lazy } from "react";

export const DriverPage = lazy(() =>
  import("./DriverPage").then((m) => ({ default: m.DriverPage })),
);
