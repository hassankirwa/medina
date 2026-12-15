//! The Settings screens load on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const DocumentsSettingsPage = lazy(() =>
  import("./DocumentsSettingsPage").then((m) => ({ default: m.DocumentsSettingsPage })),
);
