import { setupWorker } from "msw/browser";
import { touchCustomer } from "./customers";
import { handlers } from "./handlers";

declare global {
  interface Window {
    /** Mock mode only: lets end-to-end tests act as another user (a stale edit). */
    __medinaMock?: { touchCustomer: (code: string) => void };
  }
}

export async function startMockApi(): Promise<void> {
  window.__medinaMock = { touchCustomer };
  await setupWorker(...handlers).start({ onUnhandledFrame: "bypass", quiet: true });
}
