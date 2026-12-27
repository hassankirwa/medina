//! Mock API for mock mode and tests. Mirrors the real `/me` endpoints closely
//! enough to exercise every screen state, including the error codes.

import { http, HttpResponse, delay } from "msw";
import type { Me } from "../api/client";
import { catalogueHandlers, resetCatalogue } from "./catalogue";
import { complianceHandlers, resetCompliance } from "./compliance";
import { locationHandlers, resetLocations } from "./locations";
import { resetScanning, scanningHandlers } from "./scanning";
import { putAwayHandlers, resetPutAway } from "./putAway";
import { paymentAccountHandlers, resetPaymentAccounts } from "./paymentAccounts";
import { paymentCheckerHandlers, resetPaymentChecker } from "./paymentChecker";
import { balanceHoldHandlers, resetBalanceHolds } from "./balanceHolds";
import { resetTakePayment, takePaymentHandlers } from "./takePayment";
import { dailyCloseHandlers, resetDailyClose } from "./dailyClose";
import { refundHandlers, resetRefunds } from "./refunds";
import { resetVatClasses, vatClassHandlers } from "./vatClasses";
import {
  customerCreditHandlers,
  customerHandlers,
  customerImportHandlers,
  resetCustomers,
} from "./customers";
import { financeHandlers, resetFinance } from "./finance";
import { financeBillsHandlers, resetFinanceBills } from "./financeBills";
import { financeCollectionsHandlers, resetFinanceCollections } from "./financeCollections";
import { financeCreditHandlers } from "./financeCredit";
import { financeWriteOffsHandlers, resetFinanceWriteOffs } from "./financeWriteOffs";
import { financeCreditNoteHandlers, resetFinanceCreditNotes } from "./financeCreditNotes";
import { financeInvoiceHandlers, resetFinanceInvoices } from "./financeInvoices";
import { financeOpeningHandlers, resetFinanceOpening } from "./financeOpening";
import { financeMatchingHandlers, resetFinanceMatching } from "./financeMatching";
import { financeMonthEndHandlers, resetFinanceMonthEnd } from "./financeMonthEnd";
import { financePaymentsHandlers, resetFinancePayments } from "./financePayments";
import { financeRunsHandlers, resetFinanceRuns } from "./financeRuns";
import { financeSettingsHandlers, resetFinanceSettings } from "./financeSettings";
import { financeStatementHandlers } from "./financeStatements";
import { importHandlers, resetImports } from "./imports";
import { personas } from "./personas";
import { procurementHandlers, resetProcurement } from "./procurement";
import { productsModuleHandlers, resetProductsModule } from "./productsModule";
import { resetSalesOrders, salesOrderHandlers } from "./salesOrders";
import { resetStockCounts, stockCountHandlers } from "./stockCounts";
import { resetStockLedger, stockLedgerHandlers } from "./stockLedger";
import { taskHandlers } from "./tasks";
import { dispatchHandlers } from "./dispatch";
import { resetTelesales, telesalesHandlers } from "./telesales";
import { resetTransfers, transferHandlers } from "./transfers";
import { resetWarehouse, warehouseHandlers } from "./warehouse";

// Working-branch choices made during this browser session, per persona.
const working = new Map<string, string | null>();

export function resetMockState(): void {
  working.clear();
  resetCatalogue();
  resetCompliance();
  resetPaymentAccounts();
  resetPaymentChecker();
  resetBalanceHolds();
  resetTakePayment();
  resetDailyClose();
  resetRefunds();
  resetVatClasses();
  resetLocations();
  resetScanning();
  // After the locations: it adds its bins to the main warehouse.
  resetPutAway();
  resetCustomers();
  resetFinance();
  resetFinanceSettings();
  resetImports();
  resetProcurement();
  resetProductsModule();
  resetSalesOrders();
  resetStockLedger();
  resetStockCounts();
  resetTelesales();
  resetTransfers();
  resetWarehouse();
  // Last: the bills seed reads the suppliers and posts entries into the finance mock.
  resetFinanceBills();
  // After the bills: the seeded runs pay its posted bills.
  resetFinanceRuns();
  // After the runs, so the earlier seeds keep their entry numbers: receipts and opening files.
  resetFinancePayments();
  resetFinanceOpening();
  // Last: statement lines link the seeded payments and record none of their own.
  resetFinanceMatching();
  // Last: the seeded adjustment waits for approval and posts nothing.
  resetFinanceMonthEnd();
  // After the customers: the invoices name them; the credit note seed credits an invoice.
  resetFinanceInvoices();
  resetFinanceCreditNotes();
  // After the customers: the worklist names them.
  resetFinanceCollections();
  // After the ledger: the waiting write-off names Lakeview's re-opened invoice line.
  resetFinanceWriteOffs();
}

