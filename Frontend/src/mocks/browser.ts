import { setupWorker } from "msw/browser";
import { touchCustomer } from "./customers";
import { handlers } from "./handlers";
import { persistStockCounts } from "./stockCounts";

declare global {
  interface Window {
    /** Mock mode only: lets end-to-end tests act as another user (a stale edit). */
    __medinaMock?: { touchCustomer: (code: string) => void };
  }
}

export async function startMockApi(): Promise<void> {
  window.__medinaMock = { touchCustomer };
  // Counts pass from counter to reviewer across a persona change (a page load).
  persistStockCounts();
  await setupWorker(...handlers).start({ onUnhandledFrame: "bypass", quiet: true });
}
