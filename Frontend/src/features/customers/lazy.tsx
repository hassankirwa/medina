//! The Customers screens load on first visit, so the sign-in and workspace bundle stays small.

import { lazy } from "react";

export const CustomersPage = lazy(() =>
  import("./CustomersPage").then((m) => ({ default: m.CustomersPage })),
);
export const CustomerPage = lazy(() =>
  import("./CustomerPage").then((m) => ({ default: m.CustomerPage })),
);
export const NewCustomerPage = lazy(() =>
  import("./CustomerFormPage").then((m) => ({ default: m.NewCustomerPage })),
);
export const EditCustomerPage = lazy(() =>
  import("./CustomerFormPage").then((m) => ({ default: m.EditCustomerPage })),
);
export const AgreementsPlaceholderPage = lazy(() =>
  import("./AgreementsPlaceholderPage").then((m) => ({ default: m.AgreementsPlaceholderPage })),
);
export const CustomerImportPage = lazy(() =>
  import("./CustomerImportPage").then((m) => ({ default: m.CustomerImportPage })),
);
