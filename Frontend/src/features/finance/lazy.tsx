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
export const BillsPage = lazy(() =>
  import("./payables/BillsPage").then((m) => ({ default: m.BillsPage })),
);
export const NewBillPage = lazy(() =>
  import("./payables/NewBillPage").then((m) => ({ default: m.NewBillPage })),
);
export const BillPage = lazy(() =>
  import("./payables/BillPage").then((m) => ({ default: m.BillPage })),
);
export const PaymentRunsPage = lazy(() =>
  import("./payables/PaymentRunsPage").then((m) => ({ default: m.PaymentRunsPage })),
);
export const NewPaymentRunPage = lazy(() =>
  import("./payables/NewPaymentRunPage").then((m) => ({ default: m.NewPaymentRunPage })),
);
export const PaymentRunPage = lazy(() =>
  import("./payables/PaymentRunPage").then((m) => ({ default: m.PaymentRunPage })),
);
export const RemittancePage = lazy(() =>
  import("./payables/RemittancePage").then((m) => ({ default: m.RemittancePage })),
);
export const SupplierAgeingPage = lazy(() =>
  import("./payables/SupplierAgeingPage").then((m) => ({ default: m.SupplierAgeingPage })),
);
export const PaymentsPage = lazy(() =>
  import("./receipts/PaymentsPage").then((m) => ({ default: m.PaymentsPage })),
);
export const RecordPaymentPage = lazy(() =>
  import("./receipts/RecordPaymentPage").then((m) => ({ default: m.RecordPaymentPage })),
);
export const CounterPage = lazy(() =>
  import("./receipts/CounterPage").then((m) => ({ default: m.CounterPage })),
);
export const ReceiptPage = lazy(() =>
  import("./receipts/ReceiptPage").then((m) => ({ default: m.ReceiptPage })),
);
export const OpeningInvoicesPage = lazy(() =>
  import("./receipts/OpeningInvoicesPage").then((m) => ({ default: m.OpeningInvoicesPage })),
);
export const StatementPage = lazy(() =>
  import("./statements/StatementPage").then((m) => ({ default: m.StatementPage })),
);
export const StatementRunsPage = lazy(() =>
  import("./statements/StatementRunPages").then((m) => ({ default: m.StatementRunsPage })),
);
export const StatementRunPage = lazy(() =>
  import("./statements/StatementRunPages").then((m) => ({ default: m.StatementRunPage })),
);
export const StatementRunPrintPage = lazy(() =>
  import("./statements/StatementRunPages").then((m) => ({ default: m.StatementRunPrintPage })),
);
export const StatementPrintPage = lazy(() =>
  import("./statements/StatementPrintPage").then((m) => ({ default: m.StatementPrintPage })),
);
export const AgeingPage = lazy(() =>
  import("./statements/AgeingPage").then((m) => ({ default: m.AgeingPage })),
);

export const MatchingPage = lazy(() =>
  import("./matching/MatchingPage").then((m) => ({ default: m.MatchingPage })),
);
export const ChequesPage = lazy(() =>
  import("./matching/ChequesPage").then((m) => ({ default: m.ChequesPage })),
);
export const MonthEndPage = lazy(() =>
  import("./close/MonthEndPage").then((m) => ({ default: m.MonthEndPage })),
);
export const JournalExportPage = lazy(() =>
  import("./close/JournalExportPage").then((m) => ({ default: m.JournalExportPage })),
);
export const AdjustmentsPage = lazy(() =>
  import("./close/AdjustmentsPage").then((m) => ({ default: m.AdjustmentsPage })),
);
export const NewAdjustmentPage = lazy(() =>
  import("./close/NewAdjustmentPage").then((m) => ({ default: m.NewAdjustmentPage })),
);
export const AdjustmentPage = lazy(() =>
  import("./close/AdjustmentPage").then((m) => ({ default: m.AdjustmentPage })),
);
export const ReadyToInvoicePage = lazy(() =>
  import("./invoices/ReadyToInvoicePage").then((m) => ({ default: m.ReadyToInvoicePage })),
);
export const InvoicesPage = lazy(() =>
  import("./invoices/InvoicesPage").then((m) => ({ default: m.InvoicesPage })),
);
export const InvoicePage = lazy(() =>
  import("./invoices/InvoicePage").then((m) => ({ default: m.InvoicePage })),
);
export const InvoicePrintPage = lazy(() =>
  import("./invoices/InvoicePrintPage").then((m) => ({ default: m.InvoicePrintPage })),
);
export const CreditNotesPage = lazy(() =>
  import("./credit-notes/CreditNotesPage").then((m) => ({ default: m.CreditNotesPage })),
);
export const NewCreditNotePage = lazy(() =>
  import("./credit-notes/NewCreditNotePage").then((m) => ({ default: m.NewCreditNotePage })),
);
export const CreditNotePage = lazy(() =>
  import("./credit-notes/CreditNotePage").then((m) => ({ default: m.CreditNotePage })),
);
export const InvoicingSettingsPage = lazy(() =>
  import("./settings/InvoicingSettingsPage").then((m) => ({ default: m.InvoicingSettingsPage })),
);

// Credit control (plan `finance` phase 8; designs F10b, F11, F12).
export const CreditControlSettingsPage = lazy(() =>
  import("./settings/CreditControlSettingsPage").then((m) => ({
    default: m.CreditControlSettingsPage,
  })),
);
export const CreditProfilePage = lazy(() =>
  import("./credit/CreditProfile").then((m) => ({ default: m.CreditProfilePage })),
);
export const CreditProfilePanel = lazy(() =>
  import("./credit/CreditProfile").then((m) => ({ default: m.CreditProfilePanel })),
);
export const CollectionsPage = lazy(() =>
  import("./credit/CollectionsPage").then((m) => ({ default: m.CollectionsPage })),
);
export const WriteOffsPage = lazy(() =>
  import("./credit/WriteOffPages").then((m) => ({ default: m.WriteOffsPage })),
);
export const NewWriteOffPage = lazy(() =>
  import("./credit/WriteOffPages").then((m) => ({ default: m.NewWriteOffPage })),
);
export const WriteOffPage = lazy(() =>
  import("./credit/WriteOffPages").then((m) => ({ default: m.WriteOffPage })),
);

// Take payment and payment on delivery (plan `finance-revision` F4).
export const WaitingPage = lazy(() =>
  import("./takePayment/WaitingPage").then((m) => ({ default: m.WaitingPage })),
);
export const FinanceDayPage = lazy(() =>
  import("./takePayment/FinanceDayPage").then((m) => ({ default: m.FinanceDayPage })),
);
export const VatClassesPage = lazy(() =>
  import("./vatClasses/VatClassesPage").then((m) => ({ default: m.VatClassesPage })),
);

// Daily closing and reconciliation (plan `finance-revision` F5).
export const CloseDayPage = lazy(() =>
  import("./dailyClose/CloseDayPage").then((m) => ({ default: m.CloseDayPage })),
);
export const ReconciliationPage = lazy(() =>
  import("./dailyClose/ReconciliationPage").then((m) => ({ default: m.ReconciliationPage })),
);

// Refunds (plan `finance-revision` F6).
export const RefundsPage = lazy(() =>
  import("./refunds/RefundsPage").then((m) => ({ default: m.RefundsPage })),
);
export const NewRefundPage = lazy(() =>
  import("./refunds/NewRefundPage").then((m) => ({ default: m.NewRefundPage })),
);
export const RefundPage = lazy(() =>
  import("./refunds/RefundPage").then((m) => ({ default: m.RefundPage })),
);
