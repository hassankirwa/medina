//! The Finance screens load on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const FinanceOverviewPage = lazy(() =>
  import("./FinanceOverviewPage").then((m) => ({ default: m.FinanceOverviewPage })),
);
export const JournalsPage = lazy(() =>
  import("./JournalsPage").then((m) => ({ default: m.JournalsPage })),
);
export const EntryPage = lazy(() => import("./EntryPage").then((m) => ({ default: m.EntryPage })));
export const AccountMappingPage = lazy(() =>
  import("./settings/AccountMappingPage").then((m) => ({ default: m.AccountMappingPage })),
);
export const TaxSettingsPage = lazy(() =>
  import("./settings/TaxSettingsPage").then((m) => ({ default: m.TaxSettingsPage })),
);
