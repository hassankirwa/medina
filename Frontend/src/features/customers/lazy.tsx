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
export const AgreementsPage = lazy(() =>
  import("./AgreementsPage").then((m) => ({ default: m.AgreementsPage })),
);
export const AgreementPage = lazy(() =>
  import("./AgreementPage").then((m) => ({ default: m.AgreementPage })),
);
export const NewAgreementPage = lazy(() =>
  import("./AgreementFormPage").then((m) => ({ default: m.NewAgreementPage })),
);
export const AmendAgreementPage = lazy(() =>
  import("./AgreementFormPage").then((m) => ({ default: m.AmendAgreementPage })),
);
export const CustomerImportPage = lazy(() =>
  import("./CustomerImportPage").then((m) => ({ default: m.CustomerImportPage })),
);
export const CreditControlPage = lazy(() =>
  import("./CreditControlPage").then((m) => ({ default: m.CreditControlPage })),
);
export const LimitRequestsPage = lazy(() =>
  import("./LimitRequestPages").then((m) => ({ default: m.LimitRequestsPage })),
);
export const LimitRequestPage = lazy(() =>
  import("./LimitRequestPages").then((m) => ({ default: m.LimitRequestPage })),
);
export const BalanceUploadsPage = lazy(() =>
  import("./BalanceUploadsPage").then((m) => ({ default: m.BalanceUploadsPage })),
);
