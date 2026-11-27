import { defineConfig, devices } from "@playwright/test";

// Runs against mock mode: no Keycloak or API needed. Each flow runs at the three
// reference sizes from FRONTEND_PLAN §2.5. Set E2E_BASE_URL to use a mock-mode
// server you already run (for example `vite --mode mock --port 5174`).
const external = process.env.E2E_BASE_URL;
export default defineConfig({
  testDir: "e2e",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? "github" : "list",
  use: { baseURL: external ?? "http://localhost:5173", trace: "retain-on-failure" },
  projects: [
    { name: "phone", use: { ...devices["Pixel 7"], viewport: { width: 390, height: 844 } } },
    {
      name: "tablet",
      use: { ...devices["Desktop Chrome"], viewport: { width: 820, height: 1180 }, hasTouch: true },
    },
    {
      name: "desktop",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1440, height: 900 } },
    },
  ],
  webServer: external
    ? undefined
    : {
        command: "npm run dev:mock",
        url: "http://localhost:5173",
        reuseExistingServer: !process.env.CI,
        timeout: 60_000,
      },
});