function err(status: number, code: string, message: string) {
  return HttpResponse.json(
    { code, message, request_id: `mock-${Math.random().toString(16).slice(2, 10)}`, details: {} },
    { status },
  );
}

function personaFrom(request: Request) {
  const token = request.headers.get("Authorization")?.replace(/^Bearer mock:/, "");
  return personas.find((p) => p.id === token);
}

function current(id: string, me: Me): Me {
  return working.has(id) ? { ...me, working_branch_id: working.get(id) ?? null } : me;
}

export const handlers = [
  http.get("*/api/v1/me", async ({ request }) => {
    await delay(150);
    const p = personaFrom(request);
    if (!p) return err(401, "UNAUTHENTICATED", "Sign in again.");
    if ("error" in p.me) {
      return p.me.error === "ACCOUNT_DISABLED"
        ? err(403, "ACCOUNT_DISABLED", "This account is suspended.")
        : err(403, "ACCOUNT_NOT_PROVISIONED", "This account has no Medina access.");
    }
    return HttpResponse.json(current(p.id, p.me));
  }),

  http.get("*/api/v1/me/branches", ({ request }) => {
    const p = personaFrom(request);
    if (!p || "error" in p.me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    return HttpResponse.json(p.me.branches);
  }),

  http.put("*/api/v1/me/working-branch", async ({ request }) => {
    await delay(200);
    const p = personaFrom(request);
    if (!p || "error" in p.me) return err(401, "UNAUTHENTICATED", "Sign in again.");
    const { branch_id } = (await request.json()) as { branch_id: string };
    const access = p.me.branches.find((b) => b.branch.id === branch_id);
    if (!access) return err(403, "FORBIDDEN", "You don't have access to that branch.");
    if (!access.branch.active) return err(409, "INVALID_STATE", "That branch is inactive.");
    working.set(p.id, branch_id);
    return HttpResponse.json(current(p.id, p.me));
  }),

  http.post("*/api/v1/me/sign-out", () => new HttpResponse(null, { status: 204 })),

  // Before the catalogue's: its fixed balances are replaced by the mutable ledger.
  ...stockLedgerHandlers,
  ...stockCountHandlers,
  ...catalogueHandlers,
  ...complianceHandlers,
  ...paymentCheckerHandlers,
  ...balanceHoldHandlers,
  // Before the warehouse's and dispatch's: /delivery-runs/:id/cash and /driver-link.
  ...takePaymentHandlers,
  ...dailyCloseHandlers,
  ...refundHandlers,
  ...vatClassHandlers,
  ...paymentAccountHandlers,
  ...locationHandlers,
  ...scanningHandlers,
  ...putAwayHandlers,
  ...importHandlers,
  ...procurementHandlers,
  ...productsModuleHandlers,
  ...transferHandlers,
  // Credit first: /customers/credit and /customer-imports/:id/limit-requests are more
  // specific than /customers/:id and the import routes.
  ...customerCreditHandlers,
  ...customerImportHandlers,
  ...customerHandlers,
  ...salesOrderHandlers,
  ...warehouseHandlers,
  ...dispatchHandlers,
  ...telesalesHandlers,
  ...taskHandlers,
  ...financeInvoiceHandlers,
  ...financeCreditNoteHandlers,
  ...financeHandlers,
  ...financeSettingsHandlers,
  ...financeBillsHandlers,
  ...financeRunsHandlers,
  ...financePaymentsHandlers,
  ...financeMatchingHandlers,
  ...financeMonthEndHandlers,
  ...financeOpeningHandlers,
  ...financeStatementHandlers,
  ...financeCreditHandlers,
  ...financeCollectionsHandlers,
  ...financeWriteOffsHandlers,
];
