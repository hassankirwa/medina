//! The Settings screens load on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const DocumentsSettingsPage = lazy(() =>
  import("./DocumentsSettingsPage").then((m) => ({ default: m.DocumentsSettingsPage })),
);

export const ComplianceSettingsPage = lazy(() =>
  import("./compliance/ComplianceSettingsPage").then((m) => ({
    default: m.ComplianceSettingsPage,
  })),
);
export const BranchPaymentsPage = lazy(() =>
  import("./payments/BranchPaymentsPage").then((m) => ({
    default: m.BranchPaymentsPage,
  })),
);
export const SitesLocationsPage = lazy(() =>
  import("./locations/SitesLocationsPage").then((m) => ({
    default: m.SitesLocationsPage,
  })),
);
export const PaymentCheckerPage = lazy(() =>
  import("./paymentChecker/PaymentCheckerPage").then((m) => ({
    default: m.PaymentCheckerPage,
  })),
);
